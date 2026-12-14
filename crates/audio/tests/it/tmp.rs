//! Startup cleanup of `{cache}/tmp`: only the engine's own leftovers go.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use featherplay_audio::clear_stale_temp;

/// A fresh folder under `FEATHERPLAY_HOME`, or `CARGO_TARGET_TMPDIR` when unset (so never on
/// C: or in a real profile), removed on drop.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> TestDir {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::var_os("FEATHERPLAY_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("test-{name}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TestDir(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "Windows only: elsewhere a file another process holds open still counts as unused"
)]
fn removes_only_our_unused_temp_files() {
    let dir = TestDir::new("tmp-cleanup");
    let d = &dir.0;
    fs::write(d.join("featherplay-audio-a1B2c3"), b"stale audio").unwrap();
    fs::write(d.join("featherplay-audio-x9"), b"").unwrap();
    // Someone else's files, and a folder that happens to share the prefix.
    fs::write(d.join("notes.txt"), b"keep").unwrap();
    fs::write(d.join("other-featherplay-audio-1"), b"keep").unwrap();
    fs::create_dir(d.join("featherplay-audio-dir")).unwrap();
    // A temp file still open, as another running instance would hold it.
    let open_path = d.join("featherplay-audio-open");
    let held = fs::File::create(&open_path).unwrap();

    assert_eq!(clear_stale_temp(d), 2);

    let mut left: Vec<String> = fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "featherplay-audio-dir",
            "featherplay-audio-open",
            "notes.txt",
            "other-featherplay-audio-1"
        ]
    );
    drop(held);
    assert_eq!(clear_stale_temp(d), 1, "closed, it is stale too");
}

#[test]
fn a_missing_folder_is_fine() {
    let dir = TestDir::new("tmp-missing");
    assert_eq!(clear_stale_temp(&dir.0.join("nope")), 0);
}
