//! Other platforms (Linux, etc.): Claude Desktop is not officially available. The host
//! reports "unsupported" so the CLI can still be compiled and tested in CI.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mca_core::HostError;
use mca_core::host::{
    ClaudeHost, ClaudeInstall, ClaudeInstance, CliEnv, KeyFingerprint, LinkKind, ProcInfo,
    QuitOutcome,
};

fn unsupported<T>() -> Result<T, HostError> {
    Err(HostError::Unsupported(
        "Claude Desktop hanya tersedia di Windows dan macOS".into(),
    ))
}

#[derive(Default)]
pub struct FallbackHost;

impl ClaudeHost for FallbackHost {
    fn detect(&self) -> Result<Vec<ClaudeInstall>, HostError> {
        Ok(vec![])
    }
    fn instances(&self, _: &ClaudeInstall) -> Result<Vec<ClaudeInstance>, HostError> {
        Ok(vec![])
    }
    fn quit_gracefully(
        &self,
        _: &ClaudeInstall,
        _: &ClaudeInstance,
        _: Duration,
    ) -> Result<QuitOutcome, HostError> {
        unsupported()
    }
    fn force_kill(&self, _: &ClaudeInstance) -> Result<(), HostError> {
        unsupported()
    }
    fn launch(&self, _: &ClaudeInstall, _: Option<&Path>) -> Result<Option<u32>, HostError> {
        unsupported()
    }
}

pub struct FallbackKeys;
impl KeyFingerprint for FallbackKeys {
    fn fingerprint(&self, data_dir: &Path) -> Result<Option<mca_core::Fingerprint>, HostError> {
        Ok(crate::local_state_fingerprint(data_dir))
    }
}

#[derive(Default)]
pub struct FallbackCliEnv;
impl CliEnv for FallbackCliEnv {
    fn home(&self) -> PathBuf {
        crate::paths::home()
    }
    fn set_default_config_dir(&self, _: Option<&Path>) -> Result<(), HostError> {
        unsupported()
    }
    fn default_config_dir(&self) -> Result<Option<PathBuf>, HostError> {
        Ok(std::env::var_os(mca_core::cli::ENV_VAR).map(PathBuf::from))
    }
    fn running_claude_code(&self) -> Result<Vec<ProcInfo>, HostError> {
        Ok(crate::procs::claude_code_processes(
            &crate::procs::snapshot(),
            &[],
        ))
    }
    fn link(&self, src: &Path, dst: &Path) -> Result<LinkKind, HostError> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(src, dst)?;
            Ok(LinkKind::Symlink)
        }
        #[cfg(not(unix))]
        {
            std::fs::copy(src, dst)?;
            Ok(LinkKind::Copy)
        }
    }
    fn read_credentials(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, HostError> {
        unsupported()
    }
    fn write_credentials(&self, _: Option<&[u8]>) -> Result<(), HostError> {
        unsupported()
    }
}
