//! The tray's mini player switching between compact and its lyrics (its Lyrics button) moves
//! and resizes its window, which Windows shows at once with the old frame in it: it's cloaked
//! from just before (`popup::resize_anchored`) until its first frame at the new size
//! (`popup::painting`), or `FIRST_FRAME_WAIT` has passed. Offscreen there's no DWM: a stand-in
//! records each cloak and uncloak with the window's size then.

use std::cell::RefCell;

use featherplay::memory::FIRST_FRAME_WAIT;
use featherplay::mini;
use featherplay::offscreen;
use featherplay::popup;
use featherplay::snapshot::Scene;
use featherplay::ui::{MiniData, MiniPlayer};
use featherplay_platform::window::Handle;
use slint::ComponentHandle;
use slint::platform::WindowEvent;
use std::time::Duration;

use crate::support::label;

thread_local! {
    /// Each cloak (`true`) and uncloak the stand-in heard.
    static DWM: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
}

fn record(_: Handle, cloaked: bool) -> Result<(), String> {
    DWM.with_borrow_mut(|d| d.push(cloaked));
    Ok(())
}

fn heard() -> Vec<bool> {
    DWM.with_borrow(Clone::clone)
}

fn handle() -> Handle {
    featherplay::shell::stand_in_handle(0x1)
}

/// A song playing and the mini player open, compact, with a stand-in handle and DWM.
fn open() -> (Scene, MiniPlayer) {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();
    popup::cloak_with(record);
    let mini = mini::create(&scene.ctx).expect("mini player");
    mini.global::<MiniData>().set_entered(true);
    mini.show().expect("show");
    mini::own_window_for_tests(handle());
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    assert!(!mini.global::<MiniData>().get_lyrics_open());
    assert!(heard().is_empty(), "cloaked before any resize");
    (scene, mini)
}

/// A WM_PAINT of the mini player's window: the renderer draws it at its size.
fn paint(mini: &MiniPlayer) {
    let w = mini.window();
    popup::painting(w, handle(), &mut || {
        w.take_snapshot().expect("frame");
    });
}

/// The window's size, logical pixels.
fn size(mini: &MiniPlayer) -> (f32, f32) {
    let s = mini.window().size();
    let scale = mini.window().scale_factor();
    (s.width as f32 / scale, s.height as f32 / scale)
}

#[test]
fn switching_to_the_lyrics_and_back_is_cloaked_until_the_first_frame_at_the_new_size() {
    let (_scene, mini) = open();
    for (button, want) in [
        ("Show lyrics", mini::SIZE_LYRICS),
        ("Hide lyrics", mini::SIZE),
    ] {
        label::click(mini.window(), button);
        assert_eq!(size(&mini), want, "{button}: not resized");
        assert_eq!(heard(), [true], "{button}: not cloaked for the resize");
        paint(&mini);
        assert_eq!(
            heard(),
            [true, false],
            "{button}: not shown with its first frame"
        );
        // The wait's timer went with it: nothing more.
        offscreen::advance(FIRST_FRAME_WAIT * 2);
        paint(&mini);
        assert_eq!(heard(), [true, false], "{button}: cloaked again");
        DWM.with_borrow_mut(Vec::clear);
    }
}

#[test]
fn a_mini_player_with_no_frame_at_its_new_size_shows_after_the_wait() {
    let (_scene, mini) = open();
    label::click(mini.window(), "Show lyrics");
    offscreen::advance(FIRST_FRAME_WAIT - Duration::from_millis(10));
    assert_eq!(heard(), [true], "shown before the wait was over");
    offscreen::advance(Duration::from_millis(20));
    assert_eq!(heard(), [true, false], "still cloaked after the wait");
}
