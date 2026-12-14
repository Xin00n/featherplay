//! With Frosted glass on, the sidebar beside the page has no blur element (only the drawer
//! and the sidebar lifted over the forced rail are frosted, `app.slint`), so what changes in
//! it is drawn alone: a row's hover, and the account menu unfolding over it, repaint neither
//! the whole sidebar nor the floating bar's glass (2026-12-04: before, every frame of either
//! redrew the sidebar's column, and the menu the bar across the window). Home at 4K 150 %,
//! offscreen on a frozen clock at 240 Hz.

use featherplay::ui::{AccountMenu, Frame, Theme};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition};

use crate::support::{Frame1, frames, scene_at};

/// The most a frame of `run` repainted, as a share of the window.
fn most(run: &[Frame1], window: u64) -> f64 {
    run.iter().map(|f| f.damaged).max().unwrap_or(0) as f64 / window as f64
}

#[test]
fn a_hover_and_the_account_menu_repaint_only_what_changes() {
    let scene = scene_at(3840, 2160, 1.5, "home", false);
    let (ui, w) = (&scene.ui, scene.ui.window());
    ui.global::<Theme>().set_frosted(true);
    ui.global::<Frame>().set_queue_open(false);
    let window = 3840 * 2160;
    let away = LogicalPosition::new(1200.0, 1000.0);
    // The first hover may show the row's tip; the rows after are the measure.
    for row in 0..3 {
        let at = LogicalPosition::new(100.0, 400.0 + 40.0 * row as f32);
        for position in [at, away] {
            let run = frames(w, 40, |i| {
                if i == 0 {
                    w.dispatch_event(WindowEvent::PointerMoved { position });
                }
            });
            if row > 0 {
                let share = most(&run, window);
                assert!(
                    share < 0.02,
                    "a sidebar row's hover repainted {:.0} % of the window",
                    share * 100.0
                );
            }
        }
    }
    let menu = ui.global::<AccountMenu>();
    for (what, act) in [
        (
            "opening",
            Box::new(|| menu.invoke_show(20.0, 600.0)) as Box<dyn Fn()>,
        ),
        ("closing", Box::new(|| menu.invoke_close())),
    ] {
        let run = frames(w, 90, |i| {
            if i == 0 {
                act();
            }
        });
        let share = most(&run, window);
        assert!(
            share < 0.1,
            "a frame of the account menu {what} repainted {:.0} % of the window",
            share * 100.0
        );
    }
}
