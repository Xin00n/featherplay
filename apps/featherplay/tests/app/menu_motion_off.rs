//! With Windows' animation effects off, a menu (`MenuPanel`) and the search suggestions show
//! and go at once (2026-12-04): the frame that opens one draws it as it stays, and the frame
//! that closes it shows the page as it was, with no fade between that would show the page
//! through it. Home, offscreen on a frozen clock at 240 Hz; no window is shown, no request
//! goes out.

use std::time::Duration;

use featherplay::offscreen;
use featherplay::suggest::PAUSE;
use featherplay::ui::{SongMenu, Theme, TopBarData, TrackRow};
use image::RgbaImage;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model, SharedString};

use crate::support::{dist, frames, home_at, label, shown};

fn tap(w: &slint::Window, text: SharedString) {
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

/// The pixels inside `r` (physical, scale 1) where `a` and `b` differ.
fn differ(a: &RgbaImage, b: &RgbaImage, r: label::LogicalRect) -> usize {
    let (x0, y0) = (r.origin.x.max(0.0) as u32, r.origin.y.max(0.0) as u32);
    let x1 = ((r.origin.x + r.size.width) as u32).min(a.width());
    let y1 = ((r.origin.y + r.size.height) as u32).min(a.height());
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| dist(a.get_pixel(x, y).0, b.get_pixel(x, y).0) > 6)
        .count()
}

/// Opens with `open` and closes with `close`, each in a frame of its own, and checks the
/// panel labelled `name` is whole on the opening frame and gone on the closing one.
fn at_once(scene: &featherplay::snapshot::Scene, name: &str, open: &dyn Fn(), close: &dyn Fn()) {
    let w = scene.ui.window();
    let before = shown(scene);
    frames(w, 1, |_| open());
    let first = shown(scene);
    frames(w, 90, |_| {});
    let settled = shown(scene);
    let panel = label::rect(&label::find(scene, name).unwrap_or_else(|| panic!("no {name}")));
    assert!(
        differ(&before, &settled, panel) > 100,
        "{name} isn't seen over the page"
    );
    let off = differ(&first, &settled, panel);
    assert_eq!(
        off, 0,
        "{name}'s first frame differs from its last in {off} px"
    );
    frames(w, 1, |_| close());
    let gone = shown(scene);
    frames(w, 90, |_| {});
    let after = shown(scene);
    let off = differ(&gone, &after, panel);
    assert_eq!(
        off, 0,
        "the frame closing {name} still shows it in {off} px"
    );
    let off = differ(&before, &after, panel);
    assert_eq!(off, 0, "the page under {name} changed in {off} px");
}

#[test]
fn without_motion_a_menu_and_the_suggestions_show_and_go_at_once() {
    let scene = home_at(1280, 800, 1.0);
    let (ui, w) = (&scene.ui, scene.ui.window());
    ui.global::<Theme>().set_motion(false);
    frames(w, 30, |_| {});

    // "d" asked for once the typing pauses, and Backspace; then its answer, kept, opens the
    // rows on the keystroke, and Escape closes them.
    let field = ui.global::<TopBarData>();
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
    assert!(field.get_suggestions().row_count() > 0, "no answer came");
    tap(w, Key::Backspace.into());
    frames(w, 90, |_| {});
    at_once(
        &scene,
        "Search suggestions",
        &|| tap(w, "d".into()),
        &|| tap(w, Key::Escape.into()),
    );

    let menu = ui.global::<SongMenu>();
    let row = TrackRow {
        id: "menu-motion-off".into(),
        title: "A song".into(),
        artist: "An artist".into(),
        ..Default::default()
    };
    at_once(
        &scene,
        "Song menu",
        &|| menu.invoke_show(row.clone(), 400.0, 200.0, 200.0),
        &|| menu.invoke_close(),
    );
}
