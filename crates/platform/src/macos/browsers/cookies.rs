//! The cookies a closed browser kept in its temporary profile, read from its cookie database
//! (SQLite, through rusqlite with SQLite built in), and whether a running one has written the
//! session yet. Only a sign-in's own profile is ever opened, never a profile of the user's.
//! Cookie values are never logged, printed or written here.
//!
//! - **Firefox**: `cookies.sqlite`, table `moz_cookies`, unencrypted, read as on Linux
//!   (`linux::browsers::cookies`).
//! - **Chromium**: its values are encrypted under a key in the login keychain that only the
//!   browser may read without the user's password, so they're never decrypted here: the app
//!   has the browser hand them over itself (`super::launch`). Only the names and hosts of its
//!   `cookies` table are read, to tell when the session has arrived
//!   ([`has_youtube_session`]).

use std::path::Path;

use featherplay_core::session::Cookie;
use rusqlite::{Connection, OpenFlags};

use super::Kind;

/// Why a profile's cookies couldn't be read.
#[derive(Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// A Chromium profile, whose values only the browser can decrypt: read it through the
    /// browser (`super::launch`) instead.
    Keyring,
    /// The database couldn't be read: what went wrong, never a value.
    Store(String),
}

/// The cookies the browser of `kind` kept in `profile`: Firefox's, from disk. None when it
/// kept no database (it was closed before a page set one).
pub fn read(profile: &Path, kind: Kind) -> Result<Vec<Cookie>, Unreadable> {
    match kind {
        Kind::Chromium => Err(Unreadable::Keyring),
        Kind::Firefox => firefox(profile),
    }
}

/// Whether the running browser has written a YouTube session cookie (`SAPISID` or
/// `__Secure-3PAPISID` for a `youtube.com` host) to `profile` yet. Only names and hosts are
/// read, never a value, so the keychain isn't asked. Chromium holds its database locked while
/// it runs, so a copy is read (with Firefox's `-wal`), in a folder that's deleted after.
pub fn has_youtube_session(profile: &Path, kind: Kind) -> bool {
    let (db, query) = match kind {
        Kind::Chromium => (
            ["Default/Cookies", "Default/Network/Cookies"]
                .into_iter()
                .map(|p| profile.join(p))
                .find(|p| p.is_file()),
            "SELECT 1 FROM cookies WHERE name IN ('SAPISID', '__Secure-3PAPISID') \
             AND (host_key = 'youtube.com' OR host_key LIKE '%.youtube.com') LIMIT 1",
        ),
        Kind::Firefox => (
            Some(profile.join("cookies.sqlite")).filter(|p| p.is_file()),
            "SELECT 1 FROM moz_cookies WHERE name IN ('SAPISID', '__Secure-3PAPISID') \
             AND (host = 'youtube.com' OR host LIKE '%.youtube.com') LIMIT 1",
        ),
    };
    let Some(db) = db else {
        return false;
    };
    let Ok(dir) = tempdir_beside(profile) else {
        return false;
    };
    let copy = dir.join("cookies.sqlite");
    let found = std::fs::copy(&db, &copy).is_ok() && {
        let mut wal = db.clone().into_os_string();
        wal.push("-wal");
        let _ = std::fs::copy(&wal, dir.join("cookies.sqlite-wal"));
        Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .and_then(|c| c.query_row(query, [], |_| Ok(())))
            .is_ok()
    };
    let _ = std::fs::remove_dir_all(&dir);
    found
}

/// A new, empty folder for the copy, beside the profile (in the app's cache).
fn tempdir_beside(profile: &Path) -> std::io::Result<std::path::PathBuf> {
    let parent = profile.parent().unwrap_or(profile);
    let name = profile
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = parent.join(format!("{name}.peek"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

fn store(what: &str) -> impl FnOnce(rusqlite::Error) -> Unreadable + '_ {
    // rusqlite's message names the column or the SQL, never a value.
    move |e| Unreadable::Store(format!("{what}: {e}"))
}

/// Opens an existing database for writing (`-wal` files get taken in), creating nothing.
fn open(db: &Path) -> Result<Connection, Unreadable> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(db, flags).map_err(store("opening the cookie store"))
}

fn firefox(profile: &Path) -> Result<Vec<Cookie>, Unreadable> {
    let db = profile.join("cookies.sqlite");
    if !db.is_file() {
        return Ok(Vec::new());
    }
    let db = open(&db)?;
    let schema: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(store("the store's version"))?;
    let per_second = if schema >= 16 { 1000.0 } else { 1.0 };
    let mut rows = db
        .prepare(
            "SELECT name, value, host, path, expiry, isSecure, originAttributes FROM moz_cookies",
        )
        .map_err(store("the moz_cookies table"))?;
    let rows = rows
        .query_map([], |r| {
            let text = |i| r.get::<_, Option<String>>(i).map(Option::unwrap_or_default);
            Ok(Cookie {
                name: text(0)?,
                value: text(1)?,
                domain: text(2)?,
                path: text(3)?,
                expires: Some(r.get::<_, i64>(4)? as f64 / per_second),
                secure: r.get(5)?,
                partitioned: text(6)?.contains("partitionKey="),
            })
        })
        .map_err(store("the moz_cookies table"))?;
    rows.collect::<Result<_, _>>().map_err(store("a cookie"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The session is seen by name and host while the browser runs, from a copy that's
    /// deleted after; another site's `SAPISID` (Google's own, before the redirect) isn't it.
    #[test]
    fn a_youtube_session_is_seen_by_name_and_host_alone() {
        let profile = std::env::temp_dir().join(format!("signin-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(profile.join("Default")).unwrap();
        assert!(
            !has_youtube_session(&profile, Kind::Chromium),
            "no database yet"
        );
        let db = Connection::open(profile.join("Default/Cookies")).unwrap();
        db.execute_batch(
            "CREATE TABLE cookies (host_key TEXT, name TEXT, encrypted_value BLOB);
             INSERT INTO cookies VALUES ('.google.com', 'SAPISID', x'763130');",
        )
        .unwrap();
        assert!(
            !has_youtube_session(&profile, Kind::Chromium),
            "Google's, not YouTube's"
        );
        db.execute(
            "INSERT INTO cookies VALUES ('.youtube.com', '__Secure-3PAPISID', x'763130')",
            [],
        )
        .unwrap();
        assert!(has_youtube_session(&profile, Kind::Chromium));
        let peek = profile.with_file_name(format!(
            "{}.peek",
            profile.file_name().unwrap().to_string_lossy()
        ));
        assert!(!peek.exists(), "the copy is deleted");
        std::fs::remove_dir_all(&profile).unwrap();
    }

    #[test]
    fn a_chromium_profile_is_never_decrypted_here() {
        assert_eq!(
            read(Path::new("/nonexistent"), Kind::Chromium),
            Err(Unreadable::Keyring)
        );
        assert_eq!(
            read(Path::new("/nonexistent"), Kind::Firefox),
            Ok(Vec::new())
        );
    }
}
