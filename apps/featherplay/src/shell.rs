//! The Windows integrations on the UI thread: media controls (SMTC) and taskbar thumb
//! buttons on the main window's handle, plus the tray icon and the global hotkeys.
//!
//! Everything here runs on the main thread inside Slint's event loop. Other threads reach
//! it only through `slint::invoke_from_event_loop` (see `quit`).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use featherplay_integrations::{Hotkeys, NowPlaying, Sender, UiCommand, tray_tooltip};
use featherplay_platform::media_controls::{MediaControls, MediaState};
use featherplay_platform::taskbar::TaskbarButtons;
use featherplay_platform::tray::{MenuState, Tray, TrayChoice, TrayEvent};
use featherplay_platform::window::Handle;
use featherplay_platform::{Feature, supports};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::app::{self, Ctx};
use crate::controller::SleepAction;
use crate::pages::settings;
use crate::sleep;
use crate::ui::Player;

/// How often to look for the window handle, which exists once the event loop has started.
const HANDLE_POLL: Duration = Duration::from_millis(10);

#[derive(Default)]
struct Integrations {
    smtc: Option<MediaControls>,
    taskbar: Option<TaskbarButtons>,
    tray: Option<Tray>,
    hotkeys: Option<Hotkeys>,
    /// For re-registering the hotkeys from Settings (`set_hotkeys`).
    tx: Option<Sender<UiCommand>>,
    /// The latest state, kept for the window-bound parts if it arrives before the handle,
    /// and to skip updates that change nothing.
    last: Option<NowPlaying>,
    /// Nothing to play (`idle`): the tray's hover text is the app's name.
    idle: bool,
    poll: Option<Rc<Timer>>,
    /// The tray icon has been asked for (`make_tray`), made or not.
    tray_asked: bool,
}

thread_local! {
    static INTEGRATIONS: RefCell<Option<Integrations>> = const { RefCell::new(None) };
    /// The tray icon waits for the main window's first frame (`drawing`).
    static TRAY_WAITS: Cell<bool> = const { Cell::new(false) };
    /// What `after_queued` holds, oldest first.
    static AFTER_QUEUED: RefCell<VecDeque<Box<dyn FnOnce()>>> = const { RefCell::new(VecDeque::new()) };
}

/// Runs `f` on the UI thread once the event loop has run what other threads and tasks posted
/// to it before (`slint::invoke_from_event_loop`), in the order asked. A timer would run it
/// sooner: Slint runs the due timers after each posted closure. Without a running event loop
/// it runs at once.
pub fn after_queued(f: impl FnOnce() + 'static) {
    AFTER_QUEUED.with_borrow_mut(|q| q.push_back(Box::new(f)));
    let posted = slint::invoke_from_event_loop(|| {
        if let Some(f) = AFTER_QUEUED.with_borrow_mut(VecDeque::pop_front) {
            f();
        }
    });
    if posted.is_err()
        && let Some(f) = AFTER_QUEUED.with_borrow_mut(VecDeque::pop_back)
    {
        f();
    }
}

/// The latest a tray icon waiting for the window's first frame is made, should none come.
const TRAY_LATEST: Duration = Duration::from_secs(1);

/// Adds the hotkeys now, and the tray icon now (`tray_now`) or once the main window has drawn
/// its first frame (`drawing`): ~4.5 ms, mostly Explorer's, that the first frame no longer
/// waits for. Calls `on_handle` once `find_handle` returns the window's handle, then attaches
/// the media controls and thumb buttons after what `on_handle` queued (`after_queued`: the
/// window's showing) so synchronous COM/WinRT setup doesn't stall showing the window. (The
/// winit window is created after the event loop starts, so it is polled for.)
pub fn start(
    find_handle: impl Fn() -> Option<Handle> + 'static,
    tx: Sender<UiCommand>,
    hotkeys: Option<featherplay_store::Hotkeys>,
    tray_now: bool,
    on_handle: impl FnOnce(Handle) + 'static,
) {
    let mut it = Integrations {
        tx: Some(tx.clone()),
        ..Default::default()
    };
    match &hotkeys {
        None => log!("hotkeys: none set"),
        // Wayland: an app can't hear keys pressed in other apps.
        Some(_) if !supports(Feature::GlobalHotkeys) => log!("hotkeys: not on this desktop"),
        Some(cfg) => {
            let t = Instant::now();
            match Hotkeys::register(cfg, tx.clone()) {
                Ok(h) => {
                    log!("hotkeys registered ({})", ms(t));
                    it.hotkeys = Some(h);
                }
                Err(e) => log!("hotkeys: {e}"),
            }
        }
    }

    let poll = Rc::new(Timer::default());
    let weak_poll = Rc::downgrade(&poll);
    let mut on_handle = Some(on_handle);
    poll.start(TimerMode::Repeated, HANDLE_POLL, move || {
        let Some(window) = find_handle() else {
            return;
        };
        if let Some(p) = weak_poll.upgrade() {
            p.stop();
        }
        if let Some(f) = on_handle.take() {
            f(window);
        }
        let tx = tx.clone();
        after_queued(move || attach(window, tx));
    });
    it.poll = Some(poll);
    INTEGRATIONS.with(|i| *i.borrow_mut() = Some(it));
    if tray_now {
        make_tray();
    } else {
        TRAY_WAITS.set(true);
        Timer::single_shot(TRAY_LATEST, make_tray);
    }
}

/// The main window is about to draw a frame (its `RedrawRequested`): a tray icon waiting for
/// the first one is made on the event loop's next turn, after it.
pub fn drawing() {
    if TRAY_WAITS.replace(false) {
        Timer::single_shot(Duration::ZERO, make_tray);
    }
}

/// Makes the tray icon, once, with the hover text and the menu of the player as it is now (a
/// state may have come before it).
fn make_tray() {
    TRAY_WAITS.set(false);
    let asked = INTEGRATIONS.with_borrow_mut(|i| {
        let it = i.as_mut()?;
        if std::mem::replace(&mut it.tray_asked, true) {
            return None;
        }
        let tip = match it.last.as_ref().filter(|_| !it.idle) {
            Some(np) => tray_tooltip(Some(np), np.position),
            None => tray_tooltip(None, Duration::ZERO),
        };
        Some((it.tx.clone()?, tip))
    });
    let Some((tx, tip)) = asked else { return };
    let t = Instant::now();
    // The tray's window procedure calls this on this thread; the event is handled on the
    // event loop's next turn, outside that procedure. A double click goes straight to the
    // controller, which brings back a window hidden to the tray.
    let on_tray = move |ev: TrayEvent| {
        if ev == TrayEvent::DoubleClick {
            let _ = tx.send(UiCommand::Show);
            return;
        }
        let _ = slint::invoke_from_event_loop(move || tray_event(ev));
    };
    match Tray::new(&tip, on_tray) {
        Ok(tray) => {
            log!("tray icon created ({})", ms(t));
            // muda keeps one menu-event handler per process; the tray's choices and the
            // search field's native menu both go through it.
            #[cfg(any(windows, target_os = "macos"))]
            i_slint_backend_winit::set_other_menu_events(tray.menu_events());
            INTEGRATIONS.with_borrow_mut(|i| {
                if let Some(it) = i.as_mut() {
                    it.tray = Some(tray);
                }
            });
            // The menu in a language picked in Settings, at once.
            crate::language::on_change(|| {
                if let Some(main) = Ctx::get().and_then(|ctx| ctx.window()) {
                    set_tray_menu(&main.global::<Player>());
                }
            });
            if let Some(main) = Ctx::get().and_then(|ctx| ctx.window()) {
                set_tray_menu(&main.global::<Player>());
            }
        }
        Err(e) => log!("tray: {e}"),
    }
}

/// The tray icon's events, on the UI thread: a left click goes to `tray_click`; a right click
/// opens the menu, so the mini player closes; the pointer over the icon brings the hover
/// text's time up to date, as the shell is about to show it; the desktop's tray coming or
/// going goes to `tray_shown`.
fn tray_event(ev: TrayEvent) {
    match ev {
        TrayEvent::Hover => {
            if let Some(at) = crate::bar::position() {
                refresh_tooltip(at);
            }
        }
        TrayEvent::Click { x, y } => tray_click(x, y),
        TrayEvent::Menu => crate::mini::close_unpinned(),
        TrayEvent::Chose(choice) => tray_choice(choice),
        TrayEvent::Shown(shown) => tray_shown(shown),
        // Sent on as `UiCommand::Show` by `start`'s handler.
        TrayEvent::DoubleClick => {}
    }
}

/// The desktop's tray took the icon again, or let it go (Linux: its StatusNotifierWatcher
/// came or went). Settings shows or hides the tray's options; a window hidden to a tray
/// that's gone comes back, as nothing else could bring it.
fn tray_shown(shown: bool) {
    log!("tray: {}", if shown { "shown again" } else { "gone" });
    let Some(ctx) = Ctx::get() else { return };
    settings::tray_changed(&ctx);
    let hidden = ctx.window().is_some_and(|ui| !ui.window().is_visible());
    if !shown && hidden && !app::is_closing() {
        app::show_window(&ctx);
    }
}

/// A left click on the tray icon at `(x, y)` (physical screen pixels): toggles the mini
/// player there, or with "Turn off the mini player" on, shows the main window and
/// brings it to the front, as the menu's Show does.
pub fn tray_click(x: i32, y: i32) {
    if !settings::tray_click_opens_window() {
        crate::mini::toggle(x, y);
    } else if let Some(ctx) = Ctx::get() {
        app::show_window(&ctx);
    }
}

/// Does what an entry of the tray icon's menu says, through the bar's paths: the main
/// window's `Player` callbacks, and Not for me as the bar's (a toast with Undo when the
/// window is on screen, else just rated and skipped).
pub fn tray_choice(choice: TrayChoice) {
    let Some(ctx) = Ctx::get() else { return };
    let Some(main) = ctx.window() else { return };
    let player = main.global::<Player>();
    match choice {
        TrayChoice::PlayPause => player.invoke_toggle(),
        TrayChoice::Previous => player.invoke_previous(),
        TrayChoice::Next => player.invoke_next(),
        // Signed out there's nothing to rate with, and a toast asking to sign in may be
        // hidden with the window.
        TrayChoice::Like if ctx.signed_out() => {}
        TrayChoice::Like => {
            // The bar's handler flips the heart at once and sends the rating.
            player.invoke_toggle_like();
            set_tray_menu(&player);
        }
        TrayChoice::NotForMe => crate::not_for_me::from_tray(&ctx),
        TrayChoice::DesktopLyrics => crate::desktop_lyrics::toggle(&ctx),
        TrayChoice::LockDesktopLyrics => crate::desktop_lyrics::toggle_lock(&ctx),
        TrayChoice::Show => app::show_window(&ctx),
        TrayChoice::Quit => ctx.quit(),
        TrayChoice::Sleep15 => sleep::from_tray(&ctx, SleepAction::Minutes(15)),
        TrayChoice::Sleep30 => sleep::from_tray(&ctx, SleepAction::Minutes(30)),
        TrayChoice::Sleep45 => sleep::from_tray(&ctx, SleepAction::Minutes(45)),
        TrayChoice::Sleep60 => sleep::from_tray(&ctx, SleepAction::Minutes(60)),
        TrayChoice::SleepSongEnd => sleep::from_tray(&ctx, SleepAction::SongEnd),
        TrayChoice::SleepListEnd => sleep::from_tray(&ctx, SleepAction::ListEnd),
        TrayChoice::SleepAdd => sleep::from_tray(&ctx, SleepAction::AddQuarter),
        TrayChoice::SleepOff => sleep::from_tray(&ctx, SleepAction::Off),
    }
}

/// Sets the tray icon's menu for the main window's player: the song, Pause or Play, Like;
/// the desktop lyrics' entries; and the sleep timer's submenu while its setting is on.
pub fn set_tray_menu(player: &Player) {
    let state = MenuState {
        title: player.get_title().into(),
        artist: player.get_artist().into(),
        has_track: player.get_has_track(),
        playing: player.get_playing(),
        liked: player.get_liked(),
        desktop_lyrics: crate::desktop_lyrics::menu_state(),
        sleep: sleep::menu(),
        language: featherplay_core::i18n::selected(),
    };
    INTEGRATIONS.with(|i| {
        if let Some(tray) = i.borrow().as_ref().and_then(|it| it.tray.as_ref()) {
            tray.set_menu(&state);
        }
    });
}

/// Draws the tray icon again if the taskbar's theme or the display's scale changed since
/// (`Tray::refresh_icon`).
pub fn refresh_tray_icon() {
    INTEGRATIONS.with(|i| {
        if let Some(tray) = i.borrow().as_ref().and_then(|it| it.tray.as_ref()) {
            tray.refresh_icon();
        }
    });
}

/// Drops the media session, thumb buttons, tray icon and hotkeys. Call on the UI thread
/// once the event loop has ended.
pub fn stop() {
    INTEGRATIONS.with(|i| i.borrow_mut().take());
}

/// Ends the event loop from any thread.
pub fn quit() {
    let _ = slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    });
}

/// How long `when_handle` waits for a window to be made.
const HANDLE_WAIT: Duration = Duration::from_secs(2);
/// How many `HANDLE_POLL` ticks that is (`when_handle` counts ticks rather than wall time,
/// so tests on a frozen clock finish without waiting two real seconds).
const HANDLE_POLLS: u32 = (HANDLE_WAIT.as_millis() / HANDLE_POLL.as_millis()) as u32;

/// Calls `ready` with `ui`'s window handle once Windows has made its window. Winit makes a
/// window shown from inside the running event loop on a later turn of the loop, after `show`
/// returns, so the handle usually isn't there yet (the main window waits for its own the
/// same way, `HANDLE_POLL`). Tries at once, then every `HANDLE_POLL` for up to
/// `HANDLE_WAIT`, then calls `gave_up`. Neither runs once `ui` is gone.
pub fn when_handle<C: ComponentHandle + 'static>(
    ui: &C,
    ready: impl FnOnce(&C, Handle) + 'static,
    gave_up: impl FnOnce(&C) + 'static,
) {
    try_handle(
        ui.as_weak(),
        Box::new(ready),
        Box::new(gave_up),
        HANDLE_POLLS,
    );
}

type Ready<C> = Box<dyn FnOnce(&C, Handle)>;
type GaveUp<C> = Box<dyn FnOnce(&C)>;

fn try_handle<C: ComponentHandle + 'static>(
    weak: slint::Weak<C>,
    ready: Ready<C>,
    gave_up: GaveUp<C>,
    remaining: u32,
) {
    let Some(ui) = weak.upgrade() else {
        return;
    };
    if let Some(h) = handle(ui.window()) {
        ready(&ui, h);
    } else if remaining == 0 {
        gave_up(&ui);
    } else {
        Timer::single_shot(HANDLE_POLL, move || {
            try_handle(weak, ready, gave_up, remaining - 1);
        });
    }
}

/// The window's handle, once it exists: the one place the app reads it from the windowing
/// library's raw handle. `None` before that (always on the offscreen platform), and for a
/// kind of window the platform crate doesn't take.
pub fn handle(window: &slint::Window) -> Option<Handle> {
    Handle::from_raw(window.window_handle().window_handle().ok()?.as_raw())
}

/// A made-up handle for window number `n` (not zero), for tests: the offscreen platform
/// makes no handles, and the mini player's tests tell windows apart with these.
#[doc(hidden)]
pub fn stand_in_handle(n: u32) -> Handle {
    #[cfg(windows)]
    let raw = RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(
        std::num::NonZeroIsize::new(n as isize).expect("not zero"),
    ));
    #[cfg(target_os = "linux")]
    let raw = RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(n.into()));
    // Never dereferenced: the tests only compare handles.
    #[cfg(target_os = "macos")]
    let raw = RawWindowHandle::AppKit(raw_window_handle::AppKitWindowHandle::new(
        std::ptr::NonNull::new(n as usize as *mut std::ffi::c_void).expect("not zero"),
    ));
    Handle::from_raw(raw).expect("a window the platform takes")
}

fn attach(window: Handle, tx: Sender<UiCommand>) {
    if INTEGRATIONS.with(|i| i.borrow().is_none()) || app::is_closing() {
        return;
    }
    // The handle's `Debug` names its kind elsewhere (`X11 0x…`, `Wayland 0x…`).
    #[cfg(windows)]
    log!("window ready, HWND {window:?}");
    #[cfg(not(windows))]
    log!("window ready, {window:?}");
    if let Some(ms) = i_slint_renderer_skia::gpu_warm_millis() {
        log!("GPU context warmed up on its thread in {ms} ms");
    }
    let t = Instant::now();
    let card = tx.clone();
    let on_media = move |event| {
        let _ = card.send(UiCommand::from(event));
    };
    let smtc = match MediaControls::attach(window, on_media) {
        Ok(s) => {
            log!("media controls attached ({})", ms(t));
            Some(s)
        }
        Err(e) => {
            log!("media controls: {e}");
            None
        }
    };
    let t = Instant::now();
    let on_click = move |button| {
        let _ = tx.send(UiCommand::from(button));
    };
    let taskbar = match TaskbarButtons::attach(window, on_click) {
        Ok(b) => {
            log!("taskbar subclassed ({})", ms(t));
            Some(b)
        }
        Err(e) => {
            log!("taskbar buttons: {e}");
            None
        }
    };
    let pending = INTEGRATIONS.with(|i| {
        let mut i = i.borrow_mut();
        let it = i.as_mut()?;
        it.smtc = smtc;
        it.taskbar = taskbar;
        it.last.take()
    });
    if let Some(np) = pending {
        apply(np);
    }
}

/// Shows `np` on the media card, the taskbar buttons and the tray tooltip. A no-op
/// before `start` (offscreen snapshots) and when nothing changed.
pub fn apply(np: NowPlaying) {
    INTEGRATIONS.with(|i| {
        let mut i = i.borrow_mut();
        let Some(it) = i.as_mut() else { return };
        if it.last.as_ref() == Some(&np) && !it.idle {
            return;
        }
        it.idle = false;
        let t = Instant::now();
        if let Some(smtc) = &mut it.smtc {
            smtc.update(MediaState::from(&np));
        }
        if let Some(taskbar) = &it.taskbar {
            taskbar.set_playing(np.playing);
        }
        if let Some(tray) = &it.tray {
            tray.set_tooltip(&tray_tooltip(Some(&np), np.position));
        }
        let took = t.elapsed();
        let over = if took > Duration::from_millis(16) {
            ", over the 16 ms budget"
        } else {
            ""
        };
        log!(
            "ui: {} {:?} (media card {}, {}{over})",
            if np.playing { "playing" } else { "paused" },
            np.title,
            if it.smtc.is_some() { "set" } else { "pending" },
            ms_of(took)
        );
        it.last = Some(np);
    });
}

/// Nothing to play: the tray's hover text says only the app's name.
pub fn idle() {
    INTEGRATIONS.with(|i| {
        let mut i = i.borrow_mut();
        let Some(it) = i.as_mut() else { return };
        it.idle = true;
        if let Some(tray) = &it.tray {
            tray.set_tooltip(&tray_tooltip(None, Duration::ZERO));
        }
    });
}

/// Brings the tray's hover text up to date with the position `at`: the pointer is on the
/// icon, so the text is about to show. The shell hears of it only when the shown second
/// has changed (`Tray::set_tooltip`).
pub fn refresh_tooltip(at: Duration) {
    INTEGRATIONS.with(|i| {
        let i = i.borrow();
        let Some(it) = i.as_ref() else { return };
        if it.idle {
            return;
        }
        if let (Some(tray), Some(np)) = (&it.tray, &it.last) {
            tray.set_tooltip(&tray_tooltip(Some(np), at));
        }
    });
}

fn ms(since: Instant) -> String {
    ms_of(since.elapsed())
}
fn ms_of(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

/// Replaces the global hotkeys (the Settings page). `None` unregisters them. If the new
/// keys can't all be registered, `previous` is put back and the error returned.
pub fn set_hotkeys(
    cfg: Option<&featherplay_store::Hotkeys>,
    previous: Option<&featherplay_store::Hotkeys>,
) -> Result<(), String> {
    INTEGRATIONS.with(|i| {
        let mut i = i.borrow_mut();
        let Some(it) = i.as_mut() else {
            return Ok(());
        };
        let Some(tx) = it.tx.clone() else {
            return Ok(());
        };
        // Released first: the new set may reuse a key of the old one.
        it.hotkeys = None;
        let Some(cfg) = cfg else {
            log!("hotkeys: none set");
            return Ok(());
        };
        match Hotkeys::register(cfg, tx.clone()) {
            Ok(h) => {
                log!("hotkeys registered");
                it.hotkeys = Some(h);
                Ok(())
            }
            Err(e) => {
                log!("hotkeys: {e}");
                if let Some(prev) = previous {
                    it.hotkeys = Hotkeys::register(prev, tx).ok();
                }
                Err(e)
            }
        }
    })
}

/// Whether the tray icon exists and the desktop shows it (hiding to the tray needs a way
/// back).
pub fn has_tray() -> bool {
    INTEGRATIONS.with(|i| i.borrow().as_ref().is_some_and(|it| it.tray.is_some()))
        && supports(Feature::Tray)
}
