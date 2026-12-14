//! Replacing a file all at once, and starting a program once this process has ended: what an
//! update in place needs. macOS doesn't update in place yet
//! (`supports(Feature::InPlaceUpdate)` is false): a newer version is only shown, with its
//! page. These are the Linux module's, ready for replacing the app bundle's program.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Waits for the process `$1` to end, a tenth of a second at a time and 30 s at most, then
/// runs the rest of its arguments. A program that outlives the wait starts anyway, and then
/// finds the old copy still running (`instance`).
const WAIT_THEN_RUN: &str = r#"pid=$1; shift; n=0
while kill -0 "$pid" 2>/dev/null && [ "$n" -lt 300 ]; do sleep 0.1; n=$((n + 1)); done
exec "$@""#;

/// Replaces `target` with what `write` writes, all at once: into a new file beside it, which
/// is flushed to the disk, given `target`'s permissions (executable for its owner at
/// least) and renamed over it. If `write` fails, or anything after it, `target` is as it was
/// and the new file is gone.
pub fn replace_file(
    target: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a file path",
        ));
    };
    let mode = fs::metadata(target).map_or(0o755, |m| m.permissions().mode() & 0o7777) | 0o100;
    let mut part_name = OsStr::new(".").to_os_string();
    part_name.push(name);
    part_name.push(".update");
    let part = dir.join(part_name);
    let _ = fs::remove_file(&part);
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&part)?;
        write(&mut file)?;
        file.sync_all()?;
        fs::set_permissions(&part, Permissions::from_mode(mode))?;
        fs::rename(&part, target)?;
        // The rename itself, on the disk.
        File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Starts the program `command()` names, with its arguments and environment, once this
/// process has ended (`WAIT_THEN_RUN`), so that it doesn't find this copy still running. It
/// runs in a process group of its own, which outlives this one and the terminal it was
/// started from.
pub fn start_setup(command: impl Fn() -> Command) -> io::Result<()> {
    start_after(std::process::id(), &command())
}

fn start_after(pid: u32, command: &Command) -> io::Result<()> {
    let mut sh = Command::new("/bin/sh");
    sh.arg("-c")
        .arg(WAIT_THEN_RUN)
        .arg("featherplay-restart")
        .arg(pid.to_string())
        .arg(command.get_program())
        .args(command.get_args());
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => sh.env(key, value),
            None => sh.env_remove(key),
        };
    }
    sh.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let base = std::env::var_os("FEATHERPLAY_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base
            .join("test-installer")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_replaced_file_has_the_new_bytes_and_stays_executable() {
        let dir = scratch("replace");
        let target = dir.join("featherplay-x86_64.AppImage");
        fs::write(&target, b"old").unwrap();
        fs::set_permissions(&target, Permissions::from_mode(0o750)).unwrap();

        replace_file(&target, |f| f.write_all(b"new")).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new");
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o750);
        assert_eq!(names(&dir), ["featherplay-x86_64.AppImage"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_write_leaves_the_old_file_and_no_other() {
        let dir = scratch("replace-fails");
        let target = dir.join("featherplay-x86_64.AppImage");
        fs::write(&target, b"old").unwrap();
        fs::set_permissions(&target, Permissions::from_mode(0o644)).unwrap();

        let err = replace_file(&target, |f| {
            f.write_all(b"half")?;
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "sha256 mismatch",
            ))
        })
        .unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(names(&dir), ["featherplay-x86_64.AppImage"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_program_starts_once_the_process_has_ended() {
        let dir = scratch("start-after");
        let mark = dir.join("started");
        let mut waited = Command::new("sleep").arg("30").spawn().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(r#"printf '%s' "$MARK_TEXT" > "$1""#)
            .arg("sh")
            .arg(&mark)
            .env("MARK_TEXT", "after");

        start_after(waited.id(), &command).unwrap();

        std::thread::sleep(Duration::from_millis(300));
        assert!(!mark.exists(), "started before the process ended");
        // Ended and reaped, so `kill -0` no longer finds it.
        waited.kill().unwrap();
        waited.wait().unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !mark.exists() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(fs::read_to_string(&mark).unwrap(), "after");
        fs::remove_dir_all(&dir).unwrap();
    }
}
