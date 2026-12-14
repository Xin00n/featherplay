//! The proxy featherplay's requests go through.
//!
//! A proxy variable in the environment (`HTTPS_PROXY`, `ALL_PROXY`) decides alone, read as
//! reqwest's own clients read it. Without one, Windows' settings decide, in the order Windows
//! follows them: "Automatically detect settings", then the setup script, then the proxy set
//! by hand with its exceptions.
//!
//! Detection is on by default and can take seconds to find nothing, so neither it nor the
//! script is ever waited for. A client starts as reqwest's own would (direct, or through the
//! manual proxy), the answer is looked up in the background (`lookups`), and requests take it
//! once it's there.
//!
//! `dns` tells whether this network's DNS sends YouTube's hosts somewhere that isn't Google,
//! and `doh` looks them up over DNS over HTTPS instead when the user asks.
#![cfg_attr(
    test,
    allow(
        clippy::print_stderr,
        clippy::print_stdout,
        reason = "tests report measurements"
    )
)]

pub mod dns;
pub mod doh;
mod lookups;
mod roots;
mod winhttp;

use std::fmt;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use hyper_util::client::proxy::matcher::{Intercept, Matcher};
use reqwest::Url;

use lookups::{Lookups, Sources, Status};
pub use roots::offline;

/// YouTube Music's address. yt-dlp's `--proxy` and the proxy named in the log and in Copy
/// diagnostics are the ones for this host.
pub const YOUTUBE: &str = "https://music.youtube.com/";

const SUPPORTED_SCHEMES: [&str; 6] = ["http", "https", "socks4", "socks4a", "socks5", "socks5h"];

fn default_socks_port(scheme: &str) -> Option<u16> {
    matches!(scheme, "socks4" | "socks4a" | "socks5" | "socks5h").then_some(1080)
}

/// Validates a normalized host from `Url::host_str()` (bracketed IPv6, IPv4, or Punycode/DNS
/// hostname) so characters like `;`, `,`, `=`, or quotes cannot slip into `--proxy-server`.
fn is_valid_host(host: &str) -> bool {
    if host.starts_with('[') && host.ends_with(']') {
        return host[1..host.len() - 1]
            .parse::<std::net::Ipv6Addr>()
            .is_ok();
    }
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// Whether a schemeless authority (`[user:pass@]host:port[/]`) explicitly ends with `:port`.
/// Needed because `Url::parse("http://host:80")` normalizes the default port `80` to `None`.
fn has_explicit_port(authority: &str) -> bool {
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, right)| right);
    let port = if let Some((_, after_bracket)) = host_port.rsplit_once(']') {
        after_bracket.strip_prefix(':')
    } else {
        host_port.rsplit_once(':').map(|(_, port)| port)
    };
    port.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// A proxy's address. Never its user name or password: those stay inside this crate or with
/// reqwest's own matcher, and `secret` only says there are some.
#[derive(Clone, PartialEq, Eq)]
pub struct Proxy {
    url: Url,
    secret: bool,
}

/// A validated user-configured proxy. `public` has credentials stripped; `raw` keeps them
/// only for building reqwest clients and child-process environment variables.
#[derive(Clone, PartialEq, Eq)]
struct CustomProxy {
    public: Proxy,
    raw: Url,
}

impl fmt::Debug for CustomProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CustomProxy({})", self.public)
    }
}

impl Proxy {
    /// `host:port` (HTTP, as Windows writes a proxy) or an `http://`, `https://`, `socks4://`,
    /// `socks4a://`, `socks5://`, or `socks5h://` URL as a proxy. `None` for anything else,
    /// and for an address with a user name or password. A bare `host`, as Windows and proxy
    /// scripts give one, is port 80; only a typed-in setting has to name its port.
    pub fn parse(value: &str) -> Option<Proxy> {
        let value = value.trim();
        let custom = if value.contains("://") || has_explicit_port(value) {
            parse_custom(value)
        } else {
            parse_custom(&format!("http://{value}"))
        };
        let custom = custom.ok()??;
        (!custom.public.secret).then_some(custom.public)
    }

    /// The proxy reqwest's matcher picked, without its credentials.
    fn of(intercept: &Intercept) -> Option<Proxy> {
        Some(Proxy {
            url: Url::parse(&intercept.uri().to_string()).ok()?,
            secret: intercept.basic_auth().is_some() || intercept.raw_auth().is_some(),
        })
    }

    /// The proxy's scheme (`http`, `https`, `socks4`, `socks4a`, `socks5`, `socks5h`).
    pub fn scheme(&self) -> &str {
        self.url.scheme()
    }

    /// The proxy's host (IPv6 addresses include brackets as `Url::host_str` formats them).
    pub fn host(&self) -> Option<&str> {
        self.url.host_str()
    }

    /// The proxy's port, falling back to the scheme's default (80, 443, or 1080).
    pub fn port(&self) -> Option<u16> {
        self.url
            .port_or_known_default()
            .or_else(|| default_socks_port(self.url.scheme()))
    }

    /// Whether credentials are present on this proxy.
    pub fn has_auth(&self) -> bool {
        self.secret
    }

    /// The URL for yt-dlp's `--proxy`, unless the proxy takes a user name or password: a
    /// command line is visible to other programs, so credentials are never passed there.
    pub fn argument(&self) -> Option<&str> {
        (!self.secret).then(|| self.url.as_str())
    }

    /// The `--proxy-server=` value for Chromium and WebView2, or `None` when credentials are
    /// present. Maps `socks5h` -> `socks5` and `socks4a` -> `socks4`.
    pub fn browser_arg(&self) -> Option<String> {
        if self.secret {
            return None;
        }
        let scheme = match self.url.scheme() {
            "socks5h" => "socks5",
            "socks4a" => "socks4",
            other => other,
        };
        let host = self.host()?;
        let port = self.port()?;
        Some(format!("{scheme}://{host}:{port}"))
    }
}

/// Parses a user-entered proxy setting: blank returns `Ok(None)`, a valid proxy returns
/// `Ok(Some(_))`, and anything malformed returns an error message.
fn parse_custom(value: &str) -> Result<Option<CustomProxy>, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err("Proxy address cannot contain spaces or control characters.".into());
    }
    let (scheme, rest, had_scheme) = match trimmed.split_once("://") {
        Some((raw_scheme, rest)) => {
            let scheme = raw_scheme.to_ascii_lowercase();
            if !SUPPORTED_SCHEMES.contains(&scheme.as_str()) {
                return Err(
                    "Use http://, https://, socks4://, socks4a://, socks5://, or socks5h://."
                        .into(),
                );
            }
            (scheme, rest, true)
        }
        None => ("http".to_string(), trimmed, false),
    };
    if rest.is_empty() {
        return Err("Enter a proxy host and port, e.g. socks5://127.0.0.1:1080.".into());
    }
    // Validate the authority strictly with `http://` (a special scheme in `url`), so SOCKS
    // URLs reject opaque-host garbage like spaces, semicolons, or malformed domains.
    let http_check = Url::parse(&format!("http://{rest}")).map_err(|_| {
        "Enter a valid proxy address, e.g. http://127.0.0.1:8080 or socks5://127.0.0.1:1080."
            .to_string()
    })?;
    if http_check.cannot_be_a_base()
        || !matches!(http_check.path(), "" | "/")
        || http_check.query().is_some()
        || http_check.fragment().is_some()
    {
        return Err("Proxy address cannot include a path, query, or fragment.".into());
    }
    let Some(host) = http_check.host_str().filter(|h| !h.is_empty()) else {
        return Err("Proxy address must include a host.".into());
    };
    if host.starts_with('-') || !is_valid_host(host) {
        return Err("Proxy host contains invalid characters.".into());
    }
    if http_check.port() == Some(0) {
        return Err("Proxy port must be between 1 and 65535.".into());
    }
    if !had_scheme && http_check.port().is_none() && !has_explicit_port(rest) {
        return Err(
            "Include a port or scheme, e.g. 127.0.0.1:8080 or socks5://127.0.0.1:1080.".into(),
        );
    }

    let secret = !http_check.username().is_empty() || http_check.password().is_some();
    let is_socks = default_socks_port(&scheme).is_some();
    let rest_no_slash = rest.strip_suffix('/').unwrap_or(rest);
    let mut raw = if is_socks {
        let mut u = Url::parse(&format!("{scheme}://{rest_no_slash}")).map_err(|_| {
            "Enter a valid proxy address, e.g. socks5://127.0.0.1:1080.".to_string()
        })?;
        if u.port().is_none() {
            let _ = u.set_port(Some(1080));
        }
        u
    } else {
        let mut u = http_check.clone();
        u.set_scheme(&scheme)
            .map_err(|_| "Invalid proxy scheme.".to_string())?;
        u
    };
    if !is_socks {
        raw.set_path("/");
    }

    let public_url = if is_socks {
        let port = raw.port().unwrap_or(1080);
        Url::parse(&format!("{scheme}://{host}:{port}"))
            .map_err(|_| "Invalid proxy address.".to_string())?
    } else {
        let mut u = raw.clone();
        u.set_username("")
            .map_err(|_| "Invalid proxy address.".to_string())?;
        u.set_password(None)
            .map_err(|_| "Invalid proxy address.".to_string())?;
        u
    };
    debug_assert!(public_url.username().is_empty() && public_url.password().is_none());

    Ok(Some(CustomProxy {
        public: Proxy {
            url: public_url,
            secret,
        },
        raw,
    }))
}

/// `scheme://host:port`.
impl fmt::Display for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let u = &self.url;
        write!(f, "{}://{}", u.scheme(), u.host_str().unwrap_or_default())?;
        match self.port() {
            Some(port) => write!(f, ":{port}"),
            None => Ok(()),
        }
    }
}

impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Proxy({self})")
    }
}

/// Which setting a proxy that isn't looked up came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Environment,
    Manual,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Origin::Environment => "environment",
            Origin::Manual => "Windows, manual",
        })
    }
}

/// The app's lookups, through WinHTTP. Nothing runs until a request asks.
static LOOKUPS: LazyLock<Arc<Lookups>> = LazyLock::new(|| Lookups::new(winhttp::WinHttp));

/// User-configured custom proxy override (Settings → Playback → Proxy).
static CUSTOM: RwLock<Option<CustomProxy>> = RwLock::new(None);

fn custom_proxy() -> Option<CustomProxy> {
    CUSTOM
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Percent-encoded proxy credentials (`user:pass`, `user`, or `:pass`), kept in the OS
/// credential store. Neither `Debug` nor `Display` ever prints the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct ProxyAuth(String);

impl ProxyAuth {
    /// Encodes raw (unencoded) username and password fields as a percent-encoded URL
    /// userinfo string. Returns `None` when both are empty.
    pub fn from_raw_pair(username: &str, password: &str) -> Option<Self> {
        if username.is_empty() && password.is_empty() {
            return None;
        }
        let mut url = Url::parse("http://placeholder").ok()?;
        url.set_username(username).ok()?;
        if !password.is_empty() {
            url.set_password(Some(password)).ok()?;
        }
        let encoded = extract_userinfo(&url);
        (!encoded.is_empty()).then_some(Self(encoded))
    }

    /// Wraps an already percent-encoded userinfo string (from [`split_credentials`] or the
    /// credential store). Returns `None` if empty.
    pub fn from_stored(encoded: String) -> Option<Self> {
        (!encoded.is_empty()).then_some(Self(encoded))
    }

    /// The percent-encoded userinfo (`user:pass`, `user`, or `:pass`) for credential storage
    /// or [`combine_credentials`].
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The percent-decoded username (never the password), for display in Settings.
    pub fn username(&self) -> String {
        credentials_username(&self.0)
    }
}

impl fmt::Debug for ProxyAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProxyAuth(..)")
    }
}

fn extract_userinfo(url: &Url) -> String {
    let user = url.username();
    match url.password() {
        Some(pass) => format!("{user}:{pass}"),
        None => user.to_string(),
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The percent-decoded username portion of a percent-encoded `user:pass` (or `user`)
/// credential string. Never returns the password.
pub fn credentials_username(auth: &str) -> String {
    let user = auth.split_once(':').map_or(auth, |(u, _)| u);
    percent_decode(user)
}

/// Validates a custom proxy setting without modifying active state.
/// Blank returns `Ok(None)`; a valid proxy returns `Ok(Some(redacted))`.
pub fn validate_custom(value: &str) -> Result<Option<Proxy>, String> {
    Ok(parse_custom(value)?.map(|c| c.public))
}

/// Validates a custom proxy setting and separates any embedded `user:pass@` credentials.
///
/// Blank returns `Ok(None)`. A valid proxy returns `Ok(Some((clean_url, auth)))`, where
/// `clean_url` is credential-free (`scheme://host:port`) and `auth` is the exact
/// percent-encoded userinfo (`user:pass`, `user`, or `:pass`) when credentials were present.
pub fn split_credentials(raw: &str) -> Result<Option<(String, Option<String>)>, String> {
    let Some(custom) = parse_custom(raw)? else {
        return Ok(None);
    };
    let clean = custom.public.to_string();
    let auth = custom.public.secret.then(|| extract_userinfo(&custom.raw));
    Ok(Some((clean, auth)))
}

/// Reattaches percent-encoded `auth` (`user:pass`) to a credential-free proxy address for
/// [`set_custom`]. Blank `clean_url` returns `Ok(String::new())`.
pub fn combine_credentials(clean_url: &str, auth: Option<&str>) -> Result<String, String> {
    let Some(custom) = parse_custom(clean_url)? else {
        return Ok(String::new());
    };
    let base = custom.public.to_string();
    let Some(auth) = auth.filter(|a| !a.is_empty()) else {
        return Ok(base);
    };
    if auth
        .bytes()
        .any(|b| matches!(b, b'@' | b'/' | b'\\' | b'?' | b'#' | 0x00..=0x20 | 0x7F))
    {
        return Err("Invalid proxy credentials.".into());
    }
    let Some((scheme, host_port)) = base.split_once("://") else {
        return Err("Invalid proxy address.".into());
    };
    let combined = format!("{scheme}://{auth}@{host_port}");
    let verified = parse_custom(&combined)?;
    if verified
        .as_ref()
        .is_none_or(|c| c.public.to_string() != base)
    {
        return Err("Invalid proxy credentials.".into());
    }
    Ok(combined)
}

/// Formats a credential-free proxy URL with a masked credential indicator
/// (`scheme://••••@host:port`) when `has_auth` is true.
pub fn mask_url(clean_url: &str, has_auth: bool) -> String {
    if clean_url.is_empty() || !has_auth {
        return clean_url.to_string();
    }
    match clean_url.split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://••••@{rest}"),
        None => clean_url.to_string(),
    }
}

/// Whether two custom proxy strings resolve to the same host (ignoring scheme, port and
/// credentials). Returns `false` if either string is blank or invalid.
pub fn same_host(a: &str, b: &str) -> bool {
    let Ok(Some(pa)) = parse_custom(a) else {
        return false;
    };
    let Ok(Some(pb)) = parse_custom(b) else {
        return false;
    };
    pa.public.host().is_some() && pa.public.host() == pb.public.host()
}

/// Clears the active custom proxy override (restoring environment / system proxy / PAC).
pub fn clear_custom() {
    let _ = set_custom("");
}

/// Applies a credential-free custom proxy URL while preserving any credentials already
/// active on the same host (e.g. when only the port or scheme changed). Never exposes the
/// stored password to callers.
pub fn set_custom_preserving_auth(clean_url: &str) -> Result<Option<Proxy>, String> {
    let existing = custom_proxy();
    let auth = existing.as_ref().and_then(|cur| {
        let parsed = parse_custom(clean_url).ok()??;
        (cur.public.secret && cur.public.host() == parsed.public.host())
            .then(|| extract_userinfo(&cur.raw))
    });
    let combined = combine_credentials(clean_url, auth.as_deref())?;
    set_custom(&combined)
}

/// Sets or clears the active custom proxy override.
///
/// Blank clears the override (restoring environment / system proxy / PAC fallback).
/// A non-empty invalid value returns `Err` without mutating active state.
/// When the active proxy changes, bumps the route counter so every [`Fresh`] client
/// rebuilds on its next use.
pub fn set_custom(value: &str) -> Result<Option<Proxy>, String> {
    let next = parse_custom(value)?;
    let public = next.as_ref().map(|c| c.public.clone());
    let changed = {
        let mut guard = CUSTOM.write().unwrap_or_else(PoisonError::into_inner);
        if *guard == next {
            false
        } else {
            *guard = next;
            true
        }
    };
    if changed {
        doh::bump_route();
        match &public {
            Some(proxy) => log::info!("proxy: {}", describe_custom(proxy)),
            None => log::info!("proxy: custom proxy cleared"),
        }
    }
    Ok(public)
}

/// The active custom proxy (redacted), if one is set.
pub fn custom() -> Option<Proxy> {
    custom_proxy().map(|c| c.public)
}

/// The percent-decoded username of the active custom proxy, if it has credentials.
/// Never returns the password.
pub fn custom_username() -> Option<String> {
    let custom = custom_proxy()?;
    custom
        .public
        .secret
        .then(|| percent_decode(custom.raw.username()))
}

/// The Chromium / WebView2 `--proxy-server=` argument for the active custom proxy,
/// or `None` when none is set or when it carries credentials.
pub fn custom_browser_arg() -> Option<String> {
    custom_proxy().and_then(|c| c.public.browser_arg())
}

/// The proxy variables a child reads, both cases: Python on Linux prefers the lowercase ones,
/// so a user's own `https_proxy` would otherwise win. Windows' names ignore case, so there
/// each pair is one variable set twice to the same value.
const PROXY_ENV: [&str; 6] = [
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "https_proxy",
    "http_proxy",
    "all_proxy",
];

/// Passes an authenticated custom proxy to a child process via the `HTTPS_PROXY`/`HTTP_PROXY`/
/// `ALL_PROXY` environment variables (and their lowercase names) so credentials never appear
/// on the child's command line. Does nothing when no custom proxy is set or when the custom
/// proxy has no credentials.
pub fn apply_custom_env(cmd: &mut std::process::Command) {
    if let Some(custom) = custom_proxy()
        && custom.public.secret
    {
        let raw = custom.raw.as_str();
        for name in PROXY_ENV {
            cmd.env(name, raw);
        }
    }
}

/// How many times the active network route changed this session (DoH or custom proxy).
pub fn route() -> u64 {
    doh::route()
}

/// Cached system proxy matcher, keyed by `doh::route()` so route changes (custom proxy
/// updates, DoH switches) invalidate it without re-querying the Windows Registry on every
/// `client()` call.
static SYSTEM_MATCHER: Mutex<Option<(u64, Arc<Matcher>)>> = Mutex::new(None);

fn system_matcher() -> Arc<Matcher> {
    let current = doh::route();
    let mut cache = SYSTEM_MATCHER
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some((route, matcher)) = cache.as_ref()
        && *route == current
    {
        return matcher.clone();
    }
    let matcher = Arc::new(Matcher::from_system());
    *cache = Some((current, matcher.clone()));
    matcher
}

/// A client builder that follows the proxy settings; every HTTP client starts from it.
/// It costs what `reqwest::Client::builder()` costs: nothing is looked up here (but for
/// the first one off Windows, which reads whether the system has certificates: `roots`).
/// Its names are looked up by `doh`'s resolver, which asks the system as reqwest's own does
/// unless "Look up YouTube directly" is on.
pub fn client() -> reqwest::ClientBuilder {
    let builder = roots::builder().dns_resolver(doh::resolver());
    if let Some(custom) = custom_proxy() {
        match reqwest::Proxy::all(custom.raw.as_str()) {
            Ok(proxy) => return builder.proxy(proxy),
            Err(e) => {
                log::warn!(
                    "proxy: couldn't apply custom proxy {}: {}",
                    custom.public,
                    e.without_url()
                );
            }
        }
    }
    if environment_names_a_proxy() {
        // reqwest's own matcher reads it, credentials and `NO_PROXY` included.
        return builder;
    }
    let fixed = system_matcher();
    if has_credentials(&fixed) {
        return builder;
    }
    following(builder, LOOKUPS.clone(), fixed)
}

/// A shared HTTP client for infrequent JSON APIs (SponsorBlock, Last.fm, ListenBrainz,
/// lyrics enrichment). Keeps at most one idle connection per host for 15 s, never follows
/// redirects (safe for requests carrying API keys, signatures or tokens), uses a 5 s connect
/// timeout, and rebuilds automatically whenever the active route or custom proxy changes.
/// Callers should set their own `User-Agent` header and per-request `.timeout(...)`.
pub fn shared_api_client() -> reqwest::Client {
    static CLIENT: OnceLock<Fresh> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Fresh::or_offline(|| {
                client()
                    .connect_timeout(Duration::from_secs(5))
                    .redirect(reqwest::redirect::Policy::none())
                    .pool_max_idle_per_host(1)
                    .pool_idle_timeout(Duration::from_secs(15))
                    .build()
            })
        })
        .client()
}

/// A client of `client` that's made again once "Look up YouTube directly" changes
/// (`doh::set`): the connections a client keeps open went the old route, and an idle one
/// would be taken again for the next request. Until the setting changes, `client` hands out
/// the same client.
pub struct Fresh {
    make: Box<dyn Fn() -> reqwest::Result<reqwest::Client> + Send + Sync>,
    made: Mutex<(u64, reqwest::Client)>,
}

impl Fresh {
    /// `make` builds the client, from `client()`.
    pub fn new(
        make: impl Fn() -> reqwest::Result<reqwest::Client> + Send + Sync + 'static,
    ) -> reqwest::Result<Fresh> {
        let client = make()?;
        Ok(Fresh {
            make: Box::new(make),
            made: Mutex::new((doh::route(), client)),
        })
    }

    /// `new`, or, when `make` fails, `offline()` until the route changes and `make` is
    /// tried again. Logs why.
    pub fn or_offline(
        make: impl Fn() -> reqwest::Result<reqwest::Client> + Send + Sync + 'static,
    ) -> Fresh {
        let client = make().unwrap_or_else(|e| {
            log::warn!("no HTTP client ({e}); offline");
            offline()
        });
        Fresh {
            make: Box::new(make),
            made: Mutex::new((doh::route(), client)),
        }
    }

    /// The client for the route in use. If it can't be made again, the old one goes on.
    pub fn client(&self) -> reqwest::Client {
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        let route = doh::route();
        if made.0 != route {
            match (self.make)() {
                Ok(client) => made.1 = client,
                Err(e) => log::warn!("dns: the client wasn't made again: {e}"),
            }
            made.0 = route;
        }
        made.1.clone()
    }
}

impl fmt::Debug for Fresh {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fresh")
    }
}

/// `builder` with every request asking `choose` for its proxy.
fn following(
    builder: reqwest::ClientBuilder,
    lookups: Arc<Lookups>,
    fixed: impl Into<Arc<Matcher>>,
) -> reqwest::ClientBuilder {
    let fixed = fixed.into();
    builder.proxy(reqwest::Proxy::custom(move |url| {
        choose(&lookups, &fixed, url).map(|proxy| proxy.url)
    }))
}

/// The proxy a request for `url` goes through now, as the clients of `client` pick it. Never
/// waits: before a script or auto-detection has answered, it's the one without them.
pub fn for_url(url: &str) -> Option<Proxy> {
    let url = Url::parse(url).ok()?;
    if let Some(custom) = custom_proxy() {
        return Some(custom.public);
    }
    let fixed = system_matcher();
    if environment_names_a_proxy() || has_credentials(&fixed) {
        fixed_for(&fixed, &url)
    } else {
        choose(&LOOKUPS, &fixed, &url)
    }
}

/// For the log and Copy diagnostics: the proxy for YouTube Music and where it came from,
/// as `describe` writes it.
pub fn summary() -> String {
    if let Some(custom) = custom_proxy() {
        return describe_custom(&custom.public);
    }
    let Ok(url) = Url::parse(YOUTUBE) else {
        return "none".into();
    };
    let system = system_matcher();
    let fixed = fixed_for(&system, &url).map(|proxy| {
        let from_environment = fixed_for(&Matcher::from_env(), &url).as_ref() == Some(&proxy);
        let origin = if from_environment {
            Origin::Environment
        } else {
            Origin::Manual
        };
        (proxy, origin)
    });
    let status = if environment_names_a_proxy() || has_credentials(&system) {
        Status::default()
    } else {
        LOOKUPS.found(&url);
        LOOKUPS.status(&url)
    };
    describe(fixed.as_ref(), &status)
}

/// `socks5://127.0.0.1:1080 (setting)` or `http://proxy.example:8080 (setting, auth)`.
fn describe_custom(proxy: &Proxy) -> String {
    if proxy.secret {
        format!("{proxy} (setting, auth)")
    } else {
        format!("{proxy} (setting)")
    }
}

/// A proxy variable for HTTPS requests is set. It wins over Windows' settings, and reqwest's
/// own matcher follows it.
fn environment_names_a_proxy() -> bool {
    ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
}

/// The proxy `fixed` picks takes a user name and password. Only reqwest's own matcher can
/// hand them over, so such a proxy is left to it and nothing is looked up.
fn has_credentials(fixed: &Matcher) -> bool {
    Url::parse(YOUTUBE)
        .ok()
        .and_then(|url| fixed_for(fixed, &url))
        .is_some_and(|proxy| proxy.secret)
}

/// What reqwest's own matcher says for `url`: the environment's proxy, else Windows' manual
/// one unless `url` is among its exceptions.
fn fixed_for(fixed: &Matcher, url: &Url) -> Option<Proxy> {
    let intercept = fixed.intercept(&url.as_str().parse().ok()?)?;
    Proxy::of(&intercept)
}

/// The proxy for `url`: a script's or auto-detection's answer when there is one (a direct
/// one too), else what `fixed` says.
fn choose(lookups: &Arc<Lookups>, fixed: &Matcher, url: &Url) -> Option<Proxy> {
    match lookups.found(url) {
        Some(found) => found.proxy,
        None => fixed_for(fixed, url),
    }
}

/// `none`, `http://proxy.corp:3128 (environment)`, `http://10.0.0.1:8080 (Windows, manual)`,
/// `http://proxy.corp:8080 (auto-detect)`, `http://proxy.corp:8080 (script at pac.corp)`,
/// `none (auto-detect found no proxy script)`: the proxy, then where it came from and what
/// became of the sources that gave none.
fn describe(fixed: Option<&(Proxy, Origin)>, status: &Status) -> String {
    let none = Sources::default();
    let sources = status.sources.as_ref().unwrap_or(&none);
    if let Some(found) = &status.found {
        return found.describe(sources);
    }
    let mut notes: Vec<String> = fixed.iter().map(|(_, origin)| origin.to_string()).collect();
    for (source, error) in lookups::SOURCES.into_iter().zip(status.errors) {
        match error {
            _ if !sources.has(source) => {}
            Some(code) => notes.push(sources.failure(source, code)),
            None => notes.push(format!("{}: no answer yet", sources.name(source))),
        }
    }
    let proxy = fixed.map_or("none".to_string(), |(proxy, _)| proxy.to_string());
    if notes.is_empty() {
        proxy
    } else {
        format!("{proxy} ({})", notes.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::lookups::fake::{Reply, Windows, nothing};
    use super::lookups::{Found, Source, System};
    use super::*;

    const LYRICS: &str = "https://lrclib.net/";

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    /// Windows' manual proxy with one exception, as reqwest's matcher holds them.
    fn manual() -> Matcher {
        Matcher::builder()
            .https("10.0.0.1:8080")
            .no("intranet.corp")
            .build()
    }

    /// `choose`'s pick for `u`, once the lookups it started are done.
    fn chosen(lookups: &Arc<Lookups>, fixed: &Matcher, u: &str) -> Option<String> {
        choose(lookups, fixed, &url(u));
        lookups.settle();
        choose(lookups, fixed, &url(u)).map(|p| p.to_string())
    }

    #[test]
    fn the_manual_proxy_and_its_exceptions_hold_while_nothing_is_found() {
        let mut windows = Windows::both(nothing, nothing);
        windows.sources = Sources::default();
        let lookups = Lookups::new(windows);

        assert_eq!(
            chosen(&lookups, &manual(), YOUTUBE).as_deref(),
            Some("http://10.0.0.1:8080")
        );
        assert_eq!(
            chosen(&lookups, &manual(), "https://wiki.intranet.corp/"),
            None
        );
    }

    #[test]
    fn an_answer_wins_over_the_manual_proxy() {
        let by_host: fn(&str) -> Reply = |url| {
            Ok(url
                .contains("youtube")
                .then(|| "script.corp:8080".to_string()))
        };
        let lookups = Lookups::new(Windows::both(nothing, by_host));

        assert_eq!(
            chosen(&lookups, &manual(), YOUTUBE).as_deref(),
            Some("http://script.corp:8080")
        );
        // The script's "direct" too.
        assert_eq!(chosen(&lookups, &manual(), LYRICS), None);
    }

    #[test]
    fn a_failed_lookup_leaves_the_manual_proxy_or_a_direct_connection() {
        let lookups = Lookups::new(Windows::both(nothing, |_| Err(12167)));

        assert_eq!(
            chosen(&lookups, &manual(), YOUTUBE).as_deref(),
            Some("http://10.0.0.1:8080")
        );
        assert_eq!(chosen(&lookups, &Matcher::builder().build(), LYRICS), None);
    }

    #[test]
    fn the_summary_names_the_proxy_and_where_it_came_from() {
        let proxy = |s: &str| Proxy::parse(s).unwrap();
        let both = Windows::both(nothing, nothing).sources;
        let detect = Sources {
            auto_detect: true,
            script: None,
        };
        let found = |address: Option<&str>, source| {
            Some(Found {
                proxy: address.map(proxy),
                source,
            })
        };
        let status = |sources: &Sources, found, errors| Status {
            sources: Some(sources.clone()),
            found,
            errors,
        };
        let environment = (proxy("proxy.corp:3128"), Origin::Environment);
        let by_hand = (proxy("10.0.0.1:8080"), Origin::Manual);
        let table = [
            (None, Status::default(), "none"),
            (
                Some(&environment),
                Status::default(),
                "http://proxy.corp:3128 (environment)",
            ),
            (
                Some(&by_hand),
                status(&Sources::default(), None, [None, None]),
                "http://10.0.0.1:8080 (Windows, manual)",
            ),
            (
                Some(&by_hand),
                status(
                    &detect,
                    found(Some("auto.corp:8080"), Source::AutoDetect),
                    [None, None],
                ),
                "http://auto.corp:8080 (auto-detect)",
            ),
            (
                None,
                status(
                    &both,
                    found(Some("s.corp:8080"), Source::Script),
                    [Some(12180), None],
                ),
                "http://s.corp:8080 (script at pac.corp)",
            ),
            (
                Some(&by_hand),
                status(&both, found(None, Source::Script), [Some(12180), None]),
                "none (script at pac.corp: direct)",
            ),
            (
                None,
                status(&detect, None, [Some(12180), None]),
                "none (auto-detect found no proxy script)",
            ),
            (
                None,
                status(&detect, None, [None, None]),
                "none (auto-detect: no answer yet)",
            ),
            (
                Some(&by_hand),
                status(&both, None, [Some(12180), Some(12167)]),
                "http://10.0.0.1:8080 (Windows, manual; auto-detect found no proxy script; \
                 script at pac.corp failed, Windows error 12167)",
            ),
        ];
        for (fixed, status, want) in table {
            assert_eq!(describe(fixed, &status), want);
        }
    }

    #[test]
    fn a_proxys_credentials_are_never_shown_or_put_on_a_command_line() {
        let with_password = Matcher::builder()
            .https("http://ada:s3cret@proxy.corp:3128")
            .build();
        let proxy = fixed_for(&with_password, &url(YOUTUBE)).expect("a proxy");

        assert_eq!(proxy.to_string(), "http://proxy.corp:3128");
        assert_eq!(format!("{proxy:?}"), "Proxy(http://proxy.corp:3128)");
        assert_eq!(proxy.argument(), None);
        // reqwest's own matcher hands them over: `client` leaves such a proxy to it.
        assert!(has_credentials(&with_password));
        assert!(!has_credentials(&manual()));
        // Windows' settings and a script's answer have no place for them.
        assert_eq!(Proxy::parse("http://ada:s3cret@proxy.corp:3128"), None);
        assert_eq!(
            Proxy::parse("proxy.corp:3128").unwrap().argument(),
            Some("http://proxy.corp:3128/")
        );
    }

    /// A server on this PC that answers every request with `body` (as a proxy script, the
    /// type WinHTTP wants a script to have) and hangs up, and the first line of each request
    /// it got.
    fn serve(body: impl Into<String>) -> (SocketAddr, mpsc::Receiver<String>) {
        let body = body.into();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (seen, requests) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head);
                let _ = seen.send(head.lines().next().unwrap_or_default().to_string());
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/x-ns-proxy-autoconfig\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (address, requests)
    }

    /// Auto-detection that answers `proxy` once the test lets it.
    struct Late {
        proxy: String,
        release: std::sync::Mutex<mpsc::Receiver<()>>,
    }

    impl System for Late {
        fn sources(&self) -> Sources {
            Sources {
                auto_detect: true,
                script: None,
            }
        }

        fn ask(&self, _: &str, _: Option<&str>) -> Reply {
            self.release.lock().unwrap().recv().unwrap();
            Ok(Some(self.proxy.clone()))
        }
    }

    #[tokio::test]
    async fn a_client_goes_direct_at_once_and_through_the_proxy_once_it_is_found() {
        let (origin, _) = serve("direct");
        let (proxy, through_proxy) = serve("proxy");
        let (release, released) = mpsc::channel();
        let lookups = Lookups::new(Late {
            proxy: proxy.to_string(),
            release: std::sync::Mutex::new(released),
        });
        // A name that isn't this PC's, so it's looked up; it leads to the local server.
        let client = following(
            reqwest::Client::builder().resolve("music.example", origin),
            lookups.clone(),
            Matcher::builder().build(),
        )
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
        let address = format!("http://music.example:{}/hello", origin.port());
        let get = || async {
            let response = client.get(&address).send().await;
            response.unwrap().text().await.unwrap()
        };

        // The detection hasn't answered, and doesn't until released.
        assert_eq!(get().await, "direct");
        release.send(()).unwrap();
        lookups.settle();
        assert_eq!(get().await, "proxy");
        assert_eq!(
            through_proxy.try_recv(),
            Ok(format!("GET {address} HTTP/1.1"))
        );
    }

    /// The real WinHTTP with a setup script, the way Windows' settings would name one.
    #[cfg(windows)]
    struct Scripted(String);

    #[cfg(windows)]
    impl System for Scripted {
        fn sources(&self) -> Sources {
            Sources {
                auto_detect: false,
                script: Some(self.0.clone()),
            }
        }

        fn ask(&self, url: &str, script: Option<&str>) -> Reply {
            winhttp::WinHttp.ask(url, script)
        }
    }

    /// WinHTTP itself, with a script served from this PC and handed to the lookup directly:
    /// Windows' settings are read, never changed. Not run by default, as it needs Windows'
    /// proxy service and takes its time. Run it with
    /// `cargo nextest run -p featherplay-proxy --run-ignored only -E 'test(winhttp)'`.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "asks Windows' own proxy service"]
    async fn winhttp_runs_a_script_and_the_client_follows_its_answer() {
        let (origin, _) = serve("direct");
        let (proxy, through_proxy) = serve("proxy");
        let (script, _) = serve(format!(
            r#"function FindProxyForURL(url, host) {{
                if (host == "direct.example") return "DIRECT";
                if (host == "two.example") return "PROXY 127.0.0.1:8081; PROXY 127.0.0.1:8082";
                return "PROXY {proxy}";
            }}"#
        ));
        let script = format!("http://{script}/proxy.pac");
        let windows = winhttp::WinHttp;

        // Reading the settings works, whatever they say on this PC.
        println!("this PC's settings: {:?}", windows.sources());
        assert_eq!(
            windows.ask("https://music.example/", Some(&script)),
            Ok(Some(proxy.to_string()))
        );
        assert_eq!(
            windows.ask("https://direct.example/", Some(&script)),
            Ok(None)
        );
        assert_eq!(
            windows.ask("https://two.example/", Some(&script)),
            Ok(Some("127.0.0.1:8081;127.0.0.1:8082".into()))
        );
        let nowhere = windows.ask("https://music.example/", Some("http://127.0.0.1:9/no.pac"));
        println!("a script that can't be fetched: {nowhere:?}");
        assert!(nowhere.is_err());

        let lookups = Lookups::new(Scripted(script));
        let client = following(
            reqwest::Client::builder().resolve("music.example", origin),
            lookups.clone(),
            Matcher::builder().build(),
        )
        .build()
        .unwrap();
        let address = format!("http://music.example:{}/hello", origin.port());
        let get = || async {
            let response = client.get(&address).send().await;
            response.unwrap().text().await.unwrap()
        };
        get().await;
        lookups.settle();
        assert_eq!(get().await, "proxy");
        assert!(through_proxy.try_recv().is_ok());
    }

    static CUSTOM_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct CustomReset;
    impl Drop for CustomReset {
        fn drop(&mut self) {
            let _ = set_custom("");
        }
    }

    #[test]
    fn custom_proxy_parses_http_https_socks_and_host_port() {
        let cases = [
            (
                "127.0.0.1:8080",
                "http://127.0.0.1:8080",
                Some("http://127.0.0.1:8080/"),
            ),
            (
                "http://proxy.example:3128",
                "http://proxy.example:3128",
                Some("http://proxy.example:3128/"),
            ),
            (
                "http://proxy.example:3128/",
                "http://proxy.example:3128",
                Some("http://proxy.example:3128/"),
            ),
            (
                "http://proxy.example",
                "http://proxy.example:80",
                Some("http://proxy.example/"),
            ),
            (
                "https://tls.example:8443",
                "https://tls.example:8443",
                Some("https://tls.example:8443/"),
            ),
            (
                "https://tls.example",
                "https://tls.example:443",
                Some("https://tls.example/"),
            ),
            (
                "socks4://127.0.0.1:1080",
                "socks4://127.0.0.1:1080",
                Some("socks4://127.0.0.1:1080"),
            ),
            (
                "socks4a://127.0.0.1:1080",
                "socks4a://127.0.0.1:1080",
                Some("socks4a://127.0.0.1:1080"),
            ),
            (
                "socks5://127.0.0.1:1080",
                "socks5://127.0.0.1:1080",
                Some("socks5://127.0.0.1:1080"),
            ),
            (
                "socks5h://127.0.0.1:1080",
                "socks5h://127.0.0.1:1080",
                Some("socks5h://127.0.0.1:1080"),
            ),
            (
                "SOCKS5://[::1]:1080",
                "socks5://[::1]:1080",
                Some("socks5://[::1]:1080"),
            ),
            (
                "socks5://proxy.example",
                "socks5://proxy.example:1080",
                Some("socks5://proxy.example:1080"),
            ),
        ];
        for (input, display, arg) in cases {
            let p = validate_custom(input)
                .unwrap_or_else(|e| panic!("{input:?} rejected: {e}"))
                .expect("non-empty proxy");
            assert_eq!(p.to_string(), display, "{input:?}");
            assert_eq!(p.argument(), arg, "{input:?}");
            assert!(!p.has_auth(), "{input:?}");
            assert_eq!(Proxy::parse(input), Some(p), "Proxy::parse({input:?})");
        }
        assert_eq!(validate_custom(""), Ok(None));
        assert_eq!(validate_custom("   "), Ok(None));
    }

    #[test]
    fn custom_proxy_rejects_invalid_inputs() {
        for bad in [
            "ftp://proxy.example:21",
            "ws://proxy.example:8080",
            "file:///etc/passwd",
            "just-a-word",
            "127.0.0.1",
            "http://127.0.0.1:0",
            "127.0.0.1:0",
            "socks5://127.0.0.1:0",
            "http://",
            "socks5://",
            "http://user:pass@",
            "socks5://--flag=1:1080",
            "http://127.0.0.1:8080/path",
            "http://127.0.0.1:8080?q=1",
            "http://127.0.0.1:8080#frag",
            "socks5://127.0.0.1:1080/path",
            "http://127.0.0.1:8080 --evil",
            "http://127.0.0.1:8080\r\nfoo",
            "http://127.0.0.1\\evil:8080",
            "socks5://bad;host:1080",
            "http://127.0.0.1:99999",
        ] {
            assert!(validate_custom(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn custom_proxy_redacts_credentials_everywhere() {
        let _lock = CUSTOM_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _reset = CustomReset;

        for (input, want_display, want_summary) in [
            (
                "http://ada:s3cret@proxy.example:8080",
                "http://proxy.example:8080",
                "http://proxy.example:8080 (setting, auth)",
            ),
            (
                "socks5://ada:s3cret@127.0.0.1:1080",
                "socks5://127.0.0.1:1080",
                "socks5://127.0.0.1:1080 (setting, auth)",
            ),
            (
                "socks5h://ada:s3cret@[::1]:1080",
                "socks5h://[::1]:1080",
                "socks5h://[::1]:1080 (setting, auth)",
            ),
            (
                "ada:s3cret@proxy.example:3128",
                "http://proxy.example:3128",
                "http://proxy.example:3128 (setting, auth)",
            ),
        ] {
            let p = set_custom(input).unwrap().expect("custom proxy");
            assert!(p.has_auth());
            assert_eq!(p.to_string(), want_display);
            assert_eq!(format!("{p:?}"), format!("Proxy({want_display})"));
            assert_eq!(p.argument(), None);
            assert_eq!(p.browser_arg(), None);
            assert_eq!(custom_browser_arg(), None);
            let s = summary();
            assert_eq!(s, want_summary);
            assert!(!s.contains("ada") && !s.contains("s3cret"), "{s}");
        }
    }

    #[test]
    fn an_authenticated_proxy_reaches_a_child_under_both_cases_and_never_in_argv() {
        let _lock = CUSTOM_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _reset = CustomReset;
        set_custom("http://ada:s3cret@proxy.example:8080").unwrap();

        let mut cmd = std::process::Command::new("yt-dlp");
        cmd.env("https_proxy", "http://own.example:3128");
        apply_custom_env(&mut cmd);

        let envs: Vec<(String, String)> = cmd
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_owned(), v?.to_str()?.to_owned())))
            .collect();
        for name in PROXY_ENV {
            // Windows keeps one entry per name whatever its case; elsewhere each is its own.
            let set: Vec<&str> = envs
                .iter()
                .filter(|(k, _)| {
                    if cfg!(windows) {
                        k.eq_ignore_ascii_case(name)
                    } else {
                        k == name
                    }
                })
                .map(|(_, v)| v.as_str())
                .collect();
            assert_eq!(set, ["http://ada:s3cret@proxy.example:8080/"], "{name}");
        }
        assert_eq!(cmd.get_args().count(), 0);
    }

    #[test]
    fn browser_arg_maps_socks_remote_dns_schemes() {
        assert_eq!(
            validate_custom("socks5h://127.0.0.1:1080")
                .unwrap()
                .unwrap()
                .browser_arg(),
            Some("socks5://127.0.0.1:1080".into())
        );
        assert_eq!(
            validate_custom("socks4a://127.0.0.1:1080")
                .unwrap()
                .unwrap()
                .browser_arg(),
            Some("socks4://127.0.0.1:1080".into())
        );
        assert_eq!(
            validate_custom("socks5://[::1]:1080")
                .unwrap()
                .unwrap()
                .browser_arg(),
            Some("socks5://[::1]:1080".into())
        );
        assert_eq!(
            validate_custom("http://127.0.0.1:8080")
                .unwrap()
                .unwrap()
                .browser_arg(),
            Some("http://127.0.0.1:8080".into())
        );
    }

    #[test]
    fn set_custom_overrides_route_and_clears_cleanly() {
        let _lock = CUSTOM_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _reset = CustomReset;

        let _ = set_custom("");
        let r0 = route();
        let p = set_custom("socks5://127.0.0.1:1080").unwrap().unwrap();
        let r1 = route();
        assert_eq!(r1, r0 + 1);
        assert_eq!(for_url(YOUTUBE), Some(p.clone()));
        assert_eq!(summary(), "socks5://127.0.0.1:1080 (setting)");
        assert_eq!(
            custom_browser_arg().as_deref(),
            Some("socks5://127.0.0.1:1080")
        );

        // Setting the same proxy again does not bump the route.
        assert_eq!(
            set_custom("socks5://127.0.0.1:1080").unwrap(),
            Some(p.clone())
        );
        assert_eq!(route(), r1);

        // An invalid value fails without mutating active state or bumping route.
        assert!(set_custom("ftp://bad:21").is_err());
        assert_eq!(custom(), Some(p));
        assert_eq!(route(), r1);

        // Blank clears and bumps route.
        assert_eq!(set_custom("   ").unwrap(), None);
        assert_eq!(custom(), None);
        assert_eq!(route(), r1 + 1);
    }

    #[tokio::test]
    #[allow(
        clippy::await_holding_lock,
        reason = "serializes tests mutating the process-global CUSTOM proxy"
    )]
    async fn fresh_client_follows_live_custom_proxy_changes() {
        let _lock = CUSTOM_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _reset = CustomReset;

        let (origin, _) = serve("direct");
        let (proxy_addr, through_proxy) = serve("via-proxy");
        let fresh = Fresh::new(move || {
            client()
                .resolve("music.example", origin)
                .timeout(Duration::from_secs(5))
                .build()
        })
        .unwrap();
        let address = format!("http://music.example:{}/hello", origin.port());

        set_custom(&format!("http://{proxy_addr}")).unwrap();
        let via_proxy = fresh
            .client()
            .get(&address)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(via_proxy, "via-proxy");
        assert_eq!(
            through_proxy.try_recv(),
            Ok(format!("GET {address} HTTP/1.1"))
        );

        // Clearing custom proxy immediately rebuilds on the next request.
        set_custom("").unwrap();
        let direct = fresh
            .client()
            .get(&address)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(direct, "direct");
    }

    #[test]
    fn system_matcher_caches_per_route_and_invalidates_on_route_bump() {
        let _lock = CUSTOM_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _reset = CustomReset;

        let a = system_matcher();
        let b = system_matcher();
        assert!(Arc::ptr_eq(&a, &b), "same route generation reuses matcher");
        doh::bump_route();
        let c = system_matcher();
        assert!(
            !Arc::ptr_eq(&a, &c),
            "route bump invalidates cached matcher"
        );
    }

    #[tokio::test]
    #[allow(
        clippy::await_holding_lock,
        reason = "serializes tests mutating the process-global CUSTOM proxy"
    )]
    async fn shared_api_client_follows_live_custom_proxy_changes() {
        let _lock = CUSTOM_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _reset = CustomReset;

        let (proxy_addr, through_proxy) = serve("via-shared");
        set_custom(&format!("http://{proxy_addr}")).unwrap();
        let url = "http://api.example/v1/test";
        let reply = shared_api_client()
            .get(url)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(reply, "via-shared");
        assert_eq!(through_proxy.try_recv(), Ok(format!("GET {url} HTTP/1.1")));
    }

    #[test]
    fn split_and_combine_credentials_roundtrip_special_characters() {
        assert_eq!(split_credentials(""), Ok(None));
        assert_eq!(split_credentials("   "), Ok(None));
        assert!(split_credentials("ftp://bad:21").is_err());

        // Plain proxy without credentials.
        assert_eq!(
            split_credentials("socks5://127.0.0.1:1080"),
            Ok(Some(("socks5://127.0.0.1:1080".into(), None)))
        );
        assert_eq!(
            split_credentials("127.0.0.1:8080"),
            Ok(Some(("http://127.0.0.1:8080".into(), None)))
        );

        // Raw username/password with @, :, /, #, ?, %, spaces, and Unicode.
        let raw_user = "ada@corp:eu";
        let raw_pass = "p:ss@1/2#3?4%5 space café";
        let auth = ProxyAuth::from_raw_pair(raw_user, raw_pass).expect("non-empty auth");
        assert_eq!(format!("{auth:?}"), "ProxyAuth(..)");
        assert!(!format!("{auth:?}").contains("p:ss"));
        assert_eq!(auth.username(), raw_user);

        for clean in [
            "http://proxy.example:8080",
            "https://proxy.example:8443",
            "socks5://127.0.0.1:1080",
            "socks5h://[::1]:1080",
        ] {
            let combined = combine_credentials(clean, Some(auth.as_str())).unwrap();
            let (split_clean, split_auth) = split_credentials(&combined).unwrap().unwrap();
            assert_eq!(split_clean, clean);
            assert_eq!(split_auth.as_deref(), Some(auth.as_str()));
            assert!(!split_clean.contains('@'));
            assert_eq!(
                credentials_username(split_auth.as_deref().unwrap()),
                raw_user
            );
        }

        // Username-only and password-only auth.
        let user_only = ProxyAuth::from_raw_pair("ada", "").unwrap();
        assert_eq!(user_only.as_str(), "ada");
        assert_eq!(user_only.username(), "ada");
        let combined = combine_credentials("http://proxy.example:8080", Some("ada")).unwrap();
        assert_eq!(
            split_credentials(&combined),
            Ok(Some((
                "http://proxy.example:8080".into(),
                Some("ada".into())
            )))
        );

        let pass_only = ProxyAuth::from_raw_pair("", "tok:1@2").unwrap();
        assert_eq!(pass_only.username(), "");
        let combined =
            combine_credentials("http://proxy.example:8080", Some(pass_only.as_str())).unwrap();
        assert_eq!(
            split_credentials(&combined),
            Ok(Some((
                "http://proxy.example:8080".into(),
                Some(pass_only.as_str().into())
            )))
        );

        assert_eq!(ProxyAuth::from_raw_pair("", ""), None);
        assert_eq!(
            combine_credentials("", Some("ada:secret")),
            Ok(String::new())
        );
        assert_eq!(
            combine_credentials("http://proxy.example:8080", None),
            Ok("http://proxy.example:8080".into())
        );
        // Unencoded `@` in auth that tries to hijack the host is rejected.
        assert!(
            combine_credentials("http://proxy.example:8080", Some("a@evil.example:80")).is_err()
        );
    }

    #[test]
    fn mask_url_and_same_host_and_preserving_auth() {
        assert_eq!(
            mask_url("http://proxy.example:8080", true),
            "http://••••@proxy.example:8080"
        );
        assert_eq!(
            mask_url("http://proxy.example:8080", false),
            "http://proxy.example:8080"
        );
        assert_eq!(mask_url("", true), "");

        assert!(same_host(
            "http://proxy.example:8080",
            "https://PROXY.EXAMPLE:8443"
        ));
        assert!(same_host(
            "http://ada:secret@proxy.example:8080",
            "http://proxy.example:9090"
        ));
        assert!(!same_host(
            "http://proxy.example:8080",
            "http://other.example:8080"
        ));
        assert!(!same_host("", "http://proxy.example:8080"));

        let _lock = CUSTOM_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _reset = CustomReset;

        set_custom("http://ada%40corp:s3cret@proxy.example:8080").unwrap();
        assert_eq!(custom_username().as_deref(), Some("ada@corp"));

        // Changing port on the same host preserves credentials without exposing the password.
        let p = set_custom_preserving_auth("https://proxy.example:8443")
            .unwrap()
            .unwrap();
        assert!(p.has_auth());
        assert_eq!(p.to_string(), "https://proxy.example:8443");
        assert_eq!(custom_username().as_deref(), Some("ada@corp"));

        // Switching to a different host does not carry credentials over.
        let p = set_custom_preserving_auth("socks5://127.0.0.1:1080")
            .unwrap()
            .unwrap();
        assert!(!p.has_auth());
        assert_eq!(custom_username(), None);

        clear_custom();
        assert_eq!(custom(), None);
    }

    mod prop_tests {
        use proptest::prelude::*;

        use super::*;

        fn scheme_strategy() -> impl Strategy<Value = &'static str> {
            prop::sample::select(SUPPORTED_SCHEMES.to_vec())
        }

        fn host_strategy() -> impl Strategy<Value = String> {
            prop_oneof![
                any::<std::net::Ipv4Addr>().prop_map(|ip| ip.to_string()),
                "[a-z][a-z0-9]{0,8}\\.[a-z]{2,4}",
            ]
        }

        proptest! {
            #[test]
            fn authenticated_custom_proxy_never_leaks_credentials(
                scheme in scheme_strategy(),
                user in "u_[a-zA-Z0-9]{4,10}",
                pass in "p_[a-zA-Z0-9]{4,10}",
                host in host_strategy(),
                port in 1u16..=65535u16,
            ) {
                let raw = format!("{scheme}://{user}:{pass}@{host}:{port}");
                let proxy = validate_custom(&raw).unwrap().unwrap();
                prop_assert!(proxy.has_auth());
                let disp = proxy.to_string();
                let dbg = format!("{proxy:?}");
                let sum = describe_custom(&proxy);
                for text in [&disp, &dbg, &sum] {
                    prop_assert!(!text.contains(&user), "leaked user in {text}");
                    prop_assert!(!text.contains(&pass), "leaked pass in {text}");
                }
                prop_assert_eq!(proxy.argument(), None);
                prop_assert_eq!(proxy.browser_arg(), None);
            }

            #[test]
            fn unauthenticated_proxy_display_roundtrips_idempotently(
                scheme in scheme_strategy(),
                host in host_strategy(),
                port in 1u16..=65535u16,
            ) {
                let raw = format!("{scheme}://{host}:{port}");
                let first = validate_custom(&raw).unwrap().unwrap();
                let displayed = first.to_string();
                let second = validate_custom(&displayed).unwrap().unwrap();
                prop_assert_eq!(&first, &second);
                prop_assert_eq!(second.to_string(), displayed);
                let browser = first.browser_arg().expect("browser arg");
                prop_assert!(!browser.chars().any(|c| c.is_whitespace() || c.is_control()));
                match scheme {
                    "socks5h" => prop_assert!(browser.starts_with("socks5://")),
                    "socks4a" => prop_assert!(browser.starts_with("socks4://")),
                    other => {
                        let prefix = format!("{other}://");
                        prop_assert!(browser.starts_with(&prefix));
                    }
                }
            }

            #[test]
            fn arbitrary_inputs_never_panic_or_allow_injection(input in "\\PC{0,64}") {
                if let Ok(Some(proxy)) = validate_custom(&input) {
                    let disp = proxy.to_string();
                    prop_assert!(!disp.chars().any(|c| c.is_whitespace() || c.is_control()));
                    prop_assert!(!disp.contains('?') && !disp.contains('#'));
                    if let Some(host) = proxy.host() {
                        prop_assert!(!host.starts_with('-'));
                    }
                    if let Some(arg) = proxy.argument() {
                        prop_assert!(!arg.chars().any(|c| c.is_whitespace() || c.is_control()));
                    }
                    if let Some(arg) = proxy.browser_arg() {
                        prop_assert!(!arg.chars().any(|c| c.is_whitespace() || c.is_control()));
                    }
                }
            }
        }
    }
}
