use std::env;
use std::path::{Path, PathBuf};

/// Where featherplay keeps its files. Nothing is created until something is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub config: PathBuf,
    pub cache: PathBuf,
    /// The logs. The cache folder on Windows and under `FEATHERPLAY_HOME`; on Linux
    /// `$XDG_STATE_HOME/featherplay`; on macOS `~/Library/Logs/featherplay`.
    pub state: PathBuf,
}

impl Paths {
    /// `FEATHERPLAY_HOME` gives `{home}/config` and `{home}/cache` (the logs in the cache
    /// too). Otherwise the OS's folders: on Windows `%APPDATA%/featherplay` and
    /// `%LOCALAPPDATA%/featherplay` (the logs there); on Linux the XDG base directories
    /// (`$XDG_CONFIG_HOME`, `$XDG_CACHE_HOME`, `$XDG_STATE_HOME`, by default `~/.config`,
    /// `~/.cache` and `~/.local/state`), each with a `featherplay` folder; on macOS
    /// `~/Library/Application Support`, `~/Library/Caches` and `~/Library/Logs`, each with a
    /// `featherplay` folder.
    pub fn resolve() -> Paths {
        if let Some(home) = env::var_os("FEATHERPLAY_HOME").filter(|v| !v.is_empty()) {
            return Paths::from_home(Path::new(&home));
        }
        Paths::system()
    }

    #[cfg(windows)]
    fn system() -> Paths {
        let base = |var: &str| {
            env::var_os(var)
                .map(PathBuf::from)
                .unwrap_or_default()
                .join("featherplay")
        };
        Paths {
            config: base("APPDATA"),
            cache: base("LOCALAPPDATA"),
            state: base("LOCALAPPDATA"),
        }
    }

    #[cfg(target_os = "macos")]
    fn system() -> Paths {
        Paths::in_library(&env::var_os("HOME").map(PathBuf::from).unwrap_or_default())
    }

    /// macOS's folders for an app under the home folder `home`'s `Library`.
    #[cfg(target_os = "macos")]
    fn in_library(home: &Path) -> Paths {
        let library = home.join("Library");
        Paths {
            config: library.join("Application Support/featherplay"),
            cache: library.join("Caches/featherplay"),
            state: library.join("Logs/featherplay"),
        }
    }

    #[cfg(target_os = "linux")]
    fn system() -> Paths {
        let home = env::var_os("HOME").map(PathBuf::from);
        let base = |var: &str, default: &str| {
            xdg_dir(
                env::var_os(var).map(PathBuf::from),
                home.as_deref(),
                default,
            )
            .join("featherplay")
        };
        Paths {
            config: base("XDG_CONFIG_HOME", ".config"),
            cache: base("XDG_CACHE_HOME", ".cache"),
            state: base("XDG_STATE_HOME", ".local/state"),
        }
    }

    /// The layout `resolve` uses for `FEATHERPLAY_HOME`, without reading the environment.
    pub fn from_home(home: &Path) -> Paths {
        Paths {
            config: home.join("config"),
            cache: home.join("cache"),
            state: home.join("cache"),
        }
    }

    /// The user's colour themes, a `.toml` file each (`ColourTheme::Custom`): `themes` in the
    /// config folder.
    pub fn themes(&self) -> PathBuf {
        self.config.join("themes")
    }
}

/// An XDG base directory: the variable's value when it's an absolute path (the spec says to
/// ignore a relative one), else `default` under the home folder.
#[cfg(target_os = "linux")]
fn xdg_dir(value: Option<PathBuf>, home: Option<&Path>, default: &str) -> PathBuf {
    match value {
        Some(dir) if dir.is_absolute() => dir,
        _ => home.map(|h| h.join(default)).unwrap_or_default(),
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use super::*;

    #[test]
    fn the_folders_are_the_librarys() {
        let p = Paths::in_library(Path::new("/Users/ada"));
        assert_eq!(
            p.config,
            PathBuf::from("/Users/ada/Library/Application Support/featherplay")
        );
        assert_eq!(
            p.cache,
            PathBuf::from("/Users/ada/Library/Caches/featherplay")
        );
        assert_eq!(
            p.state,
            PathBuf::from("/Users/ada/Library/Logs/featherplay")
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn an_xdg_variable_wins_unless_it_is_relative_or_empty() {
        let home = Path::new("/home/ada");
        assert_eq!(
            xdg_dir(Some("/data/cfg".into()), Some(home), ".config"),
            PathBuf::from("/data/cfg")
        );
        assert_eq!(
            xdg_dir(Some("cfg".into()), Some(home), ".config"),
            PathBuf::from("/home/ada/.config")
        );
        assert_eq!(
            xdg_dir(Some("".into()), Some(home), ".local/state"),
            PathBuf::from("/home/ada/.local/state")
        );
        assert_eq!(
            xdg_dir(None, Some(home), ".cache"),
            PathBuf::from("/home/ada/.cache")
        );
    }
}
