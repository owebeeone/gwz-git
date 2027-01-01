//! Git's lock on the index.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// The file `index.lock`. While it is there, no command of Git changes the index, and those
/// that change a working tree with a branch, such as `git switch`, do not begin.
#[derive(Debug)]
pub(super) struct IndexLock(PathBuf);

impl IndexLock {
    /// Fails if another command has the lock.
    pub(super) fn take(git_dir: &Path) -> io::Result<Self> {
        let path = git_dir.join("index.lock");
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
