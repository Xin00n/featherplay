// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

// cSpell: ignore upcasting
#![doc = include_str!("README.md")]
#![doc(html_logo_url = "https://slint.dev/logo/slint-logo-square-light.svg")]
#![cfg_attr(slint_nightly_test, feature(non_exhaustive_omitted_patterns_lint))]
#![cfg_attr(slint_nightly_test, warn(non_exhaustive_omitted_patterns))]

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use i_slint_core::Brush;
use i_slint_core::api::{
    GraphicsAPI, PhysicalSize as PhysicalWindowSize, RenderingNotifier, RenderingState,
    SetRenderingNotifierError, Window,
};
use i_slint_core::graphics::RequestedGraphicsAPI;
use i_slint_core::graphics::euclid::{self, Vector2D};
use i_slint_core::graphics::rendering_metrics_collector::RenderingMetricsCollector;
use i_slint_core::graphics::{BorderRadius, SharedPixelBuffer};
use i_slint_core::item_rendering::{ItemCache, ItemRenderer};
use i_slint_core::item_tree::ItemTreeWeak;
use i_slint_core::lengths::{LogicalPoint, LogicalRect, PhysicalPx, ScaleFactor};
use i_slint_core::partial_renderer::{DirtyRegion, PartialRenderingState};
use i_slint_core::platform::PlatformError;
use i_slint_core::renderer::DrawOutcome;
use i_slint_core::textlayout::sharedparley;
use i_slint_core::window::{WindowAdapter, WindowInner};

type PhysicalLength = euclid::Length<f32, PhysicalPx>;
type PhysicalRect = euclid::Rect<f32, PhysicalPx>;
type PhysicalSize = euclid::Size2D<f32, PhysicalPx>;
type PhysicalPoint = euclid::Point2D<f32, PhysicalPx>;
type PhysicalBorderRadius = BorderRadius<f32, PhysicalPx>;

mod cached_image;
mod font_cache;
mod itemrenderer;

// featherplay patch: the count of glyphs drawn as `.notdef` boxes (see `font_cache.rs`).
pub use font_cache::NOTDEF_GLYPHS;
// featherplay patch (change 69): the typefaces of fonts the app no longer draws with let go of.
pub use font_cache::{font_cache_len, release_fonts};
// featherplay patch (change 24): the app names the bank of rows its field is drawn from.
pub use cached_image::field_rows;
// featherplay patch (change 40, VENDORED.md): covers a GPU window keeps once.
pub use cached_image::{
    cover_image, covers_lost, covers_on_gpu_bytes, image_pixels, is_cover_on_gpu, is_lost_cover,
    keep_covers_once,
};

#[cfg(skia_backend_software)]
pub mod software_surface;

// featherplay patch: the OpenGL surface is compiled in only with the `opengl` feature, on
// Windows and Linux alike. Without it `default_opengl` still exists and its surface creation
// returns an error (`opengl_left_out_surface_factory`). See VENDORED.md.
#[cfg(all(
    any(not(target_vendor = "apple"), target_os = "macos"),
    feature = "opengl"
))]
pub mod opengl_surface;

#[cfg(skia_wgpu_vulkan)]
mod vulkan_handle;
#[cfg(feature = "wgpu-29")]
pub mod wgpu_29_surface;
#[cfg(feature = "wgpu-30")]
pub mod wgpu_30_surface;
#[cfg(any(feature = "wgpu-29", feature = "wgpu-30"))]
mod wgpu_renderer;
#[cfg(feature = "wgpu-29")]
pub use wgpu_renderer::SkiaWGPU29Renderer;
#[cfg(any(feature = "wgpu-29", feature = "wgpu-30"))]
#[allow(deprecated)]
pub use wgpu_renderer::SkiaWGPURenderer;
#[cfg(any(feature = "wgpu-29", feature = "wgpu-30"))]
pub use wgpu_renderer::SkiaWGPURendererGeneric;
#[cfg(feature = "wgpu-30")]
pub use wgpu_renderer::{SkiaWGPU30Renderer, SkiaWGPU30RendererExt};

use itemrenderer::to_skia_rect;
pub use skia_safe;

/// Returns the color space for Slint colors, decoded image pixels and raster buffers.
///
/// The components of a `slint::Color` are gamma encoded sRGB, not linear.
/// The same holds for the pixels of decoded images and for the 8-bit buffers Skia renders into,
/// which have no hardware transfer function of their own.
fn srgb_color_space() -> skia_safe::ColorSpace {
    skia_safe::ColorSpace::new_srgb()
}

fn linear_srgb_color_space() -> skia_safe::ColorSpace {
    skia_safe::ColorSpace::new_srgb_linear()
}

/// How a texture's format encodes the values it stores.
// Only WGPU hands us sRGB formats, so `Srgb` is unreachable in a build without it.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(crate) enum TextureEncoding {
    /// A UNORM format: the bytes are gamma encoded sRGB and the GPU converts nothing.
    Unorm,
    /// An sRGB format: the GPU decodes when sampling and encodes when storing.
    Srgb,
}

impl TextureEncoding {
    #[cfg(any(feature = "wgpu-29", feature = "wgpu-30"))]
    pub(crate) fn from_format_is_srgb(is_srgb: bool) -> Self {
        if is_srgb { Self::Srgb } else { Self::Unorm }
    }
}

/// Returns the color space to give Skia for a render target.
///
/// An sRGB attachment applies the transfer function when storing, so Skia has to hand it linear
/// values. A UNORM attachment stores what it is given, so Skia keeps working in gamma encoded
/// sRGB and no conversion happens at all.
// featherplay patch: unused without the OpenGL surface.
#[allow(dead_code)]
pub(crate) fn attachment_color_space(encoding: TextureEncoding) -> skia_safe::ColorSpace {
    match encoding {
        TextureEncoding::Srgb => linear_srgb_color_space(),
        TextureEncoding::Unorm => srgb_color_space(),
    }
}

/// Returns the color space to give Skia for a texture it samples from.
///
/// Sampling an sRGB texture decodes the transfer function in hardware, so the values that reach
/// Skia are linear. A UNORM texture is handed over untouched and its bytes are gamma encoded
/// sRGB by convention.
// Outside of WGPU the only caller is the OpenGL texture import, which iOS doesn't compile.
#[allow(dead_code)]
pub(crate) fn sampled_texture_color_space(encoding: TextureEncoding) -> skia_safe::ColorSpace {
    match encoding {
        TextureEncoding::Srgb => linear_srgb_color_space(),
        TextureEncoding::Unorm => srgb_color_space(),
    }
}

/// Describes a raster buffer to Skia, tagged as sRGB.
pub(crate) fn image_info(
    size: impl Into<skia_safe::ISize>,
    color_type: skia_safe::ColorType,
    alpha_type: skia_safe::AlphaType,
) -> skia_safe::ImageInfo {
    skia_safe::ImageInfo::new(size, color_type, alpha_type, srgb_color_space())
}

/// Builds a paint filled with a Slint color.
///
/// A paint holds its color as sRGB, per the `setColor` docs in Skia's `SkPaint.h`, which is the
/// space a `slint::Color` is already in. Skia converts from there to the target when drawing.
pub(crate) fn solid_paint(color: &i_slint_core::Color) -> skia_safe::Paint {
    let mut paint = skia_safe::Paint::default();
    paint.set_color(itemrenderer::to_skia_color(color));
    paint
}

/// Builds a shader of a single Slint color, see [`solid_paint`] for the color space.
pub(crate) fn color_shader(color: &i_slint_core::Color) -> skia_safe::Shader {
    skia_safe::shaders::color(itemrenderer::to_skia_color(color))
}

/// Builds the stops of a gradient, tagged as sRGB.
pub(crate) fn gradient_colors<'a>(
    colors: &'a [skia_safe::Color4f],
    pos: &'a [f32],
) -> skia_safe::gradient::Colors<'a> {
    skia_safe::gradient::Colors::new(
        colors,
        Some(pos),
        skia_safe::TileMode::Clamp,
        srgb_color_space(),
    )
}

/// Draws with `render` into a render target that `gr_context` allocates and reads it back,
/// for [`Surface::render_snapshot`].
#[cfg(skia_backend_wgpu)]
pub(crate) fn render_snapshot_on_gpu(
    gr_context: &mut skia_safe::gpu::DirectContext,
    size: PhysicalWindowSize,
    render: &mut dyn FnMut(
        &skia_safe::Canvas,
        &mut skia_safe::gpu::DirectContext,
    ) -> Result<(), PlatformError>,
) -> Result<SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>, PlatformError> {
    let target_info = image_info(
        (size.width as i32, size.height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Premul,
    );
    let mut target = skia_safe::gpu::surfaces::render_target(
        gr_context,
        skia_safe::gpu::Budgeted::No,
        &target_info,
        None,
        skia_safe::gpu::SurfaceOrigin::TopLeft,
        None,
        false,
        None,
    )
    .ok_or_else(|| PlatformError::from("Failed to create a Skia GPU surface for the snapshot"))?;

    {
        let _active_surface = ActiveSurfaceGuard::new(target.clone());
        render(target.canvas(), gr_context)?;
    }

    read_snapshot_pixels(&mut target, size)
}

fn read_snapshot_pixels(
    target: &mut skia_safe::Surface,
    size: PhysicalWindowSize,
) -> Result<SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>, PlatformError> {
    let mut pixels =
        SharedPixelBuffer::<i_slint_core::graphics::Rgba8Pixel>::new(size.width, size.height);
    // `Rgba8Pixel` is straight alpha, so Skia unpremultiplies while reading back.
    if !target.read_pixels(
        &target.image_info().with_alpha_type(skia_safe::AlphaType::Unpremul),
        pixels.make_mut_bytes(),
        size.width as usize * 4,
        (0, 0),
    ) {
        return Err("Failed to read the snapshot back from the Skia surface".into());
    }
    Ok(pixels)
}

#[cfg(skia_backend_wgpu)]
fn default_wgpu_surface_factory(
    context: &SkiaSharedContext,
    window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Sync + Send>,
    display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Sync + Send>,
    size: PhysicalWindowSize,
    requested_graphics_api: Option<RequestedGraphicsAPI>,
    transparent: bool,
) -> Result<Box<dyn Surface>, PlatformError> {
    core::cfg_select! {
        feature = "wgpu-30" => {
            surface_factory::<wgpu_30_surface::WGPUSurface>(
                context,
                window_handle,
                display_handle,
                size,
                requested_graphics_api,
                transparent,
            )
        }
        _ => {
            surface_factory::<wgpu_29_surface::WGPUSurface>(
                context,
                window_handle,
                display_handle,
                size,
                requested_graphics_api,
                transparent,
            )
        }
    }
}

#[cfg(all(target_vendor = "apple", skia_backend_wgpu))]
fn metal_wgpu_surface_factory(
    context: &SkiaSharedContext,
    window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Sync + Send>,
    display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Sync + Send>,
    size: PhysicalWindowSize,
    requested_graphics_api: Option<RequestedGraphicsAPI>,
    transparent: bool,
) -> Result<Box<dyn Surface>, PlatformError> {
    default_wgpu_surface_factory(
        context,
        window_handle,
        display_handle,
        size,
        Some(requested_graphics_api.unwrap_or(RequestedGraphicsAPI::Metal)),
        transparent,
    )
}

#[cfg(skia_wgpu_vulkan)]
fn vulkan_wgpu_surface_factory(
    context: &SkiaSharedContext,
    window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Sync + Send>,
    display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Sync + Send>,
    size: PhysicalWindowSize,
    requested_graphics_api: Option<RequestedGraphicsAPI>,
    transparent: bool,
) -> Result<Box<dyn Surface>, PlatformError> {
    default_wgpu_surface_factory(
        context,
        window_handle,
        display_handle,
        size,
        Some(requested_graphics_api.unwrap_or(RequestedGraphicsAPI::Vulkan)),
        transparent,
    )
}

#[cfg(all(target_family = "windows", skia_backend_wgpu))]
fn direct3d_wgpu_surface_factory(
    context: &SkiaSharedContext,
    window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Sync + Send>,
    display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Sync + Send>,
    size: PhysicalWindowSize,
    requested_graphics_api: Option<RequestedGraphicsAPI>,
    transparent: bool,
) -> Result<Box<dyn Surface>, PlatformError> {
    default_wgpu_surface_factory(
        context,
        window_handle,
        display_handle,
        size,
        Some(requested_graphics_api.unwrap_or(RequestedGraphicsAPI::Direct3D)),
        transparent,
    )
}

#[cfg(skia_windowed)]
fn create_default_surface(
    context: &SkiaSharedContext,
    window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Sync + Send>,
    display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Sync + Send>,
    size: PhysicalWindowSize,
    requested_graphics_api: Option<RequestedGraphicsAPI>,
    transparent: bool,
) -> Result<Box<dyn Surface>, PlatformError> {
    #[cfg(feature = "unstable-wgpu-29")]
    if matches!(requested_graphics_api, Some(RequestedGraphicsAPI::WGPU29(..))) {
        // user explicitly asked for wgpu29 even if 30 is enabled
        return surface_factory::<wgpu_29_surface::WGPUSurface>(
            context,
            window_handle,
            display_handle,
            size,
            requested_graphics_api,
            transparent,
        );
    }
    #[cfg(feature = "unstable-wgpu-30")]
    if matches!(requested_graphics_api, Some(RequestedGraphicsAPI::WGPU30(..))) {
        // this is also what would happen if we got the default wgpu surface since 30 is newest
        return surface_factory::<wgpu_30_surface::WGPUSurface>(
            context,
            window_handle,
            display_handle,
            size,
            requested_graphics_api,
            transparent,
        );
    }

    let candidates: [(&str, SurfaceFactoryFn); _] = [
        // vulkan feature enables but also prioritizes vulkan
        #[cfg(all(feature = "vulkan", skia_wgpu_vulkan))]
        ("wgpu", vulkan_wgpu_surface_factory),
        // opengl feature enables but also prioritizes opengl
        #[cfg(all(feature = "opengl", any(not(target_vendor = "apple"), target_os = "macos")))]
        ("opengl", surface_factory::<opengl_surface::OpenGLSurface>),
        #[cfg(skia_backend_wgpu)]
        ("wgpu", default_wgpu_surface_factory),
        #[cfg(all(not(feature = "opengl"), skia_backend_opengl))]
        ("opengl", surface_factory::<opengl_surface::OpenGLSurface>),
        #[cfg(skia_backend_softbuffer)]
        ("software", surface_factory::<software_surface::SoftwareSurface>),
    ];

    let mut errors = Vec::new();
    for (index, (name, factory)) in candidates.iter().enumerate() {
        match factory(
            context,
            window_handle.clone(),
            display_handle.clone(),
            size,
            requested_graphics_api.clone(),
            transparent,
        ) {
            Ok(surface) => {
                // featherplay patch (GPU): why the candidates before it failed, for
                // `make_surface` to tell the app.
                if !errors.is_empty() {
                    FALLEN_BACK_BECAUSE.set(Some(errors.join(", ")));
                }
                return Ok(surface);
            }
            Err(err) => {
                i_slint_core::debug_log!(
                    "Failed to initialize Skia {} surface: {} .{}",
                    name,
                    err,
                    if index != candidates.len().saturating_sub(1) {
                        " Falling back to the next surface candidate"
                    } else {
                        ""
                    }
                );
                errors.push(format!("{name}: {err}"));
            }
        }
    }

    Err(if errors.is_empty() {
        "No Skia surface implementation was enabled at compile time".into()
    } else {
        format!("Could not initialize any Skia surface. Tried {}", errors.join(", ")).into()
    })
}

/// featherplay patch (GPU, change 39): the area `region`'s rectangles cover, each part once
/// (they may overlap; there are at most three).
#[cfg_attr(not(feature = "wgpu-30"), allow(dead_code))]
/// featherplay patch (GPU, change 43): the GPU frames drawn a dirty rectangle at a time.
#[doc(hidden)]
pub static GPU_SPLIT_FRAMES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 43): a GPU frame's dirty rectangles whose bounds are at
/// most this much larger than the rectangles' areas together are drawn as their bounds.
const MERGE_SHARE: f32 = 1.25;

pub(crate) fn covered_area(region: &DirtyRegion) -> f32 {
    let mut rects = [euclid::Box2D::zero(); DirtyRegion::MAX_COUNT];
    let mut count = 0;
    for (slot, rect) in rects.iter_mut().zip(region.iter()) {
        *slot = rect;
        count += 1;
    }
    // Inclusion and exclusion over every non-empty set of the rectangles.
    (1u32..1 << count)
        .map(|set| {
            let mut parts = (0..count).filter(|i| set & (1 << i) != 0).map(|i| rects[i]);
            let first = parts.next();
            let common = parts.fold(first, |acc, rect| acc.and_then(|acc| acc.intersection(&rect)));
            let area = common.map_or(0.0, |rect| rect.area());
            if set.count_ones() % 2 == 1 { area } else { -area }
        })
        .sum()
}

enum DirtyRegionDebugMode {
    NoDebug,
    Visualize,
    Log,
}

impl Default for DirtyRegionDebugMode {
    fn default() -> Self {
        match std::env::var("SLINT_SKIA_PARTIAL_RENDERING").as_deref() {
            Ok("visualize") => DirtyRegionDebugMode::Visualize,
            Ok("log") => DirtyRegionDebugMode::Log,
            _ => DirtyRegionDebugMode::NoDebug,
        }
    }
}

fn create_partial_renderer_state(
    maybe_surface: Option<&dyn Surface>,
) -> Option<PartialRenderingState> {
    maybe_surface
        .map_or_else(
            || std::env::var("SLINT_SKIA_PARTIAL_RENDERING").as_deref().is_ok(),
            |surface| surface.use_partial_rendering(),
        )
        .then(PartialRenderingState::default)
}

#[derive(Default)]
struct SkiaSharedContextInner {
    // Weak: the surfaces own these, see `SharedWgpuState`.
    #[cfg(feature = "wgpu-29")]
    wgpu_29_state: RefCell<Weak<wgpu_29_surface::SharedWgpuState>>,
    #[cfg(feature = "wgpu-30")]
    wgpu_30_state: RefCell<Weak<wgpu_30_surface::SharedWgpuState>>,
}

/// This data structure contains data that's intended to be shared across several instances of SkiaRenderer.
/// For example, for Vulkan rendering, this shares the Vulkan instance.
///
/// Create an instance once and pass clones of it to the difference constructor functions, to ensure most
/// efficient resource usage.
#[derive(Clone, Default)]
pub struct SkiaSharedContext(#[allow(dead_code)] Rc<SkiaSharedContextInner>);

/// featherplay patch (GPU, change 54): how many times the cached frosted bar backdrop was
/// recomputed (snapshotted & blurred); stays constant during seek-bar / clock / hover ticks
/// strictly inside the bar.
#[doc(hidden)]
pub static BAR_BLUR_RECOMPUTES: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(0);

/// featherplay patch (change 72): a group blur the renderer keeps (`group_blur_images`): its
/// size and its image's in physical pixels, its sigma in physical pixels, and whether it's a
/// glow. For featherplay's tests.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct GroupBlurImage {
    pub size: (i32, i32),
    pub image: (i32, i32),
    pub sigma: f32,
    pub glow: bool,
}

/// featherplay patch (GPU, changes 65 and 67): how many frames after a compaction let go of the
/// textures the renderer kept from before it (and moved the covers'); for featherplay's tests.
#[doc(hidden)]
pub static BLURS_LET_GO_AFTER_COMPACTION: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(0);

/// featherplay patch (change 60): one item painted before the cached frosted bar blur whose
/// clipped screen rect intersects the bar's logical rect.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct BehindBarItem {
    pub(crate) tree_ptr: usize,
    pub(crate) index: u32,
    pub(crate) screen_rect: [u32; 4],
    pub(crate) transform: [u32; 6],
    pub(crate) clips: bool,
}

/// featherplay patch (change 60): behind-bar state captured alongside a cached frosted bar blur
/// so `render_components_to_canvas` can distinguish behind-bar changes strictly inside
/// `device_rect` (list row hover, cover fade-in, spinner, item appear/disappear) from
/// bar-internal updates (seek bar, clock, volume, bar buttons).
pub(crate) struct BehindBarSnapshot {
    pub(crate) bar_item: (usize, u32),
    pub(crate) logical_rect: LogicalRect,
    pub(crate) window_background: Option<Brush>,
    pub(crate) behind_items: Vec<BehindBarItem>,
    pub(crate) item_trackers:
        Vec<std::pin::Pin<Box<i_slint_core::properties::PropertyTracker<true>>>>,
}

impl Drop for BehindBarSnapshot {
    fn drop(&mut self) {
        // Mark any still-attached outer `PartialRenderer` trackers dirty before dropping so they
        // never lose their subscription to underlying Slint properties.
        for tracker in &self.item_trackers {
            tracker.set_dirty();
        }
    }
}

/// featherplay patch (GPU, change 54 & 60): cached blurred backdrop texture for `BottomBar`'s
/// frosted glass surface (`border_color == #00000001`, `border_width >= 2.0`), invalidated
/// whenever a dirty rect extends outside `device_rect` or any behind-bar state changes inside it.
pub(crate) struct CachedBarBlur {
    pub(crate) device_rect: skia_safe::IRect,
    pub(crate) sigma_bits: u32,
    pub(crate) image: skia_safe::Image,
    pub(crate) behind: Option<BehindBarSnapshot>,
}

/// featherplay patch (change 60): pointer identity for an `ItemTreeRc`, matching `ItemCache`.
#[inline]
pub(crate) fn item_tree_key(component: &i_slint_core::item_tree::ItemTreeRc) -> usize {
    (&**component) as *const _ as usize
}

#[inline]
fn f32_bits(v: f32) -> u32 {
    if v == 0.0 { 0.0f32.to_bits() } else { v.to_bits() }
}

#[inline]
fn rect_bits(r: LogicalRect) -> [u32; 4] {
    [
        f32_bits(r.origin.x),
        f32_bits(r.origin.y),
        f32_bits(r.size.width),
        f32_bits(r.size.height),
    ]
}

#[inline]
fn transform_bits(t: &i_slint_core::lengths::ItemTransform) -> [u32; 6] {
    [
        f32_bits(t.m11),
        f32_bits(t.m12),
        f32_bits(t.m21),
        f32_bits(t.m22),
        f32_bits(t.m31),
        f32_bits(t.m32),
    ]
}

fn bar_screen_rect(
    rect: &LogicalRect,
    transform: &i_slint_core::lengths::ItemTransform,
    clipped: &LogicalRect,
) -> Option<LogicalRect> {
    if !rect.origin.is_finite() || rect.is_empty() {
        return None;
    }
    let rect = rect.cast();
    let transformed =
        if (transform.m11, transform.m12, transform.m21, transform.m22) == (1., 0., 0., 1.) {
            rect.translate(euclid::vec2(transform.m31, transform.m32))
        } else {
            transform.outer_transformed_rect(&rect)
        };
    transformed.cast().intersection(clipped)
}

fn is_bar_blur_sentinel_item(
    item: std::pin::Pin<i_slint_core::items::ItemRef<'_>>,
    geom: &LogicalRect,
) -> bool {
    if geom.size.width <= 0.0 || geom.size.height <= 0.0 {
        return false;
    }
    let sentinel = i_slint_core::Color::from_argb_u8(1, 0, 0, 0);
    if let Some(rect) = i_slint_core::items::ItemRef::downcast_pin::<
        i_slint_core::items::BasicBorderRectangle,
    >(item) {
        return rect.border_width().get() >= 2.0
            && matches!(rect.border_color(), Brush::SolidColor(c) if c == sentinel);
    }
    if let Some(rect) =
        i_slint_core::items::ItemRef::downcast_pin::<i_slint_core::items::BorderRectangle>(item)
    {
        return rect.border_width().get() >= 2.0
            && matches!(rect.border_color(), Brush::SolidColor(c) if c == sentinel);
    }
    false
}

#[derive(Clone, Copy)]
struct BehindBarWalkState {
    transform: i_slint_core::lengths::ItemTransform,
    clipped: LogicalRect,
}

/// featherplay patch (change 60): locates the active cached-bar-blur sentinel item in painter's
/// order without registering property dependencies.
fn find_bar_blur_item(
    components: &[(ItemTreeWeak, LogicalPoint)],
    logical_window_size: i_slint_core::lengths::LogicalSize,
    scale_factor: ScaleFactor,
    canvas_bounds: skia_safe::IRect,
) -> Option<((usize, u32), LogicalRect, skia_safe::IRect)> {
    if canvas_bounds.is_empty() {
        return None;
    }
    let mut found = None;
    i_slint_core::properties::evaluate_no_tracking(|| {
        for (component, origin) in components {
            let Some(component) = ItemTreeWeak::upgrade(component) else {
                continue;
            };
            let initial = BehindBarWalkState {
                transform: i_slint_core::lengths::ItemTransform::translation(origin.x, origin.y),
                clipped: LogicalRect::from_size(logical_window_size),
            };
            i_slint_core::item_tree::visit_items(
                &component,
                i_slint_core::item_tree::TraversalOrder::BackToFront,
                |component, item, index, state| {
                    let item_rc = i_slint_core::items::ItemRc::new(component.clone(), index);
                    let geom = item_rc.geometry();
                    let clips = item.as_ref().clips_children();
                    let local_transform = if let Some(ct) = item_rc.children_transform() {
                        ct.then_translate(geom.origin.to_vector().cast())
                    } else {
                        i_slint_core::lengths::ItemTransform::translation(
                            geom.origin.x,
                            geom.origin.y,
                        )
                    };
                    let child_transform = local_transform.then(&state.transform);
                    let is_translate = (
                        child_transform.m11,
                        child_transform.m12,
                        child_transform.m21,
                        child_transform.m22,
                    ) == (1., 0., 0., 1.);
                    if is_translate
                        && is_bar_blur_sentinel_item(item, &geom)
                        && let Some(logical_rect) =
                            bar_screen_rect(&geom, &state.transform, &state.clipped)
                    {
                        let phys = (logical_rect * scale_factor).round_out();
                        let dev_irect = skia_safe::IRect::from_ltrb(
                            phys.min_x() as i32,
                            phys.min_y() as i32,
                            phys.max_x() as i32,
                            phys.max_y() as i32,
                        );
                        if let Some(device_rect) =
                            skia_safe::IRect::intersect(&dev_irect, &canvas_bounds)
                        {
                            found = Some((
                                (item_tree_key(component), index),
                                logical_rect,
                                device_rect,
                            ));
                            return i_slint_core::item_tree::ItemVisitorResult::Abort;
                        }
                    }
                    let new_clipped = if clips {
                        bar_screen_rect(&geom, &state.transform, &state.clipped).unwrap_or_default()
                    } else {
                        state.clipped
                    };
                    if clips && new_clipped.is_empty() {
                        return i_slint_core::item_tree::ItemVisitorResult::SkipChildren;
                    }
                    if let Some(opacity) =
                        i_slint_core::items::ItemRef::downcast_pin::<i_slint_core::items::Opacity>(
                            item,
                        )
                        && opacity.opacity() <= 0.0
                    {
                        return i_slint_core::item_tree::ItemVisitorResult::SkipChildren;
                    }
                    i_slint_core::item_tree::ItemVisitorResult::Continue(BehindBarWalkState {
                        transform: child_transform,
                        clipped: new_clipped,
                    })
                },
                initial,
            );
            if found.is_some() {
                break;
            }
        }
    });
    found
}

enum BehindBarWalkMode<'a> {
    Capture(&'a mut Vec<BehindBarItem>),
    Verify { expected: &'a [BehindBarItem], cursor: usize, changed: bool },
}

/// featherplay patch (change 60): walks items painted before `bar_item` whose clipped screen rect
/// intersects `bar_logical_rect`, pruning `Clip` subtrees outside `bar_logical_rect` and aborting
/// at `bar_item`. Shared between capture and verify so both see the exact same painter's order.
fn walk_behind_bar_items(
    components: &[(ItemTreeWeak, LogicalPoint)],
    window_adapter: &Rc<dyn WindowAdapter>,
    logical_window_size: i_slint_core::lengths::LogicalSize,
    bar_item: (usize, u32),
    bar_logical_rect: LogicalRect,
    mode: &mut BehindBarWalkMode<'_>,
) -> bool {
    let expected_bar_bits = rect_bits(bar_logical_rect);
    let mut reached_bar = false;
    let mut bar_rect_matches = false;
    i_slint_core::properties::evaluate_no_tracking(|| {
        for (component, origin) in components {
            let Some(component) = ItemTreeWeak::upgrade(component) else {
                continue;
            };
            let initial = BehindBarWalkState {
                transform: i_slint_core::lengths::ItemTransform::translation(origin.x, origin.y),
                clipped: LogicalRect::from_size(logical_window_size),
            };
            i_slint_core::item_tree::visit_items(
                &component,
                i_slint_core::item_tree::TraversalOrder::BackToFront,
                |component, item, index, state| {
                    let tree_ptr = item_tree_key(component);
                    let item_rc = i_slint_core::items::ItemRc::new(component.clone(), index);
                    let geom = item_rc.geometry();
                    if (tree_ptr, index) == bar_item {
                        reached_bar = true;
                        bar_rect_matches =
                            bar_screen_rect(&geom, &state.transform, &state.clipped)
                                .is_some_and(|r| rect_bits(r) == expected_bar_bits);
                        return i_slint_core::item_tree::ItemVisitorResult::Abort;
                    }
                    let clips = item.as_ref().clips_children();
                    let local_transform = if let Some(ct) = item_rc.children_transform() {
                        ct.then_translate(geom.origin.to_vector().cast())
                    } else {
                        i_slint_core::lengths::ItemTransform::translation(
                            geom.origin.x,
                            geom.origin.y,
                        )
                    };
                    let child_transform = local_transform.then(&state.transform);
                    let bounding_rect = if clips {
                        geom
                    } else {
                        item_rc.bounding_rect(&geom, window_adapter)
                    };
                    let screen_rect =
                        bar_screen_rect(&bounding_rect, &state.transform, &state.clipped);
                    let new_clipped = if clips {
                        screen_rect.unwrap_or_default()
                    } else {
                        state.clipped
                    };
                    if clips
                        && (new_clipped.is_empty() || !new_clipped.intersects(&bar_logical_rect))
                    {
                        return i_slint_core::item_tree::ItemVisitorResult::SkipChildren;
                    }
                    if let Some(opacity) =
                        i_slint_core::items::ItemRef::downcast_pin::<i_slint_core::items::Opacity>(
                            item,
                        )
                        && opacity.opacity() <= 0.0
                    {
                        return i_slint_core::item_tree::ItemVisitorResult::SkipChildren;
                    }
                    if let Some(sr) = screen_rect
                        && sr.intersects(&bar_logical_rect)
                    {
                        let entry = BehindBarItem {
                            tree_ptr,
                            index,
                            screen_rect: rect_bits(sr),
                            transform: transform_bits(&state.transform),
                            clips,
                        };
                        match mode {
                            BehindBarWalkMode::Capture(vec) => vec.push(entry),
                            BehindBarWalkMode::Verify { expected, cursor, changed } => {
                                if expected.get(*cursor) != Some(&entry) {
                                    *changed = true;
                                    return i_slint_core::item_tree::ItemVisitorResult::Abort;
                                }
                                *cursor += 1;
                            }
                        }
                    }
                    i_slint_core::item_tree::ItemVisitorResult::Continue(BehindBarWalkState {
                        transform: child_transform,
                        clipped: new_clipped,
                    })
                },
                initial,
            );
            if reached_bar
                || matches!(mode, BehindBarWalkMode::Verify { changed: true, .. })
            {
                break;
            }
        }
    });
    if !reached_bar || !bar_rect_matches {
        return false;
    }
    match mode {
        BehindBarWalkMode::Capture(_) => true,
        BehindBarWalkMode::Verify { expected, cursor, changed } => {
            !*changed && *cursor == expected.len()
        }
    }
}

fn verify_behind_bar_items(
    components: &[(ItemTreeWeak, LogicalPoint)],
    window_adapter: &Rc<dyn WindowAdapter>,
    logical_window_size: i_slint_core::lengths::LogicalSize,
    behind: &BehindBarSnapshot,
) -> bool {
    let mut mode = BehindBarWalkMode::Verify {
        expected: &behind.behind_items,
        cursor: 0,
        changed: false,
    };
    walk_behind_bar_items(
        components,
        window_adapter,
        logical_window_size,
        behind.bar_item,
        behind.logical_rect,
        &mut mode,
    )
}

/// featherplay patch (change 58): cached pre-blurred image for a `visit_opacity` group blur / glow
/// item, invalidated automatically via `ItemCache` on child property changes or when size, sigma,
/// mode, or canvas backend changes. Tracks last-drawn frame and device bounds so stale off-page or
/// scrolled-out entries are evicted after repaints without thrashing partial frames.
#[derive(Clone)]
pub(crate) struct CachedGroupBlur {
    pub(crate) size: skia_safe::ISize,
    pub(crate) sigma_bits: u32,
    pub(crate) is_glow: bool,
    pub(crate) is_gpu: bool,
    pub(crate) last_frame: u64,
    pub(crate) last_mapped_rect: skia_safe::Rect,
    pub(crate) last_visible_rect: skia_safe::Rect,
    pub(crate) image: skia_safe::Image,
}

impl CachedGroupBlur {
    pub(crate) fn byte_size(&self) -> usize {
        self.image.image_info().compute_min_byte_size()
    }
}

thread_local! {
    /// featherplay patch (GPU, change 54): active target `skia_safe::Surface` for the frame being
    /// drawn, allowing cached backdrop blurs to snapshot the already-rendered backdrop behind them
    /// without `ItemRef::BackdropBlur` triggering `expand_to_backdrop_blurs()`.
    static ACTIVE_SNAPSHOT_SURFACE: RefCell<Option<skia_safe::Surface>> = const { RefCell::new(None) };
}

pub(crate) struct ActiveSurfaceGuard(Option<skia_safe::Surface>);

impl ActiveSurfaceGuard {
    pub(crate) fn new(surface: skia_safe::Surface) -> Self {
        let prev = ACTIVE_SNAPSHOT_SURFACE.with_borrow_mut(|slot| slot.replace(surface));
        Self(prev)
    }
}

impl Drop for ActiveSurfaceGuard {
    fn drop(&mut self) {
        ACTIVE_SNAPSHOT_SURFACE.with_borrow_mut(|slot| *slot = self.0.take());
    }
}

pub(crate) fn has_active_surface() -> bool {
    ACTIVE_SNAPSHOT_SURFACE.with_borrow(|slot| slot.is_some())
}

pub(crate) fn snapshot_active_surface(bounds: skia_safe::IRect) -> Option<skia_safe::Image> {
    ACTIVE_SNAPSHOT_SURFACE
        .with_borrow_mut(|slot| slot.as_mut()?.image_snapshot_with_bounds(bounds))
}

/// Use the SkiaRenderer when implementing a custom Slint platform where you deliver events to
/// Slint and want the scene to be rendered using Skia as underlying graphics library.
pub struct SkiaRenderer {
    maybe_window_adapter: RefCell<Option<Weak<dyn WindowAdapter>>>,
    rendering_notifier: RefCell<Option<Box<dyn RenderingNotifier>>>,
    has_rendering_notifier: Cell<bool>,
    image_cache: ItemCache<Option<skia_safe::Image>>,
    layer_cache: ItemCache<Option<(PhysicalPoint, skia_safe::Image)>>,
    path_cache: ItemCache<Option<(Vector2D<f32, PhysicalPx>, skia_safe::Path)>>,
    box_shadow_cache: itemrenderer::SkiaBoxShadowCache,
    /// featherplay patch (change 58): cached pre-blurred images for `visit_opacity` group blur / glow.
    group_blur_cache: ItemCache<Option<CachedGroupBlur>>,
    /// featherplay patch (change 58): monotonic non-zero frame counter for `group_blur_cache` eviction.
    group_blur_frame: Cell<u64>,
    /// featherplay patch (GPU, changes 65 and 67): `wgpu_30_surface::GPU_COMPACTIONS` as of the
    /// last frame, so the frame after a compaction lets go of the textures made before it.
    #[cfg(skia_backend_wgpu)]
    seen_gpu_compactions: Cell<u64>,
    /// featherplay patch (change 59): last seen window scale factor (bits), used to clear
    /// thread-local `RINGS` and `SHADOW_MASKS` on DPI changes.
    last_scale_factor_bits: Cell<u32>,
    text_layout_cache: sharedparley::TextLayoutCache,
    /// featherplay patch (GPU, change 54): cached blurred backdrop for the frosted player bar.
    cached_bar_blur: RefCell<Option<CachedBarBlur>>,
    /// featherplay patch (change 60): set by `mark_dirty_region` when external damage intersects
    /// the cached frosted bar, forcing a backdrop recompute on the next frame.
    bar_force_dirty: Cell<bool>,
    /// featherplay patch (change 62): the last search for the frosted bar's marker found none,
    /// and no marker has been drawn since, so `find_bar_blur_item`'s walk is skipped.
    bar_marker_absent: Cell<bool>,
    rendering_metrics_collector: RefCell<Option<Rc<RenderingMetricsCollector>>>,
    rendering_first_time: Cell<bool>,
    /// featherplay patch: a zero size was passed to `resize` (the window shows nothing), and
    /// no other size since: frames are skipped, so nothing comes back until it shows.
    parked: Cell<bool>,
    /// featherplay patch (change 30): the last frame drawn evaluated an animation still running
    /// (`animated_in_last_frame`).
    animated: Cell<bool>,
    /// featherplay patch (change 33): a frame was drawn on a surface that draws whole frames,
    /// past the partial renderer, so its caches no longer match the window.
    partial_stale: Cell<bool>,
    /// featherplay patch (GPU, change 39): a snapshot of a window whose GPU surface keeps its
    /// frame is being drawn: past the partial renderer, so the damage stays for the next frame.
    snapshotting: Cell<bool>,
    /// featherplay patch (GPU): the window's handles, kept so a GPU surface dropped
    /// while the window shows nothing can be made again when it shows.
    window_handles: RefCell<Option<WindowHandles>>,
    /// featherplay patch (GPU, change 46): a windowless renderer whose GPU surface is a screen
    /// (`WGPUSurface::new_screen`) lets it go and makes it again as a window's (`resize`).
    remakes_screen: Cell<bool>,
    /// featherplay patch (GPU): the GPU couldn't make this window a surface, so it
    /// draws in software until the app starts again.
    fell_back: Cell<bool>,
    /// featherplay patch (GPU): this window may draw on the GPU (`gpu_for_new_windows`
    /// was on when it was made); otherwise it always draws in software.
    may_use_gpu: bool,
    surface: RefCell<Option<Box<dyn Surface>>>,
    surface_factory: SurfaceFactoryFn,
    pre_present_callback: RefCell<Option<Box<dyn FnMut()>>>,
    partial_rendering_state: Option<PartialRenderingState>,
    dirty_region_debug_mode: DirtyRegionDebugMode,
    /// Tracking dirty regions indexed by buffer age - 1. More than 3 back buffers aren't supported, but also unlikely to happen.
    dirty_region_history: RefCell<[DirtyRegion; 3]>,
    shared_context: SkiaSharedContext,
}

/// featherplay patch (GPU): the app's choice of the processor over the GPU, for
/// the surfaces made from now on (`prefer_software`).
static PREFER_SOFTWARE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// featherplay patch (GPU): surfaces made from now on draw in software (`true`) or
/// as the renderer's factory makes them (GPU first). A window takes it at its next surface: at
/// creation, or when it shows again after a zero `resize`, which lets go of a surface of the
/// other kind.
pub fn prefer_software(on: bool) {
    PREFER_SOFTWARE.store(on, core::sync::atomic::Ordering::Relaxed);
}

/// featherplay patch (GPU): renderers made from now on may draw on the GPU
/// (`gpu_for_new_windows`).
static GPU_FOR_NEW_WINDOWS: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// featherplay patch (GPU): whether the windows made from now on may draw on the
/// GPU. Off (the default), a window draws in software whatever the renderer's factory makes:
/// the app turns it on around its main window only, so its small windows don't each hold a
/// GPU device and swapchain.
pub fn gpu_for_new_windows(on: bool) {
    GPU_FOR_NEW_WINDOWS.store(on, core::sync::atomic::Ordering::Relaxed);
}

/// featherplay patch (GPU): called once, with the reason, when the GPU can't make a
/// window's surface and the window draws in software instead (`on_gpu_fallback`).
static GPU_FALLBACK_HOOK: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

/// featherplay patch (GPU): `hook` hears of the first window that couldn't draw on
/// the GPU. That window draws in software from then on, whatever `prefer_software` says, until
/// the app starts again.
pub fn on_gpu_fallback(hook: fn(&str)) {
    let _ = GPU_FALLBACK_HOOK.set(hook);
}

/// featherplay patch (GPU): told what each new surface of a window that may draw on the GPU
/// (`gpu_for_new_windows`) draws with (`on_drawing`).
static DRAWING_HOOK: std::sync::OnceLock<fn(Option<&str>)> = std::sync::OnceLock::new();

/// featherplay patch (GPU): `hook` hears, each time a window that may draw on the GPU gets a
/// new surface (made, switched, made again after it was let go of), what it draws with: the
/// graphics card's name (`""` when it has none), or `None` for the processor.
pub fn on_drawing(hook: fn(Option<&str>)) {
    let _ = DRAWING_HOOK.set(hook);
}

/// featherplay patch (GPU, change 53): whether [`prepare_gpu`]'s warm-up compiles Gaussian blur
/// and glow shaders on the `featherplay-gpu` thread. Call before [`prepare_gpu`] using the app's
/// visual-effects settings (`frosted_glass || lyrics_effects`).
pub fn warm_visual_effects(on: bool) {
    #[cfg(feature = "wgpu-30")]
    wgpu_30_surface::set_warm_visual_effects(on);
    #[cfg(not(feature = "wgpu-30"))]
    let _ = on;
}

/// featherplay patch (GPU, change 53): forces the next zero-size `resize` on this thread to drop
/// the GPU surface unconditionally, bypassing `rendering_first_time` and `parked` races.
pub fn drop_gpu_on_next_zero_resize() {
    FORCE_DROP_SURFACE.set(true);
}

/// featherplay patch (GPU): starts making the GPU device on a thread of its own, before any
/// window exists, for the next window that draws on the GPU: it's made while the app makes
/// its window. Call it only when such a window will be made soon: what it makes is held until
/// one takes it. A failure is that window's, which then draws in software. Without wgpu in
/// the build, it does nothing.
pub fn prepare_gpu() {
    #[cfg(feature = "wgpu-30")]
    wgpu_30_surface::prepare();
}

/// featherplay patch (GPU, change 56): drops any unused pre-warmed GPU device and Skia context
/// queued by [`prepare_gpu`], ensuring no orphaned D3D12 device remains allocated while hidden.
pub fn discard_prepared_gpu() {
    #[cfg(feature = "wgpu-30")]
    wgpu_30_surface::discard_prepared();
}

/// featherplay patch (GPU, change 38): how long [`prepare_gpu`]'s thread took to draw once
/// with the context the window takes over, in ms, so that the window's first frames find
/// their pipelines made; `None` before that's done, or without one.
pub fn gpu_warm_millis() -> Option<u32> {
    #[cfg(feature = "wgpu-30")]
    return wgpu_30_surface::warm_millis();
    #[cfg(not(feature = "wgpu-30"))]
    None
}

thread_local! {
    /// featherplay patch (GPU): why `create_default_surface` fell through its GPU candidates
    /// to software, until `make_surface` takes it.
    static FALLEN_BACK_BECAUSE: Cell<Option<String>> = const { Cell::new(None) };
    /// featherplay patch (GPU, change 53): set by [`drop_gpu_on_next_zero_resize`] so the next
    /// zero-size `resize` drops the GPU surface unconditionally.
    static FORCE_DROP_SURFACE: Cell<bool> = const { Cell::new(false) };
}

/// featherplay patch (GPU): what [`SkiaRenderer::set_window_handle`] was given.
type WindowHandles = (
    Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
    Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
    Option<RequestedGraphicsAPI>,
    bool,
);

/// Function pointer for creating the surface to render on, when needed.
type SurfaceFactoryFn = fn(
    &SkiaSharedContext,
    window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
    display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
    size: PhysicalWindowSize,
    requested_graphics_api: Option<RequestedGraphicsAPI>,
    transparent: bool,
) -> Result<Box<dyn Surface>, PlatformError>;

/// Creates a boxed surface of the concrete type `S`, in the shape of [`SurfaceFactoryFn`].
fn surface_factory<S: Surface + 'static>(
    context: &SkiaSharedContext,
    window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
    display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
    size: PhysicalWindowSize,
    requested_graphics_api: Option<RequestedGraphicsAPI>,
    transparent: bool,
) -> Result<Box<dyn Surface>, PlatformError> {
    S::new(context, window_handle, display_handle, size, requested_graphics_api, transparent)
        .map(|r| Box::new(r) as Box<dyn Surface>)
}

/// featherplay patch: the surface factory behind `default_opengl` when the OpenGL surface
/// isn't compiled in. See VENDORED.md.
#[cfg(not(feature = "opengl"))]
fn opengl_left_out_surface_factory(
    _context: &SkiaSharedContext,
    _window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
    _display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
    _size: PhysicalWindowSize,
    _requested_graphics_api: Option<RequestedGraphicsAPI>,
    _transparent: bool,
) -> Result<Box<dyn Surface>, PlatformError> {
    Err("Skia's OpenGL surface was left out of this build (no `opengl` feature)".into())
}

impl SkiaRenderer {
    fn new_with_surface_factory(
        context: &SkiaSharedContext,
        surface_factory: SurfaceFactoryFn,
        partial_rendering_state: Option<PartialRenderingState>,
    ) -> Self {
        // featherplay patch (change 57): bound Skia's process-wide CPU resource and font caches
        // once so software-mode raster caches stay trim while preserving crisp 4K/CJK glyph caches.
        static SKIA_CPU_CACHE_INIT: std::sync::Once = std::sync::Once::new();
        SKIA_CPU_CACHE_INIT.call_once(|| {
            skia_safe::graphics::set_resource_cache_total_bytes_limit(16 * 1024 * 1024);
            skia_safe::graphics::set_font_cache_limit(4 * 1024 * 1024);
        });
        Self {
            maybe_window_adapter: Default::default(),
            rendering_notifier: Default::default(),
            has_rendering_notifier: Default::default(),
            image_cache: Default::default(),
            layer_cache: Default::default(),
            path_cache: Default::default(),
            box_shadow_cache: Default::default(),
            group_blur_cache: Default::default(),
            group_blur_frame: Default::default(),
            #[cfg(skia_backend_wgpu)]
            seen_gpu_compactions: Default::default(),
            last_scale_factor_bits: Default::default(),
            text_layout_cache: Default::default(),
            cached_bar_blur: Default::default(),
            bar_force_dirty: Default::default(),
            bar_marker_absent: Default::default(),
            rendering_metrics_collector: Default::default(),
            rendering_first_time: Default::default(),
            parked: Default::default(),
            animated: Default::default(),
            partial_stale: Default::default(),
            snapshotting: Default::default(),
            window_handles: Default::default(),
            remakes_screen: Default::default(),
            fell_back: Default::default(),
            may_use_gpu: GPU_FOR_NEW_WINDOWS.load(core::sync::atomic::Ordering::Relaxed),
            surface: Default::default(),
            surface_factory,
            pre_present_callback: Default::default(),
            partial_rendering_state,
            dirty_region_debug_mode: Default::default(),
            dirty_region_history: Default::default(),
            shared_context: context.clone(),
        }
    }

    #[cfg(skia_windowed)]
    pub fn default(context: &SkiaSharedContext) -> Self {
        // featherplay patch (GPU): partial rendering whatever the surface, so the
        // software surface this falls back to (no GPU, or none when the window shows again)
        // draws only what changed. A GPU surface does too, into the frame it keeps (change 39).
        Self::new_with_surface_factory(
            context,
            create_default_surface,
            PartialRenderingState::default().into(),
        )
    }

    #[cfg(skia_backend_software)]
    /// Creates a new SkiaRenderer that will always use Skia's software renderer.
    pub fn default_software(context: &SkiaSharedContext) -> Self {
        Self::new_with_surface_factory(
            context,
            surface_factory::<software_surface::SoftwareSurface>,
            PartialRenderingState::default().into(),
        )
    }

    #[cfg(any(not(target_vendor = "apple"), target_os = "macos"))]
    /// Creates a new SkiaRenderer that will always use Skia's OpenGL renderer.
    pub fn default_opengl(context: &SkiaSharedContext) -> Self {
        Self::new_with_surface_factory(
            context,
            // featherplay patch: no OpenGL surface without the `opengl` feature.
            #[cfg(feature = "opengl")]
            surface_factory::<opengl_surface::OpenGLSurface>,
            #[cfg(not(feature = "opengl"))]
            opengl_left_out_surface_factory,
            create_partial_renderer_state(None),
        )
    }

    #[cfg(all(target_vendor = "apple", skia_backend_wgpu))]
    /// Creates a new SkiaRenderer that will always render using Metal, through WGPU.
    pub fn default_metal(context: &SkiaSharedContext) -> Self {
        Self::new_with_surface_factory(
            context,
            metal_wgpu_surface_factory,
            create_partial_renderer_state(None),
        )
    }

    #[cfg(skia_wgpu_vulkan)]
    /// Creates a new SkiaRenderer that will always render using Vulkan, through WGPU.
    pub fn default_vulkan(context: &SkiaSharedContext) -> Self {
        Self::new_with_surface_factory(
            context,
            vulkan_wgpu_surface_factory,
            create_partial_renderer_state(None),
        )
    }

    #[cfg(all(target_family = "windows", skia_backend_wgpu))]
    /// Creates a new SkiaRenderer that will always render using Direct3D 12, through WGPU.
    pub fn default_direct3d(context: &SkiaSharedContext) -> Self {
        Self::new_with_surface_factory(
            context,
            direct3d_wgpu_surface_factory,
            create_partial_renderer_state(None),
        )
    }

    #[cfg(feature = "wgpu-30")]
    /// Creates a new SkiaRenderer that will always use Skia's WGPU 30.x renderer.
    pub fn default_wgpu_30(context: &SkiaSharedContext) -> Self {
        Self::new_with_surface_factory(
            context,
            surface_factory::<wgpu_30_surface::WGPUSurface>,
            create_partial_renderer_state(None),
        )
    }

    #[cfg(feature = "wgpu-29")]
    /// Creates a new SkiaRenderer that will always use Skia's WGPU 29.x renderer.
    pub fn default_wgpu_29(context: &SkiaSharedContext) -> Self {
        Self::new_with_surface_factory(
            context,
            surface_factory::<wgpu_29_surface::WGPUSurface>,
            create_partial_renderer_state(None),
        )
    }

    /// Creates a new renderer is associated with the provided window adapter.
    #[cfg(skia_windowed)]
    pub fn new(
        context: &SkiaSharedContext,
        window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
        display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
        size: PhysicalWindowSize,
    ) -> Result<Self, PlatformError> {
        Ok(Self::new_with_surface(
            context,
            create_default_surface(context, window_handle, display_handle, size, None, false)?,
        ))
    }

    /// Creates a new renderer with the given surface trait implementation.
    pub fn new_with_surface(
        context: &SkiaSharedContext,
        surface: Box<dyn Surface + 'static>,
    ) -> Self {
        let renderer = Self::new_with_surface_factory(
            context,
            |_, _, _, _, _, _| {
                Err("Skia renderer constructed with surface does not support dynamic surface re-creation".into())
            },
            create_partial_renderer_state(Some(surface.as_ref())),
        );
        renderer.rendering_first_time.set(true);
        *renderer.surface.borrow_mut() = Some(surface);
        renderer
    }

    /// Returns true if the current surface will be presented with transparency enabled
    /// See [`Surface::presentation_may_use_transparency`].
    pub fn presentation_may_use_transparency(&self) -> bool {
        // Called from the window procedure, which Windows can enter while the surface is borrowed.
        self.surface.try_borrow().ok().is_some_and(|surface| {
            surface.as_ref().is_some_and(|surface| surface.presentation_may_use_transparency())
        })
    }

    /// Releases every cache that holds a GPU-backed resource.
    fn clear_graphics_caches(&self) {
        self.image_cache.clear_all();
        self.layer_cache.clear_all();
        self.path_cache.clear_all();
        self.box_shadow_cache.clear();
        // featherplay patch (change 58): drop cached group blur / glow images on cache clear.
        self.group_blur_cache.clear_all();
        // featherplay patch (GPU, change 54): drop the cached bar blur texture on cache clear.
        *self.cached_bar_blur.borrow_mut() = None;
        // featherplay patch (change 27): the text layouts stay. Since 1.19 a Text's
        // `preferred-width` and `preferred-height` depend on its text and font only through
        // its entry here, so an entry dropped takes those dependencies with it: the sizes then
        // keep the old text's until something else changes (a new artist elided at the last
        // one's width). They hold no GPU resource; past 1,024 entries the cache drops the
        // shapes of the texts not drawn lately, and all of them when the scale factor changes.
        // featherplay patch (change 8): the small borders drawn as images.
        itemrenderer::clear_ring_cache();
        // featherplay patch (change 56): release reusable atlas scratch buffers and purge Skia's
        // global CPU glyph/font/image caches while the window is hidden.
        cached_image::clear_field_scratch();
        skia_safe::graphics::purge_all_caches();
    }

    /// featherplay patch (GPU): a surface for `handles` ([`Self::make_surface_of_kind`]); a
    /// window that may draw on the GPU tells the app's `on_drawing` hook what it draws with.
    fn make_surface(
        &self,
        handles: WindowHandles,
        size: PhysicalWindowSize,
    ) -> Result<Box<dyn Surface>, PlatformError> {
        let made = self.make_surface_of_kind(handles, size)?;
        if self.may_use_gpu
            && let Some(hook) = DRAWING_HOOK.get()
        {
            hook((made.name() != "software").then(|| made.adapter_name()).as_deref());
        }
        Ok(made)
    }

    /// featherplay patch (GPU): software if the window may not use the GPU, the app prefers
    /// software or the GPU has failed this window before, else the factory's, else software if
    /// the factory's fails (no GPU, Remote Desktop, a lost device), told to the app's hook once.
    fn make_surface_of_kind(
        &self,
        (window, display, api, transparent): WindowHandles,
        size: PhysicalWindowSize,
    ) -> Result<Box<dyn Surface>, PlatformError> {
        #[cfg(skia_backend_software)]
        let software = |window, display, api| {
            surface_factory::<software_surface::SoftwareSurface>(
                &self.shared_context,
                window,
                display,
                size,
                api,
                transparent,
            )
        };
        #[cfg(skia_backend_software)]
        if !self.may_use_gpu
            || PREFER_SOFTWARE.load(core::sync::atomic::Ordering::Relaxed)
            || self.fell_back.get()
        {
            return software(window, display, api);
        }
        let made = (self.surface_factory)(
            &self.shared_context,
            window.clone(),
            display.clone(),
            size,
            api.clone(),
            transparent,
        );
        #[cfg(skia_backend_software)]
        let made = match made {
            // The default factory's own list fell through to software: a fallback too.
            Ok(surface) => {
                if let Some(reason) = FALLEN_BACK_BECAUSE.take() {
                    self.gpu_fell_back(&reason);
                }
                Ok(surface)
            }
            Err(e) => {
                self.gpu_fell_back(&e.to_string());
                software(window, display, api)
            }
        };
        made
    }

    /// featherplay patch (GPU): the GPU couldn't make this window a surface: it draws in
    /// software until the app starts again, and the app's hook hears why.
    #[cfg(skia_backend_software)]
    fn gpu_fell_back(&self, reason: &str) {
        self.fell_back.set(true);
        if let Some(hook) = GPU_FALLBACK_HOOK.get() {
            hook(reason);
        }
    }

    /// featherplay patch (GPU): whether the surface is of the kind the app wants
    /// now; one that isn't is let go of when the window shows nothing (`resize`).
    fn surface_kind_wanted(&self, surface: &dyn Surface) -> bool {
        let gpu_built = cfg!(any(skia_backend_wgpu, skia_backend_opengl));
        let software_wanted = !gpu_built
            || !self.may_use_gpu
            || self.fell_back.get()
            || PREFER_SOFTWARE.load(core::sync::atomic::Ordering::Relaxed);
        (surface.name() == "software") == software_wanted
    }

    /// Reset the surface to a new surface. (destroy the previously set surface if any)
    pub fn set_surface(&self, surface: Box<dyn Surface + 'static>) {
        self.clear_graphics_caches();
        // featherplay patch (change 40): the covers' textures leave a GPU surface's context.
        if self.surface.borrow().as_ref().is_some_and(|s| s.name() != "software") {
            cached_image::leave_gpu();
        }
        self.rendering_first_time.set(true);
        // featherplay patch: a new surface is for a window that shows.
        self.parked.set(false);
        *self.surface.borrow_mut() = Some(surface);
    }

    /// Releases the graphics caches and destroys the surface.
    fn clear_surface(&self) {
        self.clear_graphics_caches();

        let Some(surface) = self.surface.borrow_mut().take() else {
            return;
        };
        let was_gpu = surface.name() != "software";
        // featherplay patch (change 40, VENDORED.md): read back into pixels before the context
        // goes, the covers' textures are let go of.
        if was_gpu {
            cached_image::leave_gpu();
        }

        // If we've rendered a frame before, then we need to invoke the RenderingTearDown notifier.
        if !self.rendering_first_time.get() {
            self.with_rendering_notifier(|callback| {
                surface
                    .with_active_surface(&mut || {
                        surface.with_graphics_api(&mut |api| {
                            callback.notify(RenderingState::RenderingTeardown, &api)
                        })
                    })
                    .ok();
            });
        }

        drop(surface);
        // featherplay patch (GPU, change 56): also drop any unused pre-warmed GPU stack so no
        // orphaned D3D12 device survives a surface teardown.
        #[cfg(feature = "wgpu-30")]
        if was_gpu {
            wgpu_30_surface::discard_prepared();
        }
    }

    /// Suspends the renderer by freeing all graphics related resources as well as the underlying
    /// rendering surface. Call [`Self::set_window_handle()`] to re-associate the renderer with a new
    /// window surface for subsequent rendering.
    pub fn suspend(&self) -> Result<(), PlatformError> {
        // Destroy the old surface before allocating the new one, to work around
        // the vivante drivers using zwp_linux_explicit_synchronization_v1 and
        // trying to create a second synchronization object and that's not allowed.
        self.clear_surface();
        // featherplay patch (change 71): the window is gone (on Wayland a hidden window is
        // destroyed this way), so its handles go too. They hold the winit window, which kept
        // it on screen. A new window brings its own (`set_window_handle`).
        self.window_handles.borrow_mut().take();
        Ok(())
    }

    /// Reset the surface to the window given the window handle
    pub fn set_window_handle(
        &self,
        window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
        display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
        size: PhysicalWindowSize,
        requested_graphics_api: Option<RequestedGraphicsAPI>,
        transparent: bool,
    ) -> Result<(), PlatformError> {
        // just in case
        self.suspend()?;
        // featherplay patch (GPU): kept for `resize`; the surface as the app wants.
        let handles = (window_handle, display_handle, requested_graphics_api, transparent);
        *self.window_handles.borrow_mut() = Some(handles.clone());
        let surface = self.make_surface(handles, size)?;
        self.set_surface(surface);
        Ok(())
    }

    /// Adjusts the surface for a window that became transparent or opaque after it was created,
    /// so that the scene's alpha is kept or discarded to match.
    pub fn set_transparent(&self, transparent: bool) -> Result<(), PlatformError> {
        match self.surface.borrow().as_ref() {
            Some(surface) => surface.set_transparent(transparent),
            None => Ok(()),
        }
    }

    /// Drops the GPU resources Skia caches, so that the next frame uploads glyphs and images again.
    pub fn free_gpu_resources(&self) {
        if let Some(surface) = self.surface.borrow().as_ref() {
            surface.free_gpu_resources();
        }
    }

    /// featherplay patch (GPU, change 46): this renderer, with no window, lets go of its GPU
    /// screen at a second zero size while parked and makes a new one (on a new device, which
    /// `prepare_gpu` may have started) when sized again, as a window's GPU surface does: the
    /// 30 s release, for featherplay's offscreen tests.
    #[doc(hidden)]
    pub fn remake_screen_when_let_go(&self) {
        self.remakes_screen.set(true);
    }

    /// featherplay patch (change 68): the layers this renderer keeps (`cache-rendering-hint`)
    /// and their pixels' bytes, four a pixel. For tests.
    #[doc(hidden)]
    pub fn layer_cache_bytes(&self) -> (usize, usize) {
        let (mut layers, mut bytes) = (0, 0);
        self.layer_cache.for_each_mut(|layer| {
            if let Some((_, image)) = layer {
                layers += 1;
                bytes += image.width() as usize * image.height() as usize * 4;
            }
        });
        (layers, bytes)
    }

    /// featherplay patch (change 72): the group blurs this renderer keeps. For tests.
    #[doc(hidden)]
    pub fn group_blur_images(&self) -> Vec<GroupBlurImage> {
        let mut out = Vec::new();
        self.group_blur_cache.for_each_mut(|slot| {
            if let Some(c) = slot {
                out.push(GroupBlurImage {
                    size: (c.size.width, c.size.height),
                    image: (c.image.width(), c.image.height()),
                    sigma: f32::from_bits(c.sigma_bits),
                    glow: c.is_glow,
                });
            }
        });
        out
    }

    /// featherplay patch (GPU, change 43): the bytes of the resources Skia's GPU cache holds
    /// for this renderer's surface; `None` for a surface that isn't on the GPU. For tests.
    #[doc(hidden)]
    pub fn gpu_cache_bytes(&self) -> Option<usize> {
        #[cfg(feature = "wgpu-30")]
        if let Some(surface) = self.surface.borrow().as_ref() {
            return surface
                .as_any()
                .downcast_ref::<wgpu_30_surface::WGPUSurface>()
                .map(wgpu_30_surface::WGPUSurface::gpu_cache_bytes);
        }
        None
    }

    /// featherplay patch (change 30): whether this window's last frame evaluated an animation
    /// still running, as far as can be told: an animation evaluated before in the tick, outside
    /// this frame, is read as a plain value and not counted. `Window::has_active_animations`
    /// can't tell windows apart: it's true for every window while any animation is evaluated
    /// outside a frame's tracked part, so the winit backend redrew every window for one
    /// window's animation (its change 7).
    pub fn animated_in_last_frame(&self) -> bool {
        self.animated.get()
    }

    /// Render the scene in the previously associated window.
    pub fn render(&self) -> Result<DrawOutcome, i_slint_core::platform::PlatformError> {
        let window_adapter = self.window_adapter()?;
        let size = window_adapter.window().size();
        self.internal_render_transformed(0., (0., 0.), size)
    }

    fn invoke_rendering_notifier_setup(
        &self,
        surface: &dyn Surface,
    ) -> Result<(), i_slint_core::platform::PlatformError> {
        if self.rendering_first_time.take() {
            *self.rendering_metrics_collector.borrow_mut() =
                RenderingMetricsCollector::new(&format!(
                    "Skia renderer (skia backend {}; surface: {} bpp)",
                    surface.name(),
                    surface.bits_per_pixel()?
                ));

            self.with_rendering_notifier(|callback| {
                surface.with_graphics_api(&mut |api| {
                    callback.notify(RenderingState::RenderingSetup, &api)
                })
            });
        }
        Ok(())
    }

    fn internal_render_transformed(
        &self,
        rotation_angle_degrees: f32,
        translation: (f32, f32),
        surface_size: PhysicalWindowSize,
    ) -> Result<DrawOutcome, i_slint_core::platform::PlatformError> {
        // featherplay patch: nothing is drawn for a window that shows nothing (see `resize`).
        if self.parked.get() {
            return Ok(DrawOutcome::Success);
        }
        let surface = self.surface.borrow();
        let Some(surface) = surface.as_ref() else { return Ok(DrawOutcome::Success) };
        self.invoke_rendering_notifier_setup(surface.as_ref())?;

        let window_adapter = self.window_adapter()?;
        let window = window_adapter.window();

        surface.render(
            window,
            surface_size,
            &|skia_canvas, gr_context, back_buffer_age| {
                self.render_to_canvas(
                    skia_canvas,
                    rotation_angle_degrees,
                    translation,
                    gr_context,
                    back_buffer_age,
                    Some(surface.as_ref()),
                    window,
                    true,
                )
            },
            &self.pre_present_callback,
        )
    }

    fn render_to_canvas(
        &self,
        skia_canvas: &skia_safe::Canvas,
        rotation_angle_degrees: f32,
        translation: (f32, f32),
        gr_context: Option<&mut skia_safe::gpu::DirectContext>,
        back_buffer_age: u8,
        surface: Option<&dyn Surface>,
        window: &i_slint_core::api::Window,
        invoke_rendering_notifier: bool,
    ) -> Result<Option<DirtyRegion>, PlatformError> {
        skia_canvas.rotate(rotation_angle_degrees, None);
        skia_canvas.translate(translation);

        let window_inner = WindowInner::from_pub(window);

        // featherplay patch (change 30): what the driver's flag says about this frame.
        let animating = || {
            i_slint_core::animations::CURRENT_ANIMATION_DRIVER
                .with(|driver| driver.has_active_animations())
        };
        let animating_before = animating();
        self.animated.set(false);
        let dirty_region = window_inner
            .draw_contents(|components, post_render| {
                let drawn = self.render_components_to_canvas(
                    skia_canvas,
                    gr_context,
                    back_buffer_age,
                    surface,
                    window,
                    invoke_rendering_notifier,
                    components,
                    post_render,
                );
                // featherplay patch (change 30): the tracked part of `draw_contents` starts with
                // the flag cleared, so here it says whether the frame read a running animation.
                self.animated.set(animating());
                drawn
            })
            .unwrap_or(Ok(None));
        // featherplay patch (change 30): before that part, untracked, `draw_contents` brings the
        // tree's `if`s and `for`s up to date, and an animation they read (the desktop lyrics'
        // `if root.step < 1`) sets the flag for the whole tick. Counted when it wasn't set
        // before; when it was, this window's share can't be told and isn't counted.
        if !animating_before && animating() {
            self.animated.set(true);
        }

        if invoke_rendering_notifier && let Some(surface) = surface {
            self.with_rendering_notifier(|callback| {
                surface.with_graphics_api(&mut |api| {
                    callback.notify(RenderingState::AfterRendering, &api)
                })
            });
        }

        dirty_region
    }

    fn render_components_to_canvas(
        &self,
        skia_canvas: &skia_safe::Canvas,
        mut gr_context: Option<&mut skia_safe::gpu::DirectContext>,
        back_buffer_age: u8,
        surface: Option<&dyn Surface>,
        window: &i_slint_core::api::Window,
        invoke_rendering_notifier: bool,
        components: &[(ItemTreeWeak, LogicalPoint)],
        post_render: &dyn Fn(&mut dyn ItemRenderer),
    ) -> Result<Option<DirtyRegion>, PlatformError> {
        let window_inner = WindowInner::from_pub(window);
        let window_adapter = window_inner.window_adapter();

        self.image_cache.clear_cache_if_scale_factor_changed(window);
        // featherplay patch (change 68): the layers too, as the caches above. A layer is drawn
        // at the scale it was made at, and its entry doesn't track the scale: after a move to
        // a screen of another scale, a cover whose own properties didn't change kept its old
        // layer, drawn at the wrong size. Upstream clears the others here, not this one.
        self.layer_cache.clear_cache_if_scale_factor_changed(window);
        self.path_cache.clear_cache_if_scale_factor_changed(window);
        self.box_shadow_cache.clear_cache_if_scale_factor_changed(window);
        self.group_blur_cache.clear_cache_if_scale_factor_changed(window);
        // featherplay patch (GPU, changes 65 and 67): what a page switch draws first is made
        // while Skia still keeps the spare textures of the page left, so some of it goes in a
        // D3D12 heap opened for that moment (D3D12MA, 64 MB). The compaction once the spares go
        // (`wgpu_30_surface::clean_up_context`) can't give that heap back while anything lives
        // in it, and D3D12MA puts each texture in any heap with room: on the full lyrics view,
        // its blurs, the bar's, the covers, the images' and the shadows' textures, a few MB in
        // all, in either heap, from run to run. So the frame after a compaction lets go of every
        // texture the renderer keeps and moves the covers' (their only copy of their pixels):
        // with nothing left, the heaps empty and D3D12MA keeps one. The frame is drawn whole,
        // which makes again what it shows, the same, and has every item read what it draws
        // again: an item whose cache entry went would otherwise miss its next change.
        #[cfg(skia_backend_wgpu)]
        if let Some(ctx) = gr_context.as_mut() {
            let compactions =
                wgpu_30_surface::GPU_COMPACTIONS.load(core::sync::atomic::Ordering::Relaxed);
            if self.seen_gpu_compactions.replace(compactions) != compactions {
                self.image_cache.clear_all();
                self.layer_cache.clear_all();
                self.box_shadow_cache.clear();
                self.group_blur_cache.clear_all();
                *self.cached_bar_blur.borrow_mut() = None;
                itemrenderer::clear_ring_cache();
                cached_image::move_covers(ctx, |ctx| {
                    // Skia lets go of what the frames in flight used once it sees them done.
                    let _ = ctx.flush_submit_and_sync_cpu();
                    ctx.free_gpu_resources();
                    let _ = ctx.flush_submit_and_sync_cpu();
                });
                if let Some(state) = self.partial_rendering_state() {
                    state.force_screen_refresh();
                }
                BLURS_LET_GO_AFTER_COMPACTION.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            }
        }
        // featherplay patch (change 59): clear thread-local `RINGS` and `SHADOW_MASKS` on
        // window scale-factor changes so old-DPI masks/rings don't linger.
        let scale_bits = window_inner.scale_factor().to_bits();
        let prev_scale = self.last_scale_factor_bits.replace(scale_bits);
        if prev_scale != 0 && prev_scale != scale_bits {
            itemrenderer::clear_ring_cache();
        }

        let snap_bar_cache = RefCell::new(None);
        let use_persistent_bar_cache = !self.snapshotting.get() && surface.is_some();
        let bar_cache_cell =
            if use_persistent_bar_cache { &self.cached_bar_blur } else { &snap_bar_cache };
        let bar_blur_dirty_cell = Cell::new(true);
        let bar_blur_used_cell = Cell::new(false);
        let bar_blur_record_cell = RefCell::new(itemrenderer::BarBlurRecordState::default());
        let current_group_blur_frame = if self.snapshotting.get() {
            0
        } else {
            let next = self.group_blur_frame.get().wrapping_add(1).max(1);
            self.group_blur_frame.set(next);
            next
        };

        let mut skia_item_renderer = itemrenderer::SkiaItemRenderer::new(
            skia_canvas,
            window,
            surface,
            &self.image_cache,
            &self.layer_cache,
            &self.path_cache,
            &self.text_layout_cache,
            &self.box_shadow_cache,
            &self.group_blur_cache,
        )
        .with_group_blur_frame(current_group_blur_frame)
        .with_bar_blur(itemrenderer::BarBlurState {
            cache: bar_cache_cell,
            dirty: &bar_blur_dirty_cell,
            used: &bar_blur_used_cell,
            count_recomputes: use_persistent_bar_cache,
            record: use_persistent_bar_cache.then_some(&bar_blur_record_cell),
        });

        let scale_factor = ScaleFactor::new(window_inner.scale_factor());
        let logical_window_size = i_slint_core::lengths::logical_size_from_api(
            window.size().to_logical(window_inner.scale_factor()),
        );

        let mut dirty_region = None;
        let mut bar_backdrop_dirty_frame = true;
        let mut bar_rect_touched_frame = true;

        {
            let mut item_renderer: &mut dyn ItemRenderer = &mut skia_item_renderer;
            let mut partial_renderer = None;
            let mut dirty_region_to_visualize = None;
            // featherplay patch (GPU, change 43): the rectangles drawn one at a time, if any.
            let mut passes: Vec<(skia_safe::Rect, DirtyRegion)> = Vec::new();

            // featherplay patch (change 33, VENDORED.md): a surface that draws every frame whole
            // (the GPU's, buffer age 0) skips the partial renderer: its pass over the tree for
            // the frame's damage found what the frame repaints anyway. A software surface
            // after such frames (the GPU fallback, the Draw with setting) starts it afresh.
            // featherplay patch (GPU, change 39): a GPU surface that keeps its frame draws
            // partially; its snapshot goes past, leaving the damage to the window's next frame.
            let partial = if self.snapshotting.get() {
                None
            } else if surface.is_none_or(|surface| surface.use_partial_rendering()) {
                let state = self.partial_rendering_state();
                if let Some(state) = state
                    && self.partial_stale.take()
                {
                    state.clear_cache();
                    state.force_screen_refresh();
                }
                state
            } else {
                self.partial_stale.set(true);
                None
            };
            if let Some(partial_rendering_state) = partial {
                let partial_renderer = partial_renderer
                    .insert(partial_rendering_state.create_partial_renderer(skia_item_renderer));

                let mut dirty_region_history = self.dirty_region_history.borrow_mut();

                let buffer_dirty_region = if back_buffer_age > 0
                    && back_buffer_age as usize - 1 < dirty_region_history.len()
                {
                    // The dirty region is the union of all the previous dirty regions
                    Some(
                        dirty_region_history[0..back_buffer_age as usize - 1]
                            .iter()
                            .fold(DirtyRegion::default(), |acc, region| acc.union(region)),
                    )
                } else {
                    Some(LogicalRect::from_size(logical_window_size).into())
                };

                let mut dirty_region_for_this_frame = partial_rendering_state.apply_dirty_region(
                    partial_renderer,
                    components,
                    logical_window_size,
                    buffer_dirty_region,
                );

                // featherplay patch (change 57): when this frame has zero new damage inside the
                // window and the surface already displays a valid front buffer, skip drawing,
                // flushing, presenting, and rotating `dirty_region_history` completely.
                let no_new_damage = dirty_region_for_this_frame
                    .intersection(LogicalRect::from_size(logical_window_size))
                    .iter()
                    .all(|r| r.is_empty());
                let full_speed = self.rendering_metrics_collector.borrow().as_ref().is_some_and(
                    |collector| {
                        collector.refresh_mode()
                            == i_slint_core::graphics::rendering_metrics_collector::RefreshMode::FullSpeed
                    },
                );
                if no_new_damage
                    && !full_speed
                    && !matches!(self.dirty_region_debug_mode, DirtyRegionDebugMode::Visualize)
                    && (back_buffer_age == 1
                        || surface.is_some_and(|surface| surface.has_valid_front_buffer()))
                {
                    return Ok(Some(DirtyRegion::default()));
                }

                // featherplay patch (GPU, change 54 & 60): cached frosted bar backdrop
                // invalidation. Recompute when a dirty rect extends outside
                // `cached_bar_blur.device_rect` while intersecting it, or when a dirty rect lies
                // strictly inside `device_rect` and anything painted behind the bar changed
                // (window background, behind-bar item property trackers, or behind-bar item
                // geometry / transform / z-order / presence). Ticks strictly inside `BottomBar`
                // (seek bar, clock, button hover, volume slider) and overlays outside
                // `device_rect` (tooltips, compact volume HUD) keep `bar_backdrop_dirty == false`
                // and leave the dirty region tiny.
                let force_bar_dirty = self.bar_force_dirty.take();
                let current_window_bg = window_inner.window_item_rc().map(|rc| {
                    i_slint_core::properties::evaluate_no_tracking(|| {
                        rc.downcast::<i_slint_core::items::WindowItem>()
                            .unwrap()
                            .as_pin_ref()
                            .background()
                    })
                });
                let (bar_backdrop_dirty, bar_rect_touched, mut bar_cache_rect) = {
                    let cached = bar_cache_cell.borrow();
                    match cached.as_ref() {
                        None => (true, true, None),
                        Some(c) => {
                            let mut dirty = force_bar_dirty;
                            let mut touched = force_bar_dirty;
                            for logical_rect in dirty_region_for_this_frame.iter() {
                                let phys = (logical_rect * scale_factor).to_rect().round_out();
                                let r = skia_safe::IRect::from_ltrb(
                                    phys.min_x() as i32,
                                    phys.min_y() as i32,
                                    phys.max_x() as i32,
                                    phys.max_y() as i32,
                                );
                                let intersects_bar = r.left < c.device_rect.right
                                    && r.right > c.device_rect.left
                                    && r.top < c.device_rect.bottom
                                    && r.bottom > c.device_rect.top;
                                if intersects_bar {
                                    touched = true;
                                    let extends_outside = r.left < c.device_rect.left
                                        || r.top < c.device_rect.top
                                        || r.right > c.device_rect.right
                                        || r.bottom > c.device_rect.bottom;
                                    if extends_outside {
                                        dirty = true;
                                        break;
                                    }
                                }
                            }
                            if touched && !dirty {
                                dirty = match c.behind.as_ref() {
                                    None => true,
                                    Some(behind) => {
                                        behind.window_background != current_window_bg
                                            || behind.item_trackers.iter().any(|t| t.is_dirty())
                                            || !verify_behind_bar_items(
                                                components,
                                                &window_adapter,
                                                logical_window_size,
                                                behind,
                                            )
                                    }
                                };
                            }
                            (dirty, touched, Some(c.device_rect))
                        }
                    }
                };
                // featherplay patch (change 62, VENDORED.md): with no cached blur, every frame
                // used to walk the whole item tree looking for the marker, which with frosted
                // glass off (always on the software renderer) is never there. After a search
                // finds none, frames skip it until a marker is drawn (`bar_blur_used_cell`).
                let skip_search = bar_cache_rect.is_none() && self.bar_marker_absent.get();
                if use_persistent_bar_cache && bar_backdrop_dirty && !skip_search {
                    let canvas_bounds = skia_safe::IRect::from_size(skia_canvas.base_layer_size());
                    if let Some((bar_item, bar_logical, bar_dev)) = find_bar_blur_item(
                        components,
                        logical_window_size,
                        scale_factor,
                        canvas_bounds,
                    ) {
                        let mut behind_items = Vec::new();
                        let mut mode = BehindBarWalkMode::Capture(&mut behind_items);
                        if walk_behind_bar_items(
                            components,
                            &window_adapter,
                            logical_window_size,
                            bar_item,
                            bar_logical,
                            &mut mode,
                        ) {
                            let mut rec = bar_blur_record_cell.borrow_mut();
                            rec.enabled = true;
                            rec.target_device_rect = bar_dev.with_outset((1, 1));
                            rec.bar_item = bar_item;
                            rec.logical_rect = bar_logical;
                            rec.window_background = current_window_bg;
                            rec.behind_items = behind_items;
                            bar_cache_rect = Some(bar_dev);
                        }
                    } else {
                        self.bar_marker_absent.set(true);
                    }
                }
                bar_blur_dirty_cell.set(bar_backdrop_dirty);
                bar_backdrop_dirty_frame = bar_backdrop_dirty;
                bar_rect_touched_frame = bar_rect_touched;
                if bar_backdrop_dirty && let Some(dev_rect) = bar_cache_rect {
                    let inv = 1.0 / scale_factor.get();
                    let bar_logical = LogicalRect::new(
                        LogicalPoint::new(dev_rect.left as f32 * inv, dev_rect.top as f32 * inv),
                        i_slint_core::lengths::LogicalSize::new(
                            dev_rect.width() as f32 * inv,
                            dev_rect.height() as f32 * inv,
                        ),
                    );
                    let bar_region = DirtyRegion::from(bar_logical);
                    dirty_region_for_this_frame = dirty_region_for_this_frame.union(&bar_region);
                    partial_renderer.dirty_region = partial_renderer.dirty_region.union(&bar_region);
                }

                // featherplay patch (GPU, change 39): for a surface that picks its target by it.
                if let Some(surface) = surface {
                    surface.frame_damage(
                        covered_area(&dirty_region_for_this_frame) / logical_window_size.area(),
                    );
                }

                // featherplay patch (GPU, change 43): rectangles that overlap or nearly fill
                // their bounds are drawn as those bounds, in one pass (see the clip below).
                let bounds = partial_renderer.dirty_region.bounding_rect();
                let areas: f32 = partial_renderer.dirty_region.iter().map(|r| r.area()).sum();
                if gr_context.is_some()
                    && partial_renderer.dirty_region.iter().count() > 1
                    && bounds.area() <= areas * MERGE_SHARE
                {
                    partial_renderer.dirty_region = bounds.into();
                }

                if matches!(self.dirty_region_debug_mode, DirtyRegionDebugMode::Log) {
                    let area_to_repaint: f32 =
                        partial_renderer.dirty_region.iter().map(|b| b.area()).sum();
                    i_slint_core::debug_log!(
                        "repainting {:.2}%",
                        area_to_repaint * 100. / logical_window_size.area()
                    );
                }

                dirty_region = partial_renderer.dirty_region.clone().into();

                dirty_region_history.rotate_right(1);
                dirty_region_history[0] = dirty_region_for_this_frame;

                let visualize =
                    matches!(self.dirty_region_debug_mode, DirtyRegionDebugMode::Visualize);
                let physical = |dirty_rect: euclid::Box2D<f32, i_slint_core::lengths::LogicalPx>| {
                    to_skia_rect(&(dirty_rect * scale_factor).to_rect().round_out())
                };
                let count = partial_renderer.dirty_region.iter().count();
                if !visualize && count == 1 {
                    let dirty_rect = partial_renderer.dirty_region.iter().next().unwrap();
                    skia_canvas.clip_rect(physical(dirty_rect), None, false);
                } else if !visualize && count > 1 && gr_context.is_some() {
                    // featherplay patch (GPU, change 43): on the GPU a clip of several
                    // rectangles is a path, which Ganesh draws through a stencil buffer the
                    // size of the window (21 MB at 2970x1836, kept for reuse). Each rectangle
                    // is drawn on its own instead, clipped to it (a rectangle clip needs none),
                    // and only what reaches into it is drawn.
                    passes = partial_renderer
                        .dirty_region
                        .iter()
                        .map(|r| (physical(r), DirtyRegion::from(r.to_rect())))
                        .collect();
                    // featherplay patch (GPU, change 54): when the bar backdrop is dirty, merge
                    // any passes that intersect `dev_rect` into a single pass covering the full
                    // bar so `draw_cached_bar_blur` always snapshots a completely repainted
                    // `device_rect`, and draw that pass last. Keep the pass's `DirtyRegion`
                    // identical to its bounding `clip_rect` so `skia_canvas.clear` never clears
                    // pixels outside what `partial_renderer` will repaint.
                    if bar_backdrop_dirty && let Some(dev_rect) = bar_cache_rect {
                        let dev_f = skia_safe::Rect::from(dev_rect);
                        let mut other = Vec::with_capacity(passes.len());
                        let mut bar_region: Option<DirtyRegion> = None;
                        for (r, reg) in passes.drain(..) {
                            if r.intersects(dev_f) {
                                bar_region = Some(match bar_region {
                                    None => reg,
                                    Some(breg) => breg.union(&reg),
                                });
                            } else {
                                other.push((r, reg));
                            }
                        }
                        if let Some(breg) = bar_region {
                            let merged = breg.bounding_rect();
                            other.push((physical(merged.to_box2d()), DirtyRegion::from(merged)));
                        }
                        passes = other;
                    }
                    GPU_SPLIT_FRAMES.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                } else {
                    let mut clip_path_builder = skia_safe::PathBuilder::new();
                    for dirty_rect in partial_renderer.dirty_region.iter() {
                        clip_path_builder.add_rect(physical(dirty_rect), None, None);
                    }
                    let clip_path = clip_path_builder.detach();
                    skia_canvas.clip_path(&clip_path, None, false);
                    if visualize {
                        dirty_region_to_visualize = Some(clip_path);
                    }
                }

                item_renderer = partial_renderer;
            }

            for pass in 0..passes.len().max(1) {
                {
                    let mut rec = bar_blur_record_cell.borrow_mut();
                    if rec.enabled {
                        rec.discard_trackers();
                        rec.active = passes.get(pass).is_none_or(|(rect, _)| {
                            rect.intersects(skia_safe::Rect::from(rec.target_device_rect))
                        });
                    } else {
                        rec.active = false;
                    }
                }
                if let Some((rect, region)) = passes.get(pass) {
                    item_renderer = match partial_renderer.as_mut() {
                        Some(partial_renderer) => {
                            partial_renderer.dirty_region = region.clone();
                            partial_renderer
                        }
                        None => unreachable!("passes are a partial frame's"),
                    };
                    skia_canvas.save();
                    skia_canvas.clip_rect(*rect, None, false);
                }
                if let Some(window_item_rc) = window_inner.window_item_rc() {
                    let window_item =
                        window_item_rc.downcast::<i_slint_core::items::WindowItem>().unwrap();
                    let background = window_item.as_pin_ref().background();
                    if let Brush::SolidColor(clear_color) = background {
                        skia_canvas.clear(itemrenderer::to_skia_color(&clear_color));
                    } else {
                        // The gradient blends over what the target holds, which may be undefined.
                        if !background.is_opaque() {
                            skia_canvas.clear(skia_safe::Color::TRANSPARENT);
                        }
                        // Draws the window background as gradient
                        item_renderer.draw_rectangle(
                            window_item.as_pin_ref(),
                            &window_item_rc,
                            i_slint_core::lengths::logical_size_from_api(
                                window.size().to_logical(window_inner.scale_factor()),
                            ),
                            &window_item.as_pin_ref().cached_rendering_data,
                        );
                    }
                }

                if pass == 0 && invoke_rendering_notifier && self.has_rendering_notifier.get() {
                    // For the BeforeRendering rendering notifier callback it's important that this happens *after* clearing
                    // the back buffer, in order to allow the callback to provide its own rendering of the background.
                    // Skia's clear() will merely schedule a clear call, so flush right away to make it immediate.
                    // featherplay patch: only where a GPU surface is compiled in (see below).
                    #[cfg(any(feature = "opengl", skia_backend_wgpu))]
                    if let Some(ctx) = gr_context.as_mut() {
                        ctx.flush(None).map_err(|err| format!("Skia renderer: {err}"))?;
                    }

                    if let Some(surface) = surface {
                        self.with_rendering_notifier(|callback| {
                            surface.with_graphics_api(&mut |api| {
                                callback.notify(RenderingState::BeforeRendering, &api)
                            })
                        });
                    }
                }

                for (component, origin) in components {
                    if let Some(component) = ItemTreeWeak::upgrade(component) {
                        i_slint_core::item_rendering::render_component_items(
                            &component,
                            item_renderer,
                            *origin,
                            &window_adapter,
                        );
                    }
                }

                post_render(item_renderer);
                if !passes.is_empty() {
                    skia_canvas.restore();
                }
            }

            if let Some(path) = dirty_region_to_visualize {
                let mut paint = skia_safe::Paint::new(
                    skia_safe::Color4f { a: 0.5, r: 1.0, g: 0., b: 0. },
                    None,
                );
                paint.set_style(skia_safe::PaintStyle::Stroke);
                skia_canvas.draw_path(&path, &paint);
            }

            if let Some(collector) = &self.rendering_metrics_collector.borrow_mut().as_ref() {
                collector.measure_frame_rendered(item_renderer, Default::default());
                if collector.refresh_mode()
                    == i_slint_core::graphics::rendering_metrics_collector::RefreshMode::FullSpeed
                    && let Some(partial_rendering_state) = self.partial_rendering_state()
                {
                    partial_rendering_state.force_screen_refresh();
                }
            }
        }

        // featherplay patch (change 62): a marker was drawn, so the next frame without a cached
        // blur searches again. A blur made while the search was skipped has no behind-bar record
        // (change 60), like one made in a whole frame, so the next frame that touches the bar
        // makes it again the usual way: searched, the bar's rectangle repainted, and recorded.
        if bar_blur_used_cell.get() {
            self.bar_marker_absent.set(false);
        }
        // featherplay patch (GPU, change 54): if the bar region was repainted and no cached bar
        // blur was drawn (e.g. frosted glass turned off, Mica, Now playing, or immersive mode),
        // release the cached texture immediately.
        if use_persistent_bar_cache
            && (bar_backdrop_dirty_frame || bar_rect_touched_frame)
            && !bar_blur_used_cell.get()
        {
            *self.cached_bar_blur.borrow_mut() = None;
        }

        // featherplay patch (change 58): evict stale `group_blur_cache` entries whose area was
        // repainted without redrawing them (navigating off Now Playing, toggling lyrics off,
        // switching tabs, or scrolling lines out of the viewport) and bound software-mode bytes.
        if !self.snapshotting.get() && !self.group_blur_cache.is_empty() {
            self.sweep_group_blur_cache(
                current_group_blur_frame,
                dirty_region.as_ref(),
                scale_factor,
            );
        }

        // featherplay patch: without the `opengl` feature or wgpu the only surface is
        // the software one, which never passes a GPU context, so there's nothing to flush; the
        // flush would link all of Skia's GPU backend (Ganesh) into the exe. See VENDORED.md.
        #[cfg(any(feature = "opengl", skia_backend_wgpu))]
        if let Some(ctx) = gr_context.as_mut() {
            ctx.flush(None).map_err(|err| format!("Skia renderer: {err}"))?;
        }
        #[cfg(not(any(feature = "opengl", skia_backend_wgpu)))]
        let _ = &mut gr_context;

        Ok(dirty_region)
    }

    fn window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        self.maybe_window_adapter.borrow().as_ref().and_then(|w| w.upgrade()).ok_or_else(|| {
            "Renderer must be associated with component before use".to_string().into()
        })
    }

    /// Sets the specified callback, that's invoked before presenting the rendered buffer to the windowing system.
    /// This can be useful to implement frame throttling, i.e. for requesting a frame callback from the wayland compositor.
    pub fn set_pre_present_callback(&self, callback: Option<Box<dyn FnMut()>>) {
        *self.pre_present_callback.borrow_mut() = callback;
    }

    /// Calls `f` with the rendering notifier, unless none is set or it's already running.
    fn with_rendering_notifier(&self, f: impl FnOnce(&mut dyn RenderingNotifier)) {
        let Some(mut notifier) = self.rendering_notifier.take() else { return };
        f(notifier.as_mut());
        *self.rendering_notifier.borrow_mut() = Some(notifier);
    }

    fn partial_rendering_state(&self) -> Option<&PartialRenderingState> {
        // We don't know where the application might render to, so disable partial rendering.
        if self.has_rendering_notifier.get() { None } else { self.partial_rendering_state.as_ref() }
    }

    /// featherplay patch (change 58 & 59): releases `group_blur_cache` entries that were not drawn
    /// in a full-frame repaint or whose last visible device rect was covered by this frame's dirty
    /// region, without thrashing visible entries during unrelated partial frames (seek bar, clock,
    /// or single-line ticks). Also caps cached bytes to 8 MB on software and 16 MB on GPU by
    /// evicting oldest untouched entries first.
    fn sweep_group_blur_cache(
        &self,
        current_frame: u64,
        dirty_region: Option<&DirtyRegion>,
        scale_factor: ScaleFactor,
    ) {
        const MAX_SOFTWARE_GROUP_BLUR_BYTES: usize = 8 * 1024 * 1024;
        const MAX_GPU_GROUP_BLUR_BYTES: usize = 16 * 1024 * 1024;
        if current_frame == 0 || self.group_blur_cache.is_empty() {
            return;
        }
        let mut live_count = 0usize;
        let mut sw_bytes = 0usize;
        let mut gpu_bytes = 0usize;
        let mut sw_evictable: Vec<(u64, usize)> = Vec::new();
        let mut gpu_evictable: Vec<(u64, usize)> = Vec::new();

        self.group_blur_cache.for_each_mut(|slot| {
            let Some(cached) = slot.as_ref() else {
                return;
            };
            if cached.last_frame != 0 && cached.last_frame != current_frame {
                let stale = match dirty_region {
                    None => true,
                    Some(region) => {
                        is_covered_by_dirty_region(cached.last_visible_rect, region, scale_factor)
                    }
                };
                if stale {
                    *slot = None;
                    return;
                }
            }
            live_count += 1;
            let bytes = cached.byte_size();
            if cached.is_gpu {
                gpu_bytes = gpu_bytes.saturating_add(bytes);
                if cached.last_frame != current_frame {
                    gpu_evictable.push((cached.last_frame, bytes));
                }
            } else {
                sw_bytes = sw_bytes.saturating_add(bytes);
                if cached.last_frame != current_frame {
                    sw_evictable.push((cached.last_frame, bytes));
                }
            }
        });

        if live_count == 0 {
            self.group_blur_cache.clear_all();
            return;
        }

        fn eviction_cutoff(
            total_bytes: usize,
            limit: usize,
            evictable: &mut [(u64, usize)],
        ) -> Option<(usize, u64)> {
            if total_bytes <= limit || evictable.is_empty() {
                return None;
            }
            evictable.sort_unstable_by_key(|&(frame, _)| frame);
            let mut remaining = total_bytes;
            let mut cutoff_frame = 0u64;
            for &(frame, bytes) in evictable.iter() {
                if remaining <= limit {
                    break;
                }
                remaining = remaining.saturating_sub(bytes);
                cutoff_frame = frame;
            }
            Some((total_bytes.saturating_sub(limit), cutoff_frame))
        }

        let mut sw_evict =
            eviction_cutoff(sw_bytes, MAX_SOFTWARE_GROUP_BLUR_BYTES, &mut sw_evictable);
        let mut gpu_evict =
            eviction_cutoff(gpu_bytes, MAX_GPU_GROUP_BLUR_BYTES, &mut gpu_evictable);

        if sw_evict.is_some() || gpu_evict.is_some() {
            let mut kept_any = false;
            self.group_blur_cache.for_each_mut(|slot| {
                let Some(cached) = slot.as_ref() else {
                    return;
                };
                if cached.last_frame != current_frame {
                    let target = if cached.is_gpu { &mut gpu_evict } else { &mut sw_evict };
                    if let Some((over, cutoff_frame)) = target.as_mut()
                        && *over > 0
                        && cached.last_frame <= *cutoff_frame
                    {
                        *over = over.saturating_sub(cached.byte_size());
                        *slot = None;
                        return;
                    }
                }
                kept_any = true;
            });
            if !kept_any {
                self.group_blur_cache.clear_all();
            }
        }
    }
}

/// featherplay patch (change 58): whether `rect` (in physical device coordinates) was covered by
/// `dirty_region` in this frame (its center lies inside a dirty rect or at least half its area
/// intersects `dirty_region`). Immune to 1 px edge-rounding grazing from neighboring dirty rects.
fn is_covered_by_dirty_region(
    rect: skia_safe::Rect,
    dirty_region: &DirtyRegion,
    scale_factor: ScaleFactor,
) -> bool {
    let area = rect.width().max(0.0) * rect.height().max(0.0);
    if area <= 0.0 {
        return true;
    }
    let center = rect.center();
    let mut covered = 0.0f32;
    for logical_rect in dirty_region.iter() {
        let phys = to_skia_rect(&(logical_rect * scale_factor).to_rect().round_out());
        if phys.left <= center.x
            && center.x < phys.right
            && phys.top <= center.y
            && center.y < phys.bottom
        {
            return true;
        }
        let mut inter = rect;
        if inter.intersect(phys) {
            covered += inter.width().max(0.0) * inter.height().max(0.0);
        }
    }
    covered >= area * 0.5
}

impl i_slint_core::renderer::RendererSealed for SkiaRenderer {
    fn text_layout_cache(&self) -> Option<&sharedparley::TextLayoutCache> {
        Some(&self.text_layout_cache)
    }

    fn set_rendering_notifier(
        &self,
        callback: Box<dyn RenderingNotifier>,
    ) -> std::result::Result<(), SetRenderingNotifierError> {
        if self.has_rendering_notifier.replace(true) {
            return Err(SetRenderingNotifierError::AlreadySet);
        }
        *self.rendering_notifier.borrow_mut() = Some(callback);
        Ok(())
    }

    fn free_graphics_resources(
        &self,
        component: i_slint_core::item_tree::ItemTreeRef,
        items: &mut dyn Iterator<Item = std::pin::Pin<i_slint_core::items::ItemRef<'_>>>,
    ) -> Result<(), i_slint_core::platform::PlatformError> {
        self.image_cache.component_destroyed(component);
        self.layer_cache.component_destroyed(component);
        self.path_cache.component_destroyed(component);
        self.group_blur_cache.component_destroyed(component);
        self.text_layout_cache.component_destroyed(component);

        if let Some(partial_rendering_state) = self.partial_rendering_state() {
            partial_rendering_state.free_graphics_resources(component, items);
        }

        Ok(())
    }

    fn set_window_adapter(&self, window_adapter: &Rc<dyn WindowAdapter>) {
        *self.maybe_window_adapter.borrow_mut() = Some(Rc::downgrade(window_adapter));
        self.clear_graphics_caches();

        if let Some(partial_rendering_state) = self.partial_rendering_state() {
            partial_rendering_state.clear_cache();
        }
    }

    fn window_adapter(&self) -> Option<Rc<dyn WindowAdapter>> {
        self.maybe_window_adapter
            .borrow()
            .as_ref()
            .and_then(|window_adapter| window_adapter.upgrade())
    }

    fn resize(&self, size: i_slint_core::api::PhysicalSize) -> Result<(), PlatformError> {
        let force_drop = FORCE_DROP_SURFACE.replace(false);
        // featherplay patch (GPU, change 53): unconditional GPU surface teardown when requested
        // by `drop_gpu_on_next_zero_resize()`, bypassing `rendering_first_time` and `parked` races.
        if (size.width == 0 || size.height == 0) && force_drop {
            self.parked.set(true);
            self.animated.set(false);
            self.clear_graphics_caches();
            let gpu = self.surface.borrow().as_ref().is_some_and(|s| s.name() != "software");
            if gpu && (self.window_handles.borrow().is_some() || self.remakes_screen.get()) {
                self.clear_surface();
            }
            return Ok(());
        }
        // featherplay patch: before the first frame a zero size is only a window not sized yet,
        // left alone as upstream does.
        if (size.width == 0 || size.height == 0) && self.rendering_first_time.get() {
            return Ok(());
        }
        if (size.width == 0 || size.height == 0) && self.parked.get() {
            // featherplay patch (GPU): a zero size while parked lets go of the GPU
            // surface kept below (its swapchain and, as the last surface on it, the device);
            // `resize` makes one again when the window shows. A software surface stays.
            let gpu = self.surface.borrow().as_ref().is_some_and(|s| s.name() != "software");
            if gpu && (self.window_handles.borrow().is_some() || self.remakes_screen.get()) {
                self.clear_surface();
            }
            return Ok(());
        }
        if size.width == 0 || size.height == 0 {
            // featherplay patch: a window that shows nothing (featherplay calls this when its
            // window is minimised or hidden in the tray; the winit backend never passes a zero
            // size on) lets go of what it drew with: the layers, images, paths and text
            // layouts, and the surface's pixel buffer, and draws nothing until it's given a
            // size again. The next frame starts from nothing.
            //
            // First the scene is drawn once into a recording that's thrown away, rasterising
            // nothing: a binding whose inputs changed keeps its last value until it's read, so
            // images the app has just let go of (featherplay's covers) would stay alive in the
            // items' properties all the while the window shows nothing.
            if let Ok(window_adapter) = self.window_adapter() {
                let window = window_adapter.window();
                let full = window.size();
                let mut recorder = skia_safe::PictureRecorder::new();
                let bounds = skia_safe::Rect::from_wh(full.width as f32, full.height as f32);
                let canvas = recorder.begin_recording(bounds, false);
                let _ = self.render_to_canvas(canvas, 0., (0.0, 0.0), None, 0, None, window, false);
                drop(recorder.finish_recording_as_picture(None));
            }
            self.parked.set(true);
            // featherplay patch (change 30): a parked window draws nothing, animated or not.
            self.animated.set(false);
            self.clear_graphics_caches();
            // featherplay patch (GPU): a surface of the kind the app no longer
            // wants goes (the app has switched); `resize` makes one again when the window
            // shows. A GPU surface the app still wants is kept, so a quick restore draws at
            // once: a second zero size (above) lets go of it.
            let goes = self
                .surface
                .borrow()
                .as_ref()
                .is_some_and(|s| !self.surface_kind_wanted(s.as_ref()));
            if goes && self.window_handles.borrow().is_some() {
                self.clear_surface();
            } else if let Some(surface) = self.surface.borrow().as_ref() {
                surface.release_buffer();
            }
            return Ok(());
        }
        // featherplay patch: shown again.
        self.parked.set(false);
        // featherplay patch (GPU): a surface let go of while parked made again (in
        // software if the GPU can't make one now).
        if self.surface.borrow().is_none() {
            let handles = self.window_handles.borrow().clone();
            if let Some(handles) = handles {
                let surface = self.make_surface(handles, size)?;
                self.set_surface(surface);
                return Ok(());
            }
            // featherplay patch (GPU, change 46): a screen made again (offscreen tests).
            #[cfg(feature = "wgpu-30")]
            if self.remakes_screen.get() {
                let surface = wgpu_30_surface::WGPUSurface::new_screen(&self.shared_context, size)?;
                self.set_surface(Box::new(surface));
                return Ok(());
            }
        }

        if let Some(surface) = self.surface.borrow().as_ref() {
            surface.resize_event(size)
        } else {
            Ok(())
        }
    }

    /// Returns an image buffer with the contents of the window, obtained by re-rendering the scene,
    /// on the GPU if the surface supports it, otherwise into a CPU-side surface.
    fn take_snapshot(
        &self,
    ) -> Result<SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>, PlatformError> {
        let window_adapter = self.window_adapter()?;
        let window = window_adapter.window();
        let size = window_adapter.window().size();

        // featherplay patch (GPU, change 39): see `snapshotting`. A software surface's snapshot
        // goes through the partial renderer, as upstream.
        let keeps = self.surface.borrow().as_deref().is_some_and(|surface| {
            surface.name() != "software" && surface.use_partial_rendering()
        });
        self.snapshotting.set(keeps);
        let snapshot = (|| {
            if let Some(surface) = self.surface.borrow().as_deref()
                && let Some(snapshot) = surface.render_snapshot(size, &mut |canvas, gr_context| {
                    self.render_to_canvas(
                        canvas,
                        0.,
                        (0., 0.),
                        Some(gr_context),
                        0,
                        Some(surface),
                        window,
                        false,
                    )
                    .map(|_| ())
                })
            {
                return snapshot;
            }

            let mut target = skia_safe::surfaces::raster(
                &image_info(
                    (size.width as i32, size.height as i32),
                    skia_safe::ColorType::RGBA8888,
                    skia_safe::AlphaType::Premul,
                ),
                None,
                None,
            )
            .ok_or_else(|| "Error creating a Skia surface for the snapshot".to_string())?;

            {
                let _active_surface = ActiveSurfaceGuard::new(target.clone());
                self.render_to_canvas(target.canvas(), 0., (0.0, 0.0), None, 0, None, window, false)?;
            }

            read_snapshot_pixels(&mut target, size)
        })();
        self.snapshotting.set(false);
        snapshot
    }

    fn mark_dirty_region(&self, region: DirtyRegion) {
        // featherplay patch (change 60): external damage intersecting the cached frosted bar
        // invalidates its backdrop blur on the next frame.
        if let Some(cached) = self.cached_bar_blur.borrow().as_ref() {
            let intersects = match cached.behind.as_ref() {
                None => true,
                Some(behind) => {
                    let b = behind.logical_rect.to_box2d();
                    region.iter().any(|r| r.intersects(&b))
                }
            };
            if intersects {
                self.bar_force_dirty.set(true);
            }
        }
        if let Some(partial_rendering_state) = self.partial_rendering_state() {
            partial_rendering_state.mark_dirty_region(region);
        }
    }

    fn supports_transformations(&self) -> bool {
        true
    }
}

impl SkiaRenderer {
    /// featherplay patch (GPU, change 39): what a surface made by `WGPUSurface::new_screen`
    /// shows, RGBA, premultiplied; `None` for any other surface.
    #[cfg(feature = "wgpu-30")]
    pub fn read_screen(&self) -> Option<SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>> {
        let surface = self.surface.borrow();
        surface.as_ref()?.as_any().downcast_ref::<wgpu_30_surface::WGPUSurface>()?.read_screen()
    }
}

impl Drop for SkiaRenderer {
    fn drop(&mut self) {
        self.clear_surface()
    }
}

/// This trait represents the interface between the Skia renderer and the underlying rendering surface, such as a window
/// with a metal layer, a wayland window with an OpenGL context, etc.
pub trait Surface {
    /// Creates a new surface with the given window, display, and size.
    /// `transparent` selects whether the window shows what's behind it where the scene has alpha.
    fn new(
        shared_context: &SkiaSharedContext,
        window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Sync + Send>,
        display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Sync + Send>,
        size: PhysicalWindowSize,
        requested_graphics_api: Option<RequestedGraphicsAPI>,
        transparent: bool,
    ) -> Result<Self, PlatformError>
    where
        Self: Sized;
    /// Returns the name of the surface, for diagnostic purposes.
    fn name(&self) -> &'static str;
    /// featherplay patch (GPU): the graphics card's name, for a GPU surface ("" if unknown).
    fn adapter_name(&self) -> String {
        String::new()
    }

    /// If supported, this invokes the specified callback with access to the platform graphics API.
    fn with_graphics_api(&self, _callback: &mut dyn FnMut(GraphicsAPI<'_>)) {}
    /// Invokes the callback with the surface active. This has only a meaning for OpenGL rendering, where
    /// the implementation must make the GL context current.
    fn with_active_surface(
        &self,
        callback: &mut dyn FnMut(),
    ) -> Result<(), i_slint_core::platform::PlatformError> {
        callback();
        Ok(())
    }
    /// Prepares the surface for rendering and invokes the provided callback with access to a Skia canvas and
    /// rendering context. Returning `DrawOutcome::Occluded` or `Timeout` lets the caller
    /// re-arm its redraw flag without rendering.
    fn render(
        &self,
        window: &Window,
        size: PhysicalWindowSize,
        render_callback: &dyn Fn(
            &skia_safe::Canvas,
            Option<&mut skia_safe::gpu::DirectContext>,
            u8,
        ) -> Result<Option<DirtyRegion>, PlatformError>,
        pre_present_callback: &RefCell<Option<Box<dyn FnMut()>>>,
    ) -> Result<DrawOutcome, i_slint_core::platform::PlatformError>;
    /// Called when the surface should be resized.
    fn resize_event(
        &self,
        size: PhysicalWindowSize,
    ) -> Result<(), i_slint_core::platform::PlatformError>;
    fn bits_per_pixel(&self) -> Result<u8, PlatformError>;

    /// featherplay patch: frees the pixel buffer the surface keeps between frames, if it keeps
    /// one; the next frame makes a new one (of age 0). For a window that shows nothing.
    fn release_buffer(&self) {}

    fn use_partial_rendering(&self) -> bool {
        false
    }

    /// featherplay patch (GPU, change 57): whether this surface already displays a valid front
    /// buffer at the current size, scale, and lifecycle, so a frame whose own dirty region is empty
    /// needs no drawing or presentation.
    fn has_valid_front_buffer(&self) -> bool {
        false
    }

    /// featherplay patch (GPU, change 39): the share of the window (0 to 1) the frame being
    /// drawn changed by itself, whatever the buffer's age, told before it draws; frames drawn
    /// past the partial renderer tell nothing.
    fn frame_damage(&self, _covered: f32) {}

    fn import_opengl_texture(
        &self,
        _canvas: &skia_safe::Canvas,
        _texture: &i_slint_core::graphics::BorrowedOpenGLTexture,
    ) -> Option<skia_safe::Image> {
        None
    }

    #[cfg(any(feature = "unstable-wgpu-29", feature = "unstable-wgpu-30"))]
    fn import_wgpu_texture(
        &self,
        _canvas: &skia_safe::Canvas,
        _texture: &i_slint_core::graphics::WGPUTexture,
    ) -> Option<skia_safe::Image> {
        None
    }

    /// Renders a snapshot of the window on the GPU, with `render_callback` drawing the scene.
    /// Unlike a snapshot rendered on the CPU, it includes the textures the surface imports,
    /// such as imported WGPU textures.
    /// Returns `None` if the surface doesn't render on the GPU.
    fn render_snapshot(
        &self,
        _size: PhysicalWindowSize,
        _render_callback: &mut dyn FnMut(
            &skia_safe::Canvas,
            &mut skia_safe::gpu::DirectContext,
        ) -> Result<(), PlatformError>,
    ) -> Option<Result<SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>, PlatformError>> {
        None
    }

    /// Implementations should return self to allow upcasting.
    fn as_any(&self) -> &dyn core::any::Any {
        &()
    }

    /// Returns whether the OS composites this surface with its alpha channel,
    /// so that transparent pixels show what's behind the window.
    fn presentation_may_use_transparency(&self) -> bool {
        false
    }

    fn set_transparent(&self, _: bool) -> Result<(), PlatformError> {
        Ok(())
    }

    /// Drops the GPU resources Skia caches, such as glyph atlases and uploaded images.
    fn free_gpu_resources(&self) {}
}

pub trait SkiaRendererExt {
    fn render_transformed(
        &self,
        rotation_angle_degrees: f32,
        translation: (f32, f32),
        surface_size: PhysicalWindowSize,
    ) -> Result<DrawOutcome, i_slint_core::platform::PlatformError>;
}

impl SkiaRendererExt for SkiaRenderer {
    fn render_transformed(
        &self,
        rotation_angle_degrees: f32,
        translation: (f32, f32),
        surface_size: PhysicalWindowSize,
    ) -> Result<DrawOutcome, i_slint_core::platform::PlatformError> {
        self.internal_render_transformed(rotation_angle_degrees, translation, surface_size)
    }
}
