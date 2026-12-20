use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ActingLockError {
    #[error("another MateDive agent instance is already acting")]
    AlreadyLocked,
    #[error("failed to acquire acting lock: {0}")]
    Io(#[from] io::Error),
}

/// Exclusive non-blocking single-agent file lock (`~/.matedive/acting.lock`).
pub struct ActingLock {
    _file: File,
}

impl ActingLock {
    #[cfg(unix)]
    pub fn try_acquire(path: &Path) -> Result<Self, ActingLockError> {
        use std::os::unix::io::AsRawFd;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file =
            OpenOptions::new().create(true).read(true).write(true).truncate(false).open(path)?;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
                return Err(ActingLockError::AlreadyLocked);
            }
            return Err(ActingLockError::Io(err));
        }
        Ok(Self { _file: file })
    }

    #[cfg(not(unix))]
    pub fn try_acquire(path: &Path) -> Result<Self, ActingLockError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file =
            OpenOptions::new().create(true).read(true).write(true).truncate(false).open(path)?;
        Ok(Self { _file: file })
    }
}
