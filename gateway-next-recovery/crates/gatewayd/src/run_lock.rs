//! Single-instance guard for the on-disk database.
//!
//! Two gateways sharing one SQLite directory could load different plugin
//! catalogs and then invalidate each other's verification state. The lock is an
//! OS-level exclusive handle on a dedicated file: it is released automatically
//! when the process exits or crashes, so no stale marker survives a restart.
//!
//! `Store` itself keeps supporting concurrent connections; only the long-running
//! `gatewayd` process takes this lock. Mock-only mode never touches data.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

const LOCK_FILE: &str = "gatewayd.lock";

/// Held for the lifetime of the process; dropping it or exiting releases the lock.
#[derive(Debug)]
pub struct RunLock {
    _file: File,
    path: PathBuf,
}

impl RunLock {
    pub fn acquire(data_dir: &Path) -> io::Result<Self> {
        let path = data_dir.join(LOCK_FILE);
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // A zero share mode makes a second open fail at the OS level; the
            // handle itself is the lock and is released on process exit.
            options.share_mode(0);
        }
        let file = options.open(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // LOCK_EX | LOCK_NB: fail fast instead of blocking a second instance.
            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if result != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Self { _file: file, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_instance_cannot_take_the_same_directory() {
        let dir = tempfile::tempdir().unwrap();
        let first = RunLock::acquire(dir.path()).unwrap();
        assert!(first.path().exists());
        assert!(RunLock::acquire(dir.path()).is_err());
        drop(first);
        // Releasing the guard allows a clean restart.
        assert!(RunLock::acquire(dir.path()).is_ok());
    }

    #[test]
    fn different_directories_do_not_conflict() {
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let _first = RunLock::acquire(one.path()).unwrap();
        assert!(RunLock::acquire(two.path()).is_ok());
    }
}
