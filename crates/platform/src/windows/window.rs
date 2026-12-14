//! Window operations on a window's `Handle` (its HWND here): a title bar in the app's
//! colours, an opaque surface that's repainted whole when Windows drops it (or painted one
//! colour until a new GPU surface's first frame), a system backdrop under it (and Windows'
//! Transparency effects setting), the window icon,
//! minimising it and bringing it forward, and watching its theme, displays, size, presses and
//! taskbar button; Windows' animation setting. For the tray's mini player: the work area and
//! scale of the screen under a point, where the taskbar is, the popup's border, whether a press is what brought it
//! to the front, which window is in front, and presses anywhere on screen. For the sign-in
//! window: where a window's client area is, and a window frame's size. For the main window's
//! place between runs: the monitors, and its restored bounds. The main window's own title bar
//! is `title_bar`'s.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use raw_window_handle::RawWindowHandle;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_BB_ENABLE, DWM_BLURBEHIND, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE, DwmEnableBlurBehindWindow,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, GetUpdateRect, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETTASKBARPOS, APPBARDATA, DefSubclassProc,
    RemoveWindowSubclass, SHAppBarMessage, SUBCLASSPROC, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateIconFromResourceEx, DestroyIcon, GA_ROOT, GWL_EXSTYLE, GWL_STYLE,
    GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowPlacement, GetWindowRect, HC_ACTION, HHOOK, HICON, ICON_BIG, ICON_SMALL, IsIconic,
    IsZoomed, LR_DEFAULTCOLOR, LWA_ALPHA, MONITORINFOF_PRIMARY, MSLLHOOKSTRUCT,
    RegisterWindowMessageW, SC_MINIMIZE, SC_RESTORE, SET_WINDOW_POS_FLAGS, SIZE_MAXIMIZED,
    SIZE_MINIMIZED, SIZE_RESTORED, SPI_GETCLIENTAREAANIMATION, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos, SetWindowsHookExW,
    SystemParametersInfoW, UnhookWindowsHookEx, WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE,
    WINDOWPLACEMENT, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
    WM_MOUSEACTIVATE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_POINTERACTIVATE, WM_POINTERDOWN,
    WM_RBUTTONDOWN, WM_SETICON, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_XBUTTONDOWN,
    WPF_RESTORETOMAXIMIZED, WS_OVERLAPPEDWINDOW, WindowFromPoint,
};

pub use crate::common::window::*;

mod title_bar;
pub use title_bar::{CaptionState, caption_button, contrast, own_title_bar, set_own_title_bar};

thread_local! {
    /// The icon handles `set_icon` made that a window may still hold; each is destroyed
    /// once WM_SETICON hands it back as replaced.
    static MADE: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
}

/// A window, as the window functions take it: here its HWND. Made from the windowing
/// library's raw handle (`from_raw`); its `Debug` prints the HWND in hex.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Handle(isize);

impl Handle {
    /// The window `raw` names, if it's a Win32 window.
    pub fn from_raw(raw: RawWindowHandle) -> Option<Handle> {
        match raw {
            RawWindowHandle::Win32(h) => Some(Handle(h.hwnd.get())),
            _ => None,
        }
    }

    pub(crate) fn from_hwnd(h: HWND) -> Handle {
        Handle(h.0 as isize)
    }

    pub(crate) fn hwnd(self) -> HWND {
        HWND(self.0 as *mut c_void)
    }
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

/// The title bar in the app's own colours: dark or light caption buttons, and `colours`' caption
/// colour and title colour, so it matches the app even when Windows' app mode differs. `None`
/// puts Windows' own colours back: under the app's own title bar (`own_title_bar`), where a
/// system backdrop (`backdrop`) can then run through the caption, and under Windows' caption
/// while a backdrop is on. Caption and text colours need Windows 11; older versions
/// keep the plain dark or light title bar.
pub fn title_bar(h: Handle, dark: bool, colours: Option<(Rgb, Rgb)>) -> Result<(), String> {
    use windows::Win32::Graphics::Dwm::DWMWA_COLOR_DEFAULT;
    set(
        h,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &windows::core::BOOL::from(dark),
    )?;
    let (caption, text) = colours.map_or((DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT), |(c, t)| {
        (colorref(c).0, colorref(t).0)
    });
    set(h, DWMWA_CAPTION_COLOR, &caption)?;
    set(h, DWMWA_TEXT_COLOR, &text)
}

/// Sets DWM's immersive dark mode on `h` without touching caption colours: used for
/// borderless popups (Mini Player, Quick Search) so Windows renders Dark vs Light Mica,
/// Mica Alt, or Acrylic properly.
pub fn dark_mode(h: Handle, dark: bool) -> Result<(), String> {
    set(
        h,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &windows::core::BOOL::from(dark),
    )
}

/// Makes DWM ignore the client area's alpha. Slint asks winit for a transparent window,
/// which on Windows turns on blur-behind with an empty region: every pixel the renderer
/// hasn't painted (alpha 0) then shows the windows behind. The app is opaque throughout, or
/// lets only a system backdrop through (`backdrop`).
pub fn opaque(h: Handle) -> Result<(), String> {
    let off = DWM_BLURBEHIND {
        dwFlags: DWM_BB_ENABLE,
        fEnable: false.into(),
        ..Default::default()
    };
    // SAFETY: a live HWND and a filled-in DWM_BLURBEHIND.
    unsafe { DwmEnableBlurBehindWindow(h.hwnd(), &off) }.map_err(|e| e.message())
}

// Declared here rather than turning on the `windows` crate's `Win32_UI_Controls` for MARGINS.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Margins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmExtendFrameIntoClientArea(hwnd: HWND, margins: *const Margins) -> windows::core::HRESULT;
}

/// Puts `backdrop` under the window, or takes it away (`None`: the window's own ground, as
/// before). With one, DWM draws the material behind the whole window, the frame extended over
/// the client area (`glass`), so the client area's alpha lets it through (the app's own title
/// bar has taken the caption out of the frame; with Windows' caption, it shows there too). The
/// window stays `opaque`'s otherwise: blur-behind off, so only the frame's material shows
/// through, never the windows behind. The caption's colour must be Windows' own meanwhile
/// (`title_bar(.., None)`), or it covers the material. Windows 11 22H2 and later
/// (`Feature::Backdrop`); earlier builds refuse the attribute.
pub fn backdrop(h: Handle, backdrop: Option<Backdrop>) -> Result<(), String> {
    use windows::Win32::Graphics::Dwm::{
        DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE,
    };
    let kind = match backdrop {
        None => DWMSBT_AUTO,
        Some(Backdrop::Mica) => DWMSBT_MAINWINDOW,
        Some(Backdrop::MicaAlt) => DWMSBT_TABBEDWINDOW,
        Some(Backdrop::Acrylic) => DWMSBT_TRANSIENTWINDOW,
    };
    let hwnd = h.hwnd();
    // Extend from the bottom by the client height and track `WM_SIZE` (`glass_proc`), keeping
    // the top margin at 0 so DWM never draws ghost caption buttons (`WS_SYSMENU`, which winit
    // keeps even on undecorated popups) into the client area.
    // SAFETY: a live HWND of this thread; `glass_proc` keeps no data.
    let followed = unsafe {
        if backdrop.is_some() {
            SetWindowSubclass(hwnd, Some(glass_proc), GLASS_SUBCLASS, 0).as_bool()
        } else {
            let _ = RemoveWindowSubclass(hwnd, Some(glass_proc), GLASS_SUBCLASS);
            true
        }
    };
    if !followed {
        return Err("SetWindowSubclass failed".into());
    }
    extend(hwnd, glass(backdrop.is_some(), client_size(hwnd).1))?;
    set(h, DWMWA_SYSTEMBACKDROP_TYPE, &kind)?;
    // Notify DWM to re-evaluate the frame and backdrop material immediately (for example when
    // switching directly between Mica and Mica Alt on an already-shown window).
    // SAFETY: handle-only call with no move, resize, z-order or activation change.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SET_WINDOW_POS_FLAGS(
                SWP_FRAMECHANGED.0
                    | SWP_NOMOVE.0
                    | SWP_NOSIZE.0
                    | SWP_NOZORDER.0
                    | SWP_NOACTIVATE.0,
            ),
        )
    };
    Ok(())
}

/// The frame's margins into a client area `height` pixels tall: none without a backdrop; with
/// one, the whole client area, measured from the bottom. The top margin stays 0: DWM draws its
/// own window buttons (`WS_SYSMENU`'s) in the frame's top band, and with the frame extended
/// all over (-1) that band is the whole client area, so under the app's own title bar they
/// showed through its see-through row, a few pixels off the app's buttons. A bottom band as
/// tall as the client area lets the material through the same pixels, and DWM draws no
/// buttons in it. Windows' own caption, when the app's bar is off, is frame and keeps them.
fn glass(on: bool, height: u32) -> Margins {
    Margins {
        left: 0,
        right: 0,
        top: 0,
        bottom: if on {
            i32::try_from(height).unwrap_or(i32::MAX)
        } else {
            0
        },
    }
}

/// Extends the window's frame by `margins` into its client area.
fn extend(hwnd: HWND, margins: Margins) -> Result<(), String> {
    // SAFETY: a live HWND and a MARGINS on the stack.
    unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }
        .ok()
        .map_err(|e| e.message())
}

/// The subclass that keeps a backdrop's frame over the whole client area (`backdrop`).
const GLASS_SUBCLASS: usize = 0xfea7_0012;

/// Extends the frame again to the client area's new height at each WM_SIZE (but a minimise's),
/// before the window handles it, so a window that grows shows the material in its new rows.
unsafe extern "system" fn glass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_SIZE && wparam.0 as u32 != SIZE_MINIMIZED {
        let height = ((lparam.0 >> 16) & 0xffff) as u32;
        if let Err(e) = extend(hwnd, glass(true, height)) {
            log::warn!("backdrop: {e}");
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: the window is going; the subclass holds nothing to free.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(glass_proc), GLASS_SUBCLASS) };
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Windows' "Transparency effects" (Settings > Personalization > Colors): off, a backdrop shows
/// as its plain colour. On when it can't be read, as Windows has it by default.
pub fn transparency_effects() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let mut value = 1u32;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: the data pointer is `value`, the 4 bytes `len` says it has, and RRF_RT_REG_DWORD
    // makes the call fail rather than write anything but a DWORD; the names are static
    // NUL-terminated strings.
    let res = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            windows::core::w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut len),
        )
    };
    res.is_err() || value != 0
}

/// Keeps a window that winit has just made click-through visible and opaque. Winit makes a
/// window let clicks through (`set_cursor_hittest(false)`) with the extended styles
/// WS_EX_TRANSPARENT and WS_EX_LAYERED; a layered window shows nothing until it's given its
/// opacity, which winit never does. Call it after each such change: dropping WS_EX_LAYERED
/// forgets the opacity.
pub fn layered_opaque(h: Handle) -> Result<(), String> {
    // SAFETY: a handle-only call; a stale or non-layered window makes it fail.
    unsafe { SetLayeredWindowAttributes(h.hwnd(), COLORREF(0), 255, LWA_ALPHA) }
        .map_err(|e| e.message())
}

/// Puts `proc` on the window as its subclass `id`, with `data` boxed as the procedure's
/// `dwRefData`. The box's pointer; an error, with `data` dropped, if the subclass didn't go in.
///
/// # Safety
/// `hwnd` is a live window of this thread, and `proc` reads `dwRefData` as a `*const T` and
/// frees the box once it's done with it (at WM_NCDESTROY, or its owner's drop after removing
/// the subclass).
pub(crate) unsafe fn subclass<T>(
    hwnd: HWND,
    proc: SUBCLASSPROC,
    id: usize,
    data: T,
) -> Result<*mut T, String> {
    let data = Box::into_raw(Box::new(data));
    // SAFETY: the caller's contract; `data` stays valid until `proc` frees it.
    if unsafe { SetWindowSubclass(hwnd, proc, id, data as usize) }.as_bool() {
        Ok(data)
    } else {
        // SAFETY: never shared, the subclass wasn't installed.
        drop(unsafe { Box::from_raw(data) });
        Err("SetWindowSubclass failed".into())
    }
}

/// The subclass that watches paints (`repaint_when_invalidated`).
const REPAINT_SUBCLASS: usize = 0xfea7_0002;

/// Runs a WM_PAINT's drawing, the second argument (`repaint_when_invalidated`).
type AroundPaint = Box<dyn Fn(bool, &mut dyn FnMut())>;

/// What the paint subclass calls.
struct Paints {
    invalidated: Box<dyn Fn()>,
    around_paint: AroundPaint,
    wheel: Box<dyn Fn(i16)>,
}

/// Calls `invalidated` when Windows asks for a repaint of its own (restored from minimized,
/// a display change): a WM_PAINT with an update region. The renderer's own redraws carry
/// none (winit requests them with RDW_INTERNALPAINT). It runs before winit draws in that
/// same WM_PAINT, so a repaint of everything asked for there makes that frame whole.
///
/// Each WM_PAINT's drawing (winit's, inside the window procedure) runs inside
/// `around_paint(whole, paint)`, which should call `paint` once: a measurement can time it.
/// `whole` is whether that paint had an update region. `wheel` gets each WM_MOUSEWHEEL's
/// delta, in 120ths of a notch.
pub fn repaint_when_invalidated(
    h: Handle,
    invalidated: impl Fn() + 'static,
    around_paint: impl Fn(bool, &mut dyn FnMut()) + 'static,
    wheel: impl Fn(i16) + 'static,
) -> Result<(), String> {
    let paints = Paints {
        invalidated: Box::new(invalidated),
        around_paint: Box::new(around_paint),
        wheel: Box::new(wheel),
    };
    // SAFETY: a live HWND on this thread; `repaint_proc` reads its data as `Paints` and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(repaint_proc), REPAINT_SUBCLASS, paints) }?;
    Ok(())
}

unsafe extern "system" fn repaint_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_PAINT {
        // SAFETY: `data` is the box from `repaint_when_invalidated`, alive until WM_NCDESTROY.
        let paints = unsafe { &*(data as *const Paints) };
        // SAFETY: a live HWND; no rectangle is asked for, nothing is erased.
        let whole = unsafe { GetUpdateRect(hwnd, None, false) }.as_bool();
        if whole {
            (paints.invalidated)();
        }
        let mut result = None;
        (paints.around_paint)(whole, &mut || {
            // SAFETY: the arguments this subclass was called with.
            result = Some(unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) });
        });
        if let Some(result) = result {
            return result;
        }
    } else if msg == WM_MOUSEWHEEL {
        // SAFETY: `data` is the box from `repaint_when_invalidated`, alive until WM_NCDESTROY.
        let paints = unsafe { &*(data as *const Paints) };
        // The wheel delta, in 120ths of a notch: fractions come from a precision touchpad, a
        // free-spinning wheel or a mouse driver's own smooth scrolling.
        (paints.wheel)(((wparam.0 >> 16) & 0xffff) as u16 as i16);
    } else if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(repaint_proc), REPAINT_SUBCLASS);
            drop(Box::from_raw(data as *mut Paints));
        }
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// One DWM window attribute.
fn set<T>(h: Handle, attr: DWMWINDOWATTRIBUTE, value: &T) -> Result<(), String> {
    // SAFETY: a live HWND and a pointer to a value of the size given.
    unsafe {
        DwmSetWindowAttribute(
            h.hwnd(),
            attr,
            value as *const T as *const c_void,
            size_of::<T>() as u32,
        )
    }
    .map_err(|e| e.message())
}

/// A Win32 COLORREF (0x00BBGGRR).
fn colorref(c: Rgb) -> COLORREF {
    COLORREF(u32::from(c.red) | u32::from(c.green) << 8 | u32::from(c.blue) << 16)
}

/// Sets the title bar (small) and taskbar (big) icons, sized for `scale`, from the PNG
/// entries of `ico` (an `.ico` file's bytes). Call it again with the other drawing when the
/// taskbar's theme changes (`when_colours_change`).
pub fn set_icon(h: Handle, scale: f32, ico: &[u8]) -> Result<(), String> {
    for (which, base) in [(ICON_SMALL, 16.0), (ICON_BIG, 32.0)] {
        let px = (base * scale).round() as i32;
        let png = ico_entry(ico, px as u32).ok_or("no icon entry")?;
        // SAFETY: PNG icon bits (accepted since Vista); the icon lives as long as the window.
        let icon =
            unsafe { CreateIconFromResourceEx(png, true, 0x0003_0000, px, px, LR_DEFAULTCOLOR) }
                .map_err(|e| e.message())?;
        // SAFETY: a live HWND; WM_SETICON takes the icon handle as LPARAM and returns the
        // one it replaces.
        let old = unsafe {
            SendMessageW(
                h.hwnd(),
                WM_SETICON,
                Some(WPARAM(which as usize)),
                Some(LPARAM(icon.0 as isize)),
            )
        };
        MADE.with(|m| {
            let mut m = m.borrow_mut();
            m.push(icon.0 as isize);
            if old.0 != 0
                && let Some(i) = m.iter().position(|&o| o == old.0)
            {
                m.swap_remove(i);
                // SAFETY: an icon made here, which no window holds any more.
                let _ = unsafe { DestroyIcon(HICON(old.0 as *mut c_void)) };
            }
        });
    }
    Ok(())
}

/// The subclass that watches theme changes (`when_colours_change`).
const COLOURS_SUBCLASS: usize = 0xfea7_0003;

/// What the colours subclass calls (`when_colours_change`).
struct Colours {
    changed: Box<dyn Fn()>,
    handled: Box<dyn Fn()>,
}

/// Calls `changed` when Windows' light/dark settings change (a WM_SETTINGCHANGE for
/// "ImmersiveColorSet"), before the window handles it, so the window icon can follow the
/// taskbar's theme; and `handled` after the window has handled any WM_SETTINGCHANGE. winit
/// puts Windows' own dark or light mode back on the window at each one (with no theme asked
/// of it), which picks the caption buttons' and a system backdrop's variant: `handled` sets
/// the app's again.
pub fn when_colours_change(
    h: Handle,
    changed: impl Fn() + 'static,
    handled: impl Fn() + 'static,
) -> Result<(), String> {
    let data = Colours {
        changed: Box::new(changed),
        handled: Box::new(handled),
    };
    // SAFETY: a live HWND on this thread; `colours_proc` reads its data as `Colours` and
    // frees it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(colours_proc), COLOURS_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn colours_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_SETTINGCHANGE {
        // SAFETY: `data` is the box from `when_colours_change`, alive until WM_NCDESTROY.
        let colours = unsafe { &*(data as *const Colours) };
        // SAFETY: for WM_SETTINGCHANGE, LPARAM is null or a NUL-terminated UTF-16 string.
        if unsafe { is_colour_set(lparam) } {
            (colours.changed)();
        }
        // SAFETY: the arguments this subclass was called with.
        let handled = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        (colours.handled)();
        return handled;
    } else if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(colours_proc), COLOURS_SUBCLASS);
            drop(Box::from_raw(data as *mut Colours));
        }
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// The subclass that watches minimising (`when_minimised`).
const MINIMISED_SUBCLASS: usize = 0xfea7_0005;

type Minimised = Box<dyn Fn(bool)>;

/// Calls `changed(true)` when the window is minimised and `changed(false)` when it's restored
/// or maximised (WM_SIZE), after the window has handled the message. It may be called again
/// for the same state (each restore or resize sends one).
pub fn when_minimised(h: Handle, changed: impl Fn(bool) + 'static) -> Result<(), String> {
    let data = Box::new(changed) as Minimised;
    // SAFETY: a live HWND on this thread; `minimised_proc` reads its data as this and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(minimised_proc), MINIMISED_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn minimised_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(minimised_proc), MINIMISED_SUBCLASS);
            drop(Box::from_raw(data as *mut Minimised));
        }
        // SAFETY: the arguments this subclass was called with.
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: the arguments this subclass was called with.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_SIZE {
        // SAFETY: `data` is the box from `when_minimised`, alive until WM_NCDESTROY.
        let changed = unsafe { &*(data as *const Minimised) };
        match wparam.0 as u32 {
            SIZE_MINIMIZED => changed(true),
            SIZE_RESTORED | SIZE_MAXIMIZED => changed(false),
            _ => {}
        }
    }
    result
}

/// The subclass that hears a minimised window start coming back (`when_restoring`).
const RESTORING_SUBCLASS: usize = 0xfea7_0014;

type Restoring = Box<dyn Fn()>;

/// Calls `restoring` when a minimised window starts coming back, restored or maximised, by
/// any way (its taskbar button, Alt+Tab, `bring_forward`): Windows asks it first
/// (WM_QUERYOPEN), before it moves the window out of the taskbar button and shows it at its
/// size, with its old pixels dropped. The answer stays Windows' default, yes.
pub fn when_restoring(h: Handle, restoring: impl Fn() + 'static) -> Result<(), String> {
    let data = Box::new(restoring) as Restoring;
    // SAFETY: a live HWND on this thread; `restoring_proc` reads its data as this and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(restoring_proc), RESTORING_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn restoring_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::WM_QUERYOPEN;
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(restoring_proc), RESTORING_SUBCLASS);
            drop(Box::from_raw(data as *mut Restoring));
        }
    } else if msg == WM_QUERYOPEN {
        // SAFETY: `data` is the box from `when_restoring`, alive until WM_NCDESTROY.
        let restoring = unsafe { &*(data as *const Restoring) };
        restoring();
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// The subclass that watches the displays (`when_displays_change`).
const DISPLAYS_SUBCLASS: usize = 0xfea7_0004;

type Changed = Box<dyn Fn()>;

/// Calls `changed` after something that may change the displays' scale: the window's own
/// scale (WM_DPICHANGED), a display added, removed or resized (WM_DISPLAYCHANGE), or a
/// setting (WM_SETTINGCHANGE, which a new scale on the primary display sends), so the tray
/// icon can be drawn for its new size. `changed` should be cheap when nothing changed.
pub fn when_displays_change(h: Handle, changed: impl Fn() + 'static) -> Result<(), String> {
    let data = Box::new(changed) as Changed;
    // SAFETY: a live HWND on this thread; `displays_proc` reads its data as this and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(displays_proc), DISPLAYS_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn displays_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(displays_proc), DISPLAYS_SUBCLASS);
            drop(Box::from_raw(data as *mut Changed));
        }
        // SAFETY: the arguments this subclass was called with.
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    // The window handles the message first, then the icon follows.
    // SAFETY: the arguments this subclass was called with.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if matches!(msg, WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE) {
        // SAFETY: `data` is the box from `when_displays_change`, alive until WM_NCDESTROY.
        let changed = unsafe { &*(data as *const Changed) };
        changed();
    }
    result
}

/// The subclass that watches the user moving or sizing the window (`when_sizing`). Far from
/// the others' numbers, which other changes may add to.
const SIZING_SUBCLASS: usize = 0xfea7_0010;

type Sizing = Box<dyn Fn(bool)>;

/// Calls `changed(true)` when the user starts moving or sizing the window by its frame or
/// title bar (WM_ENTERSIZEMOVE, before the window handles it) and `changed(false)` when they
/// let go (WM_EXITSIZEMOVE, after). Windows runs its own loop in between, applying the
/// drag's next step once the window has painted the last one.
pub fn when_sizing(h: Handle, changed: impl Fn(bool) + 'static) -> Result<(), String> {
    let data = Box::new(changed) as Sizing;
    // SAFETY: a live HWND on this thread; `sizing_proc` reads its data as this and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(sizing_proc), SIZING_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn sizing_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE};
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(sizing_proc), SIZING_SUBCLASS);
            drop(Box::from_raw(data as *mut Sizing));
        }
        // SAFETY: the arguments this subclass was called with.
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: `data` is the box from `when_sizing`, alive until WM_NCDESTROY.
    let changed = unsafe { &*(data as *const Sizing) };
    if msg == WM_ENTERSIZEMOVE {
        changed(true);
    }
    // SAFETY: the arguments this subclass was called with.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_EXITSIZEMOVE {
        changed(false);
    }
    result
}

/// Whether a WM_SETTINGCHANGE's LPARAM names "ImmersiveColorSet".
///
/// # Safety
/// `lparam` is null or points to a NUL-terminated UTF-16 string.
unsafe fn is_colour_set(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    let name = windows::core::PCWSTR(lparam.0 as *const u16);
    let want = windows::core::w!("ImmersiveColorSet");
    // SAFETY: the caller's contract; `w!` is a NUL-terminated static.
    unsafe { name.as_wide() == want.as_wide() }
}

/// Restores the window if it's minimized and brings it to the front. The restore goes the
/// way the title bar's and taskbar's do (WM_SYSCOMMAND), so winit's own minimised state
/// follows and Windows plays its restore animation where it plays one; a window minimised
/// from maximised comes back maximised.
pub fn bring_forward(h: Handle) {
    // SAFETY: handle-only calls; a stale handle makes them fail, nothing is dereferenced.
    unsafe {
        if IsIconic(h.hwnd()).as_bool() {
            SendMessageW(
                h.hwnd(),
                WM_SYSCOMMAND,
                Some(WPARAM(SC_RESTORE as usize)),
                None,
            );
        }
        let _ = SetForegroundWindow(h.hwnd());
    }
}

/// Minimises the window as its title bar button does (WM_SYSCOMMAND, so winit's state
/// follows), with Windows' minimise animation where it plays one.
pub fn minimise(h: Handle) {
    // SAFETY: a handle-only message; a stale handle makes it fail.
    unsafe {
        SendMessageW(
            h.hwnd(),
            WM_SYSCOMMAND,
            Some(WPARAM(SC_MINIMIZE as usize)),
            None,
        );
    }
}

/// The subclass that watches presses (`when_pressed`).
const PRESSED_SUBCLASS: usize = 0xfea7_0007;

/// Whether an activation by a press came since the last press, and the callback, for
/// `pressed_proc`.
type Pressed = (Cell<bool>, Box<dyn Fn(bool)>);

/// Calls `pressed(from_behind)` each time a mouse button, a finger or a pen goes down in the
/// window: `from_behind` when that press is what activates it (Windows sends an inactive
/// window WM_MOUSEACTIVATE, or WM_POINTERACTIVATE for touch and pen, just before the press
/// reaches it). By the time the press arrives, the window is already in front either way.
pub fn when_pressed(h: Handle, pressed: impl Fn(bool) + 'static) -> Result<(), String> {
    let data = (Cell::new(false), Box::new(pressed) as Box<dyn Fn(bool)>);
    // SAFETY: a live HWND on this thread; `pressed_proc` reads its data as this and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(pressed_proc), PRESSED_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn pressed_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(pressed_proc), PRESSED_SUBCLASS);
            drop(Box::from_raw(data as *mut Pressed));
        }
    } else if matches!(msg, WM_MOUSEACTIVATE | WM_POINTERACTIVATE) {
        // SAFETY: `data` is the box from `when_pressed`, alive until WM_NCDESTROY.
        let (activating, _) = unsafe { &*(data as *const Pressed) };
        activating.set(true);
    } else if matches!(
        msg,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_POINTERDOWN
    ) {
        // SAFETY: `data` is the box from `when_pressed`, alive until WM_NCDESTROY.
        let (activating, pressed) = unsafe { &*(data as *const Pressed) };
        pressed(activating.take());
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// The window in front (`GetForegroundWindow`) and its class, or `None` while no window is
/// in front, as for a moment while Windows switches.
pub fn foreground() -> Option<Foreground> {
    // SAFETY: no preconditions; it returns null when no window is in front.
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() {
        return None;
    }
    Some(Foreground {
        window: Handle::from_hwnd(h),
        class: class_of(h),
    })
}

/// A point on the screen the user is working on (physical pixels), for a window to open
/// there: the centre of the window in front, else the pointer.
pub fn active_point() -> Option<(i32, i32)> {
    // SAFETY: no preconditions; null when no window is in front.
    let front = unsafe { GetForegroundWindow() };
    let mut r = RECT::default();
    // SAFETY: a window handle (a null or stale one fails) and an out-parameter.
    if !front.is_invalid() && unsafe { GetWindowRect(front, &mut r) }.is_ok() {
        return Some(((r.left + r.right) / 2, (r.top + r.bottom) / 2));
    }
    let mut p = POINT::default();
    // SAFETY: an out-parameter.
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
}

/// A window's class, as `GetClassNameW` gives it; empty for no window or a stale handle.
fn class_of(h: HWND) -> String {
    let mut name = [0u16; 256];
    // SAFETY: a window handle and a buffer of the length the slice gives; a null or stale
    // handle makes it return 0.
    let len = unsafe { GetClassNameW(h, &mut name) };
    let len = usize::try_from(len).unwrap_or(0).min(name.len());
    String::from_utf16_lossy(&name[..len])
}

thread_local! {
    /// What `press_hook` tells of each press, while a `PressWatch` lives on this thread.
    static ON_PRESS: Cell<Option<fn(&str)>> = const { Cell::new(None) };
}

/// The low-level mouse hook `watch_presses` installed; dropping it removes the hook.
pub struct PressWatch(HHOOK);

impl Drop for PressWatch {
    fn drop(&mut self) {
        ON_PRESS.set(None);
        // SAFETY: the hook `watch_presses` installed on this thread, removed once, here.
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

/// Calls `on_press(class)` each time a mouse button goes down anywhere on screen, with the
/// class of the top-level window under it (a touch or pen tap may never reach the hook), until the returned watch is dropped. One watch at a time per thread, on
/// a thread that pumps messages (the UI thread): Windows calls the hook from its message
/// loop, before the press reaches the window, and waits for it, so `on_press` must be quick.
pub fn watch_presses(on_press: fn(&str)) -> Result<PressWatch, String> {
    // SAFETY: no preconditions; null asks for the exe's own module.
    let module = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("module: {e}"))?;
    // SAFETY: `press_hook` has the hook procedure's signature and lives as long as the exe.
    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(press_hook), Some(module.into()), 0) }
        .map_err(|e| format!("SetWindowsHookExW: {e}"))?;
    ON_PRESS.set(Some(on_press));
    Ok(PressWatch(hook))
}

unsafe extern "system" fn press_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let down = matches!(
        u32::try_from(wparam.0),
        Ok(WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN)
    );
    if let (true, Ok(HC_ACTION), Some(on_press)) = (down, u32::try_from(code), ON_PRESS.get()) {
        // SAFETY: for HC_ACTION, `lparam` points at this event's MSLLHOOKSTRUCT.
        let at = unsafe { (*(lparam.0 as *const MSLLHOOKSTRUCT)).pt };
        // SAFETY: plain lookups; no window under the point gives null, whose class is empty.
        let root = unsafe { GetAncestor(WindowFromPoint(at), GA_ROOT) };
        on_press(&class_of(root));
    }
    // SAFETY: the arguments this hook was called with.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Whether the window is minimised (hidden or not).
pub fn is_minimised(h: Handle) -> bool {
    // SAFETY: a handle-only call; a stale handle reads as not minimised.
    unsafe { IsIconic(h.hwnd()) }.as_bool()
}

/// Where the window's client area starts on screen, in physical pixels.
pub fn client_origin(h: Handle) -> Option<(i32, i32)> {
    let mut p = POINT::default();
    // SAFETY: a handle and an out-parameter; a stale handle fails.
    unsafe { ClientToScreen(h.hwnd(), &mut p) }
        .as_bool()
        .then_some((p.x, p.y))
}

/// The frame Windows draws round a titled, resizable window's client area at `scale` (the
/// borders, invisible ones included, and the title bar): left, top, right, bottom, in
/// physical pixels; none where Windows can't say. The style is the one winit gives a window
/// with decorations that can be resized (the sign-in window); a fixed-size one has a thinner
/// frame.
pub fn frame_insets(scale: f32) -> ScreenRect {
    let mut r = RECT::default();
    let dpi = (scale * 96.0).round() as u32;
    // SAFETY: an in-out rectangle; the styles are plain flags.
    match unsafe {
        AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0), dpi)
    } {
        Ok(()) => (-r.left, -r.top, r.right, r.bottom),
        Err(_) => (0, 0, 0, 0),
    }
}

/// The subclass that watches the taskbar button (`when_taskbar_button`).
const BUTTON_SUBCLASS: usize = 0xfea7_0006;

/// The registered "TaskbarButtonCreated" message and the callback, for `button_proc`.
type Button = (u32, Box<dyn Fn()>);

/// Calls `created` each time the taskbar has made the window's button ("TaskbarButtonCreated":
/// when the window shows, and again after Explorer restarts), after the window has handled it.
pub fn when_taskbar_button(h: Handle, created: impl Fn() + 'static) -> Result<(), String> {
    // SAFETY: a NUL-terminated static name.
    let msg = unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarButtonCreated")) };
    if msg == 0 {
        return Err("RegisterWindowMessage(TaskbarButtonCreated) failed".into());
    }
    let data = (msg, Box::new(created) as Box<dyn Fn()>);
    // SAFETY: a live HWND on this thread; `button_proc` reads its data as this and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(button_proc), BUTTON_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(button_proc), BUTTON_SUBCLASS);
            drop(Box::from_raw(data as *mut Button));
        }
        // SAFETY: the arguments this subclass was called with.
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: the arguments this subclass was called with.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    // SAFETY: `data` is the box from `when_taskbar_button`, alive until WM_NCDESTROY.
    let (created_msg, created) = unsafe { &*(data as *const Button) };
    if msg == *created_msg {
        created();
    }
    result
}

/// The work area (the screen less the taskbar) of the monitor nearest to a point, and that
/// monitor's scale factor, both in physical pixels.
pub fn work_area_at(x: i32, y: i32) -> Option<(ScreenRect, f32)> {
    // SAFETY: MonitorFromPoint has no preconditions; NEAREST always returns a monitor.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_of(monitor).map(|m| (m.work, m.scale))
}

/// Every monitor there is now, with its work area and scale.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(
        monitor: HMONITOR,
        _dc: HDC,
        _clip: *mut RECT,
        found: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: `found` is the list `monitors` passed, alive for the whole enumeration.
        let found = unsafe { &mut *(found.0 as *mut Vec<Monitor>) };
        found.extend(monitor_of(monitor));
        true.into()
    }
    let mut found: Vec<Monitor> = Vec::new();
    // SAFETY: the whole virtual screen (no DC, no clip); the callback gets `found`, which
    // outlives the call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(each),
            LPARAM(&mut found as *mut Vec<Monitor> as isize),
        )
    };
    found
}

/// A monitor's rectangle, work area and scale.
fn monitor_of(monitor: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a monitor handle and a MONITORINFO with its size filled in.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let (mut dpi_x, mut dpi_y) = (96, 96);
    // SAFETY: a monitor handle and two out-parameters.
    let scale =
        match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } {
            Ok(()) => dpi_x as f32 / 96.0,
            Err(_) => 1.0,
        };
    let rect = |r: RECT| (r.left, r.top, r.right, r.bottom);
    Some(Monitor {
        rect: rect(info.rcMonitor),
        work: rect(info.rcWork),
        scale,
        primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

/// Maximises the window on the monitor it's on without showing it or taking the focus: one
/// not shown yet appears maximised when it's shown, one on screen becomes maximised where it
/// is. Restoring it brings back the bounds it had. `ShowWindow`'s maximise would show a hidden
/// window at once, unpainted, and activate it either way.
///
/// This is what `CreateWindowEx` makes of a window created with `WS_MAXIMIZE`: the style, and
/// the work area with the frame's sizing border off screen on every side, as Windows places a
/// maximised window.
///
/// `normal` is the outer rectangle (screen coordinates, physical pixels) restoring it brings
/// back, for a window made at its maximised bounds; `None` keeps the bounds it has. Returns
/// its client area's size now, physical pixels.
pub fn maximise_quietly(h: Handle, normal: Option<ScreenRect>) -> Result<(u32, u32), String> {
    use windows::Win32::Graphics::Gdi::MonitorFromWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsWindowVisible, SW_HIDE, SW_SHOWNA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER,
        SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, WS_MAXIMIZE,
    };
    let hwnd = h.hwnd();
    let before = client_size(hwnd);
    // SAFETY: a handle-only call; NEAREST always returns a monitor.
    let monitor = monitor_of(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
        .ok_or("no monitor")?;
    // SAFETY: handle-only reads; a stale handle reads 0 and as hidden.
    let (style, ex_style, shown) = unsafe {
        (
            GetWindowLongPtrW(hwnd, GWL_STYLE),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
            IsWindowVisible(hwnd).as_bool(),
        )
    };
    let mut frame = RECT::default();
    let dpi = (monitor.scale * 96.0).round() as u32;
    // SAFETY: an in-out rectangle; the styles are plain flags.
    unsafe {
        AdjustWindowRectExForDpi(
            &mut frame,
            WINDOW_STYLE(style as u32),
            false,
            WINDOW_EX_STYLE(ex_style as u32),
            dpi,
        )
    }
    .map_err(|e| e.message())?;
    let border = -frame.left;
    let (l, t, r, b) = monitor.work;
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: a window handle and a WINDOWPLACEMENT with its length filled in.
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.map_err(|e| e.message())?;
    if let Some((l, t, r, b)) = normal {
        let rect = RECT {
            left: l,
            top: t,
            right: r,
            bottom: b,
        };
        // SAFETY: a rectangle on the stack; NEAREST always returns a monitor.
        let on = monitor_of(unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) })
            .ok_or("no monitor")?;
        // In workspace coordinates, which start at the work area's corner (`restored_bounds`).
        let (dx, dy) = (on.work.0 - on.rect.0, on.work.1 - on.rect.1);
        placement.rcNormalPosition = RECT {
            left: l - dx,
            top: t - dy,
            right: r - dx,
            bottom: b - dy,
        };
    }
    // SAFETY: a window of this thread and plain flags; neither shown (no SWP_SHOWWINDOW) nor
    // activated.
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_MAXIMIZE.0 as isize);
        SetWindowPos(
            hwnd,
            None,
            l - border,
            t - border,
            r - l + 2 * border,
            b - t + 2 * border,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
    }
    .map_err(|e| e.message())?;
    let after = client_size(hwnd);
    if after == before {
        // Made at its maximised bounds, its client area kept its size, and Windows sends no
        // WM_SIZE for that: winit learns from one that the window is maximised, and without
        // it would drop WS_MAXIMIZE at its next change of the window's styles.
        let size = (after.0 & 0xffff) | (after.1 & 0xffff) << 16;
        // SAFETY: a window of this thread; WM_SIZE carries no pointers.
        unsafe {
            SendMessageW(
                hwnd,
                WM_SIZE,
                Some(WPARAM(SIZE_MAXIMIZED as usize)),
                Some(LPARAM(size as isize)),
            )
        };
    }
    // The move took the maximised bounds as the ones to restore to: the old ones (or `normal`)
    // go back, and the window stays as shown or hidden as it was.
    placement.showCmd = if shown { SW_SHOWNA } else { SW_HIDE }.0 as u32;
    // SAFETY: the placement read above, for the same window.
    unsafe { SetWindowPlacement(hwnd, &placement) }.map_err(|e| e.message())?;
    Ok(after)
}

/// The size of the window's client area, physical pixels; zero for a stale handle.
fn client_size(hwnd: HWND) -> (u32, u32) {
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut r = RECT::default();
    // SAFETY: a handle and an out-parameter; a stale handle fails and leaves it empty.
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    let side = |a: i32, b: i32| u32::try_from(b - a).unwrap_or(0);
    (side(r.left, r.right), side(r.top, r.bottom))
}

/// Paints the window's client area `colour` with GDI, into the bitmap Windows shows of it
/// while no GPU surface covers it: a window back on screen whose surface went while it was
/// hidden shows this, not black, until its first frame. A GPU surface still there covers it,
/// but only where its frame is opaque: on a system backdrop the frame is see-through and DWM
/// composes it over this bitmap, so there it's cleared instead (`None`), to transparent black.
/// GDI writes every pixel's alpha as 0, which DWM reads as premultiplied over the backdrop:
/// black is the one colour that adds nothing.
pub fn fill(h: Handle, colour: Option<Rgb>) -> Result<(), String> {
    use windows::Win32::Graphics::Gdi::{
        BLACK_BRUSH, CreateSolidBrush, DeleteObject, FillRect, GetDC, GetStockObject, HBRUSH,
        ReleaseDC,
    };
    let hwnd = h.hwnd();
    let (width, height) = client_size(hwnd);
    if width == 0 || height == 0 {
        return Err("no client area".into());
    }
    let rect = RECT {
        right: width as i32,
        bottom: height as i32,
        ..Default::default()
    };
    // SAFETY: a live HWND's own DC, released below; a brush made here is deleted here, a
    // stock one isn't.
    unsafe {
        let dc = GetDC(Some(hwnd));
        if dc.is_invalid() {
            return Err("GetDC failed".into());
        }
        let filled = match colour {
            Some(colour) => {
                let brush = CreateSolidBrush(colorref(colour));
                let filled = FillRect(dc, &rect, brush) != 0;
                let _ = DeleteObject(brush.into());
                filled
            }
            None => FillRect(dc, &rect, HBRUSH(GetStockObject(BLACK_BRUSH).0)) != 0,
        };
        ReleaseDC(Some(hwnd), dc);
        if filled {
            Ok(())
        } else {
            Err("FillRect failed".into())
        }
    }
}

/// The subclass that keeps the window's bitmap through an erase (`keep_bitmap_when_erased`).
const ERASE_SUBCLASS: usize = 0xfea7_0013;

/// While `keep()` says so, a WM_ERASEBKGND leaves the window's own bitmap as it is: what `fill`
/// put there stays until the GPU surface's first frame covers it. Slint's winit
/// backend clears it to black on an erase for a surface that may present with alpha, which a
/// restore's first paint after the GPU surface went did, so the window showed black until that
/// frame. `keep` says no where the frames are see-through (a system backdrop) and the bitmap
/// must stay transparent black under them.
pub fn keep_bitmap_when_erased(h: Handle, keep: impl Fn() -> bool + 'static) -> Result<(), String> {
    let keep: Box<dyn Fn() -> bool> = Box::new(keep);
    // SAFETY: a live HWND on this thread; `erase_proc` reads its data as the box and frees it
    // at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(erase_proc), ERASE_SUBCLASS, keep) }?;
    Ok(())
}

unsafe extern "system" fn erase_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::WM_ERASEBKGND;
    if msg == WM_ERASEBKGND {
        // SAFETY: `data` is the box from `keep_bitmap_when_erased`, alive until WM_NCDESTROY.
        let keep = unsafe { &*(data as *const Box<dyn Fn() -> bool>) };
        if keep() {
            // Erased, as far as Windows is concerned.
            return LRESULT(1);
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(erase_proc), ERASE_SUBCLASS);
            drop(Box::from_raw(data as *mut Box<dyn Fn() -> bool>));
        }
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Hides the window from the screen while Windows still counts it shown (DWM's cloak), or
/// shows it again: what it draws meanwhile is kept, and appears with it.
pub fn cloak(h: Handle, cloaked: bool) -> Result<(), String> {
    use windows::Win32::Graphics::Dwm::DWMWA_CLOAK;
    set(h, DWMWA_CLOAK, &windows::core::BOOL::from(cloaked))
}

/// The window's restored bounds as Windows keeps them (`GetWindowPlacement`), right also while
/// it's maximised, minimised or hidden in the tray, with the scale of the monitor they're on.
/// The inner size takes off the frame the window's own styles have at that scale.
pub fn restored_bounds(h: Handle) -> Option<Restored> {
    let hwnd = h.hwnd();
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: a window handle and a WINDOWPLACEMENT with its length filled in; a stale
    // handle fails.
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
    // SAFETY: handle-only calls; a stale handle reads as neither.
    let (minimised, zoomed) = unsafe { (IsIconic(hwnd).as_bool(), IsZoomed(hwnd).as_bool()) };
    let maximised = if minimised {
        placement.flags.contains(WPF_RESTORETOMAXIMIZED)
    } else {
        zoomed
    };
    let normal = placement.rcNormalPosition;
    // SAFETY: a rectangle on the stack; NEAREST always returns a monitor.
    let monitor = monitor_of(unsafe { MonitorFromRect(&normal, MONITOR_DEFAULTTONEAREST) })?;
    // The rectangle is in workspace coordinates, which start at the work area's corner: off
    // from the screen's by a taskbar at the monitor's top or left.
    let (dx, dy) = (
        monitor.work.0 - monitor.rect.0,
        monitor.work.1 - monitor.rect.1,
    );
    // SAFETY: handle-only reads; a stale handle reads 0.
    let (style, ex_style) = unsafe {
        (
            GetWindowLongPtrW(hwnd, GWL_STYLE),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
        )
    };
    let mut frame = RECT::default();
    let dpi = (monitor.scale * 96.0).round() as u32;
    // SAFETY: an in-out rectangle; the styles are plain flags.
    let framed = unsafe {
        AdjustWindowRectExForDpi(
            &mut frame,
            WINDOW_STYLE(style as u32),
            false,
            WINDOW_EX_STYLE(ex_style as u32),
            dpi,
        )
    };
    if framed.is_err() {
        frame = RECT::default();
    }
    let inner = |outer: i32, frame: i32| u32::try_from(outer - frame).unwrap_or(0);
    Some(Restored {
        position: (normal.left + dx, normal.top + dy),
        size: (
            inner(normal.right - normal.left, frame.right - frame.left),
            inner(normal.bottom - normal.top, frame.bottom - frame.top),
        ),
        scale: monitor.scale,
        maximised,
        minimised,
    })
}

/// The primary taskbar, where the notification area and its hidden icons' flyout are: its
/// edge and its rectangle (where it shows, also while it's hidden away).
pub fn taskbar() -> Option<Taskbar> {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: an APPBARDATA with its size filled in, which the shell fills.
    if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) } == 0 {
        return None;
    }
    let edge = match data.uEdge {
        ABE_LEFT => Edge::Left,
        ABE_TOP => Edge::Top,
        ABE_RIGHT => Edge::Right,
        _ => Edge::Bottom,
    };
    let r = data.rc;
    Some(Taskbar {
        edge,
        rect: (r.left, r.top, r.right, r.bottom),
    })
}

/// The border Windows 11 draws around a rounded popup, in the app's hairline colour rather
/// than the system's accent-or-grey one. Older versions have no such border.
pub fn popup_border(h: Handle, colour: Rgb) -> Result<(), String> {
    set(h, DWMWA_BORDER_COLOR, &colorref(colour))
}

/// Windows' "Animation effects" setting (Settings > Accessibility > Visual effects).
pub fn animations_enabled() -> bool {
    let mut on = windows::core::BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut _ as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_err() || on.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backdrop_extends_the_frame_from_the_bottom_never_the_caption_band() {
        let none = Margins {
            left: 0,
            right: 0,
            top: 0,
            bottom: 0,
        };
        // Solid: the frame stays out of the client area, as before backdrops.
        assert_eq!(glass(false, 900), none);
        // A backdrop: the whole client area, restored or maximised, and no top band, where DWM
        // would draw its window buttons under the app's.
        for height in [1, 640, 1392, 2160] {
            let m = glass(true, height);
            assert_eq!(
                m,
                Margins {
                    bottom: height as i32,
                    ..none
                },
                "{height}"
            );
        }
        assert_eq!(glass(true, u32::MAX).bottom, i32::MAX);
    }

    #[test]
    fn colorref_is_bgr() {
        assert_eq!(
            colorref(Rgb {
                red: 0x12,
                green: 0x34,
                blue: 0x56
            })
            .0,
            0x0056_3412
        );
    }

    #[test]
    fn a_press_right_after_a_mouse_or_pointer_activation_is_from_behind() {
        use std::rc::Rc;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPED,
        };
        use windows::core::w;

        // A window of the system's static class, never shown.
        // SAFETY: a system class and static strings.
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window");
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s = seen.clone();
        when_pressed(Handle::from_hwnd(h), move |from_behind| {
            s.borrow_mut().push(from_behind);
        })
        .expect("subclass");
        let send = |msg| {
            // SAFETY: a live window of this thread; these messages carry no pointers.
            unsafe { SendMessageW(h, msg, None, None) };
        };

        send(WM_MOUSEACTIVATE);
        send(WM_LBUTTONDOWN);
        send(WM_LBUTTONDOWN);
        send(WM_POINTERACTIVATE);
        send(WM_POINTERDOWN);
        send(WM_RBUTTONDOWN);
        send(WM_MOUSEACTIVATE);
        send(WM_XBUTTONDOWN);
        send(WM_MBUTTONDOWN);
        assert_eq!(*seen.borrow(), [true, false, true, false, true, false]);

        // SAFETY: the window made above, on this thread.
        unsafe { DestroyWindow(h) }.expect("destroy");
        assert_eq!(
            Rc::strong_count(&seen),
            1,
            "the subclass outlived its window"
        );
    }

    #[test]
    fn the_app_mode_is_set_again_after_the_window_handles_any_setting_change() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WINDOW_EX_STYLE,
            WNDCLASSW, WS_OVERLAPPED,
        };
        use windows::core::w;

        thread_local! {
            static SEEN: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
        }
        // winit's procedure, which puts Windows' own dark or light mode back at each one.
        unsafe extern "system" fn winit(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if msg == WM_SETTINGCHANGE {
                SEEN.with_borrow_mut(|s| s.push("window"));
            }
            // SAFETY: the arguments the window procedure was called with.
            unsafe { DefWindowProcW(h, msg, w, l) }
        }
        let class = WNDCLASSW {
            lpfnWndProc: Some(winit),
            lpszClassName: w!("featherplay-colours-test"),
            ..Default::default()
        };
        // SAFETY: a filled-in class with a static name; registering it twice fails harmlessly.
        unsafe { RegisterClassW(&class) };
        // SAFETY: the class above and static strings; never shown.
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("featherplay-colours-test"),
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window");
        when_colours_change(
            Handle::from_hwnd(h),
            || SEEN.with_borrow_mut(|s| s.push("changed")),
            || SEEN.with_borrow_mut(|s| s.push("handled")),
        )
        .expect("subclass");
        let colour_set = "ImmersiveColorSet"
            .encode_utf16()
            .chain([0])
            .collect::<Vec<u16>>();
        for name in [LPARAM(colour_set.as_ptr() as isize), LPARAM(0)] {
            // SAFETY: a live window of this thread; LPARAM is a NUL-terminated string or null.
            unsafe { SendMessageW(h, WM_SETTINGCHANGE, None, Some(name)) };
        }
        assert_eq!(
            SEEN.take(),
            ["changed", "window", "handled", "window", "handled"]
        );
        // SAFETY: the window made above, on this thread.
        unsafe { DestroyWindow(h) }.expect("destroy");
    }

    #[test]
    fn only_immersive_colour_set_is_a_colour_change() {
        let name = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let set = name("ImmersiveColorSet");
        let other = name("Environment");
        // SAFETY: NUL-terminated UTF-16 strings, and null.
        unsafe {
            assert!(is_colour_set(LPARAM(set.as_ptr() as isize)));
            assert!(!is_colour_set(LPARAM(other.as_ptr() as isize)));
            assert!(!is_colour_set(LPARAM(0)));
        }
    }
}
