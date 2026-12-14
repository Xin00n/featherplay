//! The features an OS may lack, and which ones this build has. Every OS's answer is in
//! [`supports`], so its gaps are listed in one place; the UI can hide a setting whose feature
//! is missing. A function for a missing feature returns [`Unsupported`] rather than doing
//! nothing.

use std::fmt;

/// A feature that some OS doesn't have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    /// Previous, play/pause and next on the taskbar button's thumbnail.
    TaskbarButtons,
    /// The tray icon and its menu.
    Tray,
    /// The mini player placed by the tray icon.
    MiniPlayerPlacement,
    /// Hotkeys that work while another app has the focus.
    GlobalHotkeys,
    /// The "now playing" notification.
    Notifications,
    /// The system's media controls (the media card, the media keys).
    MediaControls,
    /// Signing in inside a window of the app's own (WebView2), not only in a browser.
    WebViewSignIn,
    /// An update that installs over the running copy.
    InPlaceUpdate,
    /// The title bar recoloured to the theme.
    TitleBarColour,
    /// The app's own title bar, with the window buttons it draws, while the system still moves,
    /// sizes and snaps the window by it.
    OwnTitleBar,
    /// Secrets kept in the system's credential store.
    SecretStorage,
    /// Desktop lyrics: a strip kept above other apps, placed by the app, that lets clicks
    /// through when locked.
    DesktopLyrics,
    /// A system backdrop under the window (Mica, Mica Alt): Windows 11 22H2 (build
    /// 22621) and later.
    Backdrop,
}

impl Feature {
    /// Every feature, in declaration order.
    pub const ALL: [Feature; 13] = [
        Feature::TaskbarButtons,
        Feature::Tray,
        Feature::MiniPlayerPlacement,
        Feature::GlobalHotkeys,
        Feature::Notifications,
        Feature::MediaControls,
        Feature::WebViewSignIn,
        Feature::InPlaceUpdate,
        Feature::TitleBarColour,
        Feature::OwnTitleBar,
        Feature::SecretStorage,
        Feature::DesktopLyrics,
        Feature::Backdrop,
    ];
}

/// Whether this build's OS has `feature`. Windows has them all; the system backdrops since
/// Windows 11 22H2.
#[cfg(windows)]
pub fn supports(feature: Feature) -> bool {
    /// The first build with `DWMWA_SYSTEMBACKDROP_TYPE`.
    const FIRST_BACKDROP_BUILD: u32 = 22621;
    match feature {
        Feature::Backdrop => crate::system::build().is_some_and(|b| b >= FIRST_BACKDROP_BUILD),
        Feature::TaskbarButtons
        | Feature::Tray
        | Feature::MiniPlayerPlacement
        | Feature::GlobalHotkeys
        | Feature::Notifications
        | Feature::MediaControls
        | Feature::WebViewSignIn
        | Feature::InPlaceUpdate
        | Feature::TitleBarColour
        | Feature::OwnTitleBar
        | Feature::SecretStorage
        | Feature::DesktopLyrics => true,
    }
}

/// Whether this build's OS has `feature`. On Linux some depend on the desktop, asked on first
/// use: the secret store when a Secret Service answers on the session bus, notifications when
/// a notification server does, the media controls (MPRIS) when there's a session bus at all;
/// the tray while the desktop's tray (a StatusNotifierWatcher) shows the app's icon, so it's
/// false until `tray::Tray::new` has put one there, and false again if the watcher goes;
/// placing the mini player, global hotkeys and desktop lyrics only in an X11 session (Wayland allows
/// neither); the update in place only in a copy that runs from an AppImage
/// (`installer::appimage`). The sign-in has no window of the app's own on Linux: there's no
/// WebView2.
#[cfg(target_os = "linux")]
pub fn supports(feature: Feature) -> bool {
    match feature {
        Feature::SecretStorage => crate::credentials::available(),
        Feature::Notifications => crate::notify::available(),
        Feature::MediaControls => crate::linux::bus::session().is_some(),
        Feature::Tray => crate::tray::available(),
        Feature::MiniPlayerPlacement | Feature::GlobalHotkeys | Feature::DesktopLyrics => {
            crate::window::x11_session()
        }
        Feature::InPlaceUpdate => crate::installer::appimage().is_some(),
        Feature::TaskbarButtons
        | Feature::WebViewSignIn
        | Feature::TitleBarColour
        | Feature::OwnTitleBar
        | Feature::Backdrop => false,
    }
}

/// Whether this build's OS has `feature`. On macOS: the login keychain, notifications
/// (Notification Center) and the media controls (Now Playing, the media keys) always; global
/// hotkeys (once the user allows them under Privacy & Security > Accessibility, which the
/// system asks for on first use); placing the mini player by the menu bar icon; the menu bar
/// icon while there is one. Not yet:
/// desktop lyrics, an update in place, the app's own title bar and the system backdrop. There
/// are no taskbar buttons, and no WebView2.
#[cfg(target_os = "macos")]
pub fn supports(feature: Feature) -> bool {
    match feature {
        Feature::SecretStorage => crate::credentials::available(),
        Feature::Notifications
        | Feature::MediaControls
        | Feature::GlobalHotkeys
        | Feature::MiniPlayerPlacement => true,
        Feature::Tray => crate::tray::available(),
        Feature::TaskbarButtons
        | Feature::DesktopLyrics
        | Feature::WebViewSignIn
        | Feature::InPlaceUpdate
        | Feature::TitleBarColour
        | Feature::OwnTitleBar
        | Feature::Backdrop => false,
    }
}

/// A call for a feature this OS doesn't have (see [`supports`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsupported(pub Feature);

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} isn't supported on this system", self.0)
    }
}

impl std::error::Error for Unsupported {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_platform_answers_for_every_feature() {
        for feature in Feature::ALL {
            // On Linux these depend on the session: its bus (the credentials, notify and
            // media controls tests), its tray (the tray's test), X11 or Wayland (`window`'s
            // tests), and on running from an AppImage (the installer tests).
            let on_the_session = [
                Feature::SecretStorage,
                Feature::Notifications,
                Feature::MediaControls,
                Feature::Tray,
                Feature::MiniPlayerPlacement,
                Feature::GlobalHotkeys,
                Feature::InPlaceUpdate,
                Feature::DesktopLyrics,
            ];
            if cfg!(target_os = "linux") && on_the_session.contains(&feature) {
                continue;
            }
            // On Windows, by its build: CI's runners may be older than 22H2.
            if cfg!(windows) && feature == Feature::Backdrop {
                continue;
            }
            if cfg!(target_os = "macos") {
                let has = [
                    Feature::SecretStorage,
                    Feature::Notifications,
                    Feature::MediaControls,
                    Feature::GlobalHotkeys,
                    Feature::MiniPlayerPlacement,
                ];
                assert_eq!(supports(feature), has.contains(&feature), "{feature:?}");
                continue;
            }
            assert_eq!(supports(feature), cfg!(windows), "{feature:?}");
        }
        assert_eq!(
            Unsupported(Feature::Tray).to_string(),
            "Tray isn't supported on this system"
        );
    }
}
