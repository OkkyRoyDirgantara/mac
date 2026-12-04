//! Launcher mode, the default since ADR-0005 (`docs/adr/0005-launcher-as-default-mode.md`).
//!
//! Every account has its own Claude data folder (`instances/<id>`) and is opened by the
//! app with `--user-data-dir`. Login files are **never** swapped, so nothing depends on
//! Claude's login storage format. The main account stays in the default folder (the one
//! opened from the Start menu / Dock).
//!
//! Internally a Launcher profile is a `ProfileMode::Parallel` profile; the only difference
//! is the `parallel.one_at_a_time` option: opening one profile closes the other profiles'
//! Claude.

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

/// The instance left running by [`Engine::close_others`].
#[derive(Clone, Copy, Debug)]
pub enum Keep<'a> {
    /// The main Claude (default folder).
    Default,
    /// The instance with this data dir.
    Dir(&'a Path),
}

#[derive(Debug, Default)]
pub struct OpenOutcome {
    /// Number of other instances that were closed.
    pub closed: usize,
    /// The profile's instance was already running (only brought to the front).
    pub already_running: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LauncherLogin {
    /// The new login was saved to the profile.
    Saved(AccountUuid),
    /// The same account already has a profile; the new profile was deleted.
    Duplicate { existing: String },
}

/// Temporary name of a profile waiting for login.
pub const NEW_ACCOUNT_NAME: &str = "Akun baru";

impl Engine<'_> {
    /// Claude instances that are **not** `keep`: the default instance and instances in
    /// Launcher profile folders. Foreign `--user-data-dir` instances (other tools) are not
    /// touched.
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

    /// Close the other profiles' Claude (without touching files). Returns how many.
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

    /// Before a Swap-mode switch: if `one_at_a_time`, close running Launcher instances.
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

    /// Open a Launcher profile. If `one_at_a_time`, the other profiles' Claude is closed first.
    /// An instance that is already running is brought to the front (Claude forwards the
    /// second launch to the existing window).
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

    /// Add account in Launcher mode: a new profile with its own folder, then Claude is opened
    /// in that folder without a login. Continue with [`Engine::wait_for_login_at`] and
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

    /// After a login is detected in a Launcher profile folder: record the account. If that
    /// account already has another profile, the new instance is closed and the new profile
    /// is deleted (one account, one place).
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

    /// Delete a Launcher profile together with its folder (Claude in that folder is closed
    /// first).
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

    /// Sync the `account_uuid` / status of Launcher profiles with their folder contents (logins
    /// or logouts done in the Claude window). Called periodically by the app.
    /// Returns `true` if any profile changed.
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
            // A logout does not erase an account that was recorded before.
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

    /// One account, one place: refuse if the account in `dir` is live in the main folder.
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

    /// "New terminals use the active profile's Claude Code account" for Launcher profiles
    /// (per-profile config folder only; the global credential swap is Swap-mode only).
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

/// `base`, `base 2`, `base 3`, … whichever is not yet used by another profile.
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

/// Default time limit for waiting for a login in a new Claude window.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(15 * 60);
