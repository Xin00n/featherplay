//! Save to library, Subscribe and Copy link, on the offscreen platform with fixture data
//! (the fixtures take every write; nothing goes out). The album's bookmark switches at once
//! and back when the write fails; the song menu offers Save to library only for a song whose
//! row gave its tokens; Copy link puts each kind's own link on the clipboard; Unsubscribe's
//! toast has Undo, which subscribes again.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{
    AlbumData, ArtistData, CardItem, ItemKind, ItemMenu, SongMenu, Toast, ToastTone,
};
use featherplay_controller::catalog::Source;
use featherplay_core::model::{LikeStatus, Track, TrackId, VideoType};
use slint::{ComponentHandle, Model};

use crate::support::label;

const WIDTH: u32 = 1568;
const HEIGHT: u32 = 900;

const MUSIC: &str = "https://music.youtube.com/";

/// One test: the platform can be installed once per process.
#[test]
fn saves_subscriptions_and_links() {
    let scene = Scene::new(WIDTH, HEIGHT, true, false).expect("scene");
    let ui = &scene.ui;
    let toast = ui.global::<Toast>();
    let fixtures = scene.ctx.catalog.fixtures().expect("fixtures");

    // The album: the bookmark saves it, at once, and the toast names it.
    scene.open("album").expect("album");
    scene.settle();
    let album = ui.global::<AlbumData>();
    assert!(!album.get_saved());
    label::click(&scene, "Save to library");
    assert!(album.get_saved(), "the bookmark waited for the write");
    scene.settle();
    assert_eq!(
        toast.get_text(),
        "Saved \u{201C}Homework\u{201D} to your library"
    );
    assert!(label::shows(&scene, "Remove from library"));

    // The service can't be reached: it switches, then back, and an error says why.
    scene.ctx.catalog.set(Source::Unreachable);
    label::click(&scene, "Remove from library");
    assert!(!album.get_saved(), "the bookmark waited for the write");
    scene.settle();
    assert!(album.get_saved(), "the failed removal stayed");
    assert_eq!(toast.get_tone(), ToastTone::Error);
    assert_eq!(
        toast.get_text(),
        "Couldn't remove \u{201C}Homework\u{201D}. Check the connection, then try again."
    );
    scene.ctx.catalog.set(Source::Fixtures(fixtures));

    // Copy link on the album's ⋯: its audio playlist, as the service's own Share gives it.
    label::click(&scene, "More");
    label::click(&scene, "Copy link");
    assert_eq!(
        offscreen::clipboard().as_deref(),
        Some(format!("{MUSIC}playlist?list=OLAK5uy_lAbfrCq-BVAU2Z2yAIjsEN0jwghzcAFSY").as_str())
    );
    assert_eq!(toast.get_text(), "Link copied");

    // The song menu: Save to library for a song with tokens, and its link.
    let menu = ui.global::<SongMenu>();
    let row = album.get_tracks().row_data(2).expect("a third track");
    menu.invoke_show(row.clone(), 600.0, 300.0, 300.0);
    assert_eq!(menu.get_library(), 1);
    assert!(label::shows(&scene, "Save to library"));
    label::click(&scene, "Copy link");
    assert!(!menu.get_open());
    assert_eq!(
        offscreen::clipboard(),
        Some(format!("{MUSIC}watch?v={}", row.id))
    );
    // A song whose row gave none: Save to library is hidden, Copy link stays.
    let tokenless = Track {
        id: TrackId("tokenless00".into()),
        title: "No tokens".into(),
        artists: Vec::new(),
        album: None,
        duration: None,
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        counterpart: None,
        library: None,
    };
    featherplay::song_menu::remember(std::slice::from_ref(&tokenless));
    let bare = featherplay::ui_bridge::to_rows(&[tokenless]);
    menu.invoke_show(bare[0].clone(), 600.0, 300.0, 300.0);
    // (The page's bookmark behind it says Remove from library: the album is saved.)
    assert_eq!(menu.get_library(), 0);
    assert!(!label::shows(&scene, "Save to library"));
    assert!(label::shows(&scene, "Copy link"));
    menu.invoke_close();

    // A card's menu: an artist links to its channel, a playlist to its list.
    let items = ui.global::<ItemMenu>();
    for (kind, id, want) in [
        (
            ItemKind::Artist,
            "UCRr1xG_2WIDs18a6cIiCxeA",
            "channel/UCRr1xG_2WIDs18a6cIiCxeA",
        ),
        (
            ItemKind::Playlist,
            "VLPLabcdefghijklmnop",
            "playlist?list=PLabcdefghijklmnop",
        ),
    ] {
        let item = CardItem {
            id: id.into(),
            kind,
            title: "Card".into(),
            ..Default::default()
        };
        items.invoke_show(item, false, 600.0, 300.0, 300.0);
        label::click(&scene, "Copy link");
        assert_eq!(
            offscreen::clipboard(),
            Some(format!("{MUSIC}{want}")),
            "{kind:?}"
        );
    }

    // The artist: Subscribe, then Unsubscribe without asking, and Undo subscribes again.
    scene.open("artist").expect("artist");
    scene.settle();
    let artist = ui.global::<ArtistData>();
    assert!(!artist.get_subscribed());
    toast.set_text("".into());
    label::click(&scene, "Subscribe");
    assert!(artist.get_subscribed());
    scene.settle();
    assert_eq!(toast.get_text(), "", "Subscribe has no toast");
    label::click(&scene, "Subscribed");
    assert!(!artist.get_subscribed());
    scene.settle();
    assert_eq!(toast.get_text(), "Unsubscribed from Daft Punk");
    assert_eq!(toast.get_action(), "Undo");
    toast.invoke_action_clicked();
    assert!(artist.get_subscribed(), "Undo didn't subscribe again");
    scene.settle();
    assert!(artist.get_subscribed());
}
