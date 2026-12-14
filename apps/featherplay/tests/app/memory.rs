//! Private memory over the user's session at 4K 150 %, on the offscreen platform with art on
//! every cover and a Home as big as a real one (`big_fixtures`: every shelf twice, four times
//! the cards, each with its own cover): Home scrolled to its end, a long playlist, Related,
//! Now playing on the cover's field (its bank of rows for the 4K page, round the Up next card
//! too), the full lyrics view, back to Home, then minimised while the songs go on.
//!
//! The offscreen window keeps two buffers of the whole window (what's drawn and what the
//! screen shows, 31.6 MB each at 4K) where the app's has one (softbuffer's DIB section, which
//! counts as private memory too), so the ceilings take one buffer off.
//!
//! On Linux private memory is the resident anonymous memory (`platform::memory`), and the
//! budget is the same. There the app's window buffer is shared with the display server
//! (Wayland's shared memory, or X11's MIT-SHM where it has it), which doesn't count, so the
//! app's own figure is a buffer lower than this one.
//!
//! `steps` (ignored) prints the private bytes after each step.

use std::path::{Path, PathBuf};

use crate::support::{click_tab, frames, private_mb, rss_mb, scene_at, settle_in_frames, sweep};
use featherplay::snapshot::Scene;
use featherplay::ui::{HomeData, LyricsData, NowPlayingData, Theme};
use serde_json::Value;
use slint::{ComponentHandle, LogicalPosition, Model};

const W: u32 = 3840;
const H: u32 = 2160;
const SCALE: f32 = 1.5;
const WIDTH: f32 = W as f32 / SCALE;
/// The offscreen window's second whole-window buffer, MB (see the module's note).
const SECOND_BUFFER_MB: f64 = (W * H * 4) as f64 / 1048576.0;

/// Each recorded shelf this many times, and each shelf's cards this many times.
const SHELF_COPIES: usize = 2;
const CARD_COPIES: usize = 4;

/// The budget while playing: 150 MB private.
const PLAYING_MB: f64 = 150.0;
/// Minimised, the window shows nothing: the covers and the renderer's caches and buffer go.
const MINIMISED_MB: f64 = 80.0;

/// The recorded fixtures with a Home as big as a real one, written once: every shelf
/// `SHELF_COPIES` times and its cards `CARD_COPIES` times, each copy with its own ids and
/// thumbnail URLs (so its own decoded cover, as on a real Home).
pub(crate) fn big_fixtures() -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/ytm/tests/fixtures");
    // Named for this version of `grow`: tests in parallel processes share it, each file written
    // once (to a file of its own, then renamed) and never changed after.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fixtures-big-home-1");
    std::fs::create_dir_all(&dir).expect("fixtures dir");
    let put = |name: &std::ffi::OsStr, bytes: &[u8]| {
        let path = dir.join(name);
        if path.is_file() {
            return;
        }
        let tmp = dir.join(format!("{}.{}", name.to_string_lossy(), std::process::id()));
        std::fs::write(&tmp, bytes).expect("write fixture");
        if std::fs::rename(&tmp, &path).is_err() {
            // Another test wrote it first.
            let _ = std::fs::remove_file(&tmp);
            assert!(path.is_file(), "fixture {} not written", path.display());
        }
    };
    for entry in std::fs::read_dir(&src).expect("fixtures") {
        let path = entry.expect("entry").path();
        let name = path.file_name().expect("name").to_owned();
        if path.extension().is_some_and(|e| e == "json") && name != "home.json" {
            put(&name, &std::fs::read(&path).expect("fixture"));
        }
    }
    let raw = std::fs::read_to_string(src.join("home.json")).expect("home.json");
    let mut pages: Value = serde_json::from_str(&raw).expect("home json");
    grow(&mut pages);
    put(
        std::ffi::OsStr::new("home.json"),
        pages.to_string().as_bytes(),
    );
    dir
}

/// Copies of shelves and of their cards, in place.
fn grow(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                let list = match key.as_str() {
                    "sectionListRenderer" | "sectionListContinuation" => Some(SHELF_COPIES),
                    "musicCarouselShelfRenderer" => Some(CARD_COPIES),
                    _ => None,
                };
                if let Some(copies) = list
                    && let Some(Value::Array(items)) = child.get_mut("contents")
                {
                    let one: Vec<Value> = std::mem::take(items);
                    for k in 0..copies {
                        items.extend(one.iter().map(|i| copy_of(i, k)));
                    }
                }
                grow(child);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(grow),
        _ => {}
    }
}

/// `v` with its URLs and ids made its own for copy `k` (copy 0 is the original).
fn copy_of(v: &Value, k: usize) -> Value {
    if k == 0 {
        return v.clone();
    }
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, child)| {
                    let child = match (key.as_str(), child) {
                        ("videoId" | "browseId" | "playlistId", Value::String(s)) => {
                            Value::String(format!("{s}x{k}"))
                        }
                        _ => copy_of(child, k),
                    };
                    (key.clone(), child)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(|i| copy_of(i, k)).collect()),
        Value::String(s) if s.starts_with("http") => Value::String(format!("{s}#copy{k}")),
        other => other.clone(),
    }
}

/// The scene on the big fixtures, playing with sound, Home open, 4K at 150 %, Up next open,
/// motion on, the clock frozen.
fn scene() -> Scene {
    let dir = big_fixtures();
    // SAFETY: set before the scene starts any other thread.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURES_DIR", dir) };
    scene_at(W, H, SCALE, "home", true)
}

/// Home's cards: how many there are, how many show their art, and its decoded bytes.
fn home_art(ui: &featherplay::ui::AppWindow) -> (usize, usize, u64) {
    let d = ui.global::<HomeData>();
    let (mut cards, mut with, mut bytes) = (0, 0, 0u64);
    for s in d.get_shelves().iter() {
        for c in s.items.iter() {
            let z = c.cover.size();
            cards += 1;
            with += usize::from(z.width > 0);
            bytes += u64::from(z.width) * u64::from(z.height) * 4;
        }
    }
    (cards, with, bytes)
}

/// Down to the end of Home, where the next page of shelves loads, and back up.
fn whole_home(scene: &Scene) {
    let w = scene.ui.window();
    let at = LogicalPosition::new(1024.0, 600.0);
    sweep(w, at);
    scene.ui.global::<HomeData>().invoke_near_end();
    scene.settle();
    sweep(w, at);
    scene.settle();
}

/// The window minimised, or shown again, as the app's WM_SIZE hook reports it.
fn minimise(scene: &Scene, minimised: bool) {
    scene.ui.window().set_minimized(minimised);
    featherplay::memory::hidden(&scene.ctx, minimised);
    scene.settle();
}

/// Private MB after each step of the session, less the offscreen window's second buffer.
fn session(log: bool) -> Vec<(&'static str, f64)> {
    let s = session_steps();
    if log {
        for (label, (private, rss)) in s.iter() {
            println!(
                "{label:>12}: {private:7.1} MB private, {rss:7.1} MB resident (one window buffer off)"
            );
            diag::report(label);
        }
    }
    s.iter().map(|(l, (p, _))| (*l, *p)).collect()
}

/// Private and resident MB after each step, both less the offscreen window's second buffer.
fn session_steps() -> Vec<(&'static str, (f64, f64))> {
    let mut out = Vec::new();
    let mut note = |label: &'static str| {
        out.push((
            label,
            (private_mb() - SECOND_BUFFER_MB, rss_mb() - SECOND_BUFFER_MB),
        ));
    };
    let scene = scene();
    let ui = &scene.ui;
    let w = ui.window();
    let at = LogicalPosition::new(1024.0, 600.0);
    whole_home(&scene);
    {
        let (cards, with, bytes) = home_art(ui);
        println!(
            "Home: {} shelves, {cards} cards, {with} with art, {:.1} MB of it",
            ui.global::<HomeData>().get_shelves().row_count(),
            bytes as f64 / 1048576.0
        );
    }
    note("home");

    scene.open("playlist").expect("playlist");
    scene.settle();
    frames(w, 30, |_| {});
    sweep(w, at);
    scene.settle();
    note("playlist");

    click_tab(ui, WIDTH, 1);
    scene.settle();
    frames(w, 60, |_| {});
    note("related");

    // Now playing on the cover's field: its bank of rows made and drawn.
    scene.open("now-playing").expect("now playing");
    settle_in_frames(&scene);
    frames(w, 120, |_| {});
    let picture = ui.global::<NowPlayingData>().get_backdrop().size();
    assert!(picture.width > 0, "no picture of the cover's field");
    println!("the field's rows: {}x{}", picture.width, picture.height);
    note("field");

    let lyrics = ui.global::<LyricsData>();
    lyrics.invoke_toggle_view();
    settle_in_frames(&scene);
    frames(w, 120, |_| {});
    note("lyrics");

    lyrics.invoke_toggle_view();
    scene.settle();
    click_tab(ui, WIDTH, 0);
    scene.open("home").expect("home");
    scene.settle();
    frames(w, 120, |_| {});
    note("home again");

    minimise(&scene, true);
    // Frames asked for while minimised draw nothing (and so bring nothing back).
    frames(w, 30, |_| {});
    note("minimised");

    // Songs go on while it's minimised.
    for t in 0..6 {
        scene.play_track(false, t).expect("track");
        scene.settle();
        frames(w, 30, |_| {});
    }
    note("6 songs on");
    out
}

#[test]
fn a_4k_session_stays_within_the_memory_budget() {
    let s = session(false);
    let summary: Vec<String> = s.iter().map(|(l, mb)| format!("{l} {mb:.0}")).collect();
    println!("private MB (one window buffer): {}", summary.join(", "));
    for (label, mb) in &s {
        let ceiling = match *label {
            "minimised" | "6 songs on" => MINIMISED_MB,
            _ => PLAYING_MB,
        };
        assert!(
            *mb <= ceiling,
            "{label}: {mb:.1} MB private, over {ceiling} ({})",
            summary.join(", ")
        );
    }
}

/// What was asked of the app in a long sitting doesn't keep adding up: this walks the same
/// pages and songs over and over (a whole sitting's worth of navigation and track changes)
/// and checks the memory after the tenth round is no higher than after the second. A cache
/// that only grows (a page's rows, an artist's photo, a track remembered once, the renderer's
/// layers) would show up here as a rise round after round; the shapes that hold a bounded
/// amount settle by the second. The session test above shows the size of one screen; this one
/// shows that using it for hours doesn't move it.
///
/// It needs the same big Home and holds the same offscreen window, so it runs alone with the
/// other measurements (`.config/nextest.toml`).
const ROUNDS: usize = 10;
/// What the tenth round may be above the second, MB. Generous: the caches settle rather than
/// stop, and a leak of one small thing a song (a track's metadata, a layer) is what this
/// catches over eight more rounds.
const DRIFT_MB: f64 = 24.0;

/// One round of the sitting: Home scrolled to its end and back, a playlist, Related, Now
/// playing with its field and lyrics, back Home, then a dozen songs.
fn a_round(scene: &Scene) {
    let ui = &scene.ui;
    let w = ui.window();
    whole_home(scene);
    scene.open("playlist").expect("playlist");
    scene.settle();
    frames(w, 20, |_| {});
    click_tab(ui, WIDTH, 1);
    scene.settle();
    frames(w, 20, |_| {});
    scene.open("now-playing").expect("now playing");
    settle_in_frames(scene);
    frames(w, 30, |_| {});
    ui.global::<LyricsData>().invoke_toggle_view();
    settle_in_frames(scene);
    frames(w, 30, |_| {});
    ui.global::<LyricsData>().invoke_toggle_view();
    scene.settle();
    click_tab(ui, WIDTH, 0);
    scene.open("home").expect("home");
    scene.settle();
    frames(w, 30, |_| {});
    for t in 0..12 {
        scene.play_track(false, t).expect("track");
        scene.settle();
        frames(w, 10, |_| {});
    }
}

#[test]
fn a_long_sitting_does_not_keep_growing() {
    let scene = scene();
    let mut after_second = 0.0;
    for round in 0..ROUNDS {
        a_round(&scene);
        // Settled first: what a round leaves on its way out has to land before it's counted.
        scene.settle_threads();
        frames(scene.ui.window(), 10, |_| {});
        let mb = private_mb();
        println!("round {round}: {mb:.1} MB private");
        if round == 1 {
            after_second = mb;
        }
    }
    let last = private_mb();
    let drift = last - after_second;
    assert!(
        drift <= DRIFT_MB,
        "{ROUNDS} rounds grew private memory {drift:.1} MB ({after_second:.1} after the second, {last:.1} after the last), over {DRIFT_MB}"
    );
}

#[test]
fn a_pages_covers_go_while_it_is_not_shown_and_come_back() {
    let scene = scene();
    let ui = &scene.ui;
    let w = ui.window();
    whole_home(&scene);
    let (cards, shown, _) = home_art(ui);
    assert!(
        shown * 2 > cards,
        "only {shown} of Home's {cards} cards have art"
    );

    scene.open("playlist").expect("playlist");
    scene.settle();
    assert_eq!(home_art(ui).1, 0, "Home's covers stayed after leaving it");
    scene.open("home").expect("home");
    scene.settle();
    assert_eq!(home_art(ui).1, shown, "Home's covers didn't all come back");

    let home_bytes = home_art(ui).2 as usize;
    minimise(&scene, true);
    // The shown page's decoded covers stay in memory, for the restore (this Home fills the
    // cache on its own, so nothing else is left in it to go), and its cards keep those, no
    // more, so the first frame back draws them.
    let kept = scene.ctx.covers.cached_bytes();
    assert!(
        kept > 0 && kept <= home_bytes,
        "{kept} bytes of covers kept while minimised, Home's are {home_bytes}"
    );
    // Each picture once: cards may share one.
    let mut seen = std::collections::HashSet::new();
    let held: usize = ui
        .global::<HomeData>()
        .get_shelves()
        .iter()
        .flat_map(|s| s.items.iter().collect::<Vec<_>>())
        .filter_map(|c| c.cover.to_rgba8())
        .filter(|p| seen.insert(p.as_bytes().as_ptr() as usize))
        .map(|p| p.as_bytes().len())
        .sum();
    assert!(
        !seen.is_empty() && held <= kept,
        "Home's cards hold {held} bytes of covers while minimised, the cache {kept}"
    );
    let drawn: u64 = frames(w, 10, |_| {}).iter().map(|f| f.damaged).sum();
    assert_eq!(drawn, 0, "frames were drawn while minimised");

    minimise(&scene, false);
    assert_eq!(
        home_art(ui).1,
        shown,
        "Home's covers didn't come back on restore"
    );
    let first = frames(w, 1, |_| {});
    assert_eq!(
        first[0].damaged,
        u64::from(W) * u64::from(H),
        "the first frame after the restore didn't paint the whole window"
    );
}

/// Now playing's glow is a shadow in the accent, which crossfades to each new cover's colour
/// a frame at a time. The renderer kept a blurred image of the glow for every colour it was
/// drawn in, the last 16 of them (~26 MB at 1600x1000 at 150 %, measured 2026-11-08); its
/// colourless mask is kept once now, whatever the colour.
#[test]
fn the_glow_fading_through_colours_keeps_one_image_of_it() {
    let scene = scene();
    scene.open("now-playing").expect("now playing");
    scene.settle();
    let w = scene.ui.window();
    let theme = scene.ui.global::<Theme>();
    theme.set_follow(true);
    theme.set_follow_neutral(false);
    frames(w, 10, |_| {});
    let before = private_mb();
    for i in 0..24u8 {
        theme.set_follow_accent(slint::Color::from_rgb_u8(60 + i * 7, 120, 220 - i * 6));
        frames(w, 1, |_| {});
    }
    let grew = private_mb() - before;
    assert!(
        grew < 8.0,
        "24 frames of the glow's colour fade took {grew:.1} MB more private memory"
    );
}

/// While hidden past `KEEP_FOR_RESTORE`, Slint's item tree must not keep stale references to the
/// released `NowPlayingData.backdrop` or cleared shelf covers inside hidden (`visible: false`)
/// or parked `Image` property bindings.
#[test]
fn hiding_drops_stale_image_bindings_for_backdrop_and_covers() {
    let scene = scene_at(1280, 800, 1.0, "home", true);
    let ui = &scene.ui;
    let w = ui.window();
    // Ensure software-bar field pieces and Home shelf covers have been painted at least once.
    ui.global::<Theme>().set_frosted(false);
    settle_in_frames(&scene);
    frames(w, 10, |_| {});

    let mut backdrop = ui
        .global::<NowPlayingData>()
        .get_backdrop()
        .to_rgba8()
        .expect("backdrop should be built while playing");
    let backdrop_ptr = backdrop.as_bytes().as_ptr();

    let mut shelf_cover = ui
        .global::<HomeData>()
        .get_shelves()
        .iter()
        .flat_map(|s| s.items.iter().collect::<Vec<_>>())
        .find_map(|c| c.cover.to_rgba8())
        .expect("at least one Home shelf card should have a cover");
    let cover_ptr = shelf_cover.as_bytes().as_ptr();

    // Hide and let `KEEP_FOR_RESTORE` elapse so `let_go_of_kept` clears the shelf covers too.
    minimise(&scene, true);
    featherplay::offscreen::advance(
        featherplay::memory::KEEP_FOR_RESTORE + std::time::Duration::from_secs(1),
    );
    scene.run_queued();

    // If any Slint `Image` item (including `visible: false` `FieldPiece`s or parked `Card`s)
    // still holds a clone of the `SharedPixelBuffer`, `make_mut_bytes` will copy-on-write to a
    // new address instead of mutating our sole remaining reference in place.
    assert_eq!(
        backdrop.make_mut_bytes().as_ptr(),
        backdrop_ptr,
        "a hidden Slint Image binding still retains the released NowPlayingData.backdrop buffer"
    );
    assert_eq!(
        shelf_cover.make_mut_bytes().as_ptr(),
        cover_ptr,
        "a parked Slint Image binding still retains a cleared Home shelf cover buffer"
    );
}

#[test]
#[ignore = "a measurement: prints private memory after each step"]
fn steps() {
    let s = session(true);
    assert!(!s.is_empty());
}

/// For `steps`: the heaps' allocated and committed bytes (Windows' heaps, or glibc's arenas),
/// and the private allocations of 1 MB or more (committed on Windows, resident on Linux).
mod diag {
    use featherplay_platform::memory::{heap_summary, private_allocations};

    pub fn report(label: &str) {
        let mb = |b: usize| b as f64 / 1048576.0;
        let (allocated, committed) = heap_summary();
        let allocations = private_allocations();
        let total: usize = allocations.iter().sum();
        let mut big: Vec<usize> = allocations
            .iter()
            .copied()
            .filter(|&s| s >= 1 << 20)
            .collect();
        big.sort_unstable_by(|a, b| b.cmp(a));
        let list: Vec<String> = big
            .iter()
            .take(12)
            .map(|&s| format!("{:.1}", mb(s)))
            .collect();
        println!(
            "  [{label}] heaps allocated {:.1}, committed {:.1} MB | private committed {:.1} MB, largest: {}",
            mb(allocated),
            mb(committed),
            mb(total),
            list.join(" ")
        );
    }
}
