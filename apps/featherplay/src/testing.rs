//! What the unit tests share.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use featherplay_core::model::{LikeStatus, Track, TrackId, VideoType};

/// A song with id `id`, titled the same and nothing else known. A test sets the fields it
/// reads: `Track { title, ..track(id) }`.
pub fn track(id: &str) -> Track {
    Track {
        id: TrackId(id.into()),
        title: id.into(),
        artists: Vec::new(),
        album: None,
        duration: None,
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        counterpart: None,
        library: None,
    }
}

/// A new, empty folder for one test, `test-<name>-<pid>-<seq>` under `FEATHERPLAY_HOME`,
/// falling back to the workspace's `target/tmp` so tests never skip or touch C:.
pub fn scratch(name: &str) -> Option<PathBuf> {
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
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    Some(dir)
}
