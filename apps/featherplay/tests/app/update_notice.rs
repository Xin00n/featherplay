//! The update notices in the window (offscreen, fixture data, no request): a newer release
//! puts a banner at the top of About, which follows the updater's state (About's version row
//! formatting is unit-tested in `src/pages/about.rs`). An update's toast waits for a hidden
//! window, says what the banner says, stays ten seconds, and never follows a click in About;
//! a long session checks again when playback resumes, once, if a check is due. The stops'
//! toasts are in `toasts`, the switches in `setting_switches`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use featherplay::app::{self, Ctx, NativeWindow};
use featherplay::controller::UiEvent;
use featherplay::snapshot::Scene;
use featherplay::ui::{AboutData, Frame, Toast, UpdateState};
use featherplay::updates::install::Ready;
use featherplay::updates::{Found, Kind, Notice, Release, Trigger};
use featherplay::{offscreen, pages, updates};
use slint::{ComponentHandle, Rgba8Pixel, SharedPixelBuffer};

fn release() -> Release {
    Release {
        version: "9.2.0".into(),
        url: "https://github.com/candygoogy/featherplay/releases/tag/v9.2.0".into(),
        assets: Vec::new(),
    }
}

fn setup() -> Ready {
    Ready {
        version: "9.2.0".into(),
        file: "featherplay-setup-9.2.0.exe".into(),
        sha256: String::new(),
        signed: true,
    }
}

fn shot(scene: &Scene) -> SharedPixelBuffer<Rgba8Pixel> {
    scene.ui.window().take_snapshot().expect("snapshot")
}

/// A newer release puts a banner at the top of About, a downloaded update offers Restart to
/// update, and About's banner and version row follow every state of the updater.
#[test]
fn about_banner_and_version_row_follow_the_updater() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("about").expect("about");
    scene.settle();
    let about = scene.ui.global::<AboutData>();
    let toast = scene.ui.global::<Toast>();

    assert_eq!(about.get_update_version().as_str(), "", "no banner yet");
    let before = shot(&scene);

    app::on_event(UiEvent::Release(release()));
    scene.settle();
    assert_eq!(about.get_update_version().as_str(), "9.2.0");
    let after = shot(&scene);
    // The banner sits above the logo, so the top of the page changes.
    let width = before.width() as usize;
    let top = |s: &SharedPixelBuffer<Rgba8Pixel>| s.as_slice()[..width * 200].to_vec();
    assert_ne!(top(&before), top(&after), "the banner shows at the top");

    // An older or the same version clears it.
    pages::about::show_update(&scene.ctx, None);
    assert_eq!(about.get_update_version().as_str(), "");

    // A downloaded update offers Restart to update.
    updates::ready_for_snapshot(&scene.ctx);
    app::on_event(UiEvent::Release(release()));
    scene.settle();
    assert!(toast.get_open());
    assert_eq!(
        toast.get_text().as_str(),
        "featherplay 9.2.0 is ready to install"
    );
    assert_eq!(toast.get_action().as_str(), "Restart to update");
    assert_eq!(about.get_update_version().as_str(), "9.2.0");
    assert!(
        about.get_update_state() == UpdateState::Ready,
        "the banner offers Restart to update"
    );

    // Walk through all of About's banner and version-row states.
    updates::set_status(&scene.ctx, |s| {
        *s = updates::Status::default();
        s.running = true;
        s.checking = true;
    });
    scene.settle();
    assert_eq!(about.get_check_line().as_str(), "Checking for updates…");
    assert_eq!(about.get_check_pill().as_str(), "Checking…");
    assert!(about.get_checking());

    updates::set_status(&scene.ctx, |s| {
        s.running = false;
        s.checking = false;
        s.kind = Kind::Installed;
        s.stamp.latest = Some(release());
        s.stamp.ready = Some(setup());
        s.stamp.launched = Some("9.2.0".into());
    });
    assert!(!about.get_checking());
    assert_eq!(
        about.get_update_state(),
        UpdateState::InstallFailed,
        "a failed install says so"
    );
    updates::set_status(&scene.ctx, |s| s.stamp.launched = None);
    assert_eq!(about.get_update_state(), UpdateState::Ready);
    updates::set_status(&scene.ctx, |s| s.restarting = true);
    assert_eq!(about.get_update_state(), UpdateState::Starting);
    updates::set_status(&scene.ctx, |s| {
        s.restarting = false;
        s.launch_failed = true;
        s.stamp.ready = None;
    });
    assert_eq!(about.get_update_state(), UpdateState::CannotInstall);
    updates::set_status(&scene.ctx, |s| {
        s.launch_failed = false;
        s.downloading = true;
    });
    assert_eq!(about.get_update_state(), UpdateState::Downloading);
    updates::set_status(&scene.ctx, |s| {
        s.downloading = false;
        s.stamp
            .fetch_tried("9.2.0", std::time::SystemTime::now(), false);
    });
    assert_eq!(about.get_update_state(), UpdateState::DownloadFailed);
    updates::set_status(&scene.ctx, |s| {
        s.stamp
            .fetch_unverified("9.2.0", std::time::SystemTime::now());
    });
    assert_eq!(about.get_update_state(), UpdateState::Unverified);
    updates::set_status(&scene.ctx, |s| s.kind = Kind::Scoop);
    assert_eq!(about.get_update_state(), UpdateState::Scoop);
    updates::set_status(&scene.ctx, |s| s.kind = Kind::Portable);
    assert_eq!(about.get_update_state(), UpdateState::Get);
}

/// The window's Win32 side: minimised or not.
struct Minimised(Cell<bool>);

impl NativeWindow for Minimised {
    fn minimise(&self) {
        self.0.set(true);
    }

    fn is_minimised(&self) -> bool {
        self.0.get()
    }

    fn bring_forward(&self) {
        self.0.set(false);
    }

    fn animations_enabled(&self) -> bool {
        false
    }
}

fn home() -> Scene {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("home").expect("home");
    scene.settle();
    scene
}

#[test]
fn update_toasts_wait_for_a_visible_window_and_stay_ten_seconds() {
    let scene = home();
    let toast = scene.ui.global::<Toast>();
    offscreen::freeze_clock();

    // Waiting while hidden in the tray.
    scene.ui.global::<Frame>().set_hidden(true);
    updates::tell(&scene.ctx, Notice::Out(release()));
    assert!(!toast.get_open(), "nobody would see it");

    app::show_window(&scene.ctx);
    assert!(toast.get_open(), "shown once the window is back");
    assert_eq!(toast.get_text().as_str(), "featherplay 9.2.0 is out");
    assert_eq!(toast.get_action().as_str(), "Get it");

    // Stays ten seconds (longer than a plain action toast).
    offscreen::advance(Duration::from_secs(6));
    assert!(
        toast.get_open(),
        "a plain action toast would be gone by now"
    );
    offscreen::advance(Duration::from_secs(5));
    assert!(!toast.get_open());

    // Waiting while minimised.
    let window = Rc::new(Minimised(Cell::new(true)));
    scene.ctx.set_native(window.clone());
    updates::tell(&scene.ctx, Notice::Ready("9.2.0".into()));
    assert!(!toast.get_open());

    window.0.set(false);
    updates::window_shown(&scene.ctx);
    assert_eq!(
        toast.get_text().as_str(),
        "featherplay 9.2.0 is ready to install"
    );
    assert_eq!(toast.get_action().as_str(), "Restart to update");
}

#[test]
fn update_finished_toasts_follow_trigger_page_and_error_state() {
    let scene = home();
    let toast = scene.ui.global::<Toast>();
    offscreen::freeze_clock();
    let clear = || {
        offscreen::advance(Duration::from_secs(11));
        assert!(!toast.get_open());
    };

    // A click in About or a startup check ending while About shows never toasts; elsewhere does.
    let announced = || Found {
        newer: Some(release()),
        announce: Some(release()),
        ..Found::default()
    };
    updates::finished(&scene.ctx, Trigger::Manual, &announced());
    assert!(!toast.get_open());
    scene.open("about").expect("about");
    scene.settle();
    updates::finished(&scene.ctx, Trigger::Startup, &announced());
    assert!(!toast.get_open());
    scene.open("home").expect("home");
    scene.settle();
    updates::finished(&scene.ctx, Trigger::Startup, &announced());
    assert!(toast.get_open());
    clear();

    // Unverified update toast leads to About.
    let unverified = Found {
        newer: Some(release()),
        announce: Some(release()),
        unverified: true,
        ..Found::default()
    };
    updates::finished(&scene.ctx, Trigger::Startup, &unverified);
    assert_eq!(
        toast.get_text().as_str(),
        "The update to 9.2.0 couldn't be verified"
    );
    assert_eq!(toast.get_action().as_str(), "View");
    clear();

    // Failed install: daily resume check doesn't repeat it; next startup offers Try again.
    let failed = Found {
        newer: Some(release()),
        ready: Some(setup()),
        failed_install: Some("9.2.0".into()),
        ..Found::default()
    };
    updates::finished(&scene.ctx, Trigger::Resume, &failed);
    assert!(!toast.get_open());
    updates::finished(&scene.ctx, Trigger::Startup, &failed);
    assert_eq!(
        toast.get_text().as_str(),
        "The update to 9.2.0 didn't install"
    );
    assert_eq!(toast.get_action().as_str(), "Try again");
}

thread_local! {
    static RUNS: Cell<u32> = const { Cell::new(0) };
}

fn count_run(_ctx: &Rc<Ctx>, trigger: Trigger) {
    assert_eq!(trigger, Trigger::Resume);
    RUNS.with(|r| r.set(r.get() + 1));
}

#[test]
fn resuming_playback_runs_a_check_once_when_one_is_due() {
    let scene = home();
    scene.sound(false).expect("paused");
    // Not due yet: neither playing again nor the window coming back runs one. The stand-in
    // counts the runs instead of asking GitHub.
    updates::run_with(count_run, updates::now_unix() + 3600);
    scene.sound(true).expect("playing");
    app::show_window(&scene.ctx);
    assert_eq!(RUNS.with(Cell::get), 0, "not due yet");

    // Due now.
    scene.sound(false).expect("paused");
    updates::run_with(count_run, 0);
    scene.sound(true).expect("playing");
    assert_eq!(RUNS.with(Cell::get), 1, "due");
    // Playing on (the position moves), or paused and playing again before it's due: none.
    scene.sound(true).expect("playing");
    scene.sound(false).expect("paused");
    scene.sound(true).expect("playing");
    assert_eq!(RUNS.with(Cell::get), 1, "once, until the run sets the next");
}
