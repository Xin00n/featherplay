//! At a start the main window is first shown after what was posted to the event loop before it
//! (`window_place::show_after_queued`): Home's cached shelves and the media card, which arrive
//! while the GPU's thread makes the device, are on its first frame instead of a whole-window
//! frame right after it. The media controls and thumb buttons attach after the showing, in the
//! same queue (`shell::after_queued`).

use std::sync::{Arc, Mutex};

use featherplay::shell;
use featherplay::snapshot::Scene;
use featherplay::window_place;
use slint::ComponentHandle;

#[test]
fn the_first_show_comes_after_the_work_posted_before_it() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.settle();
    scene.ui.hide().expect("hide");
    // What ran, in order, and whether the window was shown then.
    let seen: Arc<Mutex<Vec<(&str, bool)>>> = Arc::default();
    let shown = |weak: &slint::Weak<featherplay::ui::AppWindow>| {
        weak.upgrade().is_some_and(|ui| ui.window().is_visible())
    };

    let (log, weak) = (seen.clone(), scene.ui.as_weak());
    slint::invoke_from_event_loop(move || log.lock().unwrap().push(("posted", shown(&weak))))
        .expect("posted");
    window_place::show_after_queued(&scene.ui);
    let (log, weak) = (seen.clone(), scene.ui.as_weak());
    shell::after_queued(move || log.lock().unwrap().push(("after", shown(&weak))));
    assert!(
        !scene.ui.window().is_visible(),
        "nothing runs before the loop's turn"
    );

    scene.settle_once();
    assert_eq!(*seen.lock().unwrap(), [("posted", false), ("after", true)]);
    assert!(scene.ui.window().is_visible());
}
