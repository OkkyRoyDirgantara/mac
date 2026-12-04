//! Per-OS application folder locations.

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

/// Claude data folder for "own folder" (Launcher) profiles on Windows.
pub const WINDOWS_INSTANCES_DIR: &str = ".multi-account-claude";

/// App folders. The `MCA_HOME` env var overrides all of them (development/tests).
///
/// - Windows: `%LOCALAPPDATA%\MultiAccountClaude`; per-profile Claude data folders in
///   `%USERPROFILE%\.multi-account-claude\instances`. **Not in AppData:** MSIX Claude
///   virtualizes new files it writes under AppData into the package's private folder
///   (except `%LOCALAPPDATA%\Claude-Data` and the like), so a login in that folder would
///   not be visible to this app. See ADR-0005.
/// - macOS: `~/Library/Application Support/MultiAccountClaude` (instances in `instances/`).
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
