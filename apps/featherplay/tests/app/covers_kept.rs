//! Covers asked for before the window exists (the bar's, Home's card) come at the scale of the
//! screen its saved place opens on, not at 1.0 to be drawn blurred, and the covers a page
//! holds follow the window's scale when it changes. And a hidden window keeps what a quick
//! restore draws with (the shown page's decoded covers, the restore hold timer) only through
//! `memory::KEEP_FOR_RESTORE`; shown again before that resets the timer, and a restore after
//! that asks for the covers again. On the offscreen platform with art on every cover.

use std::time::Duration;

use featherplay::memory::{self, KEEP_FOR_RESTORE};
use featherplay::snapshot::Scene;
use featherplay::ui::{HomeData, Player};
use featherplay::{bar, offscreen, window_place};
use featherplay_platform::window::Monitor;
use featherplay_store::WindowPlace;
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Model};

use crate::support::{fixture_covers, frames, resize, settle_in_frames};

/// The card's cover on Home, logical pixels (`hero::HERO_COVER`).
const CARD: f32 = 224.0;

/// The bar's and Home's card's cover widths, physical pixels.
fn bar_and_hero(scene: &Scene) -> (u32, u32) {
    (
        scene.ui.global::<Player>().get_cover().size().width,
        scene.ui.global::<HomeData>().get_hero_cover().size().width,
    )
}

/// Home's shelf cards' cover widths, by shelf and card (0: none).
fn widths(scene: &Scene) -> Vec<u32> {
    let d = scene.ui.global::<HomeData>();
    d.get_shelves()
        .iter()
        .flat_map(|s| {
            s.items
                .iter()
                .map(|c| c.cover.size().width)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Home on the fixtures at scale 1.0, its covers in.
fn home() -> Scene {
    fixture_covers();
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    settle_in_frames(&scene);
    scene
}

/// Frames until `done` holds, the covers' loads waited for in between.
fn until(scene: &Scene, what: &str, mut done: impl FnMut(&Scene) -> bool) {
    for _ in 0..600 {
        if done(scene) {
            return;
        }
        scene.settle_threads();
        frames(scene.ui.window(), 1, |_| {});
    }
    panic!(
        "{what}: bar/hero {:?}, cards {:?}",
        bar_and_hero(scene),
        widths(scene)
    );
}

#[test]
fn covers_held_by_the_shown_page_are_decoded_again_for_a_new_scale() {
    fixture_covers();
    // The window, not yet made, knows no scale: 1.0. Covers asked for before it opens come
    // at the saved place's screen scale (1.5).
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    let screen = Monitor {
        rect: (0, 0, 3840, 2160),
        work: (0, 0, 3840, 2112),
        scale: 1.5,
        primary: true,
    };
    let place = WindowPlace {
        width: 1280.0,
        height: 800.0,
        position: Some([100.0, 60.0]),
        scale: 1.5,
        maximised: false,
        monitor: Some([0, 0, 3840, 2160]),
    };
    let scale = window_place::opening_scale(&scene.ui, Some(&place), &[screen]);
    assert_eq!(scale, Some(1.5), "the saved place's screen");
    scene.ctx.set_scale(1.5);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    let at = |scale: f32| {
        let px = |logical: f32| (logical * scale).round() as u32;
        (px(bar::cover_px(&scene.ui) as f32), px(CARD))
    };
    until(&scene, "bar and hero covers didn't arrive at 1.5x", |s| {
        bar_and_hero(s) == at(1.5)
    });

    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    settle_in_frames(&scene);
    let before = widths(&scene);
    assert!(
        before.iter().filter(|&&w| w > 0).count() > 4,
        "Home's cards have art: {before:?}"
    );

    // Another screen's scale, the page at the same logical size: the bar's, hero's and shelf
    // cards' covers are all decoded again at 2.0 without going blank across the change.
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    resize(w, 2560, 1600);
    scene.ctx.set_scale(2.0);
    let want_bar_hero = at(2.0);
    until(&scene, "covers didn't rescale to 2.0x", |scene| {
        let now = widths(scene);
        for (b, n) in before.iter().zip(&now) {
            assert!(
                *b == 0 || *n > 0,
                "a card went blank across the change: {now:?}"
            );
        }
        let cards_ok = before.iter().zip(&now).all(|(&b, &n)| {
            let want = (f64::from(b) * 2.0 / 1.5).round() as u32;
            n.abs_diff(want) <= 1
        });
        bar_and_hero(scene) == want_bar_hero && cards_ok
    });
}

#[test]
fn a_hidden_window_keeps_the_shown_pages_covers_through_the_hold_only() {
    let scene = home();
    let shown = widths(&scene);
    let hide = |hidden: bool| {
        scene.ui.window().set_minimized(hidden);
        memory::hidden(&scene.ctx, hidden);
    };
    let second = Duration::from_secs(1);

    hide(true);
    assert!(memory::keeps_for_restore(), "hidden: kept");
    assert!(
        scene.ctx.covers.cached_bytes() > 0,
        "hidden: Home's covers kept"
    );
    offscreen::advance(KEEP_FOR_RESTORE - second);
    assert!(
        memory::keeps_for_restore(),
        "just under the hold: still kept"
    );
    assert!(
        scene.ctx.covers.cached_bytes() > 0,
        "just under the hold: still kept"
    );
    offscreen::advance(2 * second);
    assert!(!memory::keeps_for_restore(), "after the hold: let go");
    assert_eq!(scene.ctx.covers.cached_bytes(), 0, "after the hold: let go");

    // Shown again: Home asks for its covers again, at the size they had.
    hide(false);
    until(&scene, "Home's covers didn't come back", |scene| {
        widths(scene) == shown
    });
    assert!(scene.ctx.covers.cached_bytes() > 0);

    // Shown again before the hold ends: kept, and a later hide counts from its own start.
    hide(true);
    offscreen::advance(KEEP_FOR_RESTORE / 2);
    hide(false);
    assert!(
        !memory::keeps_for_restore(),
        "shown: nothing waits to let go"
    );
    hide(true);
    offscreen::advance(KEEP_FOR_RESTORE - second);
    assert!(
        memory::keeps_for_restore(),
        "hidden again: the time starts over"
    );
    assert!(
        scene.ctx.covers.cached_bytes() > 0,
        "hidden again: covers still kept"
    );
    offscreen::advance(2 * second);
    assert!(!memory::keeps_for_restore());
    assert_eq!(scene.ctx.covers.cached_bytes(), 0);
    hide(false);
}
