//! Every integration test of `controller` in one test program, one module per area.
//! Run them with `cargo nextest run` (one process per test); see `.config/nextest.toml`.
#![allow(
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "tests report skips and measurements"
)]

mod diagnostics;
mod live;
mod live_age;
mod play_probe;
mod playing_from;
mod resolve_steps;
mod song_menu_queue;
mod timing;
mod updates;

/// A fresh, empty folder for a test, `test-{name}-{pid}-{seq}` under `FEATHERPLAY_HOME` or
/// `CARGO_TARGET_TMPDIR` (never on C:), removed on drop.
struct TestHome(std::path::PathBuf);

impl std::ops::Deref for TestHome {
    type Target = std::path::Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<std::path::Path> for TestHome {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_home(name: &str) -> TestHome {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::env::var_os("FEATHERPLAY_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = base.join(format!("test-{name}-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the test's folder");
    TestHome(dir)
}
