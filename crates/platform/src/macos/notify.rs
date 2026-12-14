//! Notifications through Notification Center, posted by `osascript`'s `display notification`.
//! Like the Windows toast: a title and one line of text, no buttons, no sound.
//!
//! The title and text go to the script as arguments, never into its source, so nothing in
//! them is read as AppleScript. The system lists these notifications under Script Editor's
//! name until the app posts its own (a signed bundle with `UNUserNotificationCenter`), and
//! the user can turn them off there.

use std::process::{Command, Stdio};

/// `osascript` is part of every macOS: notifications show.
pub fn available() -> bool {
    true
}

/// Shows a notification with `title` and `text`, off the calling thread; a failure is
/// logged.
pub fn notify(title: &str, text: &str) {
    let (title, text) = (title.to_string(), text.to_string());
    let spawned = std::thread::Builder::new()
        .name("featherplay-notify".into())
        .spawn(move || {
            let status = Command::new("/usr/bin/osascript")
                .args([
                    "-e",
                    "on run argv",
                    "-e",
                    "display notification (item 2 of argv) with title (item 1 of argv)",
                    "-e",
                    "end run",
                ])
                .arg(&title)
                .arg(&text)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match status {
                Ok(s) if s.success() => {}
                Ok(s) => log::warn!("notification: osascript ended with {s}"),
                Err(e) => log::warn!("notification: osascript: {e}"),
            }
        });
    if let Err(e) = spawned {
        log::warn!("notification: thread: {e}");
    }
}
