//! On the GPU (a `gpu` build), a decoded cover is kept once: as its texture, its pixels let go
//! of (the renderer's change 40). Home draws as it did with each cover kept twice; a quick
//! restore draws from the textures the hidden window kept, nothing read back or decoded; and
//! a cover still held when the GPU's surface goes (the 30 s release) is read back into its
//! pixels first. Skipped with no GPU adapter.

#![cfg(feature = "gpu")]

use std::time::Duration;

use crate::support::{fixture_covers, frames, resize, settle_in_frames};
use featherplay::memory::{self, KEEP_FOR_RESTORE};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::HomeData;
use i_slint_renderer_skia::{covers_lost, covers_on_gpu_bytes, image_pixels, is_lost_cover};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Image, Model, Rgba8Pixel, SharedPixelBuffer, Window};

/// `b` shows what `a` does, but for a level of rounding here and there.
fn same(a: &SharedPixelBuffer<Rgba8Pixel>, b: &SharedPixelBuffer<Rgba8Pixel>, what: &str) {
    assert_eq!((a.width(), a.height()), (b.width(), b.height()), "{what}");
    let off = |a: &Rgba8Pixel, b: &Rgba8Pixel| {
        [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
            .iter()
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0)
    };
    let far = a
        .as_slice()
        .iter()
        .zip(b.as_slice())
        .filter(|(a, b)| off(a, b) > 1)
        .count();
    assert_eq!(far, 0, "{what}: pixels differ from covers kept twice");
}

/// Hidden for `long`, then shown again and drawn until its covers are back.
fn hide_for(scene: &Scene, long: Duration) {
    let w = scene.ui.window();
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    offscreen::advance(long);
    w.set_minimized(false);
    memory::hidden(&scene.ctx, false);
    settle_in_frames(scene);
    frames(w, 60, |_| {});
}

/// A Home card's cover, held here.
fn a_card_cover(scene: &Scene) -> Image {
    let shelves = scene.ui.global::<HomeData>().get_shelves();
    shelves
        .iter()
        .flat_map(|s| s.items.iter().collect::<Vec<_>>())
        .map(|c| c.cover)
        .find(|c| c.size().width > 0)
        .expect("a card with its cover")
}

fn shown(w: &Window) -> SharedPixelBuffer<Rgba8Pixel> {
    offscreen::shown(w).expect("shown")
}

#[test]
fn the_gpu_keeps_each_cover_once_and_draws_it_as_before() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    fixture_covers();
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    settle_in_frames(&scene);
    let w = scene.ui.window();
    frames(w, 60, |_| {});
    assert_eq!(covers_on_gpu_bytes(), 0, "kept twice, as before");
    let twice = shown(w);

    // Covers decoded from now on are kept once: hidden past the restore's time, the window
    // lets go of its covers and surface, and shown again it decodes them anew.
    i_slint_renderer_skia::keep_covers_once(true);
    hide_for(&scene, KEEP_FOR_RESTORE + Duration::from_secs(1));
    let once = covers_on_gpu_bytes();
    assert!(once > 0, "covers kept as textures only");
    same(&twice, &shown(w), "kept once");

    // A quick restore: the hidden window keeps the textures (not its pixels), and draws them.
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    offscreen::advance(Duration::from_secs(5));
    assert_eq!(covers_on_gpu_bytes(), once, "hidden, nothing read back");
    w.set_minimized(false);
    memory::hidden(&scene.ctx, false);
    settle_in_frames(&scene);
    frames(w, 60, |_| {});
    assert_eq!(covers_on_gpu_bytes(), once, "nothing decoded again");
    same(&twice, &shown(w), "a quick restore");

    // A cover still held when the surface goes comes back as its pixels.
    let held = a_card_cover(&scene);
    let pixels = image_pixels(&held).expect("read from its texture");
    hide_for(&scene, KEEP_FOR_RESTORE + Duration::from_secs(1));
    assert!(!is_lost_cover(&held) && !covers_lost(), "read back");
    let back = image_pixels(&held).expect("its pixels");
    assert!(back.as_bytes() == pixels.as_bytes(), "the same pixels");
    same(&twice, &shown(w), "shown again after the surface went");

    // How much it saves at 4K (150 %): the bytes of covers only the GPU holds.
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    resize(w, 3840, 2160);
    settle_in_frames(&scene);
    frames(w, 60, |_| {});
    println!(
        "4K Home at 150 %: {:.1} MB of covers held only on the GPU, {:.1} MB in the cache",
        covers_on_gpu_bytes() as f64 / 1048576.0,
        scene.ctx.covers.cached_bytes() as f64 / 1048576.0
    );
}
