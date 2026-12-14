//! End-to-end live timing harnesses across `featherplay-streams` and `featherplay-audio`
//! (manual only, ignored by default). Run with:
//! `FEATHERPLAY_HOME=<dev home> TIMING_OUT=<dir> cargo test --release -p featherplay-controller --test it -- timing:: --ignored --nocapture`

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use featherplay_audio::{AudioEngine, AudioEvent, StreamSource};
use featherplay_core::model::TrackId;
use featherplay_streams::{Sidecars, StreamResolver, YtDlpResolver};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn query(url: &str, key: &str) -> String {
    url.split_once('?')
        .map(|(_, q)| q)
        .unwrap_or_default()
        .split('&')
        .find_map(|p| p.strip_prefix(&format!("{key}=")))
        .unwrap_or_default()
        .to_string()
}

/// Prints each new connection reqwest opens (without its host) and the engine's own log
/// lines, so a request on a kept connection shows as one without a line before it.
struct NewConnections;

static NEW_CONNECTIONS: NewConnections = NewConnections;

/// The connections opened to stream servers so far.
static STREAM_CONNECTIONS: AtomicU32 = AtomicU32::new(0);

impl log::Log for NewConnections {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.target().starts_with("reqwest") || m.target().starts_with("featherplay")
    }
    fn log(&self, r: &log::Record) {
        let msg = r.args().to_string();
        if msg.starts_with("starting new connection") {
            if msg.contains(".googlevideo.com") {
                STREAM_CONNECTIONS.fetch_add(1, Ordering::Relaxed);
            }
            println!("  new connection");
        } else if r.target().starts_with("featherplay") {
            println!("  {msg}");
        }
    }
    fn flush(&self) {}
}

/// The rows of a `TIMING_STREAMS` file: `url, mime, length` and, for `timing_click`, the
/// track's id.
fn read_streams(path: &str) -> Vec<(StreamSource, String)> {
    std::fs::read_to_string(path)
        .expect("TIMING_STREAMS")
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 3).then(|| {
                let src = StreamSource {
                    url: f[0].into(),
                    mime: f[1].into(),
                    content_length: f[2].parse().ok(),
                    duration: None,
                    loudness_db: None,
                };
                (src, f.get(3).copied().unwrap_or_default().to_string())
            })
        })
        .collect()
}

/// `scheme://host` of a URL.
fn server(url: &str) -> &str {
    let host = url.find("://").map_or(0, |i| i + 3);
    let end = url[host..].find(['/', '?']).map_or(url.len(), |i| host + i);
    &url[..end]
}

/// The app's path end to end, on a null output: `YtDlpResolver::resolve` (the native
/// request, then yt-dlp's embedded client, then the TV fallback and its gate wait), then
/// `AudioEngine` load + play until `Started`.
/// Per track: a cold click; a click after a resolve ahead (`prefetch`); Next (`preload`).
/// `TIMING_COLD_ONLY=1` does the cold click alone (fewer requests; the others show 0).
/// One live resolve per `TIMING_IDS` entry; rows go to `{TIMING_OUT}/engine.csv`.
#[test]
#[ignore = "live: one yt-dlp resolve per TIMING_IDS entry"]
fn timing_engine() {
    // The resolver's and the engine's log lines (ads before a song, the first sound).
    let _ = log::set_logger(&NEW_CONNECTIONS);
    log::set_max_level(log::LevelFilter::Debug);
    let home = std::path::PathBuf::from(env("FEATHERPLAY_HOME").expect("set FEATHERPLAY_HOME"));
    let out = std::path::PathBuf::from(env("TIMING_OUT").expect("set TIMING_OUT"));
    let label = env("TIMING_LABEL").unwrap_or_else(|| "engine".into());
    let sidecars = env("FEATHERPLAY_SIDECARS_DIR")
        .map(Into::into)
        .unwrap_or_else(|| home.join("sidecars"));
    let resolver = YtDlpResolver::new(Sidecars { dir: sidecars });
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let tmp = home.join("tmp");
    // Load and play `src` on a fresh engine after `prep` ran on it; seconds to `Started`.
    let play = |src: &StreamSource, prep: &dyn Fn(&AudioEngine)| -> f64 {
        let engine = AudioEngine::new_null(tmp.clone());
        let events = engine.events();
        prep(&engine);
        let t = Instant::now();
        engine.load(src.clone(), Duration::ZERO);
        engine.play();
        loop {
            match events.recv_timeout(Duration::from_secs(20)) {
                Ok(AudioEvent::Started) => return t.elapsed().as_secs_f64(),
                Ok(AudioEvent::Error(e)) => panic!("{e}"),
                Ok(_) => {}
                Err(_) => panic!("no Started"),
            }
        }
    };
    let mut csv = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join("engine.csv"))
        .unwrap();
    if csv.metadata().unwrap().len() == 0 {
        writeln!(
            csv,
            "label,id,client,resolve_s,cold_started_s,cold_total_s,ahead_started_s,next_started_s"
        )
        .unwrap();
    }
    let ids: Vec<String> = env("TIMING_IDS")
        .map(|v| v.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default();
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            std::thread::sleep(Duration::from_secs(5));
        }
        // A cold click: resolve, load, play.
        let t = Instant::now();
        let s = rt
            .block_on(resolver.resolve(&TrackId(id.clone())))
            .expect("resolve");
        let resolve_s = t.elapsed().as_secs_f64();
        let via = resolver
            .take_fallback_reason(&TrackId(id.clone()))
            .map_or("native".into(), |e| format!("yt-dlp after: {e}"));
        let src = StreamSource {
            url: s.url.clone(),
            mime: s.mime.clone(),
            content_length: s.content_length,
            duration: None,
            loudness_db: None,
        };
        let cold = play(&src, &|_| {});
        let cold_total = t.elapsed().as_secs_f64();
        if env("TIMING_COLD_ONLY").is_some() {
            let row = format!(
                "{label},{id},{},{resolve_s:.3},{cold:.3},{cold_total:.3},0,0",
                query(&s.url, "c")
            );
            println!("{row} ({via})");
            writeln!(csv, "{row}").unwrap();
            continue;
        }
        // Clicked after a resolve ahead: the head is in memory.
        let ahead = play(&src, &|e| {
            e.prefetch(&src);
            std::thread::sleep(Duration::from_secs(2));
        });
        // Next: the player preloaded it while the one before played.
        let next = play(&src, &|e| {
            e.preload(src.clone());
            std::thread::sleep(Duration::from_secs(2));
        });
        let row = format!(
            "{label},{id},{},{resolve_s:.3},{cold:.3},{cold_total:.3},{ahead:.3},{next:.3}",
            query(&s.url, "c")
        );
        println!("{row} ({via})");
        writeln!(csv, "{row}").unwrap();
    }
}

/// Cold clicks as the app makes them, on a null output: an engine that's there already,
/// the stream's resolve, then load + play until `Started`, with the engine's own steps
/// (`FirstSound`) and the connections opened to stream servers on the way. The engine goes
/// at `Started`, which stops the download: one `Range` request per click.
///
/// - `TIMING_STREAMS` (as for `timing_start`, with the track's id as a fourth column):
///   streams resolved earlier. The first row is loaded once before the clicks and not
///   counted, as a process's first request also pays for DNS and the TLS library's start.
///   Each click says whether its stream is on the server most of these rows are on.
/// - `TIMING_PREPARED=n`: the next `n` rows are clicked `TIMING_GAP` ms (default 100) and
///   2 s after a prefetch, a hovered and a prepared start (two requests each).
/// - `TIMING_SAVED=n`: the next `n` rows are clicked cold without a resolve: a wait of
///   `TIMING_RESOLVE_MS` (default 400) stands in for it.
/// - `TIMING_IDS`: cold clicks with the player's resolve (`YtDlpResolver::resolve`, signed
///   out), one live resolve each.
/// - `TIMING_CONNECT=1`: at each cold click the engine opens a connection to that server
///   while the resolve runs (`AudioEngine::connect`), as the app does.
///
/// Rows go to `{TIMING_OUT}/click.csv`; a click that fails says why in its last column.
#[test]
#[ignore = "live: one Range request per click, and one resolve per TIMING_IDS entry"]
fn timing_click() {
    let _ = log::set_logger(&NEW_CONNECTIONS);
    log::set_max_level(log::LevelFilter::Debug);
    let home = std::path::PathBuf::from(env("FEATHERPLAY_HOME").expect("set FEATHERPLAY_HOME"));
    let out = std::path::PathBuf::from(env("TIMING_OUT").expect("set TIMING_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let label = env("TIMING_LABEL").unwrap_or_else(|| "click".into());
    let count = |name: &str| env(name).map_or(0, |n| n.parse::<usize>().unwrap());
    let millis =
        |name: &str, or: u64| Duration::from_millis(env(name).map_or(or, |ms| ms.parse().unwrap()));
    let gap = millis("TIMING_GAP", 100);
    let stand_in = millis("TIMING_RESOLVE_MS", 400);
    let connect = env("TIMING_CONNECT").is_some();
    let streams = read_streams(&env("TIMING_STREAMS").expect("set TIMING_STREAMS"));
    let servers: Vec<&str> = streams.iter().map(|(s, _)| server(&s.url)).collect();
    let likely = servers
        .iter()
        .copied()
        .max_by_key(|s| servers.iter().filter(|o| *o == s).count())
        .expect("a row in TIMING_STREAMS");
    let sidecars = Sidecars {
        dir: home.join("sidecars"),
    };
    let resolver = YtDlpResolver::new(sidecars);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let tmp = home.join("tmp");
    let mut csv = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join("click.csv"))
        .unwrap();
    if csv.metadata().unwrap().len() == 0 {
        writeln!(
            csv,
            "label,kind,id,likely_server,resolve_ms,click_to_sound_ms,\
             total,open,at_hand,decoder,fill,output,stream_connections,failed"
        )
        .unwrap();
    }
    // One click on a new engine, after `prep` ran on it: `stream` gives the stream (the
    // resolve, or one at hand), then load and play until `Started`.
    let mut click = |kind: &str,
                     id: &str,
                     prep: &dyn Fn(&AudioEngine),
                     stream: &dyn Fn() -> Result<StreamSource, String>| {
        let engine = AudioEngine::new_null(tmp.clone());
        let events = engine.events();
        prep(&engine);
        let before = STREAM_CONNECTIONS.load(Ordering::Relaxed);
        let t = Instant::now();
        if connect && matches!(kind, "saved" | "cold") {
            engine.connect(likely);
        }
        let started = stream().and_then(|src| {
            let resolved = t.elapsed();
            engine.load(src.clone(), Duration::ZERO);
            engine.play();
            loop {
                match events.recv_timeout(Duration::from_secs(20)) {
                    Ok(AudioEvent::Started) => break,
                    Ok(AudioEvent::Error(e)) => return Err(e),
                    Ok(_) => {}
                    Err(_) => return Err("no Started".into()),
                }
            }
            Ok((src, resolved, t.elapsed()))
        });
        let connections = STREAM_CONNECTIONS.load(Ordering::Relaxed) - before;
        let row = match started {
            Ok((src, resolved, sound)) => {
                let f = engine.first_sound().expect("first sound");
                format!(
                    "{label},{kind},{id},{},{},{},{},{},{},{},{},{},{connections},",
                    server(&src.url) == likely,
                    resolved.as_millis(),
                    sound.as_millis(),
                    f.total.as_millis(),
                    f.open.as_millis(),
                    f.at_hand,
                    f.decoder.as_millis(),
                    f.fill.as_millis(),
                    f.output.as_millis(),
                )
            }
            Err(e) => {
                // Without the URL an error may name.
                let why = e.split("http").next().unwrap_or_default().replace(',', ";");
                format!("{label},{kind},{id},,,,,,,,,,{connections},{}", why.trim())
            }
        };
        drop(engine);
        println!("{row}");
        writeln!(csv, "{row}").unwrap();
    };
    let mut rows = streams.iter();
    if let Some((src, id)) = rows.next() {
        click("first", id, &|_| {}, &|| Ok(src.clone()));
    }
    for (src, id) in rows.by_ref().take(count("TIMING_PREPARED")) {
        let ahead = |wait: Duration| {
            move |e: &AudioEngine| {
                e.prefetch(src);
                std::thread::sleep(wait);
            }
        };
        click("hovered", id, &ahead(gap), &|| Ok(src.clone()));
        click("prepared", id, &ahead(Duration::from_secs(2)), &|| {
            Ok(src.clone())
        });
    }
    for (src, id) in rows.by_ref().take(count("TIMING_SAVED")) {
        click("saved", id, &|_| {}, &|| {
            std::thread::sleep(stand_in);
            Ok(src.clone())
        });
    }
    let ids: Vec<String> = env("TIMING_IDS")
        .map(|v| v.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default();
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            // Spread the live resolves out a little.
            std::thread::sleep(Duration::from_secs(5));
        }
        click("cold", id, &|_| {}, &|| {
            let s = rt
                .block_on(resolver.resolve(&TrackId(id.clone())))
                .map_err(|e| format!("resolve: {e:?}"))?;
            Ok(StreamSource {
                url: s.url,
                mime: s.mime,
                content_length: s.content_length,
                duration: None,
                loudness_db: None,
            })
        });
    }
}
