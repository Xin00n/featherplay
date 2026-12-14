//! A live resize (the user dragging the window's edge: between WM_ENTERSIZEMOVE and
//! WM_EXITSIZEMOVE) keeps the window's pixel buffer rather than making a new one for every
//! step. softbuffer's Win32 surface made a new DIB section for each new size, 33 MB at 4K that
//! Windows hands over zeroed a page at a time, and that was two thirds of a step's cost: the
//! window trailed the pointer (`resize_frames.rs`). During the drag the buffer only grows,
//! with room to spare, and each frame paints the window's part of it; once the drag ends it's
//! the window's size again, so a window at rest holds no more memory than before.
//! Through the renderer's own frames (`offscreen::install_presenting`); no window is shown.

use std::time::Duration;

use crate::support::resize;
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::Theme;
use slint::ComponentHandle;

fn frame(w: &slint::Window) {
    offscreen::advance(Duration::from_millis(16));
    offscreen::present(w).expect("present");
}

/// Pixels the window shows that a full render of the scene doesn't. Anti-aliased edges may
/// land a few levels apart (as in `render_surface.rs`); stale or missing paint is a different
/// colour altogether.
fn stale(w: &slint::Window) -> usize {
    let shown = offscreen::shown(w).expect("shown");
    let full = w.take_snapshot().expect("snapshot");
    assert_eq!(
        (shown.width(), shown.height()),
        (full.width(), full.height()),
        "the window shows another size than it has"
    );
    let near = |a: u8, b: u8| a.abs_diff(b) <= 40;
    shown
        .as_slice()
        .iter()
        .zip(full.as_slice())
        .filter(|(a, b)| !(near(a.r, b.r) && near(a.g, b.g) && near(a.b, b.b) && a.a == b.a))
        .count()
}

/// One test: the platform can be installed once per process.
#[test]
fn a_drag_keeps_its_buffer_and_every_frame_shows_the_whole_window() {
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    for _ in 0..20 {
        frame(w);
    }
    assert_eq!(offscreen::buffer_size(w), (1280, 800));

    featherplay::live_resize::set(w, true);
    let before = offscreen::buffers_made();
    let mut seen_buffers = before;
    // Wider, then narrower and shorter: a drag that wanders.
    let steps: Vec<(u32, u32)> = (1..=40)
        .map(|i| (1280 + i * 6, 800))
        .chain((1..=40).map(|i| (1520 - i * 8, 800 - i * 3)))
        .collect();
    let last = steps.len() - 1;
    for (i, &(width, height)) in steps.iter().enumerate() {
        resize(w, width, height);
        frame(w);
        let buffers = offscreen::buffers_made();
        let grew = buffers != seen_buffers;
        seen_buffers = buffers;
        if grew || i == 0 || i == 39 || i == last || i % 8 == 0 {
            let differ = stale(w);
            assert_eq!(differ, 0, "at {width}×{height}, {differ} pixels are stale");
        }
    }
    let made = offscreen::buffers_made() - before;
    assert!(
        made <= 3,
        "{made} buffers for one drag of {} steps",
        steps.len()
    );

    // The drag ends: the next frame is drawn into a buffer of the window's own size.
    featherplay::live_resize::set(w, false);
    frame(w);
    let (width, height) = *steps.last().expect("steps");
    assert_eq!(offscreen::buffer_size(w), (width, height));
    let differ = stale(w);
    assert_eq!(differ, 0, "after the drag, {differ} pixels are stale");
}
