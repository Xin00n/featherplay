//! The start: the settings, the stored session and the helpers, before the loop runs
//! (`Controller::start`); the helpers' daily update and their retry later on.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_audio::AudioEngine;
use featherplay_core::player::{Input, Player};
use featherplay_store::{Paths, SecretKey, Settings, get_secret, load_session, set_secret};
use featherplay_streams::{Downloads, ResolveError, Sidecars, YtDlpResolver};
use tokio::sync::mpsc;

use super::{
    Controller, Msg, Options, UiEvent, UiLink, account, prefs, queue, reconnect, stream_quality,
};
use crate::catalog::{Catalog, Source};
use crate::scrobbler::Scrobblers;

/// When the yt-dlp and Deno versions are read, after the start.
const TOOL_VERSIONS_AFTER: Duration = Duration::from_secs(10);

/// When the DNS is checked for a redirect of YouTube's hosts, after the start
/// (`featherplay_proxy::dns`): after the first requests, never in their way.
const DNS_CHECK_AFTER: Duration = Duration::from_secs(5);

/// How often a long session asks for the daily `yt-dlp -U`.
const DAILY_UPDATE: Duration = Duration::from_secs(24 * 3600);

/// How long after a failed helpers download a song's start tries it again in the background.
const HELPERS_RETRY: Duration = Duration::from_secs(10 * 60);

/// Where the resolver preprocesses a new player: in a short-lived child of this exe
/// (`main` runs `featherplay_streams::preprocess_stdio` for it and nothing else), so its
/// ~220 MB peak and a crash stay out of the app. Without the exe's own path, here.
fn preprocessor() -> featherplay_streams::Preprocessor {
    match std::env::current_exe() {
        Ok(exe) => featherplay_streams::Preprocessor::Child(exe),
        Err(_) => featherplay_streams::Preprocessor::InProcess,
    }
}

/// Downloads the helpers if they're missing; true when they're there. A failure is logged
/// by the download and kept for Copy diagnostics: no toast, as no song waits for it.
async fn install_helpers(resolver: &YtDlpResolver) -> bool {
    match resolver.install_helpers().await {
        Ok(()) => true,
        Err(e) => {
            if let ResolveError::Sidecar(s) = &e {
                crate::diagnostics::helpers_failed(s);
            }
            false
        }
    }
}

/// The signed-in account's `player` answer, for an age-restricted song only (the resolver
/// asks it for nothing else): whichever session is live when it's asked. `None` signed
/// out, or while the session can't connect.
fn signed_player(catalog: Catalog) -> featherplay_streams::SignedPlayer {
    Box::new(move |video, sts| {
        let source = catalog.source();
        let video = video.to_string();
        Box::pin(async move {
            let Source::Live(api) = source else {
                return None;
            };
            Some(
                api.stream_player(&video, sts)
                    .await
                    .map_err(|e| e.to_string()),
            )
        })
    })
}

impl Controller {
    /// Applies `settings.proxy` at startup, migrating any legacy plaintext `user:pass@`
    /// credentials out of `settings.toml` into the system credential store
    /// (`SecretKey::ProxyAuth`).
    pub fn apply_startup_proxy(settings: &mut Settings, paths: &Paths) {
        apply_startup_proxy_with(
            settings,
            || get_secret(SecretKey::ProxyAuth),
            |auth| set_secret(SecretKey::ProxyAuth, auth).map_err(|e| e.to_string()),
            |s| s.save(paths).map_err(|e| e.to_string()),
        );
    }

    pub(super) async fn start_here(
        opts: Options,
        ui: UiLink,
        settings: Option<Settings>,
    ) -> Result<Controller, String> {
        let paths = Paths::resolve();
        let mut settings = settings.unwrap_or_else(|| Settings::load(&paths));
        if paths.state == paths.cache {
            log!(
                "config {}, cache {}",
                paths.config.display(),
                paths.cache.display()
            );
        } else {
            log!(
                "config {}, cache {}, logs {}",
                paths.config.display(),
                paths.cache.display(),
                paths.state.display()
            );
        }
        // Apply the custom proxy before the first request (and before `summary()` logs it).
        Self::apply_startup_proxy(&mut settings, &paths);
        // The proxy the HTTP clients and yt-dlp go through, and where it came from. A proxy
        // script or auto-detection is asked from here on, in the background, and logs its
        // answer itself (`featherplay_proxy`).
        log!("proxy: {}", featherplay_proxy::summary());
        // "Look up YouTube directly", before the first request (it logs itself when on).
        featherplay_proxy::doh::set(settings.dns_over_https);
        // Once, in the background: does the DNS send YouTube's hosts away from Google? It logs
        // what it finds; Copy diagnostics and the refused songs' toast read it.
        if opts.fixture_stream.is_none() {
            crate::task::spawn_detached(async {
                tokio::time::sleep(DNS_CHECK_AFTER).await;
                let _ = crate::task::blocking(featherplay_proxy::dns::check).await;
            });
        }

        // `FEATHERPLAY_SIDECARS_DIR` points at helpers elsewhere, in every build: for testers'
        // launchers and for packagers who provide their own yt-dlp and Deno.
        let sidecars = std::env::var_os("FEATHERPLAY_SIDECARS_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| paths.cache.join("sidecars"));
        let probe = Sidecars {
            dir: sidecars.clone(),
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let (waits, gates) = (tx.clone(), tx.clone());
        let resolver = Arc::new(
            YtDlpResolver::new(Sidecars { dir: sidecars })
                .with_downloads(Downloads::pinned())
                .with_preprocessor(preprocessor())
                .on_helpers_wait(move |id| {
                    let _ = waits.send(Msg::HelpersWait(id.clone()));
                })
                .on_gate_wait(move |id| {
                    let _ = gates.send(Msg::GateWait(id.clone()));
                })
                .with_signed_player(signed_player(ui.catalog.clone())),
        );
        resolver.set_quality(stream_quality(settings.streaming_quality));
        log!("player challenges: {}", featherplay_streams::js_engine());
        // The performance harness's fixtures play nothing: no helpers to fetch or start.
        if opts.fixture_stream.is_none() {
            // A first run fetches and preprocesses YouTube's player now (seconds), so the
            // native request is ready for the first click, signed in or not.
            let native = resolver.clone();
            crate::task::spawn_detached(async move { native.prepare().await });
            let helpers = resolver.clone();
            crate::task::spawn_detached(async move {
                // A first run also downloads yt-dlp and deno now, in the background: only a
                // song the native request can't give waits for them (`HelpersWait`). It logs
                // its own start and end; a failure is tried again later (`retry_helpers`).
                let installed = install_helpers(&helpers).await;
                // After the startup's own work: the daily `yt-dlp -U` (skipped when the last one,
                // or the download, is under a day old), then once, for the log and Copy
                // diagnostics, the versions. Short processes, off this task.
                tokio::time::sleep(TOOL_VERSIONS_AFTER).await;
                if installed {
                    helpers.update_daily().await;
                }
                let (ytdlp, deno) = probe.versions().await;
                crate::diagnostics::set_tool_versions(ytdlp, deno);
            });
        }

        let mut initial = Vec::new();
        // The tag of the session restored (`SessionSaves::restored`).
        let mut restoring = None;
        let mut unreachable = None;
        let mut resumed = false;
        let api = match cookie_header(opts.fixture_stream.is_some()) {
            None => {
                log!("no cookies: signed out");
                None
            }
            Some(cookies) => {
                let identity = account::saved_identity(&settings);
                let (result, at_once) =
                    reconnect::stored_session(&cookies, &identity, &paths).await;
                match reconnect::outcome(result) {
                    reconnect::Outcome::Live(api) => {
                        resumed = at_once;
                        if resumed {
                            log!("signed in with the kept client version");
                        } else {
                            log!("signed in");
                        }
                        Some(*api)
                    }
                    reconnect::Outcome::Expired => {
                        initial.push(Input::AuthExpired);
                        None
                    }
                    reconnect::Outcome::Unreachable => {
                        unreachable = Some(reconnect::Reconnect::after_failure(Instant::now()));
                        None
                    }
                }
            }
        };

        if let Some(api) = &api {
            ui.catalog.set(Source::Live(api.clone()));
        } else if unreachable.is_some() {
            ui.catalog.set(Source::Unreachable);
        }
        // Unreachable keeps the signed-in look: the session is likely fine, and signed out
        // would send the window to Sign in. The performance harness's fixtures stand for an
        // account. Sent before audio, session and scrobbler setup so Home loads at once.
        let signed_in = api.is_some() || unreachable.is_some() || opts.fixture_stream.is_some();
        (ui.events)(UiEvent::Account { signed_in });

        // A crash or a killed process leaves buffered audio behind.
        let cleared = featherplay_audio::clear_stale_temp(&paths.cache.join("tmp"));
        if cleared > 0 {
            log!("removed {cleared} stale temp file(s)");
        }
        let audio_tx = tx.clone();
        let audio = AudioEngine::with_runtime_and_sink(
            settings.output_device.as_deref(),
            paths.cache.join("tmp"),
            tokio::runtime::Handle::current(),
            move |ev| {
                let _ = audio_tx.send(Msg::Audio(ev));
            },
        )?;
        let player = Player::new(prefs(&settings));

        if let Some(seed) = opts.play {
            let api = api.as_ref().ok_or("--play needs a signed-in session")?;
            let tracks = api
                .radio(&seed)
                .await
                .map_err(|e| format!("radio for {}: {e}", seed.0))?;
            let start = tracks.iter().position(|t| t.id == seed);
            log!(
                "radio for {}: {} tracks, seed at {start:?}",
                seed.0,
                tracks.len()
            );
            if tracks.is_empty() {
                return Err(format!("radio for {} is empty", seed.0));
            }
            initial.push(Input::PlayTracks {
                tracks,
                start: start.unwrap_or(0),
                radio: true,
            });
        } else if let Some(saved) = load_session(&paths) {
            log!(
                "restoring {} tracks at index {}",
                saved.session.queue.len(),
                saved.session.index
            );
            restoring = saved.queue_tag;
            initial.push(Input::Restore(saved.session));
        }
        if let Some(at) = opts.start_at {
            initial.push(Input::SeekTo(at));
        }

        let scrobble_tx = tx.clone();
        let scrobblers = Scrobblers::new(
            &settings,
            &paths,
            Arc::new(move |sent| {
                let _ = scrobble_tx.send(Msg::Scrobbled(sent));
            }),
        );

        let presence = account::start_presence(&settings, &tx);
        let playing_from = queue::initial_playing_from(&initial);

        Ok(Controller {
            player,
            api,
            resolver,
            audio,
            scrobblers,
            presence,
            segments: None,
            settings,
            session_file: super::session_file::SessionSaves::new(paths.clone(), restoring),
            settings_file: super::session_file::SettingsFile::settings(paths.clone()),
            play_log: super::plays::PlayLog::new(&paths),
            paths,
            volume: opts.volume,
            fixture_stream: opts.fixture_stream,
            initial,
            streams: Default::default(),
            song_versions: Default::default(),
            tx,
            rx,
            last_state: None,
            ui,
            shown: None,
            shown_state: None,
            shown_upcoming: Default::default(),
            shown_upcoming_key: None,
            buffering: false,
            crossfade: None,
            likes: HashMap::new(),
            likes_rev: 0,
            playing_from,
            account: Default::default(),
            unreachable,
            resumed,
            lookup: Default::default(),
            local_api: Default::default(),
            daily_update: Instant::now(),
            helpers_tried: Instant::now(),
            silences: None,
            silence_cache: None,
            shown_marks: None,
            network_told: false,
            sleep: Default::default(),
        })
    }

    /// A song started: in a session that has run a day since the last ask, the daily
    /// `yt-dlp -U` in the background (it skips itself when the last update is fresh).
    pub(super) fn update_daily(&mut self) {
        if self.daily_update.elapsed() < DAILY_UPDATE {
            return;
        }
        self.daily_update = Instant::now();
        let resolver = self.resolver.clone();
        crate::task::spawn_detached(async move {
            resolver.update_daily().await;
        });
    }

    /// A song started while the helpers are still missing (their download at startup
    /// failed): once more in the background, at most every `HELPERS_RETRY`. No toast, as
    /// nothing waits for it; a song that needs them waits for this same download.
    pub(super) fn retry_helpers(&mut self) {
        if self.fixture_stream.is_some() {
            return;
        }
        if self.helpers_tried.elapsed() < HELPERS_RETRY || self.resolver.helpers_installed() {
            return;
        }
        self.helpers_tried = Instant::now();
        let resolver = self.resolver.clone();
        crate::task::spawn_detached(async move {
            install_helpers(&resolver).await;
        });
    }
}

/// The dev override: a plaintext cookie header file, read instead of the credential store.
const COOKIES_FILE_VAR: &str = "FEATHERPLAY_COOKIES_FILE";

/// Whether this build reads `FEATHERPLAY_COOKIES_FILE`: debug builds, or a release build
/// with the `dev-cookies-file` feature. A published build never does.
const COOKIES_FILE_ALLOWED: bool = cfg!(any(debug_assertions, feature = "dev-cookies-file"));

/// The cookie header: from the credential store, or `FEATHERPLAY_COOKIES_FILE` in a dev
/// build. Its contents are never logged. None with the performance harness's fixtures
/// (`fixtures`): no account is read.
pub(super) fn cookie_header(fixtures: bool) -> Option<String> {
    if fixtures {
        return None;
    }
    if let Some(path) = std::env::var_os(COOKIES_FILE_VAR).filter(|v| !v.is_empty()) {
        if !COOKIES_FILE_ALLOWED {
            log!("{COOKIES_FILE_VAR} is ignored: this is a release build");
        } else {
            match std::fs::read_to_string(&path) {
                Ok(text) if !text.trim().is_empty() => return Some(text.trim().to_string()),
                Ok(_) => log!("{COOKIES_FILE_VAR} is empty"),
                Err(e) => log!("can't read {COOKIES_FILE_VAR}: {}", e.kind()),
            }
        }
    }
    get_secret(SecretKey::YtCookies)
}

fn apply_startup_proxy_with(
    settings: &mut Settings,
    get_auth: impl FnOnce() -> Option<String>,
    set_auth: impl FnOnce(&str) -> Result<(), String>,
    save_settings: impl FnOnce(&Settings) -> Result<(), String>,
) {
    match featherplay_proxy::split_credentials(&settings.proxy) {
        Ok(None) => {
            featherplay_proxy::clear_custom();
        }
        Ok(Some((clean, Some(auth)))) => {
            // Legacy or hand-edited `settings.toml` with plaintext `user:pass@`:
            // move credentials into the OS credential store and scrub `settings.proxy`.
            let stored = match set_auth(&auth) {
                Ok(()) => true,
                Err(e) => {
                    log!("proxy: couldn't migrate credentials to the credential store: {e}");
                    false
                }
            };
            settings.proxy = clean.clone();
            if stored {
                match save_settings(settings) {
                    Ok(()) => {
                        log!(
                            "proxy: migrated credentials from settings.toml to the system credential store"
                        );
                    }
                    Err(e) => {
                        log!("proxy: migrated credentials, but saving settings.toml failed: {e}");
                    }
                }
            }
            match featherplay_proxy::combine_credentials(&clean, Some(&auth)) {
                Ok(combined) => {
                    if let Err(e) = featherplay_proxy::set_custom(&combined) {
                        log!("proxy: stored proxy setting ignored: {e}");
                    }
                }
                Err(e) => log!("proxy: stored proxy setting ignored: {e}"),
            }
        }
        Ok(Some((clean, None))) => {
            let auth = get_auth().filter(|a| !a.is_empty());
            let applied = match featherplay_proxy::combine_credentials(&clean, auth.as_deref()) {
                Ok(combined) => featherplay_proxy::set_custom(&combined),
                Err(e) => {
                    log!("proxy: stored credentials ignored ({e}); using proxy without auth");
                    featherplay_proxy::set_custom(&clean)
                }
            };
            if let Err(e) = applied {
                log!("proxy: stored proxy setting ignored: {e}");
            }
        }
        Err(e) => {
            log!("proxy: stored proxy setting ignored: {e}");
        }
    }
}

#[cfg(test)]
pub(super) static PROXY_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    struct CustomReset;
    impl Drop for CustomReset {
        fn drop(&mut self) {
            featherplay_proxy::clear_custom();
        }
    }

    #[test]
    fn startup_migrates_legacy_plaintext_proxy_credentials_to_store() {
        let _lock = PROXY_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _reset = CustomReset;

        let home = crate::test_home("proxy-migrate");
        let paths = Paths {
            config: home.join("config"),
            cache: home.join("cache"),
            state: home.join("state"),
        };
        let mut settings = Settings {
            proxy: "http://ada:s3cret%401@proxy.example:8080".into(),
            ..Default::default()
        };
        let stored = RefCell::new(None::<String>);

        apply_startup_proxy_with(
            &mut settings,
            || stored.borrow().clone(),
            |auth| {
                *stored.borrow_mut() = Some(auth.to_string());
                Ok(())
            },
            |s| s.save(&paths).map_err(|e| e.to_string()),
        );

        assert_eq!(settings.proxy, "http://proxy.example:8080");
        assert_eq!(stored.borrow().as_deref(), Some("ada:s3cret%401"));

        // `settings.toml` on disk must never contain the plaintext password.
        let on_disk = std::fs::read_to_string(paths.config.join("settings.toml")).unwrap();
        assert!(on_disk.contains("http://proxy.example:8080"), "{on_disk}");
        assert!(!on_disk.contains("s3cret"), "{on_disk}");
        assert!(!on_disk.contains("ada"), "{on_disk}");

        let active = featherplay_proxy::custom().expect("active proxy");
        assert!(active.has_auth());
        assert_eq!(active.to_string(), "http://proxy.example:8080");
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("ada"));

        // Next startup reads the credential-free settings.toml and combines with the store.
        let mut reloaded = Settings::load(&paths);
        assert_eq!(reloaded.proxy, "http://proxy.example:8080");
        featherplay_proxy::clear_custom();
        apply_startup_proxy_with(
            &mut reloaded,
            || stored.borrow().clone(),
            |_| panic!("should not write secret on clean startup"),
            |_| panic!("should not rewrite settings.toml on clean startup"),
        );
        let active = featherplay_proxy::custom().expect("active proxy after reload");
        assert!(active.has_auth());
        assert_eq!(active.to_string(), "http://proxy.example:8080");
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("ada"));
    }

    #[test]
    fn startup_migration_strips_in_memory_credentials_even_when_store_fails() {
        let _lock = PROXY_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _reset = CustomReset;

        let mut settings = Settings {
            proxy: "socks5://bob:hunter2@127.0.0.1:1080".into(),
            ..Default::default()
        };
        let saved = RefCell::new(false);

        apply_startup_proxy_with(
            &mut settings,
            || None,
            |_| Err("no keyring running".into()),
            |_| {
                *saved.borrow_mut() = true;
                Ok(())
            },
        );

        assert_eq!(settings.proxy, "socks5://127.0.0.1:1080");
        assert!(
            !*saved.borrow(),
            "don't overwrite settings.toml if migration failed"
        );
        let active = featherplay_proxy::custom().expect("active proxy for this run");
        assert!(active.has_auth());
        assert_eq!(active.to_string(), "socks5://127.0.0.1:1080");
    }
}
