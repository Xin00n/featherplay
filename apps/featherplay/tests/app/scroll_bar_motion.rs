//! The lists' scroll bars move as the app's own motion does, on the offscreen platform with
//! fixture data (no window is shown): in a snapshot (`Theme.still`) a hover that crosses a
//! playlist and its scroll bar starts no animation, so the bar can't be caught half grown.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{PlaylistData, TrackRow};
use slint::{ComponentHandle, LogicalPosition, Model};

use crate::support::{self, long_rows};

#[test]
fn hovering_across_a_list_and_its_scroll_bar_animates_nothing_when_still() {
    let scene = Scene::new(1280, 800, true, true).expect("scene");
    scene.open("playlist").expect("playlist");
    scene.settle();
    // Long enough to scroll, so the bar shows.
    let data = scene.ui.global::<PlaylistData>();
    let rows: Vec<TrackRow> = data.get_tracks().iter().collect();
    data.set_tracks(long_rows(&rows, 92));
    scene.settle();
    let w = scene.ui.window();
    offscreen::freeze_clock();
    for _ in 0..7 {
        offscreen::advance(support::FRAME_60);
        offscreen::present(w).expect("present");
    }
    let width = w.size().to_logical(w.scale_factor()).width;
    // Sample across the sidebar, margins, playlist rows, a dense pass over the scroll bar
    // track/thumb near the right edge, and back out onto the list and sidebar.
    let mut xs = vec![
        20.0,
        120.0,
        236.0,
        244.0,
        360.0,
        560.0,
        760.0,
        960.0,
        width - 60.0,
        width - 32.0,
    ];
    for step in 0..12 {
        xs.push(width - 24.0 + step as f32 * 2.0);
    }
    xs.extend([640.0, 120.0]);
    for x in xs {
        support::point(w, LogicalPosition::new(x, 420.0));
        offscreen::advance(support::FRAME_240);
        offscreen::present(w).expect("present");
        assert!(
            !w.has_active_animations(),
            "an animation ran with the pointer at x {x}"
        );
    }
}
