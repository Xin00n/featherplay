// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

// cSpell: ignore rrect skpath

use std::pin::Pin;

use super::{PhysicalBorderRadius, PhysicalLength, PhysicalPoint, PhysicalRect, PhysicalSize};
use i_slint_core::graphics::ApproxEq;
use i_slint_core::graphics::ResolvedBrush;
use i_slint_core::graphics::boxshadow::BoxShadowOptions;
use i_slint_core::graphics::boxshadowcache::BoxShadowCache;
use i_slint_core::graphics::euclid::{self, Vector2D};
use i_slint_core::item_rendering::{
    BorderRectLayout, CachedRenderingData, ItemCache, ItemRenderer, ItemRendererFeatures,
    LayerRenderer, RenderImage, RenderText,
};
use i_slint_core::items::{ImageFit, ImageRendering, ItemRc, Layer, Opacity, RenderingResult};
use i_slint_core::lengths::{
    LogicalBorderRadius, LogicalPoint, LogicalPx, LogicalRect, LogicalSize, LogicalVector,
    PhysicalPx, RectLengths, ScaleFactor, SizeLengths, logical_size_from_api,
};
use i_slint_core::textlayout::sharedparley::{self, GlyphRenderer, fontique};
use i_slint_core::window::WindowInner;
use i_slint_core::{Brush, Color, SharedString};
use skia_safe::{Matrix, TileMode};

pub type SkiaBoxShadowCache = BoxShadowCache<skia_safe::Image>;

/// featherplay patch (change 28): the last run drawn with variations (a variable font's
/// weight): its font (blob id and index), normalized coordinates and synthesis.
type LastRun = (u64, u32, Vec<i16>, fontique::Synthesis);

thread_local! {
    static LAST_RUN: std::cell::RefCell<Option<LastRun>> = const { std::cell::RefCell::new(None) };
}

/// featherplay patch (change 28): the synthesis to draw a glyph run with. Slint 1.19 draws an
/// elided line's "…" with a default synthesis (`i-slint-core` `textlayout/sharedparley/draw.rs`,
/// `draw_text`, the `ellipsis` call), so its variations are gone and this renderer, which takes
/// them from the synthesis, drew it in the font's default instance (Manrope's weight 200 for a
/// 700 title). The "…" is drawn right after its run, with that run's normalized coordinates:
/// coordinates without variations mean they were dropped, and the run's own synthesis (weight
/// and style), remembered here, is used again. Any other run passes through unchanged.
fn run_synthesis(
    font: &sharedparley::parley::FontData,
    normalized_coords: &[i16],
    synthesis: &fontique::Synthesis,
) -> fontique::Synthesis {
    if !synthesis.variation_settings().is_empty() {
        LAST_RUN.with_borrow_mut(|last| match last {
            Some((id, index, coords, kept))
                if *id == font.data.id()
                    && *index == font.index
                    && coords.as_slice() == normalized_coords =>
            {
                *kept = *synthesis;
            }
            // Another font or weight: its entry takes the place of the last one's, in the same
            // buffer (runs of two weights alternate in most frames).
            Some((id, index, coords, kept)) => {
                *id = font.data.id();
                *index = font.index;
                coords.clear();
                coords.extend_from_slice(normalized_coords);
                *kept = *synthesis;
            }
            None => {
                *last =
                    Some((font.data.id(), font.index, normalized_coords.to_vec(), *synthesis));
            }
        });
        return *synthesis;
    }
    if normalized_coords.iter().all(|&c| c == 0) {
        return *synthesis;
    }
    LAST_RUN.with_borrow(|last| match last {
        Some((id, index, coords, kept))
            if *id == font.data.id()
                && *index == font.index
                && coords.as_slice() == normalized_coords =>
        {
            *kept
        }
        _ => *synthesis,
    })
}

thread_local! {
    /// featherplay patch: scratch buffers for `draw_glyph_run`, reused across glyph runs so a
    /// frame doesn't allocate two vectors per run.
    static GLYPH_SCRATCH: std::cell::RefCell<(Vec<skia_safe::GlyphId>, Vec<skia_safe::Point>)> =
        Default::default();
}

thread_local! {
    /// featherplay patch (change 8): the small rounded borders drawn so far, by their geometry,
    /// colour and pixel format (`SkiaItemRenderer::draw_cached_ring`). A few kilobytes each,
    /// at most `MAX_RINGS` of them.
    static RINGS: std::cell::RefCell<std::collections::HashMap<[u32; 13], skia_safe::Image>> =
        Default::default();
}

thread_local! {
    /// featherplay patch (change 17): drop shadows' blurred shapes, as alpha masks, by
    /// their options with the colour left out (`shadow_mask_key`) and whether the canvas is
    /// GPU-backed, and when each was last drawn. The colour is the paint's when a mask is
    /// drawn, so a shadow whose colour fades (Now playing's glow, as the accent crossfades to
    /// a new cover's) keeps its one mask.
    static SHADOW_MASKS: std::cell::RefCell<ShadowMasks> = Default::default();
}

/// featherplay patch (change 17 & 59): a rendered drop-shadow alpha mask together with its
/// full-resolution physical size and downscale divisor (`1`, `2`, or `4`), so `draw_box_shadow`
/// upscales with exact alignment and zero bounding-rect overflow.
#[derive(Clone)]
struct DropShadowMask {
    image: skia_safe::Image,
    full_size: skia_safe::ISize,
    div: i32,
}

/// featherplay patch (change 17 & 59): one cached `SHADOW_MASKS` entry.
struct ShadowMaskEntry {
    key: BoxShadowOptions,
    is_gpu: bool,
    mask: Option<DropShadowMask>,
    bytes: usize,
    used: u64,
}

/// featherplay patch (change 17 & 59): `SHADOW_MASKS`' entries (each key's mask, whether it was
/// made for a GPU canvas, its byte size, and when it was last drawn), total cached bytes, and
/// its clock. Options have no order, so it's a list searched for an equal key.
#[derive(Default)]
struct ShadowMasks {
    masks: Vec<ShadowMaskEntry>,
    total_bytes: usize,
    clock: u64,
}

/// featherplay patch (change 59): whether the user is actively dragging the window frame
/// (`LIVE_RESIZE`); new shadow masks are not inserted into `SHADOW_MASKS` during live resize.
#[inline]
fn is_live_resize() -> bool {
    #[cfg(skia_backend_software)]
    {
        crate::software_surface::LIVE_RESIZE.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(skia_backend_software))]
    {
        false
    }
}

/// featherplay patch: whether `canvas` is GPU-backed, without linking Ganesh in software-only
/// builds (change 22).
#[inline]
fn is_gpu_canvas(canvas: &skia_safe::Canvas) -> bool {
    #[cfg(any(feature = "opengl", skia_backend_wgpu))]
    {
        canvas.recording_context().is_some()
    }
    #[cfg(not(any(feature = "opengl", skia_backend_wgpu)))]
    {
        let _ = canvas;
        false
    }
}

/// featherplay patch (change 17 & 59): the most masks and total bytes `SHADOW_MASKS` keeps;
/// the least recently drawn goes first. It's the only cache of drop shadows (they skip the
/// per-item one), so it holds more than a frame draws (~27 shadows in the whole UI), or they
/// would push each other out and be blurred again each frame; masks are one byte a pixel.
const MAX_SHADOW_MASKS: usize = 64;
const MAX_SHADOW_MASK_BYTES: usize = 10 * 1024 * 1024;

/// featherplay patch (change 8): lets go of the cached borders (with the renderer's other
/// caches, when the window is minimised or DPI changes), and of the shadow masks (change 17).
pub(crate) fn clear_ring_cache() {
    RINGS.with_borrow_mut(|rings| rings.clear());
    SHADOW_MASKS.with_borrow_mut(|s| {
        s.masks.clear();
        s.total_bytes = 0;
    });
}

/// featherplay patch (change 17): a drop shadow's options as `SHADOW_MASKS` keys them: its
/// colour opaque black, whatever it is, and without its source (its fill and border), which
/// the mask's shape doesn't follow.
fn shadow_mask_key(mut options: BoxShadowOptions) -> BoxShadowOptions {
    options.color = Color::from_argb_u8(255, 0, 0, 0);
    options.source = None;
    options
}

thread_local! {
    /// featherplay patch (change 58): cached 1.22x Rec. 709 saturation `ColorFilter` for
    /// frosted vibrancy so `frosted_vibrancy_filter` never constructs a fresh FFI object per call.
    static FROSTED_VIBRANCY_CF: skia_safe::ColorFilter = {
        const S: f32 = 1.22;
        const T: f32 = 1.0 - S;
        const LR: f32 = 0.2126 * T;
        const LG: f32 = 0.7152 * T;
        const LB: f32 = 0.0722 * T;
        const MATRIX: [f32; 20] = [
            LR + S, LG,     LB,     0.0, 0.0,
            LR,     LG + S, LB,     0.0, 0.0,
            LR,     LG,     LB + S, 0.0, 0.0,
            0.0,    0.0,    0.0,    1.0, 0.0,
        ];
        skia_safe::color_filters::matrix_row_major(&MATRIX, None)
    };
}

/// featherplay patch (GPU, change 58): subtle frosted-glass vibrancy boost (1.22x Rec. 709
/// saturation) chained onto a blurred backdrop filter. Row sums equal 1.0, so neutral white,
/// grey and black stay identical in both light and dark themes while artwork and colour behind
/// glass glow softly instead of desaturating into flat grey. Runs in the existing GPU shader pass.
pub(crate) fn frosted_vibrancy_filter(blur: skia_safe::ImageFilter) -> skia_safe::ImageFilter {
    let cf = FROSTED_VIBRANCY_CF.with(Clone::clone);
    skia_safe::image_filters::color_filter(cf, blur.clone(), None).unwrap_or(blur)
}

#[derive(Clone, Copy)]
struct RenderState {
    alpha: f32,
    transform: i_slint_core::lengths::ItemTransform,
    /// featherplay patch (change 66): inside a group blur drawn from its cached image. Its
    /// children are visited so the partial renderer re-evaluates their change trackers, but
    /// nothing of them is drawn (see `visit_opacity_inner`).
    hollow: bool,
}

/// featherplay patch (change 60): per-recompute-pass recording state that collects behind-bar
/// `PropertyTracker`s for items intersecting the frosted bar before `draw_cached_bar_blur` runs.
#[derive(Default)]
pub(crate) struct BarBlurRecordState {
    pub(crate) enabled: bool,
    pub(crate) target_device_rect: skia_safe::IRect,
    pub(crate) bar_item: (usize, u32),
    pub(crate) logical_rect: LogicalRect,
    pub(crate) window_background: Option<Brush>,
    pub(crate) behind_items: Vec<crate::BehindBarItem>,
    pub(crate) active: bool,
    pub(crate) in_tracker: bool,
    pub(crate) trackers: Vec<std::pin::Pin<Box<i_slint_core::properties::PropertyTracker<true>>>>,
}

impl BarBlurRecordState {
    pub(crate) fn discard_trackers(&mut self) {
        for tracker in self.trackers.drain(..) {
            tracker.set_dirty();
        }
    }
}

impl Drop for BarBlurRecordState {
    fn drop(&mut self) {
        self.discard_trackers();
    }
}

/// featherplay patch (GPU, change 54 & 60): frame-scoped state for `BottomBar`'s cached frosted
/// backdrop blur (`draw_cached_bar_blur`).
pub(crate) struct BarBlurState<'a> {
    pub(crate) cache: &'a std::cell::RefCell<Option<crate::CachedBarBlur>>,
    pub(crate) dirty: &'a std::cell::Cell<bool>,
    pub(crate) used: &'a std::cell::Cell<bool>,
    pub(crate) count_recomputes: bool,
    pub(crate) record: Option<&'a std::cell::RefCell<BarBlurRecordState>>,
}

pub struct SkiaItemRenderer<'a> {
    pub canvas: &'a skia_safe::Canvas,
    pub scale_factor: ScaleFactor,
    pub window: &'a i_slint_core::api::Window,
    surface: Option<&'a dyn crate::Surface>,
    is_gpu: bool,
    state_stack: Vec<RenderState>,
    current_state: RenderState,
    image_cache: &'a ItemCache<Option<skia_safe::Image>>,
    layer_cache: &'a ItemCache<Option<(PhysicalPoint, skia_safe::Image)>>,
    path_cache: &'a ItemCache<Option<(Vector2D<f32, PhysicalPx>, skia_safe::Path)>>,
    text_layout_cache: &'a sharedparley::TextLayoutCache,
    box_shadow_cache: &'a SkiaBoxShadowCache,
    /// featherplay patch (change 58): cached pre-blurred group blur / glow images.
    group_blur_cache: &'a ItemCache<Option<crate::CachedGroupBlur>>,
    /// featherplay patch (change 58): current frame generation for `group_blur_cache` eviction
    /// (`0` for offscreen layer sub-renderers and GPU snapshots).
    group_blur_frame: u64,
    /// featherplay patch (change 58): true on the sub-renderer inside `render_group_blur_image`
    /// so nested group blurs register their property reads directly on the outer entry's tracker.
    in_group_blur: bool,
    /// featherplay patch (GPU, change 54): optional cached bar blur state (only on the main
    /// frame renderer, never on offscreen layer sub-renderers).
    bar_blur: Option<BarBlurState<'a>>,
    /// featherplay patch (change 52, VENDORED.md): true while drawing a glow pass inside
    /// `draw_text`; substitutes `text_glow_brush` as the fill brush and bypasses `combine_clip`.
    text_glow_pass: bool,
    /// featherplay patch (change 52): active fill paint for a `draw_text` glow pass.
    text_glow_brush: Option<skia_safe::Paint>,
    /// featherplay patch (change 52): suppresses `platform_text_stroke_brush` during both glow
    /// passes and the foreground pass of glow-mode text so `sharedparley` never draws a thick
    /// solid outline on top of the Gaussian halo.
    suppress_text_stroke: bool,
}

impl<'a> SkiaItemRenderer<'a> {
    /// The device position of the item's origin, when the canvas only translates the item.
    fn translation_origin(&self) -> Option<skia_safe::Point> {
        let transform = self.canvas.local_to_device_as_3x3();
        transform.is_translate().then(|| transform.map_point(skia_safe::Point::default()))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        canvas: &'a skia_safe::Canvas,
        window: &'a i_slint_core::api::Window,
        surface: Option<&'a dyn crate::Surface>,
        image_cache: &'a ItemCache<Option<skia_safe::Image>>,
        layer_cache: &'a ItemCache<Option<(PhysicalPoint, skia_safe::Image)>>,
        path_cache: &'a ItemCache<Option<(Vector2D<f32, PhysicalPx>, skia_safe::Path)>>,
        text_layout_cache: &'a sharedparley::TextLayoutCache,
        box_shadow_cache: &'a SkiaBoxShadowCache,
        group_blur_cache: &'a ItemCache<Option<crate::CachedGroupBlur>>,
    ) -> Self {
        Self {
            canvas,
            scale_factor: ScaleFactor::new(window.scale_factor()),
            window,
            surface,
            is_gpu: is_gpu_canvas(canvas),
            state_stack: Vec::new(),
            current_state: RenderState {
                alpha: 1.0,
                transform: i_slint_core::lengths::ItemTransform::identity(),
                hollow: false,
            },
            image_cache,
            layer_cache,
            path_cache,
            text_layout_cache,
            box_shadow_cache,
            group_blur_cache,
            group_blur_frame: 0,
            in_group_blur: false,
            bar_blur: None,
            text_glow_pass: false,
            text_glow_brush: None,
            suppress_text_stroke: false,
        }
    }

    pub(crate) fn with_group_blur_frame(mut self, frame: u64) -> Self {
        self.group_blur_frame = frame;
        self
    }

    pub(crate) fn with_bar_blur(mut self, state: BarBlurState<'a>) -> Self {
        self.bar_blur = Some(state);
        self
    }

    /// featherplay patch (change 60): whether a local-space physical rectangle intersects the
    /// frosted bar's target device rect during a behind-bar recording pass.
    fn local_rect_intersects_bar(&self, local_rect: skia_safe::Rect) -> bool {
        let Some(target) = self
            .bar_blur
            .as_ref()
            .and_then(|b| b.record)
            .map(|rec| rec.borrow().target_device_rect)
        else {
            return false;
        };
        let mapped = self.canvas.local_to_device_as_3x3().map_rect(local_rect).0;
        mapped.intersects(skia_safe::Rect::from(target))
    }

    /// featherplay patch (change 60): whether a leaf item of `size` (or its `item_rc` bounding
    /// rect when `size` is empty) intersects the frosted bar's target device rect.
    fn item_size_intersects_bar(&self, item_rc: &ItemRc, size: LogicalSize) -> bool {
        if size.width > 0.0 && size.height > 0.0 {
            let local = to_skia_rect(&PhysicalRect::from_size(size * self.scale_factor));
            return self.local_rect_intersects_bar(local);
        }
        let window_adapter = WindowInner::from_pub(self.window).window_adapter();
        let local_bounds = i_slint_core::properties::evaluate_no_tracking(|| {
            let geom = item_rc.geometry();
            let bounds = item_rc.bounding_rect(&geom, &window_adapter);
            bounds.translate(-geom.origin.to_vector())
        });
        if local_bounds.is_empty() {
            return false;
        }
        self.local_rect_intersects_bar(to_skia_rect(&(local_bounds * self.scale_factor)))
    }

    /// featherplay patch (change 60): whether a container item (`Clip`, `Opacity`, `Layer`) or any
    /// of its children intersects the frosted bar's target device rect.
    fn container_intersects_bar(&self, item_rc: &ItemRc, size: LogicalSize) -> bool {
        if size.width > 0.0 && size.height > 0.0 {
            let local = to_skia_rect(&PhysicalRect::from_size(size * self.scale_factor));
            if self.local_rect_intersects_bar(local) {
                return true;
            }
        }
        let window_adapter = WindowInner::from_pub(self.window).window_adapter();
        let children = i_slint_core::properties::evaluate_no_tracking(|| {
            i_slint_core::item_rendering::item_children_bounding_rect(item_rc, &window_adapter)
        });
        !children.is_empty()
            && self.local_rect_intersects_bar(to_skia_rect(&(children * self.scale_factor)))
    }

    /// featherplay patch (change 60): when recording behind-bar dependencies during a frosted bar
    /// recompute pass, evaluates `f` inside a `PropertyTracker<true>` so any subsequent property
    /// change on a behind-bar item strictly inside `device_rect` invalidates `CachedBarBlur`.
    fn track_behind_bar<R>(
        &mut self,
        intersects_bar: impl FnOnce(&Self) -> bool,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let Some(rec_cell) = self.bar_blur.as_ref().and_then(|b| b.record) else {
            return f(self);
        };
        let can_record = {
            let rec = rec_cell.borrow();
            rec.active && !rec.in_tracker
        };
        if !can_record || !intersects_bar(self) {
            return f(self);
        }
        rec_cell.borrow_mut().in_tracker = true;
        let tracker = Box::pin(i_slint_core::properties::PropertyTracker::<true>::default());
        let res = tracker.as_ref().evaluate(|| f(self));
        let mut rec = rec_cell.borrow_mut();
        rec.in_tracker = false;
        if rec.active {
            rec.trackers.push(tracker);
        } else {
            tracker.set_dirty();
        }
        res
    }

    fn default_paint(&self) -> Option<skia_safe::Paint> {
        if self.current_state.alpha.approx_eq(&1.0) {
            None
        } else {
            let mut paint = skia_safe::Paint::default();
            paint.set_alpha_f(self.current_state.alpha);
            Some(paint)
        }
    }

    /// A paint for restoring a layer that starts as a copy of what's beneath it.
    /// Blending such a layer with source-over would draw what's beneath twice,
    /// so this interpolates between the two instead.
    fn backdrop_layer_paint(alpha: f32) -> skia_safe::Paint {
        let mut paint = skia_safe::Paint::default();
        paint.set_blender(skia_safe::Blender::arithmetic(0., alpha, 1. - alpha, 0., true));
        paint
    }

    /// Skia leaves anti-aliasing off by default, which keeps an upright rectangle's edges crisp.
    /// A transform that tilts the rectangle turns those edges into stair steps instead.
    fn needs_anti_alias(&self) -> bool {
        !self.canvas.local_to_device_as_3x3().preserves_axis_alignment()
    }

    /// featherplay patch (change 17 & 59, in place of upstream's `render_drop_shadow_image`): a
    /// drop shadow's blurred shape alone, as an alpha mask. Upstream drew the same shape in
    /// the shadow's colour into an RGBA image; this mask drawn with a paint of that colour
    /// gives its pixels, at a quarter of its bytes. The shape is the element's rounded
    /// rectangle whatever its fill, as before 1.19 (1.19 follows the fill's and border's alpha,
    /// so a shadow under an element drawn by its children, a transparent background, was gone).
    /// For large blurs on a GPU canvas (`sigma >= 16` -> 1/4 res, `8 <= sigma < 16` -> 1/2 res),
    /// renders the A8 mask at uniform `1/div` scale so `MaskFilter::blur` scales sigma
    /// isotropically and `draw_box_shadow` upscales linearly with zero pixel shift. A raster
    /// canvas keeps the mask whole (change 61).
    fn render_drop_shadow_mask(
        canvas: &skia_safe::Canvas,
        shadow_options: &BoxShadowOptions,
    ) -> Option<DropShadowMask> {
        let shape_size = shadow_options.shape_size();
        if shape_size.is_empty() {
            return None;
        }
        let size = shadow_options.drop_texture_size();
        let full_size = skia_safe::Size::new(size.width, size.height).to_ceil();
        if full_size.width <= 0 || full_size.height <= 0 {
            return None;
        }
        let sigma = shadow_options.blur_sigma();
        // featherplay patch (change 61, VENDORED.md): only a GPU canvas takes the downscaled
        // mask. On a raster canvas a scaled, bilinear mask draw goes through Skia's raster
        // pipeline on every frame the shadow is repainted, where a whole mask is a 1:1 A8 blit
        // (the 4K lyrics toggle's worst frame went from ~8 to ~12 ms with it). The mask is made
        // once and kept in `SHADOW_MASKS`, so its full-size blur is paid once.
        let div = if !is_gpu_canvas(canvas) {
            1
        } else if sigma >= 16.0 {
            4
        } else if sigma >= 8.0 {
            2
        } else {
            1
        };
        let mask_w = ((full_size.width + div - 1) / div).max(1);
        let mask_h = ((full_size.height + div - 1) / div).max(1);
        let image_info = skia_safe::ImageInfo::new_a8((mask_w, mask_h));
        let rounded_rect = to_skia_rrect(
            &PhysicalRect::new(shadow_options.shape_origin(), shape_size),
            &shadow_options.outer_radius(),
        );
        let mut paint = skia_safe::Paint::default();
        paint.set_color(skia_safe::Color::BLACK);
        paint.set_anti_alias(true);
        if shadow_options.blur.get() > 0. {
            paint.set_mask_filter(skia_safe::MaskFilter::blur(
                skia_safe::BlurStyle::Normal,
                sigma,
                None,
            ));
        }
        let mut surface = canvas.new_surface(&image_info, None)?;
        surface.canvas().clear(skia_safe::Color::TRANSPARENT);
        if div > 1 {
            let s = 1.0 / div as f32;
            surface.canvas().scale((s, s));
        }
        surface.canvas().draw_rrect(rounded_rect, &paint);
        Some(DropShadowMask { image: surface.image_snapshot(), full_size, div })
    }

    /// featherplay patch (change 17 & 59): the mask of the drop shadow `options` describes, from
    /// `SHADOW_MASKS` or made now. Keyed with `is_gpu` so software popups sharing the UI thread
    /// with a GPU main window never hit a GPU texture mask (or vice versa). Enforces both
    /// `MAX_SHADOW_MASKS` and `MAX_SHADOW_MASK_BYTES` (oldest-first eviction) and skips caching
    /// new transient masks while `LIVE_RESIZE` is active.
    fn drop_shadow_mask(
        canvas: &skia_safe::Canvas,
        options: BoxShadowOptions,
    ) -> Option<DropShadowMask> {
        let key = shadow_mask_key(options);
        let is_gpu = is_gpu_canvas(canvas);
        SHADOW_MASKS.with_borrow_mut(|s| {
            s.clock += 1;
            let now = s.clock;
            if let Some(entry) = s.masks.iter_mut().find(|e| e.key == key && e.is_gpu == is_gpu) {
                entry.used = now;
                return entry.mask.clone();
            }
            let mask = Self::render_drop_shadow_mask(canvas, &key);
            if is_live_resize() {
                return mask;
            }
            let bytes = mask.as_ref().map_or(0, |m| m.image.image_info().compute_min_byte_size());
            if bytes > MAX_SHADOW_MASK_BYTES {
                return mask;
            }
            while !s.masks.is_empty()
                && (s.masks.len() >= MAX_SHADOW_MASKS
                    || s.total_bytes.saturating_add(bytes) > MAX_SHADOW_MASK_BYTES)
            {
                if let Some(oldest) =
                    s.masks.iter().enumerate().min_by_key(|(_, e)| e.used).map(|(index, _)| index)
                {
                    let evicted = s.masks.swap_remove(oldest);
                    s.total_bytes = s.total_bytes.saturating_sub(evicted.bytes);
                } else {
                    break;
                }
            }
            s.total_bytes = s.total_bytes.saturating_add(bytes);
            s.masks.push(ShadowMaskEntry { key, is_gpu, mask: mask.clone(), bytes, used: now });
            mask
        })
    }

    fn render_inset_shadow_image(
        canvas: &skia_safe::Canvas,
        shadow_options: &i_slint_core::graphics::boxshadow::BoxShadowOptions,
    ) -> Option<skia_safe::Image> {
        let width = shadow_options.width.get();
        let height = shadow_options.height.get();
        if width < 1. || height < 1. {
            return None;
        }
        let blur = shadow_options.blur.get();
        let spread = shadow_options.spread.get();
        let radius = shadow_options.radius;
        let offset_x = shadow_options.offset_x_inset;
        let offset_y = shadow_options.offset_y_inset;

        // Image is sized to the rectangle's geometry; the geometry rrect serves as the clip so the
        // outer blurred edge stays hidden.
        let canvas_size = skia_safe::ISize::new(width.ceil() as i32, height.ceil() as i32);
        let image_info = crate::image_info(
            canvas_size,
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
        );

        let geometry_rrect = to_skia_rrect(
            &PhysicalRect::new(PhysicalPoint::zero(), PhysicalSize::new(width, height)),
            &radius,
        );

        // Inner "hole" rrect: geometry inset by spread on each side, translated by offset.
        let inner_rect = skia_safe::Rect::new(
            spread + offset_x,
            spread + offset_y,
            width - spread + offset_x,
            height - spread + offset_y,
        );
        let inner_radius = shadow_options.inner_radius();
        let inner_rrect = to_skia_rrect(
            &PhysicalRect::new(
                PhysicalPoint::new(inner_rect.left, inner_rect.top),
                PhysicalSize::new(inner_rect.width(), inner_rect.height()),
            ),
            &inner_radius,
        );

        // Outer rect inflated well beyond the geometry so its blurred edge falls outside the clip.
        let inflate = blur + spread.abs() + offset_x.abs() + offset_y.abs() + 16.;
        let outer_rect =
            skia_safe::Rect::new(-inflate, -inflate, width + inflate, height + inflate);

        let mut path_builder = skia_safe::PathBuilder::new();
        path_builder.set_fill_type(skia_safe::PathFillType::EvenOdd);
        path_builder.add_rect(outer_rect, None, None);
        path_builder.add_rrect(inner_rrect, None, None);
        let path = path_builder.detach();

        let mut paint = crate::solid_paint(&shadow_options.color);
        paint.set_anti_alias(true);
        if blur > 0. {
            paint.set_mask_filter(skia_safe::MaskFilter::blur(
                skia_safe::BlurStyle::Normal,
                shadow_options.blur_sigma(),
                None,
            ));
        }

        let mut surface = canvas.new_surface(&image_info, None)?;
        let surface_canvas = surface.canvas();
        surface_canvas.clear(skia_safe::Color::TRANSPARENT);
        surface_canvas.clip_rrect(geometry_rrect, None, true);
        surface_canvas.draw_path(&path, &paint);
        Some(surface.image_snapshot())
    }

    fn brush_to_paint(
        &self,
        brush: Brush,
        width: PhysicalLength,
        height: PhysicalLength,
    ) -> Option<skia_safe::Paint> {
        // featherplay patch (change 58): fast-path solid colors directly onto `SkPaint` instead
        // of heap-allocating an `SkColorShader` per draw, restoring Skia's solid-color blitter.
        // On software canvases, Skia switches between `SkARGB32_Blitter` (simple rect clip) and
        // `SkRasterPipelineBlitter` (multi-rect `SkRegion` clip), shifting anti-aliased edge pixels
        // by ±1 LSB between full and partial frames; keep `color_shader` on software for bit-exact
        // partial-redraw determinism, and take the `solid_paint` fast path on GPU.
        if self.is_gpu
            && let Brush::SolidColor(color) = brush
        {
            if color.alpha() == 0 {
                return None;
            }
            let mut paint = crate::solid_paint(&color);
            if !self.current_state.alpha.approx_eq(&1.0) {
                paint.set_alpha_f(paint.alpha_f() * self.current_state.alpha);
            }
            return Some(paint);
        }
        let (mut paint, shader) = Self::brush_to_shader(
            self.default_paint().unwrap_or_default(),
            brush,
            width,
            height,
            self.scale_factor,
        )?;
        paint.set_shader(Some(shader));

        Some(paint)
    }

    fn brush_to_shader(
        mut paint: skia_safe::Paint,
        brush: Brush,
        width: PhysicalLength,
        height: PhysicalLength,
        scale_factor: ScaleFactor,
    ) -> Option<(skia_safe::Paint, skia_safe::Shader)> {
        let resolved = i_slint_core::graphics::resolve_brush(
            &brush,
            euclid::Size2D::from_lengths(width, height),
            scale_factor,
        )?;

        fn gradient<'g>(
            colors: &'g [skia_safe::Color4f],
            pos: &'g [f32],
        ) -> skia_safe::gradient::Gradient<'g> {
            skia_safe::gradient::Gradient::new(
                crate::gradient_colors(colors, pos),
                skia_safe::gradient::Interpolation {
                    in_premul: skia_safe::gradient::interpolation::InPremul::Yes,
                    color_space: skia_safe::gradient::interpolation::ColorSpace::SRGB,
                    ..Default::default()
                },
            )
        }

        match resolved {
            ResolvedBrush::SolidColor(color) => Some(crate::color_shader(&color)),

            ResolvedBrush::LinearGradient(g) => {
                let stops = SkiaStops::from_slice(&g.stops);
                let (colors, pos) = stops.as_slices();

                paint.set_dither(true);

                skia_safe::gradient::shaders::linear_gradient(
                    (
                        skia_safe::Point::new(g.start.x, g.start.y),
                        skia_safe::Point::new(g.end.x, g.end.y),
                    ),
                    &gradient(colors, pos),
                    None,
                )
            }
            ResolvedBrush::RadialGradient(g) => {
                let stops = SkiaStops::from_slice(&g.stops);
                let (colors, pos) = stops.as_slices();

                paint.set_dither(true);

                let mut local_matrix =
                    skia_safe::Matrix::scale((g.radius_x.get(), g.radius_y.get()));
                local_matrix.post_translate((g.center.x, g.center.y));
                skia_safe::gradient::shaders::radial_gradient(
                    (skia_safe::Point::new(0., 0.), 1.),
                    &gradient(colors, pos),
                    &local_matrix,
                )
            }
            ResolvedBrush::ConicGradient(g) => {
                let stops = SkiaStops::from_slice(&g.stops);
                let (colors, pos) = stops.as_slices();

                paint.set_dither(true);

                // Skia's sweep gradient uses 0 degrees at 3 o'clock (east)
                // We want 0 degrees at 12 o'clock (north), so we need to rotate by -90 degrees
                let center = skia_safe::Point::new(g.center.x, g.center.y);
                skia_safe::gradient::shaders::sweep_gradient(
                    center,
                    (0.0, 360.0),
                    &gradient(colors, pos),
                    &skia_safe::Matrix::rotate_deg_pivot(-90.0, center),
                )
            }
        }
        .map(|shader| (paint, shader))
    }

    fn colorize_image(
        &mut self,
        image: skia_safe::Image,
        colorize_brush: Brush,
    ) -> Option<skia_safe::Image> {
        let image_info = crate::image_info(
            image.dimensions(),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
        );

        Self::brush_to_shader(
            skia_safe::Paint::default(), // Don't use the renderer's default paint because alpha is applied later
            colorize_brush,
            PhysicalLength::new(image.width() as f32),
            PhysicalLength::new(image.height() as f32),
            self.scale_factor,
        )
        .map(|(mut paint, colorize_shader)| {
            let mut surface = self.canvas.new_surface(&image_info, None)?;
            let canvas = surface.canvas();
            canvas.clear(skia_safe::Color::TRANSPARENT);

            paint.set_image_filter(skia_safe::image_filters::blend(
                skia_safe::BlendMode::SrcIn,
                skia_safe::image_filters::image(image, None, None, None),
                skia_safe::image_filters::shader(colorize_shader, None),
                None,
            ));
            canvas.draw_paint(&paint);
            Some(surface.image_snapshot())
        })?
    }

    fn draw_image_impl(
        &mut self,
        item_rc: &ItemRc,
        item: Pin<&dyn RenderImage>,
        dest_rect: PhysicalRect,
    ) {
        let tiling = item.tiling();
        let image_fit =
            || if tiling != Default::default() { ImageFit::Preserve } else { item.image_fit() };
        let transform_scale = self.canvas.local_to_device_as_3x3().max_scale();
        let scale_factor = self.scale_factor;

        // featherplay patch (change 24, VENDORED.md): the app's field, drawn a row at a time
        // from its bank of rows; its `colorize` is a tone laid over it as it's copied (change 25).
        if super::cached_image::is_field(&item.source()) {
            let _saved_canvas = self.pixel_align_origin_auto_restore();
            let size = dest_rect.size;
            let tone = item.colorize().color();
            super::cached_image::draw_field(self.canvas, size.width, size.height, tone);
            return;
        }

        // TODO: avoid doing creating an SkImage multiple times when the same source is used in multiple image elements
        let skia_image = self.image_cache.get_or_update_cache_entry_unless(
            item_rc,
            || {
                let image = item.source();
                super::cached_image::as_skia_image(
                    image,
                    &|| item.target_size(),
                    image_fit(),
                    scale_factor,
                    transform_scale,
                    self.canvas,
                    self.surface,
                )
                .and_then(|skia_image| {
                    let brush = item.colorize();
                    if !brush.is_transparent() {
                        self.colorize_image(skia_image, brush)
                    } else {
                        Some(skia_image)
                    }
                })
            },
            // An SVG magnified more than when it was cached is rasterized again (#10903).
            // featherplay patch (change 26, VENDORED.md): only an SVG's check reads the
            // element's size, so the item's repaint tracker doesn't depend on it for any other
            // image (a geometry change repaints it anyway). On 1.19 a card's art size is
            // notified in every frame with its value unchanged, which repainted Home's cards
            // in every frame at rest.
            |cached| {
                cached.as_ref().is_some_and(|cached| {
                    <&i_slint_core::ImageInner>::from(&item.source()).is_svg()
                        && i_slint_core::graphics::svg_needs_rasterizing_again(
                        i_slint_core::graphics::IntSize::new(
                            cached.width() as _,
                            cached.height() as _,
                        ),
                        &item.source(),
                        image_fit(),
                        item.target_size(),
                        scale_factor,
                        Default::default(),
                        transform_scale,
                    )
                })
            },
        );
        let source = item.source();

        let Some(skia_image) = skia_image else { return };
        let source_size = source.size();
        if source_size.is_empty() {
            // Not sure how this can happen, but we've seen with #6280
            // that somehow we end up with a `skia_safe::Image` but a zero
            // source size.
            return;
        }
        // featherplay patch (change 58): avoid collecting single-fit / 9-slice results into a `Vec`.
        let _saved_canvas = self.pixel_align_origin_auto_restore();
        let draw_fit = |fit: i_slint_core::graphics::FitResult| {
            self.canvas.save();

            let dst = to_skia_rect(&PhysicalRect::new(fit.offset, fit.size));
            self.canvas.clip_rect(dst, None, None);
            let src = skia_safe::IRect::from_xywh(
                skia_image.width() * fit.clip_rect.origin.x / source_size.width as i32,
                skia_image.height() * fit.clip_rect.origin.y / source_size.height as i32,
                skia_image.width() * fit.clip_rect.size.width / source_size.width as i32,
                skia_image.height() * fit.clip_rect.size.height / source_size.height as i32,
            );

            let filter_mode: skia_safe::sampling_options::SamplingOptions =
                match item.rendering() {
                    ImageRendering::Pixelated => skia_safe::sampling_options::FilterMode::Nearest,
                    ImageRendering::Smooth | _ => skia_safe::sampling_options::FilterMode::Linear,
                }
                .into();

            if let Some(tiled_offset) = fit.tiled {
                let matrix = Matrix::translate(((fit.offset.x as i32), (fit.offset.y as i32)))
                    * Matrix::scale((
                        fit.source_to_target_x * source_size.width as f32
                            / skia_image.width() as f32,
                        fit.source_to_target_y * source_size.height as f32
                            / skia_image.height() as f32,
                    ))
                    * Matrix::translate((-(tiled_offset.x as i32), -(tiled_offset.y as i32)));
                // A texture-backed image (a colorized one, cached by a window on the GPU) has
                // no subset without a GPU recorder, as when `take_snapshot()` draws it on a
                // raster canvas: the whole image is used as it is, and a subset is taken from a
                // raster copy.
                let tile = if src == skia_image.bounds() {
                    Some(skia_image.clone())
                } else {
                    // featherplay patch: without the `opengl` feature or wgpu every canvas is a
                    // raster one, with no recording or direct context, and every image a raster
                    // one; asking for the contexts would link all of Skia's GPU backend (Ganesh)
                    // into the exe. See VENDORED.md.
                    #[cfg(any(feature = "opengl", skia_backend_wgpu))]
                    let tile = skia_image
                        .make_subset(
                            self.canvas
                                .recording_context()
                                .as_mut()
                                .map(|c| c.as_recorder() as &mut dyn skia_safe::Recorder),
                            src,
                            skia_safe::image::RequiredProperties::default(),
                        )
                        .or_else(|| {
                            skia_image
                                .make_raster_image(
                                    self.canvas.direct_context().as_mut(),
                                    skia_safe::image::CachingHint::Allow,
                                )?
                                .make_subset(
                                    None::<&mut dyn skia_safe::Recorder>,
                                    src,
                                    skia_safe::image::RequiredProperties::default(),
                                )
                        });
                    #[cfg(not(any(feature = "opengl", skia_backend_wgpu)))]
                    let tile = skia_image.make_subset(
                        None::<&mut dyn skia_safe::Recorder>,
                        src,
                        skia_safe::image::RequiredProperties::default(),
                    );
                    tile
                };
                if let Some(shader) = tile.and_then(|i| {
                    i.to_shader((TileMode::Repeat, TileMode::Repeat), filter_mode, &matrix)
                }) {
                    let mut paint = self.default_paint().unwrap_or_default();
                    paint.set_shader(shader);
                    self.canvas.draw_paint(&paint);
                }
            } else if let Some(transform) =
                skia_safe::Matrix::rect_2_rect(skia_safe::Rect::from(src), dst, None)
            {
                self.canvas.concat(&transform);
                self.canvas.draw_image_with_sampling_options(
                    skia_image.clone(),
                    skia_safe::Point::default(),
                    filter_mode,
                    self.default_paint().as_ref(),
                );
            }

            self.canvas.restore();
        };
        if let i_slint_core::ImageInner::NineSlice(nine) =
            <&i_slint_core::ImageInner>::from(&source)
        {
            for fit in i_slint_core::graphics::fit9slice(
                source_size.cast(),
                nine.1,
                dest_rect.size,
                self.scale_factor,
                item.alignment(),
                tiling,
            ) {
                draw_fit(fit);
            }
        } else if let Some(fit) = i_slint_core::graphics::fit(
            item.image_fit(),
            dest_rect.size,
            item.source_clip().unwrap_or_else(|| euclid::Rect::from_size(source_size.cast())),
            self.scale_factor,
            item.alignment(),
            tiling,
        ) {
            draw_fit(fit);
        }
    }

    fn render_and_blend_layer(&mut self, item_rc: &ItemRc) -> RenderingResult {
        if let Some((layer_offset, layer_image)) =
            i_slint_core::item_rendering::render_layer(self, item_rc)
        {
            self.canvas.translate(skia_safe::Vector::from((layer_offset.x, layer_offset.y)));
            let _saved_canvas = self.pixel_align_origin_auto_restore();
            self.canvas.draw_image_with_sampling_options(
                layer_image,
                skia_safe::Point::default(),
                skia_safe::sampling_options::FilterMode::Linear,
                self.default_paint().as_ref(),
            );
        }
        RenderingResult::ContinueRenderingWithoutChildren
    }

    // Snap the alignment anchor; the caller restores the canvas when this returns true.
    fn save_canvas_and_pixel_align_origin(&self, anchor: PhysicalPoint) -> bool {
        let local_to_device = self.canvas.local_to_device_as_3x3();
        if !local_to_device.is_translate() {
            return false;
        }
        let Some(device_to_local) = local_to_device.invert() else {
            return false;
        };
        let mut target_point = local_to_device.map_point(to_skia_point(anchor));

        target_point.x = target_point.x.round();
        target_point.y = target_point.y.round();

        self.canvas.save();

        self.canvas.translate(device_to_local.map_point(target_point) - to_skia_point(anchor));

        true
    }

    /// featherplay patch (change 8, VENDORED.md): a small rounded border (a cover's hairline
    /// edge) drawn from an image of it made once, instead of stroked through skia's
    /// anti-aliased path filler on every frame. Every row of a list draws the same one, so it
    /// cost a 4K list's scroll frame ~15 %. Only with nothing but a translation on the canvas,
    /// at a whole-pixel origin (where art is drawn too); `false` leaves it to the caller.
    fn draw_cached_ring(
        &self,
        layout: &BorderRectLayout,
        ring: &skia_safe::RRect,
        paint: &skia_safe::Paint,
    ) -> bool {
        const MAX_SIDE: f32 = 160.;
        const MAX_RINGS: usize = 32;
        if self.is_gpu {
            return false;
        }
        let Brush::SolidColor(color) = &layout.border_color else { return false };
        let size = layout.brush_size;
        if size.width > MAX_SIDE
            || size.height > MAX_SIDE
            || !self.canvas.local_to_device_as_3x3().is_translate()
        {
            return false;
        }
        let r = &layout.border_radius;
        let b = &layout.border_rect;
        let key = [
            size.width.to_bits(),
            size.height.to_bits(),
            b.origin.x.to_bits(),
            b.origin.y.to_bits(),
            b.size.width.to_bits(),
            b.size.height.to_bits(),
            r.top_left.to_bits(),
            r.top_right.to_bits(),
            r.bottom_right.to_bits(),
            r.bottom_left.to_bits(),
            layout.border_width.get().to_bits(),
            color.as_argb_encoded(),
            self.canvas.image_info().color_type() as u32,
        ];
        let image = RINGS.with_borrow_mut(|rings| {
            if let Some(image) = rings.get(&key) {
                return Some(image.clone());
            }
            let color_type = match self.canvas.image_info().color_type() {
                skia_safe::ColorType::Unknown => skia_safe::ColorType::RGBA8888,
                color_type => color_type,
            };
            let info = crate::image_info(
                skia_safe::ISize::new(size.width.ceil() as i32, size.height.ceil() as i32),
                color_type,
                skia_safe::AlphaType::Premul,
            );
            let mut surface = self.canvas.new_surface(&info, None)?;
            let canvas = surface.canvas();
            canvas.clear(skia_safe::Color::TRANSPARENT);
            canvas.draw_rrect(ring, paint);
            let image = surface.image_snapshot();
            if rings.len() >= MAX_RINGS {
                rings.clear();
            }
            rings.insert(key, image.clone());
            Some(image)
        });
        let Some(image) = image else { return false };
        let _saved_canvas = self.pixel_align_origin_auto_restore();
        self.canvas.draw_image(image, skia_safe::Point::default(), self.default_paint().as_ref());
        true
    }

    /// featherplay patch (GPU, change 54 & 58): cached frosted glass backdrop for a
    /// `BorderRectangle` with `border_width >= 2.0` and `border_color == #00000001`. Snapshots
    /// and blurs the rendered backdrop once when dirty (or geometry/sigma changed) at 1/4 scale
    /// for `sigma >= 16` (1/2 scale for `8 <= sigma < 16`), blits the cached texture clipped to
    /// `border_radius` with linear filtering, and draws `background` on top without stroking any
    /// border.
    fn draw_cached_bar_blur(
        &mut self,
        rect: Pin<&dyn i_slint_core::item_rendering::RenderBorderRectangle>,
        item_rc: &ItemRc,
        size: LogicalSize,
        border_width: i_slint_core::lengths::LogicalLength,
    ) {
        let geometry = PhysicalRect::from_size(size * self.scale_factor);
        if geometry.is_empty() {
            return;
        }
        let radius = rect.border_radius() * self.scale_factor;
        let rrect = to_skia_rrect(&geometry, &radius);
        let sigma = (border_width * self.scale_factor).get();
        let sigma_bits = sigma.to_bits();

        if let Some(bar_blur) = &self.bar_blur
            && sigma > 0.0
            && self.current_state.alpha > 0.0
        {
            if let Some(rec_cell) = bar_blur.record {
                rec_cell.borrow_mut().active = false;
            }
            let local_to_device = self.canvas.local_to_device_as_3x3();
            let canvas_bounds = skia_safe::IRect::from_size(self.canvas.base_layer_size());
            if local_to_device.is_translate() && !canvas_bounds.is_empty() {
                let device_frect = local_to_device.map_rect(to_skia_rect(&geometry)).0;
                let device_irect: skia_safe::IRect = skia_safe::RoundOut::round_out(&device_frect);
                if let Some(device_rect) =
                    skia_safe::IRect::intersect(&device_irect, &canvas_bounds)
                {
                    bar_blur.used.set(true);
                    let needs_recompute = bar_blur.dirty.get()
                        || bar_blur.cache.borrow().as_ref().is_none_or(|c| {
                            c.device_rect != device_rect || c.sigma_bits != sigma_bits
                        });
                    if needs_recompute {
                        // Snapshot strictly `device_rect` (no outset above/around the bar):
                        // `lib.rs` guarantees `device_rect` is freshly painted before capture,
                        // whereas pixels outside `device_rect` may hold transient overlays (volume
                        // or seek tooltips) or stale `FLIP_SEQUENTIAL` backbuffer pixels.
                        // `TileMode::Clamp` cleanly extends `device_rect`'s border pixels for the
                        // Gaussian kernel without dark vignette bleed.
                        if let Some(captured) = crate::snapshot_active_surface(device_rect) {
                            let color_type = match self.canvas.image_info().color_type() {
                                skia_safe::ColorType::Unknown => skia_safe::ColorType::RGBA8888,
                                ct => ct,
                            };
                            let div = if sigma >= 16.0 {
                                4
                            } else if sigma >= 8.0 {
                                2
                            } else {
                                1
                            };
                            let blur_w = ((device_rect.width() + div - 1) / div).max(1);
                            let blur_h = ((device_rect.height() + div - 1) / div).max(1);
                            let scale_x = blur_w as f32 / captured.width().max(1) as f32;
                            let scale_y = blur_h as f32 / captured.height().max(1) as f32;
                            let blur_info = crate::image_info(
                                (blur_w, blur_h),
                                color_type,
                                skia_safe::AlphaType::Premul,
                            );
                            let src_rect = skia_safe::Rect::from_wh(
                                captured.width() as f32,
                                captured.height() as f32,
                            );
                            let dst_rect = skia_safe::Rect::from_wh(blur_w as f32, blur_h as f32);
                            let sample_mode = if div > 1 {
                                skia_safe::FilterMode::Linear
                            } else {
                                skia_safe::FilterMode::Nearest
                            };
                            if let Some(mut blur_surface) = self.canvas.new_surface(&blur_info, None)
                                && let Some(img_filter) = skia_safe::image_filters::image(
                                    captured,
                                    Some(&src_rect),
                                    Some(&dst_rect),
                                    Some(sample_mode.into()),
                                )
                                && let Some(blur_filter) = skia_safe::image_filters::blur(
                                    (sigma * scale_x, sigma * scale_y),
                                    Some(TileMode::Clamp),
                                    img_filter,
                                    None,
                                )
                            {
                                let filter = if self.is_gpu {
                                    frosted_vibrancy_filter(blur_filter)
                                } else {
                                    blur_filter
                                };
                                let mut blur_paint = skia_safe::Paint::default();
                                blur_paint.set_image_filter(filter);
                                blur_surface.canvas().clear(skia_safe::Color::TRANSPARENT);
                                blur_surface.canvas().draw_paint(&blur_paint);
                                let blurred = blur_surface.image_snapshot();
                                let bar_item =
                                    (crate::item_tree_key(item_rc.item_tree()), item_rc.index());
                                let behind = bar_blur.record.and_then(|rec_cell| {
                                    let mut rec = rec_cell.borrow_mut();
                                    if rec.enabled && rec.bar_item == bar_item {
                                        rec.enabled = false;
                                        Some(crate::BehindBarSnapshot {
                                            bar_item,
                                            logical_rect: rec.logical_rect,
                                            window_background: rec.window_background.take(),
                                            behind_items: std::mem::take(&mut rec.behind_items),
                                            item_trackers: std::mem::take(&mut rec.trackers),
                                        })
                                    } else {
                                        rec.discard_trackers();
                                        None
                                    }
                                });
                                *bar_blur.cache.borrow_mut() = Some(crate::CachedBarBlur {
                                    device_rect,
                                    sigma_bits,
                                    image: blurred,
                                    behind,
                                });
                                bar_blur.dirty.set(false);
                                if bar_blur.count_recomputes {
                                    crate::BAR_BLUR_RECOMPUTES
                                        .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                                }
                            }
                        }
                    }

                    if let Some(cached) = bar_blur.cache.borrow().as_ref()
                        && cached.device_rect == device_rect
                    {
                        let origin_dev = local_to_device.map_point(skia_safe::Point::default());
                        let dst_rect = skia_safe::Rect::from_xywh(
                            device_rect.left as f32 - origin_dev.x,
                            device_rect.top as f32 - origin_dev.y,
                            device_rect.width() as f32,
                            device_rect.height() as f32,
                        );
                        self.canvas.save();
                        if !rrect.is_rect() || self.needs_anti_alias() {
                            self.canvas.clip_rrect(rrect, None, true);
                        } else {
                            self.canvas.clip_rect(to_skia_rect(&geometry), None, false);
                        }
                        let paint = Self::backdrop_layer_paint(self.current_state.alpha);
                        self.canvas.draw_image_rect_with_sampling_options(
                            &cached.image,
                            None,
                            dst_rect,
                            skia_safe::FilterMode::Linear,
                            &paint,
                        );
                        self.canvas.restore();
                    }
                }
            }
        }

        if let Some(mut fill_paint) =
            self.brush_to_paint(rect.background(), geometry.width_length(), geometry.height_length())
        {
            fill_paint.set_style(skia_safe::PaintStyle::Fill);
            if !rrect.is_rect() || self.needs_anti_alias() {
                fill_paint.set_anti_alias(true);
            }
            self.canvas.draw_rrect(rrect, &fill_paint);
        }
    }

    /// featherplay patch (change 55, 58 & 72): renders `item_rc`'s children into a tight offscreen
    /// surface at full alpha and produces a single pre-blurred image (for `is_glow`, compositing
    /// the wide ambient aura and optional tight core pass together) ready for cached blitting.
    /// A glow at `sigma >= 2.0` draws its children and blurs at half resolution per axis (4x
    /// fewer pixels, the Gaussian scaled to match). A text blur (depth of field) at
    /// `sigma >= 2.0` draws its children at full resolution and only blurs at half
    /// (`blur_at_half`): text drawn at half size comes out heavier and sharper than the same
    /// text drawn whole and shrunk, which showed as a jump where an easing blur crossed the
    /// threshold (change 70 then kept such lines whole up to `sigma 4`, at 4K a fifth more
    /// painting while a song played).
    fn render_group_blur_image(
        &self,
        item_rc: &ItemRc,
        size: skia_safe::ISize,
        sigma: f32,
        is_glow: bool,
    ) -> Option<skia_safe::Image> {
        let color_type = match self.canvas.image_info().color_type() {
            skia_safe::ColorType::Unknown => skia_safe::ColorType::RGBA8888,
            ct => ct,
        };
        let blur_at_half = !is_glow && sigma >= 2.0;
        let (buf_w, buf_h, scale_x, scale_y) = if is_glow && sigma >= 2.0 {
            let w = ((size.width + 1) / 2).max(1);
            let h = ((size.height + 1) / 2).max(1);
            (w, h, w as f32 / size.width.max(1) as f32, h as f32 / size.height.max(1) as f32)
        } else {
            (size.width, size.height, 1.0, 1.0)
        };
        let info = crate::image_info((buf_w, buf_h), color_type, skia_safe::AlphaType::Premul);
        let mut layer_surface = self.canvas.new_surface(&info, None)?;
        layer_surface.canvas().clear(skia_safe::Color::TRANSPARENT);
        let mut sub_renderer = SkiaItemRenderer::new(
            layer_surface.canvas(),
            self.window,
            self.surface,
            self.image_cache,
            self.layer_cache,
            self.path_cache,
            self.text_layout_cache,
            self.box_shadow_cache,
            self.group_blur_cache,
        );
        sub_renderer.in_group_blur = true;
        if buf_w != size.width || buf_h != size.height {
            sub_renderer.scale(scale_x, scale_y);
        }
        let window_adapter = WindowInner::from_pub(self.window).window_adapter();
        i_slint_core::item_rendering::render_item_children(
            &mut sub_renderer,
            item_rc.item_tree(),
            item_rc.index() as isize,
            &window_adapter,
        );
        let img = layer_surface.image_snapshot();
        drop(layer_surface);

        if blur_at_half {
            return blur_at_half_resolution(self.canvas, img, size, sigma, color_type);
        }
        let blur_sigma_x = sigma * scale_x;
        let blur_sigma_y = sigma * scale_y;
        if !is_glow {
            let mut blur_surface = self.canvas.new_surface(&info, None)?;
            blur_surface.canvas().clear(skia_safe::Color::TRANSPARENT);
            let mut paint = skia_safe::Paint::default();
            if let Some(blur) = skia_safe::image_filters::blur(
                (blur_sigma_x, blur_sigma_y),
                TileMode::Decal,
                None,
                None,
            ) {
                paint.set_image_filter(blur);
            }
            blur_surface.canvas().draw_image(&img, (0.0, 0.0), Some(&paint));
            Some(blur_surface.image_snapshot())
        } else {
            let needs_core = sigma >= 6.5 * self.scale_factor.get();
            // featherplay patch (change 59): for wide glows (`sigma >= 12.0`, e.g. 4K 150%/200%
            // word-timed lyrics), render the wide ambient aura at 1/4 resolution while keeping
            // the tight luminous core at 1/2 resolution for crisp CJK strokes. When no tight
            // core is needed, return the 1/4-res aura directly to save 4x cached bytes too.
            let quarter_aura = if sigma >= 12.0 {
                let aura_w = ((size.width + 3) / 4).max(1);
                let aura_h = ((size.height + 3) / 4).max(1);
                let aura_scale_x = aura_w as f32 / size.width.max(1) as f32;
                let aura_scale_y = aura_h as f32 / size.height.max(1) as f32;
                let aura_info = crate::image_info(
                    (aura_w, aura_h),
                    color_type,
                    skia_safe::AlphaType::Premul,
                );
                let src_rect = skia_safe::Rect::from_wh(buf_w as f32, buf_h as f32);
                let dst_rect = skia_safe::Rect::from_wh(aura_w as f32, aura_h as f32);
                if let Some(mut aura_surface) = self.canvas.new_surface(&aura_info, None)
                    && let Some(img_filter) = skia_safe::image_filters::image(
                        img.clone(),
                        Some(&src_rect),
                        Some(&dst_rect),
                        Some(skia_safe::FilterMode::Linear.into()),
                    )
                    && let Some(aura_blur) = skia_safe::image_filters::blur(
                        (sigma * aura_scale_x, sigma * aura_scale_y),
                        TileMode::Decal,
                        img_filter,
                        None,
                    )
                {
                    let mut aura_paint = skia_safe::Paint::default();
                    if !needs_core {
                        aura_paint.set_alpha_f(0.88);
                    }
                    aura_paint.set_image_filter(aura_blur);
                    aura_surface.canvas().clear(skia_safe::Color::TRANSPARENT);
                    aura_surface.canvas().draw_paint(&aura_paint);
                    Some(aura_surface.image_snapshot())
                } else {
                    None
                }
            } else {
                None
            };

            if !needs_core && let Some(aura_img) = quarter_aura {
                return Some(aura_img);
            }

            let mut blur_surface = self.canvas.new_surface(&info, None)?;
            blur_surface.canvas().clear(skia_safe::Color::TRANSPARENT);
            if let Some(aura_img) = quarter_aura {
                let mut blit_paint = skia_safe::Paint::default();
                blit_paint.set_alpha_f(0.88);
                blur_surface.canvas().draw_image_rect_with_sampling_options(
                    &aura_img,
                    None,
                    skia_safe::Rect::from_wh(buf_w as f32, buf_h as f32),
                    skia_safe::FilterMode::Linear,
                    &blit_paint,
                );
            } else if let Some(blur) = skia_safe::image_filters::blur(
                (blur_sigma_x, blur_sigma_y),
                TileMode::Decal,
                None,
                None,
            ) {
                let mut paint = skia_safe::Paint::default();
                paint.set_alpha_f(0.88);
                paint.set_image_filter(blur);
                blur_surface.canvas().draw_image(&img, (0.0, 0.0), Some(&paint));
            }
            if needs_core {
                let core_sigma_x = blur_sigma_x * 0.36;
                let core_sigma_y = blur_sigma_y * 0.36;
                if let Some(core_blur) = skia_safe::image_filters::blur(
                    (core_sigma_x, core_sigma_y),
                    TileMode::Decal,
                    None,
                    None,
                ) {
                    let mut paint = skia_safe::Paint::default();
                    paint.set_alpha_f(0.72);
                    paint.set_image_filter(core_blur);
                    blur_surface.canvas().draw_image(&img, (0.0, 0.0), Some(&paint));
                }
            }
            Some(blur_surface.image_snapshot())
        }
    }

    fn pixel_align_origin_auto_restore(&self) -> Option<skia_safe::canvas::AutoRestoredCanvas<'_>> {
        let local_to_device = self.canvas.local_to_device_as_3x3();
        if !local_to_device.is_translate() || local_to_device.is_identity() {
            return None;
        }
        let device_to_local = local_to_device.invert()?;
        let mut target_point = local_to_device.map_point(skia_safe::Point::default());

        target_point.x = target_point.x.round();
        target_point.y = target_point.y.round();

        let restore_point = skia_safe::AutoCanvasRestore::guard(self.canvas, true);

        self.canvas.translate(device_to_local.map_point(target_point));

        Some(restore_point)
    }
}

impl ItemRenderer for SkiaItemRenderer<'_> {
    fn global_alpha_transparent(&self) -> bool {
        self.current_state.alpha == 0.0
    }

    fn draw_rectangle(
        &mut self,
        rect: Pin<&dyn i_slint_core::item_rendering::RenderRectangle>,
        self_rc: &i_slint_core::items::ItemRc,
        size: LogicalSize,
        _cache: &CachedRenderingData,
    ) {
        if self.current_state.hollow {
            return;
        }
        self.track_behind_bar(
            |r| r.item_size_intersects_bar(self_rc, size),
            |this| {
                let geometry = PhysicalRect::from(size * this.scale_factor);
                if geometry.is_empty() {
                    return;
                }

                let mut paint = match this.brush_to_paint(
                    rect.background(),
                    geometry.width_length(),
                    geometry.height_length(),
                ) {
                    Some(paint) => paint,
                    None => return,
                };
                paint.set_anti_alias(this.needs_anti_alias());
                this.canvas.draw_rect(to_skia_rect(&geometry), &paint);
            },
        );
    }

    fn draw_border_rectangle(
        &mut self,
        rect: Pin<&dyn i_slint_core::item_rendering::RenderBorderRectangle>,
        self_rc: &i_slint_core::items::ItemRc,
        size: LogicalSize,
        _: &CachedRenderingData,
    ) {
        if self.current_state.hollow {
            return;
        }
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        // featherplay patch (GPU, change 54 & 60): cached frosted glass backdrop contract
        // (`border_width >= 2.0` and `border_color == #00000001`). Probe untracked first so
        // non-sentinel behind-bar borders record `border_width` / `border_color` inside the
        // behind-bar `PropertyTracker`.
        let is_bar_blur = i_slint_core::properties::evaluate_no_tracking(|| {
            rect.border_width().get() >= 2.0
                && matches!(
                    rect.border_color(),
                    Brush::SolidColor(c) if c == Color::from_argb_u8(1, 0, 0, 0)
                )
        });
        if is_bar_blur {
            let border_width = rect.border_width();
            let _ = rect.border_color();
            self.draw_cached_bar_blur(rect, self_rc, size, border_width);
            return;
        }
        self.track_behind_bar(
            |r| r.item_size_intersects_bar(self_rc, size),
            |this| this.draw_border_rectangle_inner(rect, size),
        );
    }

    fn draw_window_background(
        &mut self,
        rect: Pin<&dyn i_slint_core::item_rendering::RenderRectangle>,
        _self_rc: &ItemRc,
        _size: LogicalSize,
        _cache: &CachedRenderingData,
    ) {
        // The window background is drawn before any items via `skia_canvas.clear` or
        // `draw_rectangle`, so we only read `rect.background()` here to register a property
        // dependency for partial rendering (and behind-bar tracking).
        self.track_behind_bar(|_| true, |_| {
            let _ = rect.background();
        });
    }

    fn draw_image(
        &mut self,
        image: Pin<&dyn RenderImage>,
        self_rc: &ItemRc,
        size: LogicalSize,
        _cache: &CachedRenderingData,
    ) {
        if self.current_state.hollow {
            return;
        }
        self.track_behind_bar(
            |r| r.item_size_intersects_bar(self_rc, size),
            |this| {
                let geometry = PhysicalRect::from(size * this.scale_factor);
                if geometry.is_empty() {
                    return;
                }
                this.draw_image_impl(self_rc, image, geometry);
            },
        );
    }

    fn draw_text(
        &mut self,
        text: Pin<&dyn RenderText>,
        self_rc: &i_slint_core::items::ItemRc,
        size: LogicalSize,
        _cache: &CachedRenderingData,
    ) {
        if self.current_state.hollow {
            return;
        }
        self.track_behind_bar(
            |r| {
                let outset = i_slint_core::properties::evaluate_no_tracking(|| {
                    let (_, sw, style) = text.stroke();
                    if style == i_slint_core::items::TextStrokeStyle::Outside && sw.get() >= 2.0 {
                        (sw * r.scale_factor).get() * 3.0
                    } else {
                        0.0
                    }
                });
                if size.width > 0.0 && size.height > 0.0 {
                    let local = to_skia_rect(&PhysicalRect::from_size(size * r.scale_factor))
                        .with_outset((outset, outset));
                    r.local_rect_intersects_bar(local)
                } else {
                    r.item_size_intersects_bar(self_rc, size)
                }
            },
            |this| this.draw_text_inner(text, self_rc, size),
        );
    }

    fn draw_text_input(
        &mut self,
        text_input: Pin<&i_slint_core::items::TextInput>,
        self_rc: &i_slint_core::items::ItemRc,
        size: LogicalSize,
    ) {
        if self.current_state.hollow {
            return;
        }
        self.track_behind_bar(
            |r| r.item_size_intersects_bar(self_rc, size),
            |this| {
                let anchor = i_slint_core::item_rendering::text_alignment_anchor(
                    size * this.scale_factor,
                    text_input.horizontal_alignment(),
                    text_input.vertical_alignment(),
                );
                let restore = this.save_canvas_and_pixel_align_origin(anchor);
                sharedparley::draw_text_input(
                    this,
                    text_input,
                    self_rc,
                    size,
                    this.text_layout_cache,
                );
                if restore {
                    this.canvas.restore();
                }
            },
        );
    }

    fn draw_path(
        &mut self,
        path: Pin<&i_slint_core::items::Path>,
        item_rc: &i_slint_core::items::ItemRc,
        size: LogicalSize,
    ) {
        if self.current_state.hollow {
            return;
        }
        self.track_behind_bar(
            |r| r.item_size_intersects_bar(item_rc, size),
            |this| this.draw_path_inner(path, item_rc, size),
        );
    }

    fn draw_box_shadow(
        &mut self,
        box_shadow: Pin<&i_slint_core::items::BoxShadow>,
        self_rc: &i_slint_core::items::ItemRc,
        size: LogicalSize,
    ) {
        if self.current_state.hollow {
            return;
        }
        self.track_behind_bar(
            |r| r.item_size_intersects_bar(self_rc, LogicalSize::default()),
            |this| this.draw_box_shadow_inner(box_shadow, self_rc, size),
        );
    }

    fn draw_backdrop_blur(
        &mut self,
        backdrop_blur: Pin<&i_slint_core::items::BackdropBlur>,
        self_rc: &ItemRc,
        size: LogicalSize,
    ) {
        if self.current_state.hollow {
            return;
        }
        self.track_behind_bar(
            |r| r.item_size_intersects_bar(self_rc, size),
            |this| this.draw_backdrop_blur_inner(backdrop_blur, size),
        );
    }

    fn visit_clip(
        &mut self,
        clip_item: Pin<&i_slint_core::items::Clip>,
        item_rc: &ItemRc,
        size: LogicalSize,
    ) -> RenderingResult {
        if self.current_state.hollow {
            return RenderingResult::ContinueRenderingChildren;
        }
        self.track_behind_bar(
            |r| r.container_intersects_bar(item_rc, size),
            |this| {
                if clip_item.clip() {
                    let (clip_rect, clip_radius) = i_slint_core::item_rendering::clip_content_box(
                        size,
                        clip_item.logical_border_radius(),
                        clip_item.border_width(),
                    );
                    if !this.combine_clip(clip_rect, clip_radius) {
                        return RenderingResult::ContinueRenderingWithoutChildren;
                    }
                }
                RenderingResult::ContinueRenderingChildren
            },
        )
    }

    fn combine_clip(&mut self, rect: LogicalRect, radius: LogicalBorderRadius) -> bool {
        // featherplay patch (change 52, VENDORED.md): during a text glow pass, skip clipping
        // glyphs to the text item's tight `overflow: clip` box so the blurred halo isn't sliced.
        if self.text_glow_pass {
            return true;
        }
        // featherplay patch (change 6, VENDORED.md): an upright rectangle clips to whole
        // device pixels, without anti-aliasing. At a fractional scale (150 %) or scrolled to a
        // fractional offset, an anti-aliased clip's edges fall between pixels, and skia then
        // draws everything inside it through a coverage mask (`SkAAClipBlitter`): every fill
        // and every cover layer of a scrolling list, several times slower than a plain blit.
        // Rounded outwards, so a glyph that reaches into the edge's last pixel isn't cut.
        let to_device = self.canvas.local_to_device_as_3x3();
        if radius.is_zero()
            && to_device.preserves_axis_alignment()
            && let Some(to_local) = to_device.invert()
        {
            let device = to_device.map_rect(to_skia_rect(&(rect * self.scale_factor))).0;
            // (Within a thousandth of a pixel is on the pixel: float noise isn't a new column.)
            const SLACK: f32 = 1e-3;
            let snapped = skia_safe::Rect::new(
                (device.left + SLACK).floor(),
                (device.top + SLACK).floor(),
                (device.right - SLACK).ceil(),
                (device.bottom - SLACK).ceil(),
            );
            self.canvas.clip_rect(to_local.map_rect(snapped).0, None, false);
            return self.canvas.local_clip_bounds().is_some();
        }
        let rounded_rect =
            to_skia_rrect(&(rect * self.scale_factor), &(radius * self.scale_factor));
        self.canvas.clip_rrect(rounded_rect, None, true);
        self.canvas.local_clip_bounds().is_some()
    }

    fn get_current_clip(&self) -> LogicalRect {
        from_skia_rect(&self.canvas.local_clip_bounds().unwrap_or_default()) / self.scale_factor
    }

    fn translate(&mut self, distance: LogicalVector) {
        self.current_state.transform = self.current_state.transform.pre_translate(distance.cast());
        let distance = distance * self.scale_factor;
        self.canvas.translate(skia_safe::Vector::from((distance.x, distance.y)));
    }

    fn current_transform(&self) -> i_slint_core::lengths::ItemTransform {
        self.current_state.transform
    }

    fn rotate(&mut self, angle_in_degrees: f32) {
        self.current_state.transform =
            self.current_state.transform.pre_rotate(euclid::Angle::degrees(angle_in_degrees));
        self.canvas.rotate(angle_in_degrees, None);
    }

    fn scale(&mut self, x_factor: f32, y_factor: f32) {
        self.current_state.transform = self.current_state.transform.pre_scale(x_factor, y_factor);
        self.canvas.scale((x_factor, y_factor));
    }

    fn apply_opacity(&mut self, opacity: f32) {
        self.current_state.alpha *= opacity;
    }

    fn save_state(&mut self) {
        self.canvas.save();
        self.state_stack.push(self.current_state);
    }

    fn restore_state(&mut self) {
        self.current_state = self.state_stack.pop().unwrap();
        self.canvas.restore();
    }

    fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    fn draw_cached_pixmap(
        &mut self,
        item_rc: &i_slint_core::items::ItemRc,
        update_fn: &dyn Fn(&mut dyn FnMut(u32, u32, &[u8])),
    ) {
        if self.current_state.hollow {
            return;
        }
        self.track_behind_bar(
            |r| r.item_size_intersects_bar(item_rc, LogicalSize::default()),
            |this| {
                let skia_image = this.image_cache.get_or_update_cache_entry(item_rc, || {
                    let mut cached_image = None;
                    update_fn(&mut |width: u32, height: u32, data: &[u8]| {
                        let image_info = crate::image_info(
                            skia_safe::ISize::new(width as i32, height as i32),
                            skia_safe::ColorType::RGBA8888,
                            skia_safe::AlphaType::Premul,
                        );
                        cached_image = skia_safe::images::raster_from_data(
                            &image_info,
                            skia_safe::Data::new_copy(data),
                            width as usize * 4,
                        );
                    });
                    cached_image
                });
                let skia_image = match skia_image {
                    Some(img) => img,
                    None => return,
                };
                let _saved_canvas = this.pixel_align_origin_auto_restore();
                this.canvas.draw_image(skia_image, skia_safe::Point::default(), None);
            },
        );
    }

    fn draw_string(&mut self, string: &str, color: i_slint_core::Color) {
        if self.current_state.hollow {
            return;
        }
        sharedparley::draw_text(
            self,
            std::pin::pin!((SharedString::from(string), Brush::from(color))),
            None,
            logical_size_from_api(self.window.size().to_logical(self.scale_factor().get())),
            None,
        );
    }

    fn draw_image_direct(&mut self, image: i_slint_core::graphics::Image) {
        if self.current_state.hollow {
            return;
        }
        let skia_image = super::cached_image::as_skia_image(
            image.clone(),
            &|| LogicalSize::from_untyped(image.size().cast()),
            ImageFit::Fill,
            self.scale_factor,
            1.,
            self.canvas,
            self.surface,
        );

        let skia_image = match skia_image {
            Some(img) => img,
            None => return,
        };

        self.canvas.draw_image(
            skia_image,
            skia_safe::Point::default(),
            self.default_paint().as_ref(),
        );
    }

    fn window(&self) -> &i_slint_core::window::WindowInner {
        i_slint_core::window::WindowInner::from_pub(self.window)
    }

    fn as_any(&mut self) -> Option<&mut dyn core::any::Any> {
        None
    }

    fn visit_opacity(
        &mut self,
        opacity_item: Pin<&Opacity>,
        item_rc: &ItemRc,
        size: LogicalSize,
    ) -> RenderingResult {
        if self.current_state.hollow {
            return RenderingResult::ContinueRenderingChildren;
        }
        self.track_behind_bar(
            |r| r.container_intersects_bar(item_rc, size),
            |this| this.visit_opacity_inner(opacity_item, item_rc, size),
        )
    }

    fn visit_layer(
        &mut self,
        layer_item: Pin<&Layer>,
        self_rc: &ItemRc,
        size: LogicalSize,
    ) -> RenderingResult {
        if self.current_state.hollow {
            return RenderingResult::ContinueRenderingChildren;
        }
        self.track_behind_bar(
            |r| r.container_intersects_bar(self_rc, size),
            |this| {
                // A cached layer would hide the backdrop from the blur, see `visit_opacity`.
                if layer_item.cache_rendering_hint() && !layer_item.wraps_backdrop_blur() {
                    this.render_and_blend_layer(self_rc)
                } else {
                    this.layer_cache.release(self_rc);
                    RenderingResult::ContinueRenderingChildren
                }
            },
        )
    }
}

impl SkiaItemRenderer<'_> {
    fn draw_border_rectangle_inner(
        &mut self,
        rect: Pin<&dyn i_slint_core::item_rendering::RenderBorderRectangle>,
        size: LogicalSize,
    ) {
        let Some(layout) = BorderRectLayout::new(rect, size, self.scale_factor) else {
            return;
        };
        let brush_width = layout.brush_size.width_length();
        let brush_height = layout.brush_size.height_length();

        if let Some(mut fill_paint) =
            self.brush_to_paint(rect.background(), brush_width, brush_height)
        {
            let background_rect = to_skia_rrect(&layout.background_rect, &layout.background_radius);
            fill_paint.set_style(skia_safe::PaintStyle::Fill);
            if !background_rect.is_rect() || self.needs_anti_alias() {
                fill_paint.set_anti_alias(true);
            }
            self.canvas.draw_rrect(background_rect, &fill_paint);
        }

        if layout.border_width.get() > 0.0 {
            let border_rect = to_skia_rrect(&layout.border_rect, &layout.border_radius);
            // featherplay patch (change 58): skip stroking a hollow border when the current
            // clip lies strictly inside its inset interior (e.g. seek-bar / playing-mark dirty
            // ticks inside `BottomBar`, `QueuePanel`, or `MenuPanel`).
            let margin = layout.border_width.get() * 0.5 + 1.5;
            let interior_only = border_rect.width() > 2.0 * margin
                && border_rect.height() > 2.0 * margin
                && self
                    .canvas
                    .local_clip_bounds()
                    .is_some_and(|clip| border_rect.with_inset((margin, margin)).contains(clip));
            if !interior_only
                && let Some(mut border_paint) =
                    self.brush_to_paint(layout.border_color.clone(), brush_width, brush_height)
            {
                border_paint.set_style(skia_safe::PaintStyle::Stroke);
                border_paint.set_stroke_width(layout.border_width.get());
                if !border_rect.is_rect() || self.needs_anti_alias() {
                    border_paint.set_anti_alias(true);
                }
                if !border_rect.is_rect()
                    && self.draw_cached_ring(&layout, &border_rect, &border_paint)
                {
                    return;
                }
                self.canvas.draw_rrect(border_rect, &border_paint);
            }
        }
    }

    fn draw_text_inner(
        &mut self,
        text: Pin<&dyn RenderText>,
        self_rc: &i_slint_core::items::ItemRc,
        size: LogicalSize,
    ) {
        let (horizontal, vertical) = text.alignment();
        let anchor = i_slint_core::item_rendering::text_alignment_anchor(
            size * self.scale_factor,
            horizontal,
            vertical,
        );
        let restore = self.save_canvas_and_pixel_align_origin(anchor);

        // featherplay patch (change 52, VENDORED.md): GPU-accelerated dual-layer Gaussian text
        // glow when `stroke-style == Outside` and `stroke-width >= 2px`. Normal hairlines (such
        // as Light-theme `Center` 0.35px) bypass this and draw as upstream.
        let (stroke_brush, stroke_width, stroke_style) = text.stroke();
        let is_glow = stroke_style == i_slint_core::items::TextStrokeStyle::Outside
            && stroke_width.get() >= 2.0
            && !stroke_brush.is_transparent();

        if is_glow && size.width > 0.0 && size.height > 0.0 {
            let sigma = (stroke_width * self.scale_factor).get();
            self.suppress_text_stroke = true;

            if sigma > 0.0
                && self.current_state.alpha > 0.0
                && let Some(glow_paint) = self.brush_to_paint(
                    stroke_brush,
                    size.width_length() * self.scale_factor,
                    size.height_length() * self.scale_factor,
                )
            {
                let text_rect = to_skia_rect(&PhysicalRect::from_size(size * self.scale_factor));
                let glow_bounds = text_rect.with_outset((sigma * 3.0, sigma * 3.0));

                self.text_glow_pass = true;
                self.text_glow_brush = Some(glow_paint);

                // Layer 1: wide ambient aura (`sigma`).
                if let Some(blur_filter) =
                    skia_safe::image_filters::blur((sigma, sigma), TileMode::Decal, None, None)
                {
                    let mut layer_paint = skia_safe::Paint::default();
                    layer_paint.set_alpha_f(0.78);
                    layer_paint.set_image_filter(blur_filter);
                    let layer = skia_safe::canvas::SaveLayerRec::default()
                        .bounds(&glow_bounds)
                        .paint(&layer_paint);
                    self.canvas.save_layer(&layer);
                    sharedparley::draw_text(
                        self,
                        text,
                        Some(self_rc),
                        size,
                        Some(self.text_layout_cache),
                    );
                    self.canvas.restore();
                }

                // Layer 2: tight luminous core (`sigma * 0.34`) for wide halos, keeping dense
                // CJK strokes sharp on both dark and light themes and across gradient brushes.
                if sigma >= 6.0 * self.scale_factor.get() {
                    let core_sigma = sigma * 0.34;
                    if let Some(core_blur) = skia_safe::image_filters::blur(
                        (core_sigma, core_sigma),
                        TileMode::Decal,
                        None,
                        None,
                    ) {
                        let core_bounds =
                            text_rect.with_outset((core_sigma * 3.0, core_sigma * 3.0));
                        let mut core_paint = skia_safe::Paint::default();
                        core_paint.set_alpha_f(0.95);
                        core_paint.set_image_filter(core_blur);
                        let layer = skia_safe::canvas::SaveLayerRec::default()
                            .bounds(&core_bounds)
                            .paint(&core_paint);
                        self.canvas.save_layer(&layer);
                        sharedparley::draw_text(
                            self,
                            text,
                            Some(self_rc),
                            size,
                            Some(self.text_layout_cache),
                        );
                        self.canvas.restore();
                    }
                }

                self.text_glow_pass = false;
                self.text_glow_brush = None;
            }

            if !text.color().is_transparent() {
                sharedparley::draw_text(
                    self,
                    text,
                    Some(self_rc),
                    size,
                    Some(self.text_layout_cache),
                );
            }

            self.suppress_text_stroke = false;
        } else {
            sharedparley::draw_text(self, text, Some(self_rc), size, Some(self.text_layout_cache));
        }

        if restore {
            self.canvas.restore();
        }
    }

    fn draw_path_inner(
        &mut self,
        path: Pin<&i_slint_core::items::Path>,
        item_rc: &i_slint_core::items::ItemRc,
        size: LogicalSize,
    ) {
        let geometry = PhysicalRect::from(size * self.scale_factor);

        let (physical_offset, skpath): (crate::euclid::Vector2D<f32, PhysicalPx>, _) =
            match self.path_cache.get_or_update_cache_entry(item_rc, || {
                let (logical_offset, path_events): (crate::euclid::Vector2D<f32, LogicalPx>, _) =
                    path.fitted_path_events(item_rc)?;

                let mut builder = skia_safe::PathBuilder::new();
                builder.set_fill_type(match path.fill_rule() {
                    i_slint_core::items::FillRule::Evenodd => skia_safe::PathFillType::EvenOdd,
                    i_slint_core::items::FillRule::Nonzero | _ => skia_safe::PathFillType::Winding,
                });

                for x in path_events.iter() {
                    match x {
                        lyon_path::Event::Begin { at } => {
                            builder.move_to(to_skia_point(
                                LogicalPoint::from_untyped(at) * self.scale_factor,
                            ));
                        }
                        lyon_path::Event::Line { from: _, to } => {
                            builder.line_to(to_skia_point(
                                LogicalPoint::from_untyped(to) * self.scale_factor,
                            ));
                        }
                        lyon_path::Event::Quadratic { from: _, ctrl, to } => {
                            builder.quad_to(
                                to_skia_point(LogicalPoint::from_untyped(ctrl) * self.scale_factor),
                                to_skia_point(LogicalPoint::from_untyped(to) * self.scale_factor),
                            );
                        }

                        lyon_path::Event::Cubic { from: _, ctrl1, ctrl2, to } => {
                            builder.cubic_to(
                                to_skia_point(
                                    LogicalPoint::from_untyped(ctrl1) * self.scale_factor,
                                ),
                                to_skia_point(
                                    LogicalPoint::from_untyped(ctrl2) * self.scale_factor,
                                ),
                                to_skia_point(LogicalPoint::from_untyped(to) * self.scale_factor),
                            );
                        }
                        lyon_path::Event::End { last: _, first: _, close } => {
                            if close {
                                builder.close();
                            }
                        }
                    }
                }

                (logical_offset * self.scale_factor, builder.detach()).into()
            }) {
                Some(offset_and_path) => offset_and_path,
                None => return,
            };

        self.canvas.translate((physical_offset.x, physical_offset.y));

        let anti_alias = path.anti_alias();

        // For Path elements with conic gradients, we need to handle the viewbox transformation
        let viewbox_width = path.viewbox_width();
        let viewbox_height = path.viewbox_height();

        let paint = if viewbox_width > 0.0 && viewbox_height > 0.0 {
            let fill = path.fill();
            if matches!(fill, Brush::SolidColor(_)) {
                self.brush_to_paint(fill, geometry.width_length(), geometry.height_length())
            } else {
                // If there's a viewbox, we need to create the gradient in viewbox space
                // and then transform it to the actual size
                let scale_x = geometry.width() / viewbox_width;
                let scale_y = geometry.height() / viewbox_height;

                let paint = self.default_paint().unwrap_or_default();
                if let Some((mut paint, shader)) = Self::brush_to_shader(
                    paint,
                    fill,
                    PhysicalLength::new(viewbox_width),
                    PhysicalLength::new(viewbox_height),
                    ScaleFactor::new(1.0),
                ) {
                    // Apply the viewbox transformation to the shader
                    let transform = skia_safe::Matrix::scale((scale_x, scale_y));
                    paint.set_shader(shader.with_local_matrix(&transform));
                    Some(paint)
                } else {
                    None
                }
            }
        } else {
            self.brush_to_paint(path.fill(), geometry.width_length(), geometry.height_length())
        };

        if let Some(mut fill_paint) = paint {
            fill_paint.set_anti_alias(anti_alias);
            self.canvas.draw_path(&skpath, &fill_paint);
        }
        if let Some(mut border_paint) =
            self.brush_to_paint(path.stroke(), geometry.width_length(), geometry.height_length())
        {
            border_paint.set_anti_alias(anti_alias);
            border_paint.set_stroke_width((path.stroke_width() * self.scale_factor).get());
            border_paint.set_stroke_cap(match path.stroke_line_cap() {
                i_slint_core::items::LineCap::Round => skia_safe::PaintCap::Round,
                i_slint_core::items::LineCap::Square => skia_safe::PaintCap::Square,
                i_slint_core::items::LineCap::Butt | _ => skia_safe::PaintCap::Butt,
            });
            border_paint.set_stroke_join(match path.stroke_line_join() {
                i_slint_core::items::LineJoin::Round => skia_safe::PaintJoin::Round,
                i_slint_core::items::LineJoin::Bevel => skia_safe::PaintJoin::Bevel,
                i_slint_core::items::LineJoin::Miter | _ => skia_safe::PaintJoin::Miter,
            });
            border_paint.set_stroke_miter(path.stroke_miter_limit());
            // featherplay patch (change 58): read `stroke_dash_array` for dirty tracking, and
            // skip `Vec` allocation + FFI `PathEffect::dash` call when empty.
            let dash_array = path.stroke_dash_array();
            if !dash_array.is_empty() {
                border_paint.set_path_effect(skia_safe::PathEffect::dash(
                    &dash_array.iter().map(|x| x * self.scale_factor.get()).collect::<Vec<_>>(),
                    path.stroke_dash_offset().get() * self.scale_factor.get(),
                ));
            }

            border_paint.set_stroke(true);
            self.canvas.draw_path(&skpath, &border_paint);
        }
    }

    fn draw_box_shadow_inner(
        &mut self,
        box_shadow: Pin<&i_slint_core::items::BoxShadow>,
        self_rc: &i_slint_core::items::ItemRc,
        _size: LogicalSize,
    ) {
        let offset = LogicalPoint::from_lengths(box_shadow.offset_x(), box_shadow.offset_y())
            * self.scale_factor;
        let inset = box_shadow.inset();
        let spread = box_shadow.spread() * self.scale_factor;

        // featherplay patch (change 17): with no offset, blur or spread a drop shadow is all
        // under its element, so it shows nothing (1.18 returned here too; 1.19, whose shadow
        // follows the fill, draws it under a translucent one).
        if !inset
            && offset.x == 0.
            && offset.y == 0.
            && box_shadow.blur().get() == 0 as i_slint_core::Coord
            && spread.get() == 0.
        {
            return;
        }

        // featherplay patch (change 17 & 59): a drop shadow is its colourless mask
        // (`SHADOW_MASKS`) drawn in its colour. Through the shared box shadow cache, which keys
        // its images on the colour too, each frame of a colour fade made and blurred an image of
        // its own, and kept the last 16: Now playing's glow fading to a new cover's accent left
        // ~26 MB of them at 1600x1000 at 150 %.
        if inset {
            let Some(cached_shadow_image) = self.box_shadow_cache.get_box_shadow(
                self_rc,
                self.image_cache,
                box_shadow,
                self.scale_factor,
                |shadow_options| Self::render_inset_shadow_image(self.canvas, shadow_options),
            ) else {
                return;
            };
            // Inset image is sized exactly to the geometry; blit at origin.
            self.canvas.draw_image(
                cached_shadow_image,
                skia_safe::Point::new(0., 0.),
                self.default_paint().as_ref(),
            );
            return;
        }

        let Some(options) = BoxShadowOptions::new(self_rc, box_shadow, self.scale_factor) else {
            return;
        };
        let mut mask_paint = crate::solid_paint(&options.color);
        mask_paint.set_alpha_f(mask_paint.alpha_f() * self.current_state.alpha);
        let opaque_source = options.opaque_source_radius();
        let Some(mask) = Self::drop_shadow_mask(self.canvas, options) else {
            return;
        };

        let blur = box_shadow.blur() * self.scale_factor;
        let pad = blur.get() + spread.get();
        // featherplay patch (change 13, VENDORED.md): the part of the shadow its own
        // rectangle's opaque background covers isn't drawn. Most of a large shadow is
        // under its rectangle, and skia blends every pixel of the shadow's image: the Now
        // playing cover's shadow was ~15 % of a 4K lyrics toggle frame. The shadow item
        // has the rectangle's background and radii (`opaque_source_radius`).
        let saved = opaque_source.is_some();
        if let Some(radius) = opaque_source {
            let device = _size * self.scale_factor;
            let (w, h) = (device.width, device.height);
            // A device pixel in from the edges, whose pixels the background may only
            // partly cover; the corners' squares are drawn whole.
            let corners =
                [radius.top_left, radius.top_right, radius.bottom_right, radius.bottom_left];
            let r = corners.into_iter().fold(0., f32::max) + 1.;
            self.canvas.save();
            for rect in [
                skia_safe::Rect::new(r, 1., w - r, h - 1.),
                skia_safe::Rect::new(1., r, w - 1., h - r),
            ] {
                if !rect.is_empty() {
                    self.canvas.clip_rect(rect, skia_safe::ClipOp::Difference, false);
                }
            }
        }
        let origin = to_skia_point(offset - PhysicalPoint::new(pad, pad).to_vector());
        if mask.div == 1 {
            self.canvas.draw_image(&mask.image, origin, Some(&mask_paint));
        } else {
            // Map strictly `[0, full_size / div]` -> `[origin, origin + full_size]` at exact
            // uniform scale `div`, preventing both shadow drift and overflow past the shadow's
            // dirty bounding rect.
            let inv = 1.0 / mask.div as f32;
            let src = skia_safe::Rect::from_wh(
                mask.full_size.width as f32 * inv,
                mask.full_size.height as f32 * inv,
            );
            let dst = skia_safe::Rect::from_xywh(
                origin.x,
                origin.y,
                mask.full_size.width as f32,
                mask.full_size.height as f32,
            );
            self.canvas.draw_image_rect_with_sampling_options(
                &mask.image,
                Some((&src, skia_safe::canvas::SrcRectConstraint::Fast)),
                dst,
                skia_safe::FilterMode::Linear,
                &mask_paint,
            );
        }
        if saved {
            self.canvas.restore();
        }
    }

    fn draw_backdrop_blur_inner(
        &mut self,
        backdrop_blur: Pin<&i_slint_core::items::BackdropBlur>,
        size: LogicalSize,
    ) {
        let sigma = (backdrop_blur.blur() * self.scale_factor).get();
        if sigma <= 0. {
            return;
        }
        let border_radius = backdrop_blur.logical_border_radius();
        let bounds = to_skia_rect(&PhysicalRect::from_size(size * self.scale_factor));
        if bounds.is_empty()
            || self.current_state.alpha <= 0.0
            || skia_safe::QuickReject::quick_reject(self.canvas, &bounds)
        {
            return;
        }
        // featherplay patch (change 59): downscaled snapshot + blur + linear upscale fast path
        // mirroring `draw_cached_bar_blur` (1/4 res for `sigma >= 16`, 1/2 res for `8 <= sigma < 16`)
        // when the transform is axis-aligned (covers translation and popover `transform-scale`)
        // and the active surface can be snapshotted directly. Includes up to `3 * dev_sigma` blur
        // outset clamped inside surface bounds so edges match `SaveLayerRec::backdrop` without
        // clipping or 1-px misalignment.
        if sigma > 0.0 && self.bar_blur.is_some() {
            let local_to_device = self.canvas.local_to_device_as_3x3();
            let canvas_bounds = skia_safe::IRect::from_size(self.canvas.base_layer_size());
            if local_to_device.preserves_axis_alignment() && !canvas_bounds.is_empty() {
                let vx = local_to_device.map_vector((sigma, 0.0));
                let vy = local_to_device.map_vector((0.0, sigma));
                let dev_sigma_x = vx.x.abs().max(vy.x.abs());
                let dev_sigma_y = vx.y.abs().max(vy.y.abs());
                if dev_sigma_x > 0.0 && dev_sigma_y > 0.0 {
                    let device_frect = local_to_device.map_rect(bounds).0;
                    let device_irect: skia_safe::IRect =
                        skia_safe::RoundOut::round_out(&device_frect);
                    let Some(visible_dev) =
                        skia_safe::IRect::intersect(&device_irect, &canvas_bounds)
                    else {
                        return;
                    };
                    let outset_x = (dev_sigma_x * 3.0).ceil() as i32;
                    let outset_y = (dev_sigma_y * 3.0).ceil() as i32;
                    let capture_rect = skia_safe::IRect::from_ltrb(
                        visible_dev.left.saturating_sub(outset_x).max(canvas_bounds.left),
                        visible_dev.top.saturating_sub(outset_y).max(canvas_bounds.top),
                        visible_dev.right.saturating_add(outset_x).min(canvas_bounds.right),
                        visible_dev.bottom.saturating_add(outset_y).min(canvas_bounds.bottom),
                    );
                    if !capture_rect.is_empty()
                        && let Some(captured) = crate::snapshot_active_surface(capture_rect)
                        && captured.width() == capture_rect.width()
                        && captured.height() == capture_rect.height()
                    {
                        let color_type = match self.canvas.image_info().color_type() {
                            skia_safe::ColorType::Unknown => skia_safe::ColorType::RGBA8888,
                            ct => ct,
                        };
                        let div = if sigma >= 16.0 {
                            4
                        } else if sigma >= 8.0 {
                            2
                        } else {
                            1
                        };
                        let blur_w = ((capture_rect.width() + div - 1) / div).max(1);
                        let blur_h = ((capture_rect.height() + div - 1) / div).max(1);
                        let scale_x = blur_w as f32 / capture_rect.width() as f32;
                        let scale_y = blur_h as f32 / capture_rect.height() as f32;
                        let blur_info = crate::image_info(
                            (blur_w, blur_h),
                            color_type,
                            skia_safe::AlphaType::Premul,
                        );
                        let src_rect = skia_safe::Rect::from_wh(
                            capture_rect.width() as f32,
                            capture_rect.height() as f32,
                        );
                        let dst_rect = skia_safe::Rect::from_wh(blur_w as f32, blur_h as f32);
                        if let Some(mut blur_surface) = self.canvas.new_surface(&blur_info, None)
                            && let Some(img_filter) = skia_safe::image_filters::image(
                                captured,
                                Some(&src_rect),
                                Some(&dst_rect),
                                Some(skia_safe::FilterMode::Linear.into()),
                            )
                            && let Some(blur_filter) = skia_safe::image_filters::blur(
                                (dev_sigma_x * scale_x, dev_sigma_y * scale_y),
                                Some(TileMode::Clamp),
                                img_filter,
                                None,
                            )
                        {
                            let filter = if self.is_gpu {
                                frosted_vibrancy_filter(blur_filter)
                            } else {
                                blur_filter
                            };
                            let mut blur_paint = skia_safe::Paint::default();
                            blur_paint.set_image_filter(filter);
                            blur_surface.canvas().clear(skia_safe::Color::TRANSPARENT);
                            blur_surface.canvas().draw_paint(&blur_paint);
                            let blurred = blur_surface.image_snapshot();

                            self.canvas.save();
                            self.combine_clip(LogicalRect::from_size(size), border_radius);
                            self.canvas.reset_matrix();
                            let paint = Self::backdrop_layer_paint(self.current_state.alpha);
                            self.canvas.draw_image_rect_with_sampling_options(
                                &blurred,
                                None,
                                skia_safe::Rect::from(capture_rect),
                                skia_safe::FilterMode::Linear,
                                &paint,
                            );
                            self.canvas.restore();
                            return;
                        }
                    }
                }
            }
        }
        // Skia reads the backdrop around the bounds too, see `BackdropBlur::bounding_rect`.
        // featherplay patch (change 52, VENDORED.md): clamp edge samples instead of `Decal` so
        // `BackdropBlur` near window edges, rounded rects and `LyricLine` boxes never dark-fringe.
        let Some(blur_filter) = skia_safe::image_filters::blur(
            (sigma, sigma),
            Some(skia_safe::TileMode::Clamp),
            None,
            None,
        ) else {
            return;
        };
        let filter = if self.is_gpu {
            frosted_vibrancy_filter(blur_filter)
        } else {
            blur_filter
        };
        self.canvas.save();
        self.combine_clip(LogicalRect::from_size(size), border_radius);
        let paint = Self::backdrop_layer_paint(self.current_state.alpha);
        let layer = skia_safe::canvas::SaveLayerRec::default()
            .bounds(&bounds)
            .backdrop(&filter)
            .paint(&paint);
        self.canvas.save_layer(&layer);
        self.canvas.restore();
        self.canvas.restore();
    }

    fn visit_opacity_inner(
        &mut self,
        opacity_item: Pin<&Opacity>,
        item_rc: &ItemRc,
        size: LogicalSize,
    ) -> RenderingResult {
        let opacity = opacity_item.opacity();
        // featherplay patch (change 58): skip `group_blur_sentinel` traversal, layer checks, and
        // child visits whenever `opacity <= 0.0`, releasing any cached group blur immediately.
        if opacity <= 0.0 {
            if !self.group_blur_cache.is_empty() {
                self.group_blur_cache.release(item_rc);
            }
            return RenderingResult::ContinueRenderingWithoutChildren;
        }
        // featherplay patch (change 55, 58 & 70, VENDORED.md): cached single-pass group blur /
        // luminous glow triggered by a 0x0 `BasicBorderRectangle` / `BorderRectangle` sentinel
        // child with `border_width >= 0.05px` (and physical sigma >= 0.05) and
        // `border_color == #00000001`. Zero `BackdropBlur` items are used, so `i-slint-core`
        // never expands dirty rects across lyrics lines.
        let sentinel = group_blur_sentinel(item_rc);
        if let Some((logical_sigma, is_glow)) = sentinel
            && logical_sigma * self.scale_factor.get() >= 0.05
        {
            let effective_alpha = opacity * self.current_state.alpha;
            if (effective_alpha * 255.0) as u32 == 0 {
                if !self.group_blur_cache.is_empty() {
                    self.group_blur_cache.release(item_rc);
                }
                return RenderingResult::ContinueRenderingWithoutChildren;
            }
            let phys_w = (size.width * self.scale_factor.get()).ceil() as i32;
            let phys_h = (size.height * self.scale_factor.get()).ceil() as i32;
            if phys_w <= 0 || phys_h <= 0 {
                if !self.group_blur_cache.is_empty() {
                    self.group_blur_cache.release(item_rc);
                }
                return RenderingResult::ContinueRenderingWithoutChildren;
            }
            let dst_rect = skia_safe::Rect::from_wh(phys_w as f32, phys_h as f32);
            // Skip off-clip / off-viewport blurred groups without evicting cached entries: during
            // partial frames (e.g. seek bar or clock ticks), visible items outside the dirty clip
            // are also rejected here; stale off-page eviction runs at end of frame in `lib.rs`.
            if skia_safe::QuickReject::quick_reject(self.canvas, &dst_rect) {
                return RenderingResult::ContinueRenderingWithoutChildren;
            }
            let target_size = skia_safe::ISize::new(phys_w, phys_h);
            let sigma = logical_sigma * self.scale_factor.get();
            let sigma_bits = sigma.to_bits();
            let is_gpu = self.is_gpu;

            let blurred = if self.in_group_blur {
                self.render_group_blur_image(item_rc, target_size, sigma, is_glow)
            } else {
                let (mapped_rect, visible_rect) = if self.group_blur_frame != 0 {
                    let mapped = self.canvas.local_to_device_as_3x3().map_rect(dst_rect).0;
                    let visible = self
                        .canvas
                        .device_clip_bounds()
                        .and_then(|clip| {
                            let mut inter = mapped;
                            inter.intersect(skia_safe::Rect::from(clip)).then_some(inter)
                        })
                        .unwrap_or(mapped);
                    (mapped, visible)
                } else {
                    (skia_safe::Rect::new_empty(), skia_safe::Rect::new_empty())
                };
                let image = {
                    let mut entry = self.group_blur_cache.get_or_update_cache_entry_ref_unless(
                        item_rc,
                        || {
                            // Track item geometry and sentinel properties inside the cache's
                            // dependency tracker in addition to child properties.
                            let _ = item_rc.geometry();
                            let _ = group_blur_sentinel(item_rc);
                            self.render_group_blur_image(item_rc, target_size, sigma, is_glow).map(
                                |image| crate::CachedGroupBlur {
                                    size: target_size,
                                    sigma_bits,
                                    is_glow,
                                    is_gpu,
                                    last_frame: self.group_blur_frame,
                                    last_mapped_rect: mapped_rect,
                                    last_visible_rect: visible_rect,
                                    image,
                                },
                            )
                        },
                        |cached| {
                            cached.as_ref().is_none_or(|c| {
                                c.size != target_size
                                    || c.sigma_bits != sigma_bits
                                    || c.is_glow != is_glow
                                    || c.is_gpu != is_gpu
                            })
                        },
                    );
                    if let Some(cached) = entry.as_mut() {
                        if self.group_blur_frame != 0 {
                            cached.last_frame = self.group_blur_frame;
                            if cached.last_mapped_rect == mapped_rect {
                                cached.last_visible_rect.join(visible_rect);
                            } else {
                                cached.last_mapped_rect = mapped_rect;
                                cached.last_visible_rect = visible_rect;
                            }
                        }
                        Some(cached.image.clone())
                    } else {
                        None
                    }
                };
                if image.is_none() && !self.group_blur_cache.is_empty() {
                    self.group_blur_cache.release(item_rc);
                }
                image
            };

            let Some(blurred) = blurred else {
                // E.g. `PictureRecorder` during `resize(0, 0)`: nothing to blur offscreen.
                return if is_glow {
                    RenderingResult::ContinueRenderingWithoutChildren
                } else {
                    self.apply_opacity(opacity);
                    RenderingResult::ContinueRenderingChildren
                };
            };

            // Treat near-1.0 sentinel opacity (used so Slint keeps the `Opacity` node) as full alpha.
            let group_alpha =
                if opacity >= 0.999 { self.current_state.alpha } else { effective_alpha };
            let mut paint = skia_safe::Paint::default();
            paint.set_alpha_f(group_alpha);
            if blurred.width() == phys_w && blurred.height() == phys_h {
                self.canvas.draw_image_with_sampling_options(
                    &blurred,
                    (0.0, 0.0),
                    skia_safe::FilterMode::Linear,
                    Some(&paint),
                );
            } else {
                self.canvas.draw_image_rect_with_sampling_options(
                    &blurred,
                    None,
                    dst_rect,
                    skia_safe::FilterMode::Linear,
                    &paint,
                );
            }
            // featherplay patch (change 66, VENDORED.md): the children are visited without
            // being drawn, so the partial renderer re-evaluates their change trackers. Skipped,
            // a child drawn through it before the group blurred (a lyrics line while it was the
            // one playing) kept a tracker that went dirty and was never evaluated again, and its
            // rectangle was repainted every frame for as long as the line stayed blurred.
            if !self.in_group_blur {
                self.current_state.hollow = true;
                return RenderingResult::ContinueRenderingChildren;
            }
            return RenderingResult::ContinueRenderingWithoutChildren;
        }
        if !self.group_blur_cache.is_empty() {
            self.group_blur_cache.release(item_rc);
        }
        // When a group-blur / glow sentinel's sigma is below the 0.05 px threshold (e.g. on the
        // tail of a 220 ms DoF fade), never fall through to `Opacity::need_layer` for the near-1.0
        // sentinel opacity: a glow with zero sigma draws nothing, and DoF text renders directly
        // through `PartialRenderer` without an unnecessary offscreen `save_layer`.
        if let Some((_, is_glow)) = sentinel {
            if is_glow {
                return RenderingResult::ContinueRenderingWithoutChildren;
            }
            if opacity >= 0.999 {
                return RenderingResult::ContinueRenderingChildren;
            }
        }
        if Opacity::need_layer(item_rc, opacity) && !over_kept_layer(item_rc) {
            // featherplay patch (change 19, VENDORED.md): a layer that would be blended at
            // alpha 0 shows nothing, so it isn't made and its children aren't visited.
            // Upstream made it, drew the children into it wherever they reached the clip,
            // and blended it away. Hover buttons, tooltips and menus wait at opacity 0, most
            // of them layers, so every frame of the playing mark went through them all: a
            // tenth of a Liked songs frame. The opacity is read first, so its change to
            // something visible still repaints the whole subtree. Its children are drawn
            // through this renderer, not the partial one, so they have no change trackers of
            // their own to be left dirty.
            if (opacity * 255.) as u32 == 0 {
                return RenderingResult::ContinueRenderingWithoutChildren;
            }
            let window_adapter = WindowInner::from_pub(self.window).window_adapter();
            let bounds;
            let mut layer = skia_safe::canvas::SaveLayerRec::default();
            // featherplay patch (change 59): when `draw_backdrop_blur` can snapshot the root
            // active surface directly (axis-aligned transform on the main surface), a fading
            // frosted popover doesn't need `INIT_WITH_PREVIOUS` or an unbounded full-window
            // `save_layer` (which allocated a 33 MB 4K RT and copied the whole screen on every
            // fade frame). Bound it tightly to the children just like ordinary opacity layers.
            let needs_init_previous = opacity_item.wraps_backdrop_blur()
                && !(self.bar_blur.is_some()
                    && crate::has_active_surface()
                    && self.canvas.local_to_device_as_3x3().preserves_axis_alignment());
            let paint = if needs_init_previous {
                // Skia's backdrop filter only reads the layer it's drawn into.
                layer = layer.flags(skia_safe::canvas::SaveLayerFlags::INIT_WITH_PREVIOUS);
                Self::backdrop_layer_paint(opacity)
            } else {
                // featherplay patch (change 11, VENDORED.md): the layer only as large as what
                // the children draw (their shadows included), a pixel to spare; skia rounds it
                // out to whole device pixels. Upstream passes no bounds, so skia makes the layer
                // as large as the clip, the whole repainted region: a small tooltip fading out
                // while the lyrics toggle repaints most of a 4K window cleared and blended a
                // second full buffer in every frame. (Not under a backdrop blur, which reads
                // around what it covers.)
                let children = i_slint_core::properties::evaluate_no_tracking(|| {
                    i_slint_core::item_rendering::item_children_bounding_rect(
                        item_rc,
                        &window_adapter,
                    )
                });
                bounds = to_skia_rect(&(children * self.scale_factor)).with_outset((1., 1.));
                layer = layer.bounds(&bounds);
                let mut paint = skia_safe::Paint::default();
                paint.set_alpha_f(opacity);
                paint
            };
            self.canvas.save_layer(&layer.paint(&paint));
            self.state_stack.push(self.current_state);
            self.current_state.alpha = 1.0;

            i_slint_core::item_rendering::render_item_children(
                self,
                item_rc.item_tree(),
                item_rc.index() as isize,
                &window_adapter,
            );

            self.current_state = self.state_stack.pop().unwrap();
            self.canvas.restore();
            RenderingResult::ContinueRenderingWithoutChildren
        } else {
            self.apply_opacity(opacity);
            RenderingResult::ContinueRenderingChildren
        }
    }
}

impl<'a> LayerRenderer<'a> for SkiaItemRenderer<'a> {
    type LayerTarget = skia_safe::Surface;
    type Image = skia_safe::Image;

    fn layer_cache(&self) -> &'a ItemCache<Option<(PhysicalPoint, Self::Image)>> {
        self.layer_cache
    }

    fn create_layer_target(
        &mut self,
        _item_rc: &ItemRc,
        physical_size: euclid::Size2D<f32, PhysicalPx>,
    ) -> Option<Self::LayerTarget> {
        // featherplay patch (change 7, VENDORED.md): the layer in the pixel format it's drawn
        // into (the window's is BGRA), so an opaque layer is blitted as a plain copy.
        let color_type = match self.canvas.image_info().color_type() {
            skia_safe::ColorType::Unknown => skia_safe::ColorType::RGBA8888,
            color_type => color_type,
        };
        let image_info = crate::image_info(
            to_skia_size(&physical_size).to_ceil(),
            color_type,
            skia_safe::AlphaType::Premul,
        );
        self.canvas.new_surface(&image_info, None)
    }

    fn render_into_layer(
        &mut self,
        mut surface: Self::LayerTarget,
        item_rc: &ItemRc,
        bounding_rect: LogicalRect,
    ) -> Self::Image {
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::TRANSPARENT);

        let mut sub_renderer = SkiaItemRenderer::new(
            canvas,
            self.window,
            self.surface,
            self.image_cache,
            self.layer_cache,
            self.path_cache,
            self.text_layout_cache,
            self.box_shadow_cache,
            self.group_blur_cache,
        );
        sub_renderer.translate(-bounding_rect.origin.to_vector());

        i_slint_core::item_rendering::render_item_children(
            &mut sub_renderer,
            item_rc.item_tree(),
            item_rc.index() as isize,
            &WindowInner::from_pub(self.window).window_adapter(),
        );

        opaque_layer_image(&mut surface).unwrap_or_else(|| surface.image_snapshot())
    }
}

/// featherplay patch (change 72, VENDORED.md): blurs `img` (a text group drawn whole at
/// `size`) on a surface of half its size per axis, shrinking it with bilinear sampling (2x2
/// averaged) on the way in; the blit draws the result back at `size`, bilinear again. The two
/// resamplings soften it as a Gaussian of about 0.75 px^2 of variance would (measured against
/// the whole-resolution blur, offscreen, 2026-12-10), so the blur takes that much less: at the
/// `sigma 2` threshold the half-size image and the whole one differ by less than one frame of
/// the blur easing does.
fn blur_at_half_resolution(
    canvas: &skia_safe::Canvas,
    img: skia_safe::Image,
    size: skia_safe::ISize,
    sigma: f32,
    color_type: skia_safe::ColorType,
) -> Option<skia_safe::Image> {
    const RESAMPLING_VARIANCE: f32 = 0.75;
    let w = ((size.width + 1) / 2).max(1);
    let h = ((size.height + 1) / 2).max(1);
    let (scale_x, scale_y) =
        (w as f32 / size.width.max(1) as f32, h as f32 / size.height.max(1) as f32);
    let info = crate::image_info((w, h), color_type, skia_safe::AlphaType::Premul);
    let mut surface = canvas.new_surface(&info, None)?;
    surface.canvas().clear(skia_safe::Color::TRANSPARENT);
    let shrunk = skia_safe::image_filters::image(
        img,
        Some(&skia_safe::Rect::from_wh(size.width as f32, size.height as f32)),
        Some(&skia_safe::Rect::from_wh(w as f32, h as f32)),
        Some(skia_safe::FilterMode::Linear.into()),
    );
    let s = (sigma * sigma - RESAMPLING_VARIANCE).max(0.0).sqrt();
    let mut paint = skia_safe::Paint::default();
    paint.set_image_filter(skia_safe::image_filters::blur(
        (s * scale_x, s * scale_y),
        TileMode::Decal,
        shrunk,
        None,
    )?);
    surface.canvas().draw_paint(&paint);
    Some(surface.image_snapshot())
}

/// featherplay patch (change 55 & 70, VENDORED.md): checks whether `item_rc`'s first child
/// (unwrapping a lone compiler-kept `Empty` / `Rectangle` / `Clip` wrapper in debug builds) is a
/// 0x0 `BasicBorderRectangle` or `BorderRectangle` sentinel with `border_width >= 0.05` and
/// `border_color == #00000001`. Returns `Some((logical_sigma, is_glow))` where
/// `is_glow = border_radius > 0.5`.
fn group_blur_sentinel(item_rc: &ItemRc) -> Option<(f32, bool)> {
    let mut node = item_rc.first_child()?;
    for _ in 0..3 {
        if let Some(rect) = node.downcast::<i_slint_core::items::BasicBorderRectangle>() {
            let geom = node.geometry();
            if geom.width() <= 0.0 && geom.height() <= 0.0 {
                let r = rect.as_pin_ref();
                let bw = r.border_width().get();
                if bw >= 0.05
                    && matches!(
                        r.border_color(),
                        Brush::SolidColor(c) if c == Color::from_argb_u8(1, 0, 0, 0)
                    )
                {
                    return Some((bw, r.border_radius().get() > 0.5));
                }
            }
            return None;
        }
        if let Some(rect) = node.downcast::<i_slint_core::items::BorderRectangle>() {
            let geom = node.geometry();
            if geom.width() <= 0.0 && geom.height() <= 0.0 {
                let r = rect.as_pin_ref();
                let bw = r.border_width().get();
                if bw >= 0.05
                    && matches!(
                        r.border_color(),
                        Brush::SolidColor(c) if c == Color::from_argb_u8(1, 0, 0, 0)
                    )
                {
                    return Some((bw, r.border_radius().get() > 0.5));
                }
            }
            return None;
        }
        if node.next_sibling().is_none()
            && (node.downcast::<i_slint_core::items::Empty>().is_some()
                || node.downcast::<i_slint_core::items::Rectangle>().is_some()
                || node.downcast::<i_slint_core::items::Clip>().is_some())
        {
            node = node.first_child()?;
        } else {
            return None;
        }
    }
    None
}

/// featherplay patch (change 12, VENDORED.md): whether an `opacity`'s only child is a kept
/// layer (`cache-rendering-hint`). Then nothing need be drawn through a layer of its own: the
/// kept layer is one image, and blending it with the opacity's alpha is what the extra layer
/// would have done. Through one, a fading cover's layer was drawn again (its art resampled)
/// in every frame of the fade; this way it's drawn once and only blended.
fn over_kept_layer(item_rc: &ItemRc) -> bool {
    let Some(child) = item_rc.first_child() else { return false };
    child.next_sibling().is_none()
        && child.downcast::<Layer>().is_some_and(|layer| {
            // A layer around a backdrop blur isn't kept (`visit_layer`).
            let layer = layer.as_pin_ref();
            layer.cache_rendering_hint() && !layer.wraps_backdrop_blur()
        })
}

/// featherplay patch (change 7, VENDORED.md): a copy of the layer marked opaque, if every one
/// of its pixels is. Skia blends a premultiplied image into what's under it pixel by pixel; an
/// opaque one in the destination's format it copies row by row. A layer whose item fills it
/// (a cover squared off on the ground, a flat cover) is drawn on every frame a list scrolls it,
/// so this is checked once, when the layer is made.
fn opaque_layer_image(surface: &mut skia_safe::Surface) -> Option<skia_safe::Image> {
    let pixmap = surface.peek_pixels()?;
    let info = pixmap.info().clone();
    if !matches!(
        info.color_type(),
        skia_safe::ColorType::RGBA8888 | skia_safe::ColorType::BGRA8888
    ) {
        return None;
    }
    let row_bytes = pixmap.row_bytes();
    let width = info.width().max(0) as usize * 4;
    let height = info.height().max(0) as usize;
    let bytes = pixmap.bytes()?;
    let opaque = bytes
        .chunks(row_bytes)
        .take(height)
        .all(|row| row.len() >= width && row[..width].chunks_exact(4).all(|px| px[3] == 0xff));
    if !opaque {
        return None;
    }
    skia_safe::images::raster_from_data(
        &info.with_alpha_type(skia_safe::AlphaType::Opaque),
        skia_safe::Data::new_copy(bytes),
        row_bytes,
    )
}

impl GlyphRenderer for SkiaItemRenderer<'_> {
    type PlatformBrush = skia_safe::Paint;

    fn platform_text_fill_brush(
        &mut self,
        brush: i_slint_core::Brush,
        size: LogicalSize,
    ) -> Option<Self::PlatformBrush> {
        // featherplay patch (change 52, VENDORED.md): glow passes draw the glyphs with the
        // glow brush even when the text's own color is transparent.
        if self.text_glow_pass {
            return self.text_glow_brush.clone();
        }
        self.brush_to_paint(
            brush,
            size.width_length() * self.scale_factor,
            size.height_length() * self.scale_factor,
        )
    }

    fn platform_brush_for_color(
        &mut self,
        color: &i_slint_core::Color,
    ) -> Option<Self::PlatformBrush> {
        if color.alpha() == 0 {
            None
        } else if self.is_gpu {
            let mut paint = crate::solid_paint(color);
            if !self.current_state.alpha.approx_eq(&1.0) {
                paint.set_alpha_f(paint.alpha_f() * self.current_state.alpha);
            }
            Some(paint)
        } else {
            let mut paint = self.default_paint().unwrap_or_default();
            paint.set_shader(crate::color_shader(color));
            Some(paint)
        }
    }

    fn platform_text_stroke_brush(
        &mut self,
        brush: i_slint_core::Brush,
        physical_stroke_width: f32,
        size: LogicalSize,
    ) -> Option<Self::PlatformBrush> {
        // featherplay patch (change 52, VENDORED.md): glow-mode text replaces the thick
        // outside stroke with Gaussian blur layers, so suppress the raw glyph outline pass.
        if self.suppress_text_stroke {
            return None;
        }
        match self.brush_to_paint(
            brush.clone(),
            size.width_length() * self.scale_factor,
            size.height_length() * self.scale_factor,
        ) {
            Some(mut stroke_paint) => {
                stroke_paint.set_style(skia_safe::PaintStyle::Stroke);
                stroke_paint.set_stroke_width(physical_stroke_width);
                // Set stroke cap/join/miter to match FemtoVG
                stroke_paint.set_stroke_cap(skia_safe::PaintCap::Butt);
                stroke_paint.set_stroke_join(skia_safe::PaintJoin::Miter);
                stroke_paint.set_stroke_miter(10.0);
                Some(stroke_paint)
            }
            None => None,
        }
    }

    fn snap_selection_x(&self, x: f32) -> f32 {
        let Some(origin) = self.translation_origin() else { return x };
        (origin.x + x).round() - origin.x
    }

    fn snap_y(&self, y: f32) -> f32 {
        let Some(origin) = self.translation_origin() else { return y };
        (origin.y + y).round() - origin.y
    }

    fn draw_glyph_run(
        &mut self,
        font: &sharedparley::parley::FontData,
        font_size: PhysicalLength,
        normalized_coords: &[i16],
        synthesis: &fontique::Synthesis,
        brush: Self::PlatformBrush,
        y_offset: sharedparley::PhysicalLength,
        glyphs_it: &mut dyn Iterator<Item = sharedparley::parley::layout::Glyph>,
    ) {
        use crate::font_cache::NOTDEF_GLYPHS;
        use std::sync::atomic::Ordering;
        // featherplay patch (change 28): the elision's "…" in its run's weight and style.
        let synthesis = &run_synthesis(font, normalized_coords, synthesis);
        let Some(type_face) = crate::font_cache::FONT_CACHE
            .with_borrow_mut(|font_cache| font_cache.font_with_variations(font, synthesis))
        else {
            // featherplay patch: counted as missing.
            NOTDEF_GLYPHS.fetch_add(glyphs_it.count() as u64, Ordering::Relaxed);
            return;
        };
        let mut font = skia_safe::Font::from_typeface(type_face, font_size.get());
        font.set_subpixel(true);
        // The typeface itself is cached (keyed on blob + variation settings, not synthesis), so
        // faux styling has to be applied to this per-draw-call `Font` instead: skewing or
        // emboldening the cached typeface would leak into every other run drawn with it.
        if synthesis.embolden() {
            font.set_embolden(true);
        }
        if let Some(skew_degrees) = synthesis.skew() {
            // Skia skews text left/right relative to the y-axis; a negative skew leans glyphs
            // to the right, matching the forward lean of real italic/oblique faces.
            font.set_skew_x(-skew_degrees.to_radians().tan());
        }

        let (mut glyph_ids, mut glyph_positions) = GLYPH_SCRATCH.with_borrow_mut(std::mem::take);
        glyph_ids.clear();
        glyph_positions.clear();
        let mut notdef = 0u64;
        for g in glyphs_it {
            let id = g.id as skia_safe::GlyphId;
            if id == 0 {
                notdef += 1;
            }
            glyph_ids.push(id);
            glyph_positions.push(skia_safe::Point::new(g.x, g.y + y_offset.get()));
        }
        // featherplay patch: count the `.notdef` boxes.
        if notdef > 0 {
            NOTDEF_GLYPHS.fetch_add(notdef, Ordering::Relaxed);
        }

        self.canvas.draw_glyphs_at(
            &glyph_ids,
            skia_safe::canvas::GlyphPositions::Points(&glyph_positions),
            skia_safe::Point::default(),
            &font,
            &brush,
        );
        GLYPH_SCRATCH.with_borrow_mut(|scratch| *scratch = (glyph_ids, glyph_positions));
    }

    fn fill_rectangle(
        &mut self,
        physical_rect: sharedparley::PhysicalRect,
        paint: Self::PlatformBrush,
        radius: sharedparley::PhysicalLength,
        border: Option<sharedparley::RectangleBorder<Self::PlatformBrush>>,
    ) {
        let rect = skia_safe::Rect::from_xywh(
            physical_rect.min_x(),
            physical_rect.min_y(),
            physical_rect.width(),
            physical_rect.height(),
        );

        if radius.get() <= 0.0 && border.is_none() {
            self.canvas.draw_rect(rect, &paint);
            return;
        }

        let rrect = skia_safe::RRect::new_rect_xy(rect, radius.get(), radius.get());
        self.canvas.draw_rrect(rrect, &paint);

        if let Some(sharedparley::RectangleBorder { brush: mut stroke_paint, width }) = border
            && width.get() > 0.0
        {
            stroke_paint.set_style(skia_safe::PaintStyle::Stroke);
            stroke_paint.set_stroke_width(width.get());
            stroke_paint.set_anti_alias(true);
            self.canvas.draw_rrect(rrect, &stroke_paint);
        }
    }
}

pub fn from_skia_rect(rect: &skia_safe::Rect) -> PhysicalRect {
    let top_left = euclid::Point2D::new(rect.left, rect.top);
    let bottom_right = euclid::Point2D::new(rect.right, rect.bottom);
    euclid::Box2D::new(top_left, bottom_right).to_rect()
}

pub fn to_skia_rect(rect: &PhysicalRect) -> skia_safe::Rect {
    skia_safe::Rect::from_xywh(rect.origin.x, rect.origin.y, rect.size.width, rect.size.height)
}

pub fn to_skia_rrect(rect: &PhysicalRect, radius: &PhysicalBorderRadius) -> skia_safe::RRect {
    if let Some(radius) = radius.as_uniform() {
        skia_safe::RRect::new_rect_xy(to_skia_rect(rect), radius, radius)
    } else {
        skia_safe::RRect::new_rect_radii(
            to_skia_rect(rect),
            &[
                skia_safe::Point::new(radius.top_left, radius.top_left),
                skia_safe::Point::new(radius.top_right, radius.top_right),
                skia_safe::Point::new(radius.bottom_right, radius.bottom_right),
                skia_safe::Point::new(radius.bottom_left, radius.bottom_left),
            ],
        )
    }
}

impl ItemRendererFeatures for SkiaItemRenderer<'_> {
    const SUPPORTS_TRANSFORMATIONS: bool = true;
    const SUPPORTS_BACKDROP_BLUR: bool = true;
}

pub fn to_skia_point(point: PhysicalPoint) -> skia_safe::Point {
    skia_safe::Point::new(point.x, point.y)
}

pub fn to_skia_size(size: &PhysicalSize) -> skia_safe::Size {
    skia_safe::Size::new(size.width, size.height)
}

/// featherplay patch (change 58): stack-allocated gradient stop buffers for up to 8 stops
/// (falling back to heap `Vec` only for > 8 stops). Colors are gamma-encoded sRGB, like the
/// `slint::Color` they come from.
const INLINE_STOPS: usize = 8;

enum SkiaStops {
    Inline { colors: [skia_safe::Color4f; INLINE_STOPS], pos: [f32; INLINE_STOPS], len: usize },
    Heap { colors: Vec<skia_safe::Color4f>, pos: Vec<f32> },
}

impl SkiaStops {
    fn from_slice(stops: &[i_slint_core::graphics::GradientStop]) -> Self {
        if stops.len() <= INLINE_STOPS {
            let mut colors = [skia_safe::Color4f::new(0., 0., 0., 0.); INLINE_STOPS];
            let mut pos = [0.0f32; INLINE_STOPS];
            for (i, s) in stops.iter().enumerate() {
                colors[i] = to_skia_color4f(&s.color);
                pos[i] = s.position;
            }
            Self::Inline { colors, pos, len: stops.len() }
        } else {
            let (colors, pos) =
                stops.iter().map(|s| (to_skia_color4f(&s.color), s.position)).unzip();
            Self::Heap { colors, pos }
        }
    }

    fn as_slices(&self) -> (&[skia_safe::Color4f], &[f32]) {
        match self {
            Self::Inline { colors, pos, len } => (&colors[..*len], &pos[..*len]),
            Self::Heap { colors, pos } => (colors, pos),
        }
    }
}

pub fn to_skia_color(col: &Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(col.alpha(), col.red(), col.green(), col.blue())
}

/// Gamma encoded sRGB as well, see [`to_skia_color`].
pub fn to_skia_color4f(col: &Color) -> skia_safe::Color4f {
    to_skia_color(col).into()
}
