//! `mca doctor` (§17). Output is safe to share: no secrets, UUIDs truncated, home replaced
//! with `~`.

use std::fmt;
use std::path::Path;

use serde::Serialize;

use crate::config;
use crate::engine::Engine;
use crate::fsutil::{self, join_rel};
use crate::model::{CliLink, ProfileStatus};
use crate::store::ProfileStore;
use crate::vault;

#[derive(Clone, Debug, Serialize)]
pub struct InstallReport {
    pub kind: String,
    pub version: Option<String>,
    pub exe: String,
    pub default_data_dir: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProfileReport {
    pub name: String,
    pub id: String,
    pub status: String,
    pub mode: String,
    pub account: Option<String>,
    pub active: bool,
    pub vault: String,
    pub fingerprint_ok: Option<bool>,
    pub cli: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DoctorReport {
    pub app_version: String,
    pub platform: String,
    pub installs: Vec<InstallReport>,
    pub data_dir: Option<String>,
    pub layout: Option<String>,
    pub version_in_range: Option<bool>,
    pub guard: String,
    pub config_source: Option<String>,
    pub journal: Option<String>,
    pub cookies_journal_bytes: Option<u64>,
    pub last_quit: Option<String>,
    pub live_account: Option<String>,
    pub claude_running: bool,
    pub parallel_running: usize,
    pub claude_code_processes: Option<usize>,
    pub cli_default_dir: Option<String>,
    pub profiles: Vec<ProfileReport>,
    pub drift: Vec<String>,
    pub pending_recovery: Option<String>,
    pub backups: usize,
    pub warnings: Vec<String>,
}

/// Replace the home prefix with `~`.
pub fn redact_path(p: &Path, home: Option<&Path>) -> String {
    let s = p.display().to_string();
    if let Some(h) = home {
        let hs = h.display().to_string();
        if !hs.is_empty()
            && fsutil::normalize_for_compare(p).starts_with(&fsutil::normalize_for_compare(h))
        {
            return format!("~{}", &s[hs.len().min(s.len())..]);
        }
    }
    s
}

pub fn run(engine: &Engine, store: &ProfileStore, home: Option<&Path>) -> DoctorReport {
    let rp = |p: &Path| redact_path(p, home);
    let mut warnings = Vec::new();
    let installs = engine.host.detect().unwrap_or_else(|e| {
        warnings.push(format!("deteksi instalasi gagal: {e}"));
        vec![]
    });
    let status = engine.status(store);
    let mut r = DoctorReport {
        app_version: crate::APP_VERSION.into(),
        platform: format!("{:?}", engine.platform).to_lowercase(),
        installs: installs
            .iter()
            .map(|i| InstallReport {
                kind: i.kind.label().into(),
                version: i.version.clone(),
                exe: rp(&i.exe),
                default_data_dir: rp(&i.default_data_dir),
            })
            .collect(),
        data_dir: status.data_dir.as_deref().map(rp),
        layout: status.layout_id.clone(),
        version_in_range: None,
        guard: status.guard_error.clone().unwrap_or_else(|| "ok".into()),
        config_source: None,
        journal: None,
        cookies_journal_bytes: None,
        last_quit: None,
        live_account: status.live_uuid.as_ref().map(|u| u.short()),
        claude_running: status.running,
        parallel_running: status.parallel_running.len(),
        claude_code_processes: engine
            .cli
            .and_then(|c| c.running_claude_code().ok())
            .map(|v| v.len()),
        cli_default_dir: engine
            .cli
            .and_then(|c| c.default_config_dir().ok().flatten())
            .map(|d| rp(&d)),
        profiles: vec![],
        drift: vec![],
        pending_recovery: None,
        backups: crate::backup::list(&engine.paths.backups_dir()).len(),
        warnings: vec![],
    };

    if let Ok(t) = engine.resolve() {
        r.version_in_range = t.install.semver().map(|v| t.layout.version_ok(&v));
        if let Ok(eff) = config::read_effective(&t.data_dir, &t.layout.minimal) {
            r.config_source = Some(format!("{:?}", eff.source));
            r.journal = Some(eff.journal.label().into());
            if let Some(q) = config::quit_cleanup(&eff.map, &t.layout.verify.clean_quit_field) {
                r.last_quit = Some(format!(
                    "completed={:?} for_update={} versi={}",
                    q.completed,
                    q.for_update,
                    q.app_version.unwrap_or_default()
                ));
            }
            let missing: Vec<_> = t
                .layout
                .minimal
                .config_keys
                .iter()
                .filter(|k| !eff.map.contains_key(*k))
                .cloned()
                .collect();
            if !missing.is_empty() && status.live_uuid.is_some() {
                r.warnings.push(format!(
                    "key auth tidak ditemukan (normal untuk key lama): {}",
                    missing.join(", ")
                ));
            }
        }
        for rel in &t.layout.minimal.must_be_empty_on_capture {
            r.cookies_journal_bytes = fsutil::file_len(&join_rel(&t.data_dir, rel)).ok().flatten();
        }
        if let Some(u) = &status.live_uuid {
            r.drift = crate::drift::scan(&t.data_dir, &t.layout, u);
        }
    }

    for p in store.list() {
        let vdir = engine.paths.vault(p.id);
        let vault_state = if !vault::exists(&vdir) {
            "kosong".to_string()
        } else {
            match vault::verify(&vdir) {
                Ok(m) => format!(
                    "ok ({}, {})",
                    m.captured_at.format("%Y-%m-%d %H:%M UTC"),
                    m.config_source
                ),
                Err(e) => {
                    r.warnings.push(format!("vault \"{}\" rusak: {e}", p.name));
                    format!("rusak: {e}")
                }
            }
        };
        let cli = match &p.cli {
            CliLink::None => "~/.claude".to_string(),
            CliLink::GlobalSwap => "swap global".to_string(),
            CliLink::ConfigDir { dir } => {
                let broken: Vec<_> = home
                    .map(|h| crate::cli::check_links(engine.settings, h, dir))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|l| !l.ok)
                    .map(|l| format!("{}: {}", l.item, l.note))
                    .collect();
                if !dir.exists() {
                    format!("{} (folder tidak ada)", rp(dir))
                } else if broken.is_empty() {
                    rp(dir)
                } else {
                    format!("{} (link bermasalah: {})", rp(dir), broken.join("; "))
                }
            }
        };
        if let ProfileStatus::Broken { reason } = &p.status {
            r.warnings
                .push(format!("profil \"{}\" rusak: {reason}", p.name));
        }
        r.profiles.push(ProfileReport {
            name: p.name.clone(),
            id: p.id.short(),
            status: p.status.label().into(),
            mode: match &p.mode {
                crate::model::ProfileMode::Swap => "swap".into(),
                crate::model::ProfileMode::Parallel { data_dir } => {
                    format!("paralel ({})", rp(data_dir))
                }
            },
            account: p.account_uuid.as_ref().map(|u| u.short()),
            active: status.active_profile == Some(p.id),
            vault: vault_state,
            fingerprint_ok: match (&p.key_fingerprint, &status.fingerprint) {
                (Some(a), Some(b)) => Some(a == b),
                _ => None,
            },
            cli,
        });
    }

    if let Ok(Some(p)) = engine.pending() {
        r.pending_recovery = Some(format!(
            "{:?} terakhir={:?} rencana={:?}",
            p.op, p.last_step, p.plan
        ));
        r.warnings
            .push("ada switch yang terputus; jalankan `mca recover`".into());
    }
    if r.cookies_journal_bytes.is_some_and(|n| n > 0) && !r.claude_running {
        r.warnings.push(
            "Cookies-journal berisi padahal Claude tertutup: buka lalu tutup Claude sekali".into(),
        );
    }
    if !r.drift.is_empty() {
        r.warnings.push(
            "UUID akun muncul di file yang tidak dikelola manifest (lihat bagian drift)".into(),
        );
    }
    r.warnings.extend(warnings);
    r
}

impl fmt::Display for DoctorReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let opt = |o: &Option<String>| o.clone().unwrap_or_else(|| "—".into());
        writeln!(
            f,
            "Multi Account Claude {} ({})",
            self.app_version, self.platform
        )?;
        writeln!(f, "\nInstalasi Claude Desktop:")?;
        if self.installs.is_empty() {
            writeln!(f, "  (tidak ditemukan)")?;
        }
        for i in &self.installs {
            writeln!(
                f,
                "  - {} {} · exe {} · data {}",
                i.kind,
                i.version.clone().unwrap_or_default(),
                i.exe,
                i.default_data_dir
            )?;
        }
        writeln!(f, "\nData dir      : {}", opt(&self.data_dir))?;
        writeln!(f, "Layout        : {}", opt(&self.layout))?;
        writeln!(
            f,
            "Versi teruji  : {}",
            match self.version_in_range {
                Some(true) => "ya",
                Some(false) => "TIDAK (switch ditolak kecuali allow_untested_version)",
                None => "tidak diketahui",
            }
        )?;
        writeln!(f, "Guard         : {}", self.guard)?;
        writeln!(f, "Config        : {}", opt(&self.config_source))?;
        writeln!(f, "Journal       : {}", opt(&self.journal))?;
        writeln!(
            f,
            "Cookies-jrnl  : {}",
            self.cookies_journal_bytes
                .map(|n| format!("{n} byte"))
                .unwrap_or_else(|| "tidak ada".into())
        )?;
        writeln!(f, "Quit terakhir : {}", opt(&self.last_quit))?;
        writeln!(f, "Akun live     : {}", opt(&self.live_account))?;
        writeln!(
            f,
            "Claude jalan  : {} (paralel: {})",
            if self.claude_running { "ya" } else { "tidak" },
            self.parallel_running
        )?;
        writeln!(
            f,
            "Claude Code   : {} proses · CLAUDE_CONFIG_DIR default: {}",
            self.claude_code_processes
                .map(|n| n.to_string())
                .unwrap_or_else(|| "?".into()),
            opt(&self.cli_default_dir)
        )?;
        writeln!(f, "Backup        : {}", self.backups)?;
        writeln!(f, "\nProfil:")?;
        if self.profiles.is_empty() {
            writeln!(f, "  (belum ada)")?;
        }
        for p in &self.profiles {
            writeln!(
                f,
                "  {} {} [{}] {} · akun {} · mode {} · vault {} · kunci {} · CLI {}",
                if p.active { "●" } else { "○" },
                p.name,
                p.id,
                p.status,
                p.account.clone().unwrap_or_else(|| "—".into()),
                p.mode,
                p.vault,
                match p.fingerprint_ok {
                    Some(true) => "cocok",
                    Some(false) => "BERBEDA",
                    None => "—",
                },
                p.cli
            )?;
        }
        if !self.drift.is_empty() {
            writeln!(
                f,
                "\nDrift (UUID akun di file tak dikelola): {}",
                self.drift.join(", ")
            )?;
        }
        if let Some(p) = &self.pending_recovery {
            writeln!(f, "\nSwitch terputus: {p}")?;
        }
        if !self.warnings.is_empty() {
            writeln!(f, "\nPeringatan:")?;
            for w in &self.warnings {
                writeln!(f, "  ! {w}")?;
            }
        }
        Ok(())
    }
}
