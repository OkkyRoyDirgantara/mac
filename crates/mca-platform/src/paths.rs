//! Lokasi folder aplikasi per OS.

use std::path::PathBuf;

use mca_core::paths::AppPaths;

pub const APP_DIR: &str = "MultiAccountClaude";

pub fn home() -> PathBuf {
    directories::BaseDirs::new()
        .map(|b| b.home_dir().to_path_buf())
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Folder data Claude untuk profil "folder sendiri" (Launcher) di Windows.
pub const WINDOWS_INSTANCES_DIR: &str = ".multi-account-claude";

/// Folder app. Env `MCA_HOME` menimpa semuanya (pengembangan/tes).
///
/// - Windows: `%LOCALAPPDATA%\MultiAccountClaude`; folder data Claude per profil di
///   `%USERPROFILE%\.multi-account-claude\instances`. **Tidak di AppData:** Claude MSIX
///   memvirtualisasi file baru yang ditulisnya di AppData ke folder privat paket
///   (kecuali `%LOCALAPPDATA%\Claude-Data` dkk.), sehingga login di folder itu tidak
///   terlihat oleh aplikasi ini. Lihat ADR-0005.
/// - macOS: `~/Library/Application Support/MultiAccountClaude` (instance di `instances/`).
pub fn app_paths() -> AppPaths {
    if let Some(root) = std::env::var_os("MCA_HOME") {
        return AppPaths::single(PathBuf::from(root));
    }
    let base = directories::BaseDirs::new();
    let local = base
        .as_ref()
        .map(|b| b.data_local_dir().to_path_buf())
        .unwrap_or_else(|| home().join(".local").join("share"));
    let roaming = base
        .as_ref()
        .map(|b| b.data_dir().to_path_buf())
        .unwrap_or_else(|| local.clone());
    let root = local.join(APP_DIR);
    let instances = if cfg!(windows) {
        home().join(WINDOWS_INSTANCES_DIR).join("instances")
    } else {
        roaming.join(APP_DIR).join("instances")
    };
    AppPaths::new(root, instances)
}

/// `%LOCALAPPDATA%` / `~/Library/Application Support`.
pub fn local_data_dir() -> PathBuf {
    directories::BaseDirs::new()
        .map(|b| b.data_local_dir().to_path_buf())
        .unwrap_or_else(home)
}

/// `%APPDATA%` (Roaming) / `~/Library/Application Support`.
pub fn roaming_data_dir() -> PathBuf {
    directories::BaseDirs::new()
        .map(|b| b.data_dir().to_path_buf())
        .unwrap_or_else(home)
}
