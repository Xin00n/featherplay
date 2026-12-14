//! Play next from the song menu opened on an Up next row (a right-click), on the offscreen
//! platform with fixture data: the row moves to the top rather than the song going in
//! again, with the toast Play next gives elsewhere; and if the list moved while the menu was
//! open (the song ended), the row that still shows the song moves. The menu's other actions
//! find an Up next song no page showed.

use std::time::Duration;

use featherplay::controller::{Action, PlayerState, QueueAction, QueueInfo};
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, QueueData, SongMenu, Toast};
use featherplay::{queue_panel, song_menu};
use featherplay_core::model::{ArtistRef, LikeStatus, Track, TrackId, VideoType};
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalPosition, Model};

use crate::support::{away, click_with, label, point};

fn track(i: usize) -> Track {
    Track {
        id: TrackId(format!("song-{i}")),
        title: format!("Song {i}"),
        artists: vec![ArtistRef {
            id: None,
            name: "Artist".into(),
        }],
        album: None,
        duration: Some(Duration::from_secs(200)),
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        counterpart: None,
        library: None,
    }
}

/// `songs[0]` playing, the rest next, autoplay's from the third on.
fn play(scene: &Scene, songs: &[usize]) {
    let state = PlayerState {
        current: Some(track(songs[0])),
        upcoming: songs[1..]
            .iter()
            .map(|&i| track(i))
            .collect::<Vec<_>>()
            .into(),
        playing: false,
        audible: false,
        loading: false,
        position: Duration::ZERO,
        shuffle: false,
        repeat: Default::default(),
        radio: true,
        volume: 0.5,
        queue: QueueInfo {
            autoplay_at: Some(2),
            ..QueueInfo::default()
        },
        speed: 1.0,
        crossfade: None,
    };
    queue_panel::update(&scene.ctx, &state);
    scene.settle();
}

fn upcoming(scene: &Scene) -> Vec<String> {
    let rows = scene.ui.global::<QueueData>().get_upcoming();
    rows.iter().map(|r| r.id.to_string()).collect()
}

/// Right-clicks the Up next row of `song`, then moves the pointer off it (its own Play next
/// button hides) and picks the menu's Play next.
fn open_menu(scene: &Scene, song: usize) {
    let w = scene.ui.window();
    let name = format!("Song {song}, Artist");
    let row = label::rect(&label::find(w, &name).unwrap_or_else(|| panic!("no row {name:?}")));
    let at = LogicalPosition::new(row.min_x() + 80.0, row.center().y);
    click_with(w, at, PointerEventButton::Right);
    scene.settle();
    assert!(
        scene.ui.global::<SongMenu>().get_open(),
        "no menu on {name:?}"
    );
    point(w, away(scene));
    scene.settle();
}

fn moved_rows(scene: &Scene) -> Vec<usize> {
    scene
        .take_actions()
        .into_iter()
        .map(|a| match a {
            Action::Queue(QueueAction::PlayNextUpcoming(k)) => k,
            Action::PlayNext(t) => panic!("{} went in again", t.id.0),
            _ => usize::MAX,
        })
        .filter(|&k| k != usize::MAX)
        .collect()
}

#[test]
fn play_next_on_an_up_next_row_moves_it_once() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.ui.show().expect("show");
    scene.ui.global::<Frame>().set_queue_open(true);
    play(&scene, &[0, 1, 2, 3, 4, 5]);
    scene.take_actions();

    assert!(song_menu::find("song-4").is_none());
    open_menu(&scene, 4);
    assert_eq!(scene.ui.global::<SongMenu>().get_queue_index(), 3);
    assert!(
        song_menu::find("song-4").is_some(),
        "Add to queue would find nothing"
    );
    label::click(scene.ui.window(), "Play next");
    scene.settle();
    assert_eq!(moved_rows(&scene), [3]);
    assert_eq!(
        upcoming(&scene),
        ["song-4", "song-1", "song-2", "song-3", "song-5"]
    );
    let toast = scene.ui.global::<Toast>();
    assert!(toast.get_open(), "no toast");
    assert_eq!(toast.get_text().as_str(), "Playing next: Song 4");

    // The menu opened on Song 5's row; then song 1 ended and the rows moved up one.
    play(&scene, &[0, 4, 1, 2, 3, 5]);
    open_menu(&scene, 5);
    assert_eq!(scene.ui.global::<SongMenu>().get_queue_index(), 4);
    play(&scene, &[4, 1, 2, 3, 5]);
    label::click(scene.ui.window(), "Play next");
    scene.settle();
    assert_eq!(moved_rows(&scene), [3], "the row that shows song 5 now");
    assert_eq!(upcoming(&scene), ["song-5", "song-1", "song-2", "song-3"]);
}
