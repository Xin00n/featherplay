//! The suggestions' panel opening, frame by frame on a frozen clock at 240 Hz (Home, motion
//! on, Frosted glass off, offscreen: no window is shown, no request goes out). A letter typed
//! again after the field was cleared shows its kept answer on the keystroke's own frame, and
//! from that frame on the panel is drawn whole: it unfolds as the app's menus do
//! (`MenuPanel`), so no frame shows the page through it, as the fade it had did (2026-12-04).

use std::time::Duration;

use featherplay::offscreen;
use featherplay::suggest::PAUSE;
use featherplay::ui::TopBarData;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model, SharedString};

use crate::support::{dist, frames, home_at, label, shown};

fn tap(w: &slint::Window, text: SharedString) {
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

#[test]
fn a_kept_answer_opens_on_the_keystrokes_frame_and_never_shows_the_page_through() {
    let scene = home_at(1280, 800, 1.0);
    let (ui, w) = (&scene.ui, scene.ui.window());
    let field = ui.global::<TopBarData>();
    let open = || field.get_suggesting() && field.get_suggestions().row_count() > 0;

    // "d" asked for once the typing pauses, its answer kept; Backspace closes the rows.
    w.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    tap(w, "k".into());
    w.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    tap(w, "d".into());
    offscreen::advance(PAUSE + Duration::from_millis(1));
    scene.settle();
    frames(w, 90, |_| {});
    assert!(open(), "the first answer didn't show");
    let panel = label::rect(&label::find(&scene, "Search suggestions").expect("the panel"));
    tap(w, Key::Backspace.into());
    assert!(!open());
    frames(w, 90, |_| {});

    // Its top edge, in the middle: what each frame shows there, the page's before the letter.
    let at = (
        (panel.origin.x + panel.size.width / 2.0) as u32,
        panel.origin.y as u32,
    );
    let px = || shown(&scene).get_pixel(at.0, at.1).0;
    let closed = px();
    let mut seen = Vec::new();
    frames(w, 90, |i| {
        if i == 0 {
            tap(w, "d".into());
            assert!(open(), "the kept answer didn't show at once");
        } else {
            seen.push(px());
        }
    });
    seen.push(px());
    let whole = *seen.last().expect("frames");
    let near = |a: [u8; 4], b: [u8; 4]| dist(a, b) <= 6;
    assert!(
        dist(closed, whole) >= 30,
        "the edge isn't seen over the page"
    );
    assert!(
        near(seen[0], whole),
        "the keystroke's frame shows {:?} at the panel's edge, not the panel's {whole:?}",
        seen[0]
    );
    let mixed: Vec<_> = seen
        .iter()
        .enumerate()
        .filter(|(_, p)| !near(**p, whole) && !near(**p, closed))
        .collect();
    assert!(
        mixed.is_empty(),
        "frames mixing the panel with the page under it (frame, colour): {mixed:?}"
    );
}
