//! A cover's cached layer (`cache-rendering-hint`) is made again at a new scale factor, on the
//! offscreen platform with fixture data (no window is shown): moved to a screen of twice the
//! scale with the same logical size, nothing the layer's entry tracks changes, so each one
//! kept its old-scale pixels and was drawn at half its size (the vendored renderer's change 68).

use crate::support::{frames, resize, scene_at, settle_in_frames};
use featherplay::offscreen;
use i_slint_core::platform::WindowEvent;
use slint::ComponentHandle;

#[test]
fn layers_are_made_again_at_a_new_scale_factor() {
    let scene = scene_at(1280, 800, 1.0, "home", true);
    let w = scene.ui.window();
    settle_in_frames(&scene);
    frames(w, 10, |_| {});
    let (layers, bytes) = offscreen::layer_cache_bytes(w).expect("layers");
    assert!(layers > 0, "Home drew no cover through a layer");

    // The same logical window at twice the scale.
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    resize(w, 2560, 1600);
    frames(w, 10, |_| {});
    let after = offscreen::layer_cache_bytes(w).expect("layers");
    // What the same window draws with every layer made from scratch: hiding it lets the
    // renderer's caches go (change 5).
    w.set_minimized(true);
    featherplay::memory::hidden(&scene.ctx, true);
    w.set_minimized(false);
    featherplay::memory::hidden(&scene.ctx, false);
    frames(w, 10, |_| {});
    let fresh = offscreen::layer_cache_bytes(w).expect("layers");
    assert!(
        after.1 > bytes,
        "{layers} layers of {bytes} bytes at 1x, {after:?} at 2x"
    );
    assert_eq!(
        after, fresh,
        "layers (count, bytes) after the scale changed, against made from scratch"
    );
}
