//! Jalankan otomatis saat login (`auto-launch`). Dijalankan tersembunyi di tray (`--hidden`).

use anyhow::{Result, anyhow};
use auto_launch::{AutoLaunch, AutoLaunchBuilder};

const APP_NAME: &str = "Multi Account Claude";

fn launcher() -> Result<AutoLaunch> {
    let exe = std::env::current_exe()?;
    let mut b = AutoLaunchBuilder::new();
    b.set_app_name(APP_NAME)
        .set_app_path(&exe.to_string_lossy())
        .set_args(&["--hidden"]);
    #[cfg(windows)]
    b.set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser);
    #[cfg(target_os = "macos")]
    b.set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent);
    b.build().map_err(|e| anyhow!("{e}"))
}

pub fn apply(enabled: bool) -> Result<()> {
    let l = launcher()?;
    let now = l.is_enabled().unwrap_or(false);
    match (enabled, now) {
        (true, false) => l.enable().map_err(|e| anyhow!("{e}")),
        (false, true) => l.disable().map_err(|e| anyhow!("{e}")),
        _ => Ok(()),
    }
}
