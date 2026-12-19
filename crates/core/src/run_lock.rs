//! One run on the desktop at a time, across processes: the app, the CLI and the MCP server each
//! hold this lock while their agent runs. Two agents would fight over one mouse, and the app's
//! always-listening microphone would hear a run it did not start and could start another.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

/// Held for as long as a run lasts; dropping it (or the process ending) frees the desktop.
#[derive(Debug)]
pub struct RunLock(#[allow(dead_code)] File);

/// What a refused run tells its user.
pub const BUSY: &str =
    "another myDive run is using the desktop (the app, the CLI or the MCP server)";

impl RunLock {
    /// Takes the desktop, or None while another run has it.
    pub fn take() -> io::Result<Option<Self>> {
        Self::take_at(&default_path())
    }

    pub fn take_at(path: &Path) -> io::Result<Option<Self>> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}

/// In the user's temporary folder, which the app, a terminal and an MCP client share.
pub fn default_path() -> PathBuf {
    std::env::temp_dir().join("mydive-run.lock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_run_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run.lock");
        let first = RunLock::take_at(&path).unwrap();
        assert!(first.is_some());
        assert!(RunLock::take_at(&path).unwrap().is_none(), "busy");
        drop(first);
        assert!(RunLock::take_at(&path).unwrap().is_some(), "free again");
    }
}
