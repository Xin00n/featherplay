//! Search's Videos chip, after Songs: uploads that aren't catalog songs, as a song list.
//! Fixture data on the offscreen platform (no window is shown, no request goes out).

use featherplay::snapshot::Scene;
use featherplay::ui::SearchData;
use slint::{ComponentHandle, Model};

use crate::support::label;

/// One test: the platform can be installed once per process.
#[test]
fn the_videos_chip_lists_uploads_as_songs() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("search").expect("search");
    scene.settle();
    let data = scene.ui.global::<SearchData>();
    assert_eq!(data.get_filter(), 0, "Songs first");

    label::click(scene.ui.window(), "Videos");
    scene.settle();
    assert_eq!(data.get_filter(), 1, "Videos is the second chip");
    let songs = data.get_songs();
    assert_eq!(songs.row_count(), 7, "the recorded Videos search");
    let upload = songs.row_data(1).expect("row");
    assert_eq!(upload.id, "lNQ0pQpNfLs");
    assert_eq!(upload.artist, "Taspell");
    assert_eq!(data.get_cards().row_count(), 0);

    // The chips after it moved one along: Artists is the fourth, as cards.
    data.invoke_set_filter(3);
    scene.settle();
    assert_eq!(data.get_filter(), 3);
    assert!(data.get_cards().row_count() > 0, "Artists shows cards");
    assert_eq!(data.get_songs().row_count(), 0);
}
