//! `settings.toml` (see `docs/03-architecture.md` §5).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fsutil;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AuthTier {
    /// Only the auth keys in `config.json` + Cookies.
    #[default]
    Minimal,
    /// Plus Local Storage/IndexedDB/… (pending spike S4).
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RelaunchPolicy {
    #[default]
    Ask,
    Auto,
    Never,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeySettings {
    /// Opens the quick switcher. Format: "ctrl-alt-c" / "cmd-alt-c".
    pub quick_switcher: String,
    /// `Ctrl+Alt+1..9` jumps straight to the n-th profile.
    pub profile_slots: bool,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        HotkeySettings {
            quick_switcher: if cfg!(target_os = "macos") {
                "cmd-alt-c".into()
            } else {
                "ctrl-alt-c".into()
            },
            profile_slots: false,
        }
    }
}

/// How new accounts are stored (ADR-0005).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccountMode {
    /// Each account gets its own Claude data folder, opened with `--user-data-dir`. Login
    /// files are never swapped.
    #[default]
    Launcher,
    /// Logins are swapped in Claude's main data folder.
    Swap,
}

/// Launcher mode (internally: `Parallel` profiles).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParallelSettings {
    pub relaunch_after_update: RelaunchPolicy,
    /// One Claude at a time: opening a profile closes the Claude belonging to other profiles.
    pub one_at_a_time: bool,
}

impl Default for ParallelSettings {
    fn default() -> Self {
        ParallelSettings {
            relaunch_after_update: RelaunchPolicy::default(),
            one_at_a_time: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliSettings {
    /// Items from `~/.claude` shared into every profile's config dir.
    pub shared_items: Vec<String>,
    /// Parent of the per-profile config folders. Empty = `~/.claude-profiles`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profiles_root: Option<PathBuf>,
}

impl Default for CliSettings {
    fn default() -> Self {
        CliSettings {
            shared_items: vec![
                "settings.json".into(),
                "CLAUDE.md".into(),
                "commands".into(),
                "agents".into(),
                "skills".into(),
            ],
            profiles_root: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema: u32,
    /// Empty = auto-detect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_dir_override: Option<PathBuf>,
    pub auth_tier: AuthTier,
    /// Mode for accounts added via "+ Tambah akun" / `mca add`.
    pub new_account_mode: AccountMode,
    pub backup_keep: usize,
    pub quit_timeout_secs: u64,
    pub verify_timeout_secs: u64,
    pub launch_after_switch: bool,
    pub cli_follows_active_profile: bool,
    pub autostart: bool,
    pub language: String,
    /// Allow switching on Claude versions outside the manifest's tested range (risky).
    pub allow_untested_version: bool,
    /// Show the icon in the Dock (macOS). Default: tray only.
    pub show_in_dock: bool,
    pub hotkeys: HotkeySettings,
    pub parallel: ParallelSettings,
    pub cli: CliSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            schema: 1,
            data_dir_override: None,
            auth_tier: AuthTier::Minimal,
            new_account_mode: AccountMode::Launcher,
            backup_keep: 10,
            quit_timeout_secs: 15,
            verify_timeout_secs: 60,
            launch_after_switch: true,
            cli_follows_active_profile: true,
            autostart: false,
            language: "id".into(),
            allow_untested_version: false,
            show_in_dock: false,
            hotkeys: HotkeySettings::default(),
            parallel: ParallelSettings::default(),
            cli: CliSettings::default(),
        }
    }
}

impl Settings {
    /// Load from file; missing file → defaults.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(s) => toml::from_str(&s).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let s = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        fsutil::write_atomic(path, s.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip_and_partial_file() {
        let s = Settings::default();
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(s, back);

        let partial: Settings =
            toml::from_str("backup_keep = 3\n[hotkeys]\nprofile_slots = true\n").unwrap();
        assert_eq!(partial.backup_keep, 3);
        assert!(partial.hotkeys.profile_slots);
        assert_eq!(partial.quit_timeout_secs, 15);
        assert_eq!(partial.new_account_mode, AccountMode::Launcher);
        assert!(partial.parallel.one_at_a_time);

        let swap: Settings = toml::from_str(
            "new_account_mode = \"swap\"
[parallel]
one_at_a_time = false
",
        )
        .unwrap();
        assert_eq!(swap.new_account_mode, AccountMode::Swap);
        assert!(!swap.parallel.one_at_a_time);
    }
}
