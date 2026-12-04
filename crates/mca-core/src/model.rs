//! Profile data model (see `docs/03-architecture.md` §5).

use std::fmt;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// App-owned profile ID (UUID v4). Not the same as the Claude account UUID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProfileId(pub Uuid);

impl ProfileId {
    pub fn new() -> Self {
        ProfileId(Uuid::new_v4())
    }

    pub fn parse(s: &str) -> Option<Self> {
        Uuid::parse_str(s).ok().map(ProfileId)
    }

    /// First 8 characters, for display.
    pub fn short(&self) -> String {
        self.0.simple().to_string()[..8].to_string()
    }
}

impl Default for ProfileId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Claude account UUID (from `lastKnownAccountUuid`), normalized to lowercase.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AccountUuid(String);

impl AccountUuid {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        Uuid::parse_str(s)
            .ok()
            .map(|u| AccountUuid(u.hyphenated().to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Truncated form that is safe to display/log ("3f2a8c1e…").
    pub fn short(&self) -> String {
        format!("{}…", &self.0[..8])
    }
}

impl TryFrom<String> for AccountUuid {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        AccountUuid::parse(&s).ok_or_else(|| format!("UUID akun tidak valid: {s}"))
    }
}

impl From<AccountUuid> for String {
    fn from(u: AccountUuid) -> Self {
        u.0
    }
}

impl fmt::Display for AccountUuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Fingerprint of Claude's encryption key (`os_crypt`) — a hash of the still-encrypted value.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Fingerprint(pub String);

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProfileColor {
    Orange,
    #[default]
    Blue,
    Green,
    Purple,
    Red,
    Teal,
    Pink,
    Gray,
}

impl ProfileColor {
    /// Color choice order; a new account gets the first color not yet in use.
    pub const ALL: [ProfileColor; 8] = [
        ProfileColor::Blue,
        ProfileColor::Green,
        ProfileColor::Purple,
        ProfileColor::Orange,
        ProfileColor::Teal,
        ProfileColor::Pink,
        ProfileColor::Red,
        ProfileColor::Gray,
    ];

    /// RGB color 0xRRGGBB.
    pub fn rgb(self) -> u32 {
        match self {
            // Dark enough for white letters in the monogram (contrast >= 4:1).
            ProfileColor::Orange => 0xC2580A,
            ProfileColor::Blue => 0x2F6BD8,
            ProfileColor::Green => 0x1D8251,
            ProfileColor::Purple => 0x7646D1,
            ProfileColor::Red => 0xCF3A3F,
            ProfileColor::Teal => 0x0B7F76,
            ProfileColor::Pink => 0xC2366F,
            ProfileColor::Gray => 0x646874,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ProfileColor::Orange => "oranye",
            ProfileColor::Blue => "biru",
            ProfileColor::Green => "hijau",
            ProfileColor::Purple => "ungu",
            ProfileColor::Red => "merah",
            ProfileColor::Teal => "teal",
            ProfileColor::Pink => "merah muda",
            ProfileColor::Gray => "abu-abu",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|c| format!("{c:?}").to_lowercase() == s || c.label() == s)
    }

    /// A color not yet used by another profile (or cycle around).
    pub fn next_free(used: &[ProfileColor]) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| !used.contains(c))
            .unwrap_or(Self::ALL[used.len() % Self::ALL.len()])
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProfileMode {
    #[default]
    Swap,
    Parallel {
        data_dir: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum McpPolicy {
    #[default]
    Shared,
    PerProfile,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CliLink {
    /// The profile uses `~/.claude` (env var not set).
    #[default]
    None,
    /// Per-profile `CLAUDE_CONFIG_DIR`.
    ConfigDir { dir: PathBuf },
    /// Swap the global `~/.claude` credentials (only when no Claude Code session is running).
    GlobalSwap,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProfileStatus {
    #[default]
    Ready,
    NeedsLogin,
    Unsaved,
    Broken {
        reason: String,
    },
}

impl ProfileStatus {
    pub fn label(&self) -> &'static str {
        match self {
            ProfileStatus::Ready => "siap",
            ProfileStatus::NeedsLogin => "perlu login",
            ProfileStatus::Unsaved => "belum disimpan",
            ProfileStatus::Broken { .. } => "rusak",
        }
    }
}

impl fmt::Display for ProfileStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// An account profile. Stored in `profiles/<id>/profile.toml` (without secrets).
/// "Active" is not stored: it is computed from live UUID == `account_uuid`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    #[serde(default)]
    pub color: ProfileColor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_uuid: Option<AccountUuid>,
    #[serde(default)]
    pub mode: ProfileMode,
    #[serde(default)]
    pub mcp: McpPolicy,
    #[serde(default)]
    pub cli: CliLink,
    #[serde(default)]
    pub status: ProfileStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_fingerprint: Option<Fingerprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
}

impl Profile {
    pub fn new(name: impl Into<String>, color: ProfileColor) -> Self {
        Profile {
            id: ProfileId::new(),
            name: name.into(),
            color,
            email_hint: None,
            account_uuid: None,
            mode: ProfileMode::Swap,
            mcp: McpPolicy::Shared,
            cli: CliLink::None,
            status: ProfileStatus::Ready,
            key_fingerprint: None,
            captured_at: None,
            last_used_at: None,
            hotkey: None,
            created_at: Utc::now(),
        }
    }

    pub fn is_parallel(&self) -> bool {
        matches!(self.mode, ProfileMode::Parallel { .. })
    }

    pub fn parallel_dir(&self) -> Option<&PathBuf> {
        match &self.mode {
            ProfileMode::Parallel { data_dir } => Some(data_dir),
            ProfileMode::Swap => None,
        }
    }

    /// Name + email hint, if any.
    pub fn display_name(&self) -> String {
        match &self.email_hint {
            Some(e) if !e.is_empty() => format!("{} ({e})", self.name),
            _ => self.name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_uuid_normalizes() {
        let u = AccountUuid::parse(" 3F2A8C1E-0000-4000-8000-000000000001 ").unwrap();
        assert_eq!(u.as_str(), "3f2a8c1e-0000-4000-8000-000000000001");
        assert_eq!(u.short(), "3f2a8c1e…");
        assert!(AccountUuid::parse("bukan-uuid").is_none());
    }

    #[test]
    fn profile_roundtrips_through_toml() {
        let mut p = Profile::new("Kantor", ProfileColor::Blue);
        p.account_uuid = AccountUuid::parse("3f2a8c1e-0000-4000-8000-000000000001");
        p.mode = ProfileMode::Parallel {
            data_dir: PathBuf::from("C:/x/instances/a"),
        };
        p.cli = CliLink::ConfigDir {
            dir: PathBuf::from("C:/Users/u/.claude-profiles/kantor"),
        };
        p.status = ProfileStatus::Broken {
            reason: "uji".into(),
        };
        let s = toml::to_string_pretty(&p).unwrap();
        let back: Profile = toml::from_str(&s).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn color_next_free() {
        assert_eq!(ProfileColor::next_free(&[]), ProfileColor::Blue);
        assert_eq!(
            ProfileColor::next_free(&[ProfileColor::Blue]),
            ProfileColor::Green
        );
        assert_eq!(ProfileColor::parse("Hijau"), Some(ProfileColor::Green));
        assert_eq!(ProfileColor::parse("teal"), Some(ProfileColor::Teal));
    }
}
