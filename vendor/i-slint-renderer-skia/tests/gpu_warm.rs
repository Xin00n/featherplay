//! featherplay patch (change 38): `prepare_gpu`'s thread draws once with the context the
//! window will take over, so the window's first frames find their pipelines made.

#![cfg(feature = "wgpu-30")]

use std::time::{Duration, Instant};

/// Whether this machine has an adapter of the backends `prepare_gpu` asks for.
fn has_adapter() -> bool {
    let instance = wgpu_30::Instance::new(wgpu_30::InstanceDescriptor::new_without_display_handle());
    spin_on::spin_on(instance.request_adapter(&wgpu_30::RequestAdapterOptions::default())).is_ok()
}

#[test]
fn the_gpu_thread_warms_the_context() {
    if !has_adapter() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    i_slint_renderer_skia::prepare_gpu();
    let started = Instant::now();
    while i_slint_renderer_skia::gpu_warm_millis().is_none() {
        assert!(started.elapsed() < Duration::from_secs(30), "no warm-up in 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("warmed in {} ms", i_slint_renderer_skia::gpu_warm_millis().unwrap_or_default());
}
