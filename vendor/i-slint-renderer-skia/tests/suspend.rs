//! featherplay patch (change 71): `suspend` lets go of the window. On Wayland a hidden window
//! is destroyed through it, and a renderer still holding the winit window kept it on screen
//! (the desktop's close at log-out then waited for it).

#![cfg(skia_backend_software)]

use std::sync::Arc;

use i_slint_renderer_skia::{SkiaRenderer, SkiaSharedContext};

/// A window and display handle that nothing can draw to.
struct NoWindow;

impl raw_window_handle::HasWindowHandle for NoWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::Unavailable)
    }
}

impl raw_window_handle::HasDisplayHandle for NoWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::Unavailable)
    }
}

#[test]
fn suspend_lets_go_of_the_window() {
    let renderer = SkiaRenderer::default_software(&SkiaSharedContext::default());
    let window = Arc::new(NoWindow);
    // No surface can be made on it, but the renderer keeps the handles to make one later.
    let _ = renderer.set_window_handle(
        window.clone(),
        window.clone(),
        i_slint_core::api::PhysicalSize::new(100, 100),
        None,
        false,
    );
    assert!(Arc::strong_count(&window) > 1, "the renderer keeps the window's handles");
    renderer.suspend().unwrap();
    assert_eq!(Arc::strong_count(&window), 1, "suspend let go of the window");
}
