// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use i_slint_core::graphics::{
    Image, ImageCacheKey, ImageInner, IntSize, OpaqueImage, OpaqueImageVTable, Rgba8Pixel,
    SharedImageBuffer, SharedPixelBuffer, cache as core_cache,
};
use i_slint_core::items::ImageFit;
use i_slint_core::lengths::{LogicalSize, ScaleFactor};

struct SkiaCachedImage {
    image: skia_safe::Image,
    cache_key: ImageCacheKey,
}

struct PixelBytes<Pixel>(SharedPixelBuffer<Pixel>);

impl<Pixel: Clone + bytemuck::Pod> AsRef<[u8]> for PixelBytes<Pixel> {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

/// Wraps the pixels in Skia data that shares the buffer instead of copying it.
fn shared_pixel_data<Pixel: Clone + bytemuck::Pod + Send + Sync>(
    pixels: &SharedPixelBuffer<Pixel>,
) -> skia_safe::Data {
    skia_safe::Data::new_with_owner(PixelBytes(pixels.clone()))
}

i_slint_core::OpaqueImageVTable_static! {
    static SKIA_CACHED_IMAGE_VT for SkiaCachedImage
}

impl OpaqueImage for SkiaCachedImage {
    fn size(&self) -> IntSize {
        IntSize::new(self.image.width() as u32, self.image.height() as u32)
    }

    fn cache_key(&self) -> ImageCacheKey {
        self.cache_key.clone()
    }
}

/// featherplay patch (change 40, VENDORED.md): a decoded cover a GPU window keeps once. On a
/// raster canvas it draws as `Image::from_rgba8` of its pixels does. The first time a GPU
/// canvas draws it, its texture is made (Skia's upload of the same pixels, in the same frame),
/// and its pixels go: the texture is its one copy. A raster canvas drawing it after that reads
/// it back and keeps both. When the GPU's context goes (`leave_gpu`) the texture is read back
/// into pixels first; when that fails (a lost device), it's empty (`is_lost_cover`).
struct Cover {
    size: IntSize,
    pixels: std::cell::RefCell<Option<SharedPixelBuffer<Rgba8Pixel>>>,
    /// The pixels stay with the texture (a raster canvas draws it too).
    keep: std::cell::Cell<bool>,
    #[cfg(any(feature = "opengl", skia_backend_wgpu))]
    texture: std::cell::RefCell<Option<skia_safe::Image>>,
}

i_slint_core::OpaqueImageVTable_static! {
    static COVER_VT for Cover
}

impl OpaqueImage for Cover {
    fn size(&self) -> IntSize {
        self.size
    }

    fn cache_key(&self) -> ImageCacheKey {
        ImageCacheKey::Invalid
    }
}

#[cfg(any(feature = "opengl", skia_backend_wgpu))]
thread_local! {
    /// featherplay patch (change 40): the covers with a texture, and the context their textures
    /// are in (to read them back with).
    static ON_GPU: std::cell::RefCell<(Option<skia_safe::gpu::DirectContext>, Vec<vtable::VWeak<OpaqueImageVTable, Cover>>)> =
        const { std::cell::RefCell::new((None, Vec::new())) };
}

thread_local! {
    /// featherplay patch (change 40): `keep_covers_once`.
    static ONCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// featherplay patch (change 40): a cover's texture couldn't be read back (`covers_lost`).
    static LOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// featherplay patch (change 40): whether `cover_image` makes covers a GPU window keeps once
/// (the app says so while its window draws on the GPU). Off, it's `Image::from_rgba8`.
pub fn keep_covers_once(on: bool) {
    ONCE.set(on);
}

/// featherplay patch (change 40): a decoded cover, for the app's cover cache: one a GPU window
/// keeps once while `keep_covers_once` is on, else `Image::from_rgba8(pixels)`.
pub fn cover_image(pixels: SharedPixelBuffer<Rgba8Pixel>) -> Image {
    if !ONCE.get() {
        return Image::from_rgba8(pixels);
    }
    let size = pixels.size();
    let cover = vtable::VRc::new(Cover {
        size,
        pixels: std::cell::RefCell::new(Some(pixels)),
        keep: std::cell::Cell::new(false),
        #[cfg(any(feature = "opengl", skia_backend_wgpu))]
        texture: std::cell::RefCell::new(None),
    });
    Image::from(ImageInner::BackendStorage(vtable::VRc::into_dyn(cover)))
}

fn as_cover(image: &Image) -> Option<vtable::VRc<OpaqueImageVTable, Cover>> {
    match <&ImageInner>::from(image) {
        ImageInner::BackendStorage(x) => vtable::VRc::downcast::<Cover>(x),
        _ => None,
    }
}

/// featherplay patch (change 40): `image`'s pixels, as `Image::to_rgba8` gives them; a cover
/// only the GPU holds is read back (and left as it is).
pub fn image_pixels(image: &Image) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let Some(cover) = as_cover(image) else { return image.to_rgba8() };
    if let Some(pixels) = cover.pixels.borrow().clone() {
        return Some(pixels);
    }
    cover.read_back()
}

/// featherplay patch (change 40): whether `image` is a cover whose texture was lost before it
/// could be read back: it draws nothing.
pub fn is_lost_cover(image: &Image) -> bool {
    as_cover(image).is_some_and(|c| c.pixels.borrow().is_none() && !c.has_texture())
}

/// featherplay patch (GPU, change 46): whether `image` is a cover a GPU canvas has drawn (it has
/// its texture): one the window has shown, which a restore after the 30 s release should show
/// in its first frame.
pub fn is_cover_on_gpu(image: &Image) -> bool {
    as_cover(image).is_some_and(|c| c.has_texture())
}

/// featherplay patch (change 40): whether a cover was lost (`is_lost_cover`) since this was
/// last asked.
pub fn covers_lost() -> bool {
    LOST.take()
}

/// featherplay patch (change 40): the bytes of decoded covers only the GPU holds now, which a
/// raster copy would hold too.
pub fn covers_on_gpu_bytes() -> usize {
    #[cfg(any(feature = "opengl", skia_backend_wgpu))]
    return ON_GPU.with_borrow(|(_, held)| {
        held.iter()
            .filter_map(|w| w.upgrade())
            .filter(|c| c.pixels.borrow().is_none() && c.has_texture())
            .map(|c| c.size.width as usize * c.size.height as usize * 4)
            .sum()
    });
    #[cfg(not(any(feature = "opengl", skia_backend_wgpu)))]
    0
}

/// featherplay patch (change 40): the GPU context goes (its surface does): every cover's
/// texture is read back into pixels and let go of, so none holds the context.
pub(crate) fn leave_gpu() {
    #[cfg(any(feature = "opengl", skia_backend_wgpu))]
    {
        let held = ON_GPU.with_borrow_mut(|(_, held)| std::mem::take(held));
        for cover in held.iter().filter_map(|w| w.upgrade()) {
            if cover.pixels.borrow().is_none() {
                let back = cover.read_back();
                if back.is_none() {
                    LOST.set(true);
                }
                *cover.pixels.borrow_mut() = back;
            }
            cover.texture.borrow_mut().take();
        }
        ON_GPU.with_borrow_mut(|(context, _)| context.take());
    }
}

/// featherplay patch (GPU, change 67): moves the covers' textures out of the heaps `compact`
/// (the frame after a compaction) can then give back. With everything else let go of, `compact`
/// frees Skia's resources and only the covers are left; each is copied on the GPU to a new
/// texture, the old ones go, and `compact` again gives back every heap left empty. D3D12MA puts
/// the copies in the fullest heap with room, so they gather in the heaps that stay. The texture
/// is a cover's only copy of its pixels: reading it back would keep a 32 MB read-back heap.
/// Returns how many were moved.
#[cfg(skia_backend_wgpu)]
pub(crate) fn move_covers(
    context: &mut skia_safe::gpu::DirectContext,
    compact: impl Fn(&mut skia_safe::gpu::DirectContext),
) -> usize {
    compact(context);
    let held: Vec<_> =
        ON_GPU.with_borrow(|(_, held)| held.iter().filter_map(|w| w.upgrade()).collect());
    let mut moved = 0;
    for cover in held {
        let Some(old) = cover.texture.borrow().clone() else { continue };
        // Covers are opaque: drawn premultiplied, the same pixels.
        let info = old.image_info().with_alpha_type(skia_safe::AlphaType::Premul);
        let Some(mut surface) = skia_safe::gpu::surfaces::render_target(
            context,
            skia_safe::gpu::Budgeted::Yes,
            &info,
            None,
            skia_safe::gpu::SurfaceOrigin::TopLeft,
            None,
            false,
            None,
        ) else {
            continue;
        };
        let mut paint = skia_safe::Paint::default();
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        surface.canvas().draw_image(&old, (0, 0), Some(&paint));
        *cover.texture.borrow_mut() = Some(surface.image_snapshot());
        moved += 1;
    }
    if moved > 0 {
        compact(context);
    }
    moved
}

impl Cover {
    fn has_texture(&self) -> bool {
        #[cfg(any(feature = "opengl", skia_backend_wgpu))]
        return self.texture.borrow().is_some();
        #[cfg(not(any(feature = "opengl", skia_backend_wgpu)))]
        false
    }

    /// The pixels of the texture, read back with its context; `None` without one.
    fn read_back(&self) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
        #[cfg(any(feature = "opengl", skia_backend_wgpu))]
        {
            let texture = self.texture.borrow().clone()?;
            let mut context = ON_GPU.with_borrow(|(context, _)| context.clone())?;
            let mut pixels =
                SharedPixelBuffer::<Rgba8Pixel>::new(self.size.width, self.size.height);
            let info = crate::image_info(
                skia_safe::ISize::new(self.size.width as i32, self.size.height as i32),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Unpremul,
            );
            let stride = self.size.width as usize * 4;
            return texture
                .read_pixels_with_context(
                    &mut context,
                    &info,
                    pixels.make_mut_bytes(),
                    stride,
                    (0, 0),
                    skia_safe::image::CachingHint::Disallow,
                )
                .then_some(pixels);
        }
        #[cfg(not(any(feature = "opengl", skia_backend_wgpu)))]
        None
    }

    /// The image `canvas` draws: the texture on a GPU canvas (made now if need be, when the
    /// pixels go), else a raster image over the pixels.
    fn skia_image(
        this: &vtable::VRc<OpaqueImageVTable, Cover>,
        canvas: &skia_safe::Canvas,
    ) -> Option<skia_safe::Image> {
        // Without a GPU backend every canvas is a raster one.
        #[cfg(not(any(feature = "opengl", skia_backend_wgpu)))]
        let _ = canvas;
        #[cfg(any(feature = "opengl", skia_backend_wgpu))]
        if let Some(mut context) = canvas.direct_context() {
            let mut recording = canvas.recording_context();
            let recorder =
                recording.as_mut().map(|c| c.as_recorder() as &mut dyn skia_safe::Recorder);
            if let Some(texture) = this.texture.borrow().as_ref()
                && texture.is_valid(recorder)
            {
                return Some(texture.clone());
            }
            let pixels = this.pixels.borrow().clone().or_else(|| this.read_back())?;
            let raster = image_buffer_to_skia_image(&SharedImageBuffer::RGBA8(pixels.clone()))?;
            let Some(texture) = skia_safe::gpu::images::texture_from_image(
                &mut context,
                &raster,
                skia_safe::gpu::Mipmapped::No,
                skia_safe::gpu::Budgeted::Yes,
            ) else {
                return Some(raster);
            };
            let had = this.texture.borrow_mut().replace(texture.clone()).is_some();
            ON_GPU.with_borrow_mut(|(kept, held)| {
                *kept = Some(context);
                if !had {
                    held.retain(|w| w.upgrade().is_some());
                    held.push(vtable::VRc::downgrade(this));
                }
            });
            // The raster image's bytes stay alive until Skia has uploaded them.
            *this.pixels.borrow_mut() = this.keep.get().then_some(pixels);
            return Some(texture);
        }
        let kept = this.pixels.borrow().clone();
        let pixels = match kept {
            Some(pixels) => pixels,
            // A recording (the scene drawn once as the window is let go of) keeps the texture.
            #[cfg(any(feature = "opengl", skia_backend_wgpu))]
            None if canvas.peek_pixels().is_none() => return this.texture.borrow().clone(),
            None => {
                let back = this.read_back()?;
                this.keep.set(true);
                *this.pixels.borrow_mut() = Some(back.clone());
                back
            }
        };
        image_buffer_to_skia_image(&SharedImageBuffer::RGBA8(pixels))
    }
}

thread_local! {
    /// featherplay patch (change 24, VENDORED.md): `field_rows`' bank, and an image of each row.
    static FIELD: std::cell::RefCell<Option<Field>> = const { std::cell::RefCell::new(None) };
    /// featherplay patch: scratch buffers for `draw_field`'s GPU atlas draw, reused across frames.
    static FIELD_ATLAS_SCRATCH: std::cell::RefCell<(Vec<skia_safe::RSXform>, Vec<skia_safe::Rect>)> =
        Default::default();
}

/// featherplay patch (change 24): the bank of rows a page is drawn from, how, and a Skia image
/// over each row's bytes (each holds a clone of the bank: no copy), built lazily on first
/// raster draw so GPU frames don't allocate per-row images `draw_atlas` never uses.
struct Field {
    rows: Option<Vec<skia_safe::Image>>,
    /// featherplay patch (change 32): the whole bank as one image (its bytes shared too), for a
    /// GPU canvas: the page's rows are one atlas draw from it (`draw_field`).
    whole: Option<skia_safe::Image>,
    bank: SharedPixelBuffer<Rgba8Pixel>,
    block: u32,
    pad: u32,
    /// The page's size it was made for, physical pixels.
    width: u32,
    height: u32,
}

impl Field {
    fn rows(&mut self) -> &[skia_safe::Image] {
        self.rows.get_or_insert_with(|| {
            let stride = self.bank.width() as usize * 4;
            let info = crate::image_info(
                skia_safe::ISize::new(self.bank.width() as i32, 1),
                skia_safe::ColorType::BGRA8888,
                skia_safe::AlphaType::Opaque,
            );
            (0..self.bank.height() as usize)
                .filter_map(|y| {
                    let data = skia_safe::Data::new_with_owner(FieldRow {
                        bank: self.bank.clone(),
                        from: y * stride,
                        to: (y + 1) * stride,
                    });
                    skia_safe::images::raster_from_data(&info, data, stride)
                })
                .collect()
        })
    }
}

/// featherplay patch (change 24): one row of the bank, as Skia data that shares the bank.
struct FieldRow {
    bank: SharedPixelBuffer<Rgba8Pixel>,
    from: usize,
    to: usize,
}

impl AsRef<[u8]> for FieldRow {
    fn as_ref(&self) -> &[u8] {
        &self.bank.as_bytes()[self.from..self.to]
    }
}

/// featherplay patch (change 24, VENDORED.md): the app's one pixel buffer that's a bank of rows
/// (`None`: none), opaque, in BGRA (the order the window surfaces draw in): one row for every
/// `block` rows of a page `width` × `height` and `pad` pixels wider than it. An image of it
/// (`Image::from_rgba8`) is drawn at its element's size a row at a time: the page's row `y` is
/// the bank's row `y / block` from column `y * 7 % pad` on, each a 1:1 copy, so it costs about
/// what a copy of a whole picture does in a fraction of the memory. At another size (a window
/// being sized, until the app makes the next) the rows are stretched to it. Name it before the
/// image is set, and let it go (`None`) with the image: a clone of the buffer is kept until
/// then, so its address can't be another buffer's. Per thread, the renderer's.
pub fn field_rows(bank: Option<(SharedPixelBuffer<Rgba8Pixel>, u32, u32, u32, u32)>) {
    let field = bank.and_then(|(bank, block, pad, width, height)| {
        let stride = bank.width() as usize * 4;
        if block == 0 || pad == 0 || stride == 0 || width == 0 || height == 0 {
            return None;
        }
        let whole = skia_safe::images::raster_from_data(
            &crate::image_info(
                skia_safe::ISize::new(bank.width() as i32, bank.height() as i32),
                skia_safe::ColorType::BGRA8888,
                skia_safe::AlphaType::Opaque,
            ),
            skia_safe::Data::new_with_owner(FieldRow {
                bank: bank.clone(),
                from: 0,
                to: bank.height() as usize * stride,
            }),
            stride,
        );
        Some(Field { rows: None, whole, bank, block, pad, width, height })
    });
    FIELD.with(|f| *f.borrow_mut() = field);
}

/// featherplay patch (change 56): frees the reusable GPU atlas scratch vectors when graphics
/// caches are cleared while the window is hidden.
pub(crate) fn clear_field_scratch() {
    FIELD_ATLAS_SCRATCH.with_borrow_mut(|(xform, tex)| {
        *xform = Vec::new();
        *tex = Vec::new();
    });
}

/// featherplay patch (change 24): whether `image` is `field_rows`' bank.
pub(crate) fn is_field(image: &Image) -> bool {
    let ImageInner::EmbeddedImage { buffer: SharedImageBuffer::RGBA8(p), .. } =
        <&ImageInner>::from(image)
    else {
        return false;
    };
    FIELD.with(|f| {
        f.borrow()
            .as_ref()
            .is_some_and(|f| std::ptr::eq(f.bank.as_bytes().as_ptr(), p.as_bytes().as_ptr()))
    })
}

/// featherplay patch (change 24): the page `width` × `height` (physical pixels, at the canvas'
/// origin) drawn from `field_rows`' bank, only the rows the clip shows; stretched if the bank
/// was made for another size. featherplay patch (change 25): with a `tone` that isn't clear,
/// the tone's colour at its alpha over it, in the same pass: the rows' part filled with the
/// opaque colour, then each row blended onto it at the rest of the alpha (Skia's sprite
/// blitter, at about a copy's cost).
pub(crate) fn draw_field(
    canvas: &skia_safe::Canvas,
    width: f32,
    height: f32,
    tone: i_slint_core::Color,
) {
    FIELD.with(|f| {
        let mut f = f.borrow_mut();
        let Some(f) = f.as_mut() else { return };
        let page = skia_safe::Rect::from_wh(width, height);
        let (fw, fh) = (f.width as f32, f.height as f32);
        let across = (width - fw).abs() >= 1.0;
        let down = if (height - fh).abs() >= 1.0 { fh / height } else { 1.0 };
        let mut paint = skia_safe::Paint::default();
        canvas.save();
        canvas.clip_rect(page, None, None);
        if let Some(shown) = canvas.local_clip_bounds() {
            if tone.alpha() > 0 {
                let mut fill = skia_safe::Paint::default();
                fill.set_color(skia_safe::Color::from_rgb(tone.red(), tone.green(), tone.blue()));
                canvas.draw_rect(shown, &fill);
                paint.set_alpha(255 - tone.alpha());
            }
            let ys = shown.top.max(0.0) as u32..shown.bottom.min(height).ceil() as u32;
            // featherplay patch (change 32 & 59): on the GPU every row drawn was a draw of its own
            // (a texture each, ~2,000 a 4K page: ~6 ms of the processor's time a frame). There the
            // rows are sprites of one image of the bank, one atlas draw, the same texels 1:1
            // (nearest); when stretched horizontally during live resize (`across`), scale the
            // canvas horizontally so resize stays at 1 GPU draw call and 0 row-texture uploads.
            #[cfg(any(feature = "opengl", skia_backend_wgpu))]
            let is_gpu = canvas.recording_context().is_some();
            #[cfg(not(any(feature = "opengl", skia_backend_wgpu)))]
            let is_gpu = false;
            if is_gpu && let Some(whole) = &f.whole {
                let last = (whole.height() as usize).saturating_sub(1);
                let tex_max_w = if across { fw } else { width.ceil() };
                FIELD_ATLAS_SCRATCH.with_borrow_mut(|(xform, tex)| {
                    xform.clear();
                    tex.clear();
                    xform.reserve(ys.len());
                    tex.reserve(ys.len());
                    for y in ys {
                        let at = ((y as f32 + 0.5) * down) as u32;
                        let row = ((at / f.block) as usize).min(last);
                        let from = (at * 7 % f.pad) as f32;
                        xform.push(skia_safe::RSXform::new(1.0, 0.0, (0.0, y as f32)));
                        tex.push(skia_safe::Rect::from_xywh(
                            from,
                            row as f32,
                            (whole.width() as f32 - from).min(tex_max_w),
                            1.0,
                        ));
                    }
                    if !xform.is_empty() {
                        if across {
                            canvas.save();
                            canvas.scale((width / fw, 1.0));
                        }
                        canvas.draw_atlas(
                            whole,
                            xform,
                            tex,
                            None,
                            skia_safe::BlendMode::SrcOver,
                            skia_safe::FilterMode::Nearest,
                            None,
                            &paint,
                        );
                        if across {
                            canvas.restore();
                        }
                    }
                });
                canvas.restore();
                return;
            }
            let block = f.block;
            let pad = f.pad;
            let rows = f.rows();
            let last = rows.len().saturating_sub(1);
            for y in ys {
                let at = ((y as f32 + 0.5) * down) as u32;
                let Some(row) = rows.get((at / block) as usize).or(rows.get(last)) else {
                    continue;
                };
                let from = (at * 7 % pad) as f32;
                if across {
                    canvas.draw_image_rect_with_sampling_options(
                        row,
                        Some((
                            &skia_safe::Rect::from_xywh(from, 0.0, fw, 1.0),
                            skia_safe::canvas::SrcRectConstraint::Fast,
                        )),
                        skia_safe::Rect::from_xywh(0.0, y as f32, width, 1.0),
                        skia_safe::FilterMode::Nearest,
                        &paint,
                    );
                } else {
                    canvas.draw_image(row, (-from, y as f32), Some(&paint));
                }
            }
        }
        canvas.restore();
    });
}

/// `transform_scale` is how much the canvas transform magnifies the image,
/// see [`i_slint_core::graphics::transformed_scalable_render_size`].
pub(crate) fn as_skia_image(
    image: Image,
    target_size_fn: &dyn Fn() -> LogicalSize,
    image_fit: ImageFit,
    scale_factor: ScaleFactor,
    transform_scale: f32,
    canvas: &skia_safe::Canvas,
    surface: Option<&dyn crate::Surface>,
) -> Option<skia_safe::Image> {
    let image_inner: &ImageInner = (&image).into();
    match image_inner {
        ImageInner::None => None,
        ImageInner::EmbeddedImage { buffer, cache_key } => {
            if let Some(ImageInner::BackendStorage(cached)) =
                core_cache::lookup_cached_image(cache_key)
                && let Some(img) = skia_cached_image(&cached)
            {
                return Some(img);
            }
            let result = image_buffer_to_skia_image(buffer);
            if let Some(img) = result.as_ref() {
                core_cache::replace_cached_image(
                    cache_key.clone(),
                    ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(
                        SkiaCachedImage { image: img.clone(), cache_key: cache_key.clone() },
                    ))),
                )
            }
            result
        }
        // featherplay patch (change 18): i-slint-core is built without `svg`, so there's no
        // `ImageInner::Svg` to draw.
        #[cfg(any())]
        ImageInner::Svg(svg) => {
            // Query target_width/height here again to ensure that changes will invalidate the item rendering cache.
            let target_size = i_slint_core::graphics::transformed_scalable_render_size(
                svg.size(),
                image_fit,
                target_size_fn(),
                scale_factor,
                Default::default(),
                transform_scale,
            )?;
            let SharedImageBuffer::RGBA8Premultiplied(pixels) =
                svg.render(Some(target_size)).ok()?
            else {
                unreachable!()
            };

            let image_info = crate::image_info(
                skia_safe::ISize::new(pixels.width() as i32, pixels.height() as i32),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Premul,
            );

            skia_safe::images::raster_from_data(
                &image_info,
                shared_pixel_data(&pixels),
                pixels.width() as usize * 4,
            )
        }
        // featherplay patch (change 40): a cover a GPU window keeps once.
        ImageInner::BackendStorage(x) => match vtable::VRc::downcast::<Cover>(x) {
            Some(cover) => Cover::skia_image(&cover, canvas),
            None => skia_cached_image(x),
        },
        ImageInner::BorrowedOpenGLTexture(texture) => {
            surface.and_then(|surface| surface.import_opengl_texture(canvas, texture))
        }
        ImageInner::NineSlice(n) => as_skia_image(
            n.image(),
            target_size_fn,
            ImageFit::Preserve,
            scale_factor,
            transform_scale,
            canvas,
            surface,
        ),
        ImageInner::AnimatedImage(animated) => as_skia_image(
            animated.first_frame(),
            target_size_fn,
            image_fit,
            scale_factor,
            transform_scale,
            canvas,
            surface,
        ),
        #[cfg(any(feature = "unstable-wgpu-29", feature = "unstable-wgpu-30"))]
        ImageInner::WGPUTexture(any_wgpu_texture) => {
            surface.and_then(|surface| surface.import_wgpu_texture(canvas, any_wgpu_texture))
        }
        _ => image_inner
            .render_to_buffer(None)
            .and_then(|buffer| image_buffer_to_skia_image(&buffer)),
    }
}

fn skia_cached_image(storage: &vtable::VRc<OpaqueImageVTable>) -> Option<skia_safe::Image> {
    vtable::VRc::borrow(storage).downcast::<SkiaCachedImage>().map(|x| x.image.clone())
}

fn image_buffer_to_skia_image(buffer: &SharedImageBuffer) -> Option<skia_safe::Image> {
    // Report fully opaque images as such to Skia. This allows Skia to skip
    // reading destination pixels back when blending, which is particularly
    // important for the software renderer when it renders directly into
    // write-combined (uncached) frame buffer memory, where CPU reads are an
    // order of magnitude slower than writes. The scan happens once per image;
    // the resulting skia_safe::Image is cached.
    fn opaque_or(rgba_bytes: &[u8], alpha_type: skia_safe::AlphaType) -> skia_safe::AlphaType {
        if rgba_bytes.as_chunks::<4>().0.iter().all(|px| px[3] == 255) {
            skia_safe::AlphaType::Opaque
        } else {
            alpha_type
        }
    }

    let (data, bpl, size, color_type, alpha_type) = match buffer {
        SharedImageBuffer::RGB8(pixels) => {
            // RGB888 with one byte per component is not supported by Skia right now. Convert once to RGBA8 :-(
            let mut rgba = Vec::with_capacity(pixels.as_bytes().len() / 3 * 4);
            rgba.extend(
                pixels.as_bytes().as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]),
            );
            (
                skia_safe::Data::new_with_owner(rgba),
                pixels.width() as usize * 4,
                pixels.size(),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Opaque,
            )
        }
        SharedImageBuffer::RGBA8(pixels) => (
            shared_pixel_data(pixels),
            pixels.width() as usize * 4,
            pixels.size(),
            skia_safe::ColorType::RGBA8888,
            opaque_or(pixels.as_bytes(), skia_safe::AlphaType::Unpremul),
        ),
        SharedImageBuffer::RGBA8Premultiplied(pixels) => (
            shared_pixel_data(pixels),
            pixels.width() as usize * 4,
            pixels.size(),
            skia_safe::ColorType::RGBA8888,
            opaque_or(pixels.as_bytes(), skia_safe::AlphaType::Premul),
        ),
        #[cfg(feature = "image-pixel-format-rgb565")]
        SharedImageBuffer::RGB565(pixels) => (
            shared_pixel_data(pixels),
            pixels.width() as usize * 2,
            pixels.size(),
            skia_safe::ColorType::RGB565,
            skia_safe::AlphaType::Opaque,
        ),
        #[cfg(feature = "image-pixel-format-gray8")]
        SharedImageBuffer::Gray8(pixels) => (
            shared_pixel_data(pixels),
            pixels.width() as usize,
            pixels.size(),
            skia_safe::ColorType::Gray8,
            skia_safe::AlphaType::Opaque,
        ),
        _ => return None,
    };
    let image_info = crate::image_info(
        skia_safe::ISize::new(size.width as i32, size.height as i32),
        color_type,
        alpha_type,
    );
    skia_safe::images::raster_from_data(&image_info, data, bpl)
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_core::graphics::{Rgb8Pixel, load_image_from_embedded_data};
    use i_slint_core::slice::Slice;

    static RED_PNG: &[u8] = include_bytes!("../../../tests/screenshots/cases/image/tiny-1x1.png");

    fn to_skia(image: Image) -> skia_safe::Image {
        let mut surface = skia_safe::surfaces::raster_n32_premul((1, 1)).unwrap();
        as_skia_image(
            image,
            &|| LogicalSize::new(1., 1.),
            ImageFit::Fill,
            ScaleFactor::new(1.),
            1.,
            surface.canvas(),
            None,
        )
        .unwrap()
    }

    #[test]
    fn keyed_images_share_skia_image() {
        let load =
            || load_image_from_embedded_data(Slice::from_slice(RED_PNG), Slice::from_slice(b"png"));
        let (first, second) = (load(), load());
        let first = to_skia(first);
        let second = to_skia(second);
        assert_eq!(first.unique_id(), second.unique_id());
        let pixels = first.peek_pixels().unwrap();
        assert_eq!(pixels.color_type(), skia_safe::ColorType::RGBA8888);
        assert_eq!(pixels.bytes().unwrap(), &[255, 0, 0, 255]);
    }

    #[test]
    fn images_without_cache_key_keep_their_pixels() {
        let rgb = |pixel: &[u8]| {
            Image::from_rgb8(SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(pixel, 1, 1))
        };
        let red = to_skia(rgb(&[255, 0, 0]));
        let blue = to_skia(rgb(&[0, 0, 255]));
        assert_eq!(red.peek_pixels().unwrap().bytes().unwrap(), &[255, 0, 0, 255]);
        assert_eq!(blue.peek_pixels().unwrap().bytes().unwrap(), &[0, 0, 255, 255]);
    }
}
