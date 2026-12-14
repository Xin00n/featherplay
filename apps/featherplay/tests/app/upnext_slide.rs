//! The Up next panel and the page animate in lockstep: opening, the page narrows smoothly
//! with the panel's left edge; closing, it widens smoothly as the panel slides away, with
//! zero gap or overlap on any frame and no layout snap at either end. When motion is off,
//! both snap cleanly. Through the renderer's own frames (`offscreen::install_presenting`);
//! no window is shown.
//!
//! With `UPNEXT_SHOTS=<dir>`, the frames halfway through the opening and the closing slide
//! are written there as PNGs.

use std::time::Duration;

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, Theme};
use slint::{ComponentHandle, Window};

/// One frame at 60 Hz.
const FRAME: Duration = Duration::from_millis(16);

fn frame(w: &Window) {
    offscreen::advance(FRAME);
    offscreen::present(w).expect("present");
}

/// One sampled frame of a slide: the page's width, the gap between the page's right edge and
/// the panel's left edge, and whether any animation is still running after it.
#[derive(Debug, Clone, Copy)]
struct Sample {
    width: f32,
    gap: f32,
    animating: bool,
}

/// The frames of a slide; halfway through, the shown frame is saved as `name` if
/// `UPNEXT_SHOTS` is set.
fn slide(scene: &Scene, name: &str) -> Vec<Sample> {
    let w = scene.ui.window();
    let mut samples = Vec::new();
    loop {
        frame(w);
        let page_x = scene.ui.get_page_x();
        let width = scene.ui.get_page_width();
        let panel_x = scene.ui.get_panel_x();
        samples.push(Sample {
            width,
            gap: panel_x - (page_x + width),
            animating: w.has_active_animations(),
        });
        if samples.len() == 4
            && let Some(dir) = std::env::var_os("UPNEXT_SHOTS")
        {
            let shot = offscreen::shown(w).expect("shown");
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            image::save_buffer(
                &path,
                shot.as_bytes(),
                shot.width(),
                shot.height(),
                image::ExtendedColorType::Rgba8,
            )
            .expect("png");
        }
        if !samples[samples.len() - 1].animating || samples.len() > 120 {
            break;
        }
    }
    // A frame or two after the slide ends to confirm it stays settled.
    for _ in 0..2 {
        frame(w);
        let page_x = scene.ui.get_page_x();
        let width = scene.ui.get_page_width();
        let panel_x = scene.ui.get_panel_x();
        samples.push(Sample {
            width,
            gap: panel_x - (page_x + width),
            animating: w.has_active_animations(),
        });
    }
    samples
}

/// One test: the platform can be installed once per process.
#[test]
fn the_page_resizes_in_lockstep_with_the_panel() {
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();
    // The feed's shelves as the fixtures lay them out: with the Shortcuts row, the narrow
    // page brings a shelf into view whose covers fade in after the slide.
    crate::support::no_shortcuts(&scene);
    offscreen::freeze_clock();
    let w = scene.ui.window();
    for _ in 0..10 {
        frame(w);
    }
    let full = scene.ui.get_page_width();
    let panel_w = scene.ui.global::<Theme>().get_nowplaying_side_w();
    let expected_narrow = full - panel_w;

    // Opening: page narrows monotonically in lockstep with the panel, zero gap/overlap.
    scene.ui.global::<Frame>().set_queue_open(true);
    let opening = slide(&scene, "up-next-opening");
    assert!(
        opening.len() > 6,
        "the panel didn't slide: the test lost its point"
    );
    assert!(
        opening.iter().all(|s| s.gap.abs() < 0.01),
        "gap or overlap between page and panel while opening: {opening:?}"
    );
    assert!(
        opening
            .windows(2)
            .all(|pair| pair[1].width <= pair[0].width + 0.01),
        "the page didn't narrow monotonically while opening: {opening:?}"
    );
    let mid_open = opening
        .iter()
        .filter(|s| s.width < full - 1.0 && s.width > expected_narrow + 1.0)
        .count();
    assert!(
        mid_open >= 3,
        "the page snapped instead of narrowing smoothly ({mid_open} intermediate frames): {opening:?}"
    );
    let narrow = opening[opening.len() - 1].width;
    assert!(
        (narrow - expected_narrow).abs() < 0.01,
        "the page didn't settle at narrow width: got {narrow}, expected {expected_narrow}"
    );
    assert!(
        !opening[opening.len() - 1].animating,
        "animations remained active after opening settled: {opening:?}"
    );

    // Closing: page widens monotonically in lockstep with the panel, zero gap/overlap, no snap.
    scene.ui.global::<Frame>().set_queue_open(false);
    let closing = slide(&scene, "up-next-closing");
    assert!(
        closing.len() > 6,
        "the panel didn't slide closed: {closing:?}"
    );
    assert!(
        closing.iter().all(|s| s.gap.abs() < 0.01),
        "gap or overlap between page and panel while closing: {closing:?}"
    );
    assert!(
        closing
            .windows(2)
            .all(|pair| pair[1].width >= pair[0].width - 0.01),
        "the page didn't widen monotonically while closing: {closing:?}"
    );
    let mid_close = closing
        .iter()
        .filter(|s| s.width > expected_narrow + 1.0 && s.width < full - 1.0)
        .count();
    assert!(
        mid_close >= 3,
        "the page snapped instead of widening smoothly ({mid_close} intermediate frames): {closing:?}"
    );
    let settled = closing[closing.len() - 1].width;
    assert!(
        (settled - full).abs() < 0.01,
        "the page didn't settle back at full width: got {settled}, expected {full}"
    );
    assert!(
        !closing[closing.len() - 1].animating,
        "animations remained active after closing settled: {closing:?}"
    );

    // Reduced motion: layout snaps immediately with zero gap/overlap; only the short
    // content opacity fade (`Theme.t-fast`) runs, then stops cleanly.
    scene.ui.global::<Theme>().set_motion(false);
    scene.ui.global::<Frame>().set_queue_open(true);
    frame(w);
    assert!((scene.ui.get_page_width() - expected_narrow).abs() < 0.01);
    assert!(
        (scene.ui.get_panel_x() - (scene.ui.get_page_x() + scene.ui.get_page_width())).abs() < 0.01
    );
    for _ in 0..10 {
        frame(w);
    }
    assert!(!w.has_active_animations());
    scene.ui.global::<Frame>().set_queue_open(false);
    frame(w);
    assert!((scene.ui.get_page_width() - full).abs() < 0.01);
    assert!(
        (scene.ui.get_panel_x() - (scene.ui.get_page_x() + scene.ui.get_page_width())).abs() < 0.01
    );
    for _ in 0..10 {
        frame(w);
    }
    assert!(!w.has_active_animations());
}

/// Cover and banner resize re-decodes are deferred while Up next is mid-slide, then applied
/// cleanly once the slide settles at its final width.
#[test]
fn cover_and_banner_redecodes_wait_until_slide_settles() {
    use featherplay::ui::{ArtistData, HomeData};
    use slint::Model;

    crate::support::fixture_covers();
    let scene = Scene::new(1300, 900, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.open("artist").expect("artist");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    crate::support::settle_in_frames(&scene);
    for _ in 0..20 {
        frame(w);
        scene.settle_threads();
    }
    assert_eq!(
        featherplay::busy::pending(),
        0,
        "artist not idle before slide"
    );
    let full = scene.ui.get_page_width();
    let panel_w = scene.ui.global::<Theme>().get_nowplaying_side_w();
    let narrow = full - panel_w;
    let wide_banner = scene.ui.global::<ArtistData>().get_banner().size().width;
    assert!(wide_banner > 0, "initial artist banner didn't load");

    // Open Up next on Artist: zero pending re-decodes on every mid-slide frame.
    scene.ui.global::<Frame>().set_queue_open(true);
    let mut mid_frames = 0;
    for _ in 0..40 {
        frame(w);
        let pw = scene.ui.get_page_width();
        if pw < full - 0.5 && pw > narrow + 0.5 {
            mid_frames += 1;
            assert_eq!(
                featherplay::busy::pending(),
                0,
                "artist queued a cover/banner re-decode mid-slide at width {pw}"
            );
        }
        if (pw - narrow).abs() < 0.01 && !w.has_active_animations() {
            break;
        }
    }
    assert!(mid_frames >= 3, "artist slide didn't run mid-slide frames");
    // Once settled (and past BANNER_SETTLE 150 ms), the banner updates cleanly to the narrow width.
    for _ in 0..30 {
        frame(w);
        scene.settle_threads();
    }
    let narrow_banner = scene.ui.global::<ArtistData>().get_banner().size().width;
    assert!(
        narrow_banner > 0 && narrow_banner < wide_banner,
        "artist banner didn't settle at narrow width: {narrow_banner} vs {wide_banner}"
    );

    // Home with Shortcuts at 1300 px: open (inner 580 < 800 -> 64 px tiles) to closed
    // (inner 980 >= 800 -> 104 px tiles). No mid-slide re-decode; settles at 104 px after.
    scene.open("home").expect("home");
    crate::support::settle_in_frames(&scene);
    for _ in 0..30 {
        frame(w);
        scene.settle_threads();
    }
    assert_eq!(
        featherplay::busy::pending(),
        0,
        "home not idle before slide"
    );
    scene.ui.global::<Frame>().set_queue_open(false);
    let mut home_mid = 0;
    for _ in 0..40 {
        frame(w);
        let pw = scene.ui.get_page_width();
        if pw > narrow + 0.5 && pw < full - 0.5 {
            home_mid += 1;
            assert_eq!(
                featherplay::busy::pending(),
                0,
                "home queued a shortcut cover re-decode mid-slide at width {pw}"
            );
        }
        if (pw - full).abs() < 0.01 && !w.has_active_animations() {
            break;
        }
    }
    assert!(
        home_mid >= 3,
        "home closing slide didn't run mid-slide frames"
    );
    for _ in 0..60 {
        frame(w);
        scene.settle_threads();
    }
    let shortcut_widths: Vec<u32> = scene
        .ui
        .global::<HomeData>()
        .get_shortcuts()
        .iter()
        .filter(|c| c.id != "LM")
        .map(|c| c.cover.size().width)
        .collect();
    assert!(
        !shortcut_widths.is_empty() && shortcut_widths.iter().all(|&c| c == 104),
        "home shortcuts didn't settle at 104 px after closing: {shortcut_widths:?}"
    );
}

#[test]
fn band_title_and_inline_column_transition_monotonically() {
    use crate::support::label;
    use featherplay::ui::Player;
    use i_slint_core::items::AccessibleRole;

    // 1920 px wide: closed Band has the 2-row inline Up next column (`column2`, ~272+28 px),
    // and open Band drops below `column2-min`. Title width must glide monotonically both ways
    // with no +300 px Frame-1 jump on open and no -300 px crush to ~184 px on close.
    let scene = Scene::new(1920, 900, true, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    let title = "ワールドイズマイン (かぐや&月見ヤチヨ ver.) [CPK! Remix]";
    scene.ui.global::<Player>().set_title(title.into());
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    for _ in 0..10 {
        frame(w);
    }

    let title_width = || -> f32 {
        label::shown_where(&scene, |item, l| {
            l == title && item.accessible_role() == AccessibleRole::Text
        })
        .first()
        .map(|item| label::rect(item).width())
        .expect("Band title visible")
    };
    let closed_w = title_width();

    // Open Up next: title width glides smoothly from `closed_w` to `open_w` with no overshoot.
    scene.ui.global::<Frame>().set_queue_open(true);
    let mut opening = vec![closed_w];
    for _ in 0..40 {
        frame(w);
        opening.push(title_width());
        if !w.has_active_animations() {
            break;
        }
    }
    let open_w = *opening.last().unwrap();
    assert!(
        open_w > closed_w + 40.0,
        "expected Band title room to grow when inline column leaves: closed={closed_w} open={open_w}"
    );
    assert!(
        opening.windows(2).all(|p| p[1] >= p[0] - 1.5),
        "Band title width jumped/overshot while opening: {opening:?}"
    );
    // Once the slide starts (`opening[1..]`), the title's layout width stays frozen at
    // `open_w` (clipped to the gliding container) so it never re-wraps mid-slide.
    assert!(
        opening[1..].iter().all(|&tw| (tw - open_w).abs() <= 1.5),
        "Band title re-wrapped mid-slide while opening: {opening:?}"
    );

    // Close Up next: title width settles cleanly back to `closed_w` with no mid-slide re-wrap.
    scene.ui.global::<Frame>().set_queue_open(false);
    let mut closing = vec![open_w];
    for _ in 0..40 {
        frame(w);
        closing.push(title_width());
        if !w.has_active_animations() {
            break;
        }
    }
    let settled_w = *closing.last().unwrap();
    assert!(
        (settled_w - closed_w).abs() <= 1.5,
        "Band title didn't return to closed width: {settled_w} vs {closed_w}"
    );
    assert!(
        closing.windows(2).all(|p| p[1] <= p[0] + 1.5),
        "Band title width bounced/crushed while closing: {closing:?}"
    );
    assert!(
        closing[1..].iter().all(|&tw| (tw - closed_w).abs() <= 1.5),
        "Band title re-wrapped mid-slide while closing: {closing:?}"
    );
}
