//! `mca-core` — the domain, vault, and switch engine of Multi Account Claude.
//!
//! This crate depends on neither the UI nor OS APIs. All interaction with the
//! operating system (detecting Claude, quit, launch, keystore) goes through the traits in
//! [`host`], implemented by `mca-platform` and by the fakes in
//! [`testutil`] (feature `test-support`).
//!
//! Principles (see `docs/03-architecture.md`):
//! 1. Live data is the source of truth.
//! 2. Fail-safe: when in doubt → stop before modifying Claude's files.
//! 3. Tokens and cookies are moved as opaque blobs, never decrypted.

pub mod backup;
pub mod cli;
pub mod config;
pub mod doctor;
pub mod drift;
pub mod engine;
pub mod error;
pub mod export;
pub mod fsutil;
pub mod host;
pub mod ipc;
pub mod journal;
pub mod launcher;
pub mod lock;
pub mod manifest;
pub mod mcp;
pub mod model;
pub mod parallel;
pub mod paths;
pub mod settings;
pub mod store;
pub mod vault;

#[cfg(any(test, feature = "test-support"))]
pub mod testutil;

pub use error::{EngineError, GuardError, HostError, VaultError};
pub use model::{
    AccountUuid, CliLink, Fingerprint, McpPolicy, Profile, ProfileColor, ProfileId, ProfileMode,
    ProfileStatus,
};

/// Application version (used in export and doctor).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
