//! Application storage layout (see `docs/03-architecture.md` §6).

use std::io;
use std::path::{Path, PathBuf};

use crate::model::ProfileId;

/// All paths owned by the application. The root is determined by `mca-platform`
/// (`%LOCALAPPDATA%\MultiAccountClaude` / `~/Library/Application Support/MultiAccountClaude`)
/// or the `MCA_HOME` env var for development and tests.
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub root: PathBuf,
    /// Parent of the Parallel mode data dirs (Windows: under `%APPDATA%` for Cowork's sake).
    pub instances_root: PathBuf,
}

impl AppPaths {
    pub fn new(root: impl Into<PathBuf>, instances_root: impl Into<PathBuf>) -> Self {
        AppPaths {
            root: root.into(),
            instances_root: instances_root.into(),
        }
    }

    /// One root for everything (tests).
    pub fn single(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let instances = root.join("instances");
        AppPaths::new(root, instances)
    }

    pub fn ensure(&self) -> io::Result<()> {
        for d in [
            self.root.clone(),
            self.profiles_dir(),
            self.backups_dir(),
            self.state_dir(),
            self.logs_dir(),
        ] {
            std::fs::create_dir_all(&d)?;
        }
        crate::fsutil::restrict_to_user(&self.root)?;
        Ok(())
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.toml")
    }
    pub fn manifest_override(&self) -> PathBuf {
        self.root.join("auth_manifest.toml")
    }
    pub fn mcp_shared(&self) -> PathBuf {
        self.root.join("mcp-shared.json")
    }
    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }
    pub fn profile_dir(&self, id: ProfileId) -> PathBuf {
        self.profiles_dir().join(id.to_string())
    }
    pub fn profile_toml(&self, id: ProfileId) -> PathBuf {
        self.profile_dir(id).join("profile.toml")
    }
    pub fn vault(&self, id: ProfileId) -> PathBuf {
        self.profile_dir(id).join("vault")
    }
    pub fn profile_mcp(&self, id: ProfileId) -> PathBuf {
        self.profile_dir(id).join("mcp.json")
    }
    pub fn cli_secret(&self, id: ProfileId) -> PathBuf {
        self.profile_dir(id).join("cli-secret.bin")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }
    pub fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }
    pub fn switch_journal(&self) -> PathBuf {
        self.state_dir().join("switch-journal.jsonl")
    }
    pub fn switch_lock(&self) -> PathBuf {
        self.state_dir().join("switch.lock")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn instance_dir(&self, id: ProfileId) -> PathBuf {
        self.instances_root.join(id.to_string())
    }
}

/// Temporary/old vault folders next to `vault`.
pub fn vault_tmp(vault: &Path) -> PathBuf {
    vault.with_file_name("vault.tmp")
}
pub fn vault_old(vault: &Path) -> PathBuf {
    vault.with_file_name("vault.old")
}
