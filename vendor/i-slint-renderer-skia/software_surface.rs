// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use i_slint_core::api::{PhysicalSize as PhysicalWindowSize, Window};
use i_slint_core::graphics::RequestedGraphicsAPI;
use i_slint_core::partial_renderer::DirtyRegion;
use i_slint_core::renderer::DrawOutcome;

use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;

use crate::SkiaSharedContext;

pub trait RenderBuffer {
    fn with_buffer(
        &self,
        window: &Window,
        size: PhysicalWindowSize,
        render_callback: &mut dyn FnMut(
            NonZeroU32,
            NonZeroU32,
            skia_safe::ColorType,
            u8,
            &mut [u8],
        ) -> Result<
            Option<DirtyRegion>,
            i_slint_core::platform::PlatformError,
        >,
    ) -> Result<(), i_slint_core::platform::PlatformError>;

    /// featherplay patch: frees the buffer kept between frames (`Surface::release_buffer`).
    fn release(&self) {}
}

/// featherplay patch: the physical pixels the softbuffer surfaces have copied to their windows
/// so far (each present's damage rectangles, or the whole buffer without a damage region).
/// featherplay's frame log reads it around each paint.
pub static PRESENTED_PIXELS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (change 15, VENDORED.md): the user is moving or sizing featherplay's main
/// window by its frame (between WM_ENTERSIZEMOVE and WM_EXITSIZEMOVE); featherplay sets it.
/// Process-wide: another window drawn meanwhile (the mini player) may keep a buffer a little
/// larger than itself until its next change of size.
pub static LIVE_RESIZE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// featherplay patch (change 15): the pixel buffer to keep for a window of `want` physical
/// pixels, given the one there is (`have`, `(0, 0)` for none), during a live resize or not.
/// Out of one it's the window's size. During one it only grows: a side that fits stays, and a
/// side that doesn't gets a quarter more than the window needs, so the drag's next steps fit.
pub fn buffer_size(have: (u32, u32), want: (u32, u32), live: bool) -> (u32, u32) {
    if !live {
        return want;
    }
    let side = |have: u32, want: u32| if want <= have { have } else { want.saturating_add(want / 4) };
    (side(have.0, want.0), side(have.1, want.1))
}

/// featherplay patch (change 10, VENDORED.md): merges a present's damage rectangles
/// (`[x0, y0, x1, y1]`, physical pixels) that overlap or touch into their bounding box,
/// wherever the box covers no more pixels than the two did, and drops empty ones. Slint's
/// dirty region holds up to three rectangles that may overlap, and softbuffer's Win32 backend
/// BitBlts each one, so an overlap was copied twice: 15 Mpx in one frame of an 8.3 Mpx window.
pub fn coalesce_damage(rects: &mut Vec<[u32; 4]>) {
    fn area(r: &[u32; 4]) -> u64 {
        u64::from(r[2].saturating_sub(r[0])) * u64::from(r[3].saturating_sub(r[1]))
    }
    rects.retain(|r| area(r) > 0);
    'again: loop {
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let (a, b) = (rects[i], rects[j]);
                let meet = a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3];
                let bbox = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
                if meet && area(&bbox) <= area(&a) + area(&b) {
                    rects[i] = bbox;
                    rects.swap_remove(j);
                    continue 'again;
                }
            }
        }
        return;
    }
}

#[cfg(feature = "softbuffer")]
struct SoftbufferRenderBuffer {
    _context: softbuffer::Context<Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>>,
    surface: RefCell<
        softbuffer::Surface<
            Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
            Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
        >,
    >,
    /// featherplay patch (change 15): the size the surface's buffer has (`buffer_size`), and
    /// the window's size its last frame was painted at.
    buffer: std::cell::Cell<(u32, u32)>,
    painted: std::cell::Cell<(u32, u32)>,
}

#[cfg(feature = "softbuffer")]
impl RenderBuffer for SoftbufferRenderBuffer {
    fn with_buffer(
        &self,
        window: &Window,
        size: PhysicalWindowSize,
        render_callback: &mut dyn FnMut(
            NonZeroU32,
            NonZeroU32,
            skia_safe::ColorType,
            u8,
            &mut [u8],
        ) -> Result<
            Option<DirtyRegion>,
            i_slint_core::platform::PlatformError,
        >,
    ) -> Result<(), i_slint_core::platform::PlatformError> {
        let Some((width, height)): Option<(NonZeroU32, NonZeroU32)> =
            size.width.try_into().ok().zip(size.height.try_into().ok())
        else {
            // Nothing to render
            return Ok(());
        };

        let mut surface = self.surface.borrow_mut();

        // featherplay patch (change 15): during a live resize the buffer may be larger than
        // the window; the frame paints its top left, the buffer's rows as the stride. Windows
        // only: elsewhere the buffer is always the window's size, as upstream (a Wayland
        // surface takes its size from the buffer, so a larger one would grow the window).
        let live = cfg!(windows) && LIVE_RESIZE.load(std::sync::atomic::Ordering::Relaxed);
        let (buffer_width, buffer_height) =
            buffer_size(self.buffer.get(), (width.get(), height.get()), live);
        let (Some(buffer_width), Some(buffer_height)) =
            (NonZeroU32::new(buffer_width), NonZeroU32::new(buffer_height))
        else {
            return Ok(());
        };
        surface
            .resize(buffer_width, buffer_height)
            .map_err(|e| format!("Error resizing softbuffer surface: {e}"))?;
        self.buffer.set((buffer_width.get(), buffer_height.get()));

        let mut target_buffer = surface
            .buffer_mut()
            .map_err(|e| format!("Error retrieving softbuffer rendering buffer: {e}"))?;

        // A kept buffer holds the last frame at the window's old size: paint it whole. The
        // size counts as painted once the frame is (a failed one leaves it to the next).
        let resized = self.painted.get() != (width.get(), height.get());
        let age = if resized { 0 } else { target_buffer.age() };
        let rows = buffer_width.get() as usize * height.get() as usize;
        let dirty_region = render_callback(
            width,
            height,
            skia_safe::ColorType::BGRA8888,
            age,
            bytemuck::cast_slice_mut(&mut target_buffer[..rows]),
        )?;
        self.painted.set((width.get(), height.get()));

        if let Some(dirty_region) = dirty_region {
            let scale_factor = i_slint_core::lengths::ScaleFactor::new(window.scale_factor());

            let mut corners = dirty_region
                .iter()
                .map(|logical| {
                    let physical_rect = (logical.to_rect() * scale_factor).round_out();
                    let x: u32 = physical_rect.min_x().ceil() as _;
                    let y: u32 = physical_rect.min_y().ceil() as _;
                    let width = (physical_rect.width() as i32).max(1) as u32;
                    let height = (physical_rect.height() as i32).max(1) as u32;
                    [x, y, x.saturating_add(width), y.saturating_add(height)]
                })
                .collect::<Vec<_>>();
            // featherplay patch (change 10): each pixel copied once.
            coalesce_damage(&mut corners);
            let damage_rects = corners
                .iter()
                .filter_map(|&[x0, y0, x1, y1]| {
                    Some(softbuffer::Rect {
                        x: x0,
                        y: y0,
                        width: (x1 - x0).try_into().ok()?,
                        height: (y1 - y0).try_into().ok()?,
                    })
                })
                .collect::<Vec<_>>();
            // featherplay patch (change 57): skip present/BitBlt when nothing in the window changed
            // and the existing buffer was already painted at this size.
            if damage_rects.is_empty() && !resized && age > 0 {
                return Ok(());
            }
            // featherplay patch: what this present copies to the window, for its frame log.
            PRESENTED_PIXELS.fetch_add(
                damage_rects.iter().map(|r| u64::from(r.width.get()) * u64::from(r.height.get())).sum(),
                std::sync::atomic::Ordering::Relaxed,
            );
            target_buffer.present_with_damage(&damage_rects)
        } else {
            // featherplay patch: the whole buffer, for its frame log.
            PRESENTED_PIXELS.fetch_add(
                u64::from(width.get()) * u64::from(height.get()),
                std::sync::atomic::Ordering::Relaxed,
            );
            // featherplay patch (change 15): the window's part of the buffer.
            target_buffer.present_with_damage(&[softbuffer::Rect { x: 0, y: 0, width, height }])
        }
        .map_err(|e| format!("Error presenting softbuffer buffer after skia rendering: {e}"))?;

        Ok(())
    }

    /// featherplay patch: softbuffer's Win32 surface keeps one DIB section of the window's
    /// size (32 MB at 4K, private memory); shrunk to one pixel, it frees it. The next frame
    /// resizes it back, a new buffer of age 0 that the renderer paints whole.
    fn release(&self) {
        let one = NonZeroU32::MIN;
        if let Ok(mut surface) = self.surface.try_borrow_mut() {
            let _ = surface.resize(one, one);
            self.buffer.set((1, 1));
            self.painted.set((0, 0));
        }
    }
}

/// featherplay patch: whether `window`'s background is opaque. On Solid the software target
/// stays `AlphaType::Opaque` (keeping Skia's opaque-destination fast paths and exact pixels);
/// on a translucent window (e.g. a Windows system backdrop) it switches to `AlphaType::Premul`
/// so Skia preserves destination alpha accurately.
fn window_background_is_opaque(window: &Window) -> bool {
    let window_inner = i_slint_core::window::WindowInner::from_pub(window);
    window_inner.window_item_rc().is_none_or(|rc| {
        rc.downcast::<i_slint_core::items::WindowItem>()
            .is_none_or(|item| item.as_pin_ref().background().is_opaque())
    })
}

/// This surface renders into the given window using Skia's software rasterize.
pub struct SoftwareSurface {
    render_buffer: Box<dyn RenderBuffer>,
}

impl super::Surface for SoftwareSurface {
    #[cfg(feature = "softbuffer")]
    fn new(
        _shared_context: &SkiaSharedContext,
        window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
        display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
        _size: PhysicalWindowSize,
        _requested_graphics_api: Option<RequestedGraphicsAPI>,
        _transparent: bool,
    ) -> Result<Self, i_slint_core::platform::PlatformError> {
        let _context = softbuffer::Context::new(display_handle)
            .map_err(|e| format!("Error creating softbuffer context: {e}"))?;

        let surface =
            softbuffer::Surface::new(&_context, window_handle).map_err(|softbuffer_error| {
                format!("Error creating softbuffer surface: {softbuffer_error}")
            })?;

        let surface_access = Box::new(SoftbufferRenderBuffer {
            _context,
            surface: RefCell::new(surface),
            buffer: Default::default(),
            painted: Default::default(),
        });

        Ok(Self { render_buffer: surface_access })
    }

    #[cfg(not(feature = "softbuffer"))]
    fn new(
        _shared_context: &SkiaSharedContext,
        _window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
        _display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
        _size: PhysicalWindowSize,
        _requested_graphics_api: Option<RequestedGraphicsAPI>,
        _transparent: bool,
    ) -> Result<Self, i_slint_core::platform::PlatformError> {
        struct DummyBuffer;
        impl RenderBuffer for DummyBuffer {
            fn with_buffer(
                &self,
                _window: &Window,
                _size: PhysicalWindowSize,
                _render_callback: &mut dyn FnMut(
                    std::num::NonZeroU32,
                    std::num::NonZeroU32,
                    skia_safe::ColorType,
                    u8,
                    &mut [u8],
                ) -> Result<
                    Option<DirtyRegion>,
                    i_slint_core::platform::PlatformError,
                >,
            ) -> Result<(), i_slint_core::platform::PlatformError> {
                Err("Slint's Skia renderer compiled without the 'softbuffer' feature cannot render into a window".into())
            }
        }
        Ok(DummyBuffer.into())
    }

    fn name(&self) -> &'static str {
        "software"
    }

    fn resize_event(
        &self,
        _size: PhysicalWindowSize,
    ) -> Result<(), i_slint_core::platform::PlatformError> {
        Ok(())
    }

    fn render(
        &self,
        window: &Window,
        size: PhysicalWindowSize,
        callback: &dyn Fn(
            &skia_safe::Canvas,
            Option<&mut skia_safe::gpu::DirectContext>,
            u8,
        )
            -> Result<Option<DirtyRegion>, i_slint_core::platform::PlatformError>,
        pre_present_callback: &RefCell<Option<Box<dyn FnMut()>>>,
    ) -> Result<DrawOutcome, i_slint_core::platform::PlatformError> {
        let alpha_type = if window_background_is_opaque(window) {
            skia_safe::AlphaType::Opaque
        } else {
            skia_safe::AlphaType::Premul
        };
        self.render_buffer.with_buffer(
            window,
            size,
            &mut |width, height, pixel_format, age, pixels| {
                let image_info = crate::image_info(
                    (width.get() as i32, height.get() as i32),
                    pixel_format,
                    alpha_type,
                );
                // A scanout buffer may carry padding at the end of each row:
                // DRM dumb buffers have their pitch aligned by the driver, so a
                // 1366 px wide XRGB8888 row occupies 5504 bytes, not 5464.
                // Take the row length from the buffer, as the display does.
                let row_bytes = pixels.len() / height.get() as usize;
                let row_bytes = (row_bytes >= image_info.min_row_bytes()).then_some(row_bytes);
                let mut surface_borrow =
                    skia_safe::surfaces::wrap_pixels(&image_info, pixels, row_bytes, None)
                        .ok_or_else(|| {
                            "Error wrapping target buffer for rendering into with Skia".to_string()
                        })?;

                // featherplay patch (change 59): expose the wrapped raster surface to
                // `snapshot_active_surface` (used by `draw_cached_bar_blur` and downscaled
                // `draw_backdrop_blur`) strictly inside this block so `ActiveSurfaceGuard` drops
                // its `Surface` ref before `surface_borrow` drops and before `with_buffer` returns
                // (even on error or panic). `SkSurface_Raster::onNewImageSnapshot` always copies
                // pixels for external `wrap_pixels` surfaces, so snapshots never alias `pixels`.
                let dirty_region = {
                    let _active_surface = crate::ActiveSurfaceGuard::new((*surface_borrow).clone());
                    callback(surface_borrow.canvas(), None, age)?
                };

                let skipped = age > 0
                    && dirty_region.as_ref().is_some_and(|r| r.iter().all(|b| b.is_empty()));
                if !skipped
                    && let Some(pre_present_callback) = pre_present_callback.borrow_mut().as_mut()
                {
                    pre_present_callback();
                }

                Ok(dirty_region)
            },
        )?;
        Ok(DrawOutcome::Success)
    }

    fn bits_per_pixel(&self) -> Result<u8, i_slint_core::platform::PlatformError> {
        Ok(24)
    }

    // featherplay patch: see `RenderBuffer::release`.
    fn release_buffer(&self) {
        self.render_buffer.release();
    }

    fn use_partial_rendering(&self) -> bool {
        true
    }
}

impl<T: RenderBuffer + 'static> From<T> for SoftwareSurface {
    fn from(render_buffer: T) -> Self {
        Self { render_buffer: Box::new(render_buffer) }
    }
}

impl<T: RenderBuffer + 'static> RenderBuffer for Rc<T> {
    fn with_buffer(
        &self,
        window: &Window,
        size: PhysicalWindowSize,
        render_callback: &mut dyn FnMut(
            NonZeroU32,
            NonZeroU32,
            skia_safe::ColorType,
            u8,
            &mut [u8],
        ) -> Result<
            Option<DirtyRegion>,
            i_slint_core::platform::PlatformError,
        >,
    ) -> Result<(), i_slint_core::platform::PlatformError> {
        self.as_ref().with_buffer(window, size, render_callback)
    }

    // featherplay patch.
    fn release(&self) {
        self.as_ref().release();
    }
}
