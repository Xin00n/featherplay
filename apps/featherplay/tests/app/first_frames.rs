//! A page's first frames, at 4K 150 %, playing, art on every cover, Up next open: the user's
//! conditions (`support::playing_4k`). The ceilings are the targets set on
//! 2026-11-01: a page's first show in the session at most 16 ms a frame,
//! a page shown again at most 10.
//!
//! The frames hold in optimised builds; CPU time per frame is noisy while other work loads
//! the machine, so each check gets up to three tries (a first show, one).

use crate::support::{Frame1, idle, playing_4k, show, step, three_tries};
use featherplay::snapshot::Scene;
use slint::ComponentHandle;

/// The most a frame of a page shown again may cost, ms of CPU (optimised).
const RESHOW_MAX_MS: f64 = 10.0;
/// Settings' own two: the most a frame of its first show in the session may cost, and of it
/// shown again. It is the longest page (115 rows; 67 when it was held to 16 and 10 ms, which
/// it then met at ~12 and ~8): half of its first frame is painting the rows a 4K view shows,
/// half making and laying them out, the sections below the fold left for the frames after.
/// Measured 2026-11-15: 14 to 15.5 ms the first time, 8.3 to 9.5 shown again.
const SETTINGS_FIRST_MAX_MS: f64 = 18.0;
const SETTINGS_RESHOW_MAX_MS: f64 = 12.0;
/// The window, physical pixels.
const WINDOW: f64 = 3840.0 * 2160.0;

/// From Home to `page`, the frames of its entry (the rise, the cards' fades).
fn enter(scene: &Scene, page: &str) -> Vec<Frame1> {
    scene.open(page).expect("page");
    let frames = (0..100).map(|_| step(scene)).collect();
    show(scene, "home");
    frames
}

/// The worst frame of `frames` against `ceiling`.
fn worst_within(frames: &[Frame1], page: &str, ceiling: f64) -> Result<(), String> {
    let first = frames[0].cpu();
    let worst = frames.iter().map(|f| f.cpu()).fold(0.0, f64::max);
    println!("{page} shown again at 4K 150 %: first frame {first:.2} ms, worst {worst:.2} ms");
    if worst <= ceiling {
        Ok(())
    } else {
        Err(format!(
            "a frame of {page} shown again cost {worst:.2} ms, over {ceiling}"
        ))
    }
}

/// Explore's New releases, shown again: its shelves are known and their art is in memory, so
/// every card's cover is there in the first frame, and no frame is long. The change repaints
/// the page and the sidebar's marked entry, not the whole window: Up next and the bar stay as
/// they are. Before (2026-11-01) every page change marked whatever Now playing moves aside
/// (the sidebar, Up next, the bar's clear) dirty, though no page but Now playing moves them,
/// and the new page's first two frames repainted all 4K of it.
#[test]
fn explore_shown_again_has_no_long_frame_and_leaves_up_next_and_the_bar_alone() {
    let scene = playing_4k();
    show(&scene, "explore");
    show(&scene, "home");
    three_tries(|attempt| {
        let frames = enter(&scene, "explore");
        if attempt == 0 {
            for (i, f) in frames[..4].iter().enumerate() {
                let share = f.damaged as f64 / WINDOW * 100.0;
                println!("Explore shown again, frame {i}: {share:.1} % of the window repainted");
                assert!(
                    share < 95.0,
                    "Explore's frame {i} repainted {share:.1} % of the window"
                );
            }
        }
        worst_within(&frames, "explore", RESHOW_MAX_MS)
    });
}

/// Up next sliding in or out on a wide window animates the panel and the page together in
/// lockstep: the page narrows/widens monotonically with zero gap or overlap beside the panel,
/// and once the 240 ms slide finishes (60 frames at 240 Hz; 48 closing), nothing keeps
/// repainting the window (only the playing marks tick).
#[test]
fn up_next_slides_with_page_and_settles_cleanly() {
    let scene = playing_4k();
    show(&scene, "home");
    let ui = &scene.ui;
    let frame = ui.global::<featherplay::ui::Frame>();
    for open in [false, true] {
        let what = if open { "opening" } else { "closing" };
        frame.set_queue_open(open);
        let mut widths = Vec::new();
        let frames: Vec<Frame1> = (0..100)
            .map(|_| {
                let f = step(&scene);
                let pw = ui.get_page_width();
                let gap = ui.get_panel_x() - (ui.get_page_x() + pw);
                assert!(
                    gap.abs() < 0.01,
                    "Up next {what}: gap/overlap between page and panel: {gap}"
                );
                widths.push(pw);
                f
            })
            .collect();
        let moved = widths
            .windows(2)
            .filter(|w| (w[1] - w[0]).abs() > 0.01)
            .count();
        assert!(
            moved > 5,
            "Up next {what}: page width didn't animate smoothly ({moved} moving frames)"
        );
        assert!(
            widths.windows(2).all(|w| if open {
                w[1] <= w[0] + 0.01
            } else {
                w[1] >= w[0] - 0.01
            }),
            "Up next {what}: page width wasn't monotonic: {widths:?}"
        );
        let shares: Vec<f64> = frames
            .iter()
            .map(|f| f.damaged as f64 / WINDOW * 100.0)
            .collect();
        let worst_cpu = frames.iter().map(Frame1::cpu).fold(0.0, f64::max);
        let after = shares[70..].iter().copied().fold(0.0, f64::max);
        println!(
            "Up next {what} at 4K 150 %: {moved} moving frames, worst CPU {worst_cpu:.2} ms, max damage after slide {after:.1} %"
        );
        assert!(
            after < 25.0,
            "Up next {what}: a frame after the slide repainted {after:.1} %"
        );
        idle(&scene, 100);
    }
}

/// The sidebar folding and unfolding, from its toggle or Ctrl+B: the page is laid out once, at
/// its new width, as the slide starts, then glides with the sidebar's edge. So its frames
/// repaint it (measured 2026-11-28 at 4K: 88 to 94 % of the window, the row at the top
/// spanning it), but none lays it out again: its width holds, and an element on it keeps its
/// size and moves only one way, as the search field above it does. The frames after the
/// slide repaint nothing again.
fn glides_without_relayout(scene: &Scene, how: &str, toggle: impl Fn()) {
    use crate::support::label;
    let ui = &scene.ui;
    // An element on the page, past the sidebar's full width and below the top row.
    let end = ui.get_page_x() + ui.get_page_width() - 300.0;
    let on_page = label::shown_where(scene, |item, _| {
        let r = label::rect(item);
        r.min_x() > 400.0 && r.max_x() < end && r.min_y() > 200.0 && r.width() > 20.0
    })
    .into_iter()
    .next()
    .expect("an element on Home");
    for way in ["folding", "unfolding"] {
        toggle();
        let width = ui.get_page_width();
        let mut xs = Vec::new();
        let mut field = Vec::new();
        let mut size = None;
        let frames: Vec<Frame1> = (0..100)
            .map(|_| {
                let f = step(scene);
                let r = label::rect(&on_page);
                assert_eq!(
                    ui.get_page_width(),
                    width,
                    "{how}, {way}: the page's width moved"
                );
                assert_eq!(
                    *size.get_or_insert(r.size),
                    r.size,
                    "{how}, {way}: the element was laid out again"
                );
                xs.push(r.min_x());
                field.push(label::rects(scene, "Search")[0].min_x());
                f
            })
            .collect();
        let shares: Vec<f64> = frames
            .iter()
            .map(|f| f.damaged as f64 / WINDOW * 100.0)
            .collect();
        let series: Vec<String> = shares.iter().map(|s| format!("{s:.0}")).collect();
        println!(
            "{how}, {way}: % of the window per frame: {}",
            series.join(" ")
        );
        let rightwards = way == "unfolding";
        for (what, xs) in [("page", &xs), ("search field", &field)] {
            let moved = xs.windows(2).filter(|w| w[0] != w[1]).count();
            assert!(moved > 5, "{how}, {way}: the {what} didn't glide: {xs:?}");
            assert!(
                xs.windows(2)
                    .all(|w| (w[1] >= w[0]) == rightwards || w[1] == w[0]),
                "{how}, {way}: the {what} went back and forth: {xs:?}"
            );
        }
        // 300 ms is 72 frames at 240 Hz: after it only the playing marks tick.
        let after = shares[80..].iter().copied().fold(0.0, f64::max);
        assert!(
            after < 25.0,
            "{how}, {way}: a frame after the slide repainted {after:.1} %"
        );
        idle(scene, 20);
    }
}

#[test]
fn the_sidebars_slide_glides_the_page_without_laying_it_out() {
    use slint::SharedString;
    use slint::platform::{Key, WindowEvent};
    let scene = playing_4k();
    show(&scene, "home");
    glides_without_relayout(&scene, "the toggle", || {
        crate::support::label::act(&scene, "Sidebar")
    });
    scene
        .ui
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    glides_without_relayout(&scene, "Ctrl+B", || {
        let w = scene.ui.window();
        let (ctrl, b): (SharedString, SharedString) = (Key::Control.into(), "b".into());
        w.dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
        w.dispatch_event(WindowEvent::KeyPressed { text: b.clone() });
        w.dispatch_event(WindowEvent::KeyReleased { text: b });
        w.dispatch_event(WindowEvent::KeyReleased { text: ctrl });
    });
}

/// Settings: its first show in the session (the fonts and glyphs only it uses, then the page),
/// then shown again. Nothing but the ceilings, which a debug build doesn't hold.
#[test]
#[cfg_attr(debug_assertions, ignore = "a release-build ceiling")]
fn settings_shows_without_a_long_frame() {
    let scene = playing_4k();
    let frames = enter(&scene, "settings");
    let worst = frames.iter().map(|f| f.cpu()).fold(0.0, f64::max);
    println!(
        "settings' first show at 4K 150 %: first frame {:.2} ms, worst {worst:.2} ms",
        frames[0].cpu()
    );
    assert!(
        cfg!(debug_assertions) || worst <= SETTINGS_FIRST_MAX_MS,
        "a frame of Settings' first show cost {worst:.2} ms, over {SETTINGS_FIRST_MAX_MS}"
    );
    three_tries(|_| {
        worst_within(
            &enter(&scene, "settings"),
            "settings",
            SETTINGS_RESHOW_MAX_MS,
        )
    });
}
