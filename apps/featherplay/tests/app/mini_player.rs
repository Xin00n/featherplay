//! The tray's mini player on the offscreen platform (no window is shown): it mirrors the main
//! window's track and theme, its play button goes through the main window's player, Escape
//! and a lost activation close it, and while it shows nothing in it animates or keeps a
//! timer but the foreground poll. Pinned, it stays open without the activation, closes on
//! its ×, and a press off its controls drags it; the pin lasts for that opening only, and
//! unpinned from behind another window, it closes. Unpinned, it closes once another app
//! comes to the front, but not while the taskbar or the hidden icons' flyout it was opened
//! from is in front (the poll reads an injected foreground). A click or a drag on its
//! progress line seeks, and never drags the window. It opens once its window exists: the
//! chrome first, then the lyrics, or with a plain fade without motion; it closes at once to
//! the rest of the app, its content fading out in place before its window hides. At a song
//! change, its lines stay while they fade out.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use featherplay::controller::{AccountAction, Action, Change};
use featherplay::lyrics::{self, SnapshotLyrics};
use featherplay::mini::{self, Foreground};
use featherplay::offscreen;
use featherplay::pages::settings;
use featherplay::snapshot::Scene;
use featherplay::ui::{LyricsData, LyricsState, MiniData, MiniPlayer, Player, Theme, Toast};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, Rgba8Pixel, SharedPixelBuffer};

use crate::support::{click, far, label, run_for};

fn rgba(c: slint::Color) -> Rgba8Pixel {
    Rgba8Pixel::new(c.red(), c.green(), c.blue(), c.alpha())
}

fn pixel(shot: &SharedPixelBuffer<Rgba8Pixel>, x: u32, y: u32) -> Rgba8Pixel {
    shot.as_slice()[(y * shot.width() + x) as usize]
}

fn open(scene: &Scene) -> MiniPlayer {
    let mini = mini::create(&scene.ctx).expect("mini player");
    // Opened as if its window were already there: settled, no opening to wait for.
    mini.global::<MiniData>().set_entered(true);
    mini.show().expect("show");
    // The offscreen platform has no window handles: a stand-in, as Windows gives one later.
    mini::own_window_for_tests(featherplay::shell::stand_in_handle(0x1));
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    mini.window().take_snapshot().expect("layout");
    mini
}

/// Clicks the pin button (whether currently pinned or unpinned) by accessible label.
fn click_pin(mini: &MiniPlayer) {
    let name = if mini.global::<MiniData>().get_pinned() {
        "Unpin"
    } else {
        "Keep on top"
    };
    label::click(mini.window(), name);
}

/// How many settings the window saved since the last call.
fn settings_saved(scene: &Scene) -> usize {
    scene
        .take_actions()
        .into_iter()
        .filter(|a| matches!(a, Action::Account(AccountAction::Set(_))))
        .count()
}

thread_local! {
    /// The window the injected foreground reader reports.
    static FRONT: RefCell<Option<Foreground>> = const { RefCell::new(None) };
}

/// Puts window `n`, of `class`, in front, as the mini player's poll reads it.
fn in_front((n, class): (u32, &str)) {
    FRONT.set(Some(Foreground {
        window: featherplay::shell::stand_in_handle(n),
        class: class.into(),
    }));
}

fn read_front() -> Option<Foreground> {
    FRONT.with_borrow(Clone::clone)
}

/// The hidden icons' flyout (^) on Windows 11 and another app.
const FLYOUT: (u32, &str) = (0x10, "TopLevelWindowForOverflowXamlIsland");
const OTHER_APP: (u32, &str) = (0x40, "Chrome_WidgetWin_1");

/// Lets one round of the foreground poll run on the frozen clock.
fn poll(scene: &Scene) {
    offscreen::advance(mini::POLL + Duration::from_millis(30));
    scene.settle_once();
    scene.settle();
}

fn lose_activation(mini: &MiniPlayer, scene: &Scene) {
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    scene.settle();
}

fn playing_scene() -> Scene {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();
    scene.take_actions();
    scene
}

/// The progress line: 316 px from x = 12, its middle 90 px down.
const LINE: (f32, f32, f32) = (12.0, 316.0, 90.0);

/// The seeks the window asked for since the last call, oldest first.
fn seeks(scene: &Scene) -> Vec<Duration> {
    scene
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::SeekTo(at) => Some(at),
            _ => None,
        })
        .collect()
}

fn assert_near(at: Duration, fraction: f32, duration: f32) {
    let want = fraction * duration;
    assert!(
        (at.as_secs_f32() - want).abs() <= duration * 0.01,
        "sought {at:?}, not {want} s"
    );
}

#[test]
fn a_click_on_the_mini_players_line_seeks_there() {
    let scene = playing_scene();
    let mini = open(&scene);
    let duration = mini.global::<Player>().get_duration_s();
    assert!(duration > 0.0);

    click(
        mini.window(),
        LogicalPosition::new(LINE.0 + LINE.1 * 0.25, LINE.2),
    );
    scene.settle();
    let sought = seeks(&scene);
    assert_eq!(sought.len(), 1, "{sought:?}");
    assert_near(sought[0], 0.25, duration);
    // The mini player shows the new place at once, as the bar does.
    let own = mini.global::<Player>().get_position_s();
    assert!(
        (own - 0.25 * duration).abs() <= duration * 0.01,
        "at {own} s"
    );
}

#[test]
fn pinned_a_drag_on_the_line_seeks_on_release_and_does_not_move_the_window() {
    let scene = playing_scene();
    let mini = open(&scene);
    let duration = mini.global::<Player>().get_duration_s();
    click_pin(&mini);
    scene.settle();
    scene.take_actions();
    let drags = Rc::new(Cell::new(0));
    let count = drags.clone();
    mini.global::<MiniData>()
        .on_drag(move || count.set(count.get() + 1));

    let w = mini.window();
    let from = LogicalPosition::new(LINE.0 + LINE.1 * 0.3, LINE.2);
    let to = LogicalPosition::new(LINE.0 + LINE.1 * 0.6, LINE.2 + 3.0);
    w.dispatch_event(WindowEvent::PointerMoved { position: from });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button: PointerEventButton::Left,
    });
    w.dispatch_event(WindowEvent::PointerMoved { position: to });
    scene.settle();
    assert!(seeks(&scene).is_empty(), "it sought before the release");
    w.dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    scene.settle();
    let sought = seeks(&scene);
    assert_eq!(sought.len(), 1, "{sought:?}");
    assert_near(sought[0], 0.6, duration);
    assert_eq!(drags.get(), 0, "a drag on the line moved the window");
}

#[test]
fn pinned_mini_player_stays_open_without_the_activation_and_closes_on_its_cross() {
    let scene = playing_scene();
    let mini = open(&scene);
    assert!(!mini.global::<MiniData>().get_pinned());

    click_pin(&mini);
    scene.settle();
    assert!(
        mini.global::<MiniData>().get_pinned(),
        "the pin didn't pin it"
    );
    assert_eq!(settings_saved(&scene), 0, "the pin was saved");

    lose_activation(&mini, &scene);
    assert!(mini::is_open(), "pinned, losing the activation closed it");

    // The tray menu and showing the main window leave a pinned one open too.
    mini::close_unpinned();
    assert!(mini::is_open(), "pinned, the tray menu closed it");

    // The × in the corner closes it.
    mini.window().take_snapshot().expect("pinned layout");
    label::click(mini.window(), "Close");
    scene.settle();
    assert!(!mini::is_open(), "the × didn't close it");
}

#[test]
fn every_mini_player_opens_unpinned_even_when_the_settings_file_says_pinned() {
    // A home of this process's own, with the pin an older version saved.
    let home =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mini-pinned-{}", std::process::id()));
    std::fs::create_dir_all(home.join("config")).expect("config dir");
    std::fs::write(home.join("config/settings.toml"), "mini_pinned = true\n").expect("settings");
    // SAFETY: set before the scene starts any other thread.
    unsafe { std::env::set_var("FEATHERPLAY_HOME", &home) };

    let scene = playing_scene();
    let mini = open(&scene);
    assert!(
        !mini.global::<MiniData>().get_pinned(),
        "it opened pinned from the settings file"
    );

    // Pinned, closed and opened again, it's unpinned.
    click_pin(&mini);
    scene.settle();
    assert!(mini.global::<MiniData>().get_pinned());
    mini.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    scene.settle();
    assert!(!mini::is_open(), "Escape didn't close it");
    drop(mini);
    let mini = open(&scene);
    assert!(
        !mini.global::<MiniData>().get_pinned(),
        "the pin outlived its opening"
    );
}

#[test]
fn unpinned_from_behind_another_window_the_mini_player_closes() {
    let scene = playing_scene();
    let mini = open(&scene);
    click_pin(&mini);
    scene.settle();
    mini.window().take_snapshot().expect("pinned layout");
    lose_activation(&mini, &scene);
    assert!(mini::is_open());

    // The press on the pin is what brings it to the front.
    mini::pressed(true);
    click_pin(&mini);
    scene.settle();
    assert!(!mini::is_open(), "unpinned from behind, it stayed open");
}

#[test]
fn unpinned_in_front_the_mini_player_stays_open_until_it_loses_the_activation() {
    let scene = playing_scene();
    let mini = open(&scene);
    click_pin(&mini);
    scene.settle();
    mini.window().take_snapshot().expect("pinned layout");

    mini::pressed(false);
    click_pin(&mini);
    scene.settle();
    assert!(!mini.global::<MiniData>().get_pinned());
    assert!(mini::is_open(), "unpinned in front, it closed");

    lose_activation(&mini, &scene);
    assert!(
        !mini::is_open(),
        "unpinned, losing the activation didn't close it"
    );
}

#[test]
fn opened_from_the_flyout_the_poll_closes_it_when_another_app_comes_to_the_front() {
    let scene = playing_scene();
    mini::read_foreground_with(read_front);
    in_front(FLYOUT);
    let _mini = open(&scene);
    offscreen::freeze_clock();
    poll(&scene);
    assert!(mini::is_open());

    in_front(OTHER_APP);
    poll(&scene);
    assert!(!mini::is_open(), "another app in front left it open");

    // The click on the tray icon that follows doesn't open it again at once.
    mini::toggle(200, 200);
    assert!(!mini::is_open(), "the tray click reopened it");
}

#[test]
fn the_poll_never_closes_a_pinned_mini_player_and_runs_only_while_unpinned() {
    let scene = playing_scene();
    mini::read_foreground_with(read_front);
    in_front(FLYOUT);
    let mini = open(&scene);
    offscreen::freeze_clock();
    assert!(mini::polls());

    click_pin(&mini);
    scene.settle();
    mini.window().take_snapshot().expect("pinned layout");
    assert!(!mini::polls(), "pinned, the poll still runs");
    in_front(OTHER_APP);
    poll(&scene);
    assert!(mini::is_open(), "pinned, another app in front closed it");

    // Unpinned in front, the poll runs again, from the window in front now.
    mini::pressed(false);
    click_pin(&mini);
    scene.settle();
    assert!(mini::polls(), "unpinned, the poll didn't restart");
    poll(&scene);
    assert!(mini::is_open(), "the window already in front closed it");

    mini.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    scene.settle();
    assert!(!mini::is_open());
}

#[test]
fn pinned_a_press_off_the_controls_drags_the_mini_player() {
    let scene = playing_scene();
    let mini = open(&scene);
    let drags = Rc::new(Cell::new(0));
    let count = drags.clone();
    mini.global::<MiniData>()
        .on_drag(move || count.set(count.get() + 1));

    // Unpinned, nothing drags.
    click(mini.window(), LogicalPosition::new(44.0, 44.0));
    assert_eq!(drags.get(), 0, "unpinned, a press on the cover dragged it");

    click_pin(&mini);
    scene.settle();
    assert_eq!(drags.get(), 0, "the pin's own click dragged it");
    // The cover, and the ground beside the progress line's times.
    click(mini.window(), LogicalPosition::new(44.0, 44.0));
    click(mini.window(), LogicalPosition::new(170.0, 104.0));
    assert_eq!(drags.get(), 2, "a press off the controls didn't drag it");
    // A control is still a control.
    click(mini.window(), LogicalPosition::new(170.0, 136.0));
    assert_eq!(drags.get(), 2, "the play button dragged it");
}

/// One test: the platform can be installed once per process.
#[test]
fn mini_player_mirrors_the_player_and_closes_on_escape_or_lost_activation() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    scene.settle();

    let mini = mini::create(&scene.ctx).expect("mini player");
    mini.global::<MiniData>().set_entered(true);
    mini.show().expect("show");
    mini.window().take_snapshot().expect("first frame");
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    assert!(mini::is_open());

    // The main window's track and state.
    let (main, own) = (scene.ui.global::<Player>(), mini.global::<Player>());
    assert!(own.get_has_track());
    assert_eq!(own.get_title(), main.get_title());
    assert_eq!(own.get_artist(), main.get_artist());
    assert_eq!(own.get_playing(), main.get_playing());
    assert_eq!(own.get_duration_s(), main.get_duration_s());
    assert!(own.get_position_s() > 0.0);

    // Its own theme, the main window's: the ground is the bar's colour, the progress line
    // the accent up to the time played. The line runs across the 12 px padding, 316 px,
    // its middle 90 px down.
    let theme = mini.global::<Theme>();
    assert!(theme.get_dark());
    let shot = mini.window().take_snapshot().expect("snapshot");
    assert_eq!((shot.width(), shot.height()), (340, 170));
    assert_eq!(pixel(&shot, 6, 140), rgba(theme.get_bar()));
    let accent = rgba(theme.get_accent());
    let played = (12..328).filter(|&x| pixel(&shot, x, 90) == accent).count() as f32;
    let expected = 316.0 * own.get_position_s() / own.get_duration_s();
    assert!((played - expected).abs() <= 2.0, "{played} of {expected}");
    // The times either side of it.
    assert!(!own.get_elapsed().is_empty());
    assert_eq!(own.get_total(), main.get_total());

    // Nothing animates or waits on a timer while it rests.
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        mini.window().take_snapshot().expect("snapshot");
    }
    assert!(!mini.window().has_active_animations());

    // Play/pause goes to the main window's player, as the bar's button does.
    let toggled = Rc::new(Cell::new(0));
    let count = toggled.clone();
    main.on_toggle(move || count.set(count.get() + 1));
    // The play button: in the middle of the window, on the controls' row (114 px down, 44
    // px tall).
    click(mini.window(), LogicalPosition::new(170.0, 136.0));
    assert_eq!(toggled.get(), 1);

    // "Not for me", the row's right end, goes the tray's way (the window is on screen: the
    // toast with Undo).
    click(mini.window(), LogicalPosition::new(256.0 + 18.0, 136.0));
    scene.settle();
    assert!(
        scene.ui.global::<Toast>().get_open(),
        "not for me didn't reach the player"
    );

    // Escape closes it.
    mini.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    scene.settle();
    assert!(!mini::is_open(), "Escape didn't close it");
    drop(mini);

    // So does another window taking the activation.
    let mini = open(&scene);
    assert!(mini::is_open());
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    scene.settle();
    assert!(!mini::is_open(), "losing the activation didn't close it");
    drop(mini);

    // Closed, nothing of it is left to wake the loop (the toast's timer aside, which ends:
    // the clock steps past it).
    offscreen::advance(Duration::from_secs(6));
    scene.settle();
    let toast = scene.ui.global::<Toast>();
    assert!(!toast.get_open(), "the toast never closed");
    assert!(
        slint::platform::duration_until_next_timer_update().is_none(),
        "a timer is still armed"
    );
}

/// Steps the frozen event-loop clock forward by `ms` in 10 ms ticks (matching `HANDLE_POLL`).
fn run_timers_for(ms: u64) {
    const STEP: u64 = 10;
    for _ in 0..ms / STEP {
        offscreen::advance(Duration::from_millis(STEP));
    }
    let rem = ms % STEP;
    if rem > 0 {
        offscreen::advance(Duration::from_millis(rem));
    }
}

#[test]
fn waiting_for_a_window_handle_gives_up_and_stays_quiet_once_the_window_is_gone() {
    let scene = playing_scene();
    offscreen::freeze_clock();
    // The offscreen platform never makes a window handle: the wait ends with `gave_up`.
    let mini = mini::create(&scene.ctx).expect("mini player");
    let said = Rc::new(RefCell::new(Vec::new()));
    let (r, g) = (said.clone(), said.clone());
    featherplay::shell::when_handle(
        &mini,
        move |_, _| r.borrow_mut().push("ready"),
        move |_| g.borrow_mut().push("gave up"),
    );
    run_timers_for(500);
    assert!(said.borrow().is_empty(), "it stopped waiting too soon");
    run_timers_for(2000);
    assert_eq!(*said.borrow(), ["gave up"]);

    // A window dropped while its handle is awaited: neither runs.
    let gone = Rc::new(RefCell::new(0));
    let (r, g) = (gone.clone(), gone.clone());
    featherplay::shell::when_handle(
        &mini,
        move |_, _| *r.borrow_mut() += 1,
        move |_| *g.borrow_mut() += 1,
    );
    mini::close();
    drop(mini);
    run_timers_for(2600);
    assert_eq!(*gone.borrow(), 0, "it ran for a window that's gone");
}

/// Alpha-composites `top` over an opaque `base`, as the software renderer blends `Theme.bar-tint`
/// over `Theme.bar`.
fn over_opaque(base: slint::Color, top: slint::Color) -> Rgba8Pixel {
    let a = u16::from(top.alpha());
    let inv = 255 - a;
    let blend = |b: u8, t: u8| ((u16::from(b) * inv + u16::from(t) * a + 127) / 255) as u8;
    Rgba8Pixel::new(
        blend(base.red(), top.red()),
        blend(base.green(), top.green()),
        blend(base.blue(), top.blue()),
        255,
    )
}

#[test]
fn pinned_mini_player_uses_an_opaque_backing_when_unfocused_on_mica_and_mica_alt() {
    let scene = playing_scene();
    let mini = open(&scene);
    click_pin(&mini);
    scene.settle();
    assert!(mini.global::<MiniData>().get_pinned());
    assert!(mini.global::<MiniData>().get_active());

    for (dark, backdrop, name) in [
        (true, 1, "dark Mica"),
        (true, 2, "dark Mica Alt"),
        (false, 1, "light Mica"),
        (false, 2, "light Mica Alt"),
    ] {
        scene.theme(dark);
        scene.settle();
        let theme = mini.global::<Theme>();
        theme.set_backdrop(backdrop);
        assert!(theme.get_follow(), "{name}: cover follow should be active");

        // Focused: translucent over the system backdrop.
        mini.global::<MiniData>().set_active(true);
        scene.settle();
        let active_px = pixel(&mini.window().take_snapshot().expect("active"), 6, 140);
        assert!(
            active_px.a < 255,
            "{name}: focused pixel should be translucent, got {active_px:?}"
        );

        // Unfocused while pinned: settles to the quiet material-matched neutral glass backing
        // with the faint cover tint (not the heavy solid `Theme.bar` / `follow-bar`).
        mini.global::<MiniData>().set_active(false);
        scene.settle();
        let inactive_px = pixel(&mini.window().take_snapshot().expect("inactive"), 6, 140);
        let want = over_opaque(theme.get_popup_inactive(), theme.get_bar_tint());
        assert_eq!(
            inactive_px.a, 255,
            "{name}: unfocused pixel should be opaque, got {inactive_px:?}"
        );
        for (got, exp, ch) in [
            (inactive_px.r, want.r, "r"),
            (inactive_px.g, want.g, "g"),
            (inactive_px.b, want.b, "b"),
        ] {
            assert!(
                got.abs_diff(exp) <= 2,
                "{name}: unfocused {ch} was {got}, expected ~{exp} ({inactive_px:?} vs {want:?})"
            );
        }

        // Focused again: returns to the translucent DWM surface.
        mini.global::<MiniData>().set_active(true);
        scene.settle();
        let back_px = pixel(&mini.window().take_snapshot().expect("refocused"), 6, 140);
        assert!(
            back_px.a < 255,
            "{name}: refocused pixel should be translucent again, got {back_px:?}"
        );
    }
}

/// Steps the frozen clock past `ms` and pumps a few frames so Slint retires finished animations.
fn settle_animations(mini: &MiniPlayer, ms: u64) -> SharedPixelBuffer<Rgba8Pixel> {
    run_timers_for(ms);
    let mut shot = None;
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        shot = Some(mini.window().take_snapshot().expect("snapshot"));
    }
    shot.expect("at least one snapshot")
}

#[test]
fn focus_surface_crossfade_settles_without_leaving_active_animations() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    scene.settle();

    let mini = open(&scene);
    click_pin(&mini);
    scene.settle();
    mini.global::<Theme>().set_backdrop(1);
    offscreen::freeze_clock();
    mini.window().take_snapshot().expect("start");
    let active_px = pixel(&settle_animations(&mini, 800), 6, 140);
    assert!(active_px.a < 255, "active pixel was {active_px:?}");
    assert!(
        !mini.window().has_active_animations(),
        "animations remained active at rest"
    );

    mini.global::<MiniData>().set_active(false);
    mini.window().take_snapshot().expect("fade to opaque");
    assert!(
        mini.window().has_active_animations(),
        "losing focus did not animate the backing"
    );
    let inactive_px = pixel(&settle_animations(&mini, 300), 6, 140);
    assert_eq!(inactive_px.a, 255, "inactive pixel was {inactive_px:?}");
    assert!(
        !mini.window().has_active_animations(),
        "animations remained active after settling unfocused"
    );

    mini.global::<MiniData>().set_active(true);
    mini.window().take_snapshot().expect("fade to translucent");
    assert!(
        mini.window().has_active_animations(),
        "regaining focus did not animate the backing"
    );
    let back_px = pixel(&settle_animations(&mini, 300), 6, 140);
    assert!(back_px.a < 255, "refocused pixel was {back_px:?}");
    assert!(
        !mini.window().has_active_animations(),
        "animations remained active after settling refocused"
    );
}

#[test]
fn frosted_mini_player_tints_with_manual_accent_on_system_backdrop() {
    use featherplay::follow;
    use featherplay_store::Accent;

    let scene = playing_scene();
    let mini = open(&scene);
    click_pin(&mini);
    scene.settle();

    let (teal_dark, teal_light) = follow::preset(Accent::Teal);
    let to_color = |rgb: u32| {
        slint::Color::from_rgb_u8(
            ((rgb >> 16) & 0xFF) as u8,
            ((rgb >> 8) & 0xFF) as u8,
            (rgb & 0xFF) as u8,
        )
    };

    for (dark, backdrop, name) in [
        (true, 1, "dark Mica"),
        (false, 1, "light Mica"),
        (true, 3, "dark Acrylic"),
        (false, 3, "light Acrylic"),
    ] {
        scene.theme(dark);
        scene.settle();
        let theme = mini.global::<Theme>();
        theme.set_frosted(true);
        theme.set_backdrop(backdrop);
        theme.set_follow(false);
        theme.set_preset_dark(to_color(teal_dark));
        theme.set_preset_light(to_color(teal_light));
        mini.global::<MiniData>().set_active(true);
        scene.settle();

        let tint = theme.get_bar_tint();
        assert!(
            tint.alpha() >= 30,
            "{name}: frosted manual accent bar-tint alpha was {}",
            tint.alpha()
        );
        let active_px = pixel(&mini.window().take_snapshot().expect("active"), 6, 140);
        assert!(
            active_px.a < 255,
            "{name}: focused frosted mini player should stay translucent, got {active_px:?}"
        );
        assert!(
            active_px.g > active_px.r && active_px.b > active_px.r,
            "{name}: expected manual Teal tint in focused pixel, got {active_px:?}"
        );

        // Pinned & unfocused: settles to opaque backing tinted with the manual accent.
        mini.global::<MiniData>().set_active(false);
        scene.settle();
        let inactive_px = pixel(&mini.window().take_snapshot().expect("inactive"), 6, 140);
        let want = over_opaque(theme.get_popup_inactive(), tint);
        assert_eq!(
            inactive_px.a, 255,
            "{name}: unfocused pixel should be opaque, got {inactive_px:?}"
        );
        for (got, exp, ch) in [
            (inactive_px.r, want.r, "r"),
            (inactive_px.g, want.g, "g"),
            (inactive_px.b, want.b, "b"),
        ] {
            assert!(
                got.abs_diff(exp) <= 2,
                "{name}: unfocused {ch} was {got}, expected ~{exp} ({inactive_px:?} vs {want:?})"
            );
        }
    }
}

#[test]
fn compact_mini_player_leaves_lyrics_idle_and_toggling_persists_without_main_live() {
    let scene = playing_scene();
    let main_lyrics = scene.ui.global::<LyricsData>();
    let before_lookups = lyrics::lookups();

    let mini = open(&scene);
    assert!(!mini.global::<MiniData>().get_lyrics_open());
    assert!(
        !main_lyrics.get_mini(),
        "compact mode turned LyricsData.mini on"
    );
    assert!(
        !main_lyrics.get_on_screen(),
        "compact mode activated LyricsWatch.live"
    );
    assert_eq!(
        lyrics::lookups(),
        before_lookups,
        "compact mode started a lyrics lookup"
    );
    let shot = mini.window().take_snapshot().expect("compact");
    assert_eq!((shot.width(), shot.height()), (340, 170));

    // Expanding activates LyricsData.mini, decorations-on-screen (for romaji/translation/words)
    // and saves the setting.
    label::click(mini.window(), "Show lyrics");
    scene.settle();
    assert!(mini.global::<MiniData>().get_lyrics_open());
    assert!(main_lyrics.get_mini());
    assert!(main_lyrics.get_on_screen());
    assert!(
        main_lyrics.get_decorations_on_screen(),
        "mini lyrics should activate decorations-on-screen for romaji, translation and word timing"
    );
    assert!(settings::mini_lyrics());
    assert!(scene.take_actions().iter().any(|a| matches!(
        a,
        Action::Account(AccountAction::Set(Change::MiniLyrics(true)))
    )));
    let shot = mini.window().take_snapshot().expect("expanded");
    assert_eq!((shot.width(), shot.height()), (368, 332));

    // Closing clears LyricsData.mini, decorations-on-screen and mirrored models immediately.
    mini::close();
    scene.settle();
    assert_eq!(mini.global::<LyricsData>().get_lines().row_count(), 0);
    assert_eq!(mini.global::<LyricsData>().get_word_lines().row_count(), 0);
    assert_eq!(mini.global::<LyricsData>().get_decorations().row_count(), 0);
    drop(mini);
    assert!(!main_lyrics.get_mini(), "close left LyricsData.mini on");
    assert!(
        !main_lyrics.get_decorations_on_screen(),
        "close left decorations-on-screen on"
    );
    assert!(
        !main_lyrics.get_on_screen(),
        "close left LyricsWatch.live on"
    );

    // Reopening remembers expanded mode.
    let mini = open(&scene);
    assert!(mini.global::<MiniData>().get_lyrics_open());
    assert!(main_lyrics.get_mini());
    let shot = mini.window().take_snapshot().expect("reopened expanded");
    assert_eq!((shot.width(), shot.height()), (368, 332));

    // Collapsing back to compact clears LyricsData.mini, decorations-on-screen and models.
    label::click(mini.window(), "Hide lyrics");
    scene.settle();
    assert!(!mini.global::<MiniData>().get_lyrics_open());
    assert_eq!(mini.global::<LyricsData>().get_lines().row_count(), 0);
    assert_eq!(mini.global::<LyricsData>().get_word_lines().row_count(), 0);
    assert_eq!(mini.global::<LyricsData>().get_decorations().row_count(), 0);
    assert!(!main_lyrics.get_mini());
    assert!(!main_lyrics.get_decorations_on_screen());
    assert!(!main_lyrics.get_on_screen());
    assert!(!settings::mini_lyrics());
    assert!(scene.take_actions().iter().any(|a| matches!(
        a,
        Action::Account(AccountAction::Set(Change::MiniLyrics(false)))
    )));
    let shot = mini.window().take_snapshot().expect("collapsed");
    assert_eq!((shot.width(), shot.height()), (340, 170));
}

#[test]
fn expanded_mini_player_shows_synced_lines_and_click_seeks() {
    let scene = playing_scene();
    lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::Synced);
    scene.settle();

    let mini = mini::create_for_snapshot(&scene.ctx, true).expect("mini lyrics");
    mini.show().expect("show");
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    mini.window().take_snapshot().expect("layout");

    let data = mini.global::<LyricsData>();
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(!data.get_in_instrumental());
    let cur = usize::try_from(data.get_current()).expect("active line index");
    let lines = data.get_lines();
    assert!(
        lines.row_count() > cur + 1,
        "expected upcoming synced lines"
    );
    let next_text = ((cur + 1)..lines.row_count())
        .filter_map(|i| lines.row_data(i))
        .find(|s| !s.is_empty())
        .expect("expected a non-empty upcoming lyric line")
        .to_string();

    scene.take_actions();
    label::click(mini.window(), &next_text);
    scene.settle();
    let sought = seeks(&scene);
    assert_eq!(
        sought.len(),
        1,
        "clicking a lyric line did not seek: {sought:?}"
    );
}

#[test]
fn mini_player_line_zero_starts_at_top_and_line_changes_animate() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::Synced);
    let main_lyrics = scene.ui.global::<LyricsData>();
    scene.settle();

    let mini = mini::create_for_snapshot(&scene.ctx, true).expect("mini lyrics");
    mini.show().expect("show");
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    // Move to line 0 after opening so `LyricsWatch.live` has already settled.
    main_lyrics.set_current(0);
    mini::lyrics_changed(&scene.ctx);
    scene.settle();
    offscreen::freeze_clock();
    mini.window().take_snapshot().expect("line 0 layout");
    settle_animations(&mini, 600);
    assert!(
        !mini.window().has_active_animations(),
        "animations lingered at rest on line 0"
    );

    // Line 0 must start right at the top of the stage (y ~ 48 px, no blank void above it).
    let line0 = mini
        .global::<LyricsData>()
        .get_lines()
        .row_data(0)
        .expect("line 0")
        .to_string();
    let center = label::centre(mini.window(), &line0);
    assert!(
        center.y < 80.0,
        "line 0 started too low ({} px), leaving blank void at the top",
        center.y
    );

    // Advancing the active line runs smooth colour/scale/scroll animations and settles cleanly.
    main_lyrics.set_current(1);
    mini::lyrics_changed(&scene.ctx);
    mini.window().take_snapshot().expect("advance to line 1");
    assert!(
        mini.window().has_active_animations(),
        "advancing from line 0 to line 1 did not animate"
    );
    settle_animations(&mini, 700);
    assert!(
        !mini.window().has_active_animations(),
        "animations remained active after settling on line 1"
    );
}

#[test]
fn mini_player_applies_word_timing_romanization_translation_and_effects() {
    let scene = playing_scene();
    lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::EnrichedWords);
    let main_lyrics = scene.ui.global::<LyricsData>();
    main_lyrics.set_effects(true);
    scene.settle();

    let mini = mini::create_for_snapshot(&scene.ctx, true).expect("mini enriched");
    mini.show().expect("show");
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    mini.window().take_snapshot().expect("enriched layout");

    let data = mini.global::<LyricsData>();
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(
        data.get_word_lines().row_count() > 0,
        "word-lines not mirrored"
    );
    assert!(
        data.get_decorations().row_count() > 0,
        "decorations not mirrored"
    );
    assert!(data.get_romanization_on(), "romanization-on not mirrored");
    assert!(data.get_translation_on(), "translation-on not mirrored");
    assert!(data.get_effects(), "lyrics effects not mirrored");

    // With the sound on, the words' clock ticks for the mini player alone (the main window
    // shows Home) and its progress reaches the mini player's line being sung.
    lyrics::run_after_snapshot(&scene.ctx);
    scene.sound(true).expect("playing");
    scene.settle();
    offscreen::freeze_clock();
    let before = data.get_progress();
    for _ in 0..30 {
        offscreen::advance(Duration::from_millis(16));
        scene.settle_once();
    }
    let after = data.get_progress();
    assert!(
        after > before + 300,
        "the words' clock didn't move the mini player's progress ({before} to {after} ms)"
    );
    assert_eq!(after, main_lyrics.get_progress());
    scene.sound(false).expect("paused");
    scene.settle();

    // Toggling LyricsData.effects updates the open mini player live via backdrop_changed.
    main_lyrics.set_effects(false);
    mini::backdrop_changed();
    assert!(!data.get_effects());
}

#[test]
fn disabling_show_lyrics_hides_toggle_and_collapses_open_mini_player() {
    let scene = playing_scene();
    let mini = open(&scene);
    label::click(mini.window(), "Show lyrics");
    scene.settle();
    assert!(mini.global::<MiniData>().get_lyrics_open());
    assert!(settings::mini_lyrics());

    // Turning Settings > "Show lyrics" off collapses the open mini player without losing the pref.
    lyrics::on_changed(&scene.ctx, false);
    scene.settle();
    let data = mini.global::<MiniData>();
    assert!(!data.get_lyrics_offered());
    assert!(!data.get_lyrics_open());
    assert!(!scene.ui.global::<LyricsData>().get_mini());
    assert!(
        settings::mini_lyrics(),
        "Show lyrics off should not clobber the saved mini_lyrics preference"
    );
    let shot = mini.window().take_snapshot().expect("collapsed after off");
    assert_eq!((shot.width(), shot.height()), (340, 170));
}

#[test]
fn enriched_mini_player_advancing_lines_glides_smoothly_without_snapping() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::EnrichedWords);
    let main_lyrics = scene.ui.global::<LyricsData>();
    main_lyrics.set_effects(true);
    scene.settle();

    let mini = mini::create_for_snapshot(&scene.ctx, true).expect("mini enriched");
    mini.show().expect("show");
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    main_lyrics.set_current(4);
    mini::lyrics_changed(&scene.ctx);
    scene.settle();
    offscreen::freeze_clock();
    mini.window().take_snapshot().expect("line 4 layout");
    settle_animations(&mini, 800);
    assert!(
        !mini.window().has_active_animations(),
        "animations still running before advancing line"
    );
    assert!(mini.global::<LyricsData>().get_romanization_on());
    assert!(mini.global::<LyricsData>().get_translation_on());

    let before = mini.window().take_snapshot().expect("before line advance");

    // Advance from line 4 to line 5 with active-only 3-line extras enabled.
    main_lyrics.set_current(5);
    mini::lyrics_changed(&scene.ctx);
    mini.window().take_snapshot().expect("t=0 advance");
    assert!(
        mini.window().has_active_animations(),
        "advancing enriched mini-player line did not start animations"
    );

    // Sample mid-glide (128 ms): must differ from both before and settled frames (not a snap).
    settle_animations(&mini, 128);
    assert!(
        mini.window().has_active_animations(),
        "glide animations terminated too early at 128 ms"
    );
    let mid = mini.window().take_snapshot().expect("mid-glide frame");

    settle_animations(&mini, 800);
    assert!(
        !mini.window().has_active_animations(),
        "animations remained active after settling on line 5"
    );
    let after = mini.window().take_snapshot().expect("settled line 5");

    let diff_stage = |a: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
                      b: &slint::SharedPixelBuffer<slint::Rgba8Pixel>| {
        let mut changed = 0usize;
        for y in 44..220u32 {
            for x in 8..360u32 {
                let i = (y * a.width() + x) as usize;
                let pa = a.as_slice()[i];
                let pb = b.as_slice()[i];
                if pa.r.abs_diff(pb.r) > 4 || pa.g.abs_diff(pb.g) > 4 || pa.b.abs_diff(pb.b) > 4 {
                    changed += 1;
                }
            }
        }
        changed
    };
    let mid_vs_before = diff_stage(&mid, &before);
    let mid_vs_after = diff_stage(&mid, &after);
    assert!(
        mid_vs_before > 300,
        "mid-glide frame barely moved from before ({mid_vs_before} px)"
    );
    assert!(
        mid_vs_after > 300,
        "enriched mini-player line snapped instead of gliding smoothly ({mid_vs_after} px diff from settled)"
    );
}

/// A new line in the mini player's lyrics lands in the same place with motion off as after its
/// glide with motion on, whichever of the two lines' change handlers runs first.
#[test]
fn a_mini_lyrics_line_lands_in_one_place_with_or_without_motion() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::Enriched);
    scene.settle();
    let mini = mini::create_for_snapshot(&scene.ctx, true).expect("mini enriched");
    mini.show().expect("show");
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    offscreen::freeze_clock();
    let main_lyrics = scene.ui.global::<LyricsData>();
    let landed = |n: usize| {
        main_lyrics.set_current(n as i32);
        mini::lyrics_changed(&scene.ctx);
        settle_animations(&mini, 900);
        let text = mini
            .global::<LyricsData>()
            .get_lines()
            .row_data(n)
            .expect("the line");
        label::rects(mini.window(), &text)
            .first()
            .unwrap_or_else(|| panic!("line {n} doesn't show"))
            .origin
            .y
    };
    landed(3);
    let glided = landed(4);
    mini.global::<Theme>().set_motion(false);
    landed(3);
    let at_once = landed(4);
    assert!(
        (glided - at_once).abs() < 0.5,
        "line 4 landed at {glided} after its glide, at {at_once} without motion"
    );
}

/// The pixels inside `r` that are another colour altogether in `b` than in `a`.
fn changed_in(
    a: &SharedPixelBuffer<Rgba8Pixel>,
    b: &SharedPixelBuffer<Rgba8Pixel>,
    r: label::LogicalRect,
) -> usize {
    let (x0, y0) = (r.min_x().max(0.0) as u32, r.min_y().max(0.0) as u32);
    let x1 = (r.max_x() as u32).min(a.width());
    let y1 = (r.max_y() as u32).min(a.height());
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let (p, q) = (pixel(a, x, y), pixel(b, x, y));
            far([p.r, p.g, p.b, p.a], [q.r, q.g, q.b, q.a])
        })
        .count()
}

/// At a song change, the mini player's lines stay drawn while their layer fades out, as the
/// next song's lookup starts: they were dropped in its first frame.
#[test]
fn at_a_song_change_the_mini_players_lines_fade_out() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::Synced);
    scene.settle();
    let mini = mini::create_for_snapshot(&scene.ctx, true).expect("mini lyrics");
    mini.show().expect("show");
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    offscreen::freeze_clock();
    let rest = settle_animations(&mini, 900);
    let (line, _) = sung_and_play(&mini);
    let r = label::rects(mini.window(), &line)[0];

    scene
        .ui
        .global::<LyricsData>()
        .set_state(LyricsState::Loading);
    mini::lyrics_changed(&scene.ctx);
    run_for(mini.window(), 48);
    let partway = mini.window().take_snapshot().expect("partway");
    assert!(
        !label::rects(mini.window(), &line).is_empty(),
        "the sung line went in the fade's first frames"
    );
    let gone = settle_animations(&mini, 600);
    let ink = changed_in(&gone, &rest, r);
    let left = changed_in(&gone, &partway, r);
    assert!(ink > 50, "the sung line didn't go ({ink} px)");
    assert!(
        left * 4 > ink,
        "the sung line popped out: {left} of its {ink} px drawn partway through the fade"
    );
}

/// The expanded mini player as the tray opens it, before its window exists: created and
/// shown, not entered yet, on the frozen clock.
fn opening_expanded(motion: bool) -> (Scene, MiniPlayer) {
    // Not still: motion plays.
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.ui.global::<Theme>().set_motion(motion);
    lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::Synced);
    settings::set_mini_lyrics(&scene.ctx, true);
    scene.settle();
    let mini = mini::create(&scene.ctx).expect("mini player");
    mini.global::<Theme>().set_motion(motion);
    mini.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    mini.window().take_snapshot().expect("layout");
    assert!(!mini.global::<MiniData>().get_entered());
    (scene, mini)
}

/// The top of the first element labelled `name`, in the window.
fn top_of(mini: &MiniPlayer, name: &str) -> f32 {
    label::rects(mini.window(), name)
        .first()
        .unwrap_or_else(|| panic!("nothing says {name:?}"))
        .origin
        .y
}

/// The line being sung, and the play button's label.
fn sung_and_play(mini: &MiniPlayer) -> (String, &'static str) {
    let data = mini.global::<LyricsData>();
    let current = usize::try_from(data.get_current()).expect("a line is sung");
    let line = data.get_lines().row_data(current).expect("the line");
    let play = if mini.global::<Player>().get_playing() {
        "Pause"
    } else {
        "Play"
    };
    (line.to_string(), play)
}

/// Whether the play button's middle shows anything but the window's ground.
fn play_drawn(mini: &MiniPlayer, play: &str) -> bool {
    let shot = mini.window().take_snapshot().expect("snapshot");
    let c = label::centre(mini.window(), play);
    pixel(&shot, c.x as u32, c.y as u32) != pixel(&shot, 4, 300)
}

#[test]
fn the_mini_player_opens_its_chrome_then_its_lyrics_once_the_window_exists() {
    let (_scene, mini) = opening_expanded(true);
    let (line, play) = sung_and_play(&mini);
    assert!(
        !play_drawn(&mini, play),
        "the controls showed before the window existed"
    );
    let next_from = top_of(&mini, "Next");
    let line_from = top_of(&mini, &line);

    mini.global::<MiniData>().set_entered(true);
    mini.window().take_snapshot().expect("entered");
    assert!(mini.window().has_active_animations(), "nothing opened");
    // 50 ms in: the chrome is on its way, the stage waits its 60 ms.
    offscreen::advance(Duration::from_millis(50));
    mini.window().take_snapshot().expect("50 ms");
    let next_mid = top_of(&mini, "Next");
    assert!(
        next_mid < next_from && next_mid > next_from - 4.0,
        "the chrome was at {next_mid} 50 ms in, from {next_from}"
    );
    assert_eq!(
        top_of(&mini, &line),
        line_from,
        "the lyrics moved before the chrome's head start"
    );

    settle_animations(&mini, 400);
    assert!(
        !mini.window().has_active_animations(),
        "the opening still ran when settled"
    );
    assert!(play_drawn(&mini, play), "the controls never showed");
    let nudge = next_from - top_of(&mini, "Next");
    let rise = line_from - top_of(&mini, &line);
    assert!((nudge - 4.0).abs() < 0.01, "the chrome came up {nudge} px");
    assert!((rise - 8.0).abs() < 0.01, "the lyrics came up {rise} px");
}

#[test]
fn without_motion_the_mini_player_opens_with_a_plain_fade() {
    let (_scene, mini) = opening_expanded(false);
    let (line, play) = sung_and_play(&mini);
    let next_from = top_of(&mini, "Next");
    let line_from = top_of(&mini, &line);

    mini.global::<MiniData>().set_entered(true);
    mini.window().take_snapshot().expect("entered");
    offscreen::advance(Duration::from_millis(60));
    mini.window().take_snapshot().expect("60 ms");
    assert!(mini.window().has_active_animations(), "nothing faded in");
    assert_eq!(top_of(&mini, "Next"), next_from, "the chrome moved");
    assert_eq!(top_of(&mini, &line), line_from, "the lyrics moved");

    settle_animations(&mini, 200);
    assert!(
        !mini.window().has_active_animations(),
        "the fade still ran at 200 ms"
    );
    assert!(play_drawn(&mini, play), "the controls never showed");
    assert_eq!(top_of(&mini, "Next"), next_from, "the chrome moved");
}

/// The expanded mini player, opened and settled, with the play button's middle, its colour
/// there and the window's ground at rest.
fn opened_expanded(motion: bool) -> (Scene, MiniPlayer, LogicalPosition, Rgba8Pixel, Rgba8Pixel) {
    let (scene, mini) = opening_expanded(motion);
    mini.global::<MiniData>().set_entered(true);
    let shot = settle_animations(&mini, 400);
    let (_, play) = sung_and_play(&mini);
    let c = label::centre(mini.window(), play);
    let drawn = pixel(&shot, c.x as u32, c.y as u32);
    let ground = pixel(&shot, 4, 300);
    assert_ne!(drawn, ground, "the controls never showed");
    (scene, mini, c, drawn, ground)
}

/// The colour at the play button's middle `c`, `ms` on (its label and the lyrics go as the
/// mini player closes).
fn play_after(mini: &MiniPlayer, c: LogicalPosition, ms: u64) -> Rgba8Pixel {
    offscreen::advance(Duration::from_millis(ms));
    let shot = mini.window().take_snapshot().expect("snapshot");
    pixel(&shot, c.x as u32, c.y as u32)
}

#[test]
fn the_mini_player_fades_out_in_place_as_it_closes_then_its_window_hides() {
    let (_scene, mini, play, drawn, ground) = opened_expanded(true);
    let next_at = top_of(&mini, "Next");

    mini::close();
    assert!(!mini::is_open(), "closed, it still counted as open");
    assert!(
        mini.window().is_visible(),
        "the window hid before its content faded"
    );
    mini.window().take_snapshot().expect("closing");
    let mid = play_after(&mini, play, 20);
    assert!(
        mid != drawn && mid != ground,
        "20 ms in, the controls weren't fading ({mid:?}, from {drawn:?} to {ground:?})"
    );
    assert_eq!(
        top_of(&mini, "Next"),
        next_at,
        "the chrome moved as it faded"
    );

    // `t-fast` is 140 ms with motion: 130 ms in, then 150.
    run_timers_for(110);
    assert!(
        mini.window().is_visible(),
        "the window hid before the fade ended"
    );
    run_timers_for(20);
    assert!(
        !mini.window().is_visible(),
        "the window still showed after the fade"
    );
}

#[test]
fn a_mini_player_opened_while_the_last_fades_out_leaves_one_window() {
    // Without motion the fade stays, shorter (100 ms).
    let (scene, old, play, drawn, _) = opened_expanded(false);
    mini::close();
    old.window().take_snapshot().expect("closing");
    assert_ne!(
        play_after(&old, play, 20),
        drawn,
        "without motion, nothing faded"
    );

    let new = mini::create(&scene.ctx).expect("mini player");
    assert!(
        !old.window().is_visible(),
        "the last mini player still showed"
    );
    new.show().expect("show");
    assert!(mini::is_open());
    // The old fade's end touches nothing of the new one's.
    run_timers_for(200);
    assert!(
        mini::is_open(),
        "the old fade's end closed the new mini player"
    );
    assert!(
        new.window().is_visible(),
        "the old fade's end hid the new mini player"
    );
}
