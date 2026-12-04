//! Parallel mode (see `docs/03-architecture.md` §10 and ADR-0002).
//!
//! Every parallel profile has its own data dir and is launched with `--user-data-dir`.
//! An account lives in only one place: conversion **moves** the login, it does not copy it.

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

/// Minimum MSIX version that supports `--user-data-dir` (regression in 2.42304.x).
pub const MSIX_MIN_VERSION: semver::Version = semver::Version::new(3, 1623, 0);

/// Files copied from the default data dir to a parallel data dir (Windows: the `os_crypt` key).
pub const SEED_FILES: &[&str] = &["Local State"];

impl Engine<'_> {
    /// Version gate for Parallel mode.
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

    /// Convert a Swap profile to Parallel: install the vault into `instances/<id>`, then empty
    /// the vault.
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
        // The account must not be live in the default instance.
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
        // Move, not copy: the mode is saved first, only then is the vault emptied.
        store.update(id, |p| {
            p.mode = ProfileMode::Parallel {
                data_dir: dir.clone(),
            }
        })?;
        fsutil::remove_dir_if_exists(&self.paths.vault(id))?;
        Ok(())
    }

    /// Convert a Parallel profile back to Swap: capture from the parallel data dir into the
    /// vault, then remove the login artifacts in the parallel data dir.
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

    /// A new, empty parallel profile (login happens in the new instance's window).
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

    /// Run the profile's parallel instance. Does not touch the default instance.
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

    /// Update a parallel profile's `account_uuid` from its data dir (after login in the
    /// instance).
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

/// Update watchdog (§10): remember the running parallel instances; if they all die at
/// once and the Claude version changes, report the profiles that need relaunching.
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
    /// Claude was updated; these profiles were running before.
    RelaunchSuggested(Vec<ProfileId>),
}

impl UpdateWatchdog {
    /// Called periodically (e.g. every 3 seconds) with the latest state.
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
            // All instances (parallel + default) died at once.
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
                // Not an update: the user closed everything.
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
        // everything died
        assert_eq!(w.tick(&[], false, Some("6.1.0"), None), None);
        // default is alive again with a new version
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
