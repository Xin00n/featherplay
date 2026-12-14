//! A frame copies each pixel it repainted to the window once. Slint hands over up to three
//! dirty rectangles that may overlap, and softbuffer's Win32 backend BitBlts each one, so an
//! overlap was copied twice: the real-window log (`live-2026-11-01_0612.log`) had frames
//! copying 15.3 Mpx of an 8.3 Mpx window, and opening Up next copied 187 % of it offscreen.
//! `coalesce_damage` (vendored renderer, change 10; unit-tested in `src/offscreen.rs`) merges
//! overlapping rectangles whenever their bounding box costs no more than the two did;
//! `offscreen::Screen` copies through it too.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, Theme};
use slint::ComponentHandle;

/// Up next opening, closing and opening again at 1280 × 800 (its panel slides over the page,
/// which narrows once at the end): no frame copies more than the window; and minimised, once
/// the renderer has let go of its buffer, a skipped frame reports no damage.
#[test]
fn no_frame_copies_more_than_the_window_and_skipped_frames_copy_nothing() {
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    let window = u64::from(w.size().width) * u64::from(w.size().height);
    let first = offscreen::present(w).expect("present");
    assert!(first.damaged > 0, "the first frame copied nothing");

    let frame = scene.ui.global::<Frame>();
    let mut worst = first.damaged;
    for open in [true, false, true] {
        frame.set_queue_open(open);
        for _ in 0..100 {
            offscreen::advance(std::time::Duration::from_millis(4));
            let p = offscreen::present(w).expect("present");
            worst = worst.max(p.damaged);
        }
    }
    assert!(
        worst <= window,
        "a frame copied {worst} px of a {window} px window"
    );

    // Minimised, the renderer has let go of its buffer and skips frames: such a frame copies
    // nothing, so it reports no damage, whatever the frame before it copied.
    w.set_minimized(true);
    featherplay::memory::hidden(&scene.ctx, true);
    offscreen::advance(std::time::Duration::from_millis(4));
    let skipped = offscreen::present(w).expect("present");
    assert_eq!(
        (skipped.damaged, skipped.bounds),
        (0, None),
        "a skipped frame reported the frame before it"
    );
}
