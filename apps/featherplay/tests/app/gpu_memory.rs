//! On the GPU (a `gpu` build), private memory, the counter the app logs, at 2560x1600 at
//! 150 % on Home with art on every cover, playing:
//! - a frame of several dirty rectangles draws without a stencil buffer the size of the
//!   window (the renderer's change 43);
//! - a window that shows nothing lets go of its kept frame and of what Skia holds unused
//!   (change 42);
//! - after a run of resizes, once the spare textures they left go, Skia's heaps go with them
//!   (change 44);
//! - a window that drew nothing for 2 s lets go of its kept frame (change 45).
//!
//! The D3D12 driver gives freed memory back to Windows a few seconds late, so a drop is
//! waited for. Skipped with no GPU adapter.

#![cfg(feature = "gpu")]

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::support::{FRAME_60, fixture_covers, frames, private_mb, resize, scene_at};
use featherplay::memory;
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use slint::ComponentHandle;

const W: u32 = 2560;
const H: u32 = 1600;
/// A BGRA texture the size of the window, MB.
const WINDOW_MB: f64 = (W * H * 4) as f64 / 1048576.0;

fn scene() -> Option<Scene> {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return None;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = scene_at(W, H, 1.5, "home", true);
    frames(scene.ui.window(), 30, |_| {});
    Some(scene)
}

/// Private MB once it has fallen to `at_most`, or after 10 s.
fn falls_to(at_most: f64) -> f64 {
    let since = Instant::now();
    loop {
        let mb = private_mb();
        if mb <= at_most || since.elapsed() > Duration::from_secs(10) {
            return mb;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[test]
fn frames_of_several_rectangles_draw_without_a_stencil_the_size_of_the_window() {
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    frames(w, 120, |_| offscreen::advance(FRAME_60));
    let split = i_slint_renderer_skia::GPU_SPLIT_FRAMES.load(Ordering::Relaxed);
    assert!(split > 0, "no frame of several rectangles");
    // What Skia holds besides the covers: the glyphs, layers and uploads of this Home, 22 MB;
    // a stencil of the window's size took it to 38 (2026-11-28).
    let mb = |b: usize| b as f64 / 1048576.0;
    let held = mb(offscreen::gpu_cache_bytes(w).expect("on the GPU"))
        - mb(i_slint_renderer_skia::covers_on_gpu_bytes());
    assert!(
        held < 1.75 * WINDOW_MB,
        "Skia holds {held:.1} MB besides the covers (a window's texture is {WINDOW_MB:.1})"
    );
}

#[test]
fn a_window_that_shows_nothing_lets_go_of_its_kept_frame_and_spare_textures() {
    // Exercises the `FEATHERPLAY_GPU_KEPT_FRAME` fallback path.
    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(false));
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    // A page and back: Skia keeps the layers they drew with for reuse.
    scene.open("playlist").expect("playlist");
    scene.settle();
    frames(w, 30, |_| {});
    scene.open("home").expect("home");
    scene.settle();
    frames(w, 30, |_| {});
    let shown = private_mb();
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    scene.settle();
    let hidden = falls_to(shown - WINDOW_MB);
    memory::hidden(&scene.ctx, false);
    w.set_minimized(false);
    // Before change 42: 2 MB.
    assert!(
        shown - hidden >= WINDOW_MB,
        "hidden: {shown:.0} MB to {hidden:.0}, under the kept frame's {WINDOW_MB:.1} MB"
    );
}

#[test]
fn after_a_run_of_resizes_skias_heaps_go_with_its_spare_textures() {
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    let start = private_mb();
    let compactions =
        || i_slint_renderer_skia::wgpu_30_surface::GPU_COMPACTIONS.load(Ordering::Relaxed);
    let live = &i_slint_renderer_skia::software_surface::LIVE_RESIZE;
    for _ in 0..3 {
        for (from, to) in [(W, W / 2), (W / 2, W)] {
            live.store(true, Ordering::Relaxed);
            frames(w, 16, |i| {
                let x = from as i64 + (to as i64 - from as i64) * i64::from(i + 1) / 16;
                resize(w, x as u32, H);
            });
            live.store(false, Ordering::Relaxed);
            scene.settle();
            frames(w, 4, |_| {});
        }
    }
    let resized = private_mb();
    let before = compactions();
    // The spares go once unused for 15 s; none here.
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::ZERO);
    frames(w, 2, |_| {});
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::from_secs(15));
    // Skia's allocator keeps one empty heap of its own (64 MB) for reuse. Before change 44:
    // 197 MB at first, 293 once the spares went.
    let settled = falls_to(start + 4.5 * WINDOW_MB);
    assert!(
        settled <= start + 4.5 * WINDOW_MB,
        "{start:.0} MB at first, {resized:.0} after the resizes, {settled:.0} once the spares went"
    );
    assert!(
        compactions() > before,
        "no compaction after the spares went"
    );
}

#[test]
fn an_idle_window_lets_go_of_its_kept_frame() {
    // Exercises the `FEATHERPLAY_GPU_KEPT_FRAME` fallback path.
    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(false));
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    scene.sound(false).expect("paused");
    scene.settle();
    frames(w, 10, |_| {});
    let shown = private_mb();
    for _ in 0..12 {
        offscreen::advance(Duration::from_millis(500));
    }
    let idle = falls_to(shown - WINDOW_MB);
    assert!(
        shown - idle >= WINDOW_MB,
        "idle: {shown:.0} MB to {idle:.0}, under the kept frame's {WINDOW_MB:.1} MB"
    );
}

#[test]
fn flip_sequential_has_no_kept_frame_and_frees_skia_cache_on_hide() {
    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(true));
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    scene.open("playlist").expect("playlist");
    scene.settle();
    frames(w, 30, |_| {});
    scene.open("home").expect("home");
    scene.settle();
    frames(w, 30, |_| {});
    let shown_mb = private_mb();
    let cache_before = offscreen::gpu_cache_bytes(w).expect("on the GPU");

    // Idle for 6 s: no KeptFrame exists to evict.
    let idle_before = i_slint_renderer_skia::wgpu_30_surface::GPU_KEPT_IDLE.load(Ordering::Relaxed);
    for _ in 0..12 {
        offscreen::advance(Duration::from_millis(500));
    }
    assert_eq!(
        i_slint_renderer_skia::wgpu_30_surface::GPU_KEPT_IDLE.load(Ordering::Relaxed),
        idle_before,
        "FLIP_SEQUENTIAL must not allocate or evict a KeptFrame"
    );

    // Hiding still releases Skia's unused GPU resources (layers, glyph atlas, uploads).
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    scene.settle();
    let cache_after = offscreen::gpu_cache_bytes(w).expect("on the GPU");
    let hidden_mb = falls_to(shown_mb - 4.0);
    memory::hidden(&scene.ctx, false);
    w.set_minimized(false);
    println!(
        "FLIP_SEQUENTIAL 2560x1600: shown {shown_mb:.1} MB, hidden {hidden_mb:.1} MB, Skia cache {:.1} MB -> {:.1} MB",
        cache_before as f64 / 1048576.0,
        cache_after as f64 / 1048576.0
    );
    assert!(
        cache_after < cache_before,
        "hiding did not release Skia GPU cache ({cache_before} -> {cache_after})"
    );
}

#[test]
fn forced_zero_resize_drops_gpu_surface_unconditionally_and_remakes_cleanly() {
    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(true));
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    assert!(
        offscreen::gpu_cache_bytes(w).is_some(),
        "expected active GPU surface before forced zero resize"
    );

    // Even without a prior parking zero-resize, `drop_gpu_on_next_zero_resize()` forces the
    // GPU surface (swapchain + DirectContext + wgpu device) to drop unconditionally.
    i_slint_renderer_skia::drop_gpu_on_next_zero_resize();
    memory::hidden(&scene.ctx, true);
    scene.settle();
    assert!(
        offscreen::gpu_cache_bytes(w).is_none(),
        "GPU surface was not dropped after drop_gpu_on_next_zero_resize"
    );

    // Showing again remakes the GPU surface and renders cleanly.
    memory::hidden(&scene.ctx, false);
    frames(w, 4, |_| {});
    assert!(
        offscreen::gpu_cache_bytes(w).is_some(),
        "GPU surface was not recreated on restore"
    );
}

/// Repeated hide (> 30 s) + restore cycles must tear down the GPU device completely every time
/// and never leave an orphaned `PREPARED` / `WARMED` D3D12 device pinning ~160–240 MB — even if
/// a resize recreates the surface before `memory::hidden(false)` runs or a stray `prepare_gpu()`
/// is queued before hiding.
#[test]
fn repeated_hide_restore_cycles_never_orphan_prepared_gpu_device() {
    use featherplay::memory::KEEP_FOR_RESTORE;

    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(true));
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();

    let wait_for_unload = |cycle: usize, floor_mb: f64| -> f64 {
        let since = Instant::now();
        loop {
            featherplay_platform::memory::compact_heaps();
            let mb = private_mb();
            if mb <= floor_mb || since.elapsed() > Duration::from_secs(18) {
                println!("cycle {cycle}: unloaded private = {mb:.1} MB");
                return mb;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    };

    for cycle in 1..=3 {
        // On cycle 3, queue a stray background `prepare_gpu()` right before hiding to verify
        // teardown discards any unconsumed prepared/warmed GPU device cleanly.
        if cycle == 3 {
            i_slint_renderer_skia::prepare_gpu();
        }
        w.set_minimized(true);
        memory::hidden(&scene.ctx, true);
        scene.settle();
        let before = private_mb();
        offscreen::advance(KEEP_FOR_RESTORE + Duration::from_secs(1));
        let after = private_mb();
        assert!(
            offscreen::gpu_cache_bytes(w).is_none(),
            "cycle {cycle}: GPU surface did not drop after KEEP_FOR_RESTORE"
        );
        assert!(
            after - before < 20.0,
            "cycle {cycle}: let_go_of_kept jumped {:+.1} MB ({before:.1} -> {after:.1}); orphaned GPU device?",
            after - before
        );
        let unloaded = wait_for_unload(cycle, 90.0);
        assert!(
            unloaded <= 90.0,
            "cycle {cycle}: unloaded private memory stayed at {unloaded:.1} MB (expected <= 90 MB)"
        );

        w.set_minimized(false);
        if cycle == 2 {
            // Simulate a window-system resize recreating the GPU surface before
            // `memory::hidden(false)` runs; `gpu_rebuilt()` + `discard_prepared()` must ensure
            // no duplicate D3D12 device is spawned or retained.
            let adapter = i_slint_core::window::WindowInner::from_pub(w).window_adapter();
            adapter.renderer().resize(w.size()).expect("resize");
            memory::gpu_rebuilt();
            memory::hidden(&scene.ctx, false);
        } else {
            memory::restored(&scene.ctx);
            memory::hidden(&scene.ctx, false);
        }
        frames(w, 8, |_| {});
        assert!(
            offscreen::gpu_cache_bytes(w).is_some(),
            "cycle {cycle}: GPU surface did not recreate on restore"
        );
    }
}

/// What the full lyrics view draws first as it opens from Home (its blurs, the bar's, the
/// covers, images and shadows) goes partly in a heap Skia's allocator opens while Home's spare
/// textures are still kept, and the compaction once the spares go can't give that heap back
/// while any of it lives there: in the app at 1920x1245 at 150 %, 64 MB kept through the whole
/// view (2026-12-03: 297 MB private, 233 with them let go; frosted glass off, where change 65's
/// blurs alone weren't enough). The frame after a compaction lets go of every texture the
/// renderer keeps and moves the covers' (changes 65 and 67), and the window is drawn again the
/// same. Offscreen the heaps fall otherwise, so this checks the letting go and the look.
#[test]
fn after_a_compaction_the_kept_textures_go_and_the_window_is_drawn_the_same() {
    use featherplay::ui::{LyricsData, Theme};
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    crate::support::long_lyrics();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = scene_at(1920, 1245, 1.5, "home", false);
    scene.ui.global::<Theme>().set_frosted(false);
    let w = scene.ui.window();
    frames(w, 30, |_| offscreen::advance(FRAME_60));
    scene.open("now-playing").expect("now playing");
    let lyrics = scene.ui.global::<LyricsData>();
    // Without the effects: no group blur, which alone made change 65 let go.
    lyrics.set_effects(false);
    lyrics.invoke_toggle_view();
    crate::support::settle_in_frames(&scene);
    assert_eq!(lyrics.get_state(), featherplay::ui::LyricsState::Synced);
    lyrics.set_current(6);
    frames(w, 60, |_| offscreen::advance(FRAME_60));
    let before = w.take_snapshot().expect("snapshot");
    let let_go = || i_slint_renderer_skia::BLURS_LET_GO_AFTER_COMPACTION.load(Ordering::Relaxed);
    let at_first = let_go();
    let compactions =
        || i_slint_renderer_skia::wgpu_30_surface::GPU_COMPACTIONS.load(Ordering::Relaxed);
    let compacted = compactions();
    // The spares go at once, as they would 8 s on, and Skia's heaps are compacted.
    let covers = i_slint_renderer_skia::covers_on_gpu_bytes();
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::ZERO);
    frames(w, 2, |_| {});
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::from_secs(8));
    assert!(
        let_go() > at_first,
        "no frame let go of the textures after the compaction ({compacted} to {} compactions)",
        compactions()
    );
    // The covers moved: still only on the GPU, all of them.
    assert!(covers > 0, "no cover on the GPU to move");
    assert_eq!(
        i_slint_renderer_skia::covers_on_gpu_bytes(),
        covers,
        "covers lost in the move"
    );
    frames(w, 30, |_| offscreen::advance(FRAME_60));
    let after = w.take_snapshot().expect("snapshot");
    // The lyrics' side, the bar's part under it included; Up next's playing mark moves.
    let width = before.width() as usize;
    let lyrics_side = before.as_slice().len() / 3 * 2;
    let differ = |a: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
                  b: &slint::SharedPixelBuffer<slint::Rgba8Pixel>| {
        a.as_slice()
            .iter()
            .zip(b.as_slice())
            .enumerate()
            .filter(|(i, _)| i % width < width * 2 / 3)
            .filter(|(_, (a, b))| {
                [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
                    .iter()
                    .any(|(x, y)| x.abs_diff(*y) > 2)
            })
            .count()
    };
    let far = differ(&before, &after);
    assert_eq!(
        far, 0,
        "{far} pixels differ once the textures were made again"
    );
    // And what was compared is the lyrics: the next line playing changes much of it.
    lyrics.set_current(7);
    frames(w, 60, |_| offscreen::advance(FRAME_60));
    let next = w.take_snapshot().expect("snapshot");
    let changed = differ(&after, &next);
    assert!(
        changed * 100 > lyrics_side,
        "the next line changed {changed} of {lyrics_side} pixels: no lyrics drawn"
    );
}
