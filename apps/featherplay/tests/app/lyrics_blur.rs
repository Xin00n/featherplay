//! The full lyrics view's depth of field on the GPU (Lyrics glow and depth on): a line's blur
//! eases in and out without a jump, at 100 %, 150 % and 200 %, and a blur of 2 px or more is
//! kept at half resolution. A text blur from 2 physical px is blurred at half size, its text
//! drawn whole first (the vendored renderer's change 72): text drawn at half size came out
//! heavier and sharper, a jump where an easing blur crossed 2 px (at 100 %), and change 70's
//! way round it (whole size up to 4 px) cost a fifth more painting at 4K and still jumped at
//! 4 px (at 150 % and 200 %). Skipped with no GPU adapter.

#![cfg(feature = "gpu")]

use crate::support::{FRAME_240, frame, label, long_lyrics, resize};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{LyricsData, LyricsState, Theme};
use slint::ComponentHandle;
use slint::platform::WindowEvent;

const W: f32 = 1280.0;
const H: f32 = 800.0;

fn step(scene: &Scene, n: usize) {
    for _ in 0..n {
        offscreen::advance(FRAME_240);
        scene.run_queued();
        offscreen::present(scene.ui.window()).expect("present");
    }
}

/// The mean change, per pixel and channel, inside `(x0, y0, x1, y1)` between two frames.
fn change(
    a: &image::RgbaImage,
    b: &image::RgbaImage,
    (x0, y0, x1, y1): (u32, u32, u32, u32),
) -> f64 {
    let mut sum = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let (p, q) = (a.get_pixel(x, y).0, b.get_pixel(x, y).0);
            sum += (0..3).map(|i| u64::from(p[i].abs_diff(q[i]))).sum::<u64>();
        }
    }
    sum as f64 / f64::from((x1 - x0) * (y1 - y0)).max(1.0)
}

/// At `scale`, the lines resting with the first one playing, then the second, then the first
/// again: the kept blurs' sizes, and every 4 ms frame of the first 120 ms of each change
/// (the blur's 220 ms ease-out moves most then) on the third to fifth lines, which ease
/// between 1, 2 and 3 lines away and cross 2 physical px at one scale or another. A frame
/// changing a line more than 2.5 times as much as both frames beside it is a jump.
fn eases_without_a_jump(scene: &Scene, scale: f32) {
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    resize(w, (W * scale) as u32, (H * scale) as u32);
    let data = scene.ui.global::<LyricsData>();
    let lines: Vec<(i32, String)> = featherplay::lyrics::synced_lines()
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.text.trim().is_empty())
        .take(5)
        .map(|(i, l)| (i as i32, l.text.clone()))
        .collect();
    data.set_current(lines[0].0);
    step(scene, 400);

    let kept = offscreen::group_blur_images(w).expect("blurs");
    let half = |(w, h): (i32, i32)| ((w + 1) / 2, (h + 1) / 2);
    let texts: Vec<_> = kept.iter().filter(|b| !b.glow).collect();
    assert!(
        texts.iter().any(|b| b.sigma >= 2.0),
        "at {scale}: no line blurred 2 px or more ({kept:?})"
    );
    for b in &texts {
        let (size, image, sigma) = (b.size, b.image, b.sigma);
        let want = if sigma >= 2.0 { half(size) } else { size };
        assert_eq!(
            image, want,
            "at {scale}: a line blurred {sigma} px kept at {image:?} for {size:?}"
        );
    }

    let boxes: Vec<(u32, u32, u32, u32)> = lines[2..]
        .iter()
        .map(|(_, text)| {
            let r = label::rects(scene, text).into_iter().next().expect("line");
            let px = |v: f32, max: f32| (v * scale).clamp(0.0, max * scale) as u32;
            (
                px(r.origin.x - 16.0, W),
                px(r.origin.y - 16.0, H),
                px(r.origin.x + r.size.width.min(360.0) + 16.0, W),
                px(r.origin.y + r.size.height + 16.0, H),
            )
        })
        .collect();
    for to in [lines[1].0, lines[0].0] {
        data.set_current(to);
        scene.run_queued();
        let mut frames = vec![frame(scene)];
        for _ in 0..31 {
            step(scene, 1);
            frames.push(frame(scene));
        }
        for (n, &area) in boxes.iter().enumerate() {
            let moved: Vec<f64> = frames
                .windows(2)
                .map(|f| change(&f[0], &f[1], area))
                .collect();
            for t in 1..moved.len() - 1 {
                let beside = moved[t - 1].max(moved[t + 1]);
                assert!(
                    moved[t] <= 2.5 * beside || moved[t] - beside <= 0.3,
                    "at {scale}, to line {to}: line {} jumped in frame {t} ({:.2} against {beside:.2}): {moved:.2?}",
                    lines[n + 2].0,
                    moved[t]
                );
            }
        }
        step(scene, 200);
    }
}

#[test]
fn the_depth_blur_eases_without_a_jump_and_rests_at_half_resolution() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    long_lyrics();
    let scene = Scene::new(W as u32, H as u32, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.sound(false).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();
    let data = scene.ui.global::<LyricsData>();
    data.set_effects(true);
    data.invoke_toggle_view();
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    offscreen::freeze_clock();
    for scale in [1.0, 1.5, 2.0] {
        eases_without_a_jump(&scene, scale);
    }
}
