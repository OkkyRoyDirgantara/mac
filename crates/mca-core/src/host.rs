//! Boundary to the operating system (see `docs/03-architecture.md` §4).
//! Implemented by `mca-platform` (Windows/macOS) and `testutil` (fake).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::HostError;
use crate::model::Fingerprint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InstallKind {
    /// New MSIX: data in `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc`.
    MsixClaudeData,
    /// Legacy MSIX: data in `Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude`.
    MsixLegacy,
    /// Squirrel installer: data in `%APPDATA%\Claude`.
    Squirrel,
    /// macOS `Claude.app`.
    MacApp,
}

impl InstallKind {
    pub fn label(self) -> &'static str {
        match self {
            InstallKind::MsixClaudeData => "MSIX (Claude-Data)",
            InstallKind::MsixLegacy => "MSIX (lama)",
            InstallKind::Squirrel => "Squirrel",
            InstallKind::MacApp => "macOS app",
        }
    }

    pub fn is_msix(self) -> bool {
        matches!(self, InstallKind::MsixClaudeData | InstallKind::MsixLegacy)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeInstall {
    pub kind: InstallKind,
    /// Raw version (e.g. "6.28899.6"); `None` if unreadable.
    pub version: Option<String>,
    /// Main exe. Always re-resolved via `detect()` before launch.
    pub exe: PathBuf,
    /// Installation folder (for matching processes).
    pub install_dir: PathBuf,
    pub default_data_dir: PathBuf,
    /// MSIX: "Claude_pzs8sxrjxfjjc!Claude".
    pub aumid: Option<String>,
    /// macOS: bundle id.
    pub bundle_id: Option<String>,
}

impl ClaudeInstall {
    pub fn semver(&self) -> Option<semver::Version> {
        self.version
            .as_deref()
            .and_then(crate::manifest::parse_claude_version)
    }
}

/// Claude Desktop main process (without `--type=`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeInstance {
    pub pid: u32,
    /// Start time (epoch seconds) for the Restart Manager (RM_UNIQUE_PROCESS).
    pub started_at: u64,
    /// `None` = default instance (without `--user-data-dir`).
    pub data_dir: Option<PathBuf>,
}

impl ClaudeInstance {
    /// Whether this instance uses `data_dir` (None/same as default = default instance).
    pub fn uses_data_dir(&self, data_dir: &Path, default_data_dir: &Path) -> bool {
        match &self.data_dir {
            None => crate::fsutil::same_path(data_dir, default_data_dir),
            Some(d) => crate::fsutil::same_path(d, data_dir),
        }
    }

    pub fn is_default(&self, default_data_dir: &Path) -> bool {
        self.uses_data_dir(default_data_dir, default_data_dir)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitOutcome {
    Exited,
    TimedOut,
}

/// A running Claude Code CLI process.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub exe: Option<PathBuf>,
}

pub trait ClaudeHost: Send + Sync {
    /// Claude Desktop installations found, ordered from most preferred.
    fn detect(&self) -> Result<Vec<ClaudeInstall>, HostError>;
    /// Claude main processes belonging to `install`. Matched by exe path + `--user-data-dir`,
    /// **never** by the name `claude.exe` (it clashes with the Claude Code CLI).
    fn instances(&self, install: &ClaudeInstall) -> Result<Vec<ClaudeInstance>, HostError>;
    fn quit_gracefully(
        &self,
        install: &ClaudeInstall,
        inst: &ClaudeInstance,
        timeout: Duration,
    ) -> Result<QuitOutcome, HostError>;
    fn force_kill(&self, inst: &ClaudeInstance) -> Result<(), HostError>;
    /// Launch default (`data_dir = None`) or parallel (`--user-data-dir`). Returns the pid if known.
    fn launch(
        &self,
        install: &ClaudeInstall,
        data_dir: Option<&Path>,
    ) -> Result<Option<u32>, HostError>;
}

pub trait KeyFingerprint: Send + Sync {
    /// Windows: truncated SHA-256 of `os_crypt.encrypted_key` (still encrypted).
    /// macOS: hash of the "Claude Safe Storage" Keychain item attributes (secret is not read).
    fn fingerprint(&self, data_dir: &Path) -> Result<Option<Fingerprint>, HostError>;
}

/// Kind of link created to share `~/.claude` items into a profile's config dir.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkKind {
    Junction,
    Symlink,
    HardLink,
    Copy,
}

pub trait CliEnv: Send + Sync {
    /// User home (parent of `~/.claude` and `~/.claude.json`).
    fn home(&self) -> PathBuf;
    /// Set/remove the default `CLAUDE_CONFIG_DIR` for new terminals.
    fn set_default_config_dir(&self, dir: Option<&Path>) -> Result<(), HostError>;
    fn default_config_dir(&self) -> Result<Option<PathBuf>, HostError>;
    /// All Claude Code processes (native CLI, npm, daemon, those launched by Desktop).
    fn running_claude_code(&self) -> Result<Vec<ProcInfo>, HostError>;
    /// Create a link `dst` → `src` (folder: junction/symlink; file: symlink/hard link).
    fn link(&self, src: &Path, dst: &Path) -> Result<LinkKind, HostError>;
    /// Claude Code's global credentials (`~/.claude/.credentials.json` or Keychain).
    fn read_credentials(&self) -> Result<Option<Zeroizing<Vec<u8>>>, HostError>;
    fn write_credentials(&self, data: Option<&[u8]>) -> Result<(), HostError>;
}

pub trait SecretStore: Send + Sync {
    /// 32-byte vault key; created once, then stored in the OS keystore.
    fn vault_key(&self) -> Result<Zeroizing<[u8; 32]>, HostError>;
}
