//! "Not for me" in the window (offscreen, no window is shown): the thumbs-down shows the
//! toast with Undo, Undo closes it, and on a song shown disliked it toggles the dislike off
//! without a toast. What the actions do to the player is in `src/not_for_me.rs`. Also any
//! toast's button: it runs its action once, then closes.

use std::cell::Cell;
use std::rc::Rc;

use featherplay::snapshot::Scene;
use featherplay::ui::{Player, Toast};
use featherplay::{song_menu, toast};
use featherplay_core::model::{LikeStatus, TrackId};
use slint::ComponentHandle;

#[test]
fn not_for_me_toast_toggle_and_action_button() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();

    // First press shows the toast with Undo, and Undo closes it.
    let player = scene.ui.global::<Player>();
    let shown = scene.ui.global::<Toast>();
    assert!(player.get_has_track());
    player.invoke_not_for_me();
    assert!(shown.get_open());
    assert_eq!(shown.get_text().as_str(), "Marked as not for me");
    assert_eq!(shown.get_action().as_str(), "Undo");
    assert!(!player.get_liked(), "the heart shows no like after Dislike");

    shown.invoke_action_clicked();
    assert!(!shown.get_open());

    // On a song it shows disliked, the thumbs-down is a toggle: the press takes the dislike
    // off at once, with no toast, and the song stays.
    let id = player.get_track_id();
    song_menu::show_rating(
        &scene.ctx,
        &TrackId(id.as_str().into()),
        LikeStatus::Dislike,
    );
    assert!(player.get_disliked());
    player.invoke_not_for_me();
    assert!(
        !player.get_disliked(),
        "the thumbs-down still shows the dislike"
    );
    assert!(!player.get_liked());
    assert!(!shown.get_open(), "a toast for taking it off");
    assert_eq!(player.get_track_id(), id, "the song was skipped");

    // "Restart to update", "Undo", "View", "Sign in": the button runs what it says, once, and
    // the toast closes.
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    toast::show_with(
        &scene.ctx,
        "featherplay 9.9.9 is ready to install",
        "Restart to update",
        move |_| {
            r.set(r.get() + 1);
        },
    );
    assert!(shown.get_open());
    shown.invoke_action_clicked();
    assert_eq!(ran.get(), 1, "the button didn't run its action");
    assert!(!shown.get_open(), "the toast stayed open");
    shown.invoke_action_clicked();
    assert_eq!(ran.get(), 1, "a second click ran it again");
}
