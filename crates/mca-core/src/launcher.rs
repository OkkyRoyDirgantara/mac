//! Mode Launcher, default sejak ADR-0005 (`docs/adr/0005-launcher-sebagai-mode-default.md`).
//!
//! Setiap akun punya folder data Claude sendiri (`instances/<id>`) dan dibuka oleh
//! aplikasi dengan `--user-data-dir`. File login **tidak pernah** ditukar, sehingga
//! tidak bergantung pada format penyimpanan login Claude. Akun utama tetap di folder
//! default (yang dibuka Start menu / Dock).
//!
//! Secara internal profil Launcher adalah profil `ProfileMode::Parallel`; bedanya hanya
//! opsi `parallel.one_at_a_time`: membuka satu profil menutup Claude milik profil lain.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;

use crate::config;
use crate::engine::{Engine, Observer, Step, Target};
use crate::error::EngineError;
use crate::fsutil;
use crate::host::ClaudeInstance;
use crate::lock::SwitchLock;
use crate::model::{AccountUuid, CliLink, Profile, ProfileId, ProfileStatus};
use crate::store::ProfileStore;

/// Instance yang dibiarkan hidup oleh [`Engine::close_others`].
#[derive(Clone, Copy, Debug)]
pub enum Keep<'a> {
    /// Claude utama (folder default).
    Default,
    /// Instance dengan data dir ini.
    Dir(&'a Path),
}

#[derive(Debug, Default)]
pub struct OpenOutcome {
    /// Jumlah instance lain yang ditutup.
    pub closed: usize,
    /// Instance profil sudah berjalan (hanya dibawa ke depan).
    pub already_running: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LauncherLogin {
    /// Login baru tersimpan di profil.
    Saved(AccountUuid),
    /// Akun yang sama sudah punya profil; profil baru dihapus.
    Duplicate { existing: String },
}

/// Nama sementara profil yang menunggu login.
pub const NEW_ACCOUNT_NAME: &str = "Akun baru";

impl Engine<'_> {
    /// Instance Claude yang **bukan** `keep`: instance default dan instance di folder
    /// profil Launcher. Instance `--user-data-dir` asing (alat lain) tidak disentuh.
    pub fn other_instances(
        &self,
        store: &ProfileStore,
        t: &Target,
        keep: Keep<'_>,
    ) -> Result<Vec<ClaudeInstance>, EngineError> {
        let dirs: Vec<&PathBuf> = store
            .list()
            .iter()
            .filter_map(Profile::parallel_dir)
            .collect();
        let defaults = self.default_instances(t)?;
        let is_default = |i: &ClaudeInstance| defaults.iter().any(|d| d.pid == i.pid);
        Ok(self
            .host
            .instances(&t.install)?
            .into_iter()
            .filter(|i| {
                if is_default(i) {
                    return !matches!(keep, Keep::Default);
                }
                let Some(d) = &i.data_dir else {
                    return false;
                };
                let ours = dirs.iter().any(|x| fsutil::same_path(x, d));
                let kept = matches!(keep, Keep::Dir(k) if fsutil::same_path(k, d));
                ours && !kept
            })
            .collect())
    }

    /// Tutup Claude milik profil lain (tanpa menyentuh file). Mengembalikan jumlahnya.
    pub fn close_others(
        &self,
        store: &ProfileStore,
        keep: Keep<'_>,
        obs: &dyn Observer,
    ) -> Result<usize, EngineError> {
        let t = self.resolve()?;
        let others = self.other_instances(store, &t, keep)?;
        if others.is_empty() {
            return Ok(0);
        }
        obs.step(Step::Quit, "");
        self.quit_instances(&t, &others, obs)?;
        Ok(others.len())
    }

    /// Sebelum switch mode Swap: bila `one_at_a_time`, tutup instance Launcher yang berjalan.
    pub fn close_launchers_for_swap(
        &self,
        store: &ProfileStore,
        obs: &dyn Observer,
    ) -> Result<usize, EngineError> {
        if !self.settings.parallel.one_at_a_time {
            return Ok(0);
        }
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        self.close_others(store, Keep::Default, obs)
    }

    /// Buka profil Launcher. Bila `one_at_a_time`, Claude profil lain ditutup dulu.
    /// Instance yang sudah berjalan dibawa ke depan (Claude meneruskan peluncuran kedua
    /// ke jendela yang ada).
    pub fn open_profile(
        &self,
        store: &mut ProfileStore,
        id: ProfileId,
        obs: &dyn Observer,
    ) -> Result<OpenOutcome, EngineError> {
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        obs.step(Step::Preflight, "");
        let t = self.resolve()?;
        self.parallel_supported(&t)?;
        let p = store.require(id)?.clone();
        let dir = p.parallel_dir().cloned().ok_or_else(|| {
            EngineError::Other(format!("profil \"{}\" memakai folder utama (Swap)", p.name))
        })?;
        self.ensure_one_place(&t, &dir)?;
        let mut out = OpenOutcome::default();
        if self.settings.parallel.one_at_a_time {
            out.closed = self.close_others(store, Keep::Dir(&dir), obs)?;
        }
        out.already_running = !self.instances_of(&t, &dir)?.is_empty();
        self.cli_follow(&p, &mut out.warnings, obs);
        obs.step(Step::Launch, "");
        std::fs::create_dir_all(&dir)?;
        self.host.launch(&t.install, Some(&dir))?;
        store.mark_used(id)?;
        obs.step(Step::Done, "");
        Ok(out)
    }

    /// Tambah akun mode Launcher: profil baru dengan folder sendiri, lalu Claude dibuka di
    /// folder itu tanpa login. Lanjutkan dengan [`Engine::wait_for_login_at`] dan
    /// [`Engine::finish_launcher_login`].
    pub fn add_launcher_account(
        &self,
        store: &mut ProfileStore,
        obs: &dyn Observer,
    ) -> Result<ProfileId, EngineError> {
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        obs.step(Step::Preflight, "");
        let name = unique_name(store, NEW_ACCOUNT_NAME);
        let id = self.create_parallel_profile(store, &name)?;
        let dir = store
            .require(id)?
            .parallel_dir()
            .cloned()
            .ok_or_else(|| EngineError::Other("folder profil baru tidak tercatat".into()))?;
        let t = self.resolve()?;
        if self.settings.parallel.one_at_a_time {
            self.close_others(store, Keep::Dir(&dir), obs)?;
        }
        obs.step(Step::Launch, "");
        self.host.launch(&t.install, Some(&dir))?;
        store.mark_used(id)?;
        Ok(id)
    }

    /// Setelah login terdeteksi di folder profil Launcher: catat akunnya. Bila akun itu
    /// sudah punya profil lain, instance baru ditutup dan profil barunya dihapus
    /// (satu akun satu tempat).
    pub fn finish_launcher_login(
        &self,
        store: &mut ProfileStore,
        id: ProfileId,
        obs: &dyn Observer,
    ) -> Result<LauncherLogin, EngineError> {
        let t = self.resolve()?;
        let p = store.require(id)?.clone();
        let dir = p
            .parallel_dir()
            .cloned()
            .ok_or_else(|| EngineError::Other(format!("profil \"{}\" bukan Launcher", p.name)))?;
        let uuid = config::read_effective(&dir, &t.layout.minimal)?
            .identity(&t.layout.minimal)
            .ok_or_else(|| EngineError::Other("belum ada login di jendela Claude itu".into()))?;
        if let Some(other) = store.find_by_uuid(&uuid).filter(|o| o.id != id) {
            let existing = other.name.clone();
            self.discard_launcher_profile(store, id, obs)?;
            return Ok(LauncherLogin::Duplicate { existing });
        }
        let fp = self.keys.fingerprint(&dir).ok().flatten();
        store.update(id, |p| {
            p.account_uuid = Some(uuid.clone());
            p.status = ProfileStatus::Ready;
            p.key_fingerprint = fp;
            p.last_used_at = Some(Utc::now());
        })?;
        Ok(LauncherLogin::Saved(uuid))
    }

    /// Hapus profil Launcher beserta foldernya (Claude di folder itu ditutup dulu).
    pub fn discard_launcher_profile(
        &self,
        store: &mut ProfileStore,
        id: ProfileId,
        obs: &dyn Observer,
    ) -> Result<(), EngineError> {
        let t = self.resolve()?;
        let p = store.require(id)?.clone();
        if let Some(dir) = p.parallel_dir() {
            let running = self.instances_of(&t, dir)?;
            if !running.is_empty() {
                self.quit_instances(&t, &running, obs)?;
            }
            fsutil::remove_dir_if_exists(dir)?;
        }
        store.delete(id)?;
        Ok(())
    }

    /// Selaraskan `account_uuid` / status profil Launcher dengan isi foldernya (login atau
    /// logout yang dilakukan di jendela Claude). Dipanggil berkala oleh aplikasi.
    /// Mengembalikan `true` bila ada profil yang berubah.
    pub fn sync_launcher_identities(&self, store: &mut ProfileStore) -> Result<bool, EngineError> {
        let t = self.resolve()?;
        let mut changed = false;
        for p in store.list().to_vec() {
            let Some(dir) = p.parallel_dir() else {
                continue;
            };
            if !dir.is_dir() {
                continue;
            }
            let Ok(eff) = config::read_effective(dir, &t.layout.minimal) else {
                continue;
            };
            let uuid = eff.identity(&t.layout.minimal);
            let want = match (&uuid, &p.status) {
                (Some(_), ProfileStatus::Broken { .. }) if uuid == p.account_uuid => continue,
                (Some(_), _) => ProfileStatus::Ready,
                (None, _) => ProfileStatus::NeedsLogin,
            };
            // Logout tidak menghapus akun yang pernah tercatat.
            let next_uuid = uuid.clone().or_else(|| p.account_uuid.clone());
            if next_uuid == p.account_uuid && want == p.status {
                continue;
            }
            let dup = uuid
                .as_ref()
                .and_then(|u| store.find_by_uuid(u))
                .filter(|o| o.id != p.id)
                .map(|o| o.name.clone());
            match dup {
                Some(other) => {
                    let status = ProfileStatus::Broken {
                        reason: format!("login di folder ini sama dengan profil \"{other}\""),
                    };
                    if p.status != status {
                        store.set_status(p.id, status)?;
                        changed = true;
                    }
                }
                None => {
                    store.update(p.id, |x| {
                        x.account_uuid = next_uuid;
                        x.status = want;
                    })?;
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    /// Satu akun satu tempat: tolak bila akun di `dir` sedang live di folder utama.
    pub(crate) fn ensure_one_place(&self, t: &Target, dir: &Path) -> Result<(), EngineError> {
        let live =
            config::read_effective(&t.data_dir, &t.layout.minimal)?.identity(&t.layout.minimal);
        let mine = config::read_effective(dir, &t.layout.minimal)?.identity(&t.layout.minimal);
        if mine.is_some() && live == mine {
            return Err(EngineError::Other(
                "akun yang sama sedang aktif di Claude utama; pindahkan Claude utama ke profil lain dulu".into(),
            ));
        }
        Ok(())
    }

    /// "Terminal baru memakai akun Claude Code profil aktif" untuk profil Launcher
    /// (hanya folder config per profil; swap kredensial global khusus mode Swap).
    fn cli_follow(&self, p: &Profile, warnings: &mut Vec<String>, obs: &dyn Observer) {
        let Some(cli) = self.cli else {
            return;
        };
        if !self.settings.cli_follows_active_profile {
            return;
        }
        let dir = match &p.cli {
            CliLink::ConfigDir { dir } => Some(dir.as_path()),
            _ => None,
        };
        if let Err(e) = cli.set_default_config_dir(dir) {
            let msg = format!("akun Claude Code tidak diubah: {e}");
            obs.warn(&msg);
            warnings.push(msg);
        }
    }
}

/// `base`, `base 2`, `base 3`, … yang belum dipakai profil lain.
fn unique_name(store: &ProfileStore, base: &str) -> String {
    let taken = |n: &str| store.list().iter().any(|p| p.name == n);
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| base.to_string())
}

/// Batas waktu bawaan menunggu login di jendela Claude baru.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(15 * 60);
