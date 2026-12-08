//! One writer per data directory.

use crate::IngestError;
use std::fs::{File, TryLockError};
use std::path::Path;

/// Held while the indexes under a data directory are being written. The operating system drops
/// it when the process ends, however it ends, so there is no stale lock to clean up.
#[derive(Debug)]
pub struct IngestLock(#[expect(dead_code, reason = "held for its lock")] File);

impl IngestLock {
    /// Fails at once if another process holds the lock.
    pub fn acquire(data_dir: &Path) -> Result<Self, IngestError> {
        let path = data_dir.join("ingest.lock");
        let io = |source| IngestError::Io {
            path: path.display().to_string(),
            source,
        };
        std::fs::create_dir_all(data_dir).map_err(io)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io)?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => {
                Err(IngestError::Locked(data_dir.display().to_string()))
            }
            Err(TryLockError::Error(e)) => Err(io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_writer_is_refused_until_the_first_is_done() {
        let dir = tempfile::tempdir().unwrap();
        let first = IngestLock::acquire(dir.path()).unwrap();
        assert!(matches!(
            IngestLock::acquire(dir.path()),
            Err(IngestError::Locked(_))
        ));
        drop(first);
        IngestLock::acquire(dir.path()).unwrap();
    }
}
