//! A small cache for values computed from files on disk (library counts, store items). An entry is valid
//! while the files it was computed from keep the same (modification time, size); a save, rename or
//! delete changes that stamp, so the next call computes again. A missing file has its own stamp.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// (modification time, size) of one file; None when the file doesn't exist.
type Stamp = Option<(Option<SystemTime>, u64)>;

fn stamp(path: &Path) -> Stamp {
    std::fs::metadata(path).ok().map(|m| (m.modified().ok(), m.len()))
}

/// Values of type `T` keyed by a path, each valid for one set of files.
pub struct FileCache<T: Clone> {
    map: Mutex<BTreeMap<PathBuf, (Vec<Stamp>, T)>>,
}

impl<T: Clone> FileCache<T> {
    pub const fn new() -> Self {
        FileCache {
            map: Mutex::new(BTreeMap::new()),
        }
    }

    /// The cached value for `key` when `files` still have the stamps it was computed with; otherwise
    /// `compute()` runs and its result is kept. The stamps are taken before computing, so a file that
    /// changes meanwhile makes the next call compute again.
    pub fn get_or(&self, key: &Path, files: &[PathBuf], compute: impl FnOnce() -> T) -> T {
        let stamps: Vec<Stamp> = files.iter().map(|f| stamp(f)).collect();
        if let Ok(map) = self.map.lock() {
            if let Some((cached, value)) = map.get(key) {
                if *cached == stamps {
                    return value.clone();
                }
            }
        }
        let value = compute();
        if let Ok(mut map) = self.map.lock() {
            map.insert(key.to_path_buf(), (stamps, value.clone()));
        }
        value
    }
}

impl<T: Clone> Default for FileCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
thread_local! {
    static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts one read of a data file (tests only: each test thread counts its own reads).
#[cfg(test)]
pub fn note_read() {
    READS.with(|c| c.set(c.get() + 1));
}

#[cfg(not(test))]
#[inline]
pub fn note_read() {}

/// The reads counted so far on this thread.
#[cfg(test)]
pub fn reads() -> usize {
    READS.with(|c| c.get())
}
