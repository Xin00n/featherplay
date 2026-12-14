//! A song row's cover is clipped round its corners, on the offscreen platform. The art sits in
//! a component of its own, and Slint rounds a `clip` only by a radius bound in that component:
//! set from outside, the art's corners came out square, poking out from under the rounded
//! veil of the playing song's row (reported 2026-12-12).

use crate::support::{label, scene_at};
use featherplay::offscreen;
use featherplay::ui::LibraryData;
use slint::{ComponentHandle, Model};

#[test]
fn a_song_rows_art_leaves_its_rounded_corners_to_the_row() {
    // Liked songs at 150 %: the rows' covers (40 px, rounded 4 px) are decoded at the size
    // shown, so they draw without a layer, as in the report.
    let scale = 1.5;
    let scene = scene_at(1600, 1100, scale, "library", false);
    let w = scene.ui.window();
    let liked = scene.ui.global::<LibraryData>().get_liked();
    let track = liked
        .iter()
        .find(|t| t.cover.size().width > 0)
        .expect("a liked song with art");
    // The cover's play button spans the cover.
    let play = format!("Play {}", track.title);
    let rect = label::shown_where(w, |_, l| l == play)
        .iter()
        .map(label::rect)
        .next()
        .expect("the song's cover on screen");

    let shot = offscreen::shown(w).expect("shown");
    let width = shot.width() as usize;
    let at = |x: f32, y: f32| shot.as_slice()[y as usize * width + x as usize];
    let (left, top) = ((rect.min_x() * scale).ceil(), (rect.min_y() * scale).ceil());
    let (right, bottom) = (
        (rect.max_x() * scale).floor() - 1.0,
        (rect.max_y() * scale).floor() - 1.0,
    );
    // The row beside the cover, and the art in its middle.
    let row = at(left - 4.0, (top + bottom) / 2.0);
    let art = at((left + right) / 2.0, (top + bottom) / 2.0);
    let near = |a: slint::Rgba8Pixel, b: slint::Rgba8Pixel| {
        a.r.abs_diff(b.r) <= 12 && a.g.abs_diff(b.g) <= 12 && a.b.abs_diff(b.b) <= 12
    };
    assert!(
        !near(art, row),
        "the art {art:?} can't be told from the row {row:?}"
    );
    for (x, y) in [(left, top), (right, top), (left, bottom), (right, bottom)] {
        let corner = at(x, y);
        assert!(
            near(corner, row),
            "the art fills its corner at ({x}, {y}): {corner:?} where the row is {row:?}"
        );
    }
}
