//! On the GPU (a `gpu` build), a frame draws only what changed, into a frame the window's
//! surface keeps, which is then copied whole into the swapchain image (the renderer's change
//! 39). Offscreen, a texture stands in for the swapchain image (`offscreen::draw_on_gpu`).
//! After a first frame, a hover, a page change, the playing mark and the bar's clock stepping,
//! a scroll, resizes, a change of scale and a restore after the window was hidden, it shows
//! what a whole frame of the scene draws, but for a level of rounding here and there; and a
//! frame of the playing mark draws a sliver of the window. Skipped with no GPU adapter.

#![cfg(feature = "gpu")]

use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::support::{FRAME_60, fixture_covers, frames, quantile, resize, wheel_run};
use featherplay::memory::{self, KEEP_FOR_RESTORE};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, Theme};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, Rgba8Pixel, Window};

/// What the window shows is what a whole frame of the scene draws (`take_snapshot`, on the
/// GPU, past the partial renderer). A pixel may be a level or two off where a gradient or a
/// scaled image is cut by the frame's dirty rectangle (Skia crops the draw to the clip, which
/// moves the coordinates it interpolates; each rectangle of a frame is its own clip, the
/// renderer's change 43); stale or missing paint is far off.
fn shows_a_whole_frame(w: &Window, what: &str) {
    let shown = offscreen::shown(w).expect("shown");
    let whole = w.take_snapshot().expect("snapshot");
    assert_eq!(
        (shown.width(), shown.height()),
        (whole.width(), whole.height())
    );
    let off = |a: &Rgba8Pixel, b: &Rgba8Pixel| {
        let channels = [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)];
        channels
            .iter()
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0)
    };
    let pairs = || shown.as_slice().iter().zip(whole.as_slice());
    let rounded = pairs()
        .filter(|(a, b)| (1..=2).contains(&off(a, b)))
        .count();
    let far = pairs().position(|(a, b)| off(a, b) > 2);
    if let Some(i) = far {
        let count = pairs().filter(|(a, b)| off(a, b) > 2).count();
        let (x, y) = (i as u32 % shown.width(), i as u32 / shown.width());
        let (a, b) = (shown.as_slice()[i], whole.as_slice()[i]);
        panic!(
            "{what}: {count} pixels differ from a whole frame, the first at {x},{y}: {a:?} against {b:?}"
        );
    }
    if rounded > 0 {
        println!("{what}: {rounded} pixels a level or two off a whole frame");
    }
}

#[test]
fn gpu_frames_draw_what_changed_and_show_what_a_whole_frame_does() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    // Art on every cover, kept once as textures, as the app's window on the GPU keeps them
    // (the renderer's change 40).
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.sound(true).expect("sound");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    let window = |w: &Window| u64::from(w.size().width) * u64::from(w.size().height);

    let first = frames(w, 1, |_| {});
    assert_eq!(
        first[0].damaged,
        window(w),
        "the first frame draws the window"
    );
    shows_a_whole_frame(w, "the first frame");

    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(700.0, 400.0),
    });
    frames(w, 60, |_| {});
    shows_a_whole_frame(w, "a card hovered");

    scene.open("playlist").expect("playlist");
    scene.settle();
    scene.ui.global::<Frame>().set_queue_open(true);
    // 75 frames of 4 ms (300 ms): finishes the 240 ms synchronized panel + page slide and
    // includes a playing-mark tick after it so both alternating FLIP_SEQUENTIAL backbuffers
    // settle before measuring steady-state play.
    frames(w, 75, |_| {});
    shows_a_whole_frame(w, "the playlist and Up next opened");

    // Two seconds of play: Up next's playing mark steps, the bar's clock ticks.
    let playing = frames(w, 120, |_| offscreen::advance(FRAME_60));
    let drawn: Vec<(usize, u64)> = playing
        .iter()
        .enumerate()
        .map(|(i, f)| (i, f.damaged))
        .filter(|&(_, d)| d > 0)
        .collect();
    assert!(
        drawn.len() > 10,
        "the playing mark didn't step: the test lost its point"
    );
    let (most_idx, most) = drawn
        .iter()
        .copied()
        .max_by_key(|&(_, d)| d)
        .unwrap_or((0, 0));
    assert!(
        most * 50 < window(w),
        "frame {most_idx} of play drew {most} px, over 2 % of the window (first 5: {:?})",
        &drawn[..drawn.len().min(5)]
    );
    let cpu: Vec<f64> = playing
        .iter()
        .filter(|f| f.damaged > 0)
        .map(|f| f.cpu())
        .collect();
    println!(
        "GPU, 1280x800: a frame of play {:.2} ms of CPU (median of {}), {most} px at most",
        quantile(&cpu, 0.5),
        cpu.len()
    );
    shows_a_whole_frame(w, "two seconds of play");

    let scrolled = wheel_run(w, LogicalPosition::new(800.0, 500.0), 6, -2.0);
    let moved: Vec<_> = scrolled.iter().filter(|f| f.damaged > 0).collect();
    let shares: Vec<f64> = moved
        .iter()
        .map(|f| f.damaged as f64 / window(w) as f64)
        .collect();
    let cpu: Vec<f64> = moved.iter().map(|f| f.cpu()).collect();
    println!(
        "a wheel scroll's frame draws {:.0} % of the window, {:.2} ms of CPU (medians of {})",
        100.0 * quantile(&shares, 0.5),
        quantile(&cpu, 0.5),
        moved.len()
    );
    shows_a_whole_frame(w, "the playlist scrolled");

    scene.open("now-playing").expect("now playing");
    scene.settle();
    frames(w, 120, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "Now playing");

    // Dark: the rest runs in the other theme.
    scene.theme(true);
    frames(w, 60, |_| {});
    shows_a_whole_frame(w, "dark");

    resize(w, 1600, 1000);
    frames(w, 30, |_| {});
    shows_a_whole_frame(w, "resized");

    // Sized a step a frame (a maximise's steps, not a drag), every frame repaints the window:
    // from the second such frame on they go straight into the image, and at rest the kept
    // frame is repainted whole and drawn partially again.
    frames(w, 6, |i| resize(w, 1600 - 40 * i, 1000 - 25 * i));
    shows_a_whole_frame(w, "sized step by step");
    frames(w, 30, |_| {});
    shows_a_whole_frame(w, "at rest after the steps");

    // Moved to a display at 150 %.
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    resize(w, 2400, 1500);
    frames(w, 30, |_| {});
    shows_a_whole_frame(w, "at 150 %");

    // Skia's spare textures (the layers of the sizes and scale left behind) go once unused for
    // a while (15 s; none here): their bytes go, and a frame after still draws as before.
    let freed =
        || i_slint_renderer_skia::wgpu_30_surface::GPU_SCRATCH_FREED.load(Ordering::Relaxed);
    let before = freed();
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::ZERO);
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(600.0, 300.0),
    });
    frames(w, 30, |_| {});
    assert!(freed() > before, "no spare texture let go of");
    shows_a_whole_frame(w, "spare textures let go of");
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::from_secs(15));

    // Hidden past the time a restore's surface is kept for, then shown again.
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    offscreen::advance(KEEP_FOR_RESTORE + Duration::from_secs(1));
    w.set_minimized(false);
    memory::hidden(&scene.ctx, false);
    frames(w, 30, |_| {});
    shows_a_whole_frame(w, "shown again");
}

/// A window that draws nothing for 2 s lets go of its kept frame (the renderer's change 45):
/// the next frame draws the window whole, into a new one, and shows what a whole frame does;
/// the frames after draw only what changed again. Exercises the `FEATHERPLAY_GPU_KEPT_FRAME`
/// fallback path.
#[test]
fn an_idle_gpu_window_lets_go_of_its_kept_frame_and_draws_whole_after() {
    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(false));
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    let window = u64::from(w.size().width) * u64::from(w.size().height);
    frames(w, 10, |_| {});
    let idle = || i_slint_renderer_skia::wgpu_30_surface::GPU_KEPT_IDLE.load(Ordering::Relaxed);
    let before = idle();
    offscreen::advance(Duration::from_millis(1500));
    assert_eq!(idle(), before, "let go of before the window was idle 2 s");
    for _ in 0..10 {
        offscreen::advance(Duration::from_millis(500));
    }
    assert_eq!(idle(), before + 1, "kept after 6.5 s idle");

    let hover = |x: f32| {
        w.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, 300.0),
        })
    };
    hover(600.0);
    let first = frames(w, 1, |_| {});
    assert_eq!(
        first[0].damaged, window,
        "the first frame after idle isn't whole"
    );
    shows_a_whole_frame(w, "after idle");
    hover(700.0);
    let next = frames(w, 1, |_| {});
    assert!(
        next[0].damaged < window,
        "the frame after that drew the window whole"
    );
    shows_a_whole_frame(w, "after idle, partial again");
}

/// Under 2-buffer `FLIP_SEQUENTIAL` (no `KeptFrame`), the backbuffer ages follow
/// `0, 0, 2, 2, ...`, interleaved `take_snapshot()` calls leave `dirty_region_history` intact,
/// disjoint dirty regions on alternating frames produce pixel-accurate frames in both buffers,
/// and resize / scale change / hide-restore each reset age to `0, 0, 2`.
#[test]
fn flip_sequential_age_2_alternating_buffers_match_whole_frames() {
    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(true));
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    let last_age =
        || i_slint_renderer_skia::wgpu_30_surface::GPU_LAST_BUFFER_AGE.load(Ordering::Relaxed);
    let kept_idle =
        || i_slint_renderer_skia::wgpu_30_surface::GPU_KEPT_IDLE.load(Ordering::Relaxed);

    // Helper: cause a small real UI change so empty-frame skip does not suppress the present
    // when exercising backbuffer rotation (`age = 0, 0, 2, 2`). Alternate within track duration
    // so `line_s` never clamps past the end of the fixture track.
    let mut tick_s = 20.0f32;
    let mut dirty_frame = |w: &slint::Window| {
        tick_s = if tick_s < 30.0 { 40.0 } else { 20.0 };
        scene
            .ui
            .global::<featherplay::ui::Player>()
            .set_line_s(tick_s);
        frames(w, 1, |_| {});
    };

    let mut ages = Vec::new();
    for i in 0..4 {
        w.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(400.0 + i as f32 * 80.0, 350.0),
        });
        dirty_frame(w);
        ages.push(last_age());
        // Interleaved snapshot must not corrupt `dirty_region_history` for subsequent age-2 frames.
        shows_a_whole_frame(w, &format!("initial flip-seq frame {i}"));
    }
    assert_eq!(ages, [0, 0, 2, 2], "initial flip-seq buffer ages");

    // Disjoint hover targets on alternating frames exercise union(D_n, D_{n-1}) on both buffers.
    for (i, &(x, y)) in [
        (360.0, 340.0),
        (980.0, 560.0),
        (520.0, 340.0),
        (1100.0, 560.0),
    ]
    .iter()
    .enumerate()
    {
        w.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        dirty_frame(w);
        assert_eq!(last_age(), 2, "alternating frame {i} should have age 2");
        shows_a_whole_frame(w, &format!("disjoint alternating hover {i}"));
    }

    // Resize resets buffer ages to 0, 0, 2.
    resize(w, 1440, 900);
    let mut resize_ages = Vec::new();
    for i in 0..3 {
        dirty_frame(w);
        resize_ages.push(last_age());
        shows_a_whole_frame(w, &format!("after resize frame {i}"));
    }
    assert_eq!(resize_ages, [0, 0, 2], "buffer ages after resize");

    // Scale factor change resets buffer ages to 0, 0, 2 (matching a real DPI change: update the
    // logical layout size to the physical window at the new scale so BottomBar stays in view).
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    w.dispatch_event(WindowEvent::Resized {
        size: w.size().to_logical(1.5),
    });
    let mut scale_ages = Vec::new();
    for i in 0..3 {
        dirty_frame(w);
        scale_ages.push(last_age());
        shows_a_whole_frame(w, &format!("after scale change frame {i}"));
    }
    assert_eq!(scale_ages, [0, 0, 2], "buffer ages after scale change");

    // Hide & quick restore (`release_buffer` without destroying swapchain) resets ages to 0, 0, 2.
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    offscreen::advance(Duration::from_secs(1));
    w.set_minimized(false);
    memory::hidden(&scene.ctx, false);
    let mut restore_ages = Vec::new();
    for i in 0..3 {
        dirty_frame(w);
        restore_ages.push(last_age());
        shows_a_whole_frame(w, &format!("after quick restore frame {i}"));
    }
    assert_eq!(restore_ages, [0, 0, 2], "buffer ages after quick restore");

    // No KeptFrame is ever allocated or idle-evicted under FLIP_SEQUENTIAL.
    let idle_before = kept_idle();
    for _ in 0..10 {
        offscreen::advance(Duration::from_millis(500));
    }
    assert_eq!(kept_idle(), idle_before, "FLIP_SEQUENTIAL has no KeptFrame");
}

/// Exercises the real DirectComposition + DXGI `FLIP_SEQUENTIAL` `Dx12Swapchain` on a hidden
/// unshown Win32 window (never displayed): verifies creation, 4 presents (`ages = [0, 0, 2, 2]`),
/// `D3D12_RESOURCE_STATE_PRESENT` transition after flush, `ResizeBuffers`, and 3 more presents
/// (`ages = [0, 0, 2]`).
#[cfg(target_family = "windows")]
#[test]
fn dx12_flip_sequential_swapchain_headless() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    i_slint_renderer_skia::wgpu_30_surface::verify_dx12_swapchain_headless()
        .expect("DX12 FLIP_SEQUENTIAL headless swapchain verification");
}

/// Exercises dropping [`Dx12Swapchain`] while keeping its Win32 `HWND` alive (the 30 s
/// hidden-window memory unload lifecycle), verifying DirectComposition detaches cleanly and a
/// fresh swapchain can be attached to the same persistent `HWND` afterward.
#[cfg(target_family = "windows")]
#[test]
fn dx12_swapchain_drops_cleanly_on_live_hwnd() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    i_slint_renderer_skia::wgpu_30_surface::verify_dx12_swapchain_drop_on_live_hwnd()
        .expect("DX12 persistent-HWND drop and recreate verification");
}

/// Cached frosted `BottomBar` backdrop recomputes once on initial draw and when the page
/// behind it scrolls, but skips blur recomputation completely (keeping tiny dirty rects) on
/// bar-internal ticks (seek bar, clock, button hover) while staying pixel-accurate against
/// whole frames.
#[test]
fn cached_bar_blur_skips_recompute_on_bar_internal_ticks() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, true, true).expect("scene");
    scene.ui.global::<Theme>().set_frosted(true);
    scene.play(false).expect("player");
    scene.sound(true).expect("sound");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    let window_px = u64::from(w.size().width) * u64::from(w.size().height);

    let recomputes = || i_slint_renderer_skia::BAR_BLUR_RECOMPUTES.load(Ordering::Relaxed);
    let before_init = recomputes();
    // 100 frames at 240 Hz (417 ms) finishes Home's entry fade and BottomBar's 300 ms
    // `t-colour` (`glass-bar-tint`) crossfade; a few real playback ticks then flush both
    // alternating FLIP_SEQUENTIAL backbuffers (since empty-frame skip suppresses idle frames
    // after the fade completes) before measuring steady-state bar-internal tick damage.
    frames(w, 100, |_| {});
    frames(w, 12, |_| offscreen::advance(FRAME_60));
    let after_init = recomputes();
    assert!(
        after_init > before_init,
        "cached bar blur did not compute on initial frosted frame"
    );
    shows_a_whole_frame(w, "cached bar blur initial");

    // Two seconds of playback (seek bar + clock ticks strictly inside BottomBar): zero blur
    // recomputations and tiny dirty rects (well under 3 % of the window).
    let playing = frames(w, 120, |_| offscreen::advance(FRAME_60));
    let after_play = recomputes();
    assert_eq!(
        after_play, after_init,
        "cached bar blur recomputed during bar-internal playback ticks ({after_init} -> {after_play})"
    );
    let (max_idx, max_damaged) = playing
        .iter()
        .enumerate()
        .map(|(i, f)| (i, f.damaged))
        .max_by_key(|&(_, d)| d)
        .unwrap_or((0, 0));
    assert!(
        max_damaged > 0 && max_damaged * 33 < window_px,
        "bar-internal tick frame {max_idx} drew {max_damaged} px (window {window_px} px)"
    );
    shows_a_whole_frame(w, "cached bar blur after bar-internal ticks");

    // Increasing and decreasing volume over the frosted bar must keep the cached bar blur
    // completely stable (zero spurious recomputes) and match a whole frame at every step —
    // regression test for volume-tooltip backdrop-blur feedback glitching the glass bar.
    let vol_pos = LogicalPosition::new(1150.0, 748.0);
    w.dispatch_event(WindowEvent::PointerMoved { position: vol_pos });
    for delta_y in [60.0, 60.0, 60.0, -60.0, -60.0, -60.0] {
        w.dispatch_event(WindowEvent::PointerScrolled {
            position: vol_pos,
            delta_x: 0.0,
            delta_y,
        });
        frames(w, 4, |_| offscreen::advance(FRAME_60));
        shows_a_whole_frame(w, "cached bar blur during volume step");
    }
    let after_volume = recomputes();
    assert_eq!(
        after_volume, after_play,
        "volume adjustments spuriously recomputed cached bar blur ({after_play} -> {after_volume})"
    );

    // Scrolling the page behind BottomBar MUST invalidate and recompute the cached bar blur,
    // and the resulting frame must match a fresh whole frame.
    let _ = wheel_run(w, LogicalPosition::new(640.0, 400.0), 4, -2.0);
    frames(w, 4, |_| {});
    let after_scroll = recomputes();
    assert!(
        after_scroll > after_volume,
        "cached bar blur did not recompute after scrolling the page behind it"
    );
    shows_a_whole_frame(w, "cached bar blur after page scroll");
}

/// Changing an element strictly behind the frosted `BottomBar` (strictly inside its
/// `device_rect`, without dirtying any pixel outside the bar) must invalidate and recompute
/// `CachedBarBlur` and update the rendered pixels, while subsequent bar-internal ticks still
/// skip recomputation.
#[test]
fn cached_bar_blur_recomputes_on_behind_bar_change_strictly_inside_bar() {
    use featherplay::ui::PlaylistData;
    use slint::{Image, Model, ModelRc, SharedPixelBuffer, VecModel};

    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, true, true).expect("scene");
    scene.ui.global::<Theme>().set_frosted(true);
    scene.play(false).expect("player");
    scene.sound(true).expect("sound");
    scene.open("playlist").expect("playlist");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();

    // Ensure enough rows so tracks run cleanly behind BottomBar (`x: 10..1270, y: 702..790`).
    let pl = scene.ui.global::<PlaylistData>();
    let orig = pl.get_tracks();
    let mut rows: Vec<_> = (0..orig.row_count())
        .filter_map(|i| orig.row_data(i))
        .collect();
    assert!(!rows.is_empty(), "playlist fixture has no tracks");
    while rows.len() < 20 {
        rows.push(rows[rows.len() % orig.row_count()].clone());
    }
    let model = std::rc::Rc::new(VecModel::from(rows));
    pl.set_tracks(ModelRc::from(model.clone()));

    let solid_cover = |r: u8, g: u8, b: u8| {
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(40, 40);
        buf.make_mut_slice().fill(Rgba8Pixel::new(r, g, b, 255));
        Image::from_rgba8(buf)
    };
    let bar_x = 10u32..1270u32;
    let bar_y = 702u32..790u32;
    let diff_counts = |a: &SharedPixelBuffer<Rgba8Pixel>, b: &SharedPixelBuffer<Rgba8Pixel>| {
        let width = a.width();
        let mut inside = 0usize;
        let mut outside = 0usize;
        for (idx, (pa, pb)) in a.as_slice().iter().zip(b.as_slice()).enumerate() {
            let max_d = [
                pa.r.abs_diff(pb.r),
                pa.g.abs_diff(pb.g),
                pa.b.abs_diff(pb.b),
                pa.a.abs_diff(pb.a),
            ]
            .into_iter()
            .max()
            .unwrap_or(0);
            if max_d > 2 {
                let x = idx as u32 % width;
                let y = idx as u32 / width;
                if bar_x.contains(&x) && bar_y.contains(&y) {
                    inside += 1;
                } else {
                    outside += 1;
                }
            }
        }
        (inside, outside)
    };

    // Settle initial animations, then locate a playlist row whose 40×40 cover sits strictly
    // inside BottomBar's device rect (`outside == 0 && inside > 0`).
    frames(w, 100, |_| {});
    frames(w, 12, |_| offscreen::advance(FRAME_60));
    let mut behind_row = None;
    for scroll_try in 0..3 {
        if scroll_try > 0 {
            let _ = wheel_run(w, LogicalPosition::new(640.0, 400.0), 1, -0.4);
            frames(w, 16, |_| {});
        }
        let base_whole = w.take_snapshot().expect("base snapshot");
        for i in 0..model.row_count() {
            let prev = model.row_data(i).unwrap();
            let mut probe = prev.clone();
            probe.cover = solid_cover(255, 0, 220);
            model.set_row_data(i, probe);
            let probe_whole = w.take_snapshot().expect("probe snapshot");
            let (inside, outside) = diff_counts(&base_whole, &probe_whole);
            model.set_row_data(i, prev);
            if inside > 200 && outside == 0 {
                behind_row = Some(i);
                break;
            }
        }
        if behind_row.is_some() {
            break;
        }
    }
    let behind_row =
        behind_row.expect("could not find a playlist row cover strictly inside BottomBar");

    // Reset that row to a dark cover and settle both alternating backbuffers cleanly.
    {
        let mut dark = model.row_data(behind_row).unwrap();
        dark.cover = solid_cover(8, 12, 24);
        model.set_row_data(behind_row, dark);
    }
    frames(w, 20, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "behind-bar dark baseline");
    let before_shown = offscreen::shown(w).expect("shown before");
    let before_whole = w.take_snapshot().expect("whole before");

    let recomputes = || i_slint_renderer_skia::BAR_BLUR_RECOMPUTES.load(Ordering::Relaxed);
    let before_recomputes = recomputes();

    // Swap ONLY the behind-bar row's 40×40 cover to bright magenta: strictly inside BottomBar's
    // device_rect (zero pixels outside the bar change).
    {
        let mut bright = model.row_data(behind_row).unwrap();
        bright.cover = solid_cover(255, 0, 220);
        model.set_row_data(behind_row, bright);
    }
    frames(w, 4, |_| {});

    let after_recomputes = recomputes();
    assert!(
        after_recomputes > before_recomputes,
        "cached bar blur did not recompute on behind-bar cover change strictly inside bar \
         (row {behind_row}, recomputes {before_recomputes} -> {after_recomputes})"
    );
    let after_whole = w.take_snapshot().expect("whole after");
    let (whole_in, whole_out) = diff_counts(&before_whole, &after_whole);
    assert!(
        whole_in > 200 && whole_out == 0,
        "expected change strictly inside bar rect (inside={whole_in}, outside={whole_out})"
    );
    let after_shown = offscreen::shown(w).expect("shown after");
    let (shown_in, _) = diff_counts(&before_shown, &after_shown);
    assert!(
        shown_in > 200,
        "rendered bar pixels did not update after behind-bar cover change (changed={shown_in})"
    );
    shows_a_whole_frame(w, "behind-bar cover change strictly inside bar");

    // Subsequent bar-internal ticks must still skip blur recomputation completely.
    let settled = recomputes();
    frames(w, 60, |_| offscreen::advance(FRAME_60));
    let after_ticks = recomputes();
    assert_eq!(
        after_ticks, settled,
        "bar-internal ticks spuriously recomputed cached bar blur after behind-bar update \
         ({settled} -> {after_ticks})"
    );
    shows_a_whole_frame(w, "bar-internal ticks after behind-bar update");
}

/// Frosted glass (`BackdropBlur` on `BottomBar`, menus, popovers) and Mix-of-A-&-B lyrics
/// depth-of-field + feathered sung-word bloom render cleanly on the GPU under `FLIP_SEQUENTIAL`
/// partial rendering (matching whole frames with zero clip artefacts).
#[test]
fn frosted_glass_and_lyrics_effects_render_cleanly_on_gpu() {
    use featherplay::ui::{
        CloseChoice, LyricDecoration, LyricPart, LyricWord, LyricWordLine, LyricsData, LyricsState,
        PlaylistDialog, PlaylistMenu, SettingsData, SettingsDialog,
    };
    use slint::{ModelRc, VecModel};

    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, true, true).expect("scene");
    scene.ui.global::<Theme>().set_frosted(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();

    let dump = |name: &str| {
        if let Ok(dir) = std::env::var("FEATHERPLAY_DUMP_WAVE4") {
            let dir = std::path::PathBuf::from(dir);
            let _ = std::fs::create_dir_all(&dir);
            let shot = w.take_snapshot().expect("snapshot");
            let img =
                image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
                    .expect("rgba");
            img.save(dir.join(format!("{name}.png"))).expect("save png");
        }
    };

    // Home with frosted BottomBar over scrolled shelves (dark).
    frames(w, 6, |_| {});
    shows_a_whole_frame(w, "frosted home dark");
    dump("home-frosted-dark");

    // Hover the bar and trigger partial repaints over the frosted surface.
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(640.0, 745.0),
    });
    frames(w, 4, |_| {});
    shows_a_whole_frame(w, "frosted home dark hovered bar");

    // Move pointer away from the bar so its tooltip closes before checking dialogs and Now Playing.
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(40.0, 40.0),
    });
    frames(w, 20, |_| offscreen::advance(FRAME_60));

    // Frosted modal dialog (`backdrop-blur` + vibrancy filter + `glass-dialog`) over Home (dark).
    scene.ui.global::<CloseChoice>().set_open(true);
    frames(w, 20, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "frosted close dialog dark");
    dump("close-dialog-frosted-dark");
    scene.ui.global::<CloseChoice>().set_open(false);
    frames(w, 6, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "frosted home after close dialog");

    // Frosted shared Dialog + frosted DialogField (New playlist) & ShortcutsDialog (dark).
    scene
        .ui
        .global::<PlaylistMenu>()
        .set_dialog(PlaylistDialog::Create);
    frames(w, 20, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "frosted playlist create dialog dark");
    scene
        .ui
        .global::<PlaylistMenu>()
        .set_dialog(PlaylistDialog::None);
    frames(w, 6, |_| offscreen::advance(FRAME_60));

    scene
        .ui
        .global::<SettingsData>()
        .set_dialog(SettingsDialog::Shortcuts);
    frames(w, 20, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "frosted shortcuts dialog dark");
    scene
        .ui
        .global::<SettingsData>()
        .set_dialog(SettingsDialog::None);
    frames(w, 6, |_| offscreen::advance(FRAME_60));

    // Now Playing full lyrics with Japanese word-timed sweep + romaji + translation + DoF/glow.
    crate::support::long_lyrics();
    scene.open("now-playing").expect("now playing");
    let ld = scene.ui.global::<LyricsData>();
    ld.set_effects(true);
    ld.invoke_toggle_view();
    crate::support::settle_in_frames(&scene);
    frames(w, 40, |_| offscreen::advance(FRAME_60));
    ld.set_state(LyricsState::Synced);
    ld.set_lines(ModelRc::new(VecModel::from(vec![
        "そんな歌だこれは".into(),
        "キミと今見てるこの景色".into(),
        "何億回思い出したろう".into(),
        "七色きらめいて".into(),
        "Ex-otogibanashi".into(),
    ])));
    let part = |text: &str, start: i32, end: i32| LyricWord {
        parts: ModelRc::new(VecModel::from(vec![LyricPart {
            text: text.into(),
            start,
            end,
        }])),
        space: false,
    };
    ld.set_word_lines(ModelRc::new(VecModel::from(vec![
        LyricWordLine::default(),
        LyricWordLine {
            words: ModelRc::new(VecModel::from(vec![
                part("キミ", 1000, 1400),
                part("と", 1400, 1700),
                part("今", 1700, 2300),
                part("見てる", 2300, 2900),
                part("この", 2900, 3300),
                part("景色", 3300, 4100),
            ])),
        },
        LyricWordLine::default(),
        LyricWordLine::default(),
        LyricWordLine::default(),
    ])));
    ld.set_decorations(ModelRc::new(VecModel::from(vec![
        LyricDecoration {
            romanization: "son'na utada kore wa".into(),
            translation: "That's the kind of song this is".into(),
        },
        LyricDecoration {
            romanization: "Kimi to ima mi teru kono keshiki".into(),
            translation: "This scenery I'm looking at right now with you".into(),
        },
        LyricDecoration {
            romanization: "nan oku-kai omoidashitarou".into(),
            translation: "I must have remembered it a billion times".into(),
        },
        LyricDecoration {
            romanization: "nanairo kirameite".into(),
            translation: "Seven colors sparkle".into(),
        },
        LyricDecoration::default(),
    ])));
    ld.set_has_non_latin(true);
    ld.set_has_romanization(true);
    ld.set_has_translation(true);
    ld.set_romanization_on(true);
    ld.set_translation_on(true);
    ld.set_current(1);
    // Mid-sweep across "今" (50% through 1700..2300) — exact frame that glitched in the HTML mock!
    ld.set_progress(2000);
    frames(w, 90, |_| offscreen::advance(FRAME_60));
    dump("lyrics-dof-glow-dark");
    shows_a_whole_frame(w, "lyrics dof glow dark mid-sweep");

    // Advance the word sweep and verify partial rendering stays exact with zero trailing artifacts.
    ld.set_progress(2600);
    frames(w, 3, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "lyrics dof glow dark swept further");

    // Light theme lyrics DoF & glow + frosted bar + frosted dialog.
    scene.theme(false);
    frames(w, 90, |_| offscreen::advance(FRAME_60));
    dump("lyrics-dof-glow-light");
    shows_a_whole_frame(w, "lyrics dof glow light");

    scene.ui.global::<CloseChoice>().set_open(true);
    frames(w, 20, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "frosted close dialog light");
    dump("close-dialog-frosted-light");
    scene.ui.global::<CloseChoice>().set_open(false);
    frames(w, 6, |_| offscreen::advance(FRAME_60));

    scene
        .ui
        .global::<PlaylistMenu>()
        .set_dialog(PlaylistDialog::Create);
    frames(w, 20, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "frosted playlist create dialog light");
    scene
        .ui
        .global::<PlaylistMenu>()
        .set_dialog(PlaylistDialog::None);
}

/// A window DWM shows none of (a desktop not shown, a locked session) has its presents
/// reported occluded (`DXGI_STATUS_OCCLUDED`). Its frames still end as drawn: before the
/// renderer's change 63 each one ended `Occluded`, winit asked for the frame again at every
/// refresh, and each of those frames was drawn whole (233 a second at 240 Hz on Home, playing,
/// against 36 drawn and presented). Here a window shown on a desktop of its own, as the
/// measuring scripts run the app, through the window's real DX12 path: every frame ends
/// `Success`, the buffers keep their ages (frames draw their damage only), and a frame with
/// nothing new presents nothing.
#[cfg(target_family = "windows")]
#[test]
fn occluded_frames_end_drawn_keep_their_ages_and_ask_for_none_again() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    let scene = Scene::new(1280, 800, true, true).expect("scene");
    let occluded =
        i_slint_renderer_skia::wgpu_30_surface::verify_dx12_occluded_frames(scene.ui.window())
            .expect("occluded DX12 frames");
    if !occluded {
        println!("DWM showed the window here: the frames ran unoccluded");
    }
}

/// Rapid Alt+Tab cycles over full Now Playing lyrics (`LyricsData.effects = true`, frosted glass,
/// word-timed + romanization + translation) flipping window activation, pointer enter/exit (mid-
/// animation DoF blur reversals across the 0.05 px sentinel boundary), `repaint::all`, word ticks,
/// and GPU scratch compactions must match whole frames on every single frame and never blank lyrics.
#[test]
fn rapid_alt_tab_on_lyrics_never_blanks_or_desyncs_gpu_frames() {
    use featherplay::ui::{
        LyricDecoration, LyricPart, LyricWord, LyricWordLine, LyricsData, LyricsState,
    };
    use slint::{ModelRc, VecModel};

    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(true));
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, true, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.ui.global::<Theme>().set_frosted(true);
    scene.play(false).expect("player");
    scene.sound(true).expect("sound");
    crate::support::long_lyrics();
    scene.open("now-playing").expect("now playing");
    scene.ui.show().expect("show");
    scene.settle();

    let ld = scene.ui.global::<LyricsData>();
    ld.set_effects(true);
    ld.invoke_toggle_view();
    crate::support::settle_in_frames(&scene);
    offscreen::freeze_clock();
    let w = scene.ui.window();
    frames(w, 40, |_| offscreen::advance(FRAME_60));

    let lines: Vec<slint::SharedString> = (0..12)
        .map(|i| format!("キミと今見てるこの景色 line {i}").into())
        .collect();
    let part = |text: &str, start: i32, end: i32| LyricWord {
        parts: ModelRc::new(VecModel::from(vec![LyricPart {
            text: text.into(),
            start,
            end,
        }])),
        space: false,
    };
    let word_lines: Vec<LyricWordLine> = (0..12)
        .map(|_| LyricWordLine {
            words: ModelRc::new(VecModel::from(vec![
                part("キミ", 1000, 1400),
                part("と", 1400, 1700),
                part("今", 1700, 2300),
                part("見てる", 2300, 2900),
                part("この", 2900, 3300),
                part("景色", 3300, 4100),
            ])),
        })
        .collect();
    let decorations: Vec<LyricDecoration> = (0..12)
        .map(|i| LyricDecoration {
            romanization: format!("Kimi to ima mi teru kono keshiki {i}").into(),
            translation: format!("This scenery I am looking at with you {i}").into(),
        })
        .collect();
    ld.set_state(LyricsState::Synced);
    ld.set_lines(ModelRc::new(VecModel::from(lines)));
    ld.set_word_lines(ModelRc::new(VecModel::from(word_lines)));
    ld.set_decorations(ModelRc::new(VecModel::from(decorations)));
    ld.set_has_non_latin(true);
    ld.set_has_romanization(true);
    ld.set_has_translation(true);
    ld.set_romanization_on(true);
    ld.set_translation_on(true);
    ld.set_current(4);
    ld.set_progress(2000);
    frames(w, 90, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "alt-tab lyrics baseline");

    let count_bright_lyric_pixels = |buf: &slint::SharedPixelBuffer<Rgba8Pixel>| -> usize {
        let mut bright = 0usize;
        for y in 120..620u32 {
            for x in 360..920u32 {
                let p = buf.as_slice()[(y * buf.width() + x) as usize];
                if p.r > 180 && p.g > 180 && p.b > 180 {
                    bright += 1;
                }
            }
        }
        bright
    };
    let baseline_bright = count_bright_lyric_pixels(&offscreen::shown(w).expect("baseline shown"));
    assert!(
        baseline_bright > 500,
        "expected visible bright lyric pixels in baseline, got {baseline_bright}"
    );

    // Trigger GPU scratch compactions mid-burst too.
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::ZERO);
    let frame_global = scene.ui.global::<Frame>();
    for cycle in 0..24 {
        let active = cycle % 2 == 1;
        frame_global.set_active(active);
        w.dispatch_event(WindowEvent::WindowActiveChanged(active));
        if active {
            w.dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(560.0, 320.0 + (cycle % 4) as f32 * 30.0),
            });
        } else {
            w.dispatch_event(WindowEvent::PointerExited);
        }
        if cycle % 3 == 0 {
            featherplay::repaint::all(w);
        }
        for step_i in 0..6 {
            ld.set_progress(1200 + ((cycle * 130 + step_i * 75) % 2800));
            if step_i == 3 && cycle % 4 == 0 {
                ld.set_current(4 + ((cycle / 4) % 3));
            }
            frames(w, 1, |_| offscreen::advance(Duration::from_millis(16)));
            let label = format!("alt-tab cycle {cycle} step {step_i} active={active}");
            shows_a_whole_frame(w, &label);
            let bright = count_bright_lyric_pixels(&offscreen::shown(w).expect("shown"));
            assert!(
                bright > 200,
                "{label}: lyrics disappeared (bright pixels dropped to {bright}, baseline {baseline_bright})"
            );
        }
    }

    // Also exercise 150 % scale at 240 Hz (4 ms steps) so `dof-blur` traverses `0 < sigma < 0.05`
    // across rapid activation and pointer reversals.
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    w.dispatch_event(WindowEvent::Resized {
        size: w.size().to_logical(1.5),
    });
    frames(w, 6, |_| offscreen::advance(Duration::from_millis(4)));
    for cycle in 0..8 {
        let active = cycle % 2 == 1;
        frame_global.set_active(active);
        w.dispatch_event(WindowEvent::WindowActiveChanged(active));
        if active {
            w.dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(420.0, 260.0),
            });
        } else {
            w.dispatch_event(WindowEvent::PointerExited);
        }
        for step_i in 0..10 {
            ld.set_progress(1500 + ((cycle * 80 + step_i * 25) % 2400));
            frames(w, 1, |_| offscreen::advance(Duration::from_millis(4)));
            shows_a_whole_frame(w, &format!("alt-tab 150% cycle {cycle} step {step_i}"));
        }
    }
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::from_secs(15));
}
