//! Single-instance process lock held before opening Koma's databases (ADR-0027).

use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use thiserror::Error;

/// File created inside the application data directory to guard against concurrent instances.
pub const LOCK_FILE_NAME: &str = "koma.lock";

/// Errors returned by [`InstanceLock::acquire`].
///
/// Messages are static and never include directory paths or file names (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum InstanceError {
    /// Another Koma process already holds the lock file.
    #[error("another Koma instance is already running")]
    AlreadyRunning,
    /// The lock directory or lock file could not be created, opened, or locked.
    #[error("could not acquire single-instance lock")]
    Io(io::ErrorKind),
}

/// Exclusive process lock released automatically when dropped or when the process exits.
pub struct InstanceLock {
    file: File,
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // Release the lock explicitly before closing the descriptor so a concurrent
        // `fork()` before `exec()` holding a duplicated fd cannot keep the lock alive.
        let _ = self.file.unlock();
    }
}

impl fmt::Debug for InstanceLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstanceLock").finish_non_exhaustive()
    }
}

impl InstanceLock {
    /// Acquires the single-instance lock file inside `dir`, creating `dir` if needed.
    ///
    /// # Errors
    /// Returns [`InstanceError::AlreadyRunning`] if another instance holds the lock, or
    /// [`InstanceError::Io`] if `dir` is empty or the lock file cannot be prepared or locked.
    pub fn acquire(dir: &Path) -> Result<Self, InstanceError> {
        if dir.as_os_str().is_empty() {
            return Err(InstanceError::Io(io::ErrorKind::InvalidInput));
        }
        crate::dirs::create_private(dir).map_err(|err| InstanceError::Io(err.kind()))?;
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(dir.join(LOCK_FILE_NAME))
            .map_err(|err| InstanceError::Io(err.kind()))?;
        file.try_lock().map_err(map_try_lock_error)?;
        Ok(Self { file })
    }
}

fn map_try_lock_error(error: TryLockError) -> InstanceError {
    match error {
        TryLockError::WouldBlock => InstanceError::AlreadyRunning,
        TryLockError::Error(err) => InstanceError::Io(err.kind()),
    }
}

#[cfg(test)]
mod tests;
