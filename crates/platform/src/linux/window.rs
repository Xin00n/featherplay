//! Window operations on a window's `Handle` (its X11 window or Wayland surface here). Most
//! are stubs still: the watches are made but never fire, the queries find nothing, and the
//! title bar keeps the desktop's colours (`supports(Feature::TitleBarColour)` is false).
//!
//! On an X11 desktop the mini player is placed by the tray icon as on Windows: `pointer` and
//! `work_area_at` ask the X server (`x11`). Wayland lets an app neither place its windows
//! nor learn where anything is on screen, so there `work_area_at` finds nothing and the mini
//! player opens as an ordinary window (`supports(Feature::MiniPlayerPlacement)` is false).
//! `bring_forward` asks the X11 window manager to bring a window back; Wayland's compositor
//! decides that alone. For the same reason `monitors`, which the main window's place between
//! runs is checked against, lists the X11 monitors and none on Wayland.

use std::sync::OnceLock;

use raw_window_handle::RawWindowHandle;

pub use crate::common::window::*;

use crate::{Feature, Unsupported};

mod x11;

/// Whether the desktop session is X11: `XDG_SESSION_TYPE` says so, or (it's unset or says
/// something else, as in WSL) there's an X display and no Wayland one. A Wayland session's
/// X server (XWayland) serves only the apps that use it: what it says of the pointer, the
/// screen or the keys pressed elsewhere is not the desktop's. Read once.
pub(crate) fn x11_session() -> bool {
    static X11: OnceLock<bool> = OnceLock::new();
    *X11.get_or_init(|| {
        let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
        let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
        is_x11(
            &session,
            var("WAYLAND_DISPLAY").is_some() || var("WAYLAND_SOCKET").is_some(),
            var("DISPLAY").is_some(),
        )
    })
}

/// `x11_session` for a session type and the displays there are.
fn is_x11(session: &str, wayland: bool, x_display: bool) -> bool {
    match session {
        "x11" => true,
        "wayland" => false,
        _ => x_display && !wayland,
    }
}

/// Where the pointer is on screen (physical pixels), on an X11 desktop; `None` elsewhere.
pub fn pointer() -> Option<(i32, i32)> {
    if !x11_session() {
        return None;
    }
    x11::pointer()
        .inspect_err(|e| log::warn!("pointer: {e}"))
        .ok()
}

/// A point on the screen the user is working on (physical pixels), for a window to open
/// there: the pointer, on an X11 desktop; `None` elsewhere.
pub fn active_point() -> Option<(i32, i32)> {
    pointer()
}

/// A window, as the window functions take it: here its X11 window or its Wayland surface.
/// Made from the windowing library's raw handle (`from_raw`); its `Debug` prints it in hex.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Handle(Window);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Window {
    /// The X11 window id (Xlib or XCB).
    X11(u64),
    /// The `wl_surface` pointer's address.
    Wayland(usize),
}

impl Handle {
    /// The window `raw` names, if it's an X11 window or a Wayland surface.
    pub fn from_raw(raw: RawWindowHandle) -> Option<Handle> {
        match raw {
            RawWindowHandle::Xlib(h) => Some(Handle(Window::X11(h.window))),
            RawWindowHandle::Xcb(h) => Some(Handle(Window::X11(u64::from(h.window.get())))),
            RawWindowHandle::Wayland(h) => {
                Some(Handle(Window::Wayland(h.surface.as_ptr() as usize)))
            }
            _ => None,
        }
    }
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Window::X11(w) => write!(f, "X11 {w:#x}"),
            Window::Wayland(s) => write!(f, "Wayland {s:#x}"),
        }
    }
}

/// Always an error: `Feature::TitleBarColour` isn't supported here.
pub fn title_bar(_h: Handle, _dark: bool, _colours: Option<(Rgb, Rgb)>) -> Result<(), String> {
    Err(Unsupported(Feature::TitleBarColour).to_string())
}

/// Nothing to do: no DWM dark mode or system backdrop here.
pub fn dark_mode(_h: Handle, _dark: bool) -> Result<(), String> {
    Ok(())
}

/// What the app draws of the window buttons and the window: never asked for here, where the
/// desktop draws the title bar (`Feature::OwnTitleBar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptionState {
    pub hover: Option<CaptionButton>,
    pub pressed: Option<CaptionButton>,
    pub active: bool,
    pub maximised: bool,
}

/// Always an error: `Feature::OwnTitleBar` isn't supported here; the desktop's title bar stays.
pub fn own_title_bar(
    _h: Handle,
    _on: bool,
    _bar_height: f32,
    _bar: impl Fn() -> TitleBar + 'static,
    _changed: impl Fn(CaptionState) + 'static,
) -> Result<(), String> {
    Err(Unsupported(Feature::OwnTitleBar).to_string())
}

/// Always an error, as `own_title_bar`.
pub fn set_own_title_bar(_h: Handle, _on: bool) -> Result<(), String> {
    Err(Unsupported(Feature::OwnTitleBar).to_string())
}

/// No contrast theme is read here yet.
pub fn contrast() -> Option<Contrast> {
    None
}

/// Does nothing: the desktop's title bar has the window buttons.
pub fn caption_button(_h: Handle, _button: CaptionButton) {}

/// Nothing to do: the window is opaque already.
pub fn opaque(_h: Handle) -> Result<(), String> {
    Ok(())
}

/// Always an error: `Feature::Backdrop` is Windows 11's; the window keeps its own ground.
pub fn backdrop(_h: Handle, _backdrop: Option<Backdrop>) -> Result<(), String> {
    Err(Unsupported(Feature::Backdrop).to_string())
}

/// None here: no backdrop to let through.
pub fn transparency_effects() -> bool {
    false
}

/// Never calls back yet; each paint runs as it would without the watch.
pub fn repaint_when_invalidated(
    _h: Handle,
    _invalidated: impl Fn() + 'static,
    _around_paint: impl Fn(bool, &mut dyn FnMut()) + 'static,
    _wheel: impl Fn(i16) + 'static,
) -> Result<(), String> {
    Ok(())
}

/// Leaves the icon to the desktop entry.
pub fn set_icon(_h: Handle, _scale: f32, _ico: &[u8]) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_colours_change(
    _h: Handle,
    _changed: impl Fn() + 'static,
    _handled: impl Fn() + 'static,
) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_minimised(_h: Handle, _changed: impl Fn(bool) + 'static) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_restoring(_h: Handle, _restoring: impl Fn() + 'static) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_displays_change(_h: Handle, _changed: impl Fn() + 'static) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_sizing(_h: Handle, _changed: impl Fn(bool) + 'static) -> Result<(), String> {
    Ok(())
}

/// Restores the window if it's minimised, raises it and gives it the focus, for an X11
/// window (XWayland's too: `x11::activate`). On Wayland the compositor alone decides: an app
/// can't un-minimise a window, and activating one takes a token from the user's action,
/// which a second launch would have to hand over; so there it does nothing.
pub fn bring_forward(h: Handle) {
    if let Window::X11(w) = h.0
        && let Err(e) = u32::try_from(w)
            .map_err(|_| "not an X11 window id".to_string())
            .and_then(x11::activate)
    {
        log::warn!("bring forward: {e}");
    }
}

/// Does nothing yet.
pub fn minimise(_h: Handle) {}

/// Never calls back yet.
pub fn when_pressed(_h: Handle, _pressed: impl Fn(bool) + 'static) -> Result<(), String> {
    Ok(())
}

/// No window is known to be in front yet.
pub fn foreground() -> Option<Foreground> {
    None
}

/// A watch on presses anywhere on screen, which never fires here: there's no taskbar of the
/// app's to press, and a press on another window takes the focus from the mini player, which
/// closes it (winit's `Focused(false)`).
pub struct PressWatch {
    _none: (),
}

/// A watch that never fires (`PressWatch`).
pub fn watch_presses(_on_press: fn(&str)) -> Result<PressWatch, String> {
    Ok(PressWatch { _none: () })
}

/// Not known yet: never minimised.
pub fn is_minimised(_h: Handle) -> bool {
    false
}

/// Not known yet.
pub fn client_origin(_h: Handle) -> Option<(i32, i32)> {
    None
}

/// Not known yet: no frame.
pub fn frame_insets(_scale: f32) -> ScreenRect {
    (0, 0, 0, 0)
}

/// Never calls back yet.
pub fn when_taskbar_button(_h: Handle, _created: impl Fn() + 'static) -> Result<(), String> {
    Ok(())
}

/// Where the taskbar is: never known here, so the mini player goes by the click alone.
pub fn taskbar() -> Option<Taskbar> {
    None
}

/// On an X11 desktop, the work area (the monitor's, less the panels) of the monitor at
/// `(x, y)` (physical pixels), and the scale winit gives windows there; `None` on Wayland,
/// where nothing is known of the screen.
pub fn work_area_at(x: i32, y: i32) -> Option<(ScreenRect, f32)> {
    if !x11_session() {
        return None;
    }
    x11::work_area_at(x, y)
        .inspect_err(|e| log::warn!("work area: {e}"))
        .ok()
}

/// On an X11 desktop, every monitor (RandR) with its part of the work area and the scale;
/// none on Wayland, where nothing is known of the screen.
pub fn monitors() -> Vec<Monitor> {
    if !x11_session() {
        return Vec::new();
    }
    x11::monitors()
        .inspect_err(|e| log::warn!("monitors: {e}"))
        .unwrap_or_default()
}

/// Not needed here: a window made maximised (winit's attribute) is mapped so by the window
/// manager or compositor, without showing first.
pub fn maximise_quietly(_h: Handle, _normal: Option<ScreenRect>) -> Result<(u32, u32), String> {
    Err("made maximised by its attributes on Linux".into())
}

/// Nothing to do: the window draws in software here, and its surface stays while hidden.
pub fn fill(_h: Handle, _colour: Option<Rgb>) -> Result<(), String> {
    Ok(())
}

/// Nothing to do: the window draws in software, and its surface stays while hidden.
pub fn keep_bitmap_when_erased(
    _h: Handle,
    _keep: impl Fn() -> bool + 'static,
) -> Result<(), String> {
    Ok(())
}

/// Nothing to do: a window is never shown before it's maximised here (`maximise_quietly`).
pub fn cloak(_h: Handle, _cloaked: bool) -> Result<(), String> {
    Ok(())
}

/// Not kept anywhere an app can read it: `None`, and the app reads the window's own bounds
/// while it's on screen and not maximised.
pub fn restored_bounds(_h: Handle) -> Option<Restored> {
    None
}

/// Nothing to do: X11 lets clicks through by the window's input shape alone, which winit
/// sets.
pub fn layered_opaque(_h: Handle) -> Result<(), String> {
    Ok(())
}

/// Nothing to do: the desktop draws its own border, if any.
pub fn popup_border(_h: Handle, _colour: Rgb) -> Result<(), String> {
    Ok(())
}

/// Animations on, as on Windows when the setting can't be read.
pub fn animations_enabled() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_type_decides_and_else_the_displays_there_are() {
        assert!(is_x11("x11", true, true));
        assert!(!is_x11("wayland", true, true));
        // WSL, and a desktop started by hand: no session type.
        assert!(
            !is_x11("", true, true),
            "a Wayland display makes it Wayland"
        );
        assert!(is_x11("", false, true));
        assert!(!is_x11("tty", false, false));
    }
}
