//! "Use Microsoft Edge" (or Google Chrome, Brave or Vivaldi, and Chromium and Firefox on
//! Linux: `featherplay_platform::browsers`): Google's sign-in in a real browser window (its
//! own address bar, padlock, passkeys and Windows Hello), for people who'd rather not type
//! their password into a window of the app. On Windows the WebView2 window (`webview`) stays
//! the default; Linux has no such window, so this is its way in, with the pasted cookie
//! header.
//!
//! Which browser: the page offers one of those found on this PC (`offers`) and starts the
//! sign-in with it (`start`).
//!
//! How it goes, on its own thread:
//! 1. Find the browser's exe (`browsers`: on Windows App Paths, then where its installer puts
//!    it; on Linux `PATH`, then where its package puts it, then its Snap or Flatpak). On
//!    Windows a policy that turns the pipe off means it isn't started (`Outcome::Unusable`).
//! 2. Make a temporary profile (`profile`): `{cache}/signin-{pid}-{random}`, or, for a Snap or
//!    a Flatpak, `featherplay-signin-{pid}-{random}` in the folder its sandbox lets it reach
//!    (`Sandbox::profiles`). The user's own browser profile is never touched.
//! 3. Start the browser plainly on the profile, on Google's sign-in page, in a kill-on-close
//!    job (Linux: a process group of its own) (`browsers::launch_plain`): no pipe, no switch
//!    about automation, so Google's sign-in sees the browser as the user would start it
//!    (with the pipe, Chromium tells every page it's automated, `navigator.webdriver`, and
//!    Google may refuse such a browser: "This browser or app may not be secure"). The user
//!    signs in and closes it; closing it writes the profile's cookies to its folder. It's
//!    closed once its process has exited and, on Linux, the profile's lock is let go
//!    (`browsers::ProfileLock`), which a launcher that hands over and exits doesn't. Left
//!    open for 15 minutes, it's asked to quit as closing it would (`Running::quit`), and
//!    ended 5 s later if it's still there; the read follows all the same, so a sign-in that
//!    happened isn't lost.
//! 4. Read the cookies it kept. Windows: start it again on that profile, headless and on a
//!    blank page, with the pipe (`browsers::launch`, which documents how the pipe reaches
//!    Chromium; `browsers::HEADLESS`), so no Google page is open while the pipe is. A pipe
//!    only: never `--remote-debugging-port`, so no other program can connect. Ask for the
//!    cookies once (again every 5 s until the first answer, see `first_reply`), then
//!    `Browser.close` (the app can send only those two, `cdp`), wait up to 5 s for it to
//!    exit, then end it. Linux: read the profile's cookie database from disk
//!    (`browsers::cookies`), with nothing started.
//! 5. Signed in = the YouTube session cookies (`session::signed_in`, the rule the WebView2
//!    path and the controller use), and the header both sign-ins build from them
//!    (`session::music_cookies`; every other site's cookies are dropped). None means the
//!    browser was closed before the sign-in finished (or, at the time limit, `TimedOut`).
//!    Then the profile is deleted and the header handed over, as the WebView2 window does.
//!
//! It ends early, ending the browser and deleting the profile, when the browser exits within
//! 3 s (it didn't start), when the read gets no answer (a policy may block DevTools) or the
//! pipe breaks, when the cookies can't be read (on Linux, a Chromium that kept them under the
//! keyring's key: `Outcome::Blocked`), or on Cancel. macOS reads a Chromium profile as
//! Windows does (headless, over the pipe: its cookies' key is the browser's alone, in the
//! login keychain) and Firefox's from disk, as Linux does; and since closing a window doesn't
//! quit a browser there, the platform asks it to quit once the session is in its profile.
//! Profiles a crash left behind are deleted at the next start (`sweep`).
//!
//! "Switch Google account" stays on the WebView2 window: it relies on that window's
//! profile remembering earlier logins for Google's account chooser, and this profile is
//! thrown away after every sign-in. On Linux and macOS it opens the Sign in page instead.
//!
//! Cookie values are never logged, printed or written here.

#[cfg(any(windows, target_os = "macos"))]
mod cdp;
mod profile;

use std::ffi::OsString;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
#[cfg(any(windows, target_os = "macos"))]
use {
    cdp::{Client, Method, Reply},
    std::io::Write,
    std::sync::mpsc::{Receiver, RecvTimeoutError},
};

use super::session::{self, Cookie};
use featherplay_platform::browsers;
pub use featherplay_platform::browsers::{ALL, Block, Browser, by_id};

/// How a browser sign-in ended.
#[derive(PartialEq)]
pub enum Outcome {
    /// The `cookie:` header for music.youtube.com, with a session cookie in it.
    SignedIn(String),
    /// The browser isn't installed (or can't be found).
    NotFound,
    /// The browser couldn't be started, or exited before it answered.
    DidntStart(String),
    /// The browser never answered: a policy may block DevTools. On Linux: it kept the
    /// cookies under the keyring's key, which featherplay never asks for.
    Blocked,
    /// The browser can't be used (its `RemoteDebuggingAllowed` policy is off), so it wasn't
    /// started.
    #[cfg(windows)]
    Unusable(Block),
    /// The user closed the browser before signing in.
    Closed,
    /// No sign-in within the time limit.
    TimedOut,
    /// The pipe broke, or the browser stopped answering.
    Lost(String),
    /// The user pressed Cancel.
    Cancelled,
}

/// The header stays out of debug output.
impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Outcome::SignedIn(h) => write!(f, "SignedIn({} bytes)", h.len()),
            Outcome::NotFound => f.write_str("NotFound"),
            Outcome::DidntStart(e) => write!(f, "DidntStart({e:?})"),
            Outcome::Blocked => f.write_str("Blocked"),
            #[cfg(windows)]
            Outcome::Unusable(why) => write!(f, "Unusable({why:?})"),
            Outcome::Closed => f.write_str("Closed"),
            Outcome::TimedOut => f.write_str("TimedOut"),
            Outcome::Lost(e) => write!(f, "Lost({e:?})"),
            Outcome::Cancelled => f.write_str("Cancelled"),
        }
    }
}

/// Ends a running browser sign-in.
#[derive(Clone)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Starts a sign-in in `browser` on its own thread, with its profile under `cache`; `done`
/// runs on that thread once the browser is gone and the profile deleted, always (a panic on
/// the way ends as `Lost`, after the guards have ended the browser and deleted the profile).
pub fn start(
    browser: &'static Browser,
    cache: PathBuf,
    done: impl FnOnce(Outcome) + Send + 'static,
) -> Result<Cancel, String> {
    let cancel = Cancel(Arc::new(AtomicBool::new(false)));
    let flag = cancel.0.clone();
    std::thread::Builder::new()
        .name("featherplay-browser-signin".into())
        .spawn(move || {
            let run = AssertUnwindSafe(|| run_on(&browsers::ThisPc, browser, &cache, &flag));
            let outcome = std::panic::catch_unwind(run)
                .unwrap_or_else(|_| Outcome::Lost("the sign-in thread panicked".into()));
            done(outcome)
        })
        .map(|_| cancel)
        .map_err(|e| format!("browser sign-in thread: {e}"))
}

/// A known browser that's installed on this PC, as the sign-in page offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub browser: &'static Browser,
    /// Why the sign-in can't use it (a policy on this PC turns off its DevTools pipe), if it
    /// can't. Never on Linux.
    pub blocked: Option<Block>,
}

/// The known browsers installed on this PC, in the order the page lists them, which one it
/// offers (`None` with none found): the one used last (`remembered`, its id), else the
/// system's default browser, else the first; a blocked one only when every one is blocked.
/// And whether the system's default browser is one the sign-in can't open, while there's one
/// to offer instead and none has been picked or used yet. Read from the registry (Windows)
/// and the disk each time (only read, never written).
pub fn offers(remembered: Option<&str>) -> (Vec<Offer>, Option<usize>, bool) {
    use browsers::Lookup;
    let pc = browsers::ThisPc;
    let found = browsers::found(&pc);
    // The default browser only matters between two or more.
    let default = (found.len() > 1).then(|| pc.https_handler()).flatten();
    let pick = browsers::pick(&found, remembered, default.as_deref());
    let default_unusable =
        remembered.is_none() && !found.is_empty() && browsers::default_elsewhere(&pc, &found);
    let offers = found
        .iter()
        .map(|f| Offer {
            browser: f.browser,
            blocked: f.blocked,
        })
        .collect();
    (offers, pick, default_unusable)
}

/// Deletes the temporary profiles that earlier runs left in `cache` (a crash, a kill), and on
/// Linux in the folders of the Snaps and Flatpaks.
pub fn sweep(cache: &Path) -> usize {
    profile::sweep(cache)
}

/// The waits and limits of a sign-in.
#[derive(Clone, Debug)]
struct Limits {
    /// For the first reply, which comes once the browser has started; none means it doesn't
    /// allow the pipe.
    #[cfg(any(windows, target_os = "macos"))]
    first_reply: Duration,
    /// Until the first reply, how often the cookies are asked for again (`ask`).
    #[cfg(any(windows, target_os = "macos"))]
    resend: Duration,
    /// For the sign-in window.
    timeout: Duration,
    /// The sign-in window exiting sooner than this after the start didn't start; later, the
    /// user closed it.
    early_exit: Duration,
    /// For the browser to exit after `Browser.close`.
    close: Duration,
}

impl Limits {
    fn real() -> Self {
        Self {
            #[cfg(any(windows, target_os = "macos"))]
            first_reply: Duration::from_secs(15),
            #[cfg(any(windows, target_os = "macos"))]
            resend: Duration::from_secs(5),
            timeout: timeout(),
            early_exit: Duration::from_secs(3),
            close: Duration::from_secs(5),
        }
    }
}

/// 15 minutes: the time runs until the user closes the window rather than until the session
/// shows, and a slow 2-step verification shouldn't run into it. A debug build takes
/// `FEATHERPLAY_BROWSER_TIMEOUT_SECS` instead, to try the timeout by hand.
fn timeout() -> Duration {
    let dev = cfg!(debug_assertions)
        .then(|| std::env::var("FEATHERPLAY_BROWSER_TIMEOUT_SECS").ok())
        .flatten()
        .and_then(|s| s.trim().parse().ok());
    Duration::from_secs(dev.unwrap_or(15 * 60))
}

/// What the sign-in watches besides the pipe: the browser's own process.
trait Process {
    fn exited(&self) -> bool;
    fn wait(&self, limit: Duration) -> bool;
    /// Ends it and everything it started.
    fn kill(&self);
    /// Asks it to quit, as closing its window would.
    fn quit(&self);
}

impl Process for browsers::Running {
    fn exited(&self) -> bool {
        browsers::Running::exited(self)
    }
    fn wait(&self, limit: Duration) -> bool {
        browsers::Running::wait(self, limit)
    }
    fn kill(&self) {
        browsers::Running::kill(self)
    }
    fn quit(&self) {
        browsers::Running::quit(self)
    }
}

/// One sign-in in `browser`, with what it reads of the PC given.
fn run_on(
    pc: &impl browsers::Lookup,
    browser: &Browser,
    cache: &Path,
    cancel: &AtomicBool,
) -> Outcome {
    #[cfg(windows)]
    let Some(exe) = browser.find(pc) else {
        log!("browser sign-in: {} not found", browser.name);
        return Outcome::NotFound;
    };
    // The browser would open and never answer: don't start it at all.
    #[cfg(windows)]
    if let Some(why) = browser.blocked(pc) {
        log!(
            "browser sign-in: {}'s RemoteDebuggingAllowed policy is off",
            browser.name
        );
        return Outcome::Unusable(why);
    }
    #[cfg(windows)]
    let profile = profile::create(cache, profile::PREFIX);
    #[cfg(unix)]
    let (exe, profile) = {
        let Some(found) = browser.locate(pc) else {
            log!("browser sign-in: {} not found", browser.name);
            return Outcome::NotFound;
        };
        let (dir, prefix) = profile_place(&found.sandbox, pc, cache);
        (found.exe, profile::create(&dir, prefix))
    };
    let profile = match profile {
        Ok(p) => TempProfile(p),
        Err(e) => return Outcome::DidntStart(format!("temporary profile: {}", e.kind())),
    };
    if let Some(prefs) = browser.preferences
        && let Err(e) = seed(browser, &profile.0, prefs)
    {
        // The browser still works with its own defaults.
        log!("browser sign-in: the profile's preferences: {}", e.kind());
    }
    log!(
        "browser sign-in: temporary profile {}",
        display_name(&profile.0)
    );
    // The browser (its job) is gone when this returns; dropping `profile` deletes the folder.
    launch_and_watch(browser, &exe, &profile.0, cancel)
}

/// Where the profile goes, and its name's prefix: in the app's cache, or for a Snap or a
/// Flatpak, in the folder its sandbox lets it reach, named for featherplay.
#[cfg(unix)]
fn profile_place(
    sandbox: &browsers::Sandbox,
    pc: &impl browsers::Lookup,
    cache: &Path,
) -> (PathBuf, &'static str) {
    match sandbox.profiles(pc) {
        Some(dir) => (dir, profile::SANDBOX_PREFIX),
        None => (cache.to_path_buf(), profile::PREFIX),
    }
}

/// Writes the browser's `preferences` into the new profile: Firefox's `user.js` (plus
/// `proxy.pac` when an `https://` custom proxy is set), a Chromium one's `Default/Preferences`.
#[cfg(unix)]
fn seed(browser: &Browser, profile: &Path, prefs: &str) -> std::io::Result<()> {
    if browser.kind == browsers::Kind::Firefox {
        let proxy = featherplay_proxy::custom();
        return seed_firefox(profile, prefs, proxy.as_ref());
    }
    profile::seed(profile, prefs)
}

#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
const FIREFOX_PAC_FILE: &str = "proxy.pac";

/// Firefox proxy configuration for a temporary sign-in profile: `user.js` entries and, for
/// `https://` proxies (which Firefox's manual proxy prefs cannot speak TLS to), a PAC file.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
struct FirefoxProxyConfig {
    prefs: String,
    pac: Option<(&'static str, String)>,
}

/// Writes Firefox's `user.js` (and `proxy.pac` when an `https://` proxy is active) into
/// `profile`.
#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
fn seed_firefox(
    profile: &Path,
    prefs: &str,
    proxy: Option<&featherplay_proxy::Proxy>,
) -> std::io::Result<()> {
    let mut content = prefs.to_string();
    if let Some(proxy) = proxy
        && let Some(cfg) = firefox_proxy_config(proxy, profile)
    {
        if let Some((file, pac)) = cfg.pac {
            std::fs::write(profile.join(file), pac)?;
        }
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&cfg.prefs);
    }
    std::fs::write(profile.join("user.js"), content)
}

/// Builds Firefox proxy configuration for `proxy` inside `profile`: PAC (`network.proxy.type = 2`)
/// for `https://` proxies so Firefox connects to the proxy over TLS, or manual proxy prefs
/// (`network.proxy.type = 1`) for `http://` and SOCKS proxies. Returns `None` when credentials
/// are present or host/port/path cannot be safely formatted.
#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
fn firefox_proxy_config(
    proxy: &featherplay_proxy::Proxy,
    profile: &Path,
) -> Option<FirefoxProxyConfig> {
    if proxy.has_auth() {
        return None;
    }
    if proxy.scheme() == "https" {
        let pac = firefox_https_pac(proxy)?;
        let url = file_url(&profile.join(FIREFOX_PAC_FILE))?;
        let escaped_url = url.replace('\\', "\\\\").replace('"', "\\\"");
        let prefs = format!(
            "user_pref(\"network.proxy.type\", 2);\n\
             user_pref(\"network.proxy.autoconfig_url\", \"{escaped_url}\");\n"
        );
        return Some(FirefoxProxyConfig {
            prefs,
            pac: Some((FIREFOX_PAC_FILE, pac)),
        });
    }
    let prefs = firefox_proxy_prefs(proxy)?;
    Some(FirefoxProxyConfig { prefs, pac: None })
}

/// Minimal PAC script for an `https://` proxy, returning `"HTTPS <host>:<port>"` (with IPv6
/// literals bracketed) and `"DIRECT"` for loopback hosts.
#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
fn firefox_https_pac(proxy: &featherplay_proxy::Proxy) -> Option<String> {
    if proxy.has_auth() || proxy.scheme() != "https" {
        return None;
    }
    let raw_host = proxy.host()?;
    let port = proxy.port().filter(|&p| p != 0)?;
    let pac_host = format_pac_host(raw_host)?;
    Some(format!(
        "function FindProxyForURL(url, host) {{\n\
         \x20\x20if (host === \"localhost\" || host === \"127.0.0.1\" || host === \"::1\" || host === \"[::1]\") {{\n\
         \x20\x20\x20\x20return \"DIRECT\";\n\
         \x20\x20}}\n\
         \x20\x20return \"HTTPS {pac_host}:{port}\";\n\
         }}\n"
    ))
}

/// Validates and formats a proxy host for a PAC `"HTTPS <host>:<port>"` directive, keeping IPv6
/// literals bracketed and rejecting characters that could break out of the JS string or PAC token.
#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
fn format_pac_host(host: &str) -> Option<String> {
    if host.starts_with('[') && host.ends_with(']') {
        let inner = &host[1..host.len() - 1];
        inner.parse::<std::net::Ipv6Addr>().ok()?;
        return Some(host.to_string());
    }
    if host.contains(':') {
        host.parse::<std::net::Ipv6Addr>().ok()?;
        return Some(format!("[{host}]"));
    }
    if !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Some(host.to_string());
    }
    None
}

/// Encodes an absolute filesystem path as a `file://` URL suitable for
/// `network.proxy.autoconfig_url`.
#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
fn file_url(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes();
        if !bytes.starts_with(b"/") {
            return None;
        }
        Some(encode_file_url_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        if let Ok(url) = reqwest::Url::from_file_path(path) {
            return Some(url.into());
        }
        let s = path.to_str()?;
        if s.starts_with('/') {
            let posix = s.replace('\\', "/");
            return Some(encode_file_url_bytes(posix.as_bytes()));
        }
        None
    }
}

#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
fn encode_file_url_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::from("file://");
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Firefox manual `user.js` preferences for an unauthenticated `http://` or SOCKS proxy; `None`
/// for `https://` (which needs PAC via [`firefox_proxy_config`]), when credentials are present,
/// or when host/port cannot be extracted.
#[cfg_attr(windows, allow(dead_code, reason = "Firefox sign-in is Linux-only"))]
fn firefox_proxy_prefs(proxy: &featherplay_proxy::Proxy) -> Option<String> {
    if proxy.has_auth() {
        return None;
    }
    let host = proxy.host()?.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return None;
    }
    let port = proxy.port().filter(|&p| p != 0)?;
    let escaped = host.replace('\\', "\\\\").replace('"', "\\\"");
    let mut out = String::from("user_pref(\"network.proxy.type\", 1);\n");
    match proxy.scheme() {
        "http" => {
            out.push_str(&format!(
                "user_pref(\"network.proxy.http\", \"{escaped}\");\n\
                 user_pref(\"network.proxy.http_port\", {port});\n\
                 user_pref(\"network.proxy.ssl\", \"{escaped}\");\n\
                 user_pref(\"network.proxy.ssl_port\", {port});\n"
            ));
        }
        "socks4" | "socks4a" | "socks5" | "socks5h" => {
            let version = if proxy.scheme().starts_with("socks4") {
                4
            } else {
                5
            };
            let remote_dns = matches!(proxy.scheme(), "socks4a" | "socks5h");
            out.push_str(&format!(
                "user_pref(\"network.proxy.socks\", \"{escaped}\");\n\
                 user_pref(\"network.proxy.socks_port\", {port});\n\
                 user_pref(\"network.proxy.socks_version\", {version});\n\
                 user_pref(\"network.proxy.socks_remote_dns\", {remote_dns});\n"
            ));
        }
        _ => return None,
    }
    Some(out)
}

/// A Chromium one's `Default/Preferences`.
#[cfg(windows)]
fn seed(_: &Browser, profile: &Path, prefs: &str) -> std::io::Result<()> {
    profile::seed(profile, prefs)
}

/// Deletes the temporary profile when dropped, on every way out (a panic too).
struct TempProfile(PathBuf);

impl Drop for TempProfile {
    fn drop(&mut self) {
        if profile::remove(&self.0, 20, Duration::from_millis(250)) {
            log!("browser sign-in: temporary profile deleted");
        } else {
            log!("browser sign-in: the temporary profile stays; the next start deletes it");
        }
    }
}

fn display_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The sign-in window with no pipe, then, once the user has closed it, the read of its
/// profile: headless over the pipe (Windows), from disk (Linux).
fn launch_and_watch(browser: &Browser, exe: &Path, profile: &Path, cancel: &AtomicBool) -> Outcome {
    let limits = Limits::real();
    let url = session::SIGN_IN_URL;
    let ended = match sign_in_window(browser, exe, profile, url, cancel, &limits) {
        Ok(ended) => ended,
        Err(outcome) => return outcome,
    };
    #[cfg(windows)]
    let read = read_profile(browser, exe, profile, cancel, &limits);
    #[cfg(target_os = "linux")]
    let read = read_from_disk(browser, profile);
    // macOS: a Chromium browser's cookies are encrypted under a key in the login keychain
    // that only the browser may read, so it hands them over itself, headless, as on Windows;
    // Firefox's are read from disk.
    #[cfg(target_os = "macos")]
    let read = match browser.kind {
        browsers::Kind::Chromium => read_profile(browser, exe, profile, cancel, &limits),
        browsers::Kind::Firefox => read_from_disk(browser, profile),
    };
    match read {
        Ok(cookies) => session_or(&cookies, wall_now(), ended),
        Err(outcome) => outcome,
    }
}

/// The cookies the closed browser kept in its profile, from its cookie database.
#[cfg(unix)]
fn read_from_disk(browser: &Browser, profile: &Path) -> Result<Vec<Cookie>, Outcome> {
    use browsers::cookies::{self, Unreadable};
    cookies::read(profile, browser.kind).map_err(|e| match e {
        #[cfg(target_os = "linux")]
        Unreadable::Keyring => {
            log!(
                "browser sign-in: {} kept its cookies under the keyring's key \
                 (--password-store=basic didn't take); the keyring isn't asked",
                browser.name
            );
            Outcome::Blocked
        }
        // Never: a Chromium profile is read through the browser (`read_profile`).
        #[cfg(target_os = "macos")]
        Unreadable::Keyring => {
            log!(
                "browser sign-in: {}'s cookies can't be read from disk",
                browser.name
            );
            Outcome::Blocked
        }
        Unreadable::Store(e) => {
            log!("browser sign-in: reading the profile's cookies failed: {e}");
            Outcome::Lost(e)
        }
    })
}

/// How the sign-in window went away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// The user closed it.
    Closed,
    /// featherplay closed it at the time limit.
    TimeLimit,
}

/// The sign-in window: the temporary profile, its own switches, the page. No pipe, and
/// nothing that marks the browser as automated or hides that mark.
fn window_args(b: &Browser, profile: &Path, url: &str) -> Vec<OsString> {
    window_args_with_proxy(
        b,
        profile,
        url,
        featherplay_proxy::custom_browser_arg().as_deref(),
    )
}

fn window_args_with_proxy(
    b: &Browser,
    profile: &Path,
    url: &str,
    proxy: Option<&str>,
) -> Vec<OsString> {
    #[cfg(unix)]
    let (mut out, is_chromium) = match b.kind {
        browsers::Kind::Chromium => (vec![user_data_dir(profile)], true),
        browsers::Kind::Firefox => (vec!["--profile".into(), profile.into()], false),
    };
    #[cfg(windows)]
    let (mut out, is_chromium) = (vec![user_data_dir(profile)], true);
    out.extend(b.switches.iter().map(OsString::from));
    if is_chromium && let Some(p) = proxy {
        out.push(format!("--proxy-server={p}").into());
    }
    out.push(url.into());
    out
}

/// The read of that profile: the profile, the pipe, headless, its own switches, a blank
/// page.
#[cfg(any(windows, target_os = "macos"))]
fn read_args(b: &Browser, profile: &Path) -> Vec<OsString> {
    let mut out = vec![
        user_data_dir(profile),
        "--remote-debugging-pipe".into(),
        browsers::HEADLESS.into(),
    ];
    out.extend(b.switches.iter().map(OsString::from));
    out.push("about:blank".into());
    out
}

fn user_data_dir(profile: &Path) -> OsString {
    let mut dir = OsString::from("--user-data-dir=");
    dir.push(profile);
    dir
}

/// Starts `browser` plainly on `url` and waits for it to go (`wait_closed`): how it went, or
/// the outcome when the sign-in ends here.
fn sign_in_window(
    browser: &Browser,
    exe: &Path,
    profile: &Path,
    url: &str,
    cancel: &AtomicBool,
    limits: &Limits,
) -> Result<Ended, Outcome> {
    #[cfg(windows)]
    let process = browsers::launch_plain(exe, &window_args(browser, profile, url));
    #[cfg(unix)]
    let process = {
        let lock = browsers::ProfileLock::new(profile, browser.kind);
        browsers::launch_plain(exe, &window_args(browser, profile, url), Some(lock))
    };
    let process = process.map_err(|e| {
        log!("browser sign-in: {} didn't start: {e}", browser.name);
        Outcome::DidntStart(e.to_string())
    })?;
    log!(
        "browser sign-in: {} started (pid {}), no pipe",
        browser.name,
        process.pid
    );
    let closed = wait_closed(&process, cancel, limits);
    // Ending its job (Linux: its group) ends any helper that's left, before the read starts on
    // the profile.
    drop(process);
    closed
}

/// Waits for the browser's process to exit (on Linux, and to let go of its profile): the user
/// closed it. At `limits.timeout` it's asked to quit, as closing it would, so it writes its
/// cookies, and ended if it hasn't within `limits.close`; either way its profile is read next. Ended on Cancel; one that exits within
/// `limits.early_exit` didn't start.
fn wait_closed(
    process: &impl Process,
    cancel: &AtomicBool,
    limits: &Limits,
) -> Result<Ended, Outcome> {
    let started = Instant::now();
    loop {
        match check(process, cancel) {
            Ok(()) if started.elapsed() >= limits.timeout => {
                log!(
                    "browser sign-in: still open after {} s; closing it",
                    limits.timeout.as_secs()
                );
                process.quit();
                if !process.wait(limits.close) {
                    log!("browser sign-in: the browser didn't quit; ending it");
                    process.kill();
                }
                return Ok(Ended::TimeLimit);
            }
            Ok(()) => std::thread::sleep(SLICE),
            Err(Stop::Cancelled) => {
                log!("browser sign-in: cancelled");
                process.kill();
                return Err(Outcome::Cancelled);
            }
            Err(_) if started.elapsed() < limits.early_exit => {
                log!("browser sign-in: the browser exited at once");
                return Err(Outcome::DidntStart("the browser exited at once".into()));
            }
            Err(_) => {
                log!("browser sign-in: the browser was closed; reading its profile");
                return Ok(Ended::Closed);
            }
        }
    }
}

/// Starts `browser` headless on the closed sign-in window's profile and reads its cookies
/// (`read_and_close`).
#[cfg(any(windows, target_os = "macos"))]
fn read_profile(
    browser: &Browser,
    exe: &Path,
    profile: &Path,
    cancel: &AtomicBool,
    limits: &Limits,
) -> Result<Vec<Cookie>, Outcome> {
    let (process, pipes) = browsers::launch(exe, &read_args(browser, profile)).map_err(|e| {
        log!(
            "browser sign-in: {} didn't start headless: {e}",
            browser.name
        );
        Outcome::DidntStart(e.to_string())
    })?;
    log!(
        "browser sign-in: {} started headless to read the profile (pid {})",
        browser.name,
        process.pid
    );
    let replies = match cdp::read_replies(pipes.from_browser) {
        Ok(rx) => rx,
        Err(e) => {
            process.kill();
            return Err(Outcome::DidntStart(format!("pipe reader: {e}")));
        }
    };
    let mut client = Client::new(pipes.to_browser);
    let read = read_and_close(&process, &mut client, &replies, cancel, limits);
    drop(client);
    drop(process);
    read
}

/// The headless browser's two commands: `Storage.getCookies` (sent again every
/// `limits.resend` until the first answer), then `Browser.close`; ended if it doesn't exit
/// within `limits.close`, or when the read failed.
#[cfg(any(windows, target_os = "macos"))]
fn read_and_close<W: Write>(
    process: &impl Process,
    client: &mut Client<W>,
    replies: &Receiver<Reply>,
    cancel: &AtomicBool,
    limits: &Limits,
) -> Result<Vec<Cookie>, Outcome> {
    let resend = Some(limits.resend);
    let read = match ask(client, replies, process, cancel, limits.first_reply, resend) {
        Ok(result) => result.and_then(cdp::cookies).map_err(|e| {
            log!("browser sign-in: reading the cookies failed: {e}");
            Outcome::Lost(e)
        }),
        Err(Stop::Cancelled) => {
            log!("browser sign-in: cancelled");
            Err(Outcome::Cancelled)
        }
        Err(Stop::NoReply) => {
            log!("browser sign-in: no answer on the pipe; a policy may block it");
            Err(Outcome::Blocked)
        }
        Err(Stop::Exited | Stop::PipeClosed) => {
            log!("browser sign-in: the headless browser exited before it answered");
            Err(Outcome::DidntStart(
                "the browser exited before it answered".into(),
            ))
        }
    };
    if read.is_ok() && client.send(Method::CloseBrowser).is_ok() && process.wait(limits.close) {
        log!("browser sign-in: the browser closed");
    } else {
        process.kill();
    }
    read
}

/// The sign-in, from the cookies the closed browser kept: the header with its session, else
/// `Closed` (it was closed before the sign-in finished) or, at the time limit, `TimedOut`.
/// `wall` is the clock cookies expire by.
fn session_or(cookies: &[Cookie], wall: f64, ended: Ended) -> Outcome {
    let music = session::music_cookies(cookies, wall);
    if session::signed_in(&music) {
        log!("browser sign-in: signed in, {} cookies", music.len());
        Outcome::SignedIn(session::header(&music))
    } else {
        log!("browser sign-in: no session in the profile");
        match ended {
            Ended::Closed => Outcome::Closed,
            Ended::TimeLimit => Outcome::TimedOut,
        }
    }
}

fn wall_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Why waiting stopped.
enum Stop {
    Cancelled,
    /// The browser's process exited.
    Exited,
    /// The pipe closed or broke.
    #[cfg(any(windows, target_os = "macos"))]
    PipeClosed,
    /// No reply in time.
    #[cfg(any(windows, target_os = "macos"))]
    NoReply,
}

/// How often waits look at Cancel and the browser's process.
const SLICE: Duration = Duration::from_millis(100);

/// Sends `Storage.getCookies` and waits for its reply, at most `within`. With `resend`, sends
/// it again each time that long passes without a reply, in case a browser that isn't up yet
/// lost it (it's only read, so asking twice changes nothing): a reply to any of this wait's
/// commands counts, and one to an earlier wait's is skipped.
#[cfg(any(windows, target_os = "macos"))]
fn ask<W: Write>(
    client: &mut Client<W>,
    replies: &Receiver<Reply>,
    process: &impl Process,
    cancel: &AtomicBool,
    within: Duration,
    resend: Option<Duration>,
) -> Result<Result<serde_json::Value, String>, Stop> {
    let mut send = || {
        client
            .send(Method::GetCookies)
            .map_err(|_| Stop::PipeClosed)
    };
    let first = send()?;
    let deadline = Instant::now() + within;
    let mut again = Instant::now() + resend.unwrap_or_default();
    loop {
        check(process, cancel)?;
        let now = Instant::now();
        if now >= deadline {
            return Err(Stop::NoReply);
        }
        if let Some(every) = resend
            && now >= again
        {
            let id = send()?;
            log!("browser sign-in: no answer yet; asked again (#{id})");
            again = now + every;
        }
        match replies.recv_timeout(deadline.saturating_duration_since(now).min(SLICE)) {
            Ok(r) if r.id >= first => return Ok(r.result),
            // A late reply to an earlier wait's command.
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(Stop::PipeClosed),
        }
    }
}

fn check(process: &impl Process, cancel: &AtomicBool) -> Result<(), Stop> {
    if cancel.load(Ordering::Relaxed) {
        Err(Stop::Cancelled)
    } else if process.exited() {
        Err(Stop::Exited)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod firefox_proxy_tests {
    use super::*;

    fn custom_proxy(s: &str) -> featherplay_proxy::Proxy {
        featherplay_proxy::validate_custom(s)
            .unwrap_or_else(|e| panic!("valid proxy {s:?}: {e}"))
            .unwrap_or_else(|| panic!("non-blank proxy {s:?}"))
    }

    #[test]
    fn https_proxy_uses_pac_for_ipv4_hostname_and_ipv6() {
        let profile = Path::new("/tmp/signin-123-abc");
        let cases = [
            ("https://127.0.0.1:8443", "HTTPS 127.0.0.1:8443"),
            ("https://proxy.example:8443", "HTTPS proxy.example:8443"),
            ("https://proxy.example", "HTTPS proxy.example:443"),
            ("https://[::1]:8443", "HTTPS [::1]:8443"),
            ("https://[2001:db8::1]:443", "HTTPS [2001:db8::1]:443"),
        ];
        for (input, expected_directive) in cases {
            let proxy = custom_proxy(input);
            // Manual prefs must not be used for https:// proxies (they speak plaintext HTTP).
            assert_eq!(firefox_proxy_prefs(&proxy), None, "{input}");

            let cfg = firefox_proxy_config(&proxy, profile).expect(input);
            assert!(
                cfg.prefs.contains("user_pref(\"network.proxy.type\", 2);"),
                "{input}: {}",
                cfg.prefs
            );
            assert!(
                cfg.prefs.contains(
                    "user_pref(\"network.proxy.autoconfig_url\", \"file:///tmp/signin-123-abc/proxy.pac\");"
                ),
                "{input}: {}",
                cfg.prefs
            );
            let (file, pac) = cfg.pac.expect("PAC file");
            assert_eq!(file, FIREFOX_PAC_FILE);
            assert!(
                pac.contains(&format!("return \"{expected_directive}\";")),
                "{input}: {pac}"
            );
            assert!(pac.contains("return \"DIRECT\";"), "{input}: {pac}");
        }
    }

    #[test]
    fn https_proxy_percent_encodes_spaces_and_special_chars_in_profile_path() {
        let proxy = custom_proxy("https://proxy.example:8443");
        let profile = Path::new("/home/ada/my profile #1/signin?a%b/q\"");
        let cfg = firefox_proxy_config(&proxy, profile).expect("https config");
        assert!(
            cfg.prefs.contains(
                "user_pref(\"network.proxy.autoconfig_url\", \
                 \"file:///home/ada/my%20profile%20%231/signin%3Fa%25b/q%22/proxy.pac\");"
            ),
            "{}",
            cfg.prefs
        );
        // Backslashes, quotes, and control bytes are percent-encoded so they cannot break out
        // of the JS string in user.js.
        assert_eq!(
            encode_file_url_bytes(b"/tmp/a\"b\\c\nd/proxy.pac"),
            "file:///tmp/a%22b%5Cc%0Ad/proxy.pac"
        );
        // Relative paths cannot produce a valid file:// URL.
        assert_eq!(
            firefox_proxy_config(&proxy, Path::new("relative/signin")),
            None
        );
    }

    #[test]
    fn https_proxy_with_auth_is_skipped() {
        let auth = custom_proxy("https://user:secret@proxy.example:8443");
        let profile = Path::new("/tmp/signin-auth");
        assert_eq!(firefox_proxy_config(&auth, profile), None);
        assert_eq!(firefox_https_pac(&auth), None);
    }

    #[test]
    fn http_and_socks_keep_manual_prefs_without_pac() {
        let profile = Path::new("/tmp/signin-manual");

        let http = custom_proxy("http://127.0.0.1:8080");
        let cfg = firefox_proxy_config(&http, profile).expect("http config");
        assert_eq!(cfg.pac, None);
        assert!(cfg.prefs.contains("user_pref(\"network.proxy.type\", 1);"));
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.http\", \"127.0.0.1\");")
        );
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.http_port\", 8080);")
        );
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.ssl\", \"127.0.0.1\");")
        );
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.ssl_port\", 8080);")
        );

        let socks4 = custom_proxy("socks4://127.0.0.1:1080");
        let cfg = firefox_proxy_config(&socks4, profile).expect("socks4 config");
        assert_eq!(cfg.pac, None);
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.socks_version\", 4);")
        );
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.socks_remote_dns\", false);")
        );

        let socks4a = custom_proxy("socks4a://proxy.example:1080");
        let cfg = firefox_proxy_config(&socks4a, profile).expect("socks4a config");
        assert_eq!(cfg.pac, None);
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.socks_version\", 4);")
        );
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.socks_remote_dns\", true);")
        );

        let socks5 = custom_proxy("socks5://[::1]:1080");
        let cfg = firefox_proxy_config(&socks5, profile).expect("socks5 config");
        assert_eq!(cfg.pac, None);
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.socks\", \"::1\");")
        );
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.socks_version\", 5);")
        );
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.socks_remote_dns\", false);")
        );

        let socks5h = custom_proxy("socks5h://proxy.example:1080");
        let cfg = firefox_proxy_config(&socks5h, profile).expect("socks5h config");
        assert_eq!(cfg.pac, None);
        assert!(
            cfg.prefs
                .contains("user_pref(\"network.proxy.socks_remote_dns\", true);")
        );
    }

    #[test]
    fn seed_firefox_writes_pac_and_user_js_on_disk() {
        let Some(dir) = crate::testing::scratch("firefox-https-pac") else {
            return;
        };
        let profile = dir.join("profile with space");
        std::fs::create_dir_all(&profile).unwrap();

        let https = custom_proxy("https://[2001:db8::1]:8443");
        seed_firefox(&profile, "user_pref(\"base\", true);", Some(&https)).unwrap();

        let user_js = std::fs::read_to_string(profile.join("user.js")).unwrap();
        let pac = std::fs::read_to_string(profile.join(FIREFOX_PAC_FILE)).unwrap();
        assert!(user_js.starts_with("user_pref(\"base\", true);\n"));
        assert!(user_js.contains("user_pref(\"network.proxy.type\", 2);"));
        assert!(user_js.contains("user_pref(\"network.proxy.autoconfig_url\", \"file://"));
        assert!(user_js.contains("profile%20with%20space/proxy.pac"));
        assert!(pac.contains("return \"HTTPS [2001:db8::1]:8443\";"));

        // Non-HTTPS proxy writes only user.js and no proxy.pac.
        let http_profile = dir.join("http-profile");
        std::fs::create_dir_all(&http_profile).unwrap();
        let http = custom_proxy("http://127.0.0.1:8080");
        seed_firefox(&http_profile, "", Some(&http)).unwrap();
        assert!(!http_profile.join(FIREFOX_PAC_FILE).exists());
        let http_user_js = std::fs::read_to_string(http_profile.join("user.js")).unwrap();
        assert!(http_user_js.contains("user_pref(\"network.proxy.type\", 1);"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_pac_host_validates_and_brackets_ipv6() {
        assert_eq!(
            format_pac_host("proxy.example"),
            Some("proxy.example".into())
        );
        assert_eq!(format_pac_host("127.0.0.1"), Some("127.0.0.1".into()));
        assert_eq!(format_pac_host("[::1]"), Some("[::1]".into()));
        assert_eq!(format_pac_host("::1"), Some("[::1]".into()));
        assert_eq!(format_pac_host("bad;host"), None);
        assert_eq!(format_pac_host("bad\"host"), None);
        assert_eq!(format_pac_host("[not-ipv6]"), None);
        assert_eq!(format_pac_host(""), None);
    }
}
