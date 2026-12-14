//! featherplay's logic that needs no window (ARCHITECTURE.md, "Phase 3"). The app crate
//! keeps the pages, the UI bridge, the windows and startup, and calls in here.
//!
//! `controller` is the loop that plays: the window's `Action`s and the integrations'
//! `UiCommand`s come in on channels, with `Options` at the start, and every `UiEvent` goes
//! out through one callback (`UiLink`). Beside it run `scrobbler` (Last.fm, ListenBrainz)
//! and `presence` (Discord, on a thread of its own).
//!
//! `diagnostics` has the log file, the crash files and the Copy diagnostics text; `log!`
//! writes to the log, here and in the app. `link` parses a link pasted into the search
//! field, and `suggest` paces the suggestions under it. `place` is where a pick leads or a
//! queue came from, which the app maps to its pages. `updates` checks for a newer release
//! and downloads its setup. `task` has the detached task helpers everything here spawns
//! with. `catalog` is the data source the pages and the controller share: the music API, or
//! the recorded `fixtures`. `window_place` is where the main window opens, from the place it
//! was left. `playlist_edit` moves songs within a playlist on the page's list, and puts them
//! back if the write fails. `stats` is the Stats page's numbers from the play record.

/// Writes a line to the log file (`diagnostics`), prefixed with the time and the seconds
/// since start; debug builds print it to stderr too.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::diagnostics::write(format_args!($($arg)*))
    };
}

pub mod catalog;
pub mod controller;
pub mod diagnostics;
pub mod fixtures;
pub mod link;
pub mod place;
pub mod playlist_edit;
pub mod presence;
pub mod scrobbler;
pub mod stats;
pub mod suggest;
pub mod task;
pub mod updates;
pub mod window_place;

/// A fresh, empty folder for a test, `test-{name}-{pid}-{seq}` under `FEATHERPLAY_HOME` or
/// the workspace's `target/tmp` (never on C:), removed on drop.
#[cfg(test)]
pub(crate) struct TestHome(std::path::PathBuf);

#[cfg(test)]
impl std::ops::Deref for TestHome {
    type Target = std::path::Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(test)]
impl AsRef<std::path::Path> for TestHome {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
pub(crate) fn test_home(name: &str) -> TestHome {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::env::var_os("FEATHERPLAY_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| option_env!("CARGO_TARGET_TMPDIR").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("CARGO_TARGET_DIR")
                .filter(|v| !v.is_empty())
                .map(|d| PathBuf::from(d).join("tmp"))
        })
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(|p| p.parent())
                .expect("workspace root")
                .join("target")
                .join("tmp")
        });
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = base.join(format!("test-{name}-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the test's folder");
    TestHome(dir)
}
