//! One item ytmapi-rs 0.3.3 can't read must not fail its whole page: the item is read from
//! the raw JSON instead (a song row), or left out, and the rest of the list is kept.
//!
//! `search_songs_videos.json` is the "exciting" song search as the v0.1.0 release failed on
//! it (recorded 2026-11-03, scrubbed to its `contents`, without tracking tokens): rows 21 and
//! 23 are music videos, `Artists • 1.2M views • 2:36` with no album and no plays column.
//! `search_albums.json` and `search_artists.json` are the same query's other filters.

use std::path::PathBuf;
use std::time::Duration;

use featherplay_core::model::{ArtistId, PlaylistId, TrackId, VideoType};
use featherplay_ytm::{BrowseRef, convert};
use serde_json::{Value, json};

const SEARCH_ROWS: &str = "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/1/musicShelfRenderer/contents";
const ARTIST_SECTIONS: &str = "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents";

fn fixture(name: &str) -> String {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}.json"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Fixture `name` with `f` applied to the item at `pointer`.
fn mangled(
    name: &str,
    pointer: &str,
    f: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> String {
    let mut v: Value = serde_json::from_str(&fixture(name)).expect("fixture json");
    let item = v
        .pointer_mut(pointer)
        .and_then(Value::as_object_mut)
        .unwrap_or_else(|| panic!("no item at {pointer}"));
    f(item);
    v.to_string()
}

/// The ids of the rows at `rows` in fixture `name`: each list row's video id or browse id.
fn row_ids(name: &str, rows: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(&fixture(name)).expect("fixture json");
    v.pointer(rows)
        .and_then(Value::as_array)
        .expect("rows")
        .iter()
        .map(|row| {
            let r = row
                .as_object()
                .and_then(|o| o.values().next())
                .expect("renderer");
            r.pointer("/playlistItemData/videoId")
                .or_else(|| r.pointer("/navigationEndpoint/browseEndpoint/browseId"))
                .or_else(|| r.pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId"))
                .and_then(Value::as_str)
                .expect("row id")
                .to_string()
        })
        .collect()
}

/// A list row ytmapi-rs can't read, and nor can we: no columns at all.
fn without_columns(r: &mut serde_json::Map<String, Value>) {
    let row = r
        .get_mut("musicResponsiveListItemRenderer")
        .and_then(Value::as_object_mut)
        .expect("a list row");
    row.remove("flexColumns");
}

// ---------------------------------------------------------------------------
// Search

/// The v0.1.0 failure: a song search with music videos keeps every row in order, reads a
/// music video from its row, and still has ytmapi-rs read the songs around it.
#[test]
fn a_song_search_with_music_videos_keeps_every_row_in_order() {
    let songs = convert::search_songs(&fixture("search_songs_videos")).expect("parse");
    let ids: Vec<String> = songs.iter().map(|t| t.id.0.clone()).collect();
    assert_eq!(ids, row_ids("search_songs_videos", SEARCH_ROWS));

    let video = &songs[21];
    assert_eq!(video.id, TrackId("QXirCw8wwIA".into()));
    assert_eq!(
        video.title,
        "Super Slowed // EEYUH! X FLUXXWAVE (Irokz Remix)"
    );
    assert_eq!(video.video_type, VideoType::MusicVideo);
    let artists: Vec<&str> = video.artists.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(artists, ["Irokz", "Clovis Reyes", "HR"]);
    assert!(video.artists.iter().all(|a| a.id.is_some()));
    assert_eq!(video.album, None);
    assert_eq!(video.duration, Some(Duration::from_secs(156)));
    assert!(video.thumbnail.is_some());

    let song = &songs[20];
    assert_eq!(song.id, TrackId("KWEsdF57hB4".into()));
    assert_eq!(
        song.video_type,
        VideoType::Song,
        "the song before the video"
    );
    assert_eq!(song.duration, Some(Duration::from_secs(273)));
    assert!(song.album.is_some());
}

#[test]
fn rows_around_and_between_unreadable_ones_keep_their_places() {
    // Rows 4 and 5 unreadable by anyone, row 7 by ytmapi-rs only (no plays column).
    let mut v: Value = serde_json::from_str(&fixture("search_songs")).expect("fixture json");
    let rows = v
        .pointer_mut(SEARCH_ROWS)
        .and_then(Value::as_array_mut)
        .expect("rows");
    for i in [4, 5] {
        without_columns(rows[i].as_object_mut().expect("row"));
    }
    rows[7]["musicResponsiveListItemRenderer"]["flexColumns"]
        .as_array_mut()
        .expect("columns")
        .truncate(2);
    let songs = convert::search_songs(&v.to_string()).expect("parse");
    let mut want = row_ids("search_songs", SEARCH_ROWS);
    want.drain(4..6);
    let ids: Vec<String> = songs.iter().map(|t| t.id.0.clone()).collect();
    assert_eq!(ids, want);
}

#[test]
fn an_album_row_that_cant_be_read_is_left_out_and_the_rest_kept() {
    let raw = mangled(
        "search_albums",
        &format!("{SEARCH_ROWS}/2"),
        without_columns,
    );
    let albums = convert::search_albums(&raw).expect("parse");
    let mut want = row_ids("search_albums", SEARCH_ROWS);
    want.remove(2);
    let ids: Vec<String> = albums.iter().map(|a| a.id.0.clone()).collect();
    assert_eq!(ids, want);
}

#[test]
fn an_artist_row_that_cant_be_read_is_left_out_and_the_rest_kept() {
    let raw = mangled(
        "search_artists",
        &format!("{SEARCH_ROWS}/1"),
        without_columns,
    );
    let artists = convert::search_artists(&raw).expect("parse");
    let mut want = row_ids("search_artists", SEARCH_ROWS);
    want.remove(1);
    let ids: Vec<String> = artists.iter().map(|a| a.id.0.clone()).collect();
    assert_eq!(ids, want);
}

#[test]
fn a_playlist_row_that_cant_be_read_is_left_out_and_the_rest_kept() {
    let raw = mangled(
        "search_playlists",
        &format!("{SEARCH_ROWS}/3"),
        without_columns,
    );
    let playlists = convert::search_playlists(&raw).expect("parse");
    let mut want: Vec<String> = row_ids("search_playlists", SEARCH_ROWS)
        .into_iter()
        .map(|id| convert::bare_playlist_id(&id).to_string())
        .collect();
    want.remove(3);
    let ids: Vec<String> = playlists.iter().map(|p| p.id.0.clone()).collect();
    assert_eq!(ids, want);
}

#[test]
fn a_search_page_that_isnt_a_list_still_fails() {
    let raw = json!({ "contents": { "tabbedSearchResultsRenderer": {} } }).to_string();
    assert!(convert::search_songs(&raw).is_err());
}

// ---------------------------------------------------------------------------
// The library's artists (its subscriptions): a first page and a continuation, one row of
// each unreadable.

fn artist_row(id: &str, name: &str) -> Value {
    json!({ "musicResponsiveListItemRenderer": {
        "navigationEndpoint": { "browseEndpoint": { "browseId": id } },
        "flexColumns": [
            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": name }] } } },
            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "12 songs" }] } } },
        ],
    } })
}

fn unreadable_artist_row(id: &str) -> Value {
    json!({ "musicResponsiveListItemRenderer": {
        "navigationEndpoint": { "browseEndpoint": { "browseId": id } },
    } })
}

fn library_artist_pages() -> Vec<String> {
    let first = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
        "sectionListRenderer": { "contents": [{ "musicShelfRenderer": {
            "contents": [
                artist_row("UC0000000000000000000001", "One"),
                unreadable_artist_row("UC0000000000000000000002"),
                artist_row("UC0000000000000000000003", "Three"),
            ],
            "continuations": [{ "nextContinuationData": { "continuation": "PAGE2" } }],
        } }] },
    } } }] } } });
    let second = json!({ "continuationContents": { "musicShelfContinuation": {
        "contents": [
            unreadable_artist_row("UC0000000000000000000004"),
            artist_row("UC0000000000000000000005", "Five"),
        ],
    } } });
    vec![first.to_string(), second.to_string()]
}

#[test]
fn library_artists_keep_the_rows_around_one_that_cant_be_read() {
    let artists = convert::library_subscriptions(&library_artist_pages()).expect("parse");
    let ids: Vec<&str> = artists.iter().map(|a| a.id.0.as_str()).collect();
    assert_eq!(
        ids,
        [
            "UC0000000000000000000001",
            "UC0000000000000000000003",
            "UC0000000000000000000005"
        ]
    );
}

#[test]
fn library_artists_page_on_past_a_row_that_cant_be_read() {
    // The next page's token is read from the raw page, not from ytmapi-rs's parse of it.
    let pages = library_artist_pages();
    assert_eq!(
        convert::shelf_continuation(&pages[0]).as_deref(),
        Some("PAGE2")
    );
    assert_eq!(convert::shelf_continuation(&pages[1]), None);
}

// ---------------------------------------------------------------------------
// The artist page

#[test]
fn an_artist_top_song_ytmapi_cant_read_is_read_from_its_row() {
    // Without its menu, ytmapi-rs finds no like status; the row itself is fine.
    let raw = mangled(
        "artist",
        &format!(
            "{ARTIST_SECTIONS}/0/musicShelfRenderer/contents/1/musicResponsiveListItemRenderer"
        ),
        |r| {
            r.remove("menu");
        },
    );
    let artist = convert::artist(&raw).expect("parse");
    let ids: Vec<String> = artist.top_songs.iter().map(|t| t.id.0.clone()).collect();
    assert_eq!(
        ids,
        row_ids(
            "artist",
            &format!("{ARTIST_SECTIONS}/0/musicShelfRenderer/contents")
        )
    );
    let song = &artist.top_songs[1];
    assert_eq!(song.id, TrackId("Rgrt_8mXrK8".into()));
    assert!(!song.title.is_empty());
    // Linked as ytmapi-rs links the other rows' artist.
    assert_eq!(
        song.artists[0].id,
        Some(ArtistId("UCRr1xG_2WIDs18a6cIiCxeA".into()))
    );
    assert_eq!(song.artists[0], artist.top_songs[0].artists[0]);
}

#[test]
fn an_artist_album_that_cant_be_read_is_left_out_and_the_rest_kept() {
    let albums = format!("{ARTIST_SECTIONS}/1/musicCarouselShelfRenderer/contents");
    let raw = mangled(
        "artist",
        &format!("{albums}/4/musicTwoRowItemRenderer"),
        |r| {
            r.remove("menu");
        },
    );
    let artist = convert::artist(&raw).expect("parse");
    let mut want = row_ids("artist", &albums);
    want.remove(4);
    let ids: Vec<String> = artist.albums.iter().map(|a| a.id.0.clone()).collect();
    assert_eq!(ids, want);
}

/// The ids of the cards of the artist fixture's carousel `section` (its place on the page):
/// what each plays or opens.
fn shelf_ids(section: usize) -> Vec<String> {
    let v: Value = serde_json::from_str(&fixture("artist")).expect("fixture json");
    v.pointer(&format!(
        "{ARTIST_SECTIONS}/{section}/musicCarouselShelfRenderer/contents"
    ))
    .and_then(Value::as_array)
    .expect("cards")
    .iter()
    .map(|card| {
        let nav = card
            .pointer("/musicTwoRowItemRenderer/navigationEndpoint")
            .expect("card");
        nav.pointer("/watchEndpoint/videoId")
            .or_else(|| nav.pointer("/browseEndpoint/browseId"))
            .and_then(Value::as_str)
            .expect("card id")
            .to_string()
    })
    .collect()
}

/// The recorded page (Daft Punk, English) has "Singles & EPs", which ytmapi-rs 0.3.3 never
/// reads, and the shelves after it: each is read in full, in the page's order, and "From
/// your library" (the account's own) is left out.
#[test]
fn an_artist_page_has_its_singles_videos_playlists_and_related_artists() {
    let artist = convert::artist(&fixture("artist")).expect("parse");
    let ids = |v: Vec<&str>| v.into_iter().map(str::to_string).collect::<Vec<_>>();
    assert_eq!(
        artist
            .singles
            .iter()
            .map(|a| a.id.0.as_str())
            .collect::<Vec<_>>(),
        shelf_ids(2)
    );
    let single = &artist.singles[0];
    assert_eq!(single.title, "GLBTM (Studio Outtakes)");
    assert_eq!(single.year.as_deref(), Some("2023"));
    assert_eq!(single.artists[0].name, "Daft Punk", "the page's artist");
    assert!(single.single && single.thumbnail.is_some());

    let videos: Vec<&str> = artist
        .videos
        .iter()
        .map(|v| v.track.id.0.as_str())
        .collect();
    assert_eq!(ids(videos), shelf_ids(3));
    let video = &artist.videos[0];
    assert_eq!(video.track.video_type, VideoType::MusicVideo);
    assert_eq!(video.track.artists[0].name, "Daft Punk");
    assert_eq!(video.views.as_deref(), Some("907M views"));
    let live: Vec<&str> = artist.live.iter().map(|v| v.track.id.0.as_str()).collect();
    assert_eq!(ids(live), shelf_ids(4));

    // Playlist ids are bare: the cards' browse ids without `VL`.
    let bare = |s: Vec<String>| -> Vec<String> {
        s.into_iter()
            .map(|id| id.trim_start_matches("VL").to_string())
            .collect()
    };
    let featured: Vec<&str> = artist.featured_on.iter().map(|p| p.id.0.as_str()).collect();
    assert_eq!(ids(featured), bare(shelf_ids(6)));
    assert_eq!(artist.featured_on[0].title, "Presenting Daft Punk");
    let own: Vec<&str> = artist.playlists.iter().map(|p| p.id.0.as_str()).collect();
    assert_eq!(ids(own), bare(shelf_ids(7)));
    assert_eq!(artist.playlists[0].title, "Daft Punk Essentials");
    let related: Vec<&str> = artist.related.iter().map(|a| a.id.0.as_str()).collect();
    assert_eq!(ids(related), shelf_ids(8));
    assert_eq!(artist.related[0].name, "Gesaffelstein");
    // The albums are still ytmapi-rs's, and no release is listed twice.
    assert_eq!(
        artist
            .albums
            .iter()
            .map(|a| a.id.0.clone())
            .collect::<Vec<_>>(),
        shelf_ids(1)
    );
}

/// Each shelf shows its first items; its header says where the rest are. Top songs and
/// videos go on as playlists (bare ids), the albums and singles on the discography page
/// with the params for each kind.
#[test]
fn an_artist_page_says_where_each_shelf_goes_on() {
    let artist = convert::artist(&fixture("artist")).expect("parse");
    assert_eq!(artist.top_songs.len(), 5);
    assert_eq!(
        artist.songs_all,
        Some(PlaylistId(
            "OLAK5uy_lNVBcjNtiCwq-n95uoxJ-Gd4vsfMkyZNs".into()
        ))
    );
    assert_eq!(
        artist.videos_all,
        Some(PlaylistId(
            "OLAK5uy_mvGpNqcAglCR8WbCLLHnIitRBdLjho0ZI".into()
        ))
    );
    let discography = |params: &str| {
        Some(BrowseRef {
            id: "MPADUCRr1xG_2WIDs18a6cIiCxeA".into(),
            params: Some(params.into()),
        })
    };
    assert_eq!(artist.albums_all, discography("ggMIegYIARoCAQI%3D"));
    assert_eq!(artist.singles_all, discography("ggMIegYIAhoCAQI%3D"));
}

/// The page follows the account's language, and ytmapi-rs knows the shelves by their
/// English titles only. Under other titles, and with the albums' title linking nowhere (as
/// an artist with a few albums has it), each shelf is told by its shape: the same page.
#[test]
fn an_artist_page_in_another_language_reads_the_same() {
    let english = convert::artist(&fixture("artist")).expect("english");
    let mut v: Value = serde_json::from_str(&fixture("artist")).expect("fixture json");
    let sections = v
        .pointer_mut(ARTIST_SECTIONS)
        .and_then(Value::as_array_mut)
        .expect("sections");
    for (i, section) in sections.iter_mut().enumerate() {
        let title = section.pointer_mut(
            "/musicCarouselShelfRenderer/header/musicCarouselShelfBasicHeaderRenderer/title/runs/0",
        );
        if let Some(Value::Object(run)) = title {
            run.insert("text".into(), json!(format!("Regal {i}")));
            if i == 1 {
                run.remove("navigationEndpoint");
            }
        }
    }
    let other = convert::artist(&v.to_string()).expect("other language");
    assert!(other.albums.len() == english.albums.len() && !other.albums.is_empty());
    assert_eq!(
        other.albums.iter().map(|a| &a.id).collect::<Vec<_>>(),
        english.albums.iter().map(|a| &a.id).collect::<Vec<_>>()
    );
    assert_eq!(other.singles, english.singles);
    assert_eq!(other.videos, english.videos);
    assert_eq!(other.live, english.live);
    assert_eq!(other.featured_on, english.featured_on);
    assert_eq!(other.playlists, english.playlists);
    assert_eq!(other.related, english.related);
    // The albums' title links nowhere here; its "More" button still does.
    assert!(english.albums_all.is_some() && english.songs_all.is_some());
    assert_eq!(other.albums_all, english.albums_all);
    assert_eq!(other.singles_all, english.singles_all);
    assert_eq!(other.songs_all, english.songs_all);
    assert_eq!(other.videos_all, english.videos_all);
}
