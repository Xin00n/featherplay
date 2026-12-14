//! The play record: one JSON line per song heard 5 s (`player::Effect::Listened`), appended
//! to `{config}/stats/plays-YYYY-MM.jsonl` (the UTC month of its start) when the song is
//! left. Kept for the stats page; nothing is sent anywhere.
//!
//! Reading is tolerant: a line that isn't a record (damaged, cut short by a crash, without an
//! id) is skipped, unknown fields are ignored, and so is a line of a newer layout (`v` above
//! [`VERSION`]). An unknown `type`, `end` or `from.kind` reads as `Other`, so adding a value
//! needs no new `v`.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use featherplay_core::model::VideoType;
use featherplay_core::scrobble::play_threshold;
use serde::{Deserialize, Serialize};

use crate::Paths;

/// The layout this build writes. Raise it only for a change older builds would misread.
pub const VERSION: u32 = 1;

/// One song heard, as it was left.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayRecord {
    pub v: u32,
    /// When it started, in seconds since 1970 (UTC).
    pub start: i64,
    /// The local time's offset from UTC then, in minutes, so hours stay right across DST
    /// and travel.
    pub tz: i16,
    /// The queue entry's id.
    pub id: String,
    /// The id that played, when another (a music video's song version).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play: Option<String>,
    /// The id the list showed, when another (the video a song version plays for).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    pub title: String,
    pub artists: Vec<Artist>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<Album>,
    /// The song's length in seconds, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    /// Seconds of the song heard: seeks and pauses not counted, to the end.
    pub heard: u32,
    pub end: End,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Source>,
    /// The account's identity key when signed in ("" for the cookies' own); none signed out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    /// Where a line brought in came from ([`BROUGHT_IN`]): none for featherplay's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
}

/// `src` of a listen brought in from ListenBrainz.
pub const BROUGHT_IN: &str = "lb";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Artist {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Album {
    pub id: String,
    pub title: String,
}

/// Where the queue came from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub kind: FromKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromKind {
    Album,
    Playlist,
    Artist,
    History,
    Radio,
    Autoplay,
    #[default]
    #[serde(other)]
    Other,
}

/// The track's video type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Song,
    MusicVideo,
    UserVideo,
    Episode,
    #[default]
    #[serde(other)]
    Other,
}

impl From<VideoType> for Kind {
    fn from(t: VideoType) -> Kind {
        match t {
            VideoType::Song => Kind::Song,
            VideoType::MusicVideo => Kind::MusicVideo,
            VideoType::UserVideo => Kind::UserVideo,
            VideoType::Episode => Kind::Episode,
            VideoType::Other => Kind::Other,
        }
    }
}

/// How the song was left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Ended,
    Next,
    Previous,
    Picked,
    Stopped,
    Quit,
    #[default]
    #[serde(other)]
    Other,
}

impl PlayRecord {
    /// The song's key for the tops: the id that played.
    pub fn song_key(&self) -> &str {
        self.play.as_deref().unwrap_or(&self.id)
    }

    /// Counts as a play: heard 30 s, or nine tenths of a shorter song
    /// (`scrobble::play_threshold`). A listen brought in is one.
    pub fn is_play(&self) -> bool {
        if self.src.is_some() {
            return true;
        }
        let length = self.duration.map(|d| Duration::from_secs(d.into()));
        Duration::from_secs(self.heard.into()) >= play_threshold(length)
    }

    /// The record as one line, without its newline.
    pub fn to_line(&self) -> String {
        // Plain data with string keys: serialising can't fail.
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The records' folder.
pub fn dir(paths: &Paths) -> PathBuf {
    paths.config.join("stats")
}

/// Minimal fields of a play record needed to build the all-time index without materialising
/// titles, thumbnails, sources or other display fields.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct IndexRecord {
    pub v: u32,
    pub start: i64,
    pub tz: i16,
    pub id: String,
    pub play: Option<String>,
    pub artists: Vec<Artist>,
    pub album: Option<IndexAlbum>,
    pub duration: Option<u32>,
    pub heard: u32,
    pub src: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct IndexAlbum {
    pub id: String,
}

impl IndexRecord {
    /// The song's key for the tops: the id that played.
    pub fn song_key(&self) -> &str {
        self.play.as_deref().unwrap_or(&self.id)
    }

    /// Counts as a play (`PlayRecord::is_play`).
    pub fn is_play(&self) -> bool {
        if self.src.is_some() {
            return true;
        }
        let length = self.duration.map(|d| Duration::from_secs(d.into()));
        Duration::from_secs(self.heard.into()) >= play_threshold(length)
    }
}

/// Reads one line into a lean `IndexRecord`: `None` for anything that isn't a valid record.
pub fn parse_index_line(line: &str) -> Option<IndexRecord> {
    let r: IndexRecord = serde_json::from_str(line).ok()?;
    ((1..=VERSION).contains(&r.v) && !r.id.is_empty()).then_some(r)
}

/// Streams every readable record in `dir` (oldest month first) into `visit` using a single
/// reused line buffer, avoiding loading multi-year history into RAM.
pub fn visit_index(dir: &Path, mut visit: impl FnMut(IndexRecord)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut months: Vec<(i64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let (y, m) = month_in_name(name.to_str()?)?;
            let start = days_from_civil(y, m, 1) * 86_400;
            Some((start, e.path()))
        })
        .collect();
    months.sort();
    let mut buf = Vec::new();
    for (_, path) in months {
        let Ok(file) = File::open(path) else {
            continue;
        };
        let mut reader = BufReader::new(file);
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    if let Ok(line) = std::str::from_utf8(&buf)
                        && let Some(rec) = parse_index_line(line)
                    {
                        visit(rec);
                    }
                }
                Err(_) => break,
            }
        }
    }
}

/// Reads one line: `None` for anything that isn't a record this build can read.
pub fn parse_line(line: &str) -> Option<PlayRecord> {
    let r: PlayRecord = serde_json::from_str(line).ok()?;
    ((1..=VERSION).contains(&r.v) && !r.id.is_empty()).then_some(r)
}

/// The records in a month file's bytes, in their order, past any that can't be read.
pub fn parse(bytes: &[u8]) -> Vec<PlayRecord> {
    bytes
        .split(|&b| b == b'\n')
        .filter_map(|l| std::str::from_utf8(l).ok())
        .filter_map(parse_line)
        .collect()
}

/// Appends `r` to its month's file. A file left without its last newline (a crash mid-line)
/// gets one first, so the damage stays on that line.
pub fn append(dir: &Path, r: &PlayRecord) -> io::Result<()> {
    append_all(dir, std::slice::from_ref(r))
}

/// Streams every readable record in `dir` that started in `[from, to)` (UTC seconds),
/// oldest month first, reusing a single line buffer. Months that can't be read give none.
pub fn visit_range(dir: &Path, from: i64, to: i64, mut visit: impl FnMut(PlayRecord)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut months: Vec<(i64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let (y, m) = month_in_name(name.to_str()?)?;
            let start = days_from_civil(y, m, 1) * 86_400;
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let end = days_from_civil(ny, nm, 1) * 86_400;
            (start < to && end > from).then(|| (start, e.path()))
        })
        .collect();
    months.sort();
    let mut buf = Vec::new();
    for (_, path) in months {
        let Ok(file) = File::open(path) else {
            continue;
        };
        let mut reader = BufReader::new(file);
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    if let Ok(line) = std::str::from_utf8(&buf)
                        && let Some(rec) = parse_line(line)
                        && (from..to).contains(&rec.start)
                    {
                        visit(rec);
                    }
                }
                Err(_) => break,
            }
        }
    }
}

/// The records that started in `[from, to)` (UTC seconds), oldest month first. Months that
/// can't be read give none.
pub fn load(dir: &Path, from: i64, to: i64) -> Vec<PlayRecord> {
    let mut out = Vec::new();
    visit_range(dir, from, to, |r| out.push(r));
    out
}

/// The month files in `dir`.
fn month_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().and_then(month_in_name).is_some())
        .map(|e| e.path())
        .collect()
}

/// Removes every record ("Clear listening stats").
pub fn clear(dir: &Path) -> io::Result<()> {
    month_files(dir).iter().try_for_each(fs::remove_file)
}

/// Rewrites each month without the lines `drop` picks (atomically, a file at a time); a month
/// left empty goes. Lines this build can't read stay as they are.
pub fn retain(dir: &Path, drop: impl Fn(&PlayRecord) -> bool) -> io::Result<()> {
    for path in month_files(dir) {
        let bytes = fs::read(&path)?;
        let mut kept = Vec::with_capacity(bytes.len());
        let mut dropped = false;
        for line in bytes.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            if std::str::from_utf8(line)
                .ok()
                .and_then(parse_line)
                .is_some_and(|r| drop(&r))
            {
                dropped = true;
            } else {
                kept.extend_from_slice(line);
                kept.push(b'\n');
            }
        }
        if kept.is_empty() {
            fs::remove_file(&path)?;
        } else if dropped {
            crate::write_atomic(&path, &kept)?;
        }
    }
    Ok(())
}

/// Appends `rows` to their months' files, each month in one write (as `append`).
pub fn append_all(dir: &Path, rows: &[PlayRecord]) -> io::Result<()> {
    let mut months: HashMap<(i64, u32), String> = HashMap::new();
    for r in rows {
        let text = months.entry(month_of(r.start)).or_default();
        text.push_str(&r.to_line());
        text.push('\n');
    }
    fs::create_dir_all(dir)?;
    for ((y, m), text) in months {
        let path = dir.join(format!("plays-{y:04}-{m:02}.jsonl"));
        let mut f = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        let mut needs_newline = false;
        if f.seek(SeekFrom::End(0))? > 0 {
            f.seek(SeekFrom::End(-1))?;
            let mut last = [0u8];
            f.read_exact(&mut last)?;
            needs_newline = last[0] != b'\n';
        }
        if needs_newline {
            f.write_all(b"\n")?;
        }
        f.write_all(text.as_bytes())?;
    }
    Ok(())
}

/// Plays and seconds heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub plays: u32,
    pub heard: u64,
}

/// `plays-YYYY-MM.jsonl`'s year and month.
fn month_in_name(name: &str) -> Option<(i64, u32)> {
    let ym = name.strip_prefix("plays-")?.strip_suffix(".jsonl")?;
    let (y, m) = ym.split_once('-')?;
    if y.len() != 4 || m.len() != 2 {
        return None;
    }
    let (y, m) = (y.parse::<i64>().ok()?, m.parse::<u32>().ok()?);
    (1..=12).contains(&m).then_some((y, m))
}

/// The UTC year and month of `secs` since 1970.
fn month_of(secs: i64) -> (i64, u32) {
    let (y, m, _) = civil(secs.div_euclid(86_400));
    (y, m)
}

/// The date of `days` since 1970-01-01: year, month, day (Howard Hinnant's
/// `civil_from_days`).
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        yoe + era * 400 + i64::from(month <= 2),
        month as u32,
        day as u32,
    )
}

/// Days since 1970-01-01 of a date (`days_from_civil`).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn text() -> impl Strategy<Value = String> {
        prop_oneof![
            "[a-zA-Z0-9 _-]{0,12}",
            any::<String>().prop_map(|s| s.chars().take(12).collect()),
        ]
    }

    fn opt_text() -> impl Strategy<Value = Option<String>> {
        proptest::option::of(text())
    }

    fn record() -> impl Strategy<Value = PlayRecord> {
        let artist = (text(), opt_text()).prop_map(|(name, id)| Artist { name, id });
        let album = (text(), text()).prop_map(|(id, title)| Album { id, title });
        let from = (0..7u8, opt_text()).prop_map(|(k, id)| Source {
            kind: [
                FromKind::Album,
                FromKind::Playlist,
                FromKind::Artist,
                FromKind::History,
                FromKind::Radio,
                FromKind::Autoplay,
                FromKind::Other,
            ][usize::from(k)],
            id,
        });
        (
            (
                -10_000_000_000i64..10_000_000_000,
                any::<i16>(),
                "[a-zA-Z0-9_-]{1,11}",
                opt_text(),
                opt_text(),
                text(),
                proptest::collection::vec(artist, 0..3),
                proptest::option::of(album),
            ),
            (
                proptest::option::of(any::<u32>()),
                0..5usize,
                opt_text(),
                any::<u32>(),
                0..7usize,
                proptest::option::of(from),
                opt_text(),
                opt_text(),
            ),
        )
            .prop_map(
                |((start, tz, id, play, list, title, artists, album), rest)| {
                    let (duration, kind, thumb, heard, end, from, who, src) = rest;
                    PlayRecord {
                        v: VERSION,
                        start,
                        tz,
                        id,
                        play,
                        list,
                        title,
                        artists,
                        album,
                        duration,
                        kind: [
                            Kind::Song,
                            Kind::MusicVideo,
                            Kind::UserVideo,
                            Kind::Episode,
                            Kind::Other,
                        ][kind],
                        thumb,
                        heard,
                        end: [
                            End::Ended,
                            End::Next,
                            End::Previous,
                            End::Picked,
                            End::Stopped,
                            End::Quit,
                            End::Other,
                        ][end],
                        from,
                        who,
                        src,
                    }
                },
            )
    }

    proptest! {
        /// A written line reads back as the record, and no part of it cut short reads at all.
        #[test]
        fn a_line_round_trips_and_a_cut_one_is_skipped(r in record()) {
            let line = r.to_line();
            prop_assert!(!line.contains('\n'));
            prop_assert_eq!(parse_line(&line), Some(r));
            for (cut, _) in line.char_indices().skip(1) {
                prop_assert_eq!(parse_line(&line[..cut]), None);
            }
        }

        /// Between junk, cut lines and stray bytes, a file gives exactly its whole records.
        #[test]
        fn junk_between_records_is_skipped(
            rs in proptest::collection::vec(record(), 0..6),
            junk in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..40), 0..6),
        ) {
            let mut bytes = Vec::new();
            for (i, r) in rs.iter().enumerate() {
                if let Some(j) = junk.get(i) {
                    // Junk never holds a whole record: no closing brace.
                    bytes.extend(j.iter().filter(|&&b| b != b'}'));
                    bytes.push(b'\n');
                }
                bytes.extend(r.to_line().as_bytes());
                bytes.push(b'\n');
            }
            if let Some(r) = rs.first() {
                let line = r.to_line();
                bytes.extend(&line.as_bytes()[..line.len() / 2]);
            }
            prop_assert_eq!(parse(&bytes), rs);
        }

        /// Any bytes at all read without a panic.
        #[test]
        fn any_bytes_read_without_a_panic(bytes in proptest::collection::vec(any::<u8>(), 0..400)) {
            let _ = parse(&bytes);
        }

        #[test]
        fn months_and_days_agree(days in -1_000_000i64..1_000_000) {
            let (y, m) = month_of(days * 86_400);
            let first = days_from_civil(y, m, 1);
            prop_assert!(first <= days && days - first < 31);
        }
    }

    /// A newer layout, a line without an id and unknown values: only the last is read.
    #[test]
    fn newer_or_idless_lines_are_skipped_and_unknown_values_read_as_other() {
        assert_eq!(parse_line(r#"{"v":2,"id":"a","start":1}"#), None);
        assert_eq!(parse_line(r#"{"v":1,"start":1}"#), None);
        let r = parse_line(
            r#"{"v":1,"id":"a","type":"hologram","end":"x","from":{"kind":"y"},"new":[1]}"#,
        )
        .expect("a record");
        assert_eq!((r.kind, r.end), (Kind::Other, End::Other));
        assert_eq!(r.from.map(|f| f.kind), Some(FromKind::Other));
    }

    fn row(id: &str, start: i64, tz: i16, heard: u32, artist: &str) -> PlayRecord {
        PlayRecord {
            v: VERSION,
            start,
            tz,
            id: id.into(),
            artists: vec![Artist {
                name: artist.into(),
                id: None,
            }],
            duration: Some(200),
            heard,
            ..PlayRecord::default()
        }
    }

    /// An append after a line cut short starts a line of its own; `load` reads both months.
    #[test]
    fn an_append_after_a_cut_line_keeps_the_new_record() {
        let Some(base) = std::env::var_os("FEATHERPLAY_HOME") else {
            return;
        };
        let dir = PathBuf::from(base).join(format!("test-stats-append-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let nov = days_from_civil(2026, 11, 30) * 86_400;
        let a = row("a", nov, 0, 40, "X");
        append(&dir, &a).expect("append");
        let file = dir.join("plays-2026-11.jsonl");
        let mut bytes = fs::read(&file).expect("the file");
        bytes.extend(b"{\"v\":1,\"id\":\"cut");
        fs::write(&file, bytes).expect("a cut line");
        let b = row("b", nov + 100, 0, 40, "X");
        let c = row("c", nov + 86_400, 0, 40, "X");
        append(&dir, &b).expect("append");
        append(&dir, &c).expect("append into December");
        assert_eq!(load(&dir, nov, nov + 2 * 86_400), [a.clone(), b, c]);
        assert_eq!(load(&dir, nov, nov + 1), [a]);
        let _ = fs::remove_dir_all(&dir);
    }
}
