//! Headless load-time harness: splits a track's time to first sound into stages. It resolves
//! with the yt-dlp sidecar, then opens and decodes the stream into nothing (no output
//! device). Run it by hand; every track costs one live resolve:
//!
//! ```text
//! FEATHERPLAY_HOME=<your dev home> \
//! TIMING_IDS=FZ_vOw0Q1gY,K0HSD_i2DvA TIMING_OUT=<a scratch folder> \
//! cargo test --release -p featherplay-audio --lib timing -- --ignored --nocapture
//! ```
//!
//! - `TIMING_XARGS`: yt-dlp `--extractor-args` for the resolve (default: the app's own).
//! - `TIMING_LABEL`: a label for the CSV rows.
//! - `TIMING_REUSE`: a `streams.tsv` written by an earlier run; skips resolving and only
//!   measures the HTTP and decoder stages on those (still valid) URLs.
//!
//! Rows are appended to `{TIMING_OUT}/stages.csv`; resolved streams to `streams.tsv` and
//! yt-dlp's stderr to `ytdlp-{id}-{label}.log` there. Stream URLs stay in `TIMING_OUT`.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::StreamSource;
use crate::decoder::Decoder;
use crate::head::{self, HeadCache};
use crate::http::ErrorSlot;
use crate::media::{Media, Opened};

struct Resolved {
    id: String,
    url: String,
    mime: String,
    clen: Option<u64>,
    available_at: Option<u64>,
    /// Seconds from spawning yt-dlp to: its first stderr line, its first `[youtube]` line,
    /// its first player request, exit.
    startup: f64,
    extract_start: f64,
    player_request: f64,
    total: f64,
    ads: String,
    /// Whether the video title and a first tag came back (the scrobbler's alternates).
    meta: String,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn resolve(home: &Path, out: &Path, id: &str, xargs: Option<&str>, label: &str) -> Resolved {
    let sidecars = env("FEATHERPLAY_SIDECARS_DIR")
        .map(Into::into)
        .unwrap_or_else(|| home.join("sidecars"));
    let deno = sidecars.join(format!("deno{}", std::env::consts::EXE_SUFFIX));
    let mut cmd = Command::new(sidecars.join(format!("yt-dlp{}", std::env::consts::EXE_SUFFIX)));
    // As the app asks for 140 (`ytdlp_formats` in the streams crate): a video with several audio tracks names it
    // `140-N`, and `ba` takes the original track among them.
    cmd.env("DENO_DIR", home.join("deno-dir"))
        .args(["--ignore-config", "--no-playlist", "-v", "-J", "-f"])
        .arg("ba[format_id~='^140(-[0-9]+)?$']")
        .arg("--cache-dir")
        .arg(home.join("yt-dlp-cache"))
        .arg("--js-runtimes")
        .arg(format!("deno:{}", deno.display()));
    if let Some(x) = xargs {
        cmd.arg("--extractor-args").arg(x);
    }
    // The app's resolves go through the same proxy (`YtDlpResolver::command`).
    if let Some(p) = featherplay_proxy::for_url(featherplay_proxy::YOUTUBE)
        && let Some(arg) = p.argument()
    {
        cmd.arg("--proxy").arg(arg);
    }
    cmd.arg(format!("https://music.youtube.com/watch?v={id}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let t0 = Instant::now();
    let mut child = cmd.spawn().expect("spawn yt-dlp");
    let stderr = child.stderr.take().unwrap();
    let lines = std::thread::spawn(move || {
        BufReader::new(stderr)
            .lines()
            .map_while(Result::ok)
            .map(|l| (t0.elapsed().as_secs_f64(), l))
            .collect::<Vec<_>>()
    });
    let mut stdout = String::new();
    std::io::Read::read_to_string(child.stdout.as_mut().unwrap(), &mut stdout).unwrap();
    let status = child.wait().unwrap();
    let total = t0.elapsed().as_secs_f64();
    let lines = lines.join().unwrap();
    let log: String = lines
        .iter()
        .map(|(t, l)| format!("[{t:7.3}] {l}\n"))
        .collect();
    std::fs::write(out.join(format!("ytdlp-{id}-{label}.log")), log).unwrap();
    assert!(status.success(), "{id}: yt-dlp failed, see the log");
    let at = |p: &dyn Fn(&str) -> bool| lines.iter().find(|(_, l)| p(l)).map_or(total, |l| l.0);
    let ads = lines
        .iter()
        .filter(|(_, l)| l.contains("Detected a"))
        .map(|(_, l)| l.rsplit(": ").next().unwrap_or_default().to_string())
        .collect::<Vec<_>>()
        .join("; ");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("yt-dlp JSON");
    let url = v["url"]
        .as_str()
        .filter(|u| u.starts_with("https://"))
        .expect("stream URL")
        .to_string();
    let mime = match v["ext"].as_str() {
        Some("webm") => "audio/webm",
        _ => "audio/mp4",
    }
    .to_string();
    let clen = v["filesize"]
        .as_u64()
        .or_else(|| query(&url, "clen").parse().ok());
    let available_at = v["available_at"].as_u64();
    let non_empty = |v: &serde_json::Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    Resolved {
        id: id.into(),
        url,
        mime,
        clen,
        available_at,
        startup: lines.first().map_or(total, |l| l.0),
        extract_start: at(&|l| l.starts_with("[youtube]")),
        player_request: at(&|l| l.contains("player API JSON")),
        total,
        ads,
        meta: format!(
            "title={} tag={}",
            non_empty(&v["title"]),
            non_empty(&v["tags"][0])
        ),
    }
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

fn source(s: &Resolved) -> StreamSource {
    StreamSource {
        url: s.url.clone(),
        mime: s.mime.clone(),
        content_length: s.clen,
        duration: None,
        loudness_db: None,
    }
}

/// Seconds to: the first chunk's headers (open), the decoder, the first sample, 5 s of
/// audio decoded. With `heads` holding the URL, open needs no request.
fn decode(
    rt: &tokio::runtime::Runtime,
    tmp: &Path,
    s: &Resolved,
    heads: &HeadCache,
) -> (f64, f64, f64, f64) {
    let client = featherplay_proxy::client().build().unwrap();
    let t = Instant::now();
    let Opened {
        media, len, cancel, ..
    } = Media::open(
        &source(s),
        rt.handle(),
        &client,
        tmp,
        heads,
        ErrorSlot::default(),
    )
    .expect("open");
    let open = t.elapsed().as_secs_f64();
    let mut dec = Decoder::open(media, len, &s.mime).expect("decoder");
    let probe = t.elapsed().as_secs_f64();
    dec.next().expect("a first sample");
    let first = t.elapsed().as_secs_f64();
    let want = 5 * dec.sample_rate().get() as usize * dec.channels().get() as usize;
    for _ in 0..want {
        if dec.next().is_none() {
            break;
        }
    }
    let five = t.elapsed().as_secs_f64();
    drop(dec);
    if let Some(c) = cancel {
        c();
    }
    (open, probe, first, five)
}

/// Seconds for the whole file in sequential 1 MiB `Range` requests, as the engine fetches it.
async fn full_download(url: &str) -> (f64, u64) {
    let client = featherplay_proxy::client().build().unwrap();
    let t = Instant::now();
    let mut pos = 0u64;
    let mut total = None;
    loop {
        let r = client
            .get(url)
            .header(
                "Range",
                format!("bytes={pos}-{}", pos + crate::http::CHUNK - 1),
            )
            .send()
            .await
            .expect("range request");
        assert!(r.status().is_success(), "HTTP {}", r.status());
        if total.is_none() {
            total = r
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit('/').next()?.parse::<u64>().ok());
        }
        pos += r.bytes().await.expect("body").len() as u64;
        if total.is_none_or(|t| pos >= t) {
            break;
        }
    }
    (t.elapsed().as_secs_f64(), pos)
}

async fn status_now(url: &str) -> u16 {
    featherplay_proxy::client()
        .build()
        .unwrap()
        .get(url)
        .header("Range", "bytes=0-1023")
        .send()
        .await
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
}

/// Waits until `available_at` + `margin` and returns the status then; on a 403, tries again
/// 0.5 s and 1 s later. Returns (seconds waited, margin that worked, statuses).
fn gate(rt: &tokio::runtime::Runtime, r: &Resolved, margin: f64) -> (f64, f64, String) {
    let t = Instant::now();
    let Some(at) = r.available_at else {
        return (0.0, 0.0, String::new());
    };
    let mut statuses = Vec::new();
    for m in [margin, margin + 0.5, margin + 1.0] {
        let left = at as f64 + m - unix_now();
        if left > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(left));
        }
        let st = rt.block_on(status_now(&r.url));
        statuses.push(format!("{st}@{m:+.1}"));
        if st == 206 {
            return (t.elapsed().as_secs_f64(), m, statuses.join(" "));
        }
    }
    (t.elapsed().as_secs_f64(), f64::NAN, statuses.join(" "))
}

fn read_reuse(path: &Path) -> Vec<Resolved> {
    std::fs::read_to_string(path)
        .expect("TIMING_REUSE")
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 5).then(|| Resolved {
                id: f[0].into(),
                url: f[1].into(),
                mime: f[2].into(),
                clen: f[3].parse().ok(),
                available_at: f[4].parse().ok(),
                startup: 0.0,
                extract_start: 0.0,
                player_request: 0.0,
                total: 0.0,
                ads: String::new(),
                meta: String::new(),
            })
        })
        .collect()
}

#[test]
#[ignore = "live: one yt-dlp resolve per TIMING_IDS entry (none with TIMING_REUSE)"]
fn timing() {
    let home = std::path::PathBuf::from(env("FEATHERPLAY_HOME").expect("set FEATHERPLAY_HOME"));
    let out = std::path::PathBuf::from(env("TIMING_OUT").expect("set TIMING_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let tmp = home.join("tmp");
    let label = env("TIMING_LABEL").unwrap_or_else(|| "run".into());
    let xargs = env("TIMING_XARGS");
    // How long past `available_at` the first try goes (the app's margin).
    let margin: f64 = env("TIMING_MARGIN").map_or(0.2, |m| m.parse().unwrap());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let ids: Vec<String> = env("TIMING_IDS")
        .map(|v| v.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default();
    let mut csv = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join("stages2.csv"))
        .unwrap();
    if csv.metadata().unwrap().len() == 0 {
        writeln!(
            csv,
            "label,id,xargs,c,startup_s,extract_start_s,player_request_s,ytdlp_total_s,ads,\
             available_in_s,status_at_resolve,gate_wait_s,gate_margin_s,gate_statuses,\
             open_s,probe_s,first_sample_s,five_s_decoded_s,head_fetch_s,head_first_sample_s,\
             full_download_s,bytes,meta"
        )
        .unwrap();
    }
    let reused: Option<Vec<Resolved>> = env("TIMING_REUSE").map(|p| read_reuse(Path::new(&p)));
    let fresh = reused.is_none();
    let tracks: Box<dyn Iterator<Item = Resolved>> = match reused {
        Some(v) => Box::new(v.into_iter()),
        None => Box::new(ids.iter().enumerate().map(|(i, id)| {
            if i > 0 {
                // Spread the live resolves out a little.
                std::thread::sleep(Duration::from_secs(5));
            }
            let r = resolve(&home, &out, id, xargs.as_deref(), &label);
            let mut tsv = OpenOptions::new()
                .create(true)
                .append(true)
                .open(out.join("streams.tsv"))
                .unwrap();
            writeln!(
                tsv,
                "{}\t{}\t{}\t{}\t{}\t{label}",
                r.id,
                r.url,
                r.mime,
                r.clen.map(|c| c.to_string()).unwrap_or_default(),
                r.available_at.map(|c| c.to_string()).unwrap_or_default()
            )
            .unwrap();
            r
        })),
    };
    for r in tracks {
        let available_in = r.available_at.map_or(0.0, |a| a as f64 - unix_now());
        let early = if fresh {
            rt.block_on(status_now(&r.url))
        } else {
            0
        };
        let (gate_wait, gate_margin, statuses) = if fresh {
            gate(&rt, &r, margin)
        } else {
            (0.0, 0.0, String::new())
        };
        let cold = HeadCache::default();
        let (open, probe, first, five) = decode(&rt, &tmp, &r, &cold);
        // The same stream with its head fetched ahead, as after a pre-resolve.
        let heads = HeadCache::default();
        let t = Instant::now();
        head::prefetch(
            &heads,
            rt.handle(),
            &featherplay_proxy::client().build().unwrap(),
            r.url.clone(),
            |_| {},
        );
        while heads.get(&r.url).is_none() {
            assert!(t.elapsed() < Duration::from_secs(10), "no head");
            std::thread::sleep(Duration::from_millis(5));
        }
        let head_fetch = t.elapsed().as_secs_f64();
        let (_, _, head_first, _) = decode(&rt, &tmp, &r, &heads);
        let (full, bytes) = rt.block_on(full_download(&r.url));
        let row = format!(
            "{label},{},{},{},{:.3},{:.3},{:.3},{:.3},{},{available_in:.1},{early},\
             {gate_wait:.3},{gate_margin:.1},{statuses},{open:.3},{probe:.3},{first:.3},\
             {five:.3},{head_fetch:.3},{head_first:.3},{full:.3},{bytes},{}",
            r.id,
            xargs.as_deref().unwrap_or("default").replace(',', "+"),
            query(&r.url, "c"),
            r.startup,
            r.extract_start,
            r.player_request,
            r.total,
            r.ads.replace(',', " "),
            r.meta,
        );
        println!("{row}");
        writeln!(csv, "{row}").unwrap();
    }
}

/// Prints each new connection reqwest opens (without its host) and the engine's own log
/// lines, so a request on a kept connection shows as one without a line before it.
struct NewConnections;

static NEW_CONNECTIONS: NewConnections = NewConnections;

impl log::Log for NewConnections {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.target().starts_with("reqwest") || m.target().starts_with("featherplay")
    }
    fn log(&self, r: &log::Record) {
        let msg = r.args().to_string();
        if msg.starts_with("starting new connection") {
            println!("  new connection");
        } else if r.target().starts_with("featherplay") {
            println!("  {msg}");
        }
    }
    fn flush(&self) {}
}

/// The rows of a `TIMING_STREAMS` file: `url, mime, length`.
fn read_streams(path: &str) -> Vec<StreamSource> {
    std::fs::read_to_string(path)
        .expect("TIMING_STREAMS")
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 3).then(|| StreamSource {
                url: f[0].into(),
                mime: f[1].into(),
                content_length: f[2].parse().ok(),
                duration: None,
                loudness_db: None,
            })
        })
        .collect()
}

/// The engine's own time from `load` to `Started`, step by step (`FirstSound`), on streams
/// already resolved: no resolve. `TIMING_STREAMS` is a TSV of `url, mime, length` rows
/// (e.g. from the app's `streams.json`). Per stream, a few `Range` requests: the first
/// response's headers on a new connection and again on the same one, then the engine's
/// cold load, the same stream again on that engine, a load after a prefetch, and one
/// `TIMING_GAP` ms (default 100) after a prefetch, while its head is on its way.
/// `TIMING_DEVICE=1` plays on the default device at volume 0 instead of the null output.
/// `TIMING_IDLE=30,90` also times a request on a connection left idle that many seconds
/// (first stream only). Rows go to `{TIMING_OUT}/start.csv`.
#[test]
#[ignore = "live: a few Range requests per TIMING_STREAMS row"]
fn timing_start() {
    use crate::engine::FirstSound;

    let _ = log::set_logger(&NEW_CONNECTIONS);
    log::set_max_level(log::LevelFilter::Debug);
    let out = std::path::PathBuf::from(env("TIMING_OUT").expect("set TIMING_OUT"));
    let tmp = out.join("tmp");
    let label = env("TIMING_LABEL").unwrap_or_else(|| "start".into());
    let device = env("TIMING_DEVICE").is_some();
    let streams: Vec<StreamSource> =
        read_streams(&env("TIMING_STREAMS").expect("set TIMING_STREAMS"));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    // Seconds to the headers of a first-chunk request on `client`. The body is read to its
    // end, so the connection goes back to the pool (a response dropped early closes it).
    let headers = |client: &reqwest::Client, url: &str| -> f64 {
        let t = Instant::now();
        let r = rt
            .block_on(crate::http::get_range(client, url, 0, crate::http::CHUNK))
            .expect("range request");
        let s = t.elapsed().as_secs_f64();
        rt.block_on(r.bytes()).expect("body");
        s
    };
    let engine = || {
        if device {
            let e = crate::AudioEngine::new(None, tmp.clone()).expect("engine");
            e.set_volume(0.0);
            e
        } else {
            crate::AudioEngine::new_null(tmp.clone())
        }
    };
    let play = |e: &crate::AudioEngine, src: &StreamSource| -> FirstSound {
        let events = e.events();
        e.load(src.clone(), Duration::ZERO);
        e.play();
        loop {
            match events.recv_timeout(Duration::from_secs(20)) {
                Ok(crate::AudioEvent::Started) => break,
                Ok(crate::AudioEvent::Error(err)) => panic!("{err}"),
                Ok(other) => println!("  event {other:?}"),
                Err(_) => panic!("no Started"),
            }
        }
        e.first_sound().expect("first sound")
    };
    let ms = |s: f64| (s * 1000.0).round();
    let fs = |f: &FirstSound| {
        format!(
            "{},{},{},{},{},{}",
            f.total.as_millis(),
            f.open.as_millis(),
            f.at_hand,
            f.decoder.as_millis(),
            f.fill.as_millis(),
            f.output.as_millis()
        )
    };
    let mut csv = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join("start.csv"))
        .unwrap();
    if csv.metadata().unwrap().len() == 0 {
        writeln!(
            csv,
            "label,stream,mime,device,cold_headers_ms,warm_headers_ms,\
             cold_total,cold_open,cold_at_hand,cold_decoder,cold_fill,cold_output,\
             again_total,again_open,again_at_hand,again_decoder,again_fill,again_output,\
             ahead_total,ahead_open,ahead_at_hand,ahead_decoder,ahead_fill,ahead_output,\
             way_total,way_open,way_at_hand,way_decoder,way_fill,way_output"
        )
        .unwrap();
    }
    let gap = Duration::from_millis(env("TIMING_GAP").map_or(100, |g| g.parse().unwrap()));
    for (i, src) in streams.iter().enumerate() {
        let client = crate::http::stream_client(crate::http::READ_TIMEOUT).unwrap();
        println!(" stream {i}: a request on a new client");
        let cold = headers(&client, &src.url);
        println!(" the same again");
        let warm = headers(&client, &src.url);
        // A cold click: a new engine, so a new connection.
        println!(" a new engine's load");
        let e = engine();
        let c = play(&e, src);
        // Time for the whole download, whose last connection then waits in the pool.
        std::thread::sleep(Duration::from_secs(3));
        // The same stream again on that engine, its connection warm (a jump back). The
        // stopped voice's head isn't kept, so this opens with a request.
        println!(" the same load again");
        let again = play(&e, src);
        drop(e);
        // Resolved ahead: its head was fetched before the click.
        println!(" a new engine's prefetch, then its load");
        let e = engine();
        e.prefetch(src);
        std::thread::sleep(Duration::from_secs(2));
        let a = play(&e, src);
        drop(e);
        // Clicked just after its resolve ahead: its head is on its way.
        println!(" a new engine's prefetch, then its load {gap:?} later");
        let e = engine();
        e.prefetch(src);
        std::thread::sleep(gap);
        let on_its_way = play(&e, src);
        drop(e);
        let row = format!(
            "{label},{i},{},{device},{},{},{},{},{},{}",
            src.mime.split(';').next().unwrap_or_default(),
            ms(cold),
            ms(warm),
            fs(&c),
            fs(&again),
            fs(&a),
            fs(&on_its_way),
        );
        println!("{row}");
        writeln!(csv, "{row}").unwrap();
    }
    if let (Some(idle), Some(src)) = (env("TIMING_IDLE"), streams.first()) {
        // A pool that never drops idle connections itself: what the server keeps.
        let client = featherplay_proxy::client()
            .pool_idle_timeout(None)
            .build()
            .unwrap();
        for secs in idle.split(',').filter_map(|s| s.trim().parse::<u64>().ok()) {
            println!("  request, then idle {secs} s");
            let first = headers(&client, &src.url);
            std::thread::sleep(Duration::from_secs(secs));
            println!("  request after idle {secs} s");
            let after = headers(&client, &src.url);
            let row = format!(
                "idle {secs} s: first {} ms, after {} ms",
                ms(first),
                ms(after)
            );
            println!("{row}");
            writeln!(csv, "# {label} {row}").unwrap();
        }
    }
}
