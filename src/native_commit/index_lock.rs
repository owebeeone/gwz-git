//! Git's lock on the index.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// The file `index.lock`. While it is there, no command of Git changes the index, and those
/// that change a working tree with a branch, such as `git switch`, do not begin.
#[derive(Debug)]
pub(super) struct IndexLock(PathBuf);

impl IndexLock {
    /// Where the lock of the repository with `git_dir` is.
    pub(super) fn of(git_dir: &Path) -> PathBuf {
        git_dir.join("index.lock")
    }

    /// Fails if another command has the lock.
    pub(super) fn take(git_dir: &Path) -> io::Result<Self> {
        let path = Self::of(git_dir);
        let new = OpenOptions::new().write(true).create_new(true).open(&path);
        new.map(|_| Self(path))
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        // If it stays, every later command names it.
        let _ = fs::remove_file(&self.0);
    }
}
