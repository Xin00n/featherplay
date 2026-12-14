//! Finding Chrome, Chromium, Firefox, Edge, Brave, Vivaldi and the others on a Mac (their app
//! bundles in /Applications or ~/Applications, and the default browser: `ThisPc`), and
//! starting one in a process group of its own, plainly, for the user to sign in
//! (`launch_plain`). Once it has quit, the app reads the cookies it kept: Firefox's from its
//! profile on disk (`cookies`), a Chromium browser's through that browser, started again
//! headless with the DevTools pipe (`launch`). The sign-in window itself has no pipe. The
//! browsers, and the order they're offered in, are in `common`.
//!
//! # Where each fact comes from
//! - **Bundles**: each browser installs as `{Name}.app` in /Applications (or ~/Applications
//!   for a per-user copy), its program in `Contents/MacOS/{executable}`, the bundle's
//!   `CFBundleExecutable`. The names below are those of each browser's current .dmg.
//! - **One browser process per profile**: Chromium keeps one per `--user-data-dir`
//!   (`chrome/browser/process_singleton_posix.cc`, used on macOS too), and Firefox's
//!   `--new-instance` starts its own on `--profile`, so a start on the temporary profile never
//!   hands over to a browser the user has open. The program in the bundle is the browser
//!   itself, not a launcher, so its process tells when it has quit; Chromium's
//!   `SingletonLock` link (`{host}-{pid}`) is watched as well (`ProfileLock`).
//! - **Default browser**: the `LSHandlerRoleAll` of the `https` entry in LaunchServices'
//!   `com.apple.launchservices.secure` preferences, a bundle id, matched to a known one.
//! - **Cookies**: a Chromium browser on macOS encrypts them with a key from the login
//!   keychain, its "{Name} Safe Storage" item, which only the browser itself may read without
//!   the user typing their password. So featherplay never reads a Chromium profile's cookies
//!   from disk: it starts the browser again, headless, on the closed sign-in profile with the
//!   DevTools pipe (`launch`), and the browser hands over its own cookies, as on Windows.
//!   Firefox doesn't encrypt them, and `cookies` reads its profile from disk.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

pub use crate::common::browsers::*;
use crate::window::Handle;

pub mod cookies;

/// Where a browser's installer puts it.
struct Place {
    id: &'static str,
    /// Its bundle's name, in /Applications.
    bundle: &'static str,
    /// The program inside the bundle, in `Contents/MacOS`.
    executable: &'static str,
    /// Its bundle id, to tell it as the default browser (lower case).
    bundle_id: &'static str,
}

const PLACES: [Place; 17] = [
    Place {
        id: "chrome",
        bundle: "Google Chrome.app",
        executable: "Google Chrome",
        bundle_id: "com.google.chrome",
    },
    Place {
        id: "chromium",
        bundle: "Chromium.app",
        executable: "Chromium",
        bundle_id: "org.chromium.chromium",
    },
    Place {
        id: "firefox",
        bundle: "Firefox.app",
        executable: "firefox",
        bundle_id: "org.mozilla.firefox",
    },
    Place {
        id: "edge",
        bundle: "Microsoft Edge.app",
        executable: "Microsoft Edge",
        bundle_id: "com.microsoft.edgemac",
    },
    Place {
        id: "brave",
        bundle: "Brave Browser.app",
        executable: "Brave Browser",
        bundle_id: "com.brave.browser",
    },
    Place {
        id: "vivaldi",
        bundle: "Vivaldi.app",
        executable: "Vivaldi",
        bundle_id: "com.vivaldi.vivaldi",
    },
    Place {
        id: "yandex",
        bundle: "Yandex.app",
        executable: "Yandex",
        bundle_id: "ru.yandex.desktop.yandex-browser",
    },
    Place {
        id: "opera",
        bundle: "Opera.app",
        executable: "Opera",
        bundle_id: "com.operasoftware.opera",
    },
    Place {
        id: "opera-gx",
        bundle: "Opera GX.app",
        executable: "Opera",
        bundle_id: "com.operasoftware.operagx",
    },
    Place {
        id: "chrome-beta",
        bundle: "Google Chrome Beta.app",
        executable: "Google Chrome Beta",
        bundle_id: "com.google.chrome.beta",
    },
    Place {
        id: "chrome-dev",
        bundle: "Google Chrome Dev.app",
        executable: "Google Chrome Dev",
        bundle_id: "com.google.chrome.dev",
    },
    Place {
        id: "chrome-canary",
        bundle: "Google Chrome Canary.app",
        executable: "Google Chrome Canary",
        bundle_id: "com.google.chrome.canary",
    },
    Place {
        id: "edge-beta",
        bundle: "Microsoft Edge Beta.app",
        executable: "Microsoft Edge Beta",
        bundle_id: "com.microsoft.edgemac.beta",
    },
    Place {
        id: "edge-dev",
        bundle: "Microsoft Edge Dev.app",
        executable: "Microsoft Edge Dev",
        bundle_id: "com.microsoft.edgemac.dev",
    },
    Place {
        id: "edge-canary",
        bundle: "Microsoft Edge Canary.app",
        executable: "Microsoft Edge Canary",
        bundle_id: "com.microsoft.edgemac.canary",
    },
    Place {
        id: "brave-beta",
        bundle: "Brave Browser Beta.app",
        executable: "Brave Browser Beta",
        bundle_id: "com.brave.browser.beta",
    },
    Place {
        id: "brave-nightly",
        bundle: "Brave Browser Nightly.app",
        executable: "Brave Browser Nightly",
        bundle_id: "com.brave.browser.nightly",
    },
];

fn place(browser: &Browser) -> Option<&'static Place> {
    PLACES.iter().find(|p| p.id == browser.id)
}

/// What finding a browser reads, so tests can stand in for the Mac. Only ever reads.
pub trait Lookup {
    fn env(&self, var: &str) -> Option<OsString>;
    /// A file this user may run, following links.
    fn is_file(&self, path: &Path) -> bool;
    /// The bundle id https links open with (lower case), if one is set.
    fn https_bundle_id(&self) -> Option<String>;

    /// The exe of the known browser https links open with: the user's default browser.
    fn https_handler(&self) -> Option<PathBuf>
    where
        Self: Sized,
    {
        default_browser(self)
    }
}

/// This Mac: the environment, the disk, LaunchServices' preferences.
pub struct ThisPc;

impl Lookup for ThisPc {
    fn env(&self, var: &str) -> Option<OsString> {
        std::env::var_os(var).filter(|v| !v.is_empty())
    }

    fn is_file(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }

    fn https_bundle_id(&self) -> Option<String> {
        let home = PathBuf::from(self.env("HOME")?);
        let plist = home.join(
            "Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist",
        );
        // The file is a binary property list: plutil writes it out as XML.
        let out = Command::new("/usr/bin/plutil")
            .args(["-convert", "xml1", "-o", "-"])
            .arg(&plist)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        https_handler_in(&String::from_utf8_lossy(&out.stdout))
    }
}

/// The `LSHandlerRoleAll` of the handler whose `LSHandlerURLScheme` is `https`, in
/// LaunchServices' preferences as XML; lower case. Only a dict's own keys count: a handler's
/// `LSHandlerPreferredVersions` dict holds an `LSHandlerRoleAll` of its own (`-`).
fn https_handler_in(xml: &str) -> Option<String> {
    /// One open dict: its own keys' string values, and the key waiting for its value.
    #[derive(Default)]
    struct Dict {
        scheme: Option<String>,
        role_all: Option<String>,
        key: Option<String>,
    }
    let mut open: Vec<Dict> = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        let text_until = |r: &str, close: &str| -> Option<(String, usize)> {
            let end = r.find(close)?;
            Some((r[..end].trim().to_string(), end + close.len()))
        };
        if let Some(r) = rest.strip_prefix("<dict>") {
            open.push(Dict::default());
            rest = r;
        } else if let Some(r) = rest.strip_prefix("</dict>") {
            if let Some(d) = open.pop()
                && d.scheme.as_deref() == Some("https")
                && let Some(id) = d.role_all.filter(|id| id != "-")
            {
                return Some(id.to_lowercase());
            }
            rest = r;
        } else if let Some(r) = rest.strip_prefix("<key>") {
            let (key, used) = text_until(r, "</key>")?;
            if let Some(d) = open.last_mut() {
                d.key = Some(key);
            }
            rest = &r[used..];
        } else if let Some(r) = rest.strip_prefix("<string>") {
            let (value, used) = text_until(r, "</string>")?;
            if let Some(d) = open.last_mut() {
                match d.key.take().as_deref() {
                    Some("LSHandlerURLScheme") => d.scheme = Some(value),
                    Some("LSHandlerRoleAll") => d.role_all = Some(value),
                    _ => {}
                }
            }
            rest = &r[used..];
        } else {
            // Any other tag: a value that isn't a string ends the key waiting for one.
            if let Some(d) = open.last_mut()
                && !rest.starts_with("</")
            {
                d.key = None;
            }
            rest = &rest[1..];
        }
    }
    None
}

/// The sandbox a browser runs in, which decides where its profile can be: none on macOS, so
/// the profile goes in the app's cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sandbox {
    None,
}

impl Sandbox {
    /// The folder a sandboxed browser's temporary profile goes in: none here.
    pub fn profiles(&self, _pc: &impl Lookup) -> Option<PathBuf> {
        None
    }
}

/// The folders a sandboxed browser's temporary profile may have been put in: none here.
pub fn sandbox_profile_folders() -> Vec<PathBuf> {
    Vec::new()
}

/// A browser's program as found, and the sandbox it runs in.
#[derive(Debug, PartialEq, Eq)]
pub struct Located {
    pub exe: PathBuf,
    pub sandbox: Sandbox,
}

impl Browser {
    /// The browser's program, in its bundle in /Applications, else in ~/Applications.
    pub fn find(&self, pc: &impl Lookup) -> Option<PathBuf> {
        self.locate(pc).map(|l| l.exe)
    }

    /// The program `find` gives, and the sandbox it runs in (none).
    pub fn locate(&self, pc: &impl Lookup) -> Option<Located> {
        let place = place(self)?;
        candidates(place, pc)
            .into_iter()
            .find(|exe| pc.is_file(exe))
            .map(|exe| Located {
                exe,
                sandbox: Sandbox::None,
            })
    }

    /// The sandbox the program at `exe` runs this browser in: none.
    pub fn sandbox_of(&self, _exe: &Path, _pc: &impl Lookup) -> Sandbox {
        Sandbox::None
    }
}

/// Where `place`'s program may be, in the order they're tried.
fn candidates(place: &Place, pc: &impl Lookup) -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/Applications")];
    if let Some(home) = pc.env("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }
    dirs.into_iter()
        .map(|d| {
            d.join(place.bundle)
                .join("Contents/MacOS")
                .join(place.executable)
        })
        .collect()
}

/// The known browsers installed on this Mac, in the order of `ALL`. None is blocked here.
pub fn found(pc: &impl Lookup) -> Vec<Found> {
    ALL.into_iter()
        .filter_map(|browser| {
            let exe = browser.find(pc)?;
            Some(Found {
                browser,
                exe,
                blocked: None,
            })
        })
        .collect()
}

/// The user's default browser is none of `found` (Safari, say): one the sign-in can't open.
pub fn default_elsewhere(pc: &impl Lookup, found: &[Found]) -> bool {
    pc.https_bundle_id().is_some_and(|id| {
        !found
            .iter()
            .filter_map(|f| place(f.browser))
            .any(|p| p.bundle_id == id)
    })
}

/// The program of the known browser that https links open with.
fn default_browser(pc: &impl Lookup) -> Option<PathBuf> {
    let id = pc.https_bundle_id()?;
    let place = PLACES.iter().find(|p| p.bundle_id == id)?;
    by_id(place.id)?.find(pc)
}

/// The lock a Chromium browser keeps on its profile while it runs: `SingletonLock`, a link
/// whose target reads `{host}-{pid}` (`chrome/browser/process_singleton_posix.cc`), gone on a
/// clean exit but left after a kill. So a lock only counts while a process holds it
/// (`holder`); one left behind is stale. Firefox locks its profile with `fcntl` on
/// `.parentlock`, which tells no pid: for it the browser's own process is watched alone.
#[derive(Clone, Debug)]
pub struct ProfileLock {
    profile: PathBuf,
    kind: Kind,
    link: Option<PathBuf>,
}

impl ProfileLock {
    pub fn new(profile: &Path, kind: Kind) -> Self {
        let link = match kind {
            Kind::Chromium => Some(profile.join("SingletonLock")),
            Kind::Firefox => None,
        };
        Self {
            profile: profile.to_path_buf(),
            kind,
            link,
        }
    }

    /// The running process that holds the lock, if any: the one with the lock's pid, if it
    /// was started on this profile (it's in its arguments), so a reused pid never counts.
    pub fn holder(&self) -> Option<u32> {
        let target = std::fs::read_link(self.link.as_ref()?).ok()?;
        let target = target.as_os_str().as_bytes();
        let digits = target
            .iter()
            .rev()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let pid: u32 = std::str::from_utf8(&target[target.len() - digits..])
            .ok()?
            .parse()
            .ok()?;
        (pid > 1 && self.started_on_profile(pid)).then_some(pid)
    }

    /// The process `pid`'s arguments name this profile.
    fn started_on_profile(&self, pid: u32) -> bool {
        let Some(args) = process_args(pid) else {
            return false;
        };
        let profile = self.profile.as_os_str().as_bytes();
        find(&args, profile).is_some()
    }
}

/// The process `pid`'s arguments and environment, as the kernel keeps them
/// (`KERN_PROCARGS2`); `None` for a process that's gone or isn't this user's.
fn process_args(pid: u32) -> Option<Vec<u8>> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: a valid name of three ints, a null buffer to ask for the size.
    let asked = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if asked != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: a buffer of `size` bytes and its size.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    buf.truncate(size);
    Some(buf)
}

/// Where `needle` first starts in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// How often a running browser's profile is looked at for the session (`Running::exited`).
const SESSION_CHECK: Duration = Duration::from_secs(2);
/// How often its windows are counted, and how long it may have none (after it had one)
/// before it counts as closed.
const WINDOW_CHECK: Duration = Duration::from_millis(500);
const NO_WINDOW_FOR: Duration = Duration::from_secs(2);

/// What `Running::exited` watches while the sign-in's browser runs.
#[derive(Default)]
struct Watch {
    /// When the profile was last looked at for the session.
    session_checked: Option<Instant>,
    /// When its windows were last counted, whether it has had one, and since when it has had
    /// none.
    windows_checked: Option<Instant>,
    had_window: bool,
    none_since: Option<Instant>,
    /// It has been asked to quit (the session came, or its last window closed).
    asked: bool,
}

/// The running browser, the leader of its own process group. Dropping it ends the group:
/// the browser and every helper it started.
pub struct Running {
    /// Whether the process has been reaped (its exit seen by `waitpid`).
    reaped: Mutex<bool>,
    pub pid: u32,
    /// The profile's lock, which tells the browser is still open after its process exited.
    lock: Option<ProfileLock>,
    /// What `exited` watches while the browser runs: the session in its profile, its windows.
    session: Mutex<Watch>,
}

impl Running {
    /// The browser has exited: its process, and the process that holds its profile's lock
    /// (its helpers may linger a moment). With no lock to watch, its process alone.
    ///
    /// On macOS closing a browser's last window leaves it running, so the user's "close it
    /// when you're done" never ends it. So while it runs, its profile is looked at every
    /// `SESSION_CHECK` for YouTube's session cookie (names only, `cookies::has_youtube_session`),
    /// and its windows are counted every `WINDOW_CHECK` (`window_count`). Once it has written
    /// the session, or has had no window for `NO_WINDOW_FOR` after it had one, it's asked to
    /// quit (`quit`: a clean exit, which writes the rest of its cookies), and its exit is the
    /// sign-in's end, as a quit by the user is.
    pub fn exited(&self) -> bool {
        let running = !self.process_exited();
        if running {
            self.quit_once_signed_in();
            return false;
        }
        self.lock.as_ref().is_none_or(|l| l.holder().is_none())
    }

    /// Asks the browser to quit once its profile holds the session, or once its last window
    /// has closed (see `exited`).
    fn quit_once_signed_in(&self) {
        let Some(lock) = &self.lock else { return };
        let mut watch = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        if watch.asked {
            return;
        }
        let now = Instant::now();
        if watch
            .windows_checked
            .is_none_or(|t| t.elapsed() >= WINDOW_CHECK)
        {
            watch.windows_checked = Some(now);
            match window_count(self.pid) {
                Some(n) if n > 0 => {
                    watch.had_window = true;
                    watch.none_since = None;
                }
                Some(_) if watch.had_window => {
                    let since = *watch.none_since.get_or_insert(now);
                    if since.elapsed() >= NO_WINDOW_FOR {
                        log::info!(
                            "browser sign-in: the browser's last window closed; asking it to quit"
                        );
                        watch.asked = true;
                        drop(watch);
                        self.quit();
                        return;
                    }
                }
                _ => {}
            }
        }
        if watch
            .session_checked
            .is_some_and(|t| t.elapsed() < SESSION_CHECK)
        {
            return;
        }
        watch.session_checked = Some(now);
        if cookies::has_youtube_session(&lock.profile, lock.kind) {
            log::info!(
                "browser sign-in: the session is in the profile; asking the browser to quit"
            );
            watch.asked = true;
            drop(watch);
            self.quit();
        }
    }

    /// Waits up to `limit` for the browser to exit; says whether it did.
    pub fn wait(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if self.exited() {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
    }

    /// Asks the browser to quit: SIGINT to the process that holds its profile's lock, else
    /// to the process started. Chromium's shutdown handler takes it as a clean exit that
    /// writes its cookie store first; Firefox writes its cookies within half a second of
    /// each change. `wait` then tells when it has exited.
    pub fn quit(&self) {
        if let Some(holder) = self.holder() {
            signal(holder, libc::SIGINT);
        } else if !self.process_exited() {
            // Not reaped yet (`process_exited` says so), so its pid is still ours.
            signal(self.pid, libc::SIGINT);
        }
    }

    /// Ends the browser and every process in its group, and the process holding its
    /// profile's lock if that's another.
    pub fn kill(&self) {
        let holder = self.holder();
        let pgid = libc::pid_t::try_from(self.pid).unwrap_or(0);
        if pgid > 0 {
            // SAFETY: a signal to the process group our child leads (`process_group(0)`); no
            // memory is touched. A group that's gone already is ESRCH, which is fine.
            unsafe { libc::killpg(pgid, libc::SIGKILL) };
        }
        if let Some(holder) = holder {
            signal(holder, libc::SIGKILL);
        }
        // Reaps it, so no zombie stays; it has been sent SIGKILL, so this doesn't wait long.
        let mut reaped = self.reaped.lock().unwrap_or_else(PoisonError::into_inner);
        if !*reaped {
            let mut status = 0;
            // SAFETY: our own child's pid and a local status.
            unsafe { libc::waitpid(self.pid as libc::pid_t, &mut status, 0) };
            *reaped = true;
        }
    }

    fn holder(&self) -> Option<u32> {
        self.lock.as_ref()?.holder()
    }

    /// Its process has exited (and is reaped, so its pid is no longer ours).
    fn process_exited(&self) -> bool {
        let mut reaped = self.reaped.lock().unwrap_or_else(PoisonError::into_inner);
        if *reaped {
            return true;
        }
        let mut status = 0;
        // SAFETY: our own child's pid, a local status; WNOHANG doesn't block.
        let got = unsafe { libc::waitpid(self.pid as libc::pid_t, &mut status, libc::WNOHANG) };
        if got != 0 {
            // Its pid (it exited), or -1 (no such child: already gone).
            *reaped = true;
        }
        *reaped
    }
}

/// Sends `sig` to `pid`: one of our children, or a process started on our temporary profile.
fn signal(pid: u32, sig: libc::c_int) {
    let pid = libc::pid_t::try_from(pid).unwrap_or(0);
    if pid > 1 {
        // SAFETY: a signal to one process; no memory is touched. One that's gone is ESRCH.
        unsafe { libc::kill(pid, sig) };
    }
}

/// Dropping a running browser ends it, as on Windows (whose job ends with its handle): callers
/// drop it on purpose.
impl Drop for Running {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Starts `exe` with `args`: a browser as the user would start it, for the sign-in window.
/// Nothing of the app's reaches it but its arguments (every descriptor of the app's is
/// close-on-exec; its standard ones are /dev/null). It leads a process group of its own,
/// which `Running` ends, and responsible for itself, so the system names the browser, not
/// featherplay, in the prompts it causes (`spawn_disclaimed`). macOS can't have it killed if
/// the app is (Linux's death signal), so
/// a crash mid-sign-in leaves the browser open on its temporary profile, which the next start
/// deletes once it has quit. With `lock`, it counts as running while that's held, after its
/// own process has exited too.
pub fn launch_plain(
    exe: &Path,
    args: &[OsString],
    lock: Option<ProfileLock>,
) -> io::Result<Running> {
    let pid = spawn_disclaimed(exe, args, None)?;
    Ok(Running {
        pid,
        reaped: Mutex::new(false),
        lock,
        session: Mutex::new(Watch::default()),
    })
}

/// `responsibility_spawnattrs_setdisclaim(attrs, disclaim)` from `<spawn_private.h>`.
type SetDisclaim = unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int;

/// `responsibility_spawnattrs_setdisclaim`, in libSystem since macOS 10.14: the child is
/// responsible for itself, so the system credits its permission prompts (passkeys, the
/// camera, the keychain) to the browser by name, not to featherplay, which started it.
/// Terminal, iTerm and LLDB start programs this way. Private, so it's looked up when first
/// needed rather than linked: if a later macOS drops it, the browser still starts, with its
/// prompts credited to featherplay.
fn set_disclaim() -> Option<SetDisclaim> {
    static FOUND: OnceLock<Option<SetDisclaim>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        // SAFETY: a lookup by a NUL-terminated name in the images already loaded.
        let symbol = unsafe {
            libc::dlsym(
                libc::RTLD_DEFAULT,
                c"responsibility_spawnattrs_setdisclaim".as_ptr(),
            )
        };
        if symbol.is_null() {
            log::info!(
                "macOS has no responsibility_spawnattrs_setdisclaim; browsers start as ours"
            );
            return None;
        }
        // SAFETY: the symbol has had this signature since it appeared (`<spawn_private.h>`).
        Some(unsafe { std::mem::transmute::<*mut libc::c_void, SetDisclaim>(symbol) })
    })
}

/// Starts `exe` with `args` through `posix_spawn`: in a process group of its own, its
/// standard descriptors /dev/null, no other descriptor of the app's (`POSIX_SPAWN_CLOEXEC_DEFAULT`)
/// but `pipe`'s two ends as its descriptors 3 and 4 when given, and responsible for itself
/// where macOS allows it ([`set_disclaim`]). Its pid.
fn spawn_disclaimed(
    exe: &Path,
    args: &[OsString],
    pipe: Option<(libc::c_int, libc::c_int)>,
) -> io::Result<u32> {
    use std::ffi::CString;
    let nul = |e| io::Error::new(io::ErrorKind::InvalidInput, e);
    let program = CString::new(exe.as_os_str().as_bytes()).map_err(nul)?;
    let mut argv_owned = vec![program.clone()];
    for a in args {
        argv_owned.push(CString::new(a.as_bytes()).map_err(nul)?);
    }
    let mut argv: Vec<*mut libc::c_char> =
        argv_owned.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    let check = |rc: libc::c_int| {
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(rc))
        }
    };
    let dev_null = c"/dev/null";
    // The pipe's ends, copied to descriptors from 10 up (close-on-exec), for the file actions.
    let high = match pipe {
        None => None,
        Some((read, write)) => {
            // SAFETY: duplicating descriptors the caller owns; the copies are closed below.
            let (r, w) = unsafe {
                (
                    libc::fcntl(read, libc::F_DUPFD_CLOEXEC, 10),
                    libc::fcntl(write, libc::F_DUPFD_CLOEXEC, 10),
                )
            };
            if r < 0 || w < 0 {
                let e = io::Error::last_os_error();
                // SAFETY: closing only the copies that were made.
                unsafe {
                    if r >= 0 {
                        libc::close(r);
                    }
                    if w >= 0 {
                        libc::close(w);
                    }
                }
                return Err(e);
            }
            Some((r, w))
        }
    };
    // SAFETY: the attributes and file actions are initialised before use and destroyed on
    // every way out; every pointer passed (the program, argv, /dev/null) outlives the call;
    // `environ` is the process's own environment.
    unsafe {
        let mut attrs: libc::posix_spawnattr_t = std::ptr::null_mut();
        let mut actions: libc::posix_spawn_file_actions_t = std::ptr::null_mut();
        check(libc::posix_spawnattr_init(&mut attrs))?;
        if let Err(e) = check(libc::posix_spawn_file_actions_init(&mut actions)) {
            libc::posix_spawnattr_destroy(&mut attrs);
            return Err(e);
        }
        let spawned = (|| {
            let flags = libc::POSIX_SPAWN_SETPGROUP | libc::POSIX_SPAWN_CLOEXEC_DEFAULT;
            check(libc::posix_spawnattr_setflags(
                &mut attrs,
                flags as libc::c_short,
            ))?;
            check(libc::posix_spawnattr_setpgroup(&mut attrs, 0))?;
            if let Some(disclaim) = set_disclaim() {
                // A refusal only costs the prompts' name, so the browser starts regardless.
                if let Err(e) = check(disclaim(&mut attrs, 1)) {
                    log::info!("the browser starts as ours: {e}");
                }
            }
            for fd in 0..3 {
                let mode = if fd == 0 {
                    libc::O_RDONLY
                } else {
                    libc::O_WRONLY
                };
                check(libc::posix_spawn_file_actions_addopen(
                    &mut actions,
                    fd,
                    dev_null.as_ptr(),
                    mode,
                    0,
                ))?;
            }
            if let Some((read, write)) = high {
                // dup2 onto 3 and 4 keeps them open in the child, CLOEXEC_DEFAULT aside. From
                // copies above 10: a dup2 of 4 onto 4 would keep its close-on-exec, and one
                // end already at the other's target would be overwritten.
                check(libc::posix_spawn_file_actions_adddup2(
                    &mut actions,
                    read,
                    3,
                ))?;
                check(libc::posix_spawn_file_actions_adddup2(
                    &mut actions,
                    write,
                    4,
                ))?;
            }
            unsafe extern "C" {
                static environ: *const *mut libc::c_char;
            }
            let mut pid: libc::pid_t = 0;
            check(libc::posix_spawn(
                &mut pid,
                program.as_ptr(),
                &actions,
                &attrs,
                argv.as_ptr(),
                environ,
            ))?;
            Ok(pid as u32)
        })();
        libc::posix_spawn_file_actions_destroy(&mut actions);
        libc::posix_spawnattr_destroy(&mut attrs);
        if let Some((r, w)) = high {
            libc::close(r);
            libc::close(w);
        }
        spawned
    }
}

#[allow(non_camel_case_types, reason = "CoreFoundation's names")]
type CFTypeRef = *const std::ffi::c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFTypeRef;
    static kCGWindowOwnerPID: CFTypeRef;
    static kCGWindowLayer: CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
    fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, the_type: isize, out: *mut std::ffi::c_void) -> u8;
    fn CFRelease(cf: CFTypeRef);
}

/// The ordinary windows (layer 0, minimised ones included) the process `pid` has, from the
/// window server's list (`CGWindowListCopyWindowInfo`, `kCGWindowListOptionAll`), which tells
/// each window's owner and layer without the screen recording permission (only titles need
/// it). `None` if the list couldn't be had.
fn window_count(pid: u32) -> Option<usize> {
    /// `kCFNumberSInt32Type`.
    const SINT32: isize = 3;
    // SAFETY: the list is a CFArray of CFDictionaries the window server made for us, released
    // below; every value read is checked for null and read as the 32-bit number it is.
    unsafe {
        let list = CGWindowListCopyWindowInfo(0, 0);
        if list.is_null() {
            return None;
        }
        let number = |dict: CFTypeRef, key: CFTypeRef| -> Option<i32> {
            let value = CFDictionaryGetValue(dict, key);
            let mut out = 0i32;
            (!value.is_null() && CFNumberGetValue(value, SINT32, (&raw mut out).cast()) != 0)
                .then_some(out)
        };
        let count = (0..CFArrayGetCount(list))
            .map(|i| CFArrayGetValueAtIndex(list, i))
            .filter(|&w| {
                number(w, kCGWindowOwnerPID) == Some(pid as i32)
                    && number(w, kCGWindowLayer) == Some(0)
            })
            .count();
        CFRelease(list);
        Some(count)
    }
}

/// The app's ends of the two pipes `launch` starts a browser with.
pub struct Pipes {
    /// Commands go in here; the browser reads them on its descriptor 3.
    pub to_browser: std::fs::File,
    /// The browser writes on its descriptor 4; replies come out here.
    pub from_browser: std::fs::File,
}

/// A pipe whose two ends are close-on-exec: (read, write).
fn pipe() -> io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::FromRawFd;
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: a valid out array of two descriptors.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for fd in fds {
        // SAFETY: a descriptor this function just made.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    // SAFETY: both are fresh descriptors that only these values own.
    Ok(unsafe {
        (
            std::os::fd::OwnedFd::from_raw_fd(fds[0]),
            std::os::fd::OwnedFd::from_raw_fd(fds[1]),
        )
    })
}

/// Starts `exe` with `args` and the DevTools pipe (`--remote-debugging-pipe`, which Chromium
/// reads on descriptor 3 and writes on descriptor 4, `content/browser/devtools/
/// devtools_pipe_handler.cc`), in a process group of its own, as `launch_plain` does. The
/// headless read of the sign-in's profile: the browser decrypts its own cookies and hands them
/// over the pipe, so featherplay never needs its key from the keychain.
pub fn launch(exe: &Path, args: &[OsString]) -> io::Result<(Running, Pipes)> {
    use std::os::fd::AsRawFd;
    let (browser_read, to_browser) = pipe()?;
    let (from_browser, browser_write) = pipe()?;
    let pid = spawn_disclaimed(
        exe,
        args,
        Some((browser_read.as_raw_fd(), browser_write.as_raw_fd())),
    );
    // The browser has its own copies now; ours would keep the pipe open after it exits.
    drop(browser_read);
    drop(browser_write);
    Ok((
        Running {
            pid: pid?,
            reaped: Mutex::new(false),
            lock: None,
            session: Mutex::new(Watch::default()),
        },
        Pipes {
            to_browser: std::fs::File::from(to_browser),
            from_browser: std::fs::File::from(from_browser),
        },
    ))
}

/// The visible top-level windows of the process `pid`: none are looked for on macOS (that
/// needs the screen recording permission's window list).
pub fn visible_windows(_pid: u32) -> Vec<Handle> {
    Vec::new()
}

/// Would ask `window` to close; there is none (see [`visible_windows`]).
pub fn close_window(_window: Handle) {}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        home: &'static str,
        files: Vec<PathBuf>,
        https: Option<&'static str>,
    }

    impl Lookup for Fake {
        fn env(&self, var: &str) -> Option<OsString> {
            (var == "HOME").then(|| self.home.into())
        }
        fn is_file(&self, path: &Path) -> bool {
            self.files.iter().any(|f| f == path)
        }
        fn https_bundle_id(&self) -> Option<String> {
            self.https.map(str::to_string)
        }
    }

    /// The lookup finds it on the macOS versions we build on; if this fails, browsers still
    /// start, but their permission prompts name featherplay.
    #[test]
    fn the_private_disclaim_function_is_found() {
        assert!(set_disclaim().is_some());
    }

    #[test]
    fn browsers_are_found_in_either_applications_folder_in_alls_order() {
        let pc = Fake {
            home: "/Users/u",
            files: vec![
                "/Users/u/Applications/Firefox.app/Contents/MacOS/firefox".into(),
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into(),
            ],
            https: Some("org.mozilla.firefox"),
        };
        let found = found(&pc);
        let ids: Vec<_> = found.iter().map(|f| f.browser.id).collect();
        assert_eq!(ids, ["chrome", "firefox"]);
        assert_eq!(
            pc.https_handler().as_deref(),
            Some(Path::new(
                "/Users/u/Applications/Firefox.app/Contents/MacOS/firefox"
            ))
        );
        assert!(!default_elsewhere(&pc, &found));
        let safari = Fake {
            https: Some("com.apple.safari"),
            ..pc
        };
        assert!(default_elsewhere(&safari, &found));
        assert_eq!(safari.https_handler(), None);
    }

    #[test]
    fn every_browser_has_a_place() {
        for browser in ALL {
            let p = place(browser).unwrap_or_else(|| panic!("{} has no place", browser.id));
            assert_eq!(p.bundle_id, p.bundle_id.to_lowercase());
        }
    }

    #[test]
    fn the_https_handler_is_read_from_launch_services_xml() {
        let xml = "<plist><dict><key>LSHandlers</key><array>\
            <dict><key>LSHandlerContentType</key><string>public.html</string>\
            <key>LSHandlerRoleAll</key><string>com.apple.safari</string></dict>\
            <dict><key>LSHandlerPreferredVersions</key><dict><key>LSHandlerRoleAll</key>\
            <string>-</string></dict><key>LSHandlerRoleAll</key><string>com.Google.Chrome</string>\
            <key>LSHandlerURLScheme</key><string>https</string></dict></array></dict></plist>";
        assert_eq!(https_handler_in(xml).as_deref(), Some("com.google.chrome"));
        assert_eq!(https_handler_in("<plist/>"), None);
    }

    /// A child started with the pipe reads descriptor 3 and writes descriptor 4, as Chromium
    /// does; its exit is seen and it's reaped.
    #[test]
    fn a_launched_child_gets_the_pipe_on_3_and_4() {
        use std::io::{Read, Write};
        let args: Vec<OsString> = vec!["-c".into(), "head -c 5 <&3 >&4".into()];
        let (running, mut pipes) = launch(Path::new("/bin/sh"), &args).unwrap();
        pipes.to_browser.write_all(b"hello").unwrap();
        drop(pipes.to_browser);
        let mut got = String::new();
        pipes.from_browser.read_to_string(&mut got).unwrap();
        assert_eq!(got, "hello");
        assert!(running.wait(Duration::from_secs(5)), "it exits");
        let plain = launch_plain(Path::new("/bin/sleep"), &["30".into()], None).unwrap();
        assert!(!plain.exited());
        plain.kill();
        assert!(plain.exited());
    }

    #[test]
    fn a_process_without_windows_counts_none() {
        assert_eq!(window_count(std::process::id()), Some(0));
    }

    #[test]
    fn this_process_is_found_by_its_arguments() {
        let args = process_args(std::process::id()).expect("our own arguments");
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().as_bytes();
        assert!(find(&args, name).is_some());
    }
}
