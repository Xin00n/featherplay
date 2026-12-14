//! On the GPU (a `gpu` build), the way back after the window was hidden past
//! `KEEP_FOR_RESTORE`, when its GPU surface and device went (the offscreen window lets them go
//! and makes them again as the app's does): the first restored frame shows every cover Home
//! showed before, and the frames after draw no cover anew. `timeline` (ignored) prints what
//! each of the first frames costs. Skipped with no GPU adapter.

#![cfg(feature = "gpu")]

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::support::{FRAME_240, cpu, fixture_covers, private_mb, scene_at};
use featherplay::memory::{self, KEEP_FOR_RESTORE};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::HomeData;
use slint::{ComponentHandle, Model, Rgba8Pixel, SharedPixelBuffer, SharedString};

/// Home's cards, by id, whose cover the window has drawn (on screen, or scrolled past).
fn drawn(scene: &Scene) -> HashSet<SharedString> {
    let shelves = scene.ui.global::<HomeData>().get_shelves();
    shelves
        .iter()
        .flat_map(|s| s.items.iter().collect::<Vec<_>>())
        .filter(|c| i_slint_renderer_skia::is_cover_on_gpu(&c.cover))
        .map(|c| c.id)
        .collect()
}

/// How many of `cards` show no cover.
fn blank(scene: &Scene, cards: &HashSet<SharedString>) -> usize {
    let shelves = scene.ui.global::<HomeData>().get_shelves();
    shelves
        .iter()
        .flat_map(|s| s.items.iter().collect::<Vec<_>>())
        .filter(|c| cards.contains(&c.id) && c.cover.size().width == 0)
        .count()
}

/// Pixels of `b` more than two levels off `a`'s.
fn differ(a: &SharedPixelBuffer<Rgba8Pixel>, b: &SharedPixelBuffer<Rgba8Pixel>) -> usize {
    let off = |a: &Rgba8Pixel, b: &Rgba8Pixel| {
        [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
            .iter()
            .any(|(x, y)| x.abs_diff(*y) > 2)
    };
    a.as_slice()
        .iter()
        .zip(b.as_slice())
        .filter(|(a, b)| off(a, b))
        .count()
}

/// One restored frame: what it cost and what it showed.
struct Step {
    cpu: f64,
    wall: f64,
    damaged: u64,
    blank: usize,
    compiles: u64,
    uploaded_mb: f64,
}

/// A turn of the event loop at 240 Hz: answers that arrived, the clock, the frame.
fn step(scene: &Scene, shown: &HashSet<SharedString>) -> Step {
    let compiles = crate::SHADER_COMPILES.load(Ordering::Relaxed);
    let on_gpu = i_slint_renderer_skia::covers_on_gpu_bytes();
    let (c, t) = (cpu::cycles(), Instant::now());
    scene.run_queued();
    offscreen::advance(FRAME_240);
    let p = offscreen::present(scene.ui.window()).expect("present");
    Step {
        cpu: cpu::ms(cpu::cycles() - c),
        wall: t.elapsed().as_secs_f64() * 1000.0,
        damaged: p.damaged,
        blank: blank(scene, shown),
        compiles: crate::SHADER_COMPILES.load(Ordering::Relaxed) - compiles,
        uploaded_mb: (i_slint_renderer_skia::covers_on_gpu_bytes().saturating_sub(on_gpu)) as f64
            / 1048576.0,
    }
}

/// Hidden past `KEEP_FOR_RESTORE` (the surface and device go), then restored as the app is:
/// its WM_SIZE (`memory::restored`) and, a turn later, `memory::hidden(false)`; then its first
/// frame. Returns the cards drawn before and that frame.
fn hide_and_restore(scene: &Scene) -> (HashSet<SharedString>, Step) {
    let w = scene.ui.window();
    let shown = drawn(scene);
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    offscreen::advance(KEEP_FOR_RESTORE + Duration::from_secs(1));
    assert!(
        offscreen::gpu_cache_bytes(w).is_none(),
        "the GPU surface wasn't let go of"
    );
    w.set_minimized(false);
    memory::restored(&scene.ctx);
    memory::hidden(&scene.ctx, false);
    let first = step(scene, &shown);
    (shown, first)
}

/// Home at `width`×`height` at `scale` on the GPU, covers kept once, every cover in.
fn home(width: u32, height: u32, scale: f32, sound: bool) -> Option<Scene> {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return None;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = scene_at(width, height, scale, "home", sound);
    crate::support::settle_in_frames(&scene);
    Some(scene)
}

#[test]
fn a_restore_after_the_gpu_went_shows_every_cover_in_its_first_frame() {
    let Some(scene) = home(1600, 1000, 1.0, false) else {
        return;
    };
    let w = scene.ui.window();
    let shown = drawn(&scene).len();
    assert!(shown >= 4, "Home's cards drawn with art: {shown}");
    let before = offscreen::shown(w).expect("shown");
    let (cards, first) = hide_and_restore(&scene);
    assert_eq!(
        first.blank, 0,
        "the first restored frame showed {} of Home's {shown} covers on screen blank",
        first.blank
    );
    // Paused, nothing moves: the first frame, and each one after, shows what the window did
    // before it was hidden; no tile fades its cover in. Before: every cover on screen blank,
    // then fading in.
    let window = before.as_slice().len();
    for i in 0..30 {
        if i > 0 {
            let s = step(&scene, &cards);
            assert_eq!(s.blank, 0, "covers blank in restored frame {i}");
        }
        let off = differ(&before, &offscreen::shown(w).expect("shown"));
        assert!(
            off * 1000 < window,
            "{off} pixels of restored frame {i} differ from the window before it was hidden"
        );
    }
}

/// After hiding past `KEEP_FOR_RESTORE` (> 30 s) and restoring on a paused Home screen, off-screen
/// cover refills finish cleanly without leaving any active animations or armed timers behind, and
/// subsequent idle frames skip GPU draw/flush/present completely (0 GPU pixels, 0 GPU presents).
#[test]
fn a_restore_after_the_gpu_went_settles_to_zero_idle_gpu_work() {
    let Some(scene) = home(1600, 1000, 1.0, false) else {
        return;
    };
    scene.sound(false).expect("paused");
    let w = scene.ui.window();
    // Finish any initial cover fades before hiding so every visible cover (including Shortcuts)
    // has been drawn on the GPU and kept across `KEEP_FOR_RESTORE`, matching a settled window.
    let empty = HashSet::new();
    for _ in 0..80 {
        let _ = step(&scene, &empty);
        if !w.has_active_animations()
            && slint::platform::duration_until_next_timer_update().is_none()
        {
            break;
        }
    }
    let (cards, first) = hide_and_restore(&scene);
    assert_eq!(
        first.blank, 0,
        "first restored frame showed {} blank visible covers",
        first.blank
    );

    crate::support::settle_in_frames(&scene);
    // 270 frames at 240 Hz, 1.125 s: past the one look at the themes folder half a second
    // after the restore (`memory::THEMES_AFTER_RESTORE`) and the second in which a lyrics view
    // coming back catches up (`LyricsWatch.back`), each a timer armed until it runs.
    for _ in 0..270 {
        let _ = step(&scene, &cards);
    }

    assert!(
        !w.has_active_animations(),
        "restored paused window still has active animations"
    );
    assert!(
        slint::platform::duration_until_next_timer_update().is_none(),
        "restored paused window still has an armed timer: {:?}",
        slint::platform::duration_until_next_timer_update()
    );

    let drawn_before =
        i_slint_renderer_skia::wgpu_30_surface::GPU_DRAWN_PIXELS.load(Ordering::Relaxed);
    let presents_before =
        i_slint_renderer_skia::wgpu_30_surface::GPU_PRESENTS.load(Ordering::Relaxed);
    for i in 0..20 {
        let s = step(&scene, &cards);
        assert_eq!(
            s.damaged, 0,
            "idle post-restore frame {i} drew {} px",
            s.damaged
        );
    }
    let drawn_after =
        i_slint_renderer_skia::wgpu_30_surface::GPU_DRAWN_PIXELS.load(Ordering::Relaxed);
    let presents_after =
        i_slint_renderer_skia::wgpu_30_surface::GPU_PRESENTS.load(Ordering::Relaxed);
    assert_eq!(
        drawn_after,
        drawn_before,
        "idle post-restore frames drew {} GPU pixels",
        drawn_after - drawn_before
    );
    assert_eq!(
        presents_after,
        presents_before,
        "idle post-restore frames performed {} GPU presents",
        presents_after - presents_before
    );

    // Also verify Frame 1 immediately after a fresh 2-buffer swapchain's Frame 0 skips the
    // redundant 100% repaint on backbuffer #1 (`age == 0`, valid front already on backbuffer #0)
    // when nothing changed on Frame 1.
    let adapter = i_slint_core::window::WindowInner::from_pub(w).window_adapter();
    adapter
        .renderer()
        .resize(slint::PhysicalSize::new(0, 0))
        .expect("park");
    adapter
        .renderer()
        .resize(w.size())
        .expect("recreate surface");
    featherplay::repaint::all(w);
    let f0 = step(&scene, &cards);
    assert!(f0.damaged > 0, "frame 0 on fresh swapchain must draw");
    let presents_after_f0 =
        i_slint_renderer_skia::wgpu_30_surface::GPU_PRESENTS.load(Ordering::Relaxed);
    let f1 = step(&scene, &cards);
    assert_eq!(
        f1.damaged, 0,
        "frame 1 on fresh swapchain redundantly drew {} px",
        f1.damaged
    );
    assert_eq!(
        i_slint_renderer_skia::wgpu_30_surface::GPU_PRESENTS.load(Ordering::Relaxed),
        presents_after_f0,
        "frame 1 on fresh swapchain redundantly presented to GPU"
    );
}

#[test]
#[ignore = "a measurement"]
fn timeline() {
    let dir = crate::memory::big_fixtures();
    // SAFETY: set before the scene starts any other thread.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURES_DIR", dir) };
    // As the app: compiled shaders from its disk cache (a second run finds them there).
    let shaders = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("restore-shaders");
    featherplay_platform::shader_cache::set_dir(shaders);
    let Some(scene) = home(2970, 1836, 1.5, true) else {
        return;
    };
    let w = scene.ui.window();
    let note = |what: &str| {
        println!(
            "MEM {what:<28} private {:6.1} MB, covers cached {:5.1} MB, on the GPU only {:5.1} MB",
            private_mb(),
            scene.ctx.covers.cached_bytes() as f64 / 1048576.0,
            i_slint_renderer_skia::covers_on_gpu_bytes() as f64 / 1048576.0
        );
    };
    let rest = |what: &str| {
        for _ in 0..6 {
            offscreen::advance(Duration::from_millis(500));
        }
        std::thread::sleep(Duration::from_secs(5));
        note(what);
    };
    rest("shown, at rest");
    for i in 0..3 {
        featherplay::repaint::all(w);
        let s = step(&scene, &HashSet::new());
        println!(
            "a whole frame at rest {i}: cpu {:.1} ms, compiles {}",
            s.cpu, s.compiles
        );
    }
    let idle: Vec<f64> = (0..10).map(|_| step(&scene, &HashSet::new()).cpu).collect();
    println!("frames with nothing to draw: cpu {idle:.1?} ms");
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    std::thread::sleep(Duration::from_secs(5));
    note("hidden +5 s");
    w.set_minimized(false);
    memory::hidden(&scene.ctx, false);
    for _ in 0..30 {
        step(&scene, &HashSet::new());
    }
    let window = u64::from(w.size().width) * u64::from(w.size().height);
    let shown = drawn(&scene);
    let compiles = crate::SHADER_COMPILES.load(Ordering::Relaxed);
    let (back, steps) = {
        let w = scene.ui.window();
        w.set_minimized(true);
        memory::hidden(&scene.ctx, true);
        offscreen::advance(KEEP_FOR_RESTORE + Duration::from_secs(1));
        std::thread::sleep(Duration::from_secs(5));
        note("past the hold +5 s");
        let t = Instant::now();
        w.set_minimized(false);
        memory::restored(&scene.ctx);
        let restored = t.elapsed().as_secs_f64() * 1000.0;
        memory::hidden(&scene.ctx, false);
        let back = t.elapsed().as_secs_f64() * 1000.0;
        println!("restored() {restored:.1} ms, hidden(false) done at {back:.1} ms");
        (
            back,
            (0..40).map(|_| step(&scene, &shown)).collect::<Vec<_>>(),
        )
    };
    println!(
        "{} cards drawn with art; {compiles} shader compiles before the restore",
        shown.len()
    );
    let mut at = back;
    for (i, s) in steps.iter().enumerate() {
        at += s.wall;
        println!(
            "frame {i:2}: cpu {:6.1} ms, wall {:6.1} ms (at {:6.1}), drew {:5.1} %, blank {:3}, compiles {:2}, covers uploaded {:4.1} MB",
            s.cpu,
            s.wall,
            at,
            100.0 * s.damaged as f64 / window as f64,
            s.blank,
            s.compiles,
            s.uploaded_mb
        );
    }
    rest("restored, at rest");
}
