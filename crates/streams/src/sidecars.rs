use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use featherplay_core::failure::HelperFault;
use featherplay_core::sync::LockExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::task;
use crate::{ResolveError, SidecarError};

// The releases a first run installs, pinned with their sha256. A checksum file fetched
// from the same "latest" release would only catch a broken download, not a replaced
// release. Each hash is the one in that release's own checksum file (yt-dlp's
// `SHA2-256SUMS`, deno's `.sha256sum`), and matched the downloaded binaries on 2026-11-03
// (yt-dlp's again on 2026-11-27, when 2026.11.23 solved the player 2026.10.26 couldn't).
// yt-dlp then keeps itself current with `yt-dlp -U`, which fetches the build of its own
// variant (`yt-dlp_arm64.exe` for the ARM64 one), whatever the file is called here.
// Every system and architecture pins the same versions; `.github/workflows/sidecar-pins.yml`
// checks that, and that the second sources below hold the same releases. On Linux, `yt-dlp -U`
// fetches `yt-dlp_linux` or `yt-dlp_linux_aarch64` the same way.
//
// Each file comes from GitHub first, then from a second source when GitHub can't be reached
// or sent something else: yt-dlp from featherplay's site (the same file, put there by the
// site's build, `site/scripts/helpers.mjs`, which reads the pins here), Deno from Deno's own
// download server, whose zips aren't GitHub's bytes (measured 2026-11-09: same sizes, and a
// `deno.exe` inside that differs from GitHub's too), so they have their own pins, measured
// from dl.deno.land itself. Deno publishes no checksum there to check them against: moving
// the Deno pin means downloading both zips once and pinning what came.

/// The helpers one architecture's build downloads.
struct Pins {
    ytdlp_url: &'static str,
    ytdlp_sha256: &'static str,
    /// The same file on featherplay's site, where there is one.
    ytdlp_mirror: Option<&'static str>,
    /// The zip's file name; its download is kept as `{DENO_ZIP}.part`.
    deno_zip: &'static str,
    deno_url: &'static str,
    deno_sha256: &'static str,
    /// The release's zip on dl.deno.land, and its own sha256.
    deno_cdn_url: &'static str,
    deno_cdn_sha256: &'static str,
}

#[cfg(any(test, all(windows, not(target_arch = "aarch64"))))]
const X64: Pins = Pins {
    ytdlp_url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp.exe",
    ytdlp_sha256: "622ed48023cac1daa52a3bf3a6ac38f03514de214b5f0fa069389fd0f6d17e5c",
    ytdlp_mirror: Some("https://featherplay.candygoogy.dev/helpers/yt-dlp/2026.11.23/yt-dlp.exe"),
    deno_zip: "deno-x86_64-pc-windows-msvc.zip",
    deno_url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-pc-windows-msvc.zip",
    deno_sha256: "cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf",
    deno_cdn_url: "https://dl.deno.land/release/v2.9.8/deno-x86_64-pc-windows-msvc.zip",
    deno_cdn_sha256: "b0f654158ad3edaee34cf6aa8d39695f242d3b122753f6fb965261b9c7986f24",
};

#[cfg(any(test, all(windows, target_arch = "aarch64")))]
const ARM64: Pins = Pins {
    ytdlp_url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp_arm64.exe",
    ytdlp_sha256: "9bb324203d02970b70dab6c9f6a48bd5ff185db7859d562cdacd1dc655ccb72a",
    ytdlp_mirror: Some(
        "https://featherplay.candygoogy.dev/helpers/yt-dlp/2026.11.23/yt-dlp_arm64.exe",
    ),
    deno_zip: "deno-aarch64-pc-windows-msvc.zip",
    deno_url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-aarch64-pc-windows-msvc.zip",
    deno_sha256: "b413b92b735b50c198e8fe3b85af1aa50e29d5f72e229aab701d132286e14cef",
    deno_cdn_url: "https://dl.deno.land/release/v2.9.8/deno-aarch64-pc-windows-msvc.zip",
    deno_cdn_sha256: "ef6c1d9d946dd6d52774ec1adbd55abdaab9585ba9d7be269cfe41c022504b5b",
};

// Linux: the glibc builds of the same releases, each hash again the one in its release's
// checksum file (they matched the downloads on 2026-11-12). They need glibc 2.17 or later
// (yt-dlp, by its README; its loader asks for 2.14, and for libz.so.1) and 2.27 or later
// (Deno, by its symbols). yt-dlp's Linux builds have no second source: at 41 MB they're over
// the 25 MiB a file the site may serve, so they come from GitHub only.
#[cfg(any(test, all(target_os = "linux", not(target_arch = "aarch64"))))]
const LINUX_X64: Pins = Pins {
    ytdlp_url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp_linux",
    ytdlp_sha256: "249ddb058234276bc449b9cd9492aad9f133bda5923c61a9e39983ae114ef17d",
    ytdlp_mirror: None,
    deno_zip: "deno-x86_64-unknown-linux-gnu.zip",
    deno_url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-unknown-linux-gnu.zip",
    deno_sha256: "e890975bc2549807bbcc0b584ffafda72cc7c93349dd99c80483dd784f6c4609",
    deno_cdn_url: "https://dl.deno.land/release/v2.9.8/deno-x86_64-unknown-linux-gnu.zip",
    deno_cdn_sha256: "a39762429792913fe762ef0b59c9cba41dbd38195984da99221a193b13d97b40",
};

#[cfg(any(test, all(target_os = "linux", target_arch = "aarch64")))]
const LINUX_ARM64: Pins = Pins {
    ytdlp_url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp_linux_aarch64",
    ytdlp_sha256: "fb847a2e4a9ddc8cf5fcfb4bb7f42ba8969ecf72068def0278074f9d300bd13c",
    ytdlp_mirror: None,
    deno_zip: "deno-aarch64-unknown-linux-gnu.zip",
    deno_url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-aarch64-unknown-linux-gnu.zip",
    deno_sha256: "d49596c20b9788cf8f5d8ddf644103d4bde56ed239753f0bdb92ba9361d51905",
    deno_cdn_url: "https://dl.deno.land/release/v2.9.8/deno-aarch64-unknown-linux-gnu.zip",
    deno_cdn_sha256: "2664fcd6a58a37676449e5750ef2140cd46c18f2bbc08be0e03cbcb26ca4de22",
};

// macOS: yt-dlp's one build for both architectures (`yt-dlp_macos`, a universal binary;
// macOS 10.15 or later) and Deno's build for each, the hashes again those in each release's
// checksum file. yt-dlp's macOS build has no second source: like the Linux ones, it's over
// the 25 MiB a file the site may serve.
#[cfg(any(test, all(target_os = "macos", not(target_arch = "aarch64"))))]
const MACOS_X64: Pins = Pins {
    ytdlp_url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp_macos",
    ytdlp_sha256: "57654854886d0398a798895aadf5173e2749fbb5e249b9f3728022ab376e11fb",
    ytdlp_mirror: None,
    deno_zip: "deno-x86_64-apple-darwin.zip",
    deno_url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-apple-darwin.zip",
    deno_sha256: "4b2f5edd2639b7470f034238b321d7002d8dfb4726d8558f52c17afac370eb2c",
    deno_cdn_url: "https://dl.deno.land/release/v2.9.8/deno-x86_64-apple-darwin.zip",
    deno_cdn_sha256: "05968936d544988b3e0116c9a07204e246956f78476ae5000652f2a9e2e4d075",
};

#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
const MACOS_ARM64: Pins = Pins {
    ytdlp_url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp_macos",
    ytdlp_sha256: "57654854886d0398a798895aadf5173e2749fbb5e249b9f3728022ab376e11fb",
    ytdlp_mirror: None,
    deno_zip: "deno-aarch64-apple-darwin.zip",
    deno_url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-aarch64-apple-darwin.zip",
    deno_sha256: "9f0bf660393da2eaff044cdc7444cb08c73f235849b61d224d825a194ce7c98e",
    deno_cdn_url: "https://dl.deno.land/release/v2.9.8/deno-aarch64-apple-darwin.zip",
    deno_cdn_sha256: "5882caa6c9b7ab7adb06f23ec1894ac5bec0b1a5df1195157f75829a0d3cb651",
};

/// The native helpers of the system and architecture this exe is built for, so an ARM64
/// featherplay doesn't run them under x64 emulation.
#[cfg(all(windows, target_arch = "aarch64"))]
const PINS: Pins = ARM64;
#[cfg(all(windows, not(target_arch = "aarch64")))]
const PINS: Pins = X64;
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const PINS: Pins = LINUX_ARM64;
#[cfg(all(target_os = "linux", not(target_arch = "aarch64")))]
const PINS: Pins = LINUX_X64;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const PINS: Pins = MACOS_ARM64;
#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
const PINS: Pins = MACOS_X64;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
compile_error!("no yt-dlp and Deno builds are pinned for this system");
const DENO_ZIP: &str = PINS.deno_zip;

/// The helpers' file names in the sidecar dir; Deno's is its name in the zip too.
#[cfg(windows)]
pub(crate) const YTDLP_EXE: &str = "yt-dlp.exe";
#[cfg(windows)]
pub(crate) const DENO_EXE: &str = "deno.exe";
#[cfg(not(windows))]
pub(crate) const YTDLP_EXE: &str = "yt-dlp";
#[cfg(not(windows))]
pub(crate) const DENO_EXE: &str = "deno";
/// GitHub sends release downloads on to a host under this domain
/// (`release-assets.githubusercontent.com` in Oct 2026).
const ASSET_DOMAIN: &str = ".githubusercontent.com";
/// The second sources' hosts. Neither redirected on 2026-11-09.
const SECOND_HOSTS: [&str; 2] = ["featherplay.candygoogy.dev", "dl.deno.land"];

/// Touched after every successful `yt-dlp -U`, and when yt-dlp is downloaded: the pinned
/// release is new enough for its first day, then `update_if_stale` keeps it current.
const UPDATE_STAMP: &str = "yt-dlp.updated";
const UPDATE_EVERY: Duration = Duration::from_secs(24 * 3600);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(120);
const VERSION_TIMEOUT: Duration = Duration::from_secs(30);
/// A download that can't connect, or stops sending, for this long fails.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// A download stops here: the helpers are 20 to 45 MB, so more is no helper, and the disk
/// stays out of a bad server's reach.
const MAX_DOWNLOAD_BYTES: u64 = 200_000_000;

/// Antivirus often holds a new `.exe` for a few seconds after it's written, and the rename,
/// the unzip or the hashing then fails with "access denied" (os error 5) or "in use" (32).
/// Such a step waits these and tries again: five tries over about six seconds.
const HELD_WAITS_LIVE: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_millis(1000),
    Duration::from_millis(1500),
    Duration::from_millis(3000),
];
/// A download that couldn't connect, timed out or met a server error (5xx) is tried twice
/// more, after these. A 404 or a file that doesn't match its pin isn't.
const DOWNLOAD_WAITS_LIVE: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];
#[cfg(not(test))]
const HELD_WAITS: [Duration; 4] = HELD_WAITS_LIVE;
#[cfg(not(test))]
const DOWNLOAD_WAITS: [Duration; 2] = DOWNLOAD_WAITS_LIVE;
// Tests don't wait.
#[cfg(test)]
const HELD_WAITS: [Duration; 4] = [Duration::from_millis(1); 4];
#[cfg(test)]
const DOWNLOAD_WAITS: [Duration; 2] = [Duration::from_millis(1); 2];

/// One place a file can be downloaded from, and the sha256 it must have there.
struct Source {
    url: String,
    sha256: String,
}

impl Source {
    fn new(url: &str, sha256: &str) -> Source {
        Source {
            url: url.into(),
            sha256: sha256.into(),
        }
    }
}

/// One file a first run downloads: its sources, in the order they're tried.
struct Asset {
    sources: Vec<Source>,
}

/// Where the sidecars are downloaded from: the pinned GitHub releases, then the second
/// sources, over HTTPS, with redirects only to those hosts. Tests use local servers instead.
pub struct Downloads {
    ytdlp: Asset,
    /// A zip with `deno.exe` (`deno` on Linux) in it.
    deno: Asset,
    /// The test servers on 127.0.0.1, over plain HTTP.
    #[cfg(test)]
    local: bool,
}

impl Downloads {
    /// The releases pinned above.
    pub fn pinned() -> Downloads {
        Downloads {
            ytdlp: Asset {
                sources: std::iter::once(PINS.ytdlp_url)
                    .chain(PINS.ytdlp_mirror)
                    .map(|url| Source::new(url, PINS.ytdlp_sha256))
                    .collect(),
            },
            deno: Asset {
                sources: vec![
                    Source::new(PINS.deno_url, PINS.deno_sha256),
                    Source::new(PINS.deno_cdn_url, PINS.deno_cdn_sha256),
                ],
            },
            #[cfg(test)]
            local: false,
        }
    }

    /// `{base}/yt-dlp.exe` and `{base}/deno.zip` from test servers on 127.0.0.1, tried in
    /// the order of `bases`.
    #[cfg(test)]
    pub(crate) fn local(bases: &[&str], ytdlp_sha256: &str, deno_sha256: &str) -> Downloads {
        let from = |file: &str, sha256: &str| Asset {
            sources: bases
                .iter()
                .map(|base| Source::new(&format!("{base}/{file}"), sha256))
                .collect(),
        };
        Downloads {
            ytdlp: from("yt-dlp.exe", ytdlp_sha256),
            deno: from("deno.zip", deno_sha256),
            local: true,
        }
    }

    /// A URL these downloads may fetch, first or after a redirect.
    fn allows(&self, url: &reqwest::Url) -> bool {
        #[cfg(test)]
        if self.local {
            return url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
        }
        download_host(url)
    }

    /// HTTPS only, redirects only to the download hosts, and timeouts so a dead connection
    /// fails the download instead of holding the resolves waiting on it. The client goes
    /// with the download, and its timers with it.
    fn client(&self) -> Result<reqwest::Client, ResolveError> {
        let builder = featherplay_proxy::client()
            .user_agent(concat!("featherplay/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT);
        #[cfg(test)]
        if self.local {
            return builder
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| sidecar_err(HelperFault::Unreachable, "http client", e));
        }
        builder
            .https_only(true)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() < 5 && download_host(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.error("redirect away from the download hosts refused")
                }
            }))
            .build()
            .map_err(|e| sidecar_err(HelperFault::Unreachable, "http client", e))
    }
}

/// Downloads the missing sidecars one download at a time: a caller that comes while one
/// runs waits for it and shares its outcome instead of starting another. Within a download,
/// each file is tried a few times (`DOWNLOAD_WAITS`, `HELD_WAITS`); after a failed one, the
/// next caller that comes tries again, so there's no retry loop.
pub(crate) struct Installer {
    downloads: Downloads,
    running: tokio::sync::Mutex<()>,
    /// Downloads tried so far, so a caller that waited can tell one ran.
    tried: AtomicU64,
    /// How the last download failed.
    failed: Mutex<Option<ResolveError>>,
}

impl Installer {
    pub(crate) fn new(downloads: Downloads) -> Installer {
        Installer {
            downloads,
            running: tokio::sync::Mutex::new(()),
            tried: AtomicU64::new(0),
            failed: Mutex::new(None),
        }
    }

    /// Returns at once when both sidecars are there; else downloads them, or waits for the
    /// download running.
    pub(crate) async fn install(&self, sidecars: &Sidecars) -> Result<(), ResolveError> {
        if sidecars.installed() {
            return Ok(());
        }
        let before = self.tried.load(Ordering::SeqCst);
        let _held = self.running.lock().await;
        if sidecars.installed() {
            return Ok(());
        }
        if self.tried.load(Ordering::SeqCst) != before {
            // The download this call waited for failed: its error, not another try at once.
            return Err(self.failed.lock_or_recover().clone().unwrap_or_else(|| {
                sidecar_err(
                    HelperFault::Unreachable,
                    "downloading yt-dlp and deno",
                    "failed",
                )
            }));
        }
        log::info!(
            "yt-dlp or deno is missing: downloading them into {}",
            sidecars.dir.display()
        );
        let started = Instant::now();
        let result = sidecars
            .install(&self.downloads, &|name, done, total| {
                if done == 0 {
                    log::info!("downloading {name} ({:.1} MB)", total as f64 / 1e6);
                }
            })
            .await;
        match &result {
            Ok(()) => log::info!(
                "yt-dlp and deno downloaded in {:.1}s",
                started.elapsed().as_secs_f64()
            ),
            Err(ResolveError::Sidecar(e)) => log::warn!(
                "downloading yt-dlp and deno failed ({}): {}",
                e.fault.name(),
                e.message
            ),
            Err(e) => log::warn!("downloading yt-dlp and deno failed: {e}"),
        }
        *self.failed.lock_or_recover() = result.as_ref().err().cloned();
        self.tried.fetch_add(1, Ordering::SeqCst);
        result
    }
}

/// The yt-dlp and deno executables in `{cache}/sidecars`.
pub struct Sidecars {
    pub dir: PathBuf,
}

impl Sidecars {
    /// Downloads whichever sidecar is missing from the pinned releases and checks it
    /// against its pinned sha256. `progress(name, bytes_done, bytes_total)`; `bytes_total`
    /// is 0 when the server doesn't say.
    pub async fn ensure(
        &self,
        progress: impl Fn(&str, u64, u64) + Sync,
    ) -> Result<(), ResolveError> {
        self.install(&Downloads::pinned(), &progress).await
    }

    /// Both sidecars are there.
    pub fn installed(&self) -> bool {
        self.ytdlp().is_file() && self.deno().is_file()
    }

    /// `ensure`, from `from`.
    pub(crate) async fn install(
        &self,
        from: &Downloads,
        progress: &(dyn Fn(&str, u64, u64) + Sync),
    ) -> Result<(), ResolveError> {
        let dir = self.dir.clone();
        task::on_disk(move || std::fs::create_dir_all(&dir))
            .await
            .map_err(|e| io_err(HelperFault::NoSpace, "creating the sidecar dir", e))?;
        let http = from.client()?;

        if !self.ytdlp().is_file() {
            let part = self.dir.join(format!("{YTDLP_EXE}.part"));
            fetch(&http, from, &from.ytdlp, &part, "yt-dlp", progress).await?;
            put_in_place(&part, &self.ytdlp()).await?;
            // The pinned release counts as today's update: no `yt-dlp -U` right after it.
            touch(&self.dir.join(UPDATE_STAMP)).await;
        }

        if !self.deno().is_file() {
            let zip = self.dir.join(format!("{DENO_ZIP}.part"));
            fetch(&http, from, &from.deno, &zip, "deno", progress).await?;
            let exe_part = self.dir.join(format!("{DENO_EXE}.part"));
            let extracted = patiently(|| {
                let (z, e) = (zip.clone(), exe_part.clone());
                async move { task::on_disk(move || extract_deno(&z, &e)).await }
            })
            .await
            .map_err(|e| io_err(HelperFault::Blocked, &format!("extracting {DENO_EXE}"), e));
            let _ = remove_file(&zip).await;
            if let Err(e) = extracted {
                let _ = remove_file(&exe_part).await;
                return Err(e);
            }
            put_in_place(&exe_part, &self.deno()).await?;
        }
        Ok(())
    }

    /// Runs `yt-dlp -U` if the last update was more than 24 h ago.
    pub async fn update_if_stale(&self) -> Result<(), ResolveError> {
        self.update(false).await
    }

    /// The yt-dlp and deno versions, from their `--version`; `None` for one that isn't
    /// installed or didn't answer.
    pub async fn versions(&self) -> (Option<String>, Option<String>) {
        (
            self.version_of(&self.ytdlp()).await,
            self.version_of(&self.deno()).await,
        )
    }

    async fn version_of(&self, exe: &Path) -> Option<String> {
        if !exe.is_file() {
            return None;
        }
        let mut cmd = self.command(exe);
        cmd.arg("--version");
        let out = tokio::time::timeout(VERSION_TIMEOUT, output(cmd))
            .await
            .ok()?
            .ok()?;
        if !out.status.success() {
            return None;
        }
        version_line(&String::from_utf8_lossy(&out.stdout))
    }

    pub fn ytdlp(&self) -> PathBuf {
        self.dir.join(YTDLP_EXE)
    }

    pub fn deno(&self) -> PathBuf {
        self.dir.join(DENO_EXE)
    }

    /// `{cache}`, the parent of the sidecar dir. yt-dlp's cache, deno's cache and `tmp/` live there.
    pub(crate) fn home(&self) -> PathBuf {
        match self.dir.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => self.dir.clone(),
        }
    }

    /// The last successful `yt-dlp -U` is under 24 h old.
    pub(crate) fn updated_recently(&self) -> bool {
        is_recent(&self.dir.join(UPDATE_STAMP))
    }

    /// `yt-dlp -U`, skipped when `force` is false and the stamp is under 24 h old.
    pub(crate) async fn update(&self, force: bool) -> Result<(), ResolveError> {
        let stamp = self.dir.join(UPDATE_STAMP);
        if !force && is_recent(&stamp) {
            return Ok(());
        }
        if !self.ytdlp().is_file() {
            return Err(ResolveError::ToolMissing);
        }
        let mut cmd = self.command(&self.ytdlp());
        cmd.args(["--ignore-config", "-U"]);
        // The update comes from GitHub.
        if let Some(proxy) = featherplay_proxy::for_url("https://github.com/") {
            if let Some(p) = proxy.argument() {
                cmd.arg("--proxy").arg(p);
            } else {
                featherplay_proxy::apply_custom_env(cmd.as_std_mut());
            }
        }
        let out = match tokio::time::timeout(UPDATE_TIMEOUT, output(cmd)).await {
            Ok(Ok(out)) => out,
            Ok(Err(e)) => {
                return Err(ResolveError::ToolFailed {
                    code: -1,
                    stderr_tail: format!("yt-dlp -U: {e}"),
                });
            }
            Err(_) => {
                return Err(ResolveError::ToolFailed {
                    code: -1,
                    stderr_tail: "yt-dlp -U timed out".into(),
                });
            }
        };
        if !out.status.success() {
            return Err(ResolveError::ToolFailed {
                code: out.status.code().unwrap_or(-1),
                stderr_tail: tail(&String::from_utf8_lossy(&out.stderr), 600),
            });
        }
        touch(&stamp).await;
        Ok(())
    }

    /// A sidecar command (`hidden_command`), with deno's cache kept under `{cache}` instead
    /// of %LOCALAPPDATA%.
    pub(crate) fn command(&self, program: &Path) -> tokio::process::Command {
        let mut cmd = hidden_command(program);
        cmd.env("DENO_DIR", self.home().join("deno-dir"));
        cmd
    }
}

/// A command with no console window and no stdin, its output piped, killed if its future
/// is dropped. On Linux it also ends with the app (`process::end_with_app`); start it with
/// [`spawn`] or [`output`].
pub(crate) fn hidden_command(program: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    featherplay_platform::process::no_console_window(cmd.as_std_mut());
    featherplay_platform::process::end_with_app(cmd.as_std_mut());
    cmd
}

/// Starts a [`hidden_command`]. On Linux it starts on the thread that lives as long as the
/// app (`process::spawn_tied`), which the child's tie to the app needs; elsewhere, here.
/// Call inside the runtime.
pub(crate) fn spawn(mut cmd: tokio::process::Command) -> std::io::Result<tokio::process::Child> {
    let runtime = tokio::runtime::Handle::current();
    featherplay_platform::process::spawn_tied(move || {
        let _inside = runtime.enter();
        cmd.spawn()
    })
}

/// Runs a [`hidden_command`] to its end and collects its output, as `Command::output` does.
pub(crate) async fn output(cmd: tokio::process::Command) -> std::io::Result<std::process::Output> {
    spawn(cmd)?.wait_with_output().await
}

/// The version a sidecar's `--version` printed: yt-dlp prints `2026.11.23`, deno
/// `deno 2.9.8 (stable, release, x86_64-pc-windows-msvc)` and two more lines.
fn version_line(stdout: &str) -> Option<String> {
    let first = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    let version = first.strip_prefix("deno ").unwrap_or(first);
    let version = version.split(" (").next().unwrap_or(version).trim();
    (!version.is_empty()).then(|| version.to_string())
}

/// The last `max` bytes of `s`, cut on a char boundary.
pub(crate) fn tail(s: &str, max: usize) -> String {
    let mut start = s.len().saturating_sub(max);
    while !s.is_char_boundary(start) {
        start += 1;
    }
    s[start..].trim().to_string()
}

/// Marks the update stamp as made now. Its time is set, not left to the write: an empty file
/// written over an empty one keeps its old time on Windows.
async fn touch(stamp: &Path) {
    let stamp = stamp.to_path_buf();
    let _ = task::blocking(move || std::fs::File::create(&stamp)?.set_modified(SystemTime::now()))
        .await;
}

async fn remove_file(path: &Path) -> std::io::Result<()> {
    let path = path.to_path_buf();
    task::on_disk(move || std::fs::remove_file(&path)).await
}

fn is_recent(stamp: &Path) -> bool {
    std::fs::metadata(stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < UPDATE_EVERY)
}

fn failure(fault: HelperFault, what: &str, e: impl std::fmt::Display) -> SidecarError {
    SidecarError {
        fault,
        message: format!("{what}: {e}"),
        host: None,
        status: None,
        os_error: None,
    }
}

fn sidecar_err(fault: HelperFault, what: &str, e: impl std::fmt::Display) -> ResolveError {
    ResolveError::Sidecar(failure(fault, what, e))
}

/// A file step that failed: `fault` unless the error says better. A full disk is `NoSpace`,
/// and a zip that can't be read (`InvalidData`) `Damaged`.
fn io_err(fault: HelperFault, what: &str, e: std::io::Error) -> ResolveError {
    // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL.
    let full = matches!(e.raw_os_error(), Some(39 | 112))
        || e.kind() == std::io::ErrorKind::StorageFull
        || e.kind() == std::io::ErrorKind::QuotaExceeded;
    let fault = if full {
        HelperFault::NoSpace
    } else if e.kind() == std::io::ErrorKind::InvalidData {
        HelperFault::Damaged
    } else {
        fault
    };
    ResolveError::Sidecar(SidecarError {
        os_error: e.raw_os_error(),
        ..failure(fault, what, e)
    })
}

/// A failed request or body read from `url`: `Unreachable`, with its host and HTTP status.
fn http_err(url: &str, e: reqwest::Error) -> ResolveError {
    let host = Some(host_of(url)).filter(|h| !h.is_empty());
    ResolveError::Sidecar(SidecarError {
        host,
        status: e.status().map(|s| s.as_u16()),
        ..failure(HelperFault::Unreachable, url, e)
    })
}

/// HTTPS on github.com, GitHub's release download hosts or a second source's host. Nothing
/// secret is sent; the pinned sha256 is what vouches for the file.
fn download_host(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some_and(|h| {
            h == "github.com" || h.ends_with(ASSET_DOMAIN) || SECOND_HOSTS.contains(&h)
        })
}

/// A download that failed, and whether it's worth another try.
struct Failed {
    error: ResolveError,
    /// It couldn't connect, timed out, was cut off mid-file or met a server error (5xx).
    transient: bool,
}

/// A failed request or response body: transient when it couldn't connect, timed out, the
/// connection dropped mid-file, or the server answered 5xx. A dropped connection comes as a
/// body error, or as a decode error since the body goes through the gzip decoder.
fn http_failed(url: &str, e: reqwest::Error) -> Failed {
    let transient = e.is_connect()
        || e.is_timeout()
        || e.is_body()
        || e.is_decode()
        || e.status().is_some_and(|s| s.is_server_error());
    Failed {
        error: http_err(url, e),
        transient,
    }
}

/// A failed write: not one another try would mend.
fn write_failed(what: &str, e: std::io::Error) -> Failed {
    Failed {
        error: io_err(HelperFault::NoSpace, what, e),
        transient: false,
    }
}

/// Downloads `asset` to `dest` and checks it against the pin of the source it came from:
/// from each source in turn while the last couldn't be reached or sent a damaged file. A
/// failure on our side (a full disk, a held file) stops there. When every source fails, the
/// first one's error is the one returned: GitHub's, what the user's network did to it.
async fn fetch(
    http: &reqwest::Client,
    from: &Downloads,
    asset: &Asset,
    dest: &Path,
    name: &str,
    progress: &(dyn Fn(&str, u64, u64) + Sync),
) -> Result<(), ResolveError> {
    let mut first = None;
    for (i, source) in asset.sources.iter().enumerate() {
        if i > 0 {
            log::info!("downloading {name} from {} instead", host_of(&source.url));
        }
        let fetched = async {
            download_patiently(http, from, &source.url, dest, name, progress).await?;
            verify_or_delete(dest, &source.sha256).await
        }
        .await;
        match fetched {
            Ok(()) => return Ok(()),
            Err(ResolveError::Sidecar(e))
                if matches!(e.fault, HelperFault::Unreachable | HelperFault::Damaged) =>
            {
                log::warn!(
                    "downloading {name} from {} failed ({}): {}",
                    host_of(&source.url),
                    e.fault.name(),
                    e.message
                );
                first.get_or_insert(ResolveError::Sidecar(e));
            }
            Err(e) => return Err(e),
        }
    }
    Err(first.unwrap_or_else(|| sidecar_err(HelperFault::Unreachable, name, "no source")))
}

/// `url`'s host, for the log.
fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// `download`, tried again after `DOWNLOAD_WAITS` while it fails transiently.
async fn download_patiently(
    http: &reqwest::Client,
    from: &Downloads,
    url: &str,
    dest: &Path,
    name: &str,
    progress: &(dyn Fn(&str, u64, u64) + Sync),
) -> Result<(), ResolveError> {
    let mut waits = DOWNLOAD_WAITS.iter();
    loop {
        let failed = match download(http, from, url, dest, name, progress).await {
            Ok(()) => return Ok(()),
            Err(failed) => failed,
        };
        match waits.next() {
            Some(wait) if failed.transient => {
                log::info!("downloading {name} failed ({}): trying again", failed.error);
                tokio::time::sleep(*wait).await;
            }
            _ => return Err(failed.error),
        }
    }
}

async fn download(
    http: &reqwest::Client,
    from: &Downloads,
    url: &str,
    dest: &Path,
    name: &str,
    progress: &(dyn Fn(&str, u64, u64) + Sync),
) -> Result<(), Failed> {
    if !reqwest::Url::parse(url).is_ok_and(|u| from.allows(&u)) {
        return Err(Failed {
            error: sidecar_err(HelperFault::Unreachable, url, "not an allowed download"),
            transient: false,
        });
    }
    let result = async {
        let mut resp = http
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| http_failed(url, e))?;
        let total = resp.content_length().unwrap_or(0);
        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| write_failed("creating the download file", e))?;
        let mut done = 0u64;
        progress(name, 0, total);
        while let Some(chunk) = resp.chunk().await.map_err(|e| http_failed(url, e))? {
            file.write_all(&chunk)
                .await
                .map_err(|e| write_failed("writing the download", e))?;
            done += chunk.len() as u64;
            if done > MAX_DOWNLOAD_BYTES {
                return Err(Failed {
                    error: sidecar_err(HelperFault::Damaged, url, "far bigger than the helper"),
                    transient: false,
                });
            }
            progress(name, done, total);
        }
        file.flush()
            .await
            .map_err(|e| write_failed("writing the download", e))
    }
    .await;
    if result.is_err() {
        let _ = remove_file(dest).await;
    }
    result
}

/// Runs a file step on a new file, again after each of `HELD_WAITS` while antivirus holds
/// the file (os error 5 or 32). Any other error, or the last one, is the step's.
async fn patiently<T, F, Fut>(mut step: F) -> std::io::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = std::io::Result<T>>,
{
    let mut waits = HELD_WAITS.iter();
    loop {
        match step().await {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => match waits.next() {
                Some(wait) => tokio::time::sleep(*wait).await,
                None => return Err(e),
            },
            done => return done,
        }
    }
}

/// Renames the checked `part` to `exe`, waiting out antivirus. An exe gone right after
/// (quarantined) fails too. On Unix the part is made executable (0o755) first, so the
/// installed file always is.
async fn put_in_place(part: &Path, exe: &Path) -> Result<(), ResolveError> {
    let name = exe
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let part_unix = part.to_path_buf();
        task::on_disk(move || {
            std::fs::set_permissions(&part_unix, std::fs::Permissions::from_mode(0o755))
        })
        .await
        .map_err(|e| io_err(HelperFault::Blocked, &format!("installing {name}"), e))?;
    }
    patiently(|| {
        let (src, dst) = (part.to_path_buf(), exe.to_path_buf());
        async move { task::on_disk(move || std::fs::rename(&src, &dst)).await }
    })
    .await
    .map_err(|e| io_err(HelperFault::Blocked, &format!("installing {name}"), e))?;
    if !exe.is_file() {
        return Err(sidecar_err(
            HelperFault::Blocked,
            &format!("installing {name}"),
            "it was removed right after it was saved",
        ));
    }
    Ok(())
}

/// Checks `path`'s sha256 against `expected_hex` (any case). On a mismatch the file is deleted.
async fn verify_or_delete(path: &Path, expected_hex: &str) -> Result<(), ResolveError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let result = match patiently(|| sha256_file(path)).await {
        Ok(actual) if actual.eq_ignore_ascii_case(expected_hex.trim()) => return Ok(()),
        Ok(actual) => sidecar_err(
            HelperFault::Damaged,
            &format!("sha256 mismatch for {name}"),
            format!("expected {expected_hex}, got {actual}"),
        ),
        Err(e) => io_err(
            HelperFault::Blocked,
            &format!("reading {name} for its sha256"),
            e,
        ),
    };
    let _ = remove_file(path).await;
    Err(result)
}

async fn sha256_file(path: &Path) -> std::io::Result<String> {
    let path = path.to_path_buf();
    task::on_disk(move || {
        let mut file = std::fs::File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect())
    })
    .await
}

/// Writes the zip's `deno.exe` (`deno`) to `exe_dest`. A zip that can't be read is `InvalidData`; the
/// file errors are the system's, so `patiently` can tell a held file.
fn extract_deno(zip_path: &Path, exe_dest: &Path) -> std::io::Result<()> {
    let zip_err = |e: zip::result::ZipError| match e {
        zip::result::ZipError::Io(e) => e,
        e => std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("the deno zip: {e}"),
        ),
    };
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(zip_err)?;
    let mut entry = archive.by_name(DENO_EXE).map_err(zip_err)?;
    let mut out = std::fs::File::create(exe_dest)?;
    std::io::copy(&mut entry, &mut out)?;
    Ok(())
}

#[cfg(test)]
mod tests;
