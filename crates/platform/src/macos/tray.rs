//! The menu bar icon (an `NSStatusItem`, through tray-icon). The icon is the colour Tri-vane
//! with the crimson ring round the play, which reads on a light menu bar and a dark one
//! alike. A click is a `TrayEvent::Click` under the icon's middle, where the app drops its
//! mini player, as Apple Music's and Control Center's players hang from theirs; a right click
//! (or a Control-click) opens the menu (`menu`), whose choices come back as
//! `TrayEvent::Chose` through `Tray::menu_events`, which the app hands to the process's one
//! muda handler (Slint's own menus share it). Resting on the icon shows the hover text
//! (`set_tooltip`).

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub use crate::common::tray::*;

use crate::common::tray::drawings;
use menu::TrayMenu;

mod menu;

/// Whether the hover text may say where the song is: no, AppKit shows it whenever it likes,
/// without telling the app first.
pub const TIMED_TOOLTIP: bool = false;

/// The drawing's size in pixels: the menu bar is 22 points high, 18 of them for the icon,
/// so 40 px covers a 2x display; tray-icon scales it to the bar.
const ICON_PX: u32 = 40;

/// Whether the menu bar shows the icon now: `supports(Feature::Tray)`.
static SHOWN: AtomicBool = AtomicBool::new(false);

/// Whether the menu bar shows the icon now (a `Tray` exists).
pub(crate) fn available() -> bool {
    SHOWN.load(Ordering::Relaxed)
}

/// The app's handler for the icon's events.
type OnEvent = Arc<dyn Fn(TrayEvent) + Send + Sync>;

pub struct Tray {
    icon: TrayIcon,
    /// The menu tray-icon shows.
    menu: TrayMenu,
    /// The hover text last set, so an unchanged one isn't sent again.
    tip: RefCell<String>,
    /// The app's handler, for the menu's choices (`menu_events`).
    on_event: OnEvent,
}

/// A menu entry's id as the tray's choice, passed to `on_event`; false when it isn't one.
fn chose(id: &str, on_event: &dyn Fn(TrayEvent)) -> bool {
    let Some(choice) = TrayChoice::from_id(id) else {
        return false;
    };
    on_event(TrayEvent::Chose(choice));
    true
}

/// The icon's image.
fn image() -> Result<Icon, String> {
    let (px, rgba) = drawings(true)
        .into_iter()
        .find(|(px, _)| *px == ICON_PX)
        .ok_or("tray icon: no drawing at that size")?;
    Icon::from_rgba(rgba, px, px).map_err(|e| format!("tray icon image: {e}"))
}

/// Where a click on the icon at `position` (its top-left corner) of `size` counts as made:
/// the middle of its bottom edge, a pixel up so it's still on the menu bar.
fn click_point(position: (f64, f64), size: (u32, u32)) -> (i32, i32) {
    let x = position.0 + f64::from(size.0) / 2.0;
    let y = position.1 + f64::from(size.1) - 1.0;
    (x.round() as i32, y.round() as i32)
}

impl Tray {
    /// Adds the icon to the menu bar. Call on the main thread, with the event loop running.
    /// `on_event` is called on the main thread (so it should only post the event on). `tip`
    /// is the first hover text.
    pub fn new(
        tip: &str,
        on_event: impl Fn(TrayEvent) + Send + Sync + 'static,
    ) -> Result<Tray, String> {
        let on_event: OnEvent = Arc::new(on_event);
        let menu = TrayMenu::new()?;
        let tip = cut_utf16(tip, TOOLTIP_MAX_UTF16).to_string();
        let icon = TrayIconBuilder::new()
            .with_icon(image()?)
            .with_tooltip(&tip)
            .with_menu(Box::new(menu.menu()))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .build()
            .map_err(|e| format!("tray icon: {e}"))?;
        let on_tray = on_event.clone();
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if let TrayIconEvent::Click {
                rect,
                button,
                button_state,
                ..
            } = ev
            {
                match (button, button_state) {
                    // Under the icon's middle (physical pixels), for the mini player.
                    (MouseButton::Left, MouseButtonState::Up) => {
                        let (x, y) = click_point(
                            (rect.position.x, rect.position.y),
                            (rect.size.width, rect.size.height),
                        );
                        on_tray(TrayEvent::Click { x, y });
                    }
                    // The menu opens: the mini player closes.
                    (MouseButton::Right, MouseButtonState::Down) => on_tray(TrayEvent::Menu),
                    _ => {}
                }
            }
        }));
        SHOWN.store(true, Ordering::Relaxed);
        Ok(Tray {
            icon,
            menu,
            tip: RefCell::new(tip),
            on_event,
        })
    }

    /// The menu's choices, for the app to hand to the process's one muda menu-event handler:
    /// muda keeps a single handler, and Slint's menus need it too, so the tray doesn't set its
    /// own. Called with a chosen entry's id, it returns whether the id was the tray's.
    pub fn menu_events(&self) -> impl Fn(&str) -> bool + Send + Sync + 'static {
        let on_event = self.on_event.clone();
        move |id: &str| chose(id, &*on_event)
    }

    /// Nothing to do: AppKit scales the icon, and the drawing reads on any menu bar.
    pub fn refresh_icon(&self) {}

    /// Sets the hover text; nothing is sent when it's unchanged.
    pub fn set_tooltip(&self, s: &str) {
        let s = cut_utf16(s, TOOLTIP_MAX_UTF16);
        if *self.tip.borrow() == s {
            return;
        }
        s.clone_into(&mut self.tip.borrow_mut());
        if let Err(e) = self.icon.set_tooltip(Some(s)) {
            log::warn!("tray tooltip: {e}");
        }
    }

    /// Sets the menu's labels for the player's state.
    pub fn set_menu(&self, s: &MenuState) {
        self.menu.show(s);
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        SHOWN.store(false, Ordering::Relaxed);
        TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_counts_under_the_icons_middle() {
        assert_eq!(click_point((2000.0, 0.0), (44, 48)), (2022, 47));
    }

    #[test]
    fn the_icon_is_drawn_and_menu_ids_are_the_trays_choices() {
        assert!(image().is_ok());
        let got = std::sync::Mutex::new(Vec::new());
        let on = |ev: TrayEvent| got.lock().unwrap().push(ev);
        assert!(chose(TrayChoice::Quit.id(), &on));
        assert!(!chose("not-a-choice", &on));
        assert_eq!(*got.lock().unwrap(), [TrayEvent::Chose(TrayChoice::Quit)]);
    }
}
