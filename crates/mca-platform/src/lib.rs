//! `mca-platform` — per-OS implementations of the `mca-core` host traits.
//!
//! - Windows: PackageManager (MSIX detection), Restart Manager (clean quit),
//!   `IApplicationActivationManager` (AUMID launch), registry `HKCU\Environment`.
//! - macOS: `NSRunningApplication` (quit), `open -a` (launch), Keychain.
//!
//! Claude Desktop processes are **never** matched by the name `claude.exe`,
//! because the Claude Code CLI uses the same name. See [`procs`].

pub mod ipc;
pub mod paths;
pub mod procs;
pub mod secret;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use crate::windows::{WinCliEnv as OsCliEnv, WinHost as OsHost, WinKeys as OsKeys};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use crate::macos::{MacCliEnv as OsCliEnv, MacHost as OsHost, MacKeys as OsKeys};

#[cfg(not(any(windows, target_os = "macos")))]
mod fallback;
#[cfg(not(any(windows, target_os = "macos")))]
pub use crate::fallback::{
    FallbackCliEnv as OsCliEnv, FallbackHost as OsHost, FallbackKeys as OsKeys,
};

use mca_core::host::{ClaudeHost, CliEnv, KeyFingerprint, SecretStore};

/// All host implementations for the current OS.
pub struct System {
    pub host: Box<dyn ClaudeHost>,
    pub keys: Box<dyn KeyFingerprint>,
    pub cli: Box<dyn CliEnv>,
    pub secrets: Box<dyn SecretStore>,
}

pub fn system() -> System {
    System {
        host: Box::new(OsHost),
        keys: Box::new(OsKeys),
        cli: Box::new(OsCliEnv),
        secrets: Box::new(secret::KeyringStore),
    }
}

/// Fingerprint of `os_crypt.encrypted_key` from `Local State` (still encrypted; not decrypted).
pub fn local_state_fingerprint(data_dir: &std::path::Path) -> Option<mca_core::Fingerprint> {
    use sha2::Digest;
    let text = std::fs::read_to_string(data_dir.join("Local State")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let key = v.get("os_crypt")?.get("encrypted_key")?.as_str()?;
    let digest = sha2::Sha256::digest(key.as_bytes());
    Some(mca_core::Fingerprint(hex::encode(digest)[..16].to_string()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn local_state_fingerprint_is_stable_and_short() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Local State"),
            r#"{"os_crypt":{"encrypted_key":"RFBBUEkAAA"}}"#,
        )
        .unwrap();
        let a = super::local_state_fingerprint(dir.path()).unwrap();
        assert_eq!(a.0.len(), 16);
        assert_eq!(Some(a), super::local_state_fingerprint(dir.path()));
        std::fs::write(dir.path().join("Local State"), "{}").unwrap();
        assert!(super::local_state_fingerprint(dir.path()).is_none());
    }
}
