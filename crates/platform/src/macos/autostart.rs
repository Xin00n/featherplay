//! Starting featherplay when the user logs in: a launch agent,
//! `~/Library/LaunchAgents/dev.candygoogy.featherplay.plist`, whose `ProgramArguments` are the
//! binary (inside the `.app` when it runs from one) and `--autostart` (`FLAG`). launchd runs
//! every agent in that folder at login, once (`RunAtLoad`, no `KeepAlive`).
//!
//! An agent whose `Disabled` key is true is off (`State::TurnedOffBySystem`): featherplay
//! doesn't turn it back on by itself; the user turning the setting on writes the agent afresh,
//! as that's their latest word.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use crate::common::autostart::*;

/// The launch agent, in a LaunchAgents folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Autostart {
    file: PathBuf,
}

impl Autostart {
    /// The current user's agent, in `~/Library/LaunchAgents`.
    pub fn for_user() -> Result<Autostart, String> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("HOME isn't set")?;
        Ok(Autostart::at(&home.join("Library").join("LaunchAgents")))
    }

    /// The agent in the folder `dir`.
    fn at(dir: &Path) -> Autostart {
        Autostart {
            file: dir.join(format!("{}.plist", crate::APP_ID)),
        }
    }

    /// An agent of a test's own, named `name`, in a folder under the system's temp folder:
    /// never the one launchd runs. `remove_for_tests` deletes it.
    #[doc(hidden)]
    pub fn for_tests(name: &str) -> Autostart {
        let dir =
            std::env::temp_dir().join(format!("featherplay-test-{name}-{}", std::process::id()));
        Autostart::at(&dir)
    }

    /// Turns the agent off as `launchctl disable` would leave it (`Disabled`), for tests.
    #[doc(hidden)]
    pub fn turn_off_for_tests(&self) -> Result<(), String> {
        let text = fs::read_to_string(&self.file).map_err(|e| e.to_string())?;
        let text = text.replace("<dict>\n", "<dict>\n\t<key>Disabled</key>\n\t<true/>\n");
        fs::write(&self.file, text).map_err(|e| e.to_string())
    }

    /// Deletes a `for_tests` agent's folder; any other agent is left alone.
    #[doc(hidden)]
    pub fn remove_for_tests(&self) {
        let Some(dir) = self.file.parent() else {
            return;
        };
        let ours = dir.starts_with(std::env::temp_dir())
            && dir
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("featherplay-test-"));
        if ours {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Whether featherplay starts at login, as launchd will see it.
    pub fn state(&self) -> State {
        match fs::read_to_string(&self.file) {
            Err(_) => State::Off,
            Ok(text) if disabled(&text) => State::TurnedOffBySystem,
            Ok(_) => State::On,
        }
    }

    /// The agent's command line (`ProgramArguments`, joined by spaces), if there's an agent:
    /// the program and `--autostart`.
    pub fn command(&self) -> Option<String> {
        let text = fs::read_to_string(&self.file).ok()?;
        let args = arguments(&text);
        (!args.is_empty()).then(|| args.join(" "))
    }

    /// Starts `exe` at login from now on.
    pub fn enable(&self, exe: &Path) -> Result<(), String> {
        let write = || -> io::Result<()> {
            if let Some(dir) = self.file.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(&self.file, agent(exe, false))
        };
        write().map_err(|e| format!("{}: {e}", self.file.display()))
    }

    /// Takes the agent away.
    pub fn disable(&self) -> Result<(), String> {
        match fs::remove_file(&self.file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("{}: {e}", self.file.display())),
        }
    }

    /// Points an agent that's there at `exe`, if it names another program (the app moved).
    /// One that's turned off stays off. Returns whether it changed anything.
    pub fn refresh(&self, exe: &Path) -> Result<bool, String> {
        let Ok(text) = fs::read_to_string(&self.file) else {
            return Ok(false);
        };
        if arguments(&text).first().map(String::as_str) == Some(&*exe.to_string_lossy()) {
            return Ok(false);
        }
        fs::write(&self.file, agent(exe, disabled(&text)))
            .map_err(|e| format!("{}: {e}", self.file.display()))?;
        Ok(true)
    }
}

/// The program featherplay's agent should start: this binary (inside the `.app` bundle when
/// it runs from one, which launchd starts as the app).
pub fn launch_path() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("the binary's path: {e}"))
}

/// The property list for `exe`.
fn agent(exe: &Path, disabled: bool) -> String {
    let disabled = if disabled {
        "\t<key>Disabled</key>\n\t<true/>\n"
    } else {
        ""
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         {disabled}\
         \t<key>Label</key>\n\
         \t<string>{}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{}</string>\n\
         \t\t<string>{FLAG}</string>\n\
         \t</array>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>ProcessType</key>\n\
         \t<string>Interactive</string>\n\
         </dict>\n\
         </plist>\n",
        crate::APP_ID,
        escape(&exe.to_string_lossy()),
    )
}

/// `text` with XML's special characters escaped.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `escape` undone.
fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The strings in `ProgramArguments`: the program, then its arguments.
fn arguments(text: &str) -> Vec<String> {
    let Some((_, after)) = text.split_once("<key>ProgramArguments</key>") else {
        return Vec::new();
    };
    let Some((array, _)) = after.split_once("</array>") else {
        return Vec::new();
    };
    array
        .split("<string>")
        .skip(1)
        .filter_map(|s| s.split_once("</string>").map(|(v, _)| unescape(v)))
        .collect()
}

/// Whether the agent has `Disabled` set.
fn disabled(text: &str) -> bool {
    text.split_once("<key>Disabled</key>")
        .is_some_and(|(_, rest)| rest.trim_start().starts_with("<true/>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_names_the_program_escaped() {
        let exe = Path::new("/Applications/R&B <x>.app/Contents/MacOS/featherplay");
        let text = agent(exe, false);
        assert!(text.contains("R&amp;B &lt;x&gt;"), "{text}");
        assert_eq!(
            arguments(&text),
            [exe.to_string_lossy().into_owned(), FLAG.to_string()]
        );
        assert!(!disabled(&text));
        assert!(disabled(&agent(exe, true)));
    }

    #[test]
    fn on_off_refresh_and_the_system_turning_it_off() {
        let a = Autostart::for_tests("autostart");
        a.remove_for_tests();
        let exe = Path::new("/Applications/featherplay.app/Contents/MacOS/featherplay");
        assert_eq!(a.state(), State::Off);
        assert!(!a.refresh(exe).unwrap(), "no agent: nothing is made");
        a.enable(exe).unwrap();
        assert_eq!(a.state(), State::On);
        assert_eq!(a.command(), Some(format!("{} {FLAG}", exe.display())));
        assert!(!a.refresh(exe).unwrap());
        a.turn_off_for_tests().unwrap();
        assert_eq!(a.state(), State::TurnedOffBySystem);
        let moved = Path::new("/Users/u/Applications/featherplay.app/Contents/MacOS/featherplay");
        assert!(a.refresh(moved).unwrap());
        assert_eq!(a.command(), Some(format!("{} {FLAG}", moved.display())));
        assert_eq!(a.state(), State::TurnedOffBySystem);
        a.enable(moved).unwrap();
        assert_eq!(a.state(), State::On);
        a.disable().unwrap();
        assert_eq!(a.state(), State::Off);
        a.disable().unwrap();
        a.remove_for_tests();
    }
}
