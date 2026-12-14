//! What the pages say about the account's library, from the recorded fixtures: each song
//! row's library tokens, an album's and a playlist's saved state, an album's audio playlist,
//! and an artist's subscription.

use featherplay_core::model::{AlbumId, ArtistId, PlaylistId, Track};
use featherplay_ytm::convert;
use proptest::prelude::*;
use serde_json::Value;

use crate::convert::fixture;

/// How many of `tracks` carry tokens, and how many of those are saved.
fn tokens(tracks: &[Track]) -> (usize, usize) {
    let with: Vec<_> = tracks.iter().filter_map(|t| t.library.as_ref()).collect();
    let saved = with.iter().filter(|l| l.saved).count();
    assert!(
        with.iter()
            .all(|l| !l.add.is_empty() && !l.remove.is_empty() && l.add != l.remove),
        "a toggle with a missing or doubled token"
    );
    (with.len(), saved)
}

#[test]
fn song_rows_carry_their_library_tokens_wherever_they_are_read() {
    let album = convert::album(&fixture("album"), &AlbumId("MPREb_x".into())).expect("album");
    assert_eq!(tokens(&album.tracks).0, album.tracks.len());
    let liked = convert::playlist_tracks(&[fixture("liked_songs")]).expect("liked");
    assert_eq!(tokens(&liked), (15, 10));
    let radio = convert::radio(&fixture("radio")).expect("radio");
    assert_eq!(tokens(&radio).1, 1);
    let search = convert::search_songs(&fixture("search_songs")).expect("search");
    assert_eq!(tokens(&search), (20, 0));
    // The history's rows have the older books glyph: not saved, with both tokens.
    let history = convert::history(&fixture("history")).expect("history");
    let days: Vec<Track> = history.into_iter().flat_map(|d| d.tracks).collect();
    assert_eq!(tokens(&days), (29, 0));
    let artist = convert::artist(&fixture("artist")).expect("artist");
    assert_eq!(tokens(&artist.top_songs).0, artist.top_songs.len());
}

#[test]
fn a_saved_rows_click_sends_the_removal() {
    let liked = convert::playlist_tracks(&[fixture("liked_songs")]).expect("liked");
    let saved = liked
        .iter()
        .find_map(|t| t.library.as_deref().filter(|l| l.saved))
        .expect("a saved row");
    assert_eq!(saved.token(), saved.remove);
    let not = liked
        .iter()
        .find_map(|t| t.library.as_deref().filter(|l| !l.saved))
        .expect("a row not saved");
    assert_eq!(not.token(), not.add);
}

#[test]
fn an_album_says_whether_its_saved_and_its_audio_playlist() {
    let raw = fixture("album");
    let album = convert::album(&raw, &AlbumId("MPREb_x".into())).expect("album");
    assert_eq!(album.saved, Some(false));
    assert_eq!(
        album.playlist,
        Some(PlaylistId(
            "OLAK5uy_lAbfrCq-BVAU2Z2yAIjsEN0jwghzcAFSY".into()
        ))
    );
    // Saved, the toggle says so.
    let saved = convert::album(&toggle_header(&raw, true), &AlbumId("MPREb_x".into()));
    assert_eq!(saved.expect("album").saved, Some(true));
    // Without the toggle (signed out), the audio playlist still comes from Play.
    let bare = without_toggle(&raw);
    let album = convert::album(&bare, &AlbumId("MPREb_x".into())).expect("album");
    assert_eq!(album.saved, None);
    assert_eq!(
        album.playlist.map(|p| p.0),
        Some("OLAK5uy_lAbfrCq-BVAU2Z2yAIjsEN0jwghzcAFSY".into())
    );
}

#[test]
fn a_playlist_says_whether_its_saved_and_the_accounts_own_has_no_toggle() {
    let raw = fixture("playlist");
    let id = PlaylistId("PLoQ2yyK6btZ8tlpaz4E2owmMT9yOUNM1q".into());
    let (p, _) = convert::playlist_first(&raw, &id).expect("playlist");
    assert_eq!(p.saved, Some(false));
    assert_eq!(convert::playlist_saved(&raw), Some(false));
    assert_eq!(
        convert::playlist_saved(&toggle_header(&raw, true)),
        Some(true)
    );
    // Liked songs' header has no save toggle.
    assert_eq!(convert::playlist_saved(&fixture("liked_songs")), None);
}

#[test]
fn an_artist_says_whether_its_subscribed_and_to_which_channel() {
    let raw = fixture("artist");
    let artist = convert::artist(&raw).expect("artist");
    assert!(!artist.subscribed);
    assert_eq!(artist.subscribers.as_deref(), Some("7.2M subscribers"));
    assert_eq!(
        artist.subscribe_to(),
        &ArtistId("UC_kRDKYrUlrbtrSiyu5Tflg".into())
    );
    let mut v: Value = serde_json::from_str(&raw).expect("json");
    let button = v
        .pointer_mut(
            "/header/musicImmersiveHeaderRenderer/subscriptionButton/subscribeButtonRenderer",
        )
        .expect("subscribe button");
    button["subscribed"] = Value::Bool(true);
    let artist = convert::artist(&v.to_string()).expect("artist");
    assert!(artist.subscribed);
}

/// `raw` with every header save toggle set to `on`.
fn toggle_header(raw: &str, on: bool) -> String {
    let mut v: Value = serde_json::from_str(raw).expect("json");
    edit_toggles(&mut v, &mut |t| t["isToggled"] = Value::Bool(on));
    v.to_string()
}

/// `raw` with the header's save toggles taken out.
fn without_toggle(raw: &str) -> String {
    let mut v: Value = serde_json::from_str(raw).expect("json");
    strip_toggles(&mut v);
    v.to_string()
}

fn edit_toggles(v: &mut Value, f: &mut impl FnMut(&mut Value)) {
    match v {
        Value::Object(m) => {
            if let Some(t) = m.get_mut("toggleButtonRenderer")
                && t.pointer("/defaultServiceEndpoint/likeEndpoint").is_some()
            {
                f(t);
            }
            for x in m.values_mut() {
                edit_toggles(x, f);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| edit_toggles(x, f)),
        _ => {}
    }
}

fn strip_toggles(v: &mut Value) {
    match v {
        Value::Array(a) => {
            a.retain(|x| x.get("toggleButtonRenderer").is_none());
            a.iter_mut().for_each(strip_toggles);
        }
        Value::Object(m) => m.values_mut().for_each(strip_toggles),
        _ => {}
    }
}

/// A library songs row whose menu has one toggle item, `icon` by default.
fn row(icon: &str, on: Option<bool>, first: &str, second: &str) -> Value {
    let mut t = serde_json::json!({
        "defaultIcon": {"iconType": icon},
        "defaultServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": first}},
        "toggledServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": second}},
    });
    if let Some(on) = on {
        t["isToggled"] = Value::Bool(on);
    }
    serde_json::json!({"musicResponsiveListItemRenderer": {
        "flexColumns": [{"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Song"}]}}}],
        "playlistItemData": {"videoId": "abcdefghijk"},
        "menu": {"menuRenderer": {"items": [{"toggleMenuServiceItemRenderer": t}]}},
    }})
}

proptest! {
    /// A row's library item with any tokens and icon reads without a panic, and only the
    /// library's icons give a toggle, each with the tokens it was given.
    #[test]
    fn any_library_item_reads_to_its_own_tokens(
        icon in prop_oneof![
            Just("BOOKMARK_BORDER".to_string()), Just("LIBRARY_ADD".to_string()),
            Just("LIBRARY_SAVED".to_string()), Just("LIBRARY_REMOVE".to_string()),
            Just("KEEP".to_string()), "[A-Z_]{0,16}",
        ],
        on in proptest::option::of(any::<bool>()),
        first in "\\PC{0,40}",
        second in "\\PC{0,40}",
    ) {
        let page = serde_json::json!({"contents": {"singleColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicShelfRenderer": {"contents": [row(&icon, on, &first, &second)]}}]}}}}]}}});
        let songs = convert::library_songs(&[page.to_string()]).expect("a page");
        let library = songs.first().and_then(|t| t.library.as_deref());
        let known = ["BOOKMARK_BORDER", "LIBRARY_ADD", "LIBRARY_SAVED", "LIBRARY_REMOVE"];
        if !known.contains(&icon.as_str()) || first.is_empty() || second.is_empty() {
            prop_assert!(library.is_none());
        } else {
            let l = library.expect("a toggle");
            let flipped = icon.starts_with("LIBRARY_S") || icon == "LIBRARY_REMOVE";
            prop_assert_eq!(l.saved, flipped || (!flipped && on == Some(true)));
            let (add, remove) = if flipped { (&second, &first) } else { (&first, &second) };
            prop_assert_eq!(&l.add, add);
            prop_assert_eq!(&l.remove, remove);
        }
    }
}

#[test]
fn the_library_songs_list_reads_each_song_with_its_tokens() {
    let songs = convert::library_songs(&[fixture("library_songs")]).expect("songs");
    // "Shuffle all" plays nothing and is left out.
    assert_eq!(songs.len(), 6);
    assert_eq!(songs[0].title, "Daftendirekt");
    assert!(
        songs
            .iter()
            .all(|t| t.library.as_ref().is_some_and(|l| l.saved))
    );
}

#[test]
fn no_subscriptions_is_an_empty_list_and_a_subscription_reads_as_an_artist() {
    let empty = fixture("library_subscriptions");
    assert_eq!(
        convert::library_subscriptions(std::slice::from_ref(&empty)),
        Ok(Vec::new())
    );
    // The list's rows as the library's artists have them (a subscription wasn't listed live
    // yet when this was recorded): the artist page each opens, its name and photo.
    let mut v: Value = serde_json::from_str(&empty).expect("json");
    let section = v
        .pointer_mut("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .expect("the section");
    *section = serde_json::json!([{"musicShelfRenderer": {"contents": [
        {"musicResponsiveListItemRenderer": {
            "navigationEndpoint": {"browseEndpoint": {"browseId": "UCRr1xG_2WIDs18a6cIiCxeA"}},
            "flexColumns": [{"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Daft Punk"}]}}}],
            "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://example.invalid/a.jpg", "width": 60, "height": 60}]}}},
        }},
        {"musicResponsiveListItemRenderer": {"flexColumns": []}},
    ]}}]);
    let artists = convert::library_subscriptions(&[v.to_string()]).expect("subscriptions");
    assert_eq!(artists.len(), 1);
    assert_eq!(artists[0].id, ArtistId("UCRr1xG_2WIDs18a6cIiCxeA".into()));
    assert_eq!(artists[0].name, "Daft Punk");
    assert!(artists[0].thumbnail.is_some());
}
