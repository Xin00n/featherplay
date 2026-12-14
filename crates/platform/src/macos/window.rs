//! Window operations on a window's `Handle` (its AppKit `NSView` here). The screens and the
//! menu bar come from AppKit (`NSScreen`), so the mini player drops from the menu bar icon as
//! it rises from the tray on Windows: the menu bar is a taskbar at the top (`taskbar`), and
//! `work_area_at` is the screen less the menu bar and the Dock (`visibleFrame`).
//! `bring_forward` activates the app and makes the window key, since a click on a menu bar
//! icon doesn't activate the app that owns it. The rest are stubs still: the watches are
//! made but never fire, and the title bar keeps the system's look
//! (`supports(Feature::TitleBarColour)` is false).
//!
//! Screen coordinates here are the ones winit and tray-icon use: physical pixels (points
//! times the screen's backing scale), from the top-left corner of the primary screen. AppKit
//! counts points up from the primary screen's bottom-left corner.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSScreen, NSView};
use objc2_foundation::NSRect;
use raw_window_handle::RawWindowHandle;

pub use crate::common::window::*;

use crate::{Feature, Unsupported};

/// Where the pointer is on screen: not read here.
pub fn pointer() -> Option<(i32, i32)> {
    None
}

/// A point on the screen the user is working on: not known here.
pub fn active_point() -> Option<(i32, i32)> {
    None
}

/// A window, as the window functions take it: here its AppKit view. Made from the windowing
/// library's raw handle (`from_raw`); its `Debug` prints it in hex.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Handle(usize);

impl Handle {
    /// The window `raw` names, if it's an AppKit view.
    pub fn from_raw(raw: RawWindowHandle) -> Option<Handle> {
        match raw {
            RawWindowHandle::AppKit(h) => Some(Handle(h.ns_view.as_ptr() as usize)),
            _ => None,
        }
    }
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NSView {:#x}", self.0)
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
/// system draws the title bar (`Feature::OwnTitleBar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptionState {
    pub hover: Option<CaptionButton>,
    pub pressed: Option<CaptionButton>,
    pub active: bool,
    pub maximised: bool,
}

/// Always an error: `Feature::OwnTitleBar` isn't supported here; the system's title bar stays.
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

/// Does nothing: the system's title bar has the window buttons.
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

/// Leaves the icon to the app bundle.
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

/// Activates the app and makes the window key and front: the mini player opened from the
/// menu bar icon (whose click doesn't activate the app), a second launch's Show. On the main
/// thread; elsewhere it does nothing.
pub fn bring_forward(h: Handle) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    #[allow(
        deprecated,
        reason = "activate() needs macOS 14; this works on 11 and later"
    )]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    // SAFETY: `h` holds the NSView winit made for a live window of ours, on its thread.
    let view: &NSView = unsafe { &*(h.0 as *const NSView) };
    if let Some(window) = view.window() {
        window.makeKeyAndOrderFront(None);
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

/// The menu bar, as a taskbar at the top of the primary screen: the strip above its work
/// area. `None` while it hides itself (it takes no room then), or off the main thread.
pub fn taskbar() -> Option<Taskbar> {
    let primary = screens().into_iter().next()?;
    let ((l, top, r, _), (_, work_top, _, _)) = (primary.rect, primary.work);
    (work_top > top).then_some(Taskbar {
        edge: Edge::Top,
        rect: (l, top, r, work_top),
    })
}

/// The work area (the screen less the menu bar and the Dock) of the screen at `(x, y)`, and
/// its scale; `None` off every screen, or off the main thread.
pub fn work_area_at(x: i32, y: i32) -> Option<(ScreenRect, f32)> {
    screens()
        .into_iter()
        .find(|s| inside((x, y), s.rect))
        .map(|s| (s.work, s.scale))
}

/// Every screen, with its work area and scale; the primary one (the menu bar's) first.
pub fn monitors() -> Vec<Monitor> {
    screens()
}

/// The screens, in AppKit's order (the primary one first); none off the main thread.
fn screens() -> Vec<Monitor> {
    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let all = NSScreen::screens(mtm);
    let Some(primary_height) = all.iter().next().map(|s| s.frame().size.height) else {
        return Vec::new();
    };
    all.iter()
        .enumerate()
        .map(|(i, screen)| {
            let scale = screen.backingScaleFactor();
            Monitor {
                rect: physical(screen.frame(), primary_height, scale),
                work: physical(screen.visibleFrame(), primary_height, scale),
                scale: scale as f32,
                primary: i == 0,
            }
        })
        .collect()
}

/// An AppKit rectangle (points, up from the primary screen's bottom-left corner) as physical
/// pixels from its top-left corner.
fn physical(r: NSRect, primary_height: f64, scale: f64) -> ScreenRect {
    let top = primary_height - (r.origin.y + r.size.height);
    let px = |v: f64| (v * scale).round() as i32;
    (
        px(r.origin.x),
        px(top),
        px(r.origin.x + r.size.width),
        px(top + r.size.height),
    )
}

fn inside((x, y): (i32, i32), (l, t, r, b): ScreenRect) -> bool {
    x >= l && x < r && y >= t && y < b
}

/// Not needed here: a window made maximised (winit's attribute) is mapped so by the window
/// manager or compositor, without showing first.
pub fn maximise_quietly(_h: Handle, _normal: Option<ScreenRect>) -> Result<(u32, u32), String> {
    Err("made maximised by its attributes on macOS".into())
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

/// Nothing to do: winit sets whether the window lets clicks through.
pub fn layered_opaque(_h: Handle) -> Result<(), String> {
    Ok(())
}

/// Nothing to do: the system draws its own border.
pub fn popup_border(_h: Handle, _colour: Rgb) -> Result<(), String> {
    Ok(())
}

/// Animations on, as on Windows when the setting can't be read.
pub fn animations_enabled() -> bool {
    true
}
