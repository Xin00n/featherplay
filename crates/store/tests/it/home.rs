//! Test homes: fresh folders under `FEATHERPLAY_HOME`, or `CARGO_TARGET_TMPDIR` when unset,
//! so no test writes to C: or to a real profile.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use featherplay_store::Paths;

/// `FEATHERPLAY_HOME` as it was when first asked for, falling back to `CARGO_TARGET_TMPDIR`.
/// `paths_honour_featherplay_home` reads it through here before it changes the variable, so
/// a test running alongside never sees the temporary value.
pub fn base() -> &'static Path {
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        std::env::var_os("FEATHERPLAY_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")))
    })
}

/// A fresh home directory that is removed on drop, even if the test panics.
pub struct TestHome(pub PathBuf);

impl TestHome {
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = base().join(format!("test-{name}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }

    pub fn paths(&self) -> Paths {
        Paths::from_home(&self.0)
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
