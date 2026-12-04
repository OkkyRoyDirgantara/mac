//! Typed errors for `mca-core`.

use std::path::PathBuf;

use crate::engine::Step;

/// Errors from the [`crate::host`] (OS) implementations.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("tidak ditemukan: {0}")]
    NotFound(String),
    #[error("tidak didukung di platform ini: {0}")]
    Unsupported(String),
    #[error("panggilan OS gagal: {0}")]
    Os(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// The compatibility guard rejected an operation.
#[derive(Debug, thiserror::Error)]
pub enum GuardError {
    #[error("Claude Desktop tidak ditemukan di komputer ini")]
    NoInstall,
    #[error("tidak ada layout di auth manifest untuk instalasi {0}")]
    NoLayout(String),
    #[error(
        "versi Claude {version} di luar rentang teruji ({range}) untuk layout {layout}. Jalankan `mca doctor`"
    )]
    UntestedVersion {
        version: String,
        range: String,
        layout: String,
    },
    #[error("versi Claude tidak diketahui; jalankan `mca doctor`")]
    UnknownVersion,
    #[error("data dir Claude tidak ditemukan: {0}")]
    NoDataDir(PathBuf),
    #[error("config Claude tidak bisa dibaca: {0}")]
    Config(String),
    #[error("auth manifest tidak valid: {0}")]
    Manifest(String),
}

impl GuardError {
    /// Only the Claude version is untested or unknown. That blocks writing login files (Swap),
    /// not operations that only read them.
    pub fn is_version(&self) -> bool {
        matches!(self, Self::UntestedVersion { .. } | Self::UnknownVersion)
    }
}

/// Vault / capture / restore / snapshot errors.
#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "{0} masih berisi data (Claude belum tertutup bersih). Buka lalu tutup Claude sekali lagi"
    )]
    NotEmpty(String),
    #[error("config tidak valid: {0}")]
    Config(String),
    #[error("vault rusak: {0}")]
    Corrupt(String),
    #[error("vault tidak ada: {0}")]
    Missing(PathBuf),
}

impl VaultError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        VaultError::Io {
            path: path.into(),
            source,
        }
    }
}

/// Switch engine errors. Messages are in Indonesian because they are shown directly to the user.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("switch lain sedang berjalan (app atau CLI). Tunggu sampai selesai")]
    Busy,
    #[error("ada switch yang terputus. Jalankan pemulihan dulu (`mca recover` atau buka aplikasi)")]
    PendingRecovery,
    #[error(transparent)]
    Guard(#[from] GuardError),
    #[error("profil tidak ditemukan: {0}")]
    NoProfile(String),
    #[error("profil \"{0}\" belum punya login tersimpan. Login dulu lewat \"Tambah akun\"")]
    NoCapture(String),
    #[error("profil \"{name}\" berstatus {status}; login ulang diperlukan")]
    TargetNotReady { name: String, status: String },
    #[error("profil \"{0}\" memakai mode Paralel; jalankan dengan `mca launch`, bukan switch")]
    TargetIsParallel(String),
    #[error(
        "kunci enkripsi Claude berubah sejak profil \"{0}\" disimpan (user/mesin lain atau Claude dipasang ulang). Login ulang diperlukan"
    )]
    FingerprintMismatch(String),
    #[error("Claude tidak menutup dalam batas waktu")]
    QuitTimeout,
    #[error("dibatalkan")]
    Cancelled,
    #[error("Claude sedang memasang update. Tunggu update selesai lalu coba lagi")]
    UpdateInProgress,
    #[error("Claude masih berjalan; file tidak disentuh")]
    ClaudeRunning,
    #[error("langkah {step:?} gagal: {source}")]
    Step {
        step: Step,
        #[source]
        source: Box<EngineError>,
    },
    #[error("switch gagal dan file Claude sudah dikembalikan ke kondisi semula: {0}")]
    RolledBack(Box<EngineError>),
    #[error(transparent)]
    Vault(#[from] VaultError),
    #[error(transparent)]
    Host(#[from] HostError),
    #[error("profil: {0}")]
    Store(String),
    #[error("journal switch: {0}")]
    Journal(String),
    #[error("{0}")]
    Other(String),
    /// Used by crash-injection tests: the engine stops abruptly without cleanup.
    #[error("crash disimulasikan di {0}")]
    InjectedCrash(String),
}

impl EngineError {
    pub fn at(step: Step, source: impl Into<EngineError>) -> Self {
        let source = source.into();
        match source {
            // Let simulated crashes and errors that already carry a step pass through as is.
            EngineError::InjectedCrash(_) | EngineError::Step { .. } => source,
            other => EngineError::Step {
                step,
                source: Box::new(other),
            },
        }
    }

    pub fn is_injected_crash(&self) -> bool {
        matches!(self, EngineError::InjectedCrash(_))
    }
}

impl From<std::io::Error> for EngineError {
    fn from(e: std::io::Error) -> Self {
        EngineError::Other(e.to_string())
    }
}
