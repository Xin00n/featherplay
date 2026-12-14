//! Last.fm refused featherplay's built-in key (`UiEvent::LastfmKeyRefused`), on Home
//! offscreen with no controller: the test plays its part. The note shows once, with neutral
//! wording, tells the controller it showed, and its primary button opens Settings with
//! the ListenBrainz token dialog; in the tray it waits for the window. Settings' Last.fm row
//! offers Connect with the built-in key, above ListenBrainz, and says "Not sending" only
//! once a key was refused. Each test is its own run (nextest).

use featherplay::app;
use featherplay::controller::{AccountAction, AccountEvent, Action, LastfmStatus, UiEvent};
use featherplay::router::Page;
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, LastfmNote, LastfmState, SettingsData, SettingsDialog};
use slint::ComponentHandle;

use crate::support::{self, click, label};

const TITLE: &str = "Last.fm isn't taking scrobbles";

fn home() -> Scene {
    let scene = Scene::new(1100, 760, true, false).expect("scene");
    scene.ui.show().expect("show");
    scene.open("home").expect("home");
    scene.settle();
    scene
}

/// The controller's two events at a refusal of the built-in key, 23 scrobbles waiting.
fn refused(scene: &Scene) {
    app::on_event(UiEvent::AccountNotice(AccountEvent::LastfmRefused {
        builtin: true,
        waiting: Some(23),
    }));
    app::on_event(UiEvent::LastfmKeyRefused);
    scene.settle();
}

/// How many times the window told the controller it showed the note.
fn acks(scene: &Scene) -> usize {
    scene
        .take_actions()
        .iter()
        .filter(|a| matches!(a, Action::Account(AccountAction::LastfmRefusalShown)))
        .count()
}

#[test]
fn the_note_shows_once_and_use_listenbrainz_opens_the_token_dialog() {
    let scene = home();
    scene.take_actions();
    refused(&scene);
    let note = scene.ui.global::<LastfmNote>();
    assert!(note.get_open(), "the refusal didn't open the note");
    for words in [TITLE, "Add my key", "Not now", "Use ListenBrainz"] {
        assert!(label::shows(&scene, words), "the note lacks {words:?}");
    }
    // No claim about Last.fm's plans.
    let claims = label::shown_where(&scene, |_, l| l.contains(" Pro") || l.contains("subscri"));
    assert!(claims.is_empty(), "the note names Last.fm Pro");
    assert!(label::shows(
        &scene,
        "Last.fm refused featherplay's key, so your scrobbles are kept here for now."
    ));
    assert_eq!(acks(&scene), 1, "the note's showing wasn't told once");

    // Asked again while it's open: the same note, nothing more told.
    refused(&scene);
    assert!(note.get_open());
    assert_eq!(acks(&scene), 0);

    let r = *label::rects(&scene, "Use ListenBrainz")
        .last()
        .expect("button");
    let c = r.center();
    click(&scene, slint::LogicalPosition::new(c.x, c.y));
    scene.settle();
    assert!(!note.get_open(), "Use ListenBrainz didn't close the note");
    assert_eq!(scene.ctx.current_page(), Page::Settings);
    assert_eq!(
        scene.ui.global::<SettingsData>().get_dialog(),
        SettingsDialog::ListenbrainzToken
    );
}

#[test]
fn in_the_tray_the_note_waits_for_the_window() {
    let scene = home();
    scene.take_actions();
    scene.ui.global::<Frame>().set_hidden(true);
    scene.ui.hide().expect("hide");
    refused(&scene);
    let note = scene.ui.global::<LastfmNote>();
    assert!(
        !note.get_open(),
        "the note opened with the window in the tray"
    );
    assert_eq!(acks(&scene), 0, "an unseen note was told as shown");

    scene.ui.global::<Frame>().set_hidden(false);
    scene.ui.show().expect("show");
    featherplay::lastfm_note::window_shown(&scene.ctx);
    scene.settle();
    assert!(note.get_open(), "the note didn't show with the window");
    assert_eq!(acks(&scene), 1);
}

/// Settings at 1100 px with every section made, the build's own Last.fm key in.
fn settings() -> Scene {
    let scene = Scene::new(1100, 4000, true, false).expect("scene");
    scene.ui.show().expect("show");
    scene.open("settings").expect("settings");
    scene
        .ui
        .global::<SettingsData>()
        .set_lastfm_builtin_key(true);
    scene.settle();
    support::settle_settings(&scene);
    scene
}

fn top(scene: &Scene, words: &str) -> f32 {
    label::rects(scene, words)
        .first()
        .unwrap_or_else(|| panic!("nothing shows {words:?}"))
        .origin
        .y
}

#[test]
fn last_fm_offers_connect_and_says_not_sending_only_when_refused() {
    let scene = settings();
    for words in [
        "Connect",
        "API settings…",
        "Scrobble what you play to your Last.fm profile.",
    ] {
        assert!(
            label::shows(&scene, words),
            "the Last.fm row lacks {words:?}"
        );
    }
    assert!(
        top(&scene, "Last.fm") < top(&scene, "ListenBrainz"),
        "Last.fm isn't the first service"
    );
    let not_sending =
        |scene: &Scene| !label::shown_where(scene, |_, l| l.starts_with("Not sending")).is_empty();
    assert!(!not_sending(&scene));

    // Connected: the plain line, the switch, no status line.
    app::on_event(UiEvent::AccountNotice(AccountEvent::Lastfm(
        LastfmStatus::SignedIn,
        None,
    )));
    scene.settle();
    let data = scene.ui.global::<SettingsData>();
    assert_eq!(data.get_lastfm_state(), LastfmState::SignedIn);
    assert!(label::shows(&scene, "Scrobble to Last.fm"));
    assert!(!not_sending(&scene));

    // The built-in key refused: nothing sent, the count waiting.
    refused(&scene);
    scene.ui.global::<LastfmNote>().set_open(false);
    scene.settle();
    assert!(label::shows(
        &scene,
        "Not sending · 23 scrobbles waiting. Last.fm takes them up to 14 days old."
    ));
    assert!(!label::shows(&scene, "Scrobble to Last.fm"));
}
