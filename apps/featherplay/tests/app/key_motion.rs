//! Keys move things as their click does, on the offscreen platform (no window is shown) on a
//! frozen clock with Windows' animation effects on: Ctrl+B slides the drawer in and Escape
//! out; Escape folds a menu at 0.8 of its opening, never slower than a click outside; Alt+Left's page rises; a second Alt+Left
//! while that page still rises lands at once.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, SongMenu, Theme, TrackRow};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString};

use crate::support::{label, run_for};

/// `page` at `width` × 800 with motion on, shown, the clock frozen, the keys in the window.
fn moving(width: u32, page: &str) -> Scene {
    let scene = Scene::new(width, 800, false, false).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.open(page).expect("page");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::WindowActiveChanged(true));
    run_for(w, 400);
    scene
}

fn tap(scene: &Scene, modifier: Option<Key>, text: impl Into<SharedString>) {
    let w = scene.ui.window();
    let text = text.into();
    if let Some(m) = modifier {
        w.dispatch_event(WindowEvent::KeyPressed { text: m.into() });
    }
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
    if let Some(m) = modifier {
        w.dispatch_event(WindowEvent::KeyReleased { text: m.into() });
    }
    scene.settle();
    // The frame the key's change is drawn in, before the clock moves on.
    w.take_snapshot().expect("snapshot");
}

/// Where the first shown `name` is, across the window, each 16 ms frame for `ms`.
fn xs(scene: &Scene, name: &str, ms: u64) -> Vec<Option<f32>> {
    (0..ms.div_ceil(16))
        .map(|_| {
            run_for(scene.ui.window(), 16);
            label::rects(scene, name).first().map(|r| r.min_x())
        })
        .collect()
}

#[test]
fn the_drawer_slides_in_from_ctrl_b_and_out_from_escape() {
    // Below `drawer-below` the sidebar is the drawer.
    let scene = moving(500, "home");
    tap(&scene, Some(Key::Control), "b");
    assert!(scene.ui.global::<Frame>().get_drawer_open(), "no drawer");
    let opening = xs(&scene, "Library", 320);
    let steps = opening.windows(2).filter(|w| w[0] != w[1]).count();
    assert!(steps > 5, "Ctrl+B's drawer didn't slide: {opening:?}");

    // Escape: as a click outside, 0.8 of the opening's 240 ms. The row leaves the window
    // before the drawer's edge does.
    tap(&scene, None, Key::Escape);
    assert!(
        !scene.ui.global::<Frame>().get_drawer_open(),
        "Escape left the drawer open"
    );
    let closing = xs(&scene, "Library", 224);
    assert!(
        closing.iter().flatten().count() >= 4,
        "Escape snapped the drawer shut: {closing:?}"
    );
    assert!(
        closing.last().is_some_and(Option::is_none),
        "the drawer is still there: {closing:?}"
    );
}

#[test]
fn escape_folds_a_menu_no_slower_than_a_click_outside() {
    let scene = moving(1280, "home");
    let row = TrackRow {
        id: "a".into(),
        title: "Title".into(),
        ..Default::default()
    };
    scene
        .ui
        .global::<SongMenu>()
        .invoke_show(row, 600.0, 200.0, 200.0);
    run_for(scene.ui.window(), 300);
    assert!(label::shows(&scene, "Song menu"), "the menu didn't open");
    tap(&scene, None, Key::Escape);
    // It opens over 220 ms: 0.8 of that is 176, so it folds as a click outside does, over 140.
    run_for(scene.ui.window(), 64);
    assert!(
        label::shows(&scene, "Song menu"),
        "Escape snapped the menu shut"
    );
    run_for(scene.ui.window(), 112);
    assert!(
        !label::shows(&scene, "Song menu"),
        "the menu is still there 176 ms after Escape"
    );
}

/// Where the About page's last line is, top edge.
fn about_y(scene: &Scene) -> f32 {
    label::rects(
        scene,
        "featherplay is not affiliated with Google or YouTube.",
    )
    .first()
    .expect("About's line")
    .min_y()
}

#[test]
fn alt_left_s_page_rises_as_a_click_s_does() {
    let scene = moving(1280, "about");
    scene.open("history").expect("page");
    scene.settle();
    run_for(scene.ui.window(), 400);
    tap(&scene, Some(Key::Alt), Key::LeftArrow);
    let first = about_y(&scene);
    run_for(scene.ui.window(), 400);
    let rise = first - about_y(&scene);
    assert!(
        (rise - 8.0).abs() < 1.0,
        "Alt+Left's page didn't rise its 8 px: {rise}"
    );
}

#[test]
fn a_second_alt_left_while_the_page_rises_lands_at_once() {
    let scene = moving(1280, "about");
    for page in ["history", "library"] {
        scene.open(page).expect("page");
        scene.settle();
        run_for(scene.ui.window(), 400);
    }
    tap(&scene, Some(Key::Alt), Key::LeftArrow);
    run_for(scene.ui.window(), 16);
    tap(&scene, Some(Key::Alt), Key::LeftArrow);
    run_for(scene.ui.window(), 16);
    let first = about_y(&scene);
    run_for(scene.ui.window(), 400);
    assert_eq!(first, about_y(&scene), "the second page rose too");
}
