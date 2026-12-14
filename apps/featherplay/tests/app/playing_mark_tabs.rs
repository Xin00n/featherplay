//! The playing mark's clock steps for Up next's current row only while Up next is the tab
//! shown: on Now playing's side card, not with the card closed or on Related or Lyrics, but
//! again with the full lyrics view taking the Lyrics tab's place; in the frame's panel, not on
//! its Related or Lyrics tab. On Home it steps for the Shortcuts tile of the page the song
//! plays from, and not for a page with no tile there. On History it steps only with the
//! song's row on screen. The song plays with sound, the clock frozen; no window is shown.

use crate::support::{idle, long_lyrics, scene_at};
use featherplay::controller::PlayingFrom;
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, HistoryData, HomeData, LyricsData, Mark, NowPlayingData};
use featherplay_controller::place::Place;
use featherplay_core::model::{AlbumId, PlaylistId};
use slint::{ComponentHandle, LogicalPosition, Model};

/// The mark's steps over half a second of frames.
fn steps(scene: &Scene) -> i32 {
    let mark = scene.ui.global::<Mark>();
    let before = mark.get_frame();
    idle(scene, 125);
    mark.get_frame() - before
}

fn tab(scene: &Scene, i: i32) {
    let np = scene.ui.global::<NowPlayingData>();
    np.set_tab(i);
    np.invoke_tab_selected(i);
    idle(scene, 200);
}

/// One test: the platform can be installed once per process.
#[test]
fn the_clock_steps_only_with_up_next_shown() {
    long_lyrics();
    let scene = scene_at(1280, 800, 1.0, "now-playing", true);
    let frame = scene.ui.global::<Frame>();
    frame.set_queue_open(false);
    idle(&scene, 200);
    assert!(steps(&scene) >= 10, "Now playing's Up next doesn't step");

    frame.set_side_open(false);
    idle(&scene, 200);
    assert_eq!(steps(&scene), 0, "stepped with Now playing's card closed");
    frame.set_side_open(true);
    idle(&scene, 200);

    tab(&scene, 1);
    assert_eq!(steps(&scene), 0, "stepped on the Related tab");
    tab(&scene, 2);
    assert_eq!(steps(&scene), 0, "stepped on the Lyrics tab");
    // The full view shows the lyrics: Up next takes the Lyrics tab's place.
    let lyrics = scene.ui.global::<LyricsData>();
    lyrics.invoke_toggle_view();
    idle(&scene, 400);
    assert!(lyrics.get_shown(), "the full view didn't open");
    assert!(
        steps(&scene) >= 10,
        "Up next in the Lyrics tab's place doesn't step"
    );
    lyrics.invoke_toggle_view();
    idle(&scene, 400);

    // The frame's panel, beside a page with no song row marked.
    scene.open("settings").expect("settings");
    frame.set_queue_open(true);
    idle(&scene, 400);
    assert_eq!(steps(&scene), 0, "stepped on the panel's Lyrics tab");
    tab(&scene, 0);
    assert!(steps(&scene) >= 10, "the panel's Up next doesn't step");
}

#[test]
fn home_steps_only_for_the_tile_of_where_the_song_plays_from() {
    let scene = scene_at(1280, 800, 1.0, "home", true);
    scene.ui.global::<Frame>().set_queue_open(false);
    idle(&scene, 200);
    let from = |label: &str, page: Place| {
        scene
            .play_from(PlayingFrom::on_page(label, page))
            .expect("player");
        idle(&scene, 200);
    };
    // An album with no Shortcuts tile: nothing on Home shows the mark.
    from("Homework", Place::Album(AlbumId("MPREb_hw".into())));
    assert!(!scene.ui.global::<HomeData>().get_playing_tile());
    assert_eq!(steps(&scene), 0, "stepped with no tile for the song's page");
    // Liked songs, the first tile: its art wears the mark.
    from("Liked songs", Place::Playlist(PlaylistId("LM".into())));
    assert!(scene.ui.global::<HomeData>().get_playing_tile());
    assert!(steps(&scene) >= 10, "the tile's mark doesn't step");
}

#[test]
fn history_steps_only_with_the_songs_row_on_screen() {
    let scene = scene_at(1280, 800, 1.0, "history", true);
    scene.ui.global::<Frame>().set_queue_open(false);
    idle(&scene, 200);
    let mark = scene.ui.global::<Mark>();
    // The radio's song isn't in the history: no row there wears the mark.
    assert!(!mark.get_rows());
    assert_eq!(steps(&scene), 0, "stepped with the song not in the history");

    // Its first row the playing song, under Today's heading.
    let tracks = scene.ui.global::<HistoryData>().get_tracks();
    let mut row = tracks.row_data(0).expect("row");
    row.playing = true;
    tracks.set_row_data(0, row);
    featherplay::prepare::marks(&scene.ctx);
    assert!(steps(&scene) >= 10, "the playing row's mark doesn't step");

    // Scrolled down past it: the clock rests.
    let w = scene.ui.window();
    offscreen::wheel(w, LogicalPosition::new(700.0, 500.0), -8.0);
    idle(&scene, 100);
    assert!(!mark.get_rows(), "the row scrolled off counts as shown");
    assert_eq!(steps(&scene), 0, "stepped with the row scrolled off");
}
