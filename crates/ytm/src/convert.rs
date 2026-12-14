//! Raw API responses to `featherplay_core::model` types.
//!
//! Each function takes the raw JSON of one response (or the pages of one
//! list), parses it with ytmapi-rs where its typed parser works, and fills in
//! what ytmapi-rs 0.3.3 leaves out (`musicVideoType`, linked artists,
//! thumbnails, song counterparts) from the same raw JSON. The watch playlist
//! is parsed from raw JSON only: the typed parser fails on items without a
//! video id and drops counterparts.
//!
//! ytmapi-rs fails a whole list on one item it can't read. Every list it parses goes through
//! `process_lenient`, which takes such an item out of the page and parses the page again; a
//! song row is then read from the raw JSON in its place, anything else left out.

mod account;
mod album_artist;
mod discography;
mod explore;
mod history;
mod home;
mod library;
mod lyrics;
mod playlists;
mod radio;
mod search;

pub use account::{account_info, accounts};
pub use album_artist::{album, artist};
pub(crate) use discography::releases_page;
pub use discography::{artist_releases, reload_target};
pub use explore::{charts, mood_playlists, moods, new_releases};
pub use history::history;
pub(crate) use home::feed_page;
pub use home::{home, home_continuation, home_feed, home_more};
pub use lyrics::{lyrics, lyrics_browse_id, timed_lyrics};
pub use playlists::{
    PageRows, PlaylistPaging, PlaylistRest, edit_outcome, grid_continuation, library_albums,
    library_playlists, library_songs, library_subscriptions, playlist_first, playlist_saved,
    playlist_summary, playlist_tracks, shelf_continuation,
};
pub(crate) use playlists::{
    first_page, library_albums_page, library_playlists_page, library_songs_page,
    library_subscriptions_page,
};
pub use radio::{radio, seed_track};
pub use search::{
    search_albums, search_artists, search_playlists, search_songs, search_suggestions,
    search_videos,
};

use std::collections::HashMap;
use std::time::Duration;

use featherplay_core::model::{AlbumId, AlbumRef, ArtistId, ArtistRef, LikeStatus, VideoType};
use serde_json::Value;
use ytmapi_rs::auth::BrowserToken;
use ytmapi_rs::common::{LikeStatus as YtLike, Thumbnail, YoutubeID};
use ytmapi_rs::error::ErrorKind;
use ytmapi_rs::json::Json;
use ytmapi_rs::parse::{
    ParseFrom, ParsedSongAlbum, ParsedSongArtist, ProcessedResult, SearchResultAlbum,
};
use ytmapi_rs::query::Query;

use self::radio::browse_target;
use crate::{AlbumSummary, ApiError};

const MUSIC_VIDEO_TYPE: &str =
    "/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType";
const PLAY_WATCH_ENDPOINT: &str = "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint";
const ROW_THUMBNAILS: &str = "/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails";
/// The kind word a single's subtitle starts with (the requests ask in English).
const SINGLE: &str = "Single";

// ---------------------------------------------------------------------------
// Small conversions

/// `"7:10"` or `"1:02:03"`.
pub fn parse_duration(s: &str) -> Option<Duration> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut secs: u64 = 0;
    let mut parts = 0;
    for p in s.split(':') {
        secs = secs
            .checked_mul(60)?
            .checked_add(p.trim().parse::<u64>().ok()?)?;
        parts += 1;
    }
    (parts <= 3).then(|| Duration::from_secs(secs))
}

/// A length in words, as a podcast episode gives it (`"1 hr 12 min"`, `"45 min"`,
/// `"30 sec"`): the requests ask in English. `None` for anything else.
pub fn parse_spoken_duration(s: &str) -> Option<Duration> {
    let mut words = s.split_whitespace();
    let mut secs: u64 = 0;
    let mut any = false;
    while let Some(n) = words.next() {
        let n: u64 = n.parse().ok()?;
        let unit = match words.next()? {
            "hr" | "hrs" | "hour" | "hours" => 3600,
            "min" | "mins" | "minute" | "minutes" => 60,
            "sec" | "secs" | "second" | "seconds" => 1,
            _ => return None,
        };
        secs = secs.checked_add(n.checked_mul(unit)?)?;
        any = true;
    }
    any.then(|| Duration::from_secs(secs))
}

/// `MUSIC_VIDEO_TYPE_ATV` and friends, with or without the prefix.
pub fn video_type(s: &str) -> VideoType {
    match s.trim_start_matches("MUSIC_VIDEO_TYPE_") {
        "ATV" => VideoType::Song,
        "OMV" | "OFFICIAL_SOURCE_MUSIC" => VideoType::MusicVideo,
        "UGC" => VideoType::UserVideo,
        "PODCAST_EPISODE" => VideoType::Episode,
        _ => VideoType::Other,
    }
}

/// The `logged_in` tracking param: `Some(false)` for a signed-out response,
/// `None` when the response doesn't say.
pub fn logged_in(raw: &str) -> Option<bool> {
    logged_in_of(&serde_json::from_str(raw).ok()?)
}

/// `logged_in` of a page already parsed.
fn logged_in_of(v: &Value) -> Option<bool> {
    let services = v
        .pointer("/responseContext/serviceTrackingParams")?
        .as_array()?;
    services
        .iter()
        .filter_map(|s| s.get("params").and_then(Value::as_array))
        .flatten()
        .find(|p| p.get("key").and_then(Value::as_str) == Some("logged_in"))
        .and_then(|p| p.get("value").and_then(Value::as_str))
        .map(|v| v == "1")
}

/// The playlist id without the `VL` browse prefix.
pub fn bare_playlist_id(id: &str) -> &str {
    id.strip_prefix("VL").unwrap_or(id)
}

/// The browse id of a playlist: `VL` + the bare id. A podcast show (`MPSP…`) is its own
/// browse id: its `VL` page has no header.
pub fn browse_playlist_id(id: &str) -> String {
    if id.starts_with(SHOW) {
        return id.to_string();
    }
    format!("VL{}", bare_playlist_id(id))
}

/// A podcast show's page: `MPSP` + its playlist's id (`PL…`).
const SHOW: &str = "MPSP";

/// The show page of the playlist `id` (`MPSP` + its bare id), when its first page `raw` is a
/// podcast's: no header (its `VL` page leaves it out) and episodes for rows. Only read once
/// the page failed to read as a playlist.
pub fn podcast_show(raw: &str, id: &str) -> Option<String> {
    let bare = bare_playlist_id(id);
    if !bare.starts_with("PL") {
        return None;
    }
    let v = json(raw).ok()?;
    let columns = v.pointer("/contents/twoColumnBrowseResultsRenderer")?;
    let no_header = columns
        .pointer("/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .is_none();
    let episodes = columns
        .pointer(
            "/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer/contents",
        )
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|r| {
            r.pointer(&format!(
                "/musicResponsiveListItemRenderer{PLAY_WATCH_ENDPOINT}{MUSIC_VIDEO_TYPE}"
            ))
        })
        .any(|t| t.as_str() == Some("MUSIC_VIDEO_TYPE_PODCAST_EPISODE"));
    (no_header && episodes).then(|| format!("{SHOW}{bare}"))
}

/// The watch playlist of a playlist's radio: `RDAMPL` + the bare id, as ytmusicapi's
/// `get_watch_playlist(playlistId, radio=True)` asks for it.
pub fn playlist_radio_id(id: &str) -> String {
    format!("RDAMPL{}", bare_playlist_id(id))
}

/// Maps ytmapi-rs errors without echoing response bodies or headers.
pub fn map_error(e: ytmapi_rs::Error) -> ApiError {
    map_kind(e.into_kind())
}

fn map_kind(kind: ErrorKind) -> ApiError {
    match kind {
        ErrorKind::OtherErrorCodeInResponse { code, .. } => code_error(code),
        ErrorKind::Header | ErrorKind::OAuthTokenExpired { .. } => ApiError::AuthExpired,
        ErrorKind::Web { message } if message.starts_with("Error parsing response header") => {
            ApiError::Network("invalid response header".into())
        }
        ErrorKind::Web { message } => ApiError::Network(message),
        ErrorKind::Io(e) => ApiError::Network(e.to_string()),
        ErrorKind::JsonParsing(j) => {
            ApiError::Parse(format!("unexpected response at {}", j.get_json_and_key().1))
        }
        ErrorKind::InvalidResponse { .. } => ApiError::Parse("response is not valid JSON".into()),
        ErrorKind::ApiStatusFailed => ApiError::Network("the API reported STATUS_FAILED".into()),
        ErrorKind::InvalidUserAgent(_) => ApiError::Network("user agent rejected".into()),
        ErrorKind::NoVisitorData | ErrorKind::UnableToParseYtCfg { .. } => {
            ApiError::Network("could not read the YouTube Music page config".into())
        }
        _ => ApiError::Network("unexpected client error".into()),
    }
}

fn code_error(code: u64) -> ApiError {
    match code {
        401 | 403 => ApiError::AuthExpired,
        404 => ApiError::NotFound,
        c => ApiError::Network(format!("API error code {c}")),
    }
}

fn check_error(v: &Value) -> Result<(), ApiError> {
    match v.get("error") {
        Some(e) => Err(e
            .get("code")
            .and_then(Value::as_u64)
            .map(code_error)
            .unwrap_or_else(|| ApiError::Network("API error without a code".into()))),
        None => Ok(()),
    }
}

/// A browse answer, parsed, unless it has nothing in it (`no_contents`): `NotFound`. The API
/// answers so for a page this identity can't see, such as another account's private
/// playlist after a switch.
fn available(raw: &str) -> Result<Value, ApiError> {
    let v = json(raw)?;
    if no_contents(&v) {
        return Err(ApiError::NotFound);
    }
    Ok(v)
}

/// A browse answer with nothing in it: no contents, header or continuation, just the
/// response context (and a `noindex` microformat).
fn no_contents(v: &Value) -> bool {
    const CONTENT: [&str; 5] = [
        "contents",
        "continuationContents",
        "header",
        "onResponseReceivedActions",
        "error",
    ];
    v.as_object().is_some_and(|o| {
        o.contains_key("responseContext") && !CONTENT.iter().any(|k| o.contains_key(*k))
    })
}

/// The renderer names on the way to a page's content, for an error message: never values.
fn layout(v: &Value) -> String {
    let mut names = Vec::new();
    let mut at = v.get("contents");
    while let Some(Value::Object(o)) = at
        && names.len() < 4
    {
        let Some((k, next)) = o.iter().next() else {
            break;
        };
        names.push(k.as_str());
        at = Some(next);
    }
    if names.is_empty() {
        "no contents".into()
    } else {
        names.join(" > ")
    }
}

fn json(raw: &str) -> Result<Value, ApiError> {
    serde_json::from_str(raw).map_err(|_| not_json())
}

fn not_json() -> ApiError {
    ApiError::Parse("response is not valid JSON".into())
}

/// One page of a list, read once as it comes: whether it's signed in (`logged_in`), what it
/// holds, and the next page's token, if the list goes on.
pub(crate) struct Page<T> {
    pub(crate) logged_in: Option<bool>,
    pub(crate) items: Result<T, ApiError>,
    pub(crate) token: Option<String>,
}

impl<T> Page<T> {
    /// A page that isn't JSON: its items are the error, and nothing follows it.
    fn not_json() -> Page<T> {
        Page {
            logged_in: None,
            items: Err(not_json()),
            token: None,
        }
    }
}

/// Runs ytmapi-rs's typed parser directly on an already-parsed JSON `Value`, avoiding
/// re-serialising and re-parsing the JSON text.
fn parse_value<Q: Query<BrowserToken>>(v: Value, q: &Q) -> Result<Q::Output, ytmapi_rs::Error> {
    let json: Json =
        serde_json::from_value(v).expect("a serde_json::Value converts to ytmapi_rs::json::Json");
    let processed = ProcessedResult {
        query: q,
        source: String::new(),
        json,
    };
    Q::Output::parse_from(processed)
}

fn process_value<Q: Query<BrowserToken>>(v: Value, q: &Q) -> Result<Q::Output, ApiError> {
    check_error(&v)?;
    parse_value(v, q).map_err(map_error)
}

/// The renderers of the list items ytmapi-rs parses one by one. One it fails inside is taken
/// out of its list (`process_lenient_value`).
const LIST_ITEMS: [&str; 3] = [
    "musicResponsiveListItemRenderer",
    "musicTwoRowItemRenderer",
    "musicMultiRowListItemRenderer",
];

/// The most items `process_lenient_value` takes out of one page. A page with more it can't
/// read is in a shape it doesn't know at all.
const MAX_SKIPPED: usize = 100;

/// A list item ytmapi-rs couldn't read, taken out of its page by `process_lenient_value`.
struct Skipped {
    /// Its place in its list, as the page has it.
    index: usize,
    /// One of `LIST_ITEMS`.
    renderer: &'static str,
    /// The item as the page has it, `{renderer: {...}}`.
    item: Value,
    /// Where in the page ytmapi-rs failed: a JSON pointer, names and indices only.
    at: String,
}

/// `process_value`, but one item of a list ytmapi-rs fails inside (a row of a shape ytmapi-rs
/// 0.3.3 doesn't expect, `…/contents/20/musicResponsiveListItemRenderer/…`) is taken out of
/// the page and the page parsed again, at most `MAX_SKIPPED` times. The first attempt
/// consumes `v` with no clone or second JSON parse; only on a failing item does it build a
/// mutable copy from `raw` and retry directly from `Value` without re-serialising JSON.
/// Returns what ytmapi-rs read and the items taken out, in the order they were taken. A
/// failure outside every list item (the page itself) is the error it was.
fn process_lenient_value<Q: Query<BrowserToken>>(
    raw: &str,
    v: Value,
    q: &Q,
) -> Result<(Q::Output, Vec<Skipped>), ApiError> {
    let mut out = None;
    let skipped = without_unreadable_items(raw, v, &mut |attempt| match parse_value(attempt, q) {
        Ok(read) => {
            out = Some(read);
            None
        }
        Err(e) => Some(e.into_kind()),
    })?;
    Ok((out.expect("read when no error is left"), skipped))
}

/// `process_lenient_value`'s loop, compiled once for every query: `parse` reads an attempt
/// (keeping what it read) or gives ytmapi-rs's error. Returns the items taken out.
fn without_unreadable_items(
    raw: &str,
    v: Value,
    parse: &mut dyn FnMut(Value) -> Option<ErrorKind>,
) -> Result<Vec<Skipped>, ApiError> {
    check_error(&v)?;
    let mut skipped = Vec::new();
    let mut first = Some(v);
    // Built lazily from `raw` only when an item fails and must be removed.
    let mut page: Option<Value> = None;
    // Per list (a pointer), the original indices taken out, ascending.
    let mut taken: HashMap<String, Vec<usize>> = HashMap::new();
    loop {
        let attempt = match first.take() {
            Some(v) => v,
            None => page.as_ref().expect("set after first failure").clone(),
        };
        let Some(kind) = parse(attempt) else {
            return Ok(skipped);
        };
        let at = match &kind {
            ErrorKind::JsonParsing(j) => j.get_json_and_key().1.clone(),
            _ => return Err(map_kind(kind)),
        };
        let Some((list, index, renderer)) = item_at(&at) else {
            return Err(map_kind(kind));
        };
        if skipped.len() >= MAX_SKIPPED {
            return Err(map_kind(kind));
        }
        let v = match &mut page {
            Some(v) => v,
            None => page.insert(json(raw)?),
        };
        let Some(items) = v
            .pointer_mut(list)
            .and_then(Value::as_array_mut)
            .filter(|items| index < items.len())
        else {
            return Err(map_kind(kind));
        };
        let item = items.remove(index);
        let gone = taken.entry(list.to_string()).or_default();
        let original = original_index(gone, index);
        gone.insert(gone.partition_point(|&i| i < original), original);
        // The pointer as the page has it: the item's original index.
        let rest = &at[list.len() + 1 + index.to_string().len()..];
        let at = format!("{list}/{original}{rest}");
        skipped.push(Skipped {
            index: original,
            renderer,
            item,
            at,
        });
    }
}

/// The list item a ytmapi-rs error pointer is inside: the list's pointer, the item's index in
/// it and its renderer, for the innermost `/<index>/<one of LIST_ITEMS>` in `at`.
fn item_at(at: &str) -> Option<(&str, usize, &'static str)> {
    let mut found: Option<(usize, &str, usize, &'static str)> = None;
    for renderer in LIST_ITEMS {
        for (start, _) in at.match_indices(renderer) {
            let end = start + renderer.len();
            let whole =
                at[..start].ends_with('/') && (end == at.len() || at[end..].starts_with('/'));
            if !whole {
                continue;
            }
            let Some((list, index)) = at[..start - 1].rsplit_once('/') else {
                continue;
            };
            let Ok(index) = index.parse::<usize>() else {
                continue;
            };
            if found.is_none_or(|(s, ..)| start > s) {
                found = Some((start, list, index, renderer));
            }
        }
    }
    found.map(|(_, list, index, renderer)| (list, index, renderer))
}

/// The original index of what is now at `current` in a list from which the items at the
/// original indices `taken` (ascending) were removed.
fn original_index(taken: &[usize], current: usize) -> usize {
    let mut index = current;
    for &t in taken {
        if t <= index {
            index += 1;
        } else {
            break;
        }
    }
    index
}

/// Logs one line per item left out of `what`: its index and where ytmapi-rs failed.
fn log_left_out(what: &str, skipped: &[Skipped]) {
    for s in skipped {
        log::warn!("{what}: item {} left out, unreadable at {}", s.index, s.at);
    }
}

/// `kept` (what ytmapi-rs read, one per item it didn't skip, in order) with each skipped
/// item read by `read` back in its place, or left out when `read` can't either. Every
/// skipped item must be from the list `kept` came from. Logs one line per skipped item.
/// `read` is a plain function, so the rows' readers share one copy of this per item type.
fn merge_skipped<T>(
    what: &str,
    kept: Vec<T>,
    mut skipped: Vec<Skipped>,
    read: fn(&Value) -> Option<T>,
) -> Vec<T> {
    skipped.sort_by_key(|s| s.index);
    let mut out = Vec::with_capacity(kept.len() + skipped.len());
    let mut kept = kept.into_iter();
    // Original indices placed so far.
    let mut next = 0;
    for s in skipped {
        out.extend(kept.by_ref().take(s.index.saturating_sub(next)));
        next = s.index + 1;
        match read(&s.item) {
            Some(t) => {
                log::warn!(
                    "{what}: item {} read from the page, ytmapi-rs failed at {}",
                    s.index,
                    s.at
                );
                out.push(t);
            }
            None => log_left_out(what, std::slice::from_ref(&s)),
        }
    }
    out.extend(kept);
    out
}

fn album_summary(a: SearchResultAlbum, extra: &Extra) -> AlbumSummary {
    let id = a.album_id.get_raw().to_string();
    AlbumSummary {
        artists: extra.artists_or(&id, &a.artist),
        year: non_empty(a.year),
        thumbnail: best(&a.thumbnails),
        title: a.title,
        id: AlbumId(id),
        single: false,
    }
}

fn artist_ref(a: ParsedSongArtist) -> ArtistRef {
    ArtistRef {
        id: a.id.map(|i| ArtistId(i.get_raw().to_string())),
        name: a.name,
    }
}

fn album_ref(a: ParsedSongAlbum) -> AlbumRef {
    AlbumRef {
        id: AlbumId(a.id.get_raw().to_string()),
        title: a.name,
    }
}

fn like(s: &YtLike) -> LikeStatus {
    match s {
        YtLike::Liked => LikeStatus::Like,
        YtLike::Disliked => LikeStatus::Dislike,
        YtLike::Indifferent => LikeStatus::Indifferent,
    }
}

/// The widest thumbnail's URL.
fn best(t: &[Thumbnail]) -> Option<String> {
    t.iter().max_by_key(|t| t.width).map(|t| t.url.clone())
}

fn best_raw(t: Option<&Value>) -> Option<String> {
    t?.as_array()?
        .iter()
        .max_by_key(|t| t.get("width").and_then(Value::as_u64).unwrap_or(0))
        .and_then(|t| t.get("url").and_then(Value::as_str))
        .map(str::to_string)
}

/// Text of `{simpleText}` or `{runs: [{text}]}`.
fn text(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if let Some(s) = v.get("simpleText").and_then(Value::as_str) {
        return Some(s.to_string());
    }
    let runs = v.get("runs")?.as_array()?;
    Some(
        runs.iter()
            .filter_map(|r| r.get("text").and_then(Value::as_str))
            .collect(),
    )
}

/// The leading number of `"52 tracks"` or `"1,234 songs"`.
fn parse_count(s: &str) -> Option<u32> {
    let first = s.split_whitespace().next()?;
    let digits: String = first.chars().filter(|c| *c != ',' && *c != '.').collect();
    digits.parse().ok()
}

fn non_empty(s: String) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// What ytmapi-rs drops, read from the same raw response.
#[derive(Default)]
struct Extra {
    /// videoId -> type, from every watch endpoint (first one wins).
    types: HashMap<String, VideoType>,
    /// List rows by videoId (songs) or browseId (albums, artists).
    rows: HashMap<String, Row>,
}

struct Row {
    /// Linked artists in the second column.
    artists: Vec<ArtistRef>,
    thumbnail: Option<String>,
    /// A song row's "Save to library" item (`library::row_library`).
    library: Option<std::sync::Arc<featherplay_core::model::LibraryToggle>>,
}

impl Extra {
    /// Read from the page `v`, unless it's an API error.
    fn of(v: &Value) -> Result<Extra, ApiError> {
        check_error(v)?;
        let mut extra = Extra::default();
        walk(v, &mut |key, val| match key {
            "watchEndpoint" => {
                if let Some(id) = val.get("videoId").and_then(Value::as_str)
                    && let Some(t) = val.pointer(MUSIC_VIDEO_TYPE).and_then(Value::as_str)
                {
                    extra
                        .types
                        .entry(id.to_string())
                        .or_insert_with(|| video_type(t));
                }
            }
            "musicResponsiveListItemRenderer" => {
                let key = val
                    .pointer("/playlistItemData/videoId")
                    .or_else(|| val.pointer("/navigationEndpoint/browseEndpoint/browseId"))
                    .and_then(Value::as_str);
                if let Some(key) = key {
                    let artists = val
                        .pointer(
                            "/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text/runs",
                        )
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|run| {
                            let (id, page) = browse_target(run)?;
                            (page == "MUSIC_PAGE_TYPE_ARTIST"
                                || page == "MUSIC_PAGE_TYPE_USER_CHANNEL")
                                .then(|| ArtistRef {
                                    id: Some(ArtistId(id.to_string())),
                                    name: run
                                        .get("text")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string(),
                                })
                        })
                        .collect();
                    let thumbnail = best_raw(
                        val.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"),
                    );
                    let library = library::row_library(val);
                    extra.rows.entry(key.to_string()).or_insert(Row {
                        artists,
                        thumbnail,
                        library,
                    });
                }
            }
            _ => {}
        });
        Ok(extra)
    }

    fn video_type_or(&self, id: &str, default: VideoType) -> VideoType {
        self.types.get(id).copied().unwrap_or(default)
    }

    /// Linked artists of the row, else the plain artist text as one artist.
    fn artists_or(&self, key: &str, plain: &str) -> Vec<ArtistRef> {
        match self.rows.get(key) {
            Some(r) if !r.artists.is_empty() => r.artists.clone(),
            _ => vec![ArtistRef {
                id: None,
                name: plain.to_string(),
            }],
        }
    }
}

/// Calls `f(key, value)` for every object entry, depth first.
fn walk<'a>(v: &'a Value, f: &mut impl FnMut(&'a str, &'a Value)) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                f(k, x);
                walk(x, f);
            }
        }
        Value::Array(a) => {
            for x in a {
                walk(x, f);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: &str = "/contents/x/sectionListRenderer/contents/1/musicShelfRenderer/contents/20/musicResponsiveListItemRenderer/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text/runs";

    /// The item an error pointer names: the innermost `/<index>/<renderer>` in it, a
    /// renderer counting only as a whole segment right after an index.
    #[test]
    fn an_error_pointer_names_the_item_it_is_in() {
        /// A label, the pointer, and the item: its list, its index and its renderer.
        type Case = (
            &'static str,
            &'static str,
            Option<(&'static str, usize, &'static str)>,
        );
        let cases: [Case; 6] = [
            (
                "inside a row: the row and its list",
                ROW,
                Some((
                    "/contents/x/sectionListRenderer/contents/1/musicShelfRenderer/contents",
                    20,
                    "musicResponsiveListItemRenderer",
                )),
            ),
            (
                "at a row itself",
                "/a/contents/3/musicTwoRowItemRenderer",
                Some(("/a/contents", 3, "musicTwoRowItemRenderer")),
            ),
            (
                "the innermost item",
                "/l/0/musicTwoRowItemRenderer/inner/7/musicResponsiveListItemRenderer/title",
                Some((
                    "/l/0/musicTwoRowItemRenderer/inner",
                    7,
                    "musicResponsiveListItemRenderer",
                )),
            ),
            (
                "outside every item",
                "/contents/x/sectionListRenderer/contents/1/musicShelfRenderer",
                None,
            ),
            (
                "a renderer's name as part of a segment",
                "/l/2/musicTwoRowItemRendererX/a",
                None,
            ),
            (
                "a renderer not after an index",
                "/l/header/musicTwoRowItemRenderer/a",
                None,
            ),
        ];
        for (label, at, want) in cases {
            assert_eq!(item_at(at), want, "{label}");
        }
    }

    #[test]
    fn indices_after_taken_items_map_back_to_the_page() {
        assert_eq!(original_index(&[], 4), 4);
        assert_eq!(original_index(&[4, 5], 4), 6);
        assert_eq!(original_index(&[4, 5], 3), 3);
        assert_eq!(original_index(&[0, 2], 1), 3);
    }
}
