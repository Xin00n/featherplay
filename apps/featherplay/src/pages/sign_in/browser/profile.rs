//! The browser's temporary profile: `{cache}/signin-{pid}-{random}`, made for one sign-in
//! and deleted after it; on Linux, for a Snap or a Flatpak, `featherplay-signin-{pid}-{random}`
//! in the folder its sandbox lets it reach. A crash or a kill leaves it behind, so every start
//! deletes the ones other processes left (`sweep`), as the yt-dlp cookie files are swept.

use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Every temporary profile's folder name in the app's cache starts with this.
pub const PREFIX: &str = "signin-";

/// And in a sandbox's folder, which other programs share.
#[cfg(unix)]
pub const SANDBOX_PREFIX: &str = "featherplay-signin-";

/// Makes a new, empty profile folder named `{prefix}{pid}-{random}` in `dir` (created if
/// needed).
pub fn create(dir: &Path, prefix: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let mut last = None;
    for _ in 0..8 {
        let path = dir.join(format!("{}{:016x}", ours(prefix), random()));
        // `create_dir`, not `_all`: a folder that's already there is never reused.
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("no free profile name")))
}

/// Writes `preferences` as the new `profile`'s `Default/Preferences`, which the browser reads
/// as it starts (`Browser::preferences`).
pub fn seed(profile: &Path, preferences: &str) -> io::Result<()> {
    let default = profile.join("Default");
    std::fs::create_dir_all(&default)?;
    std::fs::write(default.join("Preferences"), preferences)
}

/// Deletes `profile`, retrying while the browser's processes still hold files in it. Says
/// whether it's gone.
pub fn remove(profile: &Path, tries: u32, pause: Duration) -> bool {
    for i in 0..tries.max(1) {
        match std::fs::remove_dir_all(profile) {
            Ok(()) => return true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
            Err(_) if i + 1 < tries => std::thread::sleep(pause),
            Err(_) => {}
        }
    }
    !profile.exists()
}

/// Deletes the temporary profiles other processes left in `cache` (on Linux, and in the Snaps'
/// and Flatpaks' folders); returns how many went.
pub fn sweep(cache: &Path) -> usize {
    let swept = sweep_in(cache, PREFIX);
    #[cfg(unix)]
    let swept = featherplay_platform::browsers::sandbox_profile_folders()
        .iter()
        .fold(swept, |n, dir| n + sweep_in(dir, SANDBOX_PREFIX));
    swept
}

/// Deletes the profiles other processes left in `dir`. Only folders (never a link) named
/// `{prefix}*` directly in `dir` are touched, and never this process's own.
fn sweep_in(dir: &Path, prefix: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mine = ours(prefix);
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // `file_type` doesn't follow links: a junction or a symlink isn't a directory here.
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if !is_dir || !name.starts_with(prefix) || name.starts_with(&mine) {
            continue;
        }
        if std::fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// This process's prefix: `{prefix}{pid}-`.
fn ours(prefix: &str) -> String {
    format!("{prefix}{}-", std::process::id())
}

/// Unpredictable enough for a folder name (std's per-process random hash keys).
fn random() -> u64 {
    let mut h = std::hash::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::scratch;

    #[test]
    fn a_profile_is_a_new_folder_under_the_cache_dir() {
        let Some(dir) = scratch("profile") else {
            return;
        };
        let cache = dir.join("cache");
        let a = create(&cache, PREFIX).unwrap();
        let b = create(&cache, PREFIX).unwrap();
        assert_ne!(a, b);
        for p in [&a, &b] {
            assert_eq!(p.parent(), Some(cache.as_path()));
            assert!(p.is_dir());
            let name = p.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with(&ours(PREFIX)), "{name}");
        }
        assert!(remove(&a, 1, Duration::ZERO));
        assert!(!a.exists());
        // Already gone counts as removed.
        assert!(remove(&a, 1, Duration::ZERO));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_browsers_preferences_go_in_before_it_starts() {
        let Some(dir) = scratch("seed") else { return };
        let cache = dir.join("cache");
        let p = create(&cache, PREFIX).unwrap();
        let prefs = featherplay_platform::browsers::VIVALDI
            .preferences
            .expect("Vivaldi's exit confirmation is turned off");
        seed(&p, prefs).unwrap();
        let written = std::fs::read_to_string(p.join("Default").join("Preferences")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert_eq!(
            v["vivaldi"]["system"]["show_exit_confirmation_dialog"],
            false
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_sweep_deletes_only_other_processes_signin_folders() {
        let Some(cache) = scratch("sweep") else {
            return;
        };
        let left = cache.join("signin-1-abc");
        std::fs::create_dir_all(left.join("Default")).unwrap();
        std::fs::write(left.join("Default").join("Cookies"), b"x").unwrap();
        let mine = create(&cache, PREFIX).unwrap();
        let file = cache.join("signin-2-file");
        std::fs::write(&file, b"x").unwrap();
        for keep in ["webview2", "tmp", "covers", "xsignin-3"] {
            std::fs::create_dir_all(cache.join(keep)).unwrap();
        }

        assert_eq!(sweep_in(&cache, PREFIX), 1);
        assert!(!left.exists());
        assert!(mine.exists(), "this process's own profile stays");
        assert!(file.exists(), "a file isn't a profile");
        for keep in ["webview2", "tmp", "covers", "xsignin-3"] {
            assert!(cache.join(keep).exists(), "{keep}");
        }
        assert_eq!(sweep_in(&cache.join("missing"), PREFIX), 0);
        std::fs::remove_dir_all(&cache).unwrap();
    }

    /// In a sandbox's folder, which other programs share, only `featherplay-signin-*`
    /// folders go.
    #[cfg(unix)]
    #[test]
    fn in_a_sandboxs_folder_the_sweep_deletes_only_featherplays_profiles() {
        let Some(common) = scratch("sweep-snap") else {
            return;
        };
        let left = common.join("featherplay-signin-1-abc");
        std::fs::create_dir_all(left.join("Default")).unwrap();
        let mine = create(&common, SANDBOX_PREFIX).unwrap();
        assert!(
            mine.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&ours(SANDBOX_PREFIX))
        );
        for keep in ["signin-2-abc", "chromium", "featherplay"] {
            std::fs::create_dir_all(common.join(keep)).unwrap();
        }
        assert_eq!(sweep_in(&common, SANDBOX_PREFIX), 1);
        assert!(!left.exists() && mine.exists());
        for keep in ["signin-2-abc", "chromium", "featherplay"] {
            assert!(common.join(keep).exists(), "{keep}");
        }
        std::fs::remove_dir_all(&common).unwrap();
    }
}
