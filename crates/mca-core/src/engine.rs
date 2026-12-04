//! Switch engine mode Swap (lihat `docs/03-arsitektur.md` §8).
//!
//! Urutan: Preflight → Quit → ConfirmClean → Snapshot → Identify → Capture → Restore
//! → [Mcp] → [CliDefault] → Launch → Verify → Done.
//!
//! Invarian utama:
//! 1. File Claude tidak disentuh selama instance default hidup (dicek ulang sebelum setiap penulisan).
//! 2. Capture selalu sebelum Restore; hanya capture terbaru yang dipulihkan.
//! 3. Rollback hanya sebelum Launch. Setelah Claude jalan dengan login baru, engine hanya maju.
//! 4. Setiap langkah dicatat di write-ahead journal sebelum dijalankan.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::backup;
use crate::config;
use crate::error::{EngineError, GuardError};
use crate::fsutil;
use crate::host::{
    ClaudeHost, ClaudeInstall, ClaudeInstance, CliEnv, KeyFingerprint, QuitOutcome, SecretStore,
};
use crate::journal::{self, Entry, Journal, OpKind, Phase, RecoveryPlan};
use crate::lock::SwitchLock;
use crate::manifest::{AuthManifest, Layout, Platform};
use crate::mcp;
use crate::model::{AccountUuid, Fingerprint, Profile, ProfileColor, ProfileId, ProfileStatus};
use crate::paths::AppPaths;
use crate::settings::Settings;
use crate::store::ProfileStore;
use crate::vault::{self, CaptureCtx, FaultHook};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Step {
    Preflight,
    Quit,
    ConfirmClean,
    Snapshot,
    Identify,
    Capture,
    Restore,
    Clear,
    Mcp,
    CliDefault,
    Launch,
    Verify,
    Done,
}

impl Step {
    pub fn label(self) -> &'static str {
        match self {
            Step::Preflight => "Memeriksa kesiapan",
            Step::Quit => "Menutup Claude",
            Step::ConfirmClean => "Memastikan Claude tertutup bersih",
            Step::Snapshot => "Membuat cadangan",
            Step::Identify => "Mengenali akun aktif",
            Step::Capture => "Menyimpan login akun aktif",
            Step::Restore => "Memasang login profil tujuan",
            Step::Clear => "Mengosongkan login (bukan Sign out)",
            Step::Mcp => "Menukar konfigurasi MCP",
            Step::CliDefault => "Mengatur akun Claude Code untuk terminal baru",
            Step::Launch => "Membuka Claude",
            Step::Verify => "Memverifikasi akun",
            Step::Done => "Selesai",
        }
    }

    /// Langkah yang mengubah file Claude (setelah ini tombol Batal dinonaktifkan).
    pub fn modifies_claude(self) -> bool {
        matches!(self, Step::Restore | Step::Clear | Step::Mcp)
    }

    pub const SWITCH_ORDER: [Step; 12] = [
        Step::Preflight,
        Step::Quit,
        Step::ConfirmClean,
        Step::Snapshot,
        Step::Identify,
        Step::Capture,
        Step::Restore,
        Step::Mcp,
        Step::CliDefault,
        Step::Launch,
        Step::Verify,
        Step::Done,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitDecision {
    Wait,
    ForceKill,
    Cancel,
}

/// Penerima progres engine (UI / CLI). Dipanggil dari thread engine.
pub trait Observer {
    fn step(&self, _step: Step, _detail: &str) {}
    fn warn(&self, _msg: &str) {}
    /// Claude tidak menutup dalam batas waktu: tunggu, paksa, atau batal.
    fn quit_timed_out(&self) -> QuitDecision {
        QuitDecision::Cancel
    }
    /// Dicek di antara langkah sebelum file Claude disentuh.
    fn cancelled(&self) -> bool {
        false
    }
}

pub struct NullObserver;
impl Observer for NullObserver {}

/// Rencana crash-injection untuk tes. Produksi: kosong.
#[derive(Clone, Default)]
pub struct FaultPlan {
    crash_at: Arc<Mutex<Option<String>>>,
    hits: Arc<Mutex<Vec<String>>>,
}

impl FaultPlan {
    pub fn crash_at(point: impl Into<String>) -> Self {
        FaultPlan {
            crash_at: Arc::new(Mutex::new(Some(point.into()))),
            hits: Default::default(),
        }
    }

    /// Semua titik yang dilewati (untuk menyusun matriks crash di tes).
    pub fn hits(&self) -> Vec<String> {
        self.hits.lock().expect("lock").clone()
    }
}

impl FaultHook for FaultPlan {
    fn hit(&self, point: &str) -> Result<(), EngineError> {
        self.hits.lock().expect("lock").push(point.to_string());
        let mut c = self.crash_at.lock().expect("lock");
        if c.as_deref() == Some(point) {
            *c = None;
            return Err(EngineError::InjectedCrash(point.to_string()));
        }
        Ok(())
    }
}

/// Instalasi + data dir + layout yang sedang dipakai.
#[derive(Clone, Debug)]
pub struct Target {
    pub install: ClaudeInstall,
    pub data_dir: PathBuf,
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifyOutcome {
    /// Claude menulis `bootSideSessions.accountUuid` = target.
    Verified,
    /// Batas waktu habis tanpa bukti (bukan berarti gagal).
    Unverified,
    /// Claude memuat akun lain.
    Mismatch(AccountUuid),
    /// Claude membuang login (token kemungkinan dicabut).
    LoggedOut,
    /// Claude tidak dibuka (setting `launch_after_switch = false`).
    Skipped,
}

#[derive(Clone, Debug)]
pub struct SwitchOutcome {
    pub switch_id: String,
    pub from: Option<ProfileId>,
    pub to: ProfileId,
    pub verify: VerifyOutcome,
    pub warnings: Vec<String>,
    /// Target sudah aktif; tidak ada file yang diubah.
    pub noop: bool,
}

#[derive(Clone, Debug)]
pub struct AddOutcome {
    pub previous: Option<ProfileId>,
    pub previous_uuid: Option<AccountUuid>,
    pub launched: bool,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveryOutcome {
    Nothing,
    Discarded,
    RolledBack,
    Completed(VerifyOutcome),
}

/// Ringkasan kondisi live untuk UI (tidak pernah gagal; error jadi teks).
#[derive(Clone, Debug, Default)]
pub struct LiveStatus {
    pub install: Option<ClaudeInstall>,
    pub data_dir: Option<PathBuf>,
    pub layout_id: Option<String>,
    pub live_uuid: Option<AccountUuid>,
    pub active_profile: Option<ProfileId>,
    pub running: bool,
    pub parallel_running: Vec<ProfileId>,
    pub guard_error: Option<String>,
    pub pending_recovery: bool,
    pub fingerprint: Option<Fingerprint>,
}

pub struct Engine<'a> {
    pub paths: &'a AppPaths,
    pub settings: &'a Settings,
    pub manifest: &'a AuthManifest,
    pub host: &'a dyn ClaudeHost,
    pub keys: &'a dyn KeyFingerprint,
    pub cli: Option<&'a dyn CliEnv>,
    pub secrets: Option<&'a dyn SecretStore>,
    pub platform: Platform,
    pub faults: FaultPlan,
    /// Interval polling (quit, verify, tunggu login).
    pub poll: Duration,
}

/// Status internal satu run, untuk cleanup saat error.
#[derive(Default)]
struct Run {
    journal: Option<Journal>,
    target: Option<Target>,
    snapshot: Option<PathBuf>,
    owner: Option<ProfileId>,
    /// File Claude mungkin setengah ditulis → rollback bila gagal.
    rollback_needed: bool,
    /// Restore selesai: file Claude konsisten dengan target.
    restored: bool,
    to: Option<ProfileId>,
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

impl<'a> Engine<'a> {
    pub fn new(
        paths: &'a AppPaths,
        settings: &'a Settings,
        manifest: &'a AuthManifest,
        host: &'a dyn ClaudeHost,
        keys: &'a dyn KeyFingerprint,
    ) -> Self {
        Engine {
            paths,
            settings,
            manifest,
            host,
            keys,
            cli: None,
            secrets: None,
            platform: Platform::current(),
            faults: FaultPlan::default(),
            poll: Duration::from_millis(500),
        }
    }

    // ------------------------------------------------------------------ resolve & guard

    /// Deteksi ulang instalasi dan pilih data dir + layout.
    pub fn resolve(&self) -> Result<Target, EngineError> {
        let installs = self.host.detect()?;
        let install = installs.into_iter().next().ok_or(GuardError::NoInstall)?;
        let data_dir = self
            .settings
            .data_dir_override
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| install.default_data_dir.clone());
        let layout = self
            .manifest
            .layout_for(self.platform, install.kind)
            .cloned()
            .ok_or_else(|| GuardError::NoLayout(install.kind.label().into()))?;
        Ok(Target {
            install,
            data_dir,
            layout,
        })
    }

    /// Compatibility guard (§17): versi dalam rentang, data dir ada, config terbaca.
    pub fn guard(&self, t: &Target) -> Result<(), GuardError> {
        if !t.data_dir.is_dir() {
            return Err(GuardError::NoDataDir(t.data_dir.clone()));
        }
        match t.install.semver() {
            Some(v) if !t.layout.version_ok(&v) && !self.settings.allow_untested_version => {
                return Err(GuardError::UntestedVersion {
                    version: v.to_string(),
                    range: t.layout.claude_version.to_string(),
                    layout: t.layout.id.clone(),
                });
            }
            None if !self.settings.allow_untested_version => {
                return Err(GuardError::UnknownVersion);
            }
            _ => {}
        }
        config::read_effective(&t.data_dir, &t.layout.minimal)
            .map_err(|e| GuardError::Config(e.to_string()))?;
        Ok(())
    }

    fn is_default_instance(&self, i: &ClaudeInstance, t: &Target) -> bool {
        // Fail-safe: instance tanpa --user-data-dir selalu dianggap default.
        match &i.data_dir {
            None => true,
            Some(d) => {
                fsutil::same_path(d, &t.data_dir)
                    || fsutil::same_path(d, &t.install.default_data_dir)
            }
        }
    }

    pub fn default_instances(&self, t: &Target) -> Result<Vec<ClaudeInstance>, EngineError> {
        Ok(self
            .host
            .instances(&t.install)?
            .into_iter()
            .filter(|i| self.is_default_instance(i, t))
            .collect())
    }

    fn ensure_not_running(&self, t: &Target) -> Result<(), EngineError> {
        if self.default_instances(t)?.is_empty() {
            Ok(())
        } else {
            Err(EngineError::ClaudeRunning)
        }
    }

    fn fingerprint(&self, data_dir: &Path) -> Option<Fingerprint> {
        match self.keys.fingerprint(data_dir) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("fingerprint kunci tidak terbaca: {e}");
                None
            }
        }
    }

    // ------------------------------------------------------------------ status

    pub fn status(&self, store: &ProfileStore) -> LiveStatus {
        let mut s = LiveStatus {
            pending_recovery: self.paths.switch_journal().exists(),
            ..Default::default()
        };
        let t = match self.resolve() {
            Ok(t) => t,
            Err(e) => {
                s.guard_error = Some(e.to_string());
                return s;
            }
        };
        if let Err(e) = self.guard(&t) {
            s.guard_error = Some(e.to_string());
        }
        if let Ok(eff) = config::read_effective(&t.data_dir, &t.layout.minimal) {
            s.live_uuid = eff.identity(&t.layout.minimal);
            s.active_profile = s
                .live_uuid
                .as_ref()
                .and_then(|u| store.find_by_uuid(u))
                .filter(|p| !p.is_parallel())
                .map(|p| p.id);
        }
        if let Ok(insts) = self.host.instances(&t.install) {
            s.running = insts.iter().any(|i| self.is_default_instance(i, &t));
            for p in store.list() {
                if let Some(dir) = p.parallel_dir()
                    && insts.iter().any(|i| {
                        i.data_dir
                            .as_ref()
                            .is_some_and(|d| fsutil::same_path(d, dir))
                    })
                {
                    s.parallel_running.push(p.id);
                }
            }
        }
        s.fingerprint = self.fingerprint(&t.data_dir);
        s.layout_id = Some(t.layout.id.clone());
        s.data_dir = Some(t.data_dir);
        s.install = Some(t.install);
        s
    }

    pub fn pending(&self) -> Result<Option<journal::Pending>, EngineError> {
        Ok(journal::read(&self.paths.switch_journal())?.and_then(|e| journal::analyze(&e)))
    }

    // ------------------------------------------------------------------ helper langkah

    fn begin_step(
        &self,
        run: &mut Run,
        step: Step,
        owner: Option<ProfileId>,
        obs: &dyn Observer,
    ) -> Result<(), EngineError> {
        obs.step(step, "");
        self.faults.hit(&format!("{step:?}:before"))?;
        if let Some(j) = run.journal.as_mut() {
            j.step(step, Phase::Intent, owner)?;
        }
        self.faults.hit(&format!("{step:?}:intent"))
    }

    fn end_step(&self, run: &mut Run, step: Step) -> Result<(), EngineError> {
        self.faults.hit(&format!("{step:?}:before_done"))?;
        if let Some(j) = run.journal.as_mut() {
            j.step(step, Phase::Done, None)?;
        }
        self.faults.hit(&format!("{step:?}:done"))
    }

    fn check_cancel(&self, obs: &dyn Observer) -> Result<(), EngineError> {
        if obs.cancelled() {
            Err(EngineError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Langkah Quit. Mengembalikan waktu mulai quit (ms) bila ada instance yang ditutup.
    fn quit_default(&self, t: &Target, obs: &dyn Observer) -> Result<Option<i64>, EngineError> {
        let insts = self.default_instances(t)?;
        if insts.is_empty() {
            return Ok(None);
        }
        obs.step(Step::Quit, "");
        let started = now_ms();
        self.quit_instances(t, &insts, obs)?;
        Ok(Some(started))
    }

    /// `None` = instance default; `Some(dir)` = instance dengan `--user-data-dir` lain.
    fn instance_key(&self, i: &ClaudeInstance, t: &Target) -> Option<PathBuf> {
        if self.is_default_instance(i, t) {
            None
        } else {
            i.data_dir.clone()
        }
    }

    /// Tutup instance dengan sopan (keputusan saat timeout lewat `obs`), lalu tunggu
    /// sampai semua prosesnya keluar.
    pub(crate) fn quit_instances(
        &self,
        t: &Target,
        insts: &[ClaudeInstance],
        obs: &dyn Observer,
    ) -> Result<(), EngineError> {
        let timeout = Duration::from_secs(self.settings.quit_timeout_secs);
        for inst in insts {
            loop {
                match self.host.quit_gracefully(&t.install, inst, timeout)? {
                    QuitOutcome::Exited => break,
                    QuitOutcome::TimedOut => match obs.quit_timed_out() {
                        QuitDecision::Wait => continue,
                        QuitDecision::ForceKill => {
                            obs.warn("Claude ditutup paksa");
                            self.host.force_kill(inst)?;
                            break;
                        }
                        QuitDecision::Cancel => return Err(EngineError::Cancelled),
                    },
                }
            }
        }
        // Tunggu seluruh proses keluar (dicocokkan per data dir, bukan PID).
        let keys: Vec<Option<PathBuf>> = insts.iter().map(|i| self.instance_key(i, t)).collect();
        let same = |a: &Option<PathBuf>, b: &Option<PathBuf>| match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => fsutil::same_path(a, b),
            _ => false,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while self
            .host
            .instances(&t.install)?
            .iter()
            .any(|i| keys.iter().any(|k| same(k, &self.instance_key(i, t))))
        {
            if Instant::now() > deadline {
                return Err(EngineError::QuitTimeout);
            }
            std::thread::sleep(self.poll);
        }
        Ok(())
    }

    /// Langkah ConfirmClean.
    fn confirm_clean(&self, t: &Target, quit_started: Option<i64>) -> Result<(), EngineError> {
        self.ensure_not_running(t)?;
        let eff = config::read_effective(&t.data_dir, &t.layout.minimal)?;
        if let (Some(started), Some(q)) = (
            quit_started,
            config::quit_cleanup(&eff.map, &t.layout.verify.clean_quit_field),
        ) && q.for_update
            && q.quit_epoch_ms.is_none_or(|ms| ms >= started - 5_000)
        {
            return Err(EngineError::UpdateInProgress);
        }
        vault::check_clean(&t.data_dir, &t.layout)?;
        Ok(())
    }

    fn begin_journal(
        &self,
        run: &mut Run,
        t: &Target,
        op: OpKind,
        to: Option<ProfileId>,
        live: Option<&AccountUuid>,
        obs: &dyn Observer,
    ) -> Result<(), EngineError> {
        let switch_id = uuid::Uuid::new_v4().simple().to_string();
        let snap_dir = self
            .paths
            .backups_dir()
            .join(backup::snapshot_dir_name(Utc::now(), &switch_id));
        run.journal = Some(Journal::create(
            &self.paths.switch_journal(),
            Entry::Begin {
                switch_id: switch_id.clone(),
                op,
                to,
                data_dir: t.data_dir.clone(),
                layout_id: t.layout.id.clone(),
                snapshot: snap_dir.clone(),
                ts: Utc::now(),
            },
        )?);
        run.snapshot = Some(snap_dir.clone());
        self.begin_step(run, Step::Snapshot, None, obs)?;
        backup::take(
            &t.data_dir,
            &t.layout,
            self.settings.auth_tier,
            &switch_id,
            live.map(AccountUuid::short),
            &snap_dir,
        )?;
        self.end_step(run, Step::Snapshot)
    }

    /// Identify + Capture. Mengembalikan pemilik akun live (bila ada).
    fn identify_and_capture(
        &self,
        store: &mut ProfileStore,
        run: &mut Run,
        t: &Target,
        fp: Option<&Fingerprint>,
        warnings: &mut Vec<String>,
        obs: &dyn Observer,
    ) -> Result<Option<Profile>, EngineError> {
        self.begin_step(run, Step::Identify, None, obs)?;
        let eff = config::read_effective(&t.data_dir, &t.layout.minimal)?;
        let live = eff.identity(&t.layout.minimal);
        let owner: Option<ProfileId> = match &live {
            Some(u) => match store.find_by_uuid(u) {
                Some(p) if p.is_parallel() => {
                    let msg = format!(
                        "akun {} juga dipakai profil paralel \"{}\"; login di instance default tidak disimpan",
                        u.short(),
                        p.name
                    );
                    obs.warn(&msg);
                    warnings.push(msg);
                    None
                }
                Some(p) => Some(p.id),
                None => {
                    let id = store.create_unsaved(u.clone())?;
                    let msg = "akun aktif belum tersimpan; disimpan sebagai profil baru (beri nama nanti)".to_string();
                    obs.warn(&msg);
                    warnings.push(msg);
                    Some(id)
                }
            },
            None => {
                if let Some(last) = store.last_used().map(|p| p.id) {
                    store.set_status(last, ProfileStatus::NeedsLogin)?;
                    let msg =
                        "Claude sedang logout; profil terakhir ditandai perlu login".to_string();
                    obs.warn(&msg);
                    warnings.push(msg);
                }
                None
            }
        };
        run.owner = owner;
        self.end_step(run, Step::Identify)?;

        let Some(owner_id) = owner else {
            return Ok(None);
        };
        self.begin_step(run, Step::Capture, Some(owner_id), obs)?;
        let ctx = CaptureCtx {
            claude_version: t.install.version.clone(),
            fingerprint: fp.cloned(),
        };
        let meta = vault::capture(
            &t.data_dir,
            &t.layout,
            self.settings.auth_tier,
            &ctx,
            &self.paths.vault(owner_id),
            &self.faults,
        )?;
        store.update(owner_id, |p| {
            p.captured_at = Some(meta.captured_at);
            p.key_fingerprint = fp.cloned().or(p.key_fingerprint.take());
            if matches!(
                p.status,
                ProfileStatus::NeedsLogin | ProfileStatus::Broken { .. }
            ) {
                p.status = ProfileStatus::Ready;
            }
        })?;
        if let Some(u) = &live {
            for f in crate::drift::scan(&t.data_dir, &t.layout, u) {
                let msg = format!(
                    "UUID akun juga ditemukan di file yang tidak dikelola: {f} (lihat `mca doctor`)"
                );
                tracing::warn!("{msg}");
                warnings.push(msg);
            }
        }
        self.end_step(run, Step::Capture)?;
        Ok(store.get(owner_id).cloned())
    }

    fn launch_default(&self, t: &Target) -> Result<(), EngineError> {
        // Path exe bisa berubah setelah update: detect ulang.
        let installs = self.host.detect()?;
        let install = installs
            .iter()
            .find(|i| i.kind == t.install.kind)
            .or(installs.first())
            .cloned()
            .ok_or(GuardError::NoInstall)?;
        self.ensure_not_running(t)?;
        self.host.launch(&install, None)?;
        Ok(())
    }

    /// Tunggu bukti tulisan Claude sendiri (bukan `lastKnownAccountUuid` yang kita tulis).
    pub fn verify(
        &self,
        t: &Target,
        expected: &AccountUuid,
        written_digest: &str,
    ) -> VerifyOutcome {
        let deadline = Instant::now() + Duration::from_secs(self.settings.verify_timeout_secs);
        let mut last_identity_missing = false;
        loop {
            if config::live_digest(&t.data_dir, &t.layout.minimal) != written_digest
                && let Ok(eff) = config::read_effective(&t.data_dir, &t.layout.minimal)
            {
                let seen = config::verify_uuids(&eff.map, &t.layout.verify.fields);
                if seen.contains(expected) {
                    return VerifyOutcome::Verified;
                }
                match eff.identity(&t.layout.minimal) {
                    Some(u) if &u != expected => return VerifyOutcome::Mismatch(u),
                    Some(_) => last_identity_missing = false,
                    None => last_identity_missing = true,
                }
            }
            if Instant::now() >= deadline {
                return if last_identity_missing {
                    VerifyOutcome::LoggedOut
                } else {
                    VerifyOutcome::Unverified
                };
            }
            std::thread::sleep(self.poll);
        }
    }

    // ------------------------------------------------------------------ switch

    /// Switch akun Claude Desktop (mode Swap) ke profil `to`.
    pub fn switch_to(
        &self,
        store: &mut ProfileStore,
        to: ProfileId,
        obs: &dyn Observer,
    ) -> Result<SwitchOutcome, EngineError> {
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        if self.paths.switch_journal().exists() {
            return Err(EngineError::PendingRecovery);
        }
        let mut run = Run {
            to: Some(to),
            ..Default::default()
        };
        match self.switch_inner(store, to, obs, &mut run) {
            Ok(o) => Ok(o),
            Err(e) if e.is_injected_crash() => Err(e),
            Err(e) => Err(self.cleanup_after_error(store, run, e, obs)),
        }
    }

    fn switch_inner(
        &self,
        store: &mut ProfileStore,
        to: ProfileId,
        obs: &dyn Observer,
        run: &mut Run,
    ) -> Result<SwitchOutcome, EngineError> {
        // 0. Preflight
        obs.step(Step::Preflight, "");
        let t = self.resolve()?;
        self.guard(&t)?;
        let target = store.require(to)?.clone();
        if target.is_parallel() {
            return Err(EngineError::TargetIsParallel(target.name));
        }
        if matches!(
            target.status,
            ProfileStatus::NeedsLogin | ProfileStatus::Broken { .. }
        ) {
            return Err(EngineError::TargetNotReady {
                name: target.name,
                status: target.status.label().into(),
            });
        }
        let fp = self.fingerprint(&t.data_dir);
        let eff = config::read_effective(&t.data_dir, &t.layout.minimal)?;
        let live = eff.identity(&t.layout.minimal);
        let mut warnings = Vec::new();

        if live.is_some() && live == target.account_uuid {
            // Target sudah aktif: cukup pastikan Claude terbuka.
            if self.settings.launch_after_switch && self.default_instances(&t)?.is_empty() {
                obs.step(Step::Launch, "");
                self.launch_default(&t)?;
            }
            store.mark_used(to)?;
            obs.step(Step::Done, "");
            return Ok(SwitchOutcome {
                switch_id: String::new(),
                from: Some(to),
                to,
                verify: VerifyOutcome::Skipped,
                warnings,
                noop: true,
            });
        }
        if !store.has_vault(to) {
            return Err(EngineError::NoCapture(target.name));
        }
        if let (Some(saved), Some(now)) = (&target.key_fingerprint, &fp)
            && saved != now
        {
            store.set_status(to, ProfileStatus::NeedsLogin)?;
            return Err(EngineError::FingerprintMismatch(target.name));
        }
        run.target = Some(t.clone());
        self.check_cancel(obs)?;

        // 1. Quit
        let quit_started = self
            .quit_default(&t, obs)
            .map_err(|e| EngineError::at(Step::Quit, e))?;
        self.check_cancel(obs)?;

        // 2. ConfirmClean
        obs.step(Step::ConfirmClean, "");
        self.confirm_clean(&t, quit_started)?;

        // 3. Snapshot (+ journal)
        let eff = config::read_effective(&t.data_dir, &t.layout.minimal)?;
        let live = eff.identity(&t.layout.minimal);
        self.begin_journal(run, &t, OpKind::Switch, Some(to), live.as_ref(), obs)?;

        // 4–5. Identify + Capture
        let owner = self.identify_and_capture(store, run, &t, fp.as_ref(), &mut warnings, obs)?;
        self.check_cancel(obs)?;

        // 6. Restore — mulai dari sini file Claude berubah.
        self.ensure_not_running(&t)?;
        run.rollback_needed = true;
        self.begin_step(run, Step::Restore, None, obs)?;
        vault::restore(&self.paths.vault(to), &t.data_dir, &t.layout, &self.faults)
            .map_err(|e| EngineError::at(Step::Restore, e))?;
        self.end_step(run, Step::Restore)?;

        // 7. MCP
        if mcp::switch_needed(owner.as_ref(), &target) {
            self.ensure_not_running(&t)?;
            self.begin_step(run, Step::Mcp, None, obs)?;
            mcp::switch(self.paths, &t.data_dir, owner.as_ref(), &target)
                .map_err(|e| EngineError::at(Step::Mcp, e))?;
            self.end_step(run, Step::Mcp)?;
        }
        run.rollback_needed = false;
        run.restored = true;
        let written = config::live_digest(&t.data_dir, &t.layout.minimal);

        // 8. CliDefault (gagal = peringatan saja)
        self.cli_default(run, owner.as_ref(), &target, &mut warnings, obs)?;

        // 9. Launch — tidak ada rollback setelah ini.
        let mut verify = VerifyOutcome::Skipped;
        if self.settings.launch_after_switch {
            self.begin_step(run, Step::Launch, None, obs)?;
            self.launch_default(&t)
                .map_err(|e| EngineError::at(Step::Launch, e))?;
            self.end_step(run, Step::Launch)?;

            // 10. Verify
            if let Some(expected) = &target.account_uuid {
                obs.step(Step::Verify, "");
                verify = self.verify(&t, expected, &written);
            }
        }

        // 11. Done
        self.finish_target(store, to, &verify, obs)?;
        if let Some(j) = run.journal.take() {
            j.finish()?;
        }
        if let Err(e) = backup::prune(&self.paths.backups_dir(), self.settings.backup_keep, None) {
            warnings.push(format!("gagal merapikan backup: {e}"));
        }
        obs.step(Step::Done, "");
        Ok(SwitchOutcome {
            switch_id: run
                .snapshot
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            from: owner.map(|o| o.id),
            to,
            verify,
            warnings,
            noop: false,
        })
    }

    fn cli_default(
        &self,
        run: &mut Run,
        owner: Option<&Profile>,
        target: &Profile,
        warnings: &mut Vec<String>,
        obs: &dyn Observer,
    ) -> Result<(), EngineError> {
        let Some(cli) = self.cli else {
            return Ok(());
        };
        let wants_swap = matches!(target.cli, crate::model::CliLink::GlobalSwap)
            || owner.is_some_and(|o| matches!(o.cli, crate::model::CliLink::GlobalSwap));
        if !self.settings.cli_follows_active_profile && !wants_swap {
            return Ok(());
        }
        self.begin_step(run, Step::CliDefault, None, obs)?;
        let res = crate::cli::apply_on_switch(
            self.paths,
            self.settings,
            cli,
            self.secrets,
            owner,
            target,
        );
        if let Err(e) = res {
            let msg = format!("akun Claude Code tidak diubah: {e}");
            obs.warn(&msg);
            warnings.push(msg);
        }
        self.end_step(run, Step::CliDefault)
    }

    fn finish_target(
        &self,
        store: &mut ProfileStore,
        to: ProfileId,
        verify: &VerifyOutcome,
        obs: &dyn Observer,
    ) -> Result<(), EngineError> {
        store.mark_used(to)?;
        match verify {
            VerifyOutcome::Mismatch(u) => {
                let reason = format!("Claude memuat akun lain ({})", u.short());
                obs.warn(&reason);
                store.set_status(to, ProfileStatus::Broken { reason })?;
            }
            VerifyOutcome::LoggedOut => {
                obs.warn("Claude meminta login ulang untuk profil ini");
                store.set_status(to, ProfileStatus::NeedsLogin)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Cleanup setelah error (bukan crash): rollback bila file Claude setengah ditulis.
    fn cleanup_after_error(
        &self,
        store: &mut ProfileStore,
        mut run: Run,
        err: EngineError,
        obs: &dyn Observer,
    ) -> EngineError {
        if let Some(owner) = run.owner {
            let _ = vault::repair(&self.paths.vault(owner));
        }
        if run.rollback_needed {
            let (Some(snap), Some(t)) = (&run.snapshot, &run.target) else {
                return err;
            };
            obs.warn("mengembalikan file Claude dari cadangan");
            match backup::restore(snap, &t.data_dir) {
                Ok(()) => {
                    if let Some(j) = run.journal.take() {
                        let _ = j.finish();
                    }
                    EngineError::RolledBack(Box::new(err))
                }
                // Journal dibiarkan: pemulihan akan mencoba lagi.
                Err(e) => EngineError::Other(format!(
                    "{err}; rollback juga gagal: {e}. Jalankan `mca recover`"
                )),
            }
        } else {
            if run.restored
                && let Some(to) = run.to
            {
                let _ = store.mark_used(to);
            }
            if let Some(j) = run.journal.take() {
                let _ = j.finish();
            }
            err
        }
    }

    // ------------------------------------------------------------------ tambah akun

    /// Tambah akun (§9): capture akun aktif → kosongkan login (bukan Sign out) → buka Claude.
    /// Setelah ini panggil [`Engine::wait_for_login`] lalu [`Engine::register_login`].
    pub fn add_account(
        &self,
        store: &mut ProfileStore,
        obs: &dyn Observer,
    ) -> Result<AddOutcome, EngineError> {
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        if self.paths.switch_journal().exists() {
            return Err(EngineError::PendingRecovery);
        }
        let mut run = Run::default();
        match self.add_inner(store, obs, &mut run) {
            Ok(o) => Ok(o),
            Err(e) if e.is_injected_crash() => Err(e),
            Err(e) => Err(self.cleanup_after_error(store, run, e, obs)),
        }
    }

    fn add_inner(
        &self,
        store: &mut ProfileStore,
        obs: &dyn Observer,
        run: &mut Run,
    ) -> Result<AddOutcome, EngineError> {
        obs.step(Step::Preflight, "");
        let t = self.resolve()?;
        self.guard(&t)?;
        let fp = self.fingerprint(&t.data_dir);
        run.target = Some(t.clone());
        let quit_started = self.quit_default(&t, obs)?;
        obs.step(Step::ConfirmClean, "");
        self.confirm_clean(&t, quit_started)?;
        let eff = config::read_effective(&t.data_dir, &t.layout.minimal)?;
        let live = eff.identity(&t.layout.minimal);
        self.begin_journal(run, &t, OpKind::AddAccount, None, live.as_ref(), obs)?;
        let mut warnings = Vec::new();
        let owner = self.identify_and_capture(store, run, &t, fp.as_ref(), &mut warnings, obs)?;

        self.ensure_not_running(&t)?;
        run.rollback_needed = true;
        self.begin_step(run, Step::Clear, None, obs)?;
        vault::clear(&t.data_dir, &t.layout, self.settings.auth_tier)?;
        self.end_step(run, Step::Clear)?;
        run.rollback_needed = false;
        run.restored = true;

        self.begin_step(run, Step::Launch, None, obs)?;
        self.launch_default(&t)?;
        self.end_step(run, Step::Launch)?;
        if let Some(j) = run.journal.take() {
            j.finish()?;
        }
        obs.step(Step::Done, "");
        Ok(AddOutcome {
            previous: owner.map(|o| o.id),
            previous_uuid: live,
            launched: true,
            warnings,
        })
    }

    /// Tunggu sampai Claude memuat akun baru (UUID live muncul dan berbeda dari `previous`).
    pub fn wait_for_login(
        &self,
        previous: Option<&AccountUuid>,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Option<AccountUuid>, EngineError> {
        let t = self.resolve()?;
        self.wait_for_login_at(&t.data_dir, previous, timeout, cancel)
    }

    /// Seperti [`Engine::wait_for_login`], untuk data dir tertentu (profil Launcher).
    pub fn wait_for_login_at(
        &self,
        data_dir: &Path,
        previous: Option<&AccountUuid>,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Option<AccountUuid>, EngineError> {
        let t = self.resolve()?;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
            if let Ok(eff) = config::read_effective(data_dir, &t.layout.minimal)
                && let Some(u) = eff.identity(&t.layout.minimal)
                && Some(&u) != previous
            {
                return Ok(Some(u));
            }
            std::thread::sleep(self.poll);
        }
        Ok(None)
    }

    /// Simpan akun yang baru login sebagai profil (atau aktifkan profil yang sudah ada).
    pub fn register_login(
        &self,
        store: &mut ProfileStore,
        uuid: AccountUuid,
        name: &str,
        color: Option<ProfileColor>,
    ) -> Result<ProfileId, EngineError> {
        if let Some(existing) = store.find_by_uuid(&uuid).map(|p| p.id) {
            store.update(existing, |p| {
                if p.status == ProfileStatus::Unsaved && !name.trim().is_empty() {
                    p.name = name.trim().to_string();
                }
                p.status = ProfileStatus::Ready;
                p.last_used_at = Some(Utc::now());
            })?;
            return Ok(existing);
        }
        let id = store.create(name, color, Some(uuid))?;
        let t = self.resolve().ok();
        let fp = t.as_ref().and_then(|t| self.fingerprint(&t.data_dir));
        store.update(id, |p| {
            p.last_used_at = Some(Utc::now());
            p.key_fingerprint = fp;
        })?;
        Ok(id)
    }

    /// Onboarding: simpan akun yang sedang login di Claude sebagai profil. Bila Claude
    /// tertutup, login langsung di-capture; kalau tidak, capture terjadi saat switch berikutnya.
    pub fn adopt_live(
        &self,
        store: &mut ProfileStore,
        name: &str,
        color: Option<ProfileColor>,
    ) -> Result<ProfileId, EngineError> {
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        let t = self.resolve()?;
        self.guard(&t)?;
        let eff = config::read_effective(&t.data_dir, &t.layout.minimal)?;
        let uuid = eff.identity(&t.layout.minimal).ok_or_else(|| {
            EngineError::Other("Claude belum login. Login dulu di Claude Desktop".into())
        })?;
        let id = match store.find_by_uuid(&uuid).map(|p| p.id) {
            Some(id) => {
                store.update(id, |p| {
                    p.name = name.trim().to_string();
                    if let Some(c) = color {
                        p.color = c;
                    }
                    if p.status == ProfileStatus::Unsaved {
                        p.status = ProfileStatus::Ready;
                    }
                })?;
                id
            }
            None => store.create(name, color, Some(uuid))?,
        };
        let fp = self.fingerprint(&t.data_dir);
        store.update(id, |p| {
            p.last_used_at = Some(Utc::now());
            p.key_fingerprint = fp.clone();
        })?;
        if self.default_instances(&t)?.is_empty()
            && vault::check_clean(&t.data_dir, &t.layout).is_ok()
        {
            let meta = vault::capture(
                &t.data_dir,
                &t.layout,
                self.settings.auth_tier,
                &CaptureCtx {
                    claude_version: t.install.version.clone(),
                    fingerprint: fp,
                },
                &self.paths.vault(id),
                &self.faults,
            )?;
            store.update(id, |p| p.captured_at = Some(meta.captured_at))?;
        }
        Ok(id)
    }

    // ------------------------------------------------------------------ pemulihan

    /// Pulihkan switch yang terputus (§8.7).
    pub fn recover(
        &self,
        store: &mut ProfileStore,
        obs: &dyn Observer,
    ) -> Result<RecoveryOutcome, EngineError> {
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        for p in store.list() {
            let _ = vault::repair(&self.paths.vault(p.id));
        }
        let path = self.paths.switch_journal();
        let Some(entries) = journal::read(&path)? else {
            return Ok(RecoveryOutcome::Nothing);
        };
        let Some(pending) = journal::analyze(&entries) else {
            // Journal tanpa Begin: belum ada yang terjadi.
            fsutil::remove_file_if_exists(&path)?;
            return Ok(RecoveryOutcome::Discarded);
        };
        let layout = self
            .manifest
            .layout_by_id(&pending.layout_id)
            .cloned()
            .ok_or_else(|| GuardError::NoLayout(pending.layout_id.clone()))?;
        match pending.plan {
            RecoveryPlan::Discard => {
                fsutil::remove_file_if_exists(&path)?;
                Ok(RecoveryOutcome::Discarded)
            }
            RecoveryPlan::Rollback => {
                // Jangan menulis selama Claude hidup.
                if let Ok(t) = self.resolve()
                    && !self.default_instances(&t)?.is_empty()
                {
                    return Err(EngineError::ClaudeRunning);
                }
                obs.warn(
                    "switch sebelumnya terputus saat menulis file; mengembalikan dari cadangan",
                );
                backup::restore(&pending.snapshot, &pending.data_dir)?;
                fsutil::remove_file_if_exists(&path)?;
                Ok(RecoveryOutcome::RolledBack)
            }
            RecoveryPlan::Forward => {
                let mut journal = Journal::open_existing(&path)?;
                let t = Target {
                    install: self.resolve()?.install,
                    data_dir: pending.data_dir.clone(),
                    layout,
                };
                let target = pending.to.and_then(|id| store.get(id).cloned());
                let launched_before = matches!(
                    pending.last_step,
                    Some((Step::Launch, Phase::Done)) | Some((Step::Verify, _))
                );
                let written = config::live_digest(&t.data_dir, &t.layout.minimal);
                let mut verify = VerifyOutcome::Skipped;
                if self.settings.launch_after_switch {
                    if self.default_instances(&t)?.is_empty() {
                        journal.step(Step::Launch, Phase::Intent, None)?;
                        self.launch_default(&t)?;
                        journal.step(Step::Launch, Phase::Done, None)?;
                    }
                    if let Some(expected) = target.as_ref().and_then(|p| p.account_uuid.clone()) {
                        obs.step(Step::Verify, "");
                        verify = if launched_before {
                            // Claude mungkin sudah menulis bukti sebelum crash: cek tanpa syarat digest.
                            self.verify(&t, &expected, "")
                        } else {
                            self.verify(&t, &expected, &written)
                        };
                    }
                }
                if let Some(p) = &target {
                    self.finish_target(store, p.id, &verify, obs)?;
                }
                journal.finish()?;
                Ok(RecoveryOutcome::Completed(verify))
            }
        }
    }
}

/// Flag batal yang bisa dibagi antar thread.
#[derive(Clone, Default)]
pub struct CancelFlag(pub Arc<AtomicBool>);

impl CancelFlag {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
