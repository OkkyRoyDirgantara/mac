//! `mca-core` — domain, vault, dan switch engine Multi Account Claude.
//!
//! Crate ini tidak bergantung pada UI maupun API OS. Semua interaksi dengan
//! sistem operasi (deteksi Claude, quit, launch, keystore) lewat trait di
//! [`host`], yang diimplementasikan oleh `mca-platform` dan oleh fake di
//! [`testutil`] (fitur `test-support`).
//!
//! Prinsip (lihat `docs/03-arsitektur.md`):
//! 1. Data live adalah sumber kebenaran.
//! 2. Fail-safe: ragu → berhenti sebelum mengubah file Claude.
//! 3. Token dan cookie dipindahkan sebagai blob opaque, tidak pernah didekripsi.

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

/// Versi aplikasi (dipakai di ekspor dan doctor).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
