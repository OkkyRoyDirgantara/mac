//! Mode Paralel (lihat `docs/03-arsitektur.md` §10 dan ADR-0002).
//!
//! Setiap profil paralel punya data dir sendiri dan diluncurkan dengan `--user-data-dir`.
//! Satu akun hanya hidup di satu tempat: konversi **memindahkan** login, tidak menyalinnya.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::config;
use crate::engine::{Engine, Target};
use crate::error::{EngineError, GuardError};
use crate::fsutil;
use crate::host::{ClaudeInstance, InstallKind, QuitOutcome};
use crate::lock::SwitchLock;
use crate::manifest::Platform;
use crate::model::{ProfileId, ProfileMode, ProfileStatus};
use crate::store::ProfileStore;
use crate::vault::{self, CaptureCtx};

/// Versi MSIX minimum yang mendukung `--user-data-dir` (regresi di 2.42304.x).
pub const MSIX_MIN_VERSION: semver::Version = semver::Version::new(3, 1623, 0);

/// File yang disalin dari data dir default ke data dir paralel (Windows: kunci `os_crypt`).
pub const SEED_FILES: &[&str] = &["Local State"];

impl Engine<'_> {
    /// Version gate mode Paralel.
    pub fn parallel_supported(&self, t: &Target) -> Result<(), EngineError> {
        if t.install.kind.is_msix() {
            match t.install.semver() {
                Some(v) if v >= MSIX_MIN_VERSION => Ok(()),
                Some(v) => Err(EngineError::Other(format!(
                    "mode Paralel butuh Claude MSIX ≥ {MSIX_MIN_VERSION} (terpasang {v})"
                ))),
                None => Err(GuardError::UnknownVersion.into()),
            }
        } else {
            Ok(())
        }
    }

    pub(crate) fn instances_of(
        &self,
        t: &Target,
        dir: &Path,
    ) -> Result<Vec<ClaudeInstance>, EngineError> {
        Ok(self
            .host
            .instances(&t.install)?
            .into_iter()
            .filter(|i| {
                i.data_dir
                    .as_ref()
                    .is_some_and(|d| fsutil::same_path(d, dir))
            })
            .collect())
    }

    pub fn parallel_running(
        &self,
        store: &ProfileStore,
        id: ProfileId,
    ) -> Result<bool, EngineError> {
        let p = store.require(id)?;
        let Some(dir) = p.parallel_dir() else {
            return Ok(false);
        };
        let t = self.resolve()?;
        Ok(!self.instances_of(&t, dir)?.is_empty())
    }

    /// Ubah profil Swap menjadi Paralel: pasang vault ke `instances/<id>` lalu kosongkan vault.
    pub fn convert_to_parallel(
        &self,
        store: &mut ProfileStore,
        id: ProfileId,
    ) -> Result<(), EngineError> {
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        let t = self.resolve()?;
        self.guard(&t)?;
        self.parallel_supported(&t)?;
        let p = store.require(id)?.clone();
        if p.is_parallel() {
            return Ok(());
        }
        // Akun tidak boleh sedang live di instance default.
        let live =
            config::read_effective(&t.data_dir, &t.layout.minimal)?.identity(&t.layout.minimal);
        if live.is_some() && live == p.account_uuid {
            return Err(EngineError::Other(format!(
                "akun \"{}\" sedang aktif di Claude utama. Switch ke profil lain dulu",
                p.name
            )));
        }
        if !store.has_vault(id) {
            return Err(EngineError::NoCapture(p.name));
        }
        let fp = self.keys.fingerprint(&t.data_dir).ok().flatten();
        if let (Some(saved), Some(now)) = (&p.key_fingerprint, &fp)
            && saved != now
        {
            return Err(EngineError::FingerprintMismatch(p.name));
        }

        let dir = self.paths.instance_dir(id);
        std::fs::create_dir_all(&dir)?;
        if self.platform == Platform::Windows {
            for f in SEED_FILES {
                let src = t.data_dir.join(f);
                if src.is_file() {
                    fsutil::copy_atomic(&src, &dir.join(f))?;
                }
            }
        }
        vault::restore(&self.paths.vault(id), &dir, &t.layout, &self.faults)?;
        // Pindah, bukan salin: mode disimpan dulu, baru vault dikosongkan.
        store.update(id, |p| {
            p.mode = ProfileMode::Parallel {
                data_dir: dir.clone(),
            }
        })?;
        fsutil::remove_dir_if_exists(&self.paths.vault(id))?;
        Ok(())
    }

    /// Ubah profil Paralel kembali menjadi Swap: capture dari data dir paralel ke vault,
    /// lalu hapus artefak login di data dir paralel.
    pub fn convert_to_swap(
        &self,
        store: &mut ProfileStore,
        id: ProfileId,
        remove_dir: bool,
    ) -> Result<(), EngineError> {
        let _lock = SwitchLock::acquire(&self.paths.switch_lock())?;
        let t = self.resolve()?;
        let p = store.require(id)?.clone();
        let Some(dir) = p.parallel_dir().cloned() else {
            return Ok(());
        };
        if !self.instances_of(&t, &dir)?.is_empty() {
            return Err(EngineError::Other(format!(
                "instance paralel \"{}\" masih berjalan; tutup dulu",
                p.name
            )));
        }
        let eff = config::read_effective(&dir, &t.layout.minimal)?;
        let uuid = eff.identity(&t.layout.minimal);
        if uuid.is_some() {
            let fp = self.keys.fingerprint(&dir).ok().flatten();
            let meta = vault::capture(
                &dir,
                &t.layout,
                self.settings.auth_tier,
                &CaptureCtx {
                    claude_version: t.install.version.clone(),
                    fingerprint: fp.clone(),
                },
                &self.paths.vault(id),
                &self.faults,
            )?;
            store.update(id, |p| {
                p.captured_at = Some(meta.captured_at);
                p.account_uuid = uuid.clone().or(p.account_uuid.take());
                p.key_fingerprint = fp.or(p.key_fingerprint.take());
                p.mode = ProfileMode::Swap;
                p.status = ProfileStatus::Ready;
            })?;
        } else {
            store.update(id, |p| {
                p.mode = ProfileMode::Swap;
                p.status = ProfileStatus::NeedsLogin;
            })?;
        }
        if remove_dir {
            fsutil::remove_dir_if_exists(&dir)?;
        } else {
            vault::clear(&dir, &t.layout, self.settings.auth_tier)?;
        }
        Ok(())
    }

    /// Profil paralel baru yang kosong (login dilakukan di jendela instance baru).
    pub fn create_parallel_profile(
        &self,
        store: &mut ProfileStore,
        name: &str,
    ) -> Result<ProfileId, EngineError> {
        let t = self.resolve()?;
        self.parallel_supported(&t)?;
        let id = store.create(name, None, None)?;
        let dir = self.paths.instance_dir(id);
        std::fs::create_dir_all(&dir)?;
        if self.platform == Platform::Windows {
            for f in SEED_FILES {
                let src = t.data_dir.join(f);
                if src.is_file() {
                    fsutil::copy_atomic(&src, &dir.join(f))?;
                }
            }
        }
        store.update(id, |p| {
            p.mode = ProfileMode::Parallel {
                data_dir: dir.clone(),
            };
            p.status = ProfileStatus::NeedsLogin;
        })?;
        Ok(id)
    }

    /// Jalankan instance paralel profil. Tidak menyentuh instance default.
    pub fn launch_parallel(
        &self,
        store: &mut ProfileStore,
        id: ProfileId,
    ) -> Result<(), EngineError> {
        let t = self.resolve()?;
        self.parallel_supported(&t)?;
        let p = store.require(id)?.clone();
        let dir = p.parallel_dir().cloned().ok_or_else(|| {
            EngineError::Other(format!("profil \"{}\" bukan mode Paralel", p.name))
        })?;
        if !self.instances_of(&t, &dir)?.is_empty() {
            return Ok(());
        }
        self.ensure_one_place(&t, &dir)?;
        self.host.launch(&t.install, Some(&dir))?;
        store.mark_used(id)?;
        Ok(())
    }

    /// Perbarui `account_uuid` profil paralel dari data dir-nya (setelah login di instance).
    pub fn refresh_parallel_identity(
        &self,
        store: &mut ProfileStore,
        id: ProfileId,
    ) -> Result<(), EngineError> {
        let t = self.resolve()?;
        let p = store.require(id)?.clone();
        let Some(dir) = p.parallel_dir() else {
            return Ok(());
        };
        let uuid = config::read_effective(dir, &t.layout.minimal)?.identity(&t.layout.minimal);
        if uuid != p.account_uuid || (uuid.is_some() && p.status == ProfileStatus::NeedsLogin) {
            let status = if uuid.is_some() {
                ProfileStatus::Ready
            } else {
                ProfileStatus::NeedsLogin
            };
            store.update(id, |p| {
                p.account_uuid = uuid;
                p.status = status;
            })?;
        }
        Ok(())
    }

    pub fn quit_parallel(&self, store: &ProfileStore, id: ProfileId) -> Result<(), EngineError> {
        let t = self.resolve()?;
        let p = store.require(id)?;
        let Some(dir) = p.parallel_dir() else {
            return Ok(());
        };
        let timeout = Duration::from_secs(self.settings.quit_timeout_secs);
        for inst in self.instances_of(&t, dir)? {
            if self.host.quit_gracefully(&t.install, &inst, timeout)? == QuitOutcome::TimedOut {
                return Err(EngineError::QuitTimeout);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.instances_of(&t, dir)?.is_empty() {
            if Instant::now() > deadline {
                return Err(EngineError::QuitTimeout);
            }
            std::thread::sleep(self.poll);
        }
        Ok(())
    }
}

/// Watchdog update (§10): ingat instance paralel yang berjalan; bila semuanya mati
/// bersamaan dan versi Claude berubah, laporkan profil yang perlu dijalankan ulang.
#[derive(Debug, Default)]
pub struct UpdateWatchdog {
    running: Vec<ProfileId>,
    default_running: bool,
    version: Option<String>,
    all_died_at: Option<Instant>,
    died: Vec<ProfileId>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WatchdogEvent {
    /// Claude ter-update; profil ini sebelumnya berjalan.
    RelaunchSuggested(Vec<ProfileId>),
}

impl UpdateWatchdog {
    /// Dipanggil berkala (mis. tiap 3 detik) dengan kondisi terbaru.
    pub fn tick(
        &mut self,
        parallel_running: &[ProfileId],
        default_running: bool,
        version: Option<&str>,
        install_kind: Option<InstallKind>,
    ) -> Option<WatchdogEvent> {
        let _ = install_kind;
        let now = Instant::now();
        let mut event = None;
        let was_any = !self.running.is_empty();
        let now_none = parallel_running.is_empty();
        if was_any && now_none && !default_running {
            // Semua instance (paralel + default) mati bersamaan.
            self.all_died_at = Some(now);
            self.died = self.running.clone();
        }
        if let Some(t0) = self.all_died_at {
            let version_changed =
                version.is_some() && self.version.as_deref() != version && self.version.is_some();
            if version_changed
                && (default_running || now.duration_since(t0) > Duration::from_secs(30))
            {
                event = Some(WatchdogEvent::RelaunchSuggested(std::mem::take(
                    &mut self.died,
                )));
                self.all_died_at = None;
            } else if now.duration_since(t0) > Duration::from_secs(120) {
                // Bukan update: pengguna menutup semuanya.
                self.all_died_at = None;
                self.died.clear();
            }
        }
        self.running = parallel_running.to_vec();
        self.default_running = default_running;
        if version.is_some() && (self.all_died_at.is_none() || self.version.is_none()) {
            self.version = version.map(str::to_string);
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_detects_update() {
        let mut w = UpdateWatchdog::default();
        let a = ProfileId::new();
        assert_eq!(w.tick(&[a], true, Some("6.1.0"), None), None);
        // semua mati
        assert_eq!(w.tick(&[], false, Some("6.1.0"), None), None);
        // default hidup lagi dengan versi baru
        assert_eq!(
            w.tick(&[], true, Some("6.2.0"), None),
            Some(WatchdogEvent::RelaunchSuggested(vec![a]))
        );
    }

    #[test]
    fn watchdog_ignores_plain_close() {
        let mut w = UpdateWatchdog::default();
        let a = ProfileId::new();
        w.tick(&[a], true, Some("6.1.0"), None);
        assert_eq!(w.tick(&[], true, Some("6.1.0"), None), None);
        assert_eq!(w.tick(&[], false, Some("6.1.0"), None), None);
        assert_eq!(w.tick(&[], true, Some("6.1.0"), None), None);
    }
}
