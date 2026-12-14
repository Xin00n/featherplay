//! Live checks against the secondary test account. Run with
//! `FEATHERPLAY_COOKIES_FILE=<path> cargo test -p featherplay-ytm -- --ignored`.
//!
//! Each request runs once, nothing retries. The writes are one like on the test track,
//! always reverted to indifferent, playlists made then deleted, and a play the app reported
//! taken off the history again (`live_played_song_is_in_the_history_then_removed`).

use featherplay_core::model::{LikeStatus, TrackId, VideoType};
use featherplay_ytm::{SearchFilter, SongLyrics, YtMusic};

const SONG: &str = "Jb6gcoR266U";
/// "Daftendirekt" on Homework: the one track the live test may rate.
const RATE_TRACK: &str = "H9gERrxL78U";

async fn connect() -> YtMusic {
    let path =
        std::env::var("FEATHERPLAY_COOKIES_FILE").expect("FEATHERPLAY_COOKIES_FILE is not set");
    let cookies = std::fs::read_to_string(&path).expect("cookie file is not readable");
    YtMusic::from_cookie_header(cookies.trim())
        .await
        .expect("sign in with the cookie header")
}

/// Where the `live_record_*` tests write: `FEATHERPLAY_RECORD_DIR`. Unset, `test` is
/// skipped, saying so, before any request.
fn record_dir(test: &str) -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("FEATHERPLAY_RECORD_DIR").map(std::path::PathBuf::from);
    if dir.is_none() {
        eprintln!("{test}: skipped, FEATHERPLAY_RECORD_DIR is not set");
    }
    dir
}

/// The app's own sign-in check, and nothing more: the page (for the client version), then
/// one library read. Two requests, both reads.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_sign_in_check() {
    let yt = connect().await;
    let playlists = yt.library_playlists().await.expect("library playlists");
    println!("signed in: {} library playlists", playlists.len());
}

/// Startup's requests, timed: the sign-in, Home (its first page, then one continuation,
/// one after the other), and one more continuation on its own, which is about what the
/// second of Home's requests costs. Four reads; counts only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_startup_timing() {
    let t = std::time::Instant::now();
    let yt = connect().await;
    let sign_in = t.elapsed();
    let t = std::time::Instant::now();
    let home = yt.home().await.expect("home");
    let feed = t.elapsed();
    let more = match &home.more {
        Some(token) => {
            let t = std::time::Instant::now();
            let page = yt.home_more(token).await.expect("home, more");
            format!(
                "{} ms ({} shelves)",
                t.elapsed().as_millis(),
                page.shelves.len()
            )
        }
        None => "none".into(),
    };
    println!(
        "TIMING sign-in {} ms | home {} ms ({} shelves) | one continuation {more}",
        sign_in.as_millis(),
        feed.as_millis(),
        home.shelves.len()
    );
}

/// A session resumed with a client version kept from an earlier sign-in, as the app starts
/// a known session: no page request, straight to Home. An old version (2020) is still
/// taken as it is (one read, checked 2026-11-08); a refused one ("0.1": Google answers it
/// with an error) signs in once and Home goes again with the fresh version (three
/// requests). Counts only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_resumed_session() {
    let path =
        std::env::var("FEATHERPLAY_COOKIES_FILE").expect("FEATHERPLAY_COOKIES_FILE is not set");
    let cookies = std::fs::read_to_string(&path).expect("cookie file is not readable");
    let id = featherplay_ytm::Identity::default();
    let old = YtMusic::resume(cookies.trim(), &id, "1.20200101.01.00").expect("resume");
    let home = old.home().await.expect("home with an old version");
    assert_eq!(old.client_version().as_deref(), Some("1.20200101.01.00"));
    println!("old version: {} shelves", home.shelves.len());

    let refused = YtMusic::resume(cookies.trim(), &id, "0.1").expect("resume");
    let home = refused.home().await.expect("home after the refresh");
    let fresh = refused.client_version().expect("a version");
    assert_ne!(fresh, "0.1", "not refreshed");
    println!(
        "refused version: {} shelves, now {fresh}",
        home.shelves.len()
    );
}

#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_reads() {
    let yt = connect().await;

    let found = yt
        .search("Daft Punk Around the World", SearchFilter::Songs)
        .await
        .expect("search");
    let song = found
        .songs
        .iter()
        .find(|t| t.id.0 == SONG)
        .expect("Around the World in results");
    assert_eq!(song.video_type, VideoType::Song);
    println!("search: {} songs", found.songs.len());

    let liked = yt.liked_songs().await.expect("liked songs");
    assert!(!liked.is_empty(), "liked songs is empty (signed out?)");
    println!("liked songs: {}", liked.len());

    let radio = yt.radio(&TrackId(SONG.into())).await.expect("radio");
    assert!(radio.len() >= 10, "radio gave {} tracks", radio.len());
    println!("radio: {} tracks", radio.len());

    // Counts only: a strapline ("Listen again") can carry the account name.
    let home = yt.home().await.expect("home").shelves;
    assert!(home.len() >= 3, "home gave {} shelves", home.len());
    let items: usize = home.iter().map(|s| s.items.len()).sum();
    println!("home: {} shelves, {items} items", home.len());

    // Library lists have no fixtures; check they parse. Counts only.
    let playlists = yt.library_playlists().await.expect("library playlists");
    let albums = yt.library_albums().await.expect("library albums");
    let artists = yt.library_subscriptions().await.expect("subscriptions");
    println!(
        "library: {} playlists, {} albums, {} artists",
        playlists.len(),
        albums.len(),
        artists.len()
    );
}

#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; likes then reverts one track"]
async fn live_like_then_revert() {
    let yt = connect().await;
    let found = yt
        .search("Daft Punk Around the World", SearchFilter::Songs)
        .await
        .expect("search");
    let album_id = found
        .songs
        .iter()
        .find(|t| t.id.0 == SONG)
        .and_then(|t| t.album.clone())
        .expect("song with album")
        .id;
    let like_of = |album: &featherplay_ytm::Album| {
        album
            .tracks
            .iter()
            .find(|t| t.id.0 == RATE_TRACK)
            .map(|t| t.like)
            .expect("test track on the album")
    };

    let before = like_of(&yt.album(&album_id).await.expect("album"));
    assert_eq!(
        before,
        LikeStatus::Indifferent,
        "test track is not indifferent; leaving it alone"
    );

    let id = TrackId(RATE_TRACK.into());
    let liked = yt.rate(&id, LikeStatus::Like).await;
    // Revert exactly once, even if the like failed.
    let reverted = yt.rate(&id, LikeStatus::Indifferent).await;
    liked.expect("like");
    reverted.expect("revert to indifferent");

    let after = like_of(&yt.album(&album_id).await.expect("album after revert"));
    assert_eq!(
        after,
        LikeStatus::Indifferent,
        "revert did not stick: check manually"
    );
    println!("rate: like then revert ok, state after = {after:?}");
}

/// The sidebar menu's writes on a throwaway playlist, never on one of the user's: creates
/// it, renames it, then deletes it (three writes), with a library read after each step.
/// `FEATHERPLAY_IDENTITY` (`authuser/pageid`, as settings.toml has it) acts as that
/// identity; without it, the cookie's default one. Prints counts and outcomes only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; creates, renames and deletes a throwaway playlist"]
async fn live_playlist_rename_then_delete() {
    let mut yt = connect().await;
    if let Ok(value) = std::env::var("FEATHERPLAY_IDENTITY")
        && let Some((user, page)) = value.split_once('/')
    {
        let identity = featherplay_ytm::Identity::new(user.parse().expect("authuser"), Some(page))
            .expect("identity");
        yt = yt.as_identity(&identity).expect("client");
    }
    const NAME: &str = "featherplay live test (safe to delete)";
    const RENAMED: &str = "featherplay live test, renamed (safe to delete)";

    let id = yt.create_playlist(NAME, &[]).await.expect("create");
    // From here on, delete exactly once whatever happens in between.
    let renamed = yt.rename_playlist(&id, RENAMED).await;
    let after_rename = yt.library_playlists().await;
    let deleted = yt.delete_playlist(&id).await;
    let after_delete = yt.library_playlists().await;

    renamed.expect("rename");
    deleted.expect("delete: remove the test playlist by hand");
    let listed = after_rename.expect("library after the rename");
    let mine = listed.iter().find(|p| p.id == id);
    assert_eq!(
        mine.map(|p| p.title.as_str()),
        Some(RENAMED),
        "the renamed playlist isn't in the library under its new name"
    );
    assert!(
        mine.is_some_and(|p| p.owned),
        "the account's own playlist reads as saved"
    );
    let gone = !after_delete
        .expect("library after the delete")
        .iter()
        .any(|p| p.id == id);
    assert!(gone, "the deleted playlist is still listed: check by hand");
    let saved = listed.iter().filter(|p| !p.owned).count();
    println!(
        "playlist: created, renamed, deleted; library had {} playlists, {saved} saved",
        listed.len()
    );
}

/// One read of the account menu. With `FEATHERPLAY_RECORD_DIR` set, its raw JSON is
/// written there as `account_menu.raw.json`, unscrubbed: scrub it before it becomes the
/// fixture. Prints which fields are present, never their values.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_account_info() {
    let yt = connect().await;
    let raw = yt.account_menu_raw().await.expect("account menu");
    if let Some(dir) = std::env::var_os("FEATHERPLAY_RECORD_DIR") {
        let path = std::path::Path::new(&dir).join("account_menu.raw.json");
        std::fs::write(&path, &raw).expect("write the recording");
        println!("recorded {} bytes", raw.len());
    }
    let info = featherplay_ytm::convert::account_info(&raw).expect("account info");
    assert!(!info.name.is_empty(), "no account name");
    println!(
        "account: name {} chars, handle {}, photo {}",
        info.name.chars().count(),
        if info.handle.is_some() { "yes" } else { "no" },
        if info.photo.is_some() { "yes" } else { "no" },
    );
}

/// One read of the search suggestions for a partial query. With `FEATHERPLAY_RECORD_DIR`
/// set, its raw JSON is written there as `search_suggestions.raw.json`, unscrubbed: a
/// signed-in reply lists the account's past searches, so scrub it before it becomes the
/// fixture. Prints counts only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_search_suggestions() {
    let yt = connect().await;
    let raw = yt
        .search_suggestions_raw("daft pu")
        .await
        .expect("search suggestions");
    if let Some(dir) = std::env::var_os("FEATHERPLAY_RECORD_DIR") {
        let path = std::path::Path::new(&dir).join("search_suggestions.raw.json");
        std::fs::write(&path, &raw).expect("write the recording");
    }
    let suggestions =
        featherplay_ytm::convert::search_suggestions(&raw).expect("search suggestions parse");
    println!(
        "search suggestions: {} bytes, {} completions, {} results",
        raw.len(),
        suggestions.queries.len(),
        suggestions.results.len()
    );
}

/// Switching back and forth, read-only: as each identity the switcher lists, then the
/// first one again, Home, the library playlists and Liked songs must load (Home may be
/// empty, never an error). Then, as each identity, the first playlist of every other one:
/// a playlist this identity can't see is `NotFound`, never a parse error. Prints only each
/// identity's shape, its counts and which identities gave the same playlist list (groups
/// A, B, ...), never names or ids.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_switching_reads() {
    let yt = connect().await;
    let list = yt.accounts().await.expect("account switcher");
    assert!(!list.is_empty(), "the switcher lists no identities");
    let mut firsts = Vec::new();
    let mut groups: Vec<Vec<String>> = Vec::new();
    for account in &list {
        let as_it = yt.as_identity(&account.identity).expect("client");
        let home = as_it.home().await.expect("home").shelves;
        let playlists = as_it.library_playlists().await.expect("library playlists");
        let liked = as_it.liked_songs().await.expect("liked songs");
        let ids: Vec<String> = playlists.iter().map(|p| p.id.0.clone()).collect();
        let group = match groups.iter().position(|g| *g == ids) {
            Some(i) => i,
            None => {
                groups.push(ids);
                groups.len() - 1
            }
        };
        println!(
            "{:?}: listed active {}, channel {}, home {} shelves, {} playlists (list {}), {} liked",
            account.identity,
            account.active,
            account.has_channel,
            home.len(),
            playlists.len(),
            (b'A' + group as u8) as char,
            liked.len()
        );
        firsts.push(playlists.first().map(|p| p.id.clone()));
    }
    let back = yt.as_identity(&list[0].identity).expect("client");
    let home = back
        .home()
        .await
        .expect("home after switching back")
        .shelves;
    println!(
        "back to {:?}: home {} shelves",
        list[0].identity,
        home.len()
    );

    // Other identities' playlists, as the brand account (the reported switch).
    let Some(brand) = list.iter().find(|a| a.identity.page_id().is_some()) else {
        return;
    };
    let as_brand = yt.as_identity(&brand.identity).expect("client");
    for (account, first) in list.iter().zip(&firsts) {
        let Some(id) = first
            .as_ref()
            .filter(|_| account.identity != brand.identity)
        else {
            continue;
        };
        let answer = match as_brand.playlist(id).await {
            Ok(p) => format!("readable, {} tracks", p.tracks.len()),
            Err(featherplay_ytm::ApiError::NotFound) => "not available".into(),
            Err(e) => panic!("{:?}'s playlist as the brand: {e}", account.identity),
        };
        println!(
            "{:?}'s first playlist as the brand: {answer}",
            account.identity
        );
    }
}

/// Records Explore's pages and the history as raw JSON into `FEATHERPLAY_RECORD_DIR`, for
/// the fixtures (scrub them before committing: the history is personal). Read-only, one
/// request per page, eight pages. Prints sizes only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; records into FEATHERPLAY_RECORD_DIR, skips without it"]
async fn live_record_discovery() {
    let Some(dir) = record_dir("live_record_discovery") else {
        return;
    };
    let dir = dir.as_path();
    let yt = connect().await;
    let pages: [(&str, &str, Option<&str>); 7] = [
        ("explore", "FEmusic_explore", None),
        ("new_releases", "FEmusic_new_releases", None),
        ("new_releases_albums", "FEmusic_new_releases_albums", None),
        ("charts", "FEmusic_charts", None),
        ("charts_global", "FEmusic_charts", Some("ZZ")),
        ("moods", "FEmusic_moods_and_genres", None),
        ("history", "FEmusic_history", None),
    ];
    let mut moods = String::new();
    for (name, id, country) in pages {
        let raw = yt.browse_raw(id, None, country).await.expect(name);
        std::fs::write(dir.join(format!("{name}.raw.json")), &raw).expect("write");
        println!("{name}: {} bytes", raw.len());
        if name == "moods" {
            moods = raw;
        }
    }
    // The first mood's playlists.
    let v: serde_json::Value = serde_json::from_str(&moods).expect("moods json");
    let params = first_mood_params(&v).expect("a mood button");
    let raw = yt
        .browse_raw("FEmusic_moods_and_genres_category", Some(&params), None)
        .await
        .expect("mood playlists");
    std::fs::write(dir.join("mood_playlists.raw.json"), &raw).expect("write");
    println!("mood_playlists: {} bytes", raw.len());
}

/// A song with timed lyrics (Musixmatch's), the one `tests/fixtures/timed_lyrics.json` was
/// recorded from. Most songs' lyrics are untimed, as "Around the World" (`UNTIMED_SONG`).
const TIMED_SONG: &str = "6Zt4P1scOwE";
const UNTIMED_SONG: &str = "K0HSD_i2DvA";

/// Records `TIMED_SONG`'s Lyrics tab page as the mobile app gets it, raw, into
/// `FEATHERPLAY_RECORD_DIR`: two reads. Prints its size only. Scrub it before committing
/// (`timed_lyrics.json` keeps the timings, with placeholder words).
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; records into FEATHERPLAY_RECORD_DIR, skips without it"]
async fn live_record_timed_lyrics() {
    let Some(dir) = record_dir("live_record_timed_lyrics") else {
        return;
    };
    let yt = connect().await;
    let raw = yt
        .timed_lyrics_raw(&TrackId(TIMED_SONG.into()))
        .await
        .expect("mobile lyrics page")
        .expect("a lyrics tab");
    std::fs::write(dir.join("timed_lyrics.raw.json"), &raw).expect("write");
    println!("timed lyrics page: {} bytes", raw.len());
}

/// The search the v0.1.0 release failed on ("exciting" in Songs: one row it couldn't read
/// failed the whole page), or `FEATHERPLAY_SEARCH`, raw, into `FEATHERPLAY_RECORD_DIR`.
/// `FEATHERPLAY_SEARCH_FILTER` picks `videos`, `albums`, `artists` or `playlists` instead of
/// songs. With `FEATHERPLAY_IDENTITY` (a `key()`), as that identity, only if the cookie's
/// account switcher lists it. One read, two with an identity. Prints sizes only. Scrub it before committing.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; records into FEATHERPLAY_RECORD_DIR, skips without it"]
async fn live_record_search() {
    let Some(dir) = record_dir("live_record_search") else {
        return;
    };
    let query = std::env::var("FEATHERPLAY_SEARCH").unwrap_or_else(|_| "exciting".into());
    let filter = std::env::var("FEATHERPLAY_SEARCH_FILTER").unwrap_or_else(|_| "songs".into());
    let f = match filter.as_str() {
        "songs" => SearchFilter::Songs,
        "videos" => SearchFilter::Videos,
        "albums" => SearchFilter::Albums,
        "artists" => SearchFilter::Artists,
        "playlists" => SearchFilter::Playlists,
        other => panic!("unknown filter {other}"),
    };
    let mut yt = connect().await;
    if let Ok(key) = std::env::var("FEATHERPLAY_IDENTITY") {
        let identity = featherplay_ytm::Identity::from_key(&key).expect("identity key");
        let listed = yt
            .accounts()
            .await
            .expect("account switcher")
            .iter()
            .any(|a| a.identity == identity);
        println!("identity listed by this cookie: {listed}");
        assert!(listed, "not one of this cookie's identities");
        yt = yt.as_identity(&identity).expect("client");
    }
    let raw = yt.search_raw(&query, f).await.expect("search");
    let name = query.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    std::fs::write(dir.join(format!("search_{filter}_{name}.raw.json")), &raw).expect("write");
    println!("search: {} bytes", raw.len());
}

/// A song's own lyrics, timed and untimed: two reads for the timed one, three for the other.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_lyrics() {
    let yt = connect().await;
    let timed = yt
        .lyrics(&TrackId(TIMED_SONG.into()))
        .await
        .expect("lyrics");
    let Some(SongLyrics::Timed(timed)) = timed else {
        panic!("no timed lyrics: {timed:?}");
    };
    println!("timed: {} lines, {:?}", timed.lines.len(), timed.source);
    let plain = yt
        .lyrics(&TrackId(UNTIMED_SONG.into()))
        .await
        .expect("lyrics");
    let Some(SongLyrics::Plain(plain)) = plain else {
        panic!("not plain lyrics: {plain:?}");
    };
    println!(
        "plain: {} lines, {:?}",
        plain.text.lines().count(),
        plain.source
    );
}

/// Explore and the history parse live: six reads. Counts only (the history is personal).
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_explore_and_history() {
    let yt = connect().await;
    let releases = yt.new_releases().await.expect("new releases");
    assert!(!releases.is_empty(), "no new releases");
    let charts = yt.charts(None).await.expect("charts");
    assert!(charts.country.is_some() && !charts.artists.is_empty());
    let global = yt.charts(Some("ZZ")).await.expect("global charts");
    assert_eq!(global.country.as_deref(), Some("ZZ"));
    let moods = yt.moods().await.expect("moods");
    let first = &moods.first().expect("a mood section").moods[0];
    let page = yt
        .mood_playlists(&first.params)
        .await
        .expect("mood playlists");
    assert!(!page.shelves.is_empty());
    let history = yt.history().await.expect("history");
    println!(
        "explore: {} release shelves, {} chart artists, {} countries, {} mood sections, \
         {} mood shelves; history: {} days",
        releases.len(),
        charts.artists.len(),
        charts.countries.len(),
        moods.len(),
        page.shelves.len(),
        history.len()
    );
}

/// What pasted links look up: the user's example song link (the one-track watch lookup), one
/// album playlist and one artist, all public. Three reads after the sign-in, nothing else.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_link_lookups() {
    use featherplay_core::model::{ArtistId, PlaylistId};
    let yt = connect().await;

    let id = TrackId("UjiL0RxrDAI".into());
    let track = yt.track(&id).await.expect("track").expect("the song plays");
    assert_eq!(track.id, id);
    assert!(!track.title.is_empty() && track.duration.is_some());
    println!(
        "track: {:?}, {} artists, {:?}",
        track.video_type,
        track.artists.len(),
        track.duration
    );

    let list = PlaylistId("OLAK5uy_kfP7kUsS6hmTXdnO5JlTVRSn-LLt1bqtM".into());
    let playlist = yt.playlist(&list).await.expect("album playlist");
    assert!(!playlist.tracks.is_empty());
    println!("album playlist: {} tracks", playlist.tracks.len());

    let artist = yt
        .artist(&ArtistId("UCRr1xG_2WIDs18a6cIiCxeA".into()))
        .await
        .expect("artist");
    assert!(!artist.summary.name.is_empty());
    println!("artist: {}", artist.summary.name);
}

/// Issue #15's writes on a throwaway playlist: creates it with two songs (one write), reads
/// it, moves its first song to the end with no successor (one write), reads it again, then
/// deletes it (one write) whatever happened in between. A playlist just made reads as not
/// found for a moment, so the first read goes again while it does, as the app's does (three
/// more at most, 3 s of waiting). Five to eight requests. Prints ids and outcomes only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; creates, reorders and deletes a throwaway playlist"]
async fn live_playlist_create_move_then_delete() {
    use featherplay_ytm::PlaylistMove;
    const NAME: &str = "featherplay test 1125";
    let yt = connect().await;
    let songs = [TrackId(SONG.into()), TrackId(RATE_TRACK.into())];

    let id = yt.create_playlist(NAME, &songs).await.expect("create");
    // From here on, delete exactly once whatever happens in between.
    let mut made = yt.playlist(&id).await;
    for wait in [500, 1000, 1500] {
        if !matches!(made, Err(featherplay_ytm::ApiError::NotFound)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        made = yt.playlist(&id).await;
    }
    let moved = match &made {
        Ok(p) if p.entries.len() == 2 => {
            let first = p.entries[0].clone().expect("an entry");
            Some(
                yt.move_in_playlist(
                    &id,
                    &[PlaylistMove {
                        entry: first,
                        before: None,
                    }],
                )
                .await,
            )
        }
        _ => None,
    };
    let after = match &moved {
        Some(Ok(())) => Some(yt.playlist(&id).await),
        _ => None,
    };
    let deleted = yt.delete_playlist(&id).await;

    deleted.expect("delete: remove the test playlist by hand");
    let made = made.expect("read after create");
    let order = |p: &featherplay_ytm::Playlist| -> Vec<String> {
        p.tracks.iter().map(|t| t.id.0.clone()).collect()
    };
    println!(
        "created: {:?}, editable {}, {} entries",
        order(&made),
        made.editable,
        made.entries.iter().flatten().count()
    );
    assert_eq!(order(&made), [SONG, RATE_TRACK], "made in the order given");
    assert!(
        made.editable,
        "the account's own playlist reads as editable"
    );
    moved
        .expect("two entries to move")
        .expect("move the first song to the end");
    let after = after
        .expect("a read after the move")
        .expect("read after move");
    println!("after the move: {:?}", order(&after));
    assert_eq!(
        order(&after),
        [RATE_TRACK, SONG],
        "a move with no successor goes to the end"
    );
}

/// Signed out, with no cookies at all: what the app reads as a visitor. One read each: the
/// four search tabs, an album, an artist, a public
/// playlist, Home (its first page and one continuation), a radio, a link's track, lyrics
/// (two or three) and Explore's three pages. Counts only. The account's own calls answer
/// `SignInRequired` without a request.
#[tokio::test]
#[ignore = "live: signed out, no cookies"]
async fn live_signed_out() {
    use featherplay_core::model::{ArtistId, LikeStatus, PlaylistId};
    use featherplay_ytm::ApiError;

    let yt = YtMusic::guest().expect("a visitor client");
    assert!(!yt.signed_in());

    let q = "in love with myself";
    let songs = yt
        .search(q, SearchFilter::Songs)
        .await
        .expect("songs")
        .songs;
    let albums = yt
        .search(q, SearchFilter::Albums)
        .await
        .expect("albums")
        .albums;
    let artists = yt.search(q, SearchFilter::Artists).await.expect("artists");
    let playlists = yt
        .search(q, SearchFilter::Playlists)
        .await
        .expect("playlists");
    assert!(!songs.is_empty() && !albums.is_empty());
    println!(
        "search: {} songs, {} albums, {} artists, {} playlists",
        songs.len(),
        albums.len(),
        artists.artists.len(),
        playlists.playlists.len()
    );

    let album = yt.album(&albums[0].id).await.expect("album");
    assert!(!album.tracks.is_empty());
    let artist = yt
        .artist(&ArtistId("UCRr1xG_2WIDs18a6cIiCxeA".into()))
        .await
        .expect("artist");
    assert!(!artist.top_songs.is_empty());
    let list = PlaylistId("OLAK5uy_kfP7kUsS6hmTXdnO5JlTVRSn-LLt1bqtM".into());
    let playlist = yt.playlist(&list).await.expect("public playlist");
    assert!(!playlist.tracks.is_empty());
    println!(
        "album: {} tracks; artist: {} top songs, {} albums; playlist: {} tracks",
        album.tracks.len(),
        artist.top_songs.len(),
        artist.albums.len(),
        playlist.tracks.len()
    );

    let home = yt.home().await.expect("home");
    let items: usize = home.shelves.iter().map(|s| s.items.len()).sum();
    println!("home: {} shelves, {items} items", home.shelves.len());

    let radio = yt.radio(&TrackId(SONG.into())).await.expect("radio");
    assert!(radio.len() >= 10, "radio gave {} tracks", radio.len());
    let track = yt.track(&TrackId(SONG.into())).await.expect("track");
    assert!(track.is_some());
    let lyrics = match yt
        .lyrics(&TrackId(TIMED_SONG.into()))
        .await
        .expect("lyrics")
    {
        Some(SongLyrics::Timed(t)) => format!("timed, {} lines", t.lines.len()),
        Some(SongLyrics::Plain(p)) => format!("plain, {} lines", p.text.lines().count()),
        None => "none".into(),
    };
    println!("radio: {} tracks; lyrics: {lyrics}", radio.len());

    let releases = yt.new_releases().await.expect("new releases");
    let charts = yt.charts(None).await.expect("charts");
    let moods = yt.moods().await.expect("moods");
    println!(
        "explore: {} release shelves, {} chart artists, {} mood sections",
        releases.len(),
        charts.artists.len(),
        moods.len()
    );

    let needs = |r: Result<(), ApiError>| assert_eq!(r, Err(ApiError::SignInRequired));
    needs(yt.library_playlists().await.map(drop));
    needs(yt.liked_songs().await.map(drop));
    needs(yt.history().await.map(drop));
    needs(yt.rate(&TrackId(RATE_TRACK.into()), LikeStatus::Like).await);
}

/// An artist's "Show all"s as a visitor (Taylor Swift): the page, both discographies, the
/// albums by another sort order, and the songs playlist's first page. Five reads; counts
/// only.
#[tokio::test]
#[ignore = "live: signed out, no cookies"]
async fn live_artist_show_all() {
    use featherplay_core::model::ArtistId;

    let yt = YtMusic::guest().expect("a visitor client");
    let artist = yt
        .artist(&ArtistId("UCPC0L1d253x-KuMNwa05TpA".into()))
        .await
        .expect("artist");
    let albums = yt
        .artist_releases(artist.albums_all.as_ref().expect("albums go on"))
        .await
        .expect("albums");
    let singles = yt
        .artist_releases(artist.singles_all.as_ref().expect("singles go on"))
        .await
        .expect("singles");
    let sort = albums
        .sorts
        .iter()
        .find(|s| !s.selected)
        .expect("a sort order");
    let sorted = yt.artist_releases(&sort.target).await.expect("sorted");
    assert_eq!(sorted.items.len(), albums.items.len());
    let (songs, rest) = yt
        .playlist_first(artist.songs_all.as_ref().expect("songs go on"))
        .await
        .expect("songs");
    println!(
        "page: {} top songs, {} albums, {} singles; all: {} albums ({} chips, {} sorts), {} singles, {} albums by {:?}; songs: {:?} said, {} on the first page, more: {}; videos: {}",
        artist.top_songs.len(),
        artist.albums.len(),
        artist.singles.len(),
        albums.items.len(),
        albums.chips.len(),
        albums.sorts.len(),
        singles.items.len(),
        sorted.items.len(),
        sort.title,
        songs.summary.count,
        songs.tracks.len(),
        rest.is_some(),
        artist.videos_all.is_some(),
    );
}

fn first_mood_params(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Object(o) => o
            .get("musicNavigationButtonRenderer")
            .and_then(|b| b.pointer("/clickCommand/browseEndpoint/params"))
            .and_then(|p| p.as_str())
            .map(str::to_string)
            .or_else(|| o.values().find_map(first_mood_params)),
        serde_json::Value::Array(a) => a.iter().find_map(first_mood_params),
        _ => None,
    }
}

/// The mixes made for the account on Home ("RDTMAK…"), the first two, opened as the app
/// opens a playlist (the card and its play button ask for the same pages), timed: Home's
/// two requests, then each mix's pages. Reads only; counts, no titles or ids.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE"]
async fn live_mixes() {
    let yt = connect().await;
    let home = yt.home().await.expect("home");
    let mixes: Vec<_> = home
        .shelves
        .iter()
        .flat_map(|s| &s.items)
        .filter_map(|item| match item {
            featherplay_ytm::HomeItem::Playlist(p) if p.id.0.contains("RDTMAK") => Some(&p.id),
            _ => None,
        })
        .take(2)
        .collect();
    assert!(!mixes.is_empty(), "no mix on Home");
    for id in mixes {
        let t = std::time::Instant::now();
        let mix = yt.playlist(id).await.expect("the mix");
        let ids: std::collections::HashSet<_> = mix.tracks.iter().map(|t| &t.id).collect();
        println!(
            "TIMING mix: {} songs ({} different) from {} pages in {} ms",
            mix.tracks.len(),
            ids.len(),
            mix.pages,
            t.elapsed().as_millis()
        );
        assert!(!mix.tracks.is_empty());
        assert_eq!(ids.len(), mix.tracks.len(), "a song listed twice");
    }
}

/// The "Remove from history" tokens of the history's plays of `video`, newest first.
fn removal_tokens(history: &serde_json::Value, video: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![history];
    while let Some(v) = stack.pop() {
        if let Some(row) = v.get("musicResponsiveListItemRenderer") {
            let id = row
                .pointer("/playlistItemData/videoId")
                .and_then(|i| i.as_str());
            let items = row
                .pointer("/menu/menuRenderer/items")
                .and_then(|i| i.as_array());
            if id == Some(video) {
                found.extend(items.into_iter().flatten().filter_map(|item| {
                    let s = item.get("menuServiceItemRenderer")?;
                    let token = s.pointer("/serviceEndpoint/feedbackEndpoint/feedbackToken")?;
                    let icon = s.pointer("/icon/iconType").and_then(|i| i.as_str());
                    let text = s.pointer("/text/runs/0/text").and_then(|t| t.as_str());
                    let removes = icon == Some("REMOVE_FROM_HISTORY")
                        || text.is_some_and(|t| t.contains("from history"));
                    removes.then(|| token.as_str().map(String::from))?
                }));
            }
            continue;
        }
        match v {
            serde_json::Value::Array(a) => stack.extend(a.iter().rev()),
            serde_json::Value::Object(o) => stack.extend(o.values().rev()),
            _ => {}
        }
    }
    found
}

/// After a play reported by the app (`FEATHERPLAY_LIVE_PLAYED`, its video id): the history
/// has it, its newest play is taken off again, and the history no longer has that play.
/// Three reads and one removal; counts only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE and FEATHERPLAY_LIVE_PLAYED"]
async fn live_played_song_is_in_the_history_then_removed() {
    let video = std::env::var("FEATHERPLAY_LIVE_PLAYED").expect("FEATHERPLAY_LIVE_PLAYED");
    let yt = connect().await;
    let read = || async {
        let raw = yt
            .browse_raw("FEmusic_history", None, None)
            .await
            .expect("history");
        serde_json::from_str::<serde_json::Value>(&raw).expect("history JSON")
    };
    let before = removal_tokens(&read().await, &video);
    println!("plays of the song in the history: {}", before.len());
    let token = before.first().expect("the play is in the history");
    yt.remove_from_history(token).await.expect("removed");
    let after = removal_tokens(&read().await, &video);
    println!("after the removal: {}", after.len());
    assert_eq!(after.len() + 1, before.len());
}

/// Records the library's Songs and the subscriptions (`FEmusic_liked_videos`,
/// `FEmusic_library_corpus_artists`), their first pages, into `FEATHERPLAY_RECORD_DIR`
/// (three reads: the account menu, for what to scrub, and the two pages). The account's
/// name, handle and photo are replaced with placeholders before anything is written, and
/// the test fails if any is left. Prints sizes and counts only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; records into FEATHERPLAY_RECORD_DIR, skips without it"]
async fn live_record_library_lists() {
    let Some(dir) = record_dir("live_record_library_lists") else {
        return;
    };
    let yt = connect().await;
    let me = yt.account_info().await.expect("account info");
    let mine: Vec<String> = [Some(me.name), me.handle, me.photo]
        .into_iter()
        .flatten()
        .filter(|s| s.len() > 2)
        .collect();
    let pages = [
        ("library_songs", "FEmusic_liked_videos"),
        ("library_subscriptions", "FEmusic_library_corpus_artists"),
    ];
    for (name, id) in pages {
        let mut raw = yt.browse_raw(id, None, None).await.expect(name);
        for (i, s) in mine.iter().enumerate() {
            raw = raw.replace(s.as_str(), &format!("Scrubbed {i}"));
        }
        assert!(mine.iter().all(|s| !raw.contains(s.as_str())));
        std::fs::write(dir.join(format!("{name}.raw.json")), &raw).expect("write");
        println!("{name}: {} bytes", raw.len());
    }
    let songs = yt.library_songs().await.expect("library songs");
    let artists = yt.library_subscriptions().await.expect("subscriptions");
    println!(
        "parsed: {} songs ({} with tokens), {} subscriptions",
        songs.len(),
        songs.iter().filter(|t| t.library.is_some()).count(),
        artists.len()
    );
}

/// Album, playlist and artist the library writes test touches: Homework, a public playlist
/// of someone else's (the `playlist` fixture's), and Daft Punk.
const SAVE_PLAYLIST: &str = "PLoQ2yyK6btZ8tlpaz4E2owmMT9yOUNM1q";

/// Save to library, Subscribe and their reverts, each once, on the secondary account: a
/// song on Homework that isn't saved, saved then removed, Homework saved then removed, a public playlist saved then
/// removed, Daft Punk subscribed then unsubscribed. Eight writes, each revert sent even when
/// its write failed, and a read after each pair to check it's back (with the subscriptions
/// read while subscribed, and recorded with `FEATHERPLAY_RECORD_DIR`). Anything already
/// saved or subscribed is left alone. Prints outcomes only.
#[tokio::test]
#[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; saves and subscribes, then reverts each once"]
async fn live_library_writes_then_revert() {
    let yt = connect().await;
    // Homework (the `album` fixture's).
    let album_id = featherplay_core::model::AlbumId("MPREb_dMHztPsrDgN".into());
    let album = yt.album(&album_id).await.expect("album");
    // The album's first song that isn't saved (Daftendirekt, the rating test's, is).
    let target = album
        .tracks
        .iter()
        .find(|t| t.library.as_ref().is_some_and(|l| !l.saved))
        .map(|t| t.id.clone())
        .expect("a song on the album that isn't saved");
    let song = |a: &featherplay_ytm::Album| {
        a.tracks
            .iter()
            .find(|t| t.id == target)
            .and_then(|t| t.library.clone())
            .expect("the song's library tokens")
    };

    // The song.
    let before = song(&album);
    println!("song: {}", target.0);
    let saved = yt.song_library(&before.add).await;
    let removed = yt.song_library(&before.remove).await;
    println!("song: save {saved:?}, remove {removed:?}");
    let after = song(&yt.album(&album_id).await.expect("album"));
    println!("song: saved after the revert: {}", after.saved);

    // The album, by its audio playlist.
    assert_eq!(
        album.saved,
        Some(false),
        "Homework is saved already; leaving it alone"
    );
    let list = album.playlist.clone().expect("the album's audio playlist");
    let saved = yt.save_playlist_to_library(&list).await;
    let removed = yt.remove_playlist_from_library(&list).await;
    println!("album: save {saved:?}, remove {removed:?}");
    let after = yt.album(&album_id).await.expect("album").saved;
    println!("album: saved after the revert: {after:?}");

    // Someone else's playlist.
    let id = featherplay_core::model::PlaylistId(SAVE_PLAYLIST.into());
    let (p, _) = yt.playlist_first(&id).await.expect("playlist");
    assert_eq!(
        p.saved,
        Some(false),
        "the playlist is saved already; leaving it alone"
    );
    let saved = yt.save_playlist_to_library(&id).await;
    let removed = yt.remove_playlist_from_library(&id).await;
    println!("playlist: save {saved:?}, remove {removed:?}");
    let (p, _) = yt.playlist_first(&id).await.expect("playlist");
    println!("playlist: saved after the revert: {:?}", p.saved);

    // The artist.
    let artist_id = album.summary.artists[0]
        .id
        .clone()
        .expect("the album's artist");
    let artist = yt.artist(&artist_id).await.expect("artist");
    assert!(!artist.subscribed, "subscribed already; leaving it alone");
    let channel = artist.subscribe_to().clone();
    let on = yt.subscribe(&channel, true).await;
    // While subscribed, the subscriptions list (one read), recorded with
    // `FEATHERPLAY_RECORD_DIR`: the account follows nothing else.
    let listed = yt.library_subscriptions().await.map(|a| a.len());
    println!("artist: subscriptions while subscribed: {listed:?}");
    if let Some(dir) = std::env::var_os("FEATHERPLAY_RECORD_DIR") {
        let raw = yt
            .browse_raw("FEmusic_library_corpus_artists", None, None)
            .await;
        let raw = raw.expect("subscriptions page");
        let path = std::path::Path::new(&dir).join("library_subscriptions_one.raw.json");
        std::fs::write(path, &raw).expect("write");
    }
    let off = yt.subscribe(&channel, false).await;
    println!("artist: subscribe {on:?}, unsubscribe {off:?}");
    let after = yt.artist(&artist_id).await.expect("artist").subscribed;
    println!("artist: subscribed after the revert: {after}");
}
