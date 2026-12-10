//! Shared helpers for the ffsolve integration tests.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ff_physics::Corpus;

/// A fresh directory under `%TEMP%\<prefix>...` (C# `Path.GetTempPath()` +
/// a GUID), deleted when dropped, so a test can never write over the real
/// record in solver/docs.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(parent: &str, prefix: &str) -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let unique = format!("{prefix}{}-{}-{nanos}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(parent).join(unique);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// C# `TemporaryCorpus`: a throwaway corpus in the temp directory with an
/// empty level directory (the derived columns are then all zero).
#[allow(dead_code)]
pub fn temporary_corpus() -> (Corpus, TempDir) {
    let root = TempDir::new("ffsolve-tests", "");
    let levels = root.path().join("levels");
    std::fs::create_dir_all(&levels).unwrap();
    let corpus = Corpus::resolve(Some(&levels), Some(&root.path().join("solution"))).unwrap();
    (corpus, root)
}

/// `Assert.AreEqual(expected, actual, delta)`.
#[allow(dead_code)]
pub fn close(expected: f64, actual: f64, delta: f64) -> bool {
    (expected - actual).abs() <= delta
}
