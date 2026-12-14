//! The Library's on-disk cache: the last good list of each tab, per identity.

use std::fs;

use featherplay_core::model::{LikeStatus, Track, TrackId, VideoType};
use featherplay_store::{LibraryCache, LibraryList};

use crate::home::TestHome;

impl TestHome {
    fn cache(&self) -> LibraryCache {
        LibraryCache::new(&self.paths())
    }
}

fn track(id: &str) -> Track {
    Track {
        id: TrackId(id.into()),
        title: format!("Title {id}"),
        artists: Vec::new(),
        album: None,
        duration: None,
        video_type: VideoType::Song,
        thumbnail: Some(format!("https://example.invalid/{id}.jpg")),
        like: LikeStatus::Like,
        counterpart: None,
        library: None,
    }
}

#[test]
fn each_identity_keeps_its_own_lists() {
    let home = TestHome::new("library-identities");
    let cache = home.cache();
    let own = vec![track("own")];
    let brand = vec![track("brand")];
    cache.save("", LibraryList::Liked, &own).expect("save own");
    cache
        .save("0/100000000000000000002", LibraryList::Liked, &brand)
        .expect("save brand");

    let read = |identity: &str| cache.load::<Vec<Track>>(identity, LibraryList::Liked);
    assert_eq!(read(""), Some(own));
    assert_eq!(read("0/100000000000000000002"), Some(brand));
    // An identity that never saved anything has nothing, and so has another list.
    assert_eq!(read("1"), None);
    assert_eq!(cache.load::<Vec<Track>>("", LibraryList::Albums), None);
}

#[test]
fn clearing_forgets_every_identity() {
    let home = TestHome::new("library-clear");
    let cache = home.cache();
    cache
        .save("", LibraryList::Playlists, &vec![track("a")])
        .expect("save");
    cache
        .save("2", LibraryList::Artists, &vec![track("b")])
        .expect("save");
    cache.clear().expect("clear");
    assert_eq!(cache.load::<Vec<Track>>("", LibraryList::Playlists), None);
    assert_eq!(cache.load::<Vec<Track>>("2", LibraryList::Artists), None);
    // Clearing an empty cache is fine too.
    cache.clear().expect("clear again");
}

#[test]
fn a_damaged_file_reads_as_nothing() {
    let home = TestHome::new("library-damaged");
    let cache = home.cache();
    cache
        .save("", LibraryList::Liked, &vec![track("a")])
        .expect("save");
    let file = fs::read_dir(home.0.join("cache/library"))
        .expect("library dir")
        .flatten()
        .flat_map(|d| fs::read_dir(d.path()).expect("identity dir").flatten())
        .map(|f| f.path())
        .next()
        .expect("a cache file");
    fs::write(&file, b"{ not json").expect("damage");
    assert_eq!(cache.load::<Vec<Track>>("", LibraryList::Liked), None);
}

#[test]
fn forgetting_a_list_drops_it_for_every_identity_and_keeps_the_others() {
    let home = TestHome::new("library-forget-list");
    let cache = home.cache();
    for identity in ["", "2"] {
        cache
            .save(identity, LibraryList::Home, &vec![track("feed")])
            .expect("save home");
    }
    cache
        .save("", LibraryList::Liked, &vec![track("a")])
        .expect("save liked");
    cache.forget(LibraryList::Home).expect("forget");
    assert_eq!(cache.load::<Vec<Track>>("", LibraryList::Home), None);
    assert_eq!(cache.load::<Vec<Track>>("2", LibraryList::Home), None);
    assert_eq!(
        cache.load::<Vec<Track>>("", LibraryList::Liked),
        Some(vec![track("a")])
    );
    // Nothing left to forget is fine too, and so is a cache never made.
    cache.forget(LibraryList::Home).expect("forget again");
    cache.clear().expect("clear");
    cache
        .forget(LibraryList::Home)
        .expect("forget with no cache");
}

/// A song's library tokens go in its cached row and come back with it (the song menu offers
/// Save to library from a list shown from the cache), shared by the track's copies; a file
/// from before the tokens loads too.
#[test]
fn library_tokens_are_kept_and_older_files_load() {
    let home = TestHome::new("library-tokens");
    let cache = home.cache();
    let tokens = std::sync::Arc::new(featherplay_core::model::LibraryToggle {
        saved: false,
        add: "add-token".into(),
        remove: "remove-token".into(),
    });
    let with = Track {
        library: Some(tokens.clone()),
        ..track("t")
    };
    let copy = with.clone();
    assert!(std::sync::Arc::ptr_eq(
        copy.library.as_ref().expect("tokens"),
        &tokens
    ));
    cache
        .save("", LibraryList::Songs, &vec![with.clone(), track("u")])
        .expect("save");
    let read = cache
        .load::<Vec<Track>>("", LibraryList::Songs)
        .expect("load");
    assert_eq!(read, [with, track("u")]);

    let old = r#"[{"id":"v","title":"Old","artists":[],"album":null,"duration":null,
        "video_type":"Song","thumbnail":null,"like":"Like"}]"#;
    let file = home
        .paths()
        .cache
        .join("library")
        .join("own")
        .join("songs.json");
    fs::write(&file, old).expect("old file");
    let read = cache
        .load::<Vec<Track>>("", LibraryList::Songs)
        .expect("old file loads");
    assert_eq!(read[0].library, None);
}

#[test]
fn artists_show_the_older_list_until_the_subscriptions_are_saved() {
    let home = TestHome::new("library-artists-before");
    let cache = home.cache();
    // What 0.9.0 kept: the artists of the library's songs.
    let dir = home.0.join("cache/library/own");
    fs::create_dir_all(&dir).expect("dir");
    let older = vec![track("older")];
    fs::write(
        dir.join("artists.json"),
        serde_json::to_vec(&older).expect("json"),
    )
    .expect("write");
    let read = || cache.load::<Vec<Track>>("", LibraryList::Artists);
    assert_eq!(read(), Some(older), "the upgrade emptied the list");
    // The first fetch saves the subscriptions: they're what shows from then on.
    let subscriptions = vec![track("subscribed")];
    cache
        .save("", LibraryList::Artists, &subscriptions)
        .expect("save");
    assert_eq!(read(), Some(subscriptions));
    // Forgetting the list forgets the older one too, so it doesn't come back.
    cache.forget(LibraryList::Artists).expect("forget");
    assert_eq!(read(), None);
}
