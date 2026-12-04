//! Batas ke sistem operasi (lihat `docs/03-arsitektur.md` §4).
//! Diimplementasikan oleh `mca-platform` (Windows/macOS) dan `testutil` (fake).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::HostError;
use crate::model::Fingerprint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InstallKind {
    /// MSIX baru: data di `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc`.
    MsixClaudeData,
    /// MSIX lama: data di `Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude`.
    MsixLegacy,
    /// Installer Squirrel: data di `%APPDATA%\Claude`.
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
    /// Versi mentah (mis. "6.28899.6"); `None` bila tidak terbaca.
    pub version: Option<String>,
    /// Exe utama. Selalu di-resolve ulang lewat `detect()` sebelum launch.
    pub exe: PathBuf,
    /// Folder instalasi (untuk mencocokkan proses).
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

/// Main process Claude Desktop (tanpa `--type=`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeInstance {
    pub pid: u32,
    /// Waktu start (detik epoch) untuk Restart Manager (RM_UNIQUE_PROCESS).
    pub started_at: u64,
    /// `None` = instance default (tanpa `--user-data-dir`).
    pub data_dir: Option<PathBuf>,
}

impl ClaudeInstance {
    /// Apakah instance ini memakai `data_dir` (None/sama dengan default = instance default).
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

/// Proses Claude Code CLI yang sedang berjalan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub exe: Option<PathBuf>,
}

pub trait ClaudeHost: Send + Sync {
    /// Instalasi Claude Desktop yang ditemukan, urut dari yang paling diutamakan.
    fn detect(&self) -> Result<Vec<ClaudeInstall>, HostError>;
    /// Main process Claude milik `install`. Dicocokkan lewat path exe + `--user-data-dir`,
    /// **tidak pernah** lewat nama `claude.exe` (bentrok dengan Claude Code CLI).
    fn instances(&self, install: &ClaudeInstall) -> Result<Vec<ClaudeInstance>, HostError>;
    fn quit_gracefully(
        &self,
        install: &ClaudeInstall,
        inst: &ClaudeInstance,
        timeout: Duration,
    ) -> Result<QuitOutcome, HostError>;
    fn force_kill(&self, inst: &ClaudeInstance) -> Result<(), HostError>;
    /// Launch default (`data_dir = None`) atau paralel (`--user-data-dir`). Mengembalikan pid bila diketahui.
    fn launch(
        &self,
        install: &ClaudeInstall,
        data_dir: Option<&Path>,
    ) -> Result<Option<u32>, HostError>;
}

pub trait KeyFingerprint: Send + Sync {
    /// Windows: SHA-256 terpotong dari `os_crypt.encrypted_key` (masih terenkripsi).
    /// macOS: hash atribut item Keychain "Claude Safe Storage" (tanpa membaca secret).
    fn fingerprint(&self, data_dir: &Path) -> Result<Option<Fingerprint>, HostError>;
}

/// Jenis link yang dibuat untuk berbagi item `~/.claude` ke config dir profil.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkKind {
    Junction,
    Symlink,
    HardLink,
    Copy,
}

pub trait CliEnv: Send + Sync {
    /// Home user (induk `~/.claude` dan `~/.claude.json`).
    fn home(&self) -> PathBuf;
    /// Set/hapus `CLAUDE_CONFIG_DIR` default untuk terminal baru.
    fn set_default_config_dir(&self, dir: Option<&Path>) -> Result<(), HostError>;
    fn default_config_dir(&self) -> Result<Option<PathBuf>, HostError>;
    /// Semua proses Claude Code (CLI native, npm, daemon, yang diluncurkan Desktop).
    fn running_claude_code(&self) -> Result<Vec<ProcInfo>, HostError>;
    /// Buat link `dst` → `src` (folder: junction/symlink; file: symlink/hard link).
    fn link(&self, src: &Path, dst: &Path) -> Result<LinkKind, HostError>;
    /// Kredensial global Claude Code (`~/.claude/.credentials.json` atau Keychain).
    fn read_credentials(&self) -> Result<Option<Zeroizing<Vec<u8>>>, HostError>;
    fn write_credentials(&self, data: Option<&[u8]>) -> Result<(), HostError>;
}

pub trait SecretStore: Send + Sync {
    /// Kunci vault 32 byte; dibuat sekali lalu disimpan di keystore OS.
    fn vault_key(&self) -> Result<Zeroizing<[u8; 32]>, HostError>;
}
