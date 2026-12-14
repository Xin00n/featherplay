//! Opening a URL or a folder with the system's default app (`/usr/bin/open`).

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

/// Opens `url` in the default browser. It may take a moment: call it off the UI thread.
pub fn url(url: &str) -> Result<(), String> {
    open(OsStr::new(url))
}

/// Opens `path` in Finder, or its default app for a file. It may take a moment: call it off
/// the UI thread.
pub fn path(path: &Path) -> Result<(), String> {
    open(path.as_os_str())
}

fn open(target: &OsStr) -> Result<(), String> {
    let status = Command::new("/usr/bin/open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("open: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("open ended with {status}"))
    }
}
