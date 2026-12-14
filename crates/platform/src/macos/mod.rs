//! macOS. What the app needs to start, play and sign in is here (fonts, clipboard, files,
//! opening links, thread priority, memory, the local time, the end of the session, the login
//! keychain, the sign-in browsers), and so are Now Playing and the media keys, notifications,
//! the menu bar icon, the single-instance guard and the launch agent that starts the app at
//! login. What macOS lacks (thumb buttons, the title bar colour, an app registration) or this
//! module doesn't do yet (placing the mini player, the system's proxy settings, private
//! heaps, an update in place) are stubs, whose features `supports` reports as missing and
//! whose functions return `Unsupported` or nothing. One file per area, as for Windows and
//! Linux; much of it is the Linux module's, where both are Unix.

pub mod autostart;
pub mod browsers;
pub mod clipboard;
pub mod credentials;
pub mod display;
pub mod files;
pub mod fonts;
pub mod heap;
pub mod identity;
pub mod installer;
pub mod instance;
pub mod media_controls;
pub mod memory;
pub mod notify;
pub mod open;
pub mod process;
pub mod proxy;
pub mod session_end;
pub mod system;
pub mod taskbar;
pub mod thread;
pub mod tray;
pub mod window;

// Only the performance harness needs these.
#[cfg(feature = "perf")]
pub mod perf;
