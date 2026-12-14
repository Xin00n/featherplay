//! A song row's hover buttons on a playlist (`SongListRow`), on the offscreen platform with
//! fixture data (no window is shown): the heart and the ⋯ fade in with the row's hover and
//! fade out after it, as the album rows' do, rather than popping in and out.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{PlaylistData, Theme};
use slint::{ComponentHandle, LogicalPosition, Model};

use crate::support::{self, label};

/// The ⋯ buttons shown.
fn more(scene: &Scene) -> usize {
    label::all(scene, "More").len()
}

/// The pixels of `r` in a frame drawn now.
fn pixels(scene: &Scene, r: label::LogicalRect) -> Vec<slint::Rgba8Pixel> {
    let shot = scene.ui.window().take_snapshot().expect("snapshot");
    let width = shot.width() as usize;
    let scale = scene.ui.window().scale_factor();
    let (x0, y0) = ((r.origin.x * scale) as usize, (r.origin.y * scale) as usize);
    let (w, h) = (
        (r.size.width * scale) as usize,
        (r.size.height * scale) as usize,
    );
    (y0..y0 + h)
        .flat_map(|y| shot.as_slice()[y * width + x0..y * width + x0 + w].to_vec())
        .collect()
}

#[test]
fn a_rows_buttons_fade_in_with_its_hover_and_out_after_it() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.open("playlist").expect("playlist");
    scene.settle();
    let w = scene.ui.window();
    support::run_for(w, 300);
    let t = scene
        .ui
        .global::<PlaylistData>()
        .get_tracks()
        .row_data(1)
        .expect("a row");
    let row = label::centre(&scene, &format!("{}, {}", t.title, t.artist));
    let before = more(&scene);

    support::point(w, row);
    offscreen::advance(support::FRAME_240);
    assert_eq!(
        more(&scene),
        before + 1,
        "the row's ⋯ didn't come with the hover"
    );
    let r = label::rects(&scene, "More")
        .into_iter()
        .find(|r| (r.min_y()..r.max_y()).contains(&row.y))
        .expect("the row's ⋯");
    let first = pixels(&scene, r);
    support::run_for(w, 300);
    assert_ne!(first, pixels(&scene, r), "the ⋯ didn't fade in");

    support::point(w, LogicalPosition::new(row.x, 30.0));
    offscreen::advance(support::FRAME_240);
    w.take_snapshot().expect("snapshot");
    assert_eq!(
        more(&scene),
        before + 1,
        "the ⋯ went at once, without fading out"
    );
    support::run_for(w, 300);
    assert_eq!(more(&scene), before, "the ⋯ stayed after the hover");
}
