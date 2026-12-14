//! The window code of the tray's mini player (`mini`): a borderless window with no taskbar
//! button, placed by the tray icon like Windows 11's flyouts, opaque, with a hairline border,
//! that takes the activation (on Wayland, an ordinary window the desktop places: `placed`);
//! and the main window's `Theme` and `Player` copied into its own globals, its buttons going
//! through the main window's `Player` callbacks.

use std::cell::Cell;
use std::time::Instant;

use featherplay_platform::window::{self, Edge, Handle, ScreenRect, Taskbar};
use featherplay_platform::{Feature, supports};
use slint::winit_030::WinitWindowAccessor;
#[cfg(windows)]
use slint::winit_030::winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
use slint::winit_030::winit::window::WindowAttributes;
use slint::{ComponentHandle, PhysicalPosition, Timer, TimerMode};

use crate::memory::FIRST_FRAME_WAIT;
use crate::ui::{AppWindow, Appearance, Player, Theme};
use crate::ui_bridge::shown_duration;
use crate::{bar, chrome, shell};

/// From the taskbar and the screen's edges, in logical pixels (Windows 11's flyouts keep 12).
const GAP: f32 = 12.0;

thread_local! {
    /// Set while a popup's window is created, for `window_attributes`.
    static CREATING: Cell<bool> = const { Cell::new(false) };
    /// Set while one is created that mustn't take the activation as it shows (the desktop
    /// lyrics' strip, over whatever app is in use).
    static QUIET: Cell<bool> = const { Cell::new(false) };
    /// The popup cloaked for a resize until its first frame at the new size (`resize_anchored`),
    /// `None` when none is.
    static RESIZE_CLOAK: Cell<Option<ResizeCloak>> = const { Cell::new(None) };
    /// Shows the popup cloaked for its resize `FIRST_FRAME_WAIT` after the resize, framed or not.
    static UNCLOAK_TIMER: Timer = Timer::default();
    /// What cloaks a popup's window and shows it again: DWM's cloak (`window::cloak`), or a
    /// test's stand-in (`cloak_with`).
    static CLOAK: Cell<Cloak> = const { Cell::new(window::cloak) };
}

/// Cloaks a popup's window (`true`) or shows it again.
type Cloak = fn(Handle, bool) -> Result<(), String>;

/// A popup's window cloaked for its resize: which, the size (physical pixels) its first frame
/// after the resize has, and since when.
#[derive(Clone, Copy)]
struct ResizeCloak {
    handle: Handle,
    size: (u32, u32),
    since: Instant,
}

/// Runs `f`, which creates a popup's window, with `window_attributes` on for it. The window
/// adapter may be made on the first use of `window()` or inside `show`: both go in here.
pub fn creating<T>(f: impl FnOnce() -> T) -> T {
    CREATING.set(true);
    let made = f();
    CREATING.set(false);
    made
}

/// As `creating`, for a popup that shows without taking the activation from the app in
/// front.
pub fn creating_quiet<T>(f: impl FnOnce() -> T) -> T {
    QUIET.set(true);
    let made = creating(f);
    QUIET.set(false);
    made
}

/// The winit attributes of a window about to be created: for a popup, borderless with no
/// taskbar button, rounded with a shadow where Windows draws them (11); where the tray can't
/// place it (Wayland), in the desktop's frame (`placed`). Other windows keep theirs.
pub fn window_attributes(attrs: WindowAttributes) -> WindowAttributes {
    // Every window: the Wayland app id and X11 class the desktop matches to the desktop
    // entry (its name, icon and dock pin).
    #[cfg(target_os = "linux")]
    let attrs = {
        use slint::winit_030::winit::platform::x11::WindowAttributesExtX11;
        WindowAttributesExtX11::with_name(attrs, featherplay_platform::APP_ID, "featherplay")
    };
    if !CREATING.get() {
        return attrs;
    }
    let attrs = attrs
        .with_decorations(!placed())
        .with_resizable(false)
        .with_active(!QUIET.get());
    #[cfg(windows)]
    let attrs = attrs
        .with_skip_taskbar(true)
        .with_undecorated_shadow(true)
        .with_corner_preference(CornerPreference::Round);
    // macOS: a borderless window has square corners and no shadow, unlike every panel the
    // system shows. So the popup keeps its frame, with its title bar see-through, its title
    // and buttons hidden and the content under it: AppKit's rounded corners and shadow, and
    // nothing of a title bar (`framed`).
    #[cfg(target_os = "macos")]
    let attrs = {
        use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS;
        attrs
            .with_decorations(true)
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_titlebar_buttons_hidden(true)
            .with_fullsize_content_view(true)
    };
    attrs
}

/// Whether a popup's window keeps its frame (Slint's `no-frame` off): where it isn't placed
/// by the tray (Wayland), and on macOS, where the frame is what gives it rounded corners and
/// a shadow (its title bar is hidden: `window_attributes`).
pub fn framed() -> bool {
    !placed() || cfg!(target_os = "macos")
}

/// Whether popups are placed by the tray icon, borderless: everywhere but Wayland, which
/// lets no app place its windows or learn where the icon is.
pub fn placed() -> bool {
    supports(Feature::MiniPlayerPlacement)
}

/// Shows `window` where the desktop puts it, in its frame (Wayland: `placed` is false).
pub fn show_unplaced(window: &slint::Window) -> Result<(), String> {
    creating(|| window.show()).map_err(|e| format!("show: {e}"))
}

/// Shows `ui`'s window, `size` logical pixels, for a click on the tray icon at `(x, y)`
/// (physical screen pixels): by the click on the taskbar, else (an icon in the hidden icons'
/// flyout) by the taskbar's notification area, on its monitor (`place_from_tray`). Returns
/// where its top-left corner went. Once its window exists (`shell::when_handle`), `dress` it.
pub fn show_at<C: ComponentHandle + 'static>(
    ui: &C,
    (x, y): (i32, i32),
    size: (f32, f32),
) -> Result<(i32, i32), String> {
    let taskbar = window::taskbar();
    let (mut work, mut scale) = window::work_area_at(x, y).ok_or("no monitor at the click")?;
    if let Some(t) = taskbar.filter(|t| !on_taskbar((x, y), work, *t)) {
        let (l, top, r, b) = t.rect;
        if let Some(there) = window::work_area_at((l + r) / 2, (top + b) / 2) {
            (work, scale) = there;
        }
    }
    let physical = (
        (size.0 * scale).round() as i32,
        (size.1 * scale).round() as i32,
    );
    let gap = (GAP * scale).round() as i32;
    let (left, top) = place_from_tray((x, y), physical, work, gap, taskbar);
    let window = ui.window();
    window.set_position(PhysicalPosition::new(left, top));
    creating(|| window.show()).map_err(|e| format!("show: {e}"))?;
    // Placed again by the size the window really got, once it exists: right after `show`,
    // Slint's own size can still be the one at 100 %.
    shell::when_handle(
        ui,
        move |ui, handle| {
            watch_paints(ui, handle);
            let real = ui.window().with_winit_window(|w| {
                let s = w.inner_size();
                (s.width as i32, s.height as i32)
            });
            let Some(real) = real.filter(|r| r.0 > 0 && *r != physical) else {
                return;
            };
            let (left, top) = place_from_tray((x, y), real, work, gap, taskbar);
            ui.window().set_position(PhysicalPosition::new(left, top));
            log!("popup: {}x{} px, moved to {left},{top}", real.0, real.1);
        },
        |_| {},
    );
    Ok((left, top))
}

/// Resizes an open popup from `old_size` to `new_size` (logical pixels). Where the popup
/// places itself (`placed`), keeps its bottom-right corner anchored in physical pixels and
/// clamped inside the current monitor's work area, so expanding grows upward and leftward
/// above the taskbar. Growing, it moves first and then grows; shrinking, the other way round:
/// the frame between the two steps never reaches past the work area.
///
/// Windows shows each step at once, with the window's old frame in it, before the frame at the
/// new size is drawn: for a moment the old layout jumps to the new place, in a window grown
/// around it or cut off. So the window, `handle` once it shows, is cloaked (DWM) from just
/// before the first step until its first frame at the new size (`painting`), at most
/// `FIRST_FRAME_WAIT`. Elsewhere it isn't cloaked, and where the desktop places the popup
/// (Wayland) it isn't moved either.
pub fn resize_anchored(
    window: &slint::Window,
    handle: Option<Handle>,
    old_size: (f32, f32),
    new_size: (f32, f32),
) {
    let scale = window.scale_factor();
    let pos = window
        .with_winit_window(|w| w.outer_position().ok().map(|p| (p.x, p.y)))
        .flatten()
        .unwrap_or_else(|| {
            let p = window.position();
            (p.x, p.y)
        });
    let old_phys = window
        .with_winit_window(|w| {
            let s = w.inner_size();
            (s.width > 0 && s.height > 0).then_some((s.width as i32, s.height as i32))
        })
        .flatten()
        .unwrap_or_else(|| {
            let s = window.size();
            if s.width > 0 && s.height > 0 {
                (s.width as i32, s.height as i32)
            } else {
                (
                    (old_size.0 * scale).round() as i32,
                    (old_size.1 * scale).round() as i32,
                )
            }
        });
    let new_phys = (
        (new_size.0 * scale).round() as i32,
        (new_size.1 * scale).round() as i32,
    );
    let size = slint::LogicalSize::new(new_size.0, new_size.1);
    if !placed() {
        window.set_size(size);
        return;
    }
    // Only Windows has the cloak, and the paints that end it (`watch_paints`).
    if cfg!(windows)
        && let Some(handle) = handle
    {
        cloak_until_drawn(handle, new_phys);
    }
    let anchor = (pos.0 + old_phys.0, pos.1 + old_phys.1);
    let monitor = window::work_area_at(anchor.0 - 1, anchor.1 - 1)
        .or_else(|| window::work_area_at(pos.0 + old_phys.0 / 2, pos.1 + old_phys.1 / 2));
    let Some((mut work, mon_scale)) = monitor else {
        window.set_size(size);
        return;
    };
    if let Some(t) = window::taskbar() {
        work = clear_of(work, t);
    }
    let gap = (GAP * mon_scale).round() as i32;
    let (left, top) = reanchor_bottom_right(pos, old_phys, new_phys, work, gap);
    let growing = new_phys.0 > old_phys.0 || new_phys.1 > old_phys.1;
    if !growing {
        window.set_size(size);
    }
    window.set_position(PhysicalPosition::new(left, top));
    if growing {
        window.set_size(size);
    }
}

/// Has a popup's window cloaked and shown again with `cloak` from now on: the offscreen
/// platform has no DWM, and tests record the calls instead.
#[doc(hidden)]
pub fn cloak_with(cloak: Cloak) {
    CLOAK.set(cloak);
}

/// Cloaks the popup's window `handle` until it paints at `size` (physical pixels), or
/// `FIRST_FRAME_WAIT` has passed. Resized again while still cloaked, it waits for the new size,
/// the wait starting over.
fn cloak_until_drawn(handle: Handle, size: (i32, i32)) {
    let size = (size.0.max(0) as u32, size.1.max(0) as u32);
    match RESIZE_CLOAK.get() {
        Some(cloaked) if cloaked.handle == handle => {
            RESIZE_CLOAK.set(Some(ResizeCloak { size, ..cloaked }));
        }
        _ => {
            uncloak(false);
            if let Err(e) = CLOAK.get()(handle, true) {
                log!("popup resized: cloak: {e}");
                return;
            }
            RESIZE_CLOAK.set(Some(ResizeCloak {
                handle,
                size,
                since: Instant::now(),
            }));
        }
    }
    UNCLOAK_TIMER.with(|t| {
        t.start(TimerMode::SingleShot, FIRST_FRAME_WAIT, || uncloak(false));
    });
}

/// Watches the popup `ui`'s paints (its WM_PAINT, where the renderer draws and presents), for
/// a window cloaked for its resize (`painting`).
fn watch_paints<C: ComponentHandle + 'static>(ui: &C, handle: Handle) {
    let weak = ui.as_weak();
    let watched = window::repaint_when_invalidated(
        handle,
        || {},
        move |_, paint: &mut dyn FnMut()| match weak.upgrade() {
            Some(ui) => painting(ui.window(), handle, paint),
            None => paint(),
        },
        |_| {},
    );
    if let Err(e) = watched {
        log!("popup: paints: {e}");
    }
}

/// Runs a paint of the popup's window `handle`, `paint`. A paint that drew the window at the
/// size it was resized to while cloaked for that (`resize_anchored`) shows it with that frame:
/// the window's size changes in Slint before its next frame, which redraws it whole.
pub fn painting(window: &slint::Window, handle: Handle, paint: &mut dyn FnMut()) {
    paint();
    let Some(cloaked) = RESIZE_CLOAK.get().filter(|c| c.handle == handle) else {
        return;
    };
    // Within a pixel: the windowing library rounds the logical size its own way.
    let now = window.size();
    if now.width.abs_diff(cloaked.size.0) <= 1 && now.height.abs_diff(cloaked.size.1) <= 1 {
        uncloak(true);
    }
}

/// The popup cloaked for its resize shows again: with its first frame at the new size
/// (`framed`), or once `FIRST_FRAME_WAIT` has passed without one.
fn uncloak(framed: bool) {
    let Some(cloaked) = RESIZE_CLOAK.take() else {
        return;
    };
    UNCLOAK_TIMER.with(Timer::stop);
    if let Err(e) = CLOAK.get()(cloaked.handle, false) {
        log!("popup resized: uncloak: {e}");
    }
    let ms = cloaked.since.elapsed().as_secs_f64() * 1000.0;
    if framed {
        log!("popup resized: shown with its first frame at the new size, {ms:.0} ms after");
    } else {
        log!("popup resized: no frame at the new size {ms:.0} ms after, shown as it is");
    }
}

/// Where a resized popup's top-left corner goes, keeping its bottom-right corner anchored in
/// physical pixels while clamped inside `work` (`gap` from its edges).
pub fn reanchor_bottom_right(
    pos: (i32, i32),
    old_size: (i32, i32),
    new_size: (i32, i32),
    work: ScreenRect,
    gap: i32,
) -> (i32, i32) {
    let (left, top, right, bottom) = work;
    let x = pos.0 + old_size.0 - new_size.0;
    let y = pos.1 + old_size.1 - new_size.1;
    let clamp = |v: i32, lo: i32, hi: i32| v.min(hi).max(lo);
    (
        clamp(x, left + gap, right - gap - new_size.0),
        clamp(y, top + gap, bottom - gap - new_size.1),
    )
}

/// Makes the shown popup's window `handle` opaque, with a hairline `border`. Callers apply
/// any system backdrop next and then activate the window (`window::bring_forward`), so DWM
/// already has the right dark mode and backdrop type before activation.
pub fn dress(handle: Handle, border: slint::Color) {
    if let Err(e) = window::opaque(handle) {
        log!("popup: opaque: {e}");
    }
    let _ = chrome::popup_border(handle, border);
}

/// Where a popup opened from the tray icon goes, everything in physical pixels: for a click
/// at `point` on the `taskbar`, by the click (`place`); for one elsewhere (an icon in the
/// hidden icons' flyout), as Windows' own flyouts sit: in the corner of the work area at the
/// notification area's end of the taskbar, `gap` from it and from the screen's edge. `work`
/// is the work area of the taskbar's monitor then. A taskbar that hides itself lies over the
/// work area: the popup stays clear of it all the same. With no taskbar known, by the click.
pub fn place_from_tray(
    point: (i32, i32),
    size: (i32, i32),
    work: ScreenRect,
    gap: i32,
    taskbar: Option<Taskbar>,
) -> (i32, i32) {
    let Some(t) = taskbar else {
        return place(point, size, work, gap);
    };
    let work = clear_of(work, t);
    if on_taskbar(point, work, t) {
        return place(point, size, work, gap);
    }
    let ((w, h), (left, top, right, bottom)) = (size, work);
    match t.edge {
        Edge::Bottom | Edge::Right => (right - gap - w, bottom - gap - h),
        Edge::Top => (right - gap - w, top + gap),
        Edge::Left => (left + gap, bottom - gap - h),
    }
}

/// Whether `point` is on the taskbar `t`: on it, or outside the work area, where only a
/// taskbar is.
fn on_taskbar(point: (i32, i32), work: ScreenRect, t: Taskbar) -> bool {
    let inside =
        |(px, py): (i32, i32), (l, top, r, b): ScreenRect| px >= l && px < r && py >= top && py < b;
    inside(point, t.rect) || !inside(point, work)
}

/// `work` less the taskbar `t` where it lies over it (one that hides itself).
fn clear_of(work: ScreenRect, t: Taskbar) -> ScreenRect {
    let ((l, top, r, b), (tl, tt, tr, tb)) = (work, t.rect);
    if tl >= r || tr <= l || tt >= b || tb <= top {
        return work;
    }
    match t.edge {
        Edge::Bottom => (l, top, r, b.min(tt)),
        Edge::Top => (l, top.max(tb), r, b),
        Edge::Left => (l.max(tr), top, r, b),
        Edge::Right => (l, top, r.min(tl), b),
    }
}

/// Where a popup's top-left corner goes for a click at `point`, everything in physical
/// pixels: above a taskbar at the bottom, below one at the top, beside one on the left or
/// right, centred on the click along the taskbar; for a point inside the work area (the
/// bar's button where there's no tray), above the point, or below it when there's no room.
/// Always inside the work area, `gap` from its edges.
pub fn place(point: (i32, i32), size: (i32, i32), work: ScreenRect, gap: i32) -> (i32, i32) {
    let ((px, py), (w, h), (left, top, right, bottom)) = (point, size, work);
    let x = if px < left {
        left + gap
    } else if px >= right {
        right - gap - w
    } else {
        px - w / 2
    };
    let y = if py >= bottom {
        bottom - gap - h
    } else if py < top {
        top + gap
    } else if py - gap - h >= top + gap {
        py - gap - h
    } else {
        py + gap
    };
    let clamp = |v: i32, lo: i32, hi: i32| v.min(hi).max(lo);
    (
        clamp(x, left + gap, right - gap - w),
        clamp(y, top + gap, bottom - gap - h),
    )
}

/// The border colour for a popup in `theme`: a step from its ground towards the text.
pub fn border(theme: &Theme) -> slint::Color {
    theme.get_bar().mix(&theme.get_text1(), 0.86)
}

/// Copies the main window's theme into a popup's.
pub fn sync_theme(from: &Theme, to: &Theme, appearance: Appearance) {
    to.set_motion(from.get_motion());
    to.set_still(from.get_still());
    to.set_frosted(from.get_frosted());
    // A colour theme's palette, with its own light or dark rather than the setting's.
    to.set_palette(from.get_palette());
    to.set_themed(from.get_themed());
    to.set_theme_accent(from.get_theme_accent());
    let appearance = match (from.get_themed(), from.get_dark()) {
        (false, _) => appearance,
        (true, true) => Appearance::Dark,
        (true, false) => Appearance::Light,
    };
    to.invoke_apply(appearance);
    to.set_preset_dark(from.get_preset_dark());
    to.set_preset_light(from.get_preset_light());
    sync_follow(from, to);
}

/// Copies the main window's cover colours into a popup's: the accent, the bar's tint, the
/// secondary text, and whether the accent is the neutral one (its glow and hover).
pub fn sync_follow(from: &Theme, to: &Theme) {
    to.set_follow_accent(from.get_follow_accent());
    to.set_follow_bar(from.get_follow_bar());
    to.set_follow_text2(from.get_follow_text2());
    to.set_follow_neutral(from.get_follow_neutral());
    to.set_follow(from.get_follow());
}

/// Copies where the main window's theme switch is (`follow::theme_changed`) into a popup
/// that follows each of its steps, the mini player.
pub fn sync_switch(from: &Theme, to: &Theme) {
    to.set_switch_shade(from.get_switch_shade());
    to.set_switching(from.get_switching());
}

/// Copies the main window's player into a popup's.
pub fn sync_player(from: &Player, to: &Player) {
    to.set_has_track(from.get_has_track());
    to.set_track_id(from.get_track_id());
    to.set_title(from.get_title());
    to.set_artist(from.get_artist());
    to.set_playing(from.get_playing());
    to.set_loading(from.get_loading());
    to.set_liked(from.get_liked());
    to.set_disliked(from.get_disliked());
    to.set_duration_s(from.get_duration_s());
    to.set_total(from.get_total());
    // The clock rather than the bar's properties, which stand still while it's minimized.
    let at = bar::position().unwrap_or_default();
    to.set_position_s(at.as_secs_f32());
    to.set_line_s(at.as_secs_f32());
    to.set_elapsed(shown_duration(at));
}

/// A popup's transport goes through the main window's `Player` callbacks, the bar's path.
/// `liked` runs after a like is toggled, so the popup can show it.
pub fn wire_player(to: &Player, main: &AppWindow, liked: fn()) {
    let m = main.as_weak();
    to.on_toggle(move || {
        if let Some(main) = m.upgrade() {
            main.global::<Player>().invoke_toggle();
        }
    });
    let m = main.as_weak();
    to.on_next(move || {
        if let Some(main) = m.upgrade() {
            main.global::<Player>().invoke_next();
        }
    });
    let m = main.as_weak();
    to.on_previous(move || {
        if let Some(main) = m.upgrade() {
            main.global::<Player>().invoke_previous();
        }
    });
    let m = main.as_weak();
    to.on_toggle_like(move || {
        let Some(main) = m.upgrade() else { return };
        // The bar's handler flips the heart at once and sends the rating.
        main.global::<Player>().invoke_toggle_like();
        liked();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1920 x 1080 screen with a 48 px taskbar at the bottom.
    const WORK: ScreenRect = (0, 0, 1920, 1032);
    /// The same screen's work area with the taskbar on the top, left or right edge.
    const W_TOP: ScreenRect = (0, 48, 1920, 1080);
    const W_LEFT: ScreenRect = (48, 0, 1920, 1080);
    const W_RIGHT: ScreenRect = (0, 0, 1872, 1080);
    /// 150 % on a 3840 x 2160 screen, a 72 px taskbar.
    const W_150: ScreenRect = (0, 0, 3840, 2088);

    /// A 340 x 120 popup and a 12 px gap at `scale`, in physical pixels.
    fn size_and_gap(scale: f32) -> ((i32, i32), i32) {
        let px = |v: i32| (v as f32 * scale).round() as i32;
        ((px(340), px(120)), px(12))
    }

    #[test]
    fn a_popup_opens_by_the_point_and_stays_on_its_screen() {
        // The "bottom taskbar" row and the 125 %, 150 % and 200 % ones are the same click,
        // 300 px (logical) from the right above a bottom taskbar, at each scale.
        const W_125: ScreenRect = (0, 0, 2400, 1290);
        const W_200: ScreenRect = (0, 0, 3840, 2064);
        const W_WEST: ScreenRect = (-1920, 0, 0, 1032);
        // (case, scale, point, work, want)
        let cases = [
            ("bottom taskbar", 1.0, (1500, 1050), WORK, (1330, 900)),
            ("near the right edge", 1.0, (1900, 1050), WORK, (1568, 900)),
            ("top taskbar", 1.0, (1500, 20), W_TOP, (1330, 60)),
            ("left taskbar", 1.0, (20, 1000), W_LEFT, (60, 868)),
            ("right taskbar", 1.0, (1890, 1000), W_RIGHT, (1520, 868)),
            ("inside the work area", 1.0, (1500, 900), WORK, (1330, 768)),
            ("near its top", 1.0, (800, 50), WORK, (630, 62)),
            ("150 %, corner", 1.5, (3800, 2120), W_150, (3312, 1890)),
            ("125 %", 1.25, (1875, 1313), W_125, (1663, 1125)),
            ("150 %", 1.5, (3000, 2120), W_150, (2745, 1890)),
            ("200 %", 2.0, (3000, 2100), W_200, (2660, 1800)),
            ("left monitor", 1.0, (-100, 1050), W_WEST, (-352, 900)),
        ];
        for (case, scale, point, work, want) in cases {
            let (size, gap) = size_and_gap(scale);
            assert_eq!(place(point, size, work, gap), want, "{case}");
        }
    }

    const fn bar(edge: Edge, rect: ScreenRect) -> Option<Taskbar> {
        Some(Taskbar { edge, rect })
    }

    #[test]
    fn a_tray_popup_opens_by_the_click_or_in_the_flyouts_corner() {
        type Screen = (ScreenRect, Option<Taskbar>);
        // A 48 px taskbar on each edge of a 1920 x 1080 screen, with its work area.
        const BOTTOM: Screen = (WORK, bar(Edge::Bottom, (0, 1032, 1920, 1080)));
        const TOP: Screen = (W_TOP, bar(Edge::Top, (0, 0, 1920, 48)));
        const LEFT: Screen = (W_LEFT, bar(Edge::Left, (0, 0, 48, 1080)));
        const RIGHT: Screen = (W_RIGHT, bar(Edge::Right, (1872, 0, 1920, 1080)));
        const BOTTOM_150: Screen = (W_150, bar(Edge::Bottom, (0, 2088, 3840, 2160)));
        // A taskbar that hides itself: the work area is the whole screen, the taskbar shows
        // over its bottom 48 px.
        const HIDING: Screen = ((0, 0, 1920, 1080), BOTTOM.1);
        const NONE: Screen = (WORK, None);
        // A click on the taskbar opens by the click; one elsewhere (the overflow flyout,
        // which sits above the taskbar inside the work area) in the work area's corner.
        // (case, scale, point, screen, want)
        let cases = [
            ("bottom, on it", 1.0, (1500, 1050), BOTTOM, (1330, 900)),
            ("bottom, flyout", 1.0, (1500, 900), BOTTOM, (1568, 900)),
            ("150 %, flyout", 1.5, (3000, 1800), BOTTOM_150, (3312, 1890)),
            ("top, on it", 1.0, (1500, 20), TOP, (1330, 60)),
            ("top, flyout", 1.0, (1500, 200), TOP, (1568, 60)),
            ("left, on it", 1.0, (20, 1000), LEFT, (60, 868)),
            ("left, flyout", 1.0, (200, 900), LEFT, (60, 948)),
            ("right, on it", 1.0, (1890, 1000), RIGHT, (1520, 868)),
            ("right, flyout", 1.0, (1700, 900), RIGHT, (1520, 948)),
            ("hiding, on it", 1.0, (1500, 1050), HIDING, (1330, 900)),
            ("hiding, flyout", 1.0, (1500, 900), HIDING, (1568, 900)),
            ("no taskbar known", 1.0, (1500, 900), NONE, (1330, 768)),
        ];
        for (case, scale, point, (work, taskbar), want) in cases {
            let (size, gap) = size_and_gap(scale);
            let at = place_from_tray(point, size, work, gap, taskbar);
            assert_eq!(at, want, "{case}");
        }
    }

    #[test]
    fn resizing_a_popup_anchors_its_bottom_right_corner_within_the_work_area() {
        let compact = (340, 170);
        let expanded = (368, 332);
        // Bottom-right tray corner: expands upward & leftward, collapses back identically.
        let at_compact = (1920 - 12 - 340, 1032 - 12 - 170);
        let at_expanded = reanchor_bottom_right(at_compact, compact, expanded, WORK, 12);
        assert_eq!(at_expanded, (1920 - 12 - 368, 1032 - 12 - 332));
        assert_eq!(
            reanchor_bottom_right(at_expanded, expanded, compact, WORK, 12),
            at_compact
        );

        // Top taskbar: expanding upward would cross the top edge, so it clamps to top + gap.
        assert_eq!(
            reanchor_bottom_right((1568, 60), compact, expanded, W_TOP, 12),
            (1540, 60)
        );

        // Left taskbar: expanding leftward clamps to left + gap.
        assert_eq!(
            reanchor_bottom_right((60, 898), compact, expanded, W_LEFT, 12),
            (60, 736)
        );

        // 150% scale on 4K screen: exact bottom-right roundtrip.
        let c150 = (510, 255);
        let e150 = (552, 498);
        let start = (3840 - 18 - c150.0, 2088 - 18 - c150.1);
        let grown = reanchor_bottom_right(start, c150, e150, W_150, 18);
        assert_eq!(grown, (3840 - 18 - e150.0, 2088 - 18 - e150.1));
        assert_eq!(reanchor_bottom_right(grown, e150, c150, W_150, 18), start);
    }
}
