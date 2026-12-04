//! Exclusive switch lock (`state/switch.lock`), shared by the app & CLI.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

use crate::error::EngineError;

/// Released automatically when dropped (or when the process dies).
#[derive(Debug)]
pub struct SwitchLock {
    file: File,
}

impl SwitchLock {
    pub fn acquire(path: &Path) -> Result<Self, EngineError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(SwitchLock { file }),
            Err(TryLockError::WouldBlock) => Err(EngineError::Busy),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }
}

impl Drop for SwitchLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("switch.lock");
        let a = SwitchLock::acquire(&p).unwrap();
        assert!(matches!(SwitchLock::acquire(&p), Err(EngineError::Busy)));
        drop(a);
        SwitchLock::acquire(&p).unwrap();
    }
}
