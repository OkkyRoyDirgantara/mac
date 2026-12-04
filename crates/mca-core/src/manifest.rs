//! Auth manifest: login artifact locations as data (see `docs/03-architecture.md` §7).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::GuardError;
use crate::host::InstallKind;

/// Built-in manifest embedded into the binary.
pub const EMBEDDED_MANIFEST: &str = include_str!("../../../assets/auth_manifest.toml");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Windows,
    Macos,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Macos
        } else {
            Platform::Linux
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthManifest {
    pub schema: u32,
    #[serde(rename = "layout")]
    pub layouts: Vec<Layout>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Layout {
    pub id: String,
    pub platform: Platform,
    pub installs: Vec<InstallKind>,
    /// Tested Claude version range, e.g. ">=3.1623.0, <7.0.0".
    pub claude_version: semver::VersionReq,
    pub minimal: MinimalLayout,
    #[serde(default)]
    pub full: FullLayout,
    #[serde(default)]
    pub verify: VerifyLayout,
    #[serde(default)]
    pub never_copy: NeverCopy,
    #[serde(default)]
    pub drift_scan: DriftScan,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MinimalLayout {
    pub config_file: String,
    pub config_journal: String,
    pub config_keys: Vec<String>,
    pub identity_key: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub delete_on_restore: Vec<String>,
    #[serde(default)]
    pub must_be_empty_on_capture: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FullLayout {
    #[serde(default)]
    pub dirs: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyLayout {
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default = "default_clean_quit_field")]
    pub clean_quit_field: String,
}

impl Default for VerifyLayout {
    fn default() -> Self {
        VerifyLayout {
            fields: vec!["bootSideSessions.accountUuid".into()],
            clean_quit_field: default_clean_quit_field(),
        }
    }
}

fn default_clean_quit_field() -> String {
    "lastQuitCleanup".into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NeverCopy {
    #[serde(default)]
    pub paths: Vec<String>,
}

impl NeverCopy {
    pub fn matches(&self, name: &str) -> bool {
        self.paths.iter().any(|pat| {
            glob::Pattern::new(pat)
                .map(|p| p.matches(name))
                .unwrap_or(false)
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DriftScan {
    #[serde(default)]
    pub globs: Vec<String>,
    /// Files already known to contain the account UUID and deliberately not moved.
    #[serde(default)]
    pub known: Vec<String>,
}

impl Layout {
    /// All (file) paths touched by restore, for snapshots.
    pub fn tracked_files(&self) -> Vec<String> {
        let m = &self.minimal;
        let mut v = vec![m.config_file.clone(), m.config_journal.clone()];
        v.extend(m.files.iter().cloned());
        v.extend(m.delete_on_restore.iter().cloned());
        v.extend(m.must_be_empty_on_capture.iter().cloned());
        v.push(crate::mcp::DESKTOP_CONFIG.to_string());
        let mut seen = std::collections::HashSet::new();
        v.retain(|p| seen.insert(p.clone()));
        v
    }

    pub fn version_ok(&self, version: &semver::Version) -> bool {
        self.claude_version.matches(version)
    }
}

impl AuthManifest {
    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_MANIFEST).expect("built-in manifest must be valid")
    }

    pub fn parse(text: &str) -> Result<Self, GuardError> {
        let m: AuthManifest =
            toml::from_str(text).map_err(|e| GuardError::Manifest(e.to_string()))?;
        m.validate()?;
        Ok(m)
    }

    /// Load the override in the app folder if present, otherwise use the built-in one.
    pub fn load(override_path: &Path) -> Result<Self, GuardError> {
        match std::fs::read_to_string(override_path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::embedded()),
            Err(e) => Err(GuardError::Manifest(format!(
                "{}: {e}",
                override_path.display()
            ))),
        }
    }

    pub fn layout_for(&self, platform: Platform, kind: InstallKind) -> Option<&Layout> {
        self.layouts
            .iter()
            .find(|l| l.platform == platform && l.installs.contains(&kind))
    }

    pub fn layout_by_id(&self, id: &str) -> Option<&Layout> {
        self.layouts.iter().find(|l| l.id == id)
    }

    fn validate(&self) -> Result<(), GuardError> {
        if self.schema != 1 {
            return Err(GuardError::Manifest(format!(
                "schema {} tidak didukung",
                self.schema
            )));
        }
        let mut ids = std::collections::HashSet::new();
        for l in &self.layouts {
            if !ids.insert(l.id.clone()) {
                return Err(GuardError::Manifest(format!("id layout ganda: {}", l.id)));
            }
            let m = &l.minimal;
            let all = [&m.config_file, &m.config_journal]
                .into_iter()
                .chain(m.files.iter())
                .chain(m.delete_on_restore.iter())
                .chain(m.must_be_empty_on_capture.iter())
                .chain(l.full.dirs.iter());
            for p in all {
                validate_rel_path(p).map_err(|e| GuardError::Manifest(format!("{}: {e}", l.id)))?;
            }
            if m.config_keys.is_empty() || !m.config_keys.contains(&m.identity_key) {
                return Err(GuardError::Manifest(format!(
                    "{}: identity_key harus termasuk config_keys",
                    l.id
                )));
            }
        }
        Ok(())
    }
}

/// Manifest paths must be relative, without `..`, without drive/backslash.
pub fn validate_rel_path(p: &str) -> Result<(), String> {
    if p.is_empty() {
        return Err("path kosong".into());
    }
    if p.starts_with('/') || p.starts_with('\\') || p.contains(':') || p.contains('\\') {
        return Err(format!("path harus relatif dan memakai '/': {p}"));
    }
    if p.split('/').any(|seg| seg == ".." || seg == ".") {
        return Err(format!("path tidak boleh memuat '.' atau '..': {p}"));
    }
    Ok(())
}

/// Convert a Claude/MSIX version ("6.28899.6", "3.1623.0.0") into semver (3 components).
pub fn parse_claude_version(s: &str) -> Option<semver::Version> {
    let mut parts = s.trim().trim_start_matches('v').split('.');
    let mut nums = [0u64; 3];
    for (i, slot) in nums.iter_mut().enumerate() {
        match parts.next() {
            Some(p) => {
                let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                if digits.is_empty() {
                    return if i == 0 {
                        None
                    } else {
                        Some(semver::Version::new(nums[0], nums[1], nums[2]))
                    };
                }
                *slot = digits.parse().ok()?;
            }
            None if i == 0 => return None,
            None => break,
        }
    }
    Some(semver::Version::new(nums[0], nums[1], nums[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_manifest_is_valid() {
        let m = AuthManifest::embedded();
        assert!(
            m.layout_for(Platform::Windows, InstallKind::MsixClaudeData)
                .is_some()
        );
        assert!(m.layout_for(Platform::Macos, InstallKind::MacApp).is_some());
        let mac = m.layout_by_id("macos").unwrap();
        assert_eq!(mac.minimal.files, vec!["Cookies".to_string()]);
    }

    #[test]
    fn rejects_traversal_and_absolute() {
        for bad in ["../x", "a/../b", "/etc/passwd", "C:/x", "a\\b", ""] {
            assert!(validate_rel_path(bad).is_err(), "{bad}");
        }
        assert!(validate_rel_path("Network/Cookies").is_ok());

        let bad = EMBEDDED_MANIFEST.replacen(
            "files = [\"Network/Cookies\"]",
            "files = [\"../Cookies\"]",
            1,
        );
        assert!(AuthManifest::parse(&bad).is_err());
    }

    #[test]
    fn version_parsing() {
        assert_eq!(
            parse_claude_version("6.28899.6"),
            Some(semver::Version::new(6, 28899, 6))
        );
        assert_eq!(
            parse_claude_version("3.1623.0.0"),
            Some(semver::Version::new(3, 1623, 0))
        );
        assert_eq!(
            parse_claude_version("0.14"),
            Some(semver::Version::new(0, 14, 0))
        );
        assert_eq!(parse_claude_version("x"), None);
        let m = AuthManifest::embedded();
        let l = m.layout_by_id("windows-msix-claude-data").unwrap();
        assert!(l.version_ok(&semver::Version::new(6, 28899, 6)));
        assert!(!l.version_ok(&semver::Version::new(2, 42304, 0)));
    }

    #[test]
    fn never_copy_globs() {
        let m = AuthManifest::embedded();
        let nc = &m.layouts[0].never_copy;
        assert!(nc.matches("cowork-enabled-cli-ops.json"));
        assert!(nc.matches("GPUCache"));
        assert!(nc.matches("ant-did"));
        assert!(!nc.matches("config.json"));
    }
}
