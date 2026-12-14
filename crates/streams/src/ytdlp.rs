use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use featherplay_core::model::TrackId;
use featherplay_core::sync::LockExt;
use serde::Deserialize;
use tokio::sync::Notify;

use crate::chain::{Chain, Check, Steps};
use crate::expiry::query_param;
use crate::lenient;
use crate::native::{NativeError, NativeResolver, VISIONOS};
use crate::sidecars::{Installer, tail};
use crate::{
    Ahead, Downloads, Preprocessor, Quality, ResolveError, ResolvedStream, Sidecars, SignedPlayer,
    StreamResolver, Via, expires_at_from_url,
};
use featherplay_proxy::Proxy;

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Default, Deserialize)]
#[serde(default)]
struct YtDlpInfo {
    #[serde(deserialize_with = "lenient::opt_bool")]
    has_drm: Option<bool>,
    #[serde(deserialize_with = "lenient::opt_string")]
    url: Option<String>,
    #[serde(deserialize_with = "lenient::opt_string")]
    format_id: Option<String>,
    #[serde(deserialize_with = "lenient::opt_string")]
    ext: Option<String>,
    #[serde(deserialize_with = "lenient::opt_f64")]
    abr: Option<f64>,
    #[serde(deserialize_with = "lenient::opt_f64")]
    tbr: Option<f64>,
    #[serde(deserialize_with = "lenient::opt_u64")]
    filesize: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_f64")]
    duration: Option<f64>,
    #[serde(deserialize_with = "lenient::opt_u64")]
    available_at: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_trimmed")]
    title: Option<String>,
    #[serde(deserialize_with = "lenient::first_trimmed")]
    tags: Option<String>,
}

/// Reads the `-J` output of `yt-dlp -f` for formats 251 then 140 (or 140 only,
/// `Quality::ytdlp_formats`): yt-dlp copies the selected format's fields to the top level.
/// Format 251 is Opus in WebM, which the `opus-decoder` crate in crates/audio decodes; 140
/// is AAC in m4a. One of a video's several audio tracks is named `251-<n>`.
pub fn parse_ytdlp_json(json: &str, now: SystemTime) -> Result<ResolvedStream, ResolveError> {
    let Some(lenient::ObjectOnly(v)) =
        serde_json::from_str::<Option<lenient::ObjectOnly<YtDlpInfo>>>(json).map_err(|e| {
            ResolveError::ToolFailed {
                code: 0,
                stderr_tail: format!("yt-dlp printed invalid JSON: {e}"),
            }
        })?
    else {
        return Err(ResolveError::Unavailable(
            "yt-dlp returned no video info".into(),
        ));
    };
    if v.has_drm == Some(true) {
        return Err(ResolveError::Unavailable(
            "the stream is DRM-protected".into(),
        ));
    }
    let url = v
        .url
        .filter(|u| u.starts_with("https://"))
        .ok_or_else(|| ResolveError::Unavailable("no stream URL for the selected format".into()))?;
    let itag = v
        .format_id
        .as_deref()
        .and_then(|s| s.split('-').next()?.parse().ok())
        .or_else(|| query_param(&url, "itag")?.parse().ok())
        .ok_or_else(|| ResolveError::Unavailable("the selected format has no itag".into()))?;
    let mime = query_param(&url, "mime")
        .filter(|m| m.contains('/'))
        .unwrap_or_else(|| {
            match v.ext.as_deref() {
                Some("m4a" | "mp4") => "audio/mp4",
                Some("webm") => "audio/webm",
                _ => "application/octet-stream",
            }
            .to_string()
        });
    let kbps = v.abr.or(v.tbr).filter(|k| k.is_finite() && *k > 0.0);
    let expires_at = expires_at_from_url(&url, now);
    let content_length = v
        .filesize
        .or_else(|| query_param(&url, "clen")?.parse().ok());
    Ok(ResolvedStream {
        url,
        mime,
        itag,
        bitrate_kbps: kbps.map_or(0, |k| k.round() as u32),
        content_length,
        expires_at,
        duration: v
            .duration
            .and_then(|d| Duration::try_from_secs_f64(d).ok())
            .filter(|d| !d.is_zero()),
        available_at: v.available_at.and_then(crate::expiry::unix_secs),
        video_title: v.title,
        first_tag: v.tags,
        // yt-dlp's formats don't carry YouTube's `loudnessDb`.
        loudness_db: None,
        // The chain names the embedded client's runs (`Chain::embedded_answer`).
        via: Via::YtDlpDefault,
    })
}

/// Maps a failed yt-dlp run to `Unavailable` when its `ERROR:` line says the video can't be played,
/// else to `ToolFailed` (extraction broke, network, bot check), which an update may fix.
pub fn classify_failure(code: i32, stderr: &str) -> ResolveError {
    const UNPLAYABLE: &[&str] = &[
        "unavailable",
        "not available",
        "private video",
        "has been removed",
        "account associated with this video has been terminated",
        "copyright",
        "confirm your age",
        "members-only",
        "members only",
        "premium",
    ];
    if let Some(line) = stderr.lines().rev().find(|l| l.starts_with("ERROR:")) {
        let l = line.to_ascii_lowercase();
        // A missing format (251 or 140) usually means signature solving broke, not that the
        // track has none: yt-dlp says "Requested format is not available" for either.
        let tool_side = l.contains("http error") || l.contains("requested format");
        if !tool_side && UNPLAYABLE.iter().any(|p| l.contains(p)) {
            return ResolveError::Unavailable(line.trim_start_matches("ERROR:").trim().to_string());
        }
    }
    ResolveError::ToolFailed {
        code,
        stderr_tail: tail(stderr, 600),
    }
}

/// What `YtDlpResolver::on_helpers_wait` is told.
type Told = Box<dyn Fn(&TrackId) + Send + Sync>;

/// The embedded player's client: no PO token, and its URL plays at once unless the answer
/// had ads before the song (often since 2026-11-05: then 5 s later, which the chain waits
/// out). Only for videos that allow embedding. The webpage and the `next` call are skipped
/// (the title and tags come from the player response), and so are the HLS manifests:
/// ~2.5 s in all instead of ~4 s plus the ~5 s gate of the TV clients.
const EMBEDDED_ARGS: &str =
    "youtube:player_client=web_embedded;player_skip=webpage,initial_data;skip=hls";
/// Resolves streams, without cookies (cookies made resolving ~2x slower with the same
/// result, measured 2026-10-26). Only a song the anonymous clients refuse for its age check
/// is asked once more as the signed-in account (`with_signed_player`), natively; yt-dlp
/// never gets the account's cookies. The steps, in the order and with the rules of
/// `Chain::resolve`:
///
/// 1. The embedded player's client, asked from Rust (`native`: one request, ~0.3 s once
///    the player is cached). It needs no helper: the player's challenges run in the
///    QuickJS built in.
/// 2. The same client through yt-dlp (`EMBEDDED_ARGS`, ~2.6 s).
/// 3. yt-dlp's default clients (the TV clients, which gate their URLs behind a pre-roll ad
///    until `available_at`).
///
/// Steps 2 and 3 need the helpers (yt-dlp, and deno as its JavaScript runtime): a resolve
/// waits for their download only when it gets to one of them (`helpers`).
pub struct YtDlpResolver {
    sidecars: Sidecars,
    chain: Chain,
    native: Option<NativeResolver>,
    /// The signed-in account's `player` request, for age-restricted songs only.
    signed: Option<SignedPlayer>,
    /// The songs whose resolve waits for the helpers' download now.
    waiting: Mutex<Vec<TrackId>>,
    /// Told when a song's resolve starts to wait for it (`on_helpers_wait`).
    on_wait: Option<Told>,
    /// Told when a resolve ahead starts to wait out an ad gate (`on_gate_wait`).
    on_gate: Option<Told>,
    /// yt-dlp was forced up to date after a failure this session (`update_helpers`).
    forced: AtomicBool,
    /// Held while an update runs, so resolves failing together run one `yt-dlp -U`.
    updating: tokio::sync::Mutex<()>,
    /// Updates run so far, so a caller that waited for another's update can tell.
    updates: AtomicU64,
    /// Downloads the helpers when they're missing (`with_downloads`).
    installer: Option<Installer>,
    /// The `Quality` resolves ask for (`set_quality`), as `quality_to_u8`.
    quality: AtomicU8,
    /// yt-dlp's `--proxy`: the proxy the HTTP clients take for YouTube Music, asked at each
    /// run, as a proxy script's or auto-detection's answer comes after the start.
    proxy: fn() -> Option<Proxy>,
}

impl YtDlpResolver {
    pub fn new(sidecars: Sidecars) -> Self {
        let native = NativeResolver::new(sidecars.home().join("resolver"));
        Self {
            proxy: || featherplay_proxy::for_url(featherplay_proxy::YOUTUBE),
            ..Self::with_native(sidecars, native)
        }
    }

    fn with_native(sidecars: Sidecars, native: Option<NativeResolver>) -> Self {
        Self {
            sidecars,
            chain: Chain::default(),
            native,
            signed: None,
            waiting: Mutex::default(),
            on_wait: None,
            on_gate: None,
            forced: AtomicBool::new(false),
            updating: tokio::sync::Mutex::new(()),
            updates: AtomicU64::new(0),
            installer: None,
            quality: AtomicU8::new(quality_to_u8(Quality::default())),
            proxy: || None,
        }
    }

    /// The format later resolves ask for; one running keeps the one it started with.
    pub fn set_quality(&self, q: Quality) {
        self.quality.store(quality_to_u8(q), Ordering::Relaxed);
    }

    fn quality(&self) -> Quality {
        match self.quality.load(Ordering::Relaxed) {
            1 => Quality::Standard,
            _ => Quality::High,
        }
    }

    /// Downloads yt-dlp and deno from `downloads` when they're missing: a resolve that
    /// gets to a yt-dlp step waits for them there (`helpers`).
    pub fn with_downloads(mut self, downloads: Downloads) -> Self {
        self.installer = Some(Installer::new(downloads));
        self
    }

    /// Where the native step preprocesses a new player (in this process unless set).
    pub fn with_preprocessor(mut self, preprocessor: Preprocessor) -> Self {
        if let Some(native) = &mut self.native {
            native.set_preprocessor(preprocessor);
        }
        self
    }

    /// How a song the anonymous clients refuse for its age check is asked as the signed-in
    /// account: `ask(video, sts)`, the account's own `player` answer (`SignedPlayer`).
    pub fn with_signed_player(mut self, ask: SignedPlayer) -> Self {
        self.signed = Some(ask);
        self
    }

    /// `told(id)` runs when `id`'s resolve starts to wait for the helpers' download: its
    /// native step didn't give a stream, and yt-dlp isn't there yet.
    pub fn on_helpers_wait(mut self, told: impl Fn(&TrackId) + Send + Sync + 'static) -> Self {
        self.on_wait = Some(Box::new(told));
        self
    }

    /// `told(id)` runs when a resolve ahead of a click for `id` gets a native URL with ads
    /// before the song and starts to wait them out (~5-6 s, no request meanwhile).
    pub fn on_gate_wait(mut self, told: impl Fn(&TrackId) + Send + Sync + 'static) -> Self {
        self.on_gate = Some(Box::new(told));
        self
    }

    /// `id`'s resolve is waiting for the helpers' download now.
    pub fn waits_for_helpers(&self, id: &TrackId) -> bool {
        self.waiting.lock_or_recover().contains(id)
    }

    /// For the app's start: has the native step ready for the first song (a first run
    /// fetches and preprocesses its player now, `NativeResolver::prepare`).
    pub async fn prepare(&self) {
        if let Some(native) = &self.native {
            native.prepare().await;
        }
    }

    /// Downloads yt-dlp and deno if either is missing, or waits for the download running.
    /// The app starts it at startup, in the background: only the yt-dlp steps need them.
    /// Without `with_downloads`, a missing helper is `ToolMissing`.
    pub async fn install_helpers(&self) -> Result<(), ResolveError> {
        match &self.installer {
            Some(installer) => installer.install(&self.sidecars).await,
            None if self.sidecars.installed() => Ok(()),
            None => Err(ResolveError::ToolMissing),
        }
    }

    /// yt-dlp and deno are both there, so a resolve won't wait for a download.
    pub fn helpers_installed(&self) -> bool {
        self.sidecars.installed()
    }

    /// Brings yt-dlp up to date after a failure: at once the first time in a session, then
    /// only when the last update is a day old, so failing songs can't loop on `yt-dlp -U`.
    /// True when an update ran during the call (this one's, or one it waited for), so
    /// trying again may help; a failed update counts, the error being transient or not.
    pub async fn update_helpers(&self) -> bool {
        let before = self.updates.load(Ordering::SeqCst);
        let _held = self.updating.lock().await;
        if self.updates.load(Ordering::SeqCst) != before {
            return true;
        }
        let force = !self.forced.swap(true, Ordering::SeqCst);
        if !force && self.sidecars.updated_recently() {
            return false;
        }
        if let Err(e) = self.sidecars.update(force).await {
            log::warn!("yt-dlp -U failed: {e}");
        }
        self.updates.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// The daily `yt-dlp -U`, when the helpers are there and the last update (or the first
    /// download) is a day old; never beside another update. The app asks at startup and when
    /// a song starts a day later. True when it ran (a failed run too: offline, it waits for
    /// the next ask). It doesn't count as the update after a failure (`update_helpers`).
    pub async fn update_daily(&self) -> bool {
        if !self.sidecars.installed() || self.sidecars.updated_recently() {
            return false;
        }
        let _held = self.updating.lock().await;
        if self.sidecars.updated_recently() {
            return false;
        }
        match self.sidecars.update_if_stale().await {
            Ok(()) => log::info!("yt-dlp -U (daily) done"),
            Err(e) => log::warn!("yt-dlp -U (daily) failed: {e}"),
        }
        self.updates.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// `update_helpers` has run this session: another helpers update won't help now.
    pub fn helpers_tried(&self) -> bool {
        self.forced.load(Ordering::SeqCst)
    }

    /// Why `id`'s last resolve went to yt-dlp instead of the native request, once.
    pub fn take_fallback_reason(&self, id: &TrackId) -> Option<String> {
        self.chain.take_fallback_reason(id)
    }

    /// The stream URL this resolver gave for `id` was refused (HTTP 403) before it
    /// expired: see `Chain::refused`. The native step starts from a fresh embed page next
    /// time, checked; refused twice, `id` skips it for a while. A refused visionOS URL has
    /// the next one checked, and another one soon leaves the native step to the embedded
    /// client for a while (`NativeResolver::visionos_refused`), whichever step gave it (yt-dlp's default
    /// clients include visionOS).
    pub fn refused(&self, id: &TrackId, url: &str) {
        if query_param(url, "c").as_deref() == Some(VISIONOS) {
            if let Some(n) = &self.native {
                n.visionos_refused();
            }
        } else if self.chain.refused(id, url)
            && let Some(n) = &self.native
        {
            n.refused();
        }
    }

    /// The route to YouTube changed (DoH, proxy, VPN): clear per-route state (such as
    /// bot-check signed-in fallback and embedded-client backoff) so the next resolve tries
    /// anonymously from the new route.
    pub fn route_changed(&self) {
        self.chain.route_changed();
        if let Some(n) = &self.native {
            n.route_changed();
        }
    }

    /// `resolve`, ahead of a click: its yt-dlp steps wait for those of other resolves
    /// ahead, so one yt-dlp runs ahead at a time. Notify `urgent` when the player asks for
    /// `id` meanwhile: the resolve then stops waiting. `ahead`: how soon that may be.
    pub async fn resolve_ahead(
        &self,
        id: &TrackId,
        urgent: &Notify,
        ahead: Ahead,
    ) -> Result<ResolvedStream, ResolveError> {
        self.run_chain(id, Some((urgent, ahead))).await
    }

    /// One step of `resolve` on its own, without cookies: no fallback, no `yt-dlp -U`, no
    /// wait for `available_at`. For the play probe (`crates/controller/tests/it/play_probe.rs`),
    /// which measures which steps get through from where. The error is the step's own text
    /// (the native refusal, or yt-dlp's exit code and stderr tail).
    pub async fn probe(&self, id: &TrackId, step: Probe<'_>) -> Result<ResolvedStream, String> {
        let quality = self.quality();
        let args = match step {
            Probe::Native => {
                let native = self
                    .native
                    .as_ref()
                    .ok_or("no HTTP client for the native step")?;
                return native
                    .resolve(&id.0, quality)
                    .await
                    .map_err(|e| e.to_string());
            }
            Probe::Embedded => Some(EMBEDDED_ARGS),
            Probe::Default => None,
            Probe::Args(a) => Some(a),
        };
        self.run(id, args, quality).await.map_err(|e| e.to_string())
    }

    async fn run(
        &self,
        id: &TrackId,
        extractor_args: Option<&str>,
        quality: Quality,
    ) -> Result<ResolvedStream, ResolveError> {
        if !self.sidecars.ytdlp().is_file() || !self.sidecars.deno().is_file() {
            return Err(ResolveError::ToolMissing);
        }
        let cmd = self.command(id, extractor_args, quality);
        let out = match tokio::time::timeout(RESOLVE_TIMEOUT, crate::sidecars::output(cmd)).await {
            Ok(Ok(out)) => out,
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ResolveError::ToolMissing);
            }
            Ok(Err(e)) => {
                return Err(ResolveError::ToolFailed {
                    code: -1,
                    stderr_tail: format!("spawning yt-dlp: {e}"),
                });
            }
            Err(_) => {
                return Err(ResolveError::ToolFailed {
                    code: -1,
                    stderr_tail: "yt-dlp timed out".into(),
                });
            }
        };
        if !out.status.success() {
            return Err(classify_failure(
                out.status.code().unwrap_or(-1),
                &String::from_utf8_lossy(&out.stderr),
            ));
        }
        parse_ytdlp_json(&String::from_utf8_lossy(&out.stdout), SystemTime::now())
    }

    /// One yt-dlp run for `quality`'s formats of `id`, printing its JSON. Warnings stay on
    /// (stderr): when the format is missing, they say why (a challenge not solved, formats skipped
    /// for a PO token or SABR), and a failure's log line ends with them.
    fn command(
        &self,
        id: &TrackId,
        extractor_args: Option<&str>,
        quality: Quality,
    ) -> tokio::process::Command {
        let mut cmd = self.sidecars.command(&self.sidecars.ytdlp());
        cmd.args(["--ignore-config", "--no-playlist", "-J", "-f"])
            .arg(quality.ytdlp_formats())
            .arg("--cache-dir")
            .arg(self.sidecars.home().join("yt-dlp-cache"))
            .arg("--js-runtimes")
            .arg(format!("deno:{}", self.sidecars.deno().display()));
        if let Some(a) = extractor_args {
            cmd.arg("--extractor-args").arg(a);
        }
        if let Some(proxy) = (self.proxy)() {
            if let Some(p) = proxy.argument() {
                cmd.arg("--proxy").arg(p);
            } else {
                featherplay_proxy::apply_custom_env(cmd.as_std_mut());
            }
        }
        cmd.arg(format!("https://music.youtube.com/watch?v={}", id.0));
        cmd
    }
}

impl StreamResolver for YtDlpResolver {
    async fn resolve(&self, id: &TrackId) -> Result<ResolvedStream, ResolveError> {
        self.run_chain(id, None).await
    }
}

impl YtDlpResolver {
    async fn run_chain(
        &self,
        id: &TrackId,
        ahead: Option<(&Notify, Ahead)>,
    ) -> Result<ResolvedStream, ResolveError> {
        if id.0.is_empty()
            || !id
                .0
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ResolveError::Unavailable(format!(
                "not a video id: {:?}",
                id.0
            )));
        }
        let steps = Live {
            r: self,
            quality: self.quality(),
            aside: matches!(ahead, Some((_, Ahead::Maybe))),
        };
        match ahead {
            Some((urgent, ahead)) => self.chain.resolve_ahead(&steps, id, urgent, ahead).await,
            None => self.chain.resolve(&steps, id).await,
        }
    }

    /// Before a yt-dlp step of `id`'s resolve: waits for the helpers when they aren't
    /// there (a first run whose native step gave no stream), or for the download already
    /// running for them, and tells `on_wait` so. Without `with_downloads` nothing is
    /// waited for: the step answers `ToolMissing` itself.
    async fn helpers(&self, id: &TrackId) -> Result<(), ResolveError> {
        let Some(installer) = &self.installer else {
            return Ok(());
        };
        if self.sidecars.installed() {
            return Ok(());
        }
        log::info!("resolve {}: waiting for yt-dlp and deno to download", id.0);
        self.waiting.lock_or_recover().push(id.clone());
        // Off the list on every way out, a cancelled resolve's too.
        let _waiting = Waiting(&self.waiting, id);
        if let Some(told) = &self.on_wait {
            told(id);
        }
        installer.install(&self.sidecars).await
    }
}

/// A song on `YtDlpResolver::waiting`, taken off when dropped.
struct Waiting<'a>(&'a Mutex<Vec<TrackId>>, &'a TrackId);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut waiting = self.0.lock_or_recover();
        if let Some(i) = waiting.iter().position(|id| id == self.1) {
            waiting.swap_remove(i);
        }
    }
}

/// The steps as `resolve` runs them, for `Chain::resolve`.
struct Live<'a> {
    r: &'a YtDlpResolver,
    /// Read once when the resolve starts.
    quality: Quality,
    /// A song prepared in case it's clicked (`Ahead::Maybe`): its native failure doesn't
    /// count towards turning the native step off.
    aside: bool,
}

impl Steps for Live<'_> {
    async fn native(&self, id: &TrackId) -> Option<Result<ResolvedStream, NativeError>> {
        let native = self.r.native.as_ref()?;
        Some(if self.aside {
            native.resolve_aside(&id.0, self.quality).await
        } else {
            native.resolve(&id.0, self.quality).await
        })
    }

    async fn native_fresh(&self, id: &TrackId) -> Option<Result<ResolvedStream, NativeError>> {
        Some(
            self.r
                .native
                .as_ref()?
                .resolve_fresh(&id.0, self.quality)
                .await,
        )
    }

    async fn native_again(&self, id: &TrackId) -> Option<Result<ResolvedStream, NativeError>> {
        Some(
            self.r
                .native
                .as_ref()?
                .resolve_aside(&id.0, self.quality)
                .await,
        )
    }

    async fn signed(&self, id: &TrackId) -> Option<Result<ResolvedStream, NativeError>> {
        let ask = self.r.signed.as_ref()?;
        self.r
            .native
            .as_ref()?
            .resolve_signed(&id.0, self.quality, ask)
            .await
    }

    fn helpers_ready(&self) -> bool {
        self.r.installer.is_none() || self.r.sidecars.installed()
    }

    async fn helpers_downloaded(&self) {
        match &self.r.installer {
            Some(installer) if installer.install(&self.r.sidecars).await.is_ok() => {}
            _ => std::future::pending().await,
        }
    }

    async fn embedded(&self, id: &TrackId) -> Result<ResolvedStream, ResolveError> {
        self.r.helpers(id).await?;
        self.r.run(id, Some(EMBEDDED_ARGS), self.quality).await
    }

    async fn default_clients(&self, id: &TrackId) -> Result<ResolvedStream, ResolveError> {
        self.r.helpers(id).await?;
        self.r.run(id, None, self.quality).await
    }

    async fn update(&self) -> bool {
        self.r.update_helpers().await
    }

    async fn check(&self, url: &str) -> Check {
        let check = match check_client() {
            Some(http) => first_byte(&http, url).await,
            None => Check::Unknown,
        };
        if check == Check::Refused
            && query_param(url, "c").as_deref() == Some(VISIONOS)
            && let Some(n) = &self.r.native
        {
            n.visionos_refused();
        }
        check
    }

    fn waits_at_gate(&self, id: &TrackId) {
        if let Some(told) = &self.r.on_gate {
            told(id);
        }
    }
}

/// A check that takes longer is no answer (a normal one takes ~0.2 s).
const CHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// Shared client for `first_byte`: like the engine's (no User-Agent), keeping no connection
/// idle so no reaper timer runs while paused, and rebuilt when "Look up YouTube directly"
/// changes (`featherplay_proxy::Fresh`).
pub(crate) fn check_client() -> Option<reqwest::Client> {
    static CLIENT: OnceLock<Option<featherplay_proxy::Fresh>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            featherplay_proxy::Fresh::new(|| {
                featherplay_proxy::client()
                    .connect_timeout(CHECK_TIMEOUT)
                    .pool_max_idle_per_host(0)
                    .build()
            })
            .ok()
        })
        .as_ref()
        .map(featherplay_proxy::Fresh::client)
}

/// One `Range: bytes=0-0` request for `url`: the engine's first request, for one byte.
pub(crate) async fn first_byte(http: &reqwest::Client, url: &str) -> Check {
    let answer = http
        .get(url)
        .header(reqwest::header::RANGE, "bytes=0-0")
        .timeout(CHECK_TIMEOUT)
        .send()
        .await;
    match answer {
        Ok(r) if r.status().is_success() => Check::Plays,
        Ok(r) if r.status() == reqwest::StatusCode::FORBIDDEN => Check::Refused,
        _ => Check::Unknown,
    }
}

fn quality_to_u8(q: Quality) -> u8 {
    match q {
        Quality::High => 0,
        Quality::Standard => 1,
    }
}

/// A step for `YtDlpResolver::probe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe<'a> {
    /// Step 1: the embedded client asked from Rust.
    Native,
    /// Step 2: the embedded client through yt-dlp, with the app's `--extractor-args`.
    Embedded,
    /// Step 3: yt-dlp's default clients.
    Default,
    /// yt-dlp with these `--extractor-args`, such as `youtube:player_client=tv`.
    Args(&'a str),
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod proptests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use proptest::prelude::*;
    use serde_json::{Number, Value};

    use super::parse_ytdlp_json;
    use crate::expiry::query_param;
    use crate::lenient::test_support::{
        arb_extra_entries, arb_finite_f64, arb_json_value, arb_tricky_string, arb_unicode_string,
        permute, serialize_entries,
    };
    use crate::{ResolveError, ResolvedStream, Via, expires_at_from_url};

    const KNOWN_KEYS: &[&str] = &[
        "has_drm",
        "url",
        "format_id",
        "ext",
        "abr",
        "tbr",
        "filesize",
        "duration",
        "available_at",
        "title",
        "tags",
    ];

    /// Independent reference implementation over `serde_json::Value` (the DOM parser that
    /// the streaming deserializer replaced).
    fn oracle_parse_ytdlp_json(v: &Value, now: SystemTime) -> Result<ResolvedStream, ResolveError> {
        if v.is_null() {
            return Err(ResolveError::Unavailable(
                "yt-dlp returned no video info".into(),
            ));
        }
        let Some(obj) = v.as_object() else {
            return Err(ResolveError::ToolFailed {
                code: 0,
                stderr_tail: "non-object".into(),
            });
        };
        if obj.get("has_drm").and_then(Value::as_bool) == Some(true) {
            return Err(ResolveError::Unavailable(
                "the stream is DRM-protected".into(),
            ));
        }
        let url = obj
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned)
            .ok_or_else(|| {
                ResolveError::Unavailable("no stream URL for the selected format".into())
            })?;
        let itag = obj
            .get("format_id")
            .and_then(Value::as_str)
            .and_then(|s| s.split('-').next()?.parse().ok())
            .or_else(|| query_param(&url, "itag")?.parse().ok())
            .ok_or_else(|| ResolveError::Unavailable("the selected format has no itag".into()))?;
        let mime = query_param(&url, "mime")
            .filter(|m| m.contains('/'))
            .unwrap_or_else(|| {
                match obj.get("ext").and_then(Value::as_str) {
                    Some("m4a" | "mp4") => "audio/mp4",
                    Some("webm") => "audio/webm",
                    _ => "application/octet-stream",
                }
                .to_string()
            });
        let abr = obj.get("abr").and_then(Value::as_f64);
        let tbr = obj.get("tbr").and_then(Value::as_f64);
        let kbps = abr.or(tbr).filter(|k| k.is_finite() && *k > 0.0);
        let expires_at = expires_at_from_url(&url, now);
        let content_length = obj
            .get("filesize")
            .and_then(Value::as_u64)
            .or_else(|| query_param(&url, "clen")?.parse().ok());
        let duration = obj
            .get("duration")
            .and_then(Value::as_f64)
            .and_then(|d| Duration::try_from_secs_f64(d).ok())
            .filter(|d| !d.is_zero());
        let available_at = obj
            .get("available_at")
            .and_then(Value::as_u64)
            .and_then(crate::expiry::unix_secs);
        let video_title = obj
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let first_tag = obj
            .get("tags")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Ok(ResolvedStream {
            url,
            mime,
            itag,
            bitrate_kbps: kbps.map_or(0, |k| k.round() as u32),
            content_length,
            expires_at,
            duration,
            available_at,
            video_title,
            first_tag,
            loudness_db: None,
            via: Via::YtDlpDefault,
        })
    }

    fn arb_https_url() -> BoxedStrategy<String> {
        let opt_itag = prop::option::of(prop::sample::select(vec![140_u32, 251, 250, 0, 999]));
        let opt_mime = prop::option::of(prop::sample::select(vec![
            "audio%2Fwebm",
            "audio%2Fmp4",
            "invalid",
        ]));
        let opt_clen = prop::option::of(any::<u64>());
        let opt_expire = prop::option::of(prop_oneof![
            1_700_000_000_u64..2_000_000_000_u64,
            Just(u64::MAX),
        ]);
        (opt_itag, opt_mime, opt_clen, opt_expire)
            .prop_map(|(itag, mime, clen, expire)| {
                let mut params = Vec::new();
                if let Some(i) = itag {
                    params.push(format!("itag={i}"));
                }
                if let Some(m) = mime {
                    params.push(format!("mime={m}"));
                }
                if let Some(c) = clen {
                    params.push(format!("clen={c}"));
                }
                if let Some(e) = expire {
                    params.push(format!("expire={e}"));
                }
                if params.is_empty() {
                    "https://rr1.googlevideo.com/videoplayback".to_string()
                } else {
                    format!(
                        "https://rr1.googlevideo.com/videoplayback?{}",
                        params.join("&")
                    )
                }
            })
            .boxed()
    }

    fn arb_field_or_wrong(good: BoxedStrategy<Value>) -> BoxedStrategy<Option<Value>> {
        prop_oneof![
            3 => good.prop_map(Some),
            1 => Just(None),
            1 => arb_json_value().prop_map(Some),
        ]
        .boxed()
    }

    fn f64_value(x: f64) -> Value {
        Number::from_f64(x).map_or_else(|| Value::Number(0.into()), Value::Number)
    }

    /// Generates structured `yt-dlp` JSON entries with a realistic mix of valid, missing,
    /// and wrong-typed values for every field.
    fn arb_ytdlp_entries() -> BoxedStrategy<Vec<(String, Value)>> {
        let has_drm = prop_oneof![
            5 => Just(None),
            2 => Just(Some(Value::Bool(false))),
            1 => Just(Some(Value::Bool(true))),
            1 => arb_json_value().prop_map(Some),
        ];
        let url = prop_oneof![
            5 => arb_https_url().prop_map(|u| Some(Value::String(u))),
            1 => Just(Some(Value::String("http://insecure.example/v?itag=140".into()))),
            1 => Just(None),
            1 => arb_json_value().prop_map(Some),
        ];
        let format_id = arb_field_or_wrong(
            prop_oneof![
                Just(Value::String("251".into())),
                Just(Value::String("140".into())),
                Just(Value::String("251-12".into())),
                Just(Value::String("140-drc".into())),
                Just(Value::String("-3".into())),
                any::<u32>().prop_map(|n| Value::String(n.to_string())),
                arb_tricky_string().prop_map(Value::String),
            ]
            .boxed(),
        );
        let ext = arb_field_or_wrong(
            prop::sample::select(vec!["webm", "m4a", "mp4", "opus", ""])
                .prop_map(|s| Value::String(s.into()))
                .boxed(),
        );
        let abr = arb_field_or_wrong(arb_finite_f64().prop_map(f64_value).boxed());
        let tbr = arb_field_or_wrong(arb_finite_f64().prop_map(f64_value).boxed());
        let filesize =
            arb_field_or_wrong(any::<u64>().prop_map(|n| Value::Number(n.into())).boxed());
        let duration = arb_field_or_wrong(arb_finite_f64().prop_map(f64_value).boxed());
        let available_at = arb_field_or_wrong(
            prop_oneof![1_700_000_000_u64..2_000_000_000_u64, any::<u64>()]
                .prop_map(|n| Value::Number(n.into()))
                .boxed(),
        );
        let title = arb_field_or_wrong(arb_tricky_string().prop_map(Value::String).boxed());
        let tags = arb_field_or_wrong(
            prop::collection::vec(
                prop_oneof![
                    arb_tricky_string().prop_map(Value::String),
                    arb_json_value(),
                ],
                0..5,
            )
            .prop_map(Value::Array)
            .boxed(),
        );

        (
            has_drm,
            url,
            format_id,
            ext,
            abr,
            tbr,
            filesize,
            duration,
            available_at,
            title,
            tags,
        )
            .prop_map(
                |(
                    has_drm,
                    url,
                    format_id,
                    ext,
                    abr,
                    tbr,
                    filesize,
                    duration,
                    available_at,
                    title,
                    tags,
                )| {
                    let fields: [(&str, Option<Value>); 11] = [
                        ("has_drm", has_drm),
                        ("url", url),
                        ("format_id", format_id),
                        ("ext", ext),
                        ("abr", abr),
                        ("tbr", tbr),
                        ("filesize", filesize),
                        ("duration", duration),
                        ("available_at", available_at),
                        ("title", title),
                        ("tags", tags),
                    ];
                    fields
                        .into_iter()
                        .filter_map(|(k, v)| v.map(|v| (k.to_owned(), v)))
                        .collect()
                },
            )
            .boxed()
    }

    /// Generates guaranteed-valid `yt-dlp` payload entries (so every case succeeds and tests
    /// perturbation invariance without filtering).
    fn arb_valid_ytdlp_entries() -> BoxedStrategy<Vec<(String, Value)>> {
        (
            arb_https_url(),
            any::<u32>(),
            prop::sample::select(vec!["webm", "m4a", "mp4", "other"]),
            prop::option::of(0.1_f64..1000.0_f64),
            prop::option::of(0.1_f64..1000.0_f64),
            prop::option::of(any::<u64>()),
            prop::option::of(0.1_f64..86_400.0_f64),
            prop::option::of(1_700_000_000_u64..2_000_000_000_u64),
            prop::option::of(arb_tricky_string()),
            prop::option::of(prop::collection::vec(arb_tricky_string(), 0..4)),
        )
            .prop_map(
                |(url, itag, ext, abr, tbr, filesize, duration, available_at, title, tags)| {
                    let mut entries = vec![
                        ("has_drm".to_owned(), Value::Bool(false)),
                        ("url".to_owned(), Value::String(url)),
                        ("format_id".to_owned(), Value::String(itag.to_string())),
                        ("ext".to_owned(), Value::String(ext.to_owned())),
                    ];
                    if let Some(a) = abr {
                        entries.push(("abr".to_owned(), f64_value(a)));
                    }
                    if let Some(t) = tbr {
                        entries.push(("tbr".to_owned(), f64_value(t)));
                    }
                    if let Some(f) = filesize {
                        entries.push(("filesize".to_owned(), Value::Number(f.into())));
                    }
                    if let Some(d) = duration {
                        entries.push(("duration".to_owned(), f64_value(d)));
                    }
                    if let Some(a) = available_at {
                        entries.push(("available_at".to_owned(), Value::Number(a.into())));
                    }
                    if let Some(t) = title {
                        entries.push(("title".to_owned(), Value::String(t)));
                    }
                    if let Some(ts) = tags {
                        entries.push((
                            "tags".to_owned(),
                            Value::Array(ts.into_iter().map(Value::String).collect()),
                        ));
                    }
                    entries
                },
            )
            .boxed()
    }

    fn assert_stream_invariants(stream: &ResolvedStream) -> Result<(), TestCaseError> {
        prop_assert!(stream.url.starts_with("https://"), "url={}", stream.url);
        prop_assert!(stream.mime.contains('/'), "mime={}", stream.mime);
        prop_assert_eq!(stream.via, Via::YtDlpDefault);
        prop_assert_eq!(stream.loudness_db, None);
        if let Some(title) = &stream.video_title {
            prop_assert!(!title.is_empty());
            prop_assert_eq!(title.as_str(), title.trim());
        }
        if let Some(tag) = &stream.first_tag {
            prop_assert!(!tag.is_empty());
            prop_assert_eq!(tag.as_str(), tag.trim());
        }
        if let Some(dur) = stream.duration {
            prop_assert!(!dur.is_zero());
        }
        Ok(())
    }

    proptest! {
        /// Streaming `parse_ytdlp_json` produces the exact same `ResolvedStream` (or same
        /// `Unavailable` error) as the `serde_json::Value` oracle across valid, missing,
        /// wrong-typed, and unknown fields in arbitrary key order.
        #[test]
        fn parse_ytdlp_json_matches_value_oracle(
            mut entries in arb_ytdlp_entries(),
            extra in arb_extra_entries(KNOWN_KEYS, 8),
            swaps in prop::collection::vec(any::<u8>(), 0..32),
        ) {
            let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            entries.extend(extra);
            let ordered = permute(entries, &swaps);
            let json = serialize_entries(&ordered);

            let got = parse_ytdlp_json(&json, now);
            let dom: Value = serde_json::from_str(&json).expect("valid JSON");
            let expected = oracle_parse_ytdlp_json(&dom, now);

            prop_assert_eq!(&got, &expected);
            if let Ok(stream) = &got {
                assert_stream_invariants(stream)?;
            }
        }

        /// Adding arbitrary extra unknown keys and permuting key order never changes the
        /// `ResolvedStream` parsed from a valid `yt-dlp` payload.
        #[test]
        fn parse_ytdlp_json_ignores_unknown_keys_and_key_order(
            base_entries in arb_valid_ytdlp_entries(),
            extra in arb_extra_entries(KNOWN_KEYS, 10),
            swaps in prop::collection::vec(any::<u8>(), 0..32),
        ) {
            let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            let clean_json = serialize_entries(&base_entries);
            let clean = parse_ytdlp_json(&clean_json, now).expect("valid payload must parse");
            assert_stream_invariants(&clean)?;

            let mut perturbed_entries = base_entries;
            perturbed_entries.extend(extra);
            let ordered = permute(perturbed_entries, &swaps);
            let perturbed_json = serialize_entries(&ordered);
            let perturbed = parse_ytdlp_json(&perturbed_json, now);

            prop_assert_eq!(perturbed, Ok(clean));
        }

        /// Any arbitrary JSON value produces the documented `Ok`/`Err` outcome without
        /// panicking: `null` -> `Unavailable`, non-object -> `ToolFailed`, object -> matches
        /// the DOM oracle.
        #[test]
        fn parse_ytdlp_json_handles_arbitrary_json_values(val in arb_json_value()) {
            let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            let json = serde_json::to_string(&val).unwrap();
            let got = parse_ytdlp_json(&json, now);
            let dom: Value = serde_json::from_str(&json).unwrap();
            match &dom {
                Value::Null => prop_assert!(matches!(got, Err(ResolveError::Unavailable(_)))),
                Value::Object(_) => {
                    prop_assert_eq!(&got, &oracle_parse_ytdlp_json(&dom, now));
                    if let Ok(stream) = &got {
                        assert_stream_invariants(stream)?;
                    }
                }
                _ => prop_assert!(
                    matches!(got, Err(ResolveError::ToolFailed { code: 0, .. })),
                    "expected ToolFailed {{ code: 0 }}, got {got:?}"
                ),
            }
        }

        /// Arbitrary raw Unicode strings never panic `parse_ytdlp_json`.
        #[test]
        fn parse_ytdlp_json_arbitrary_text_never_panics(input in arb_unicode_string()) {
            let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            if let Ok(stream) = parse_ytdlp_json(&input, now) {
                assert_stream_invariants(&stream)?;
            }
        }
    }

    #[test]
    fn positional_array_and_extreme_durations_are_handled_safely() {
        let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
        // A JSON array must not be deserialized as positional YtDlpInfo struct fields.
        let arr = r#"[false, "https://rr1.googlevideo.com/videoplayback?itag=140", "140"]"#;
        assert!(matches!(
            parse_ytdlp_json(arr, now),
            Err(ResolveError::ToolFailed { code: 0, .. })
        ));
        // Overflowing or sub-nanosecond durations become `None` without panicking.
        let huge =
            r#"{"url":"https://rr1.googlevideo.com/videoplayback?itag=140","duration":1e300}"#;
        assert_eq!(parse_ytdlp_json(huge, now).unwrap().duration, None);
        let tiny =
            r#"{"url":"https://rr1.googlevideo.com/videoplayback?itag=140","duration":1e-308}"#;
        assert_eq!(parse_ytdlp_json(tiny, now).unwrap().duration, None);
    }
}
