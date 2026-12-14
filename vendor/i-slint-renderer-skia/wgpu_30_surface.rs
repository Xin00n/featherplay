// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

#[cfg(feature = "unstable-wgpu-30")]
use i_slint_core::api::GraphicsAPI;
use i_slint_core::api::{PhysicalSize as PhysicalWindowSize, Window};
use i_slint_core::graphics::RequestedGraphicsAPI;
use i_slint_core::partial_renderer::DirtyRegion;
use i_slint_core::platform::PlatformError;
use i_slint_core::renderer::DrawOutcome;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use wgpu_30 as wgpu;

use crate::SkiaSharedContext;

#[cfg(target_family = "windows")]
mod dx12;
#[cfg(target_vendor = "apple")]
mod metal;
#[cfg(skia_wgpu_vulkan)]
mod vulkan;
// featherplay patch (GPU, change 38): the first window's Skia context, warmed on the thread.
mod warm;
pub(crate) use warm::{millis as warm_millis, set_warm_visual_effects};

/// featherplay patch (GPU, change 64): whether the next [`crate::prepare_gpu`] draws its
/// warm-up (change 38) before the window takes the context; on by default. Turn it off for a
/// start whose shaders an earlier warm-up has put in the app's disk cache of compiled shaders:
/// the window's first frame then makes the pipelines it needs from there, which costs less
/// than drawing every kind first while the window waits.
pub fn set_warm_up(on: bool) {
    warm::set_warm_up(on);
}

/// See [`crate::attachment_color_space`].
pub(crate) fn attachment_color_space(texture: &wgpu::Texture) -> skia_safe::ColorSpace {
    crate::attachment_color_space(crate::TextureEncoding::from_format_is_srgb(
        texture.format().is_srgb(),
    ))
}

/// See [`crate::sampled_texture_color_space`].
#[cfg_attr(not(feature = "unstable-wgpu-30"), allow(dead_code))]
pub(crate) fn sampled_texture_color_space(texture: &wgpu::Texture) -> skia_safe::ColorSpace {
    crate::sampled_texture_color_space(crate::TextureEncoding::from_format_is_srgb(
        texture.format().is_srgb(),
    ))
}

/// Skia rendering surface backed by WGPU. Supports both on-screen rendering (with a
/// window surface) and offscreen rendering into caller-provided textures.
pub struct WGPUSurface {
    pub(crate) gr_context: Rc<RefCell<skia_safe::gpu::DirectContext>>,
    wgpu: Rc<SharedWgpuState>,
    surface_config: RefCell<Option<wgpu::SurfaceConfiguration>>,
    surface: Option<wgpu::Surface<'static>>,
    textures_to_transition_for_sampling: RefCell<Vec<wgpu::Texture>>,
    pub(crate) backend: Backend,
    alpha_modes: Vec<wgpu::CompositeAlphaMode>,
    /// featherplay patch (GPU, change 39): frames are drawn into `kept` and copied out (the
    /// swapchain takes copies), so a frame draws only what changed since the one before.
    keeps: bool,
    /// featherplay patch (GPU, change 39): the window-sized frame of our own; `None` until the
    /// first frame, and after `release_buffer`, during a live resize, and (change 45) once the
    /// window has drawn nothing for [`KEEP_IDLE`].
    kept: Rc<RefCell<Option<KeptFrame>>>,
    /// featherplay patch (GPU, change 45): lets go of `kept` once no frame drew into it for
    /// [`KEEP_IDLE`] (`idle_soon`), and when one last did, on Slint's clock.
    idle: Rc<i_slint_core::timers::Timer>,
    drawn: Rc<Cell<i_slint_core::animations::Instant>>,
    /// featherplay patch (GPU, change 39): how many frames in a row changed most of the window
    /// by themselves (`frame_damage`); from [`WHOLE_RUN`] on, frames go straight to the image.
    whole_frames: Cell<u8>,
    /// featherplay patch (GPU, change 41 & 59): when the frames (or the `Dx12Swapchain` idle
    /// compaction timer) last let go of the textures Skia kept for reuse and hasn't used for a
    /// while (`clean_up`).
    cleaned: Rc<Cell<Option<std::time::Instant>>>,
    /// featherplay patch (GPU, change 59): last presented `Dx12Swapchain` window byte size,
    /// shared with the single-shot idle scratch/heap compaction timer.
    #[cfg(target_family = "windows")]
    dx12_window_bytes: Rc<Cell<u64>>,
    /// featherplay patch (GPU, change 39): the texture a surface with no window draws into as
    /// a window does into its swapchain image ([`WGPUSurface::new_screen`]).
    screen: RefCell<Option<OffscreenScreen>>,
    /// featherplay patch (GPU): direct DXGI `FLIP_SEQUENTIAL` swapchain on Windows (buffer age 2,
    /// no `KeptFrame`). `None` on non-Windows, offscreen screens, or `FEATHERPLAY_GPU_KEPT_FRAME`.
    #[cfg(target_family = "windows")]
    dx12_swapchain: RefCell<Option<dx12::Dx12Swapchain>>,
    /// True when backed by `dx12_swapchain` (cached as a plain bool so `name` and
    /// `presentation_may_use_transparency` never borrow `dx12_swapchain`).
    #[cfg(target_family = "windows")]
    is_dx12_swapchain: bool,
    /// True when this surface uses 2-buffer `FLIP_SEQUENTIAL` partial rendering (`age = 2`,
    /// no `KeptFrame`), either via `dx12_swapchain` or offscreen [`OffscreenScreen::FlipSeq`].
    flip_seq: bool,
    /// featherplay patch (GPU, change 57): whether a `KeptFrame` frame has been presented at the
    /// current size/lifecycle, and whether the in-flight `KeptFrame` callback may skip an empty
    /// dirty region.
    kept_presented: Cell<bool>,
    kept_valid_front: Cell<bool>,
}

/// featherplay patch (GPU): offscreen screen backing for [`WGPUSurface::new_screen`].
enum OffscreenScreen {
    /// Single texture paired with `KeptFrame` (`keeps: true`).
    Kept(wgpu::Texture),
    /// Two alternating textures matching DXGI `FLIP_SEQUENTIAL` (`age = 0, 0, 2, 2, ...`,
    /// no `KeptFrame`).
    FlipSeq(FlipSeqScreen),
}

struct FlipSeqScreen {
    buffers: [wgpu::Texture; 2],
    next_idx: usize,
    last_presented: usize,
    frame_id: u64,
    drawn_at: [Option<u64>; 2],
    scale: f32,
}

impl FlipSeqScreen {
    fn new(surface: &WGPUSurface, size: PhysicalWindowSize) -> Self {
        Self {
            buffers: [
                surface.frame_texture("featherplay screen 0", size, None),
                surface.frame_texture("featherplay screen 1", size, None),
            ],
            next_idx: 0,
            last_presented: 0,
            frame_id: 0,
            drawn_at: [None, None],
            scale: 0.0,
        }
    }

    fn size(&self) -> wgpu::Extent3d {
        self.buffers[0].size()
    }

    fn invalidate_age(&mut self) {
        self.drawn_at = [None, None];
    }

    fn has_valid_front(&self) -> bool {
        self.drawn_at.iter().any(Option::is_some)
    }
}

/// Override for `FLIP_SEQUENTIAL` mode in tests: `0` = env default, `1` = force on, `2` = force off.
static FLIP_SEQUENTIAL_OVERRIDE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Whether Windows surfaces (and offscreen GPU screens) should use `FLIP_SEQUENTIAL` + age-2
/// partial rendering instead of `KeptFrame`. Enabled by default on Windows unless
/// `FEATHERPLAY_GPU_KEPT_FRAME` is set.
fn flip_sequential_enabled() -> bool {
    match FLIP_SEQUENTIAL_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => cfg!(target_family = "windows") && std::env::var_os("FEATHERPLAY_GPU_KEPT_FRAME").is_none(),
    }
}

/// featherplay patch (GPU): test hook to select `FLIP_SEQUENTIAL` (`Some(true)`), `KeptFrame`
/// (`Some(false)`), or the environment default (`None`) without mutating process env vars.
#[doc(hidden)]
pub fn set_flip_sequential(mode: Option<bool>) {
    let val = match mode {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    FLIP_SEQUENTIAL_OVERRIDE.store(val, std::sync::atomic::Ordering::Relaxed);
}

/// featherplay patch (GPU): the `back_buffer_age` passed to the most recent GPU frame, for tests.
#[doc(hidden)]
pub static GPU_LAST_BUFFER_AGE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(target_family = "windows")]
fn win32_hwnd(
    window_handle: &dyn raw_window_handle::HasWindowHandle,
) -> Option<windows::Win32::Foundation::HWND> {
    match window_handle.window_handle().ok()?.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(handle) => {
            Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut core::ffi::c_void))
        }
        _ => None,
    }
}

/// featherplay patch (GPU): headless test entry point verifying [`dx12::Dx12Swapchain`] creation,
/// age-2 frame sequence, `D3D12_RESOURCE_STATE_PRESENT` transition, and `ResizeBuffers`.
#[cfg(target_family = "windows")]
#[doc(hidden)]
pub fn verify_dx12_swapchain_headless() -> Result<(), String> {
    let wgpu = make_prepared()?;
    if wgpu.adapter.get_info().backend != wgpu::Backend::Dx12 {
        return Err(format!("expected DX12 backend, got {:?}", wgpu.adapter.get_info().backend));
    }
    let backend = Backend::new(&wgpu.adapter, &wgpu.device).map_err(|e| e.to_string())?;
    let mut gr_context = backend
        .make_context(&wgpu.adapter, &wgpu.device, &wgpu.queue)
        .ok_or_else(|| "Failed to create Skia DirectContext".to_string())?;
    dx12::verify_swapchain_headless(&wgpu.adapter, &wgpu.queue, &mut gr_context)
}

/// featherplay patch (GPU, change 53): headless test entry point verifying [`dx12::Dx12Swapchain`]
/// detaches DirectComposition cleanly when dropped while its `HWND` stays alive, and can be
/// recreated on the same `HWND`.
#[cfg(target_family = "windows")]
#[doc(hidden)]
pub fn verify_dx12_swapchain_drop_on_live_hwnd() -> Result<(), String> {
    let wgpu = make_prepared()?;
    if wgpu.adapter.get_info().backend != wgpu::Backend::Dx12 {
        return Err(format!("expected DX12 backend, got {:?}", wgpu.adapter.get_info().backend));
    }
    let backend = Backend::new(&wgpu.adapter, &wgpu.device).map_err(|e| e.to_string())?;
    let mut gr_context = backend
        .make_context(&wgpu.adapter, &wgpu.device, &wgpu.queue)
        .ok_or_else(|| "Failed to create Skia DirectContext".to_string())?;
    let res = dx12::verify_swapchain_drop_on_live_hwnd(&wgpu.adapter, &wgpu.queue, &mut gr_context);
    gr_context.release_resources_and_abandon();
    let _ = wgpu.device.poll(wgpu::PollType::wait_indefinitely());
    res
}

/// featherplay patch (change 63): test entry point. A window shown on a desktop of its own,
/// which is never shown (as the measuring scripts run the app; a locked session likewise), has
/// its presents reported occluded. Its frames must still end as drawn (`DrawOutcome::Success`, or winit asks for the
/// frame again at every refresh), keep their buffer ages (partial frames, not whole ones), and a
/// frame with nothing new must present nothing. Returns whether the presents were occluded.
#[cfg(target_family = "windows")]
#[doc(hidden)]
pub fn verify_dx12_occluded_frames(window: &Window) -> Result<bool, String> {
    use i_slint_core::lengths::{LogicalPoint, LogicalRect, LogicalSize};
    use std::sync::atomic::Ordering::Relaxed;

    let wgpu = Rc::new(make_prepared()?);
    if wgpu.adapter.get_info().backend != wgpu::Backend::Dx12 {
        return Err(format!("expected DX12 backend, got {:?}", wgpu.adapter.get_info().backend));
    }
    let size = PhysicalWindowSize::new(64, 64);
    // Declared before the surface, so dropped after it: DirectComposition detaches from a
    // live window, and the thread leaves the desktop once its window is gone.
    let desktop = dx12::OwnDesktop::enter();
    let hwnd = dx12::HiddenHwnd::new(64, 64)?;
    if desktop.is_some() {
        hwnd.show();
    }
    let surface =
        WGPUSurface::init_with_dx12_swapchain(wgpu, hwnd.0, size).map_err(|e| e.to_string())?;
    let spot = DirtyRegion::from(LogicalRect::new(
        LogicalPoint::new(4.0, 4.0),
        LogicalSize::new(8.0, 8.0),
    ));
    let frames =
        [None, Some(spot.clone()), Some(spot.clone()), Some(spot), Some(DirtyRegion::default())];
    let (presents, occluded) = (GPU_PRESENTS.load(Relaxed), GPU_OCCLUDED_PRESENTS.load(Relaxed));
    let ages = RefCell::new(Vec::new());
    let no_pre_present = RefCell::new(None);
    for (i, region) in frames.iter().enumerate() {
        let outcome = crate::Surface::render(
            &surface,
            window,
            size,
            &|canvas, _, age| {
                ages.borrow_mut().push(age);
                canvas.clear(skia_safe::Color::from_argb(255, (i as u8) * 40, 128, 200));
                Ok(region.clone())
            },
            &no_pre_present,
        )
        .map_err(|e| e.to_string())?;
        if outcome != DrawOutcome::Success {
            return Err(format!("frame {i} ended {outcome:?}, not Success"));
        }
    }
    let ages = ages.into_inner();
    if ages != [0, 0, 2, 2, 2] {
        return Err(format!("expected buffer ages [0, 0, 2, 2, 2], got {ages:?}"));
    }
    let presented = GPU_PRESENTS.load(Relaxed) - presents;
    if presented != 4 {
        return Err(format!("expected 4 presents (the empty frame skipped), got {presented}"));
    }
    Ok(GPU_OCCLUDED_PRESENTS.load(Relaxed) > occluded)
}

impl Drop for WGPUSurface {
    fn drop(&mut self) {
        // featherplay patch (GPU, change 53): deterministic GPU resource teardown so all
        // swapchain, DirectComposition, Skia Ganesh, and wgpu D3D12 allocations are released
        // before `SharedWgpuState` drops (e.g. at the 30 s hidden-window unload).
        self.kept.take();
        self.screen.take();
        self.idle.stop();
        if let Ok(mut gr_context) = self.gr_context.try_borrow_mut() {
            gr_context.free_gpu_resources();
            let _ = gr_context.flush_submit_and_sync_cpu();
        }
        let _ = self.wgpu.device.poll(wgpu::PollType::wait_indefinitely());
        #[cfg(target_family = "windows")]
        {
            *self.dx12_swapchain.get_mut() = None;
        }
        self.surface = None;
        if let Ok(mut gr_context) = self.gr_context.try_borrow_mut() {
            gr_context.release_resources_and_abandon();
        }
        let _ = self.wgpu.device.poll(wgpu::PollType::wait_indefinitely());
    }
}

/// featherplay patch (GPU, change 39): the frame [`WGPUSurface`] draws into and copies to the
/// swapchain image. The swapchain's images can't be drawn partially (flip-discard: what they
/// held is gone); this one holds the last frame (buffer age 1), so Skia draws only the damage.
struct KeptFrame {
    texture: wgpu::Texture,
    /// It holds the last frame, drawn at `scale`.
    fresh: bool,
    scale: f32,
}

/// featherplay patch (GPU, change 39): a frame that changed at least this share of the window
/// by itself counts as whole (a full-window animation). A wheel scroll moves the page (at most
/// the window less the sidebar and the bars, 65-85 %) and stays on the kept frame: its draw is
/// the page alone, where a whole frame draws the sidebar and the bars too.
const WHOLE_SHARE: f32 = 0.9;
/// featherplay patch (GPU, change 39): after this many whole frames in a row, the next frames
/// are drawn straight into the swapchain image, as before change 39, which saves copying the
/// kept frame (a window's worth of reads and writes on the GPU); the first frame after them
/// repaints the kept frame whole. Two, so a page change's one whole frame costs no second one.
const WHOLE_RUN: u8 = 2;

/// featherplay patch (GPU, change 41 & 57): a texture Skia keeps for reuse (a layer's or an opacity
/// group's target, one of a size the window no longer has) goes once it's been unused this
/// long, in ms. Tuned to 8 s (down from 15 s) so spare textures after resizes/page switches
/// release sooner while keeping active animations warm.
static UNUSED_FOR_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(8_000);
/// featherplay patch (GPU, change 57): cap Skia Ganesh's GPU resource cache at 96 MB (instead of
/// Skia's 256 MB default), leaving ~2x headroom over a 4K Home's active textures and layers.
const GPU_RESOURCE_CACHE_LIMIT: usize = 96 * 1024 * 1024;
/// featherplay patch (GPU, change 41): how often a frame looks for them, at most.
const CLEAN_UP_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// featherplay patch (GPU, change 45): how long a window that draws nothing keeps its kept
/// frame. The first frame after draws the window whole, into a new one, as every GPU frame did
/// before change 39; one at rest (paused, nothing moving) doesn't hold a window's texture.
const KEEP_IDLE: std::time::Duration = std::time::Duration::from_secs(2);

/// featherplay patch (GPU, change 45): the kept frames let go of for being idle.
#[doc(hidden)]
pub static GPU_KEPT_IDLE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 45): `kept` goes once [`KEEP_IDLE`] passes with no frame
/// drawn into it (`drawn`), or the wait goes on; freed at once: Skia and wgpu let go of a
/// texture a frame used only at a later submission, and an idle window submits nothing.
fn idle_soon(
    timer: &Rc<i_slint_core::timers::Timer>,
    wait: std::time::Duration,
    drawn: Rc<Cell<i_slint_core::animations::Instant>>,
    kept: std::rc::Weak<RefCell<Option<KeptFrame>>>,
    gr_context: std::rc::Weak<RefCell<skia_safe::gpu::DirectContext>>,
    wgpu: std::rc::Weak<SharedWgpuState>,
) {
    let weak_timer = Rc::downgrade(timer);
    timer.start(i_slint_core::timers::TimerMode::SingleShot, wait, move || {
        let (Some(timer), Some(held)) = (weak_timer.upgrade(), kept.upgrade()) else {
            return;
        };
        let idle = i_slint_core::animations::current_tick().duration_since(drawn.get());
        if idle < KEEP_IDLE {
            let (drawn, kept, gr_context, wgpu) =
                (drawn.clone(), kept.clone(), gr_context.clone(), wgpu.clone());
            idle_soon(&timer, KEEP_IDLE - idle, drawn, kept, gr_context, wgpu);
            return;
        }
        if held.borrow_mut().take().is_none() {
            return;
        }
        if let Some(gr_context) = gr_context.upgrade()
            && let Ok(mut gr_context) = gr_context.try_borrow_mut()
        {
            let _ = gr_context.flush_submit_and_sync_cpu();
        }
        if let Some(wgpu) = wgpu.upgrade() {
            let _ = wgpu.device.poll(wgpu::PollType::wait_indefinitely());
        }
        GPU_KEPT_IDLE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
}

/// featherplay patch (GPU, change 59): single-shot idle scratch/heap compaction timer for
/// `Dx12Swapchain` (where `KeptFrame` is unused). Runs `clean_up_context` + non-blocking
/// `device.poll(Poll)` once the window has presented no frames for `UNUSED_FOR_MS + 500` ms,
/// releasing spare resize/page-switch scratch textures and compacting D3D12 heaps even when the
/// app goes completely quiet. Stops immediately on `release_buffer()` or `WGPUSurface::drop()`.
#[cfg(target_family = "windows")]
fn dx12_idle_cleanup_soon(
    timer: &Rc<i_slint_core::timers::Timer>,
    wait: std::time::Duration,
    drawn: Rc<Cell<i_slint_core::animations::Instant>>,
    window_bytes: Rc<Cell<u64>>,
    cleaned: std::rc::Weak<Cell<Option<std::time::Instant>>>,
    gr_context: std::rc::Weak<RefCell<skia_safe::gpu::DirectContext>>,
    wgpu: std::rc::Weak<SharedWgpuState>,
) {
    let weak_timer = Rc::downgrade(timer);
    timer.start(i_slint_core::timers::TimerMode::SingleShot, wait, move || {
        let (Some(timer), Some(cleaned), Some(gr_context), Some(wgpu)) =
            (weak_timer.upgrade(), cleaned.upgrade(), gr_context.upgrade(), wgpu.upgrade())
        else {
            return;
        };
        let target = std::time::Duration::from_millis(
            UNUSED_FOR_MS.load(std::sync::atomic::Ordering::Relaxed).saturating_add(500),
        );
        let idle = i_slint_core::animations::current_tick().duration_since(drawn.get());
        if idle < target {
            dx12_idle_cleanup_soon(
                &timer,
                target - idle,
                drawn.clone(),
                window_bytes.clone(),
                Rc::downgrade(&cleaned),
                Rc::downgrade(&gr_context),
                Rc::downgrade(&wgpu),
            );
            return;
        }
        if let Ok(mut gr_context) = gr_context.try_borrow_mut() {
            clean_up_context(&cleaned, &mut gr_context, window_bytes.get());
        }
        let _ = wgpu.device.poll(wgpu::PollType::Poll);
    });
}

/// featherplay patch (GPU, change 41 & 59): shared implementation of [`WGPUSurface::clean_up`]
/// for both per-frame cleanup and the `Dx12Swapchain` idle compaction timer.
fn clean_up_context(
    cleaned: &Cell<Option<std::time::Instant>>,
    gr_context: &mut skia_safe::gpu::DirectContext,
    window_bytes: u64,
) {
    use std::sync::atomic::Ordering::Relaxed;
    let unused = std::time::Duration::from_millis(UNUSED_FOR_MS.load(Relaxed));
    let now = std::time::Instant::now();
    if cleaned.get().is_some_and(|at| now.duration_since(at) < CLEAN_UP_EVERY.min(unused)) {
        return;
    }
    cleaned.set(Some(now));
    let before = gr_context.resource_cache_usage().resource_bytes;
    gr_context.perform_deferred_cleanup(
        unused,
        skia_safe::gpu::PurgeResourceOptions::ScratchResourcesOnly,
    );
    let freed = before.saturating_sub(gr_context.resource_cache_usage().resource_bytes);
    GPU_SCRATCH_FREED.fetch_add(freed as u64, Relaxed);
    // featherplay patch (GPU, change 44): the textures let go of leave Skia's heaps with
    // holes the D3D12 driver keeps committed, pinned by what still lives there (covers,
    // the glyph atlas): after a run of resizes, 130 MB more than Skia counts, until the
    // device goes. Once a window's worth went, everything Skia holds unused goes too, and
    // its heaps with it; the next frames make again what they need (glyphs, uploads).
    // Skia lets go of what the frames still in flight used once it sees them done, at a
    // submission: synced here, as nothing may be drawn for a while.
    if freed as u64 >= window_bytes {
        gr_context.free_gpu_resources();
        let _ = gr_context.flush_submit_and_sync_cpu();
        GPU_COMPACTIONS.fetch_add(1, Relaxed);
    }
}

/// featherplay patch (GPU, change 44): how many times Skia's GPU memory was compacted after a
/// clean-up let go of a window's worth of spare textures (`clean_up`).
#[doc(hidden)]
pub static GPU_COMPACTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 41): the bytes of the textures the GPU surfaces' frames have
/// let go of so far (`clean_up`).
pub static GPU_SCRATCH_FREED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 41): how long Skia's spare textures stay unused before the
/// frames let go of them (15 s); for featherplay's tests.
#[doc(hidden)]
pub fn keep_spare_textures_for(unused: std::time::Duration) {
    UNUSED_FOR_MS.store(unused.as_millis() as u64, std::sync::atomic::Ordering::Relaxed);
}

/// featherplay patch (GPU, change 39): the physical pixels the GPU surfaces' frames have drawn
/// so far (a kept frame's damage, a straight frame's window), as
/// `software_surface::PRESENTED_PIXELS` counts the software surfaces' presents.
pub static GPU_DRAWN_PIXELS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 57): the GPU frames actually flushed, submitted, and presented
/// (empty-dirty-region skipped frames do not increment this).
pub static GPU_PRESENTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (change 63): of [`GPU_PRESENTS`], those DXGI reported occluded (the window
/// on a desktop not shown, or a locked session).
#[doc(hidden)]
pub static GPU_OCCLUDED_PRESENTS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 39): the user is sizing the window by its frame (change 15).
fn live_resize() -> bool {
    #[cfg(skia_backend_software)]
    return crate::software_surface::LIVE_RESIZE.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(skia_backend_software))]
    false
}

/// The alpha mode to composite the surface with: a translucent one when the window is
/// transparent, and `Opaque` when it isn't. Metal (CAMetalLayer) only offers `PostMultiplied`,
/// so it has to be a fallback. `None` when the surface advertises nothing suitable.
fn composite_alpha_mode(
    transparent: bool,
    advertised: &[wgpu::CompositeAlphaMode],
) -> Option<wgpu::CompositeAlphaMode> {
    use wgpu::CompositeAlphaMode::{Opaque, PostMultiplied, PreMultiplied};
    let wanted: &[wgpu::CompositeAlphaMode] =
        if transparent { &[PreMultiplied, PostMultiplied] } else { &[Opaque] };
    wanted.iter().copied().find(|mode| advertised.contains(mode))
}

impl WGPUSurface {
    pub fn new_with_surface(
        surface_target: impl Into<i_slint_core::graphics::wgpu_30::SurfaceTarget>,
        size: PhysicalWindowSize,
        requested_graphics_api: Option<RequestedGraphicsAPI>,
    ) -> Result<Self, PlatformError> {
        let (instance, adapter, device, queue, surface) =
            i_slint_core::graphics::wgpu_30::init_instance_adapter_device_queue_surface(
                surface_target,
                requested_graphics_api,
                i_slint_core::graphics::wgpu_30::default_backends_to_avoid(),
            )?;
        Self::init_with_parts(
            Rc::new(SharedWgpuState { instance, adapter, device, queue }),
            surface,
            size,
            false,
        )
    }

    fn init_with_parts(
        wgpu: Rc<SharedWgpuState>,
        surface: wgpu::Surface<'static>,
        size: PhysicalWindowSize,
        transparent: bool,
    ) -> Result<Self, PlatformError> {
        let SharedWgpuState { adapter, device, queue, .. } = &*wgpu;
        #[cfg(target_vendor = "apple")]
        metal::set_layer_contents_gravity(&surface);

        // On iOS a window has no size until UIKit attaches it to a scene,
        // and wgpu rejects a zero-sized configure.
        // Start at 1x1; `resize_event` applies the real size.
        let mut surface_config = surface
            .get_default_config(adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| PlatformError::from("WGPU surface is not compatible with adapter"))?;

        let swapchain_capabilities = surface.get_capabilities(adapter);
        let swapchain_format = swapchain_capabilities
            .formats
            .iter()
            .find(|f| {
                matches!(f, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm)
            })
            .copied()
            .unwrap_or_else(|| swapchain_capabilities.formats[0]);
        surface_config.format = swapchain_format;
        // With only `RENDER_ATTACHMENT`, wgpu makes the CAMetalLayer `framebufferOnly`,
        // which breaks Skia reading back the backdrop for backdrop-blur.
        surface_config.usage |= swapchain_capabilities.usages & wgpu::TextureUsages::COPY_SRC;
        // featherplay patch (GPU, change 39): the kept frame is copied into the image.
        let keeps = swapchain_capabilities.usages.contains(wgpu::TextureUsages::COPY_DST);
        if keeps {
            surface_config.usage |= wgpu::TextureUsages::COPY_DST;
        }
        if let Some(mode) = composite_alpha_mode(transparent, &swapchain_capabilities.alpha_modes) {
            surface_config.alpha_mode = mode;
        }

        // Prefer FIFO modes over the Mailbox that `get_default_config` picks on some backends
        // (it takes the first advertised mode, and DX12 lists Mailbox first), for frame pacing
        // and better energy efficiency. `AutoVsync` falls back to FifoRelaxed and then Fifo, so
        // it is supported everywhere.
        surface_config.present_mode = wgpu::PresentMode::AutoVsync;
        // featherplay patch (GPU): one frame queued, not two. On D3D12 wgpu makes one buffer
        // more than the latency (3 buffers at `get_default_config`'s 2), each a window-sized
        // BGRA image, and a frame reaches the screen a refresh sooner.
        surface_config.desired_maximum_frame_latency = 1;

        let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(device, &surface_config);
        if let Some(e) = spin_on::spin_on(error_scope.pop()) {
            return Err(PlatformError::from(format!("Error configuring WGPU surface: {e}")));
        }

        let backend = Backend::new(adapter, device)?;

        let gr_context = warm::take(device)
            .or_else(|| backend.make_context(adapter, device, queue))
            .ok_or_else(|| PlatformError::from("Failed to create Skia context from WGPU"))?;

        Ok(Self {
            gr_context: Rc::new(gr_context.into()),
            wgpu,
            surface_config: Some(surface_config).into(),
            surface: Some(surface),
            textures_to_transition_for_sampling: RefCell::new(Vec::new()),
            backend,
            alpha_modes: swapchain_capabilities.alpha_modes,
            keeps,
            kept: Default::default(),
            idle: Default::default(),
            drawn: Default::default(),
            whole_frames: Cell::new(0),
            cleaned: Rc::new(Cell::new(None)),
            #[cfg(target_family = "windows")]
            dx12_window_bytes: Rc::new(Cell::new(0)),
            screen: RefCell::new(None),
            #[cfg(target_family = "windows")]
            dx12_swapchain: RefCell::new(None),
            #[cfg(target_family = "windows")]
            is_dx12_swapchain: false,
            flip_seq: false,
            kept_presented: Cell::new(false),
            kept_valid_front: Cell::new(false),
        })
    }

    #[cfg(target_family = "windows")]
    fn init_with_dx12_swapchain(
        wgpu: Rc<SharedWgpuState>,
        hwnd: windows::Win32::Foundation::HWND,
        size: PhysicalWindowSize,
    ) -> Result<Self, PlatformError> {
        let SharedWgpuState { adapter, device, queue, .. } = &*wgpu;
        let swapchain =
            dx12::Dx12Swapchain::new(adapter, queue, hwnd, size.width, size.height)
                .map_err(PlatformError::from)?;
        let backend = Backend::new(adapter, device)?;
        let gr_context = warm::take(device)
            .or_else(|| backend.make_context(adapter, device, queue))
            .ok_or_else(|| PlatformError::from("Failed to create Skia context from WGPU"))?;

        Ok(Self {
            gr_context: Rc::new(gr_context.into()),
            wgpu,
            surface_config: None.into(),
            surface: None,
            textures_to_transition_for_sampling: RefCell::new(Vec::new()),
            backend,
            alpha_modes: vec![],
            keeps: false,
            kept: Default::default(),
            idle: Default::default(),
            drawn: Default::default(),
            whole_frames: Cell::new(0),
            cleaned: Rc::new(Cell::new(None)),
            dx12_window_bytes: Rc::new(Cell::new(0)),
            screen: RefCell::new(None),
            dx12_swapchain: RefCell::new(Some(swapchain)),
            is_dx12_swapchain: true,
            flip_seq: true,
            kept_presented: Cell::new(false),
            kept_valid_front: Cell::new(false),
        })
    }

    pub(crate) fn new_offscreen(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        backend: Backend,
        gr_context: skia_safe::gpu::DirectContext,
    ) -> Self {
        Self {
            gr_context: Rc::new(RefCell::new(gr_context)),
            wgpu: Rc::new(SharedWgpuState { instance, adapter, device, queue }),
            surface_config: None.into(),
            surface: None,
            textures_to_transition_for_sampling: RefCell::new(Vec::new()),
            backend,
            alpha_modes: vec![],
            keeps: false,
            kept: Default::default(),
            idle: Default::default(),
            drawn: Default::default(),
            whole_frames: Cell::new(0),
            cleaned: Rc::new(Cell::new(None)),
            #[cfg(target_family = "windows")]
            dx12_window_bytes: Rc::new(Cell::new(0)),
            screen: RefCell::new(None),
            #[cfg(target_family = "windows")]
            dx12_swapchain: RefCell::new(None),
            #[cfg(target_family = "windows")]
            is_dx12_swapchain: false,
            flip_seq: false,
            kept_presented: Cell::new(false),
            kept_valid_front: Cell::new(false),
        }
    }

    /// featherplay patch (GPU, change 39): a surface with no window that draws its frames as a
    /// window's surface does — either 2-buffer `FLIP_SEQUENTIAL` (`age = 2`, no `KeptFrame`)
    /// or kept-frame mode when `FEATHERPLAY_GPU_KEPT_FRAME` is set — on a device made as the
    /// window's is (or the one the shared context's windows use). [`crate::SkiaRenderer::read_screen`]
    /// reads it back. For featherplay's offscreen checks of the GPU's frames.
    #[doc(hidden)]
    pub fn new_screen(
        shared_context: &SkiaSharedContext,
        size: PhysicalWindowSize,
    ) -> Result<Self, PlatformError> {
        let shared = shared_context.0.wgpu_30_state.borrow().upgrade();
        let wgpu = match shared {
            Some(wgpu) => wgpu,
            // featherplay patch (GPU, change 46): as a window's surface, the stack `prepare`
            // made (and its warmed context), else one made now.
            None => {
                let made = take_prepared().unwrap_or_else(make_prepared);
                let wgpu = Rc::new(made.map_err(PlatformError::from)?);
                *shared_context.0.wgpu_30_state.borrow_mut() = Rc::downgrade(&wgpu);
                wgpu
            }
        };
        let backend = Backend::new(&wgpu.adapter, &wgpu.device)?;
        let gr_context = warm::take(&wgpu.device)
            .or_else(|| backend.make_context(&wgpu.adapter, &wgpu.device, &wgpu.queue))
            .ok_or_else(|| PlatformError::from("Failed to create Skia context from WGPU"))?;
        let flip_seq = flip_sequential_enabled();
        let surface = Self {
            gr_context: Rc::new(RefCell::new(gr_context)),
            wgpu,
            surface_config: None.into(),
            surface: None,
            textures_to_transition_for_sampling: RefCell::new(Vec::new()),
            backend,
            alpha_modes: vec![],
            keeps: !flip_seq,
            kept: Default::default(),
            idle: Default::default(),
            drawn: Default::default(),
            whole_frames: Cell::new(0),
            cleaned: Rc::new(Cell::new(None)),
            #[cfg(target_family = "windows")]
            dx12_window_bytes: Rc::new(Cell::new(0)),
            screen: RefCell::new(None),
            #[cfg(target_family = "windows")]
            dx12_swapchain: RefCell::new(None),
            #[cfg(target_family = "windows")]
            is_dx12_swapchain: false,
            flip_seq,
            kept_presented: Cell::new(false),
            kept_valid_front: Cell::new(false),
        };
        let screen = if flip_seq {
            OffscreenScreen::FlipSeq(FlipSeqScreen::new(&surface, size))
        } else {
            OffscreenScreen::Kept(surface.frame_texture("featherplay screen", size, None))
        };
        surface.screen.replace(Some(screen));
        Ok(surface)
    }

    /// featherplay patch (GPU, change 39): a texture to draw frames into, `size` and of `like`'s
    /// format (BGRA without one), cleared through wgpu: wgpu then counts it as written (before
    /// a copy it would clear it otherwise, under what Skia drew behind its back) and leaves it
    /// a colour target, as [`Backend::make_surface`] wraps it.
    fn frame_texture(
        &self,
        label: &'static str,
        size: PhysicalWindowSize,
        like: Option<&wgpu::Texture>,
    ) -> wgpu::Texture {
        self.frame_texture_with_format(
            label,
            size,
            like.map_or(wgpu::TextureFormat::Bgra8Unorm, |t| t.format()),
        )
    }

    fn frame_texture_with_format(
        &self,
        label: &'static str,
        size: PhysicalWindowSize,
        format: wgpu::TextureFormat,
    ) -> wgpu::Texture {
        let texture = self.wgpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.width.max(1),
                height: size.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.clear(&texture);
        texture
    }

    /// Clears `texture` through wgpu, which then counts it as written (see `draw_frame`).
    fn clear(&self, texture: &wgpu::Texture) {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Slint frame init"),
            });
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Slint frame init"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.wgpu.queue.submit(Some(encoder.finish()));
    }

    /// featherplay patch (GPU, change 45): see [`idle_soon`].
    fn idle_soon(&self, wait: std::time::Duration) {
        idle_soon(
            &self.idle,
            wait,
            self.drawn.clone(),
            Rc::downgrade(&self.kept),
            Rc::downgrade(&self.gr_context),
            Rc::downgrade(&self.wgpu),
        );
    }

    /// featherplay patch (GPU, change 39): the kept frame to draw this frame into, for `target`,
    /// with its buffer age; `None` to draw `target` whole: a surface that can't keep one, a
    /// live resize (the size changes every frame; the kept frame goes until the drag ends), or
    /// a run of whole frames (the kept frame is then stale).
    fn kept_for(&self, target: &wgpu::Texture, scale: f32) -> Option<(wgpu::Texture, u8)> {
        self.kept_for_desc(target.size(), target.format(), scale)
    }

    fn kept_for_desc(
        &self,
        size: wgpu::Extent3d,
        format: wgpu::TextureFormat,
        scale: f32,
    ) -> Option<(wgpu::Texture, u8)> {
        let mut kept = self.kept.borrow_mut();
        if !self.keeps || live_resize() {
            *kept = None;
            return None;
        }
        if self.whole_frames.get() >= WHOLE_RUN {
            if let Some(kept) = kept.as_mut() {
                kept.fresh = false;
            }
            return None;
        }
        if kept.as_ref().is_some_and(|k| k.texture.size() != size || k.texture.format() != format) {
            *kept = None;
        }
        let kept = kept.get_or_insert_with(|| KeptFrame {
            texture: self.frame_texture_with_format(
                "featherplay kept frame",
                PhysicalWindowSize::new(size.width, size.height),
                format,
            ),
            fresh: false,
            scale,
        });
        let age = u8::from(kept.fresh && kept.scale == scale);
        // Fresh again only once this frame is drawn.
        kept.fresh = false;
        kept.scale = scale;
        Some((kept.texture.clone(), age))
    }

    /// Acquires the next swapchain texture from `surface`, reconfiguring on outdated/suboptimal/lost.
    fn acquire_surface_texture(
        &self,
        surface: &wgpu::Surface<'static>,
        surface_config: &wgpu::SurfaceConfiguration,
        invalidate_kept: bool,
    ) -> Result<Result<wgpu::SurfaceTexture, DrawOutcome>, PlatformError> {
        match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => Ok(Ok(t)),
            wgpu::CurrentSurfaceTexture::Occluded => Ok(Err(DrawOutcome::Occluded)),
            wgpu::CurrentSurfaceTexture::Timeout => Ok(Err(DrawOutcome::Timeout)),
            wgpu::CurrentSurfaceTexture::Validation => {
                Err("WGPU surface validation error in get_current_texture".into())
            }
            stale @ (wgpu::CurrentSurfaceTexture::Outdated
            | wgpu::CurrentSurfaceTexture::Suboptimal(_)
            | wgpu::CurrentSurfaceTexture::Lost) => {
                // `Suboptimal` carries a live `SurfaceTexture`; matched with `_` it is not bound,
                // so the value returned by `get_current_texture()` keeps it alive across the
                // `surface.configure()` below — which wgpu forbids ("`SurfaceOutput` must be
                // dropped before a new `Surface` is made"), panicking on the first frame on
                // Wayland. Drop it first. (`Outdated`/`Lost` carry nothing → no-op.)
                drop(stale);
                surface.configure(&self.wgpu.device, surface_config);
                // featherplay patch (GPU, change 39): after a lost or outdated surface the kept
                // frame is repainted whole, in case the device went with it.
                if invalidate_kept
                    && let Some(kept) = self.kept.borrow_mut().as_mut()
                {
                    kept.fresh = false;
                }
                self.kept_presented.set(false);
                match surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(t) => Ok(Ok(t)),
                    _ => Ok(Err(DrawOutcome::Occluded)),
                }
            }
        }
    }

    /// featherplay patch (GPU, change 39): draws a frame for `target`, the swapchain image
    /// (`swapchain`) or the screen: into the kept frame, only what changed, then copied into
    /// `target`; or, without one, straight into `target`, whole. Either way `target` gets a
    /// whole frame and, a swapchain image, is handed back ready to present.
    ///
    /// featherplay patch (GPU, change 57): returns `Ok(false)` when a valid front buffer is
    /// already displayed and this frame had an empty dirty region, skipping GPU flush/copy/present.
    fn draw_frame(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        target: &wgpu::Texture,
        swapchain: bool,
        scale: f32,
        callback: &dyn Fn(
            &skia_safe::Canvas,
            Option<&mut skia_safe::gpu::DirectContext>,
            u8,
        ) -> Result<Option<DirtyRegion>, PlatformError>,
    ) -> Result<bool, PlatformError> {
        let kept = self.kept_for(target, scale);
        let valid_front =
            kept.as_ref().is_some_and(|(_, age)| *age == 1) && self.kept_presented.get();
        let (drawn_into, age) = match &kept {
            Some((texture, age)) => (texture, *age),
            None => {
                // Skia renders through the raw backend queue, invisible to wgpu's usage
                // tracking, so `Queue::present` would treat the frame as never written
                // and clear it. Clear it through wgpu instead before Skia draws; the
                // in-order queue keeps Skia's later-committed work on top.
                self.clear(target);
                (target, 0)
            }
        };
        let straight = kept.is_none() && swapchain;
        let mut skia_surface = if straight {
            self.backend.make_swapchain_surface(gr_context, target)
        } else {
            self.backend.make_surface(gr_context, drawn_into)
        }
        .ok_or_else(|| PlatformError::from("Failed to create Skia surface from WGPU"))?;

        self.kept_valid_front.set(valid_front);
        let region_result = {
            let _active_surface = crate::ActiveSurfaceGuard::new(skia_surface.clone());
            callback(skia_surface.canvas(), Some(gr_context), age)
        };
        self.kept_valid_front.set(false);
        let region = region_result?;

        let size = target.size();
        let whole = u64::from(size.width) * u64::from(size.height);
        let empty = region.as_ref().is_some_and(|r| r.iter().all(|b| b.is_empty()));
        if valid_front && empty {
            if let Some(kept) = self.kept.borrow_mut().as_mut() {
                kept.fresh = true;
            }
            drop(skia_surface);
            self.clean_up(gr_context, whole * 4);
            return Ok(false);
        }

        GPU_LAST_BUFFER_AGE.store(age, std::sync::atomic::Ordering::Relaxed);

        if straight {
            self.backend.release_swapchain_surface(gr_context, &mut skia_surface)?;
        } else {
            self.backend.release_surface(gr_context, &mut skia_surface)?;
        }

        self.flush_and_submit(gr_context)?;

        // Skia drew via the raw queue behind wgpu's back, and `Queue::present` skips its own
        // transition when the tracker already says PRESENT, so nothing would order the
        // presentation after Skia's work: the clear submission above signals its semaphore
        // before Skia even starts. Referencing the frame texture in a submission of our own
        // makes present wait for it. With a kept frame, its copy into `target` is that
        // submission, and the kept frame goes back to a colour target, as Skia wraps it.
        let mut encoder =
            self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Skia present ordering encoder"),
            });
        if let Some((texture, _)) = &kept {
            encoder.copy_texture_to_texture(
                texture.as_image_copy(),
                target.as_image_copy(),
                target.size(),
            );
            encoder.transition_resources(
                std::iter::empty(),
                std::iter::once(wgpu::TextureTransition {
                    texture,
                    selector: None,
                    state: wgpu::TextureUses::COLOR_TARGET,
                }),
            );
        }
        if swapchain {
            encoder.transition_resources(
                std::iter::empty(),
                std::iter::once(wgpu::TextureTransition {
                    texture: target,
                    selector: None,
                    state: wgpu::TextureUses::PRESENT,
                }),
            );
        }
        self.wgpu.queue.submit(Some(encoder.finish()));

        if kept.is_some()
            && let Some(kept) = self.kept.borrow_mut().as_mut()
        {
            kept.fresh = true;
            self.drawn.set(i_slint_core::animations::current_tick());
            if !self.idle.running() {
                self.idle_soon(KEEP_IDLE);
            }
        }
        self.kept_presented.set(true);
        let drawn = region.map_or(whole, |region| {
            ((crate::covered_area(&region) * scale * scale) as u64).min(whole)
        });
        GPU_DRAWN_PIXELS.fetch_add(drawn, std::sync::atomic::Ordering::Relaxed);
        GPU_PRESENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.clean_up(gr_context, whole * 4);
        Ok(true)
    }

    /// featherplay patch (GPU, change 43): the bytes of the resources Skia's cache holds.
    pub(crate) fn gpu_cache_bytes(&self) -> usize {
        self.gr_context.borrow().resource_cache_usage().resource_bytes
    }

    /// featherplay patch (GPU, change 41 & 59): lets go of the scratch textures (Skia's spares,
    /// for reuse: none a cover or a cached layer still holds) unused for `UNUSED_FOR_MS`, at most
    /// once every [`CLEAN_UP_EVERY`].
    fn clean_up(&self, gr_context: &mut skia_safe::gpu::DirectContext, window_bytes: u64) {
        clean_up_context(&self.cleaned, gr_context, window_bytes);
    }

    /// featherplay patch (GPU, change 59): records the latest presented `Dx12Swapchain` frame and
    /// arms `self.idle` (unused by `KeptFrame` when `is_dx12_swapchain` is true) once if not
    /// already running, so idle scratch cleanup and D3D12 heap compaction fire after
    /// `UNUSED_FOR_MS + 500` ms of quiet with zero per-frame timer churn at 240 Hz.
    #[cfg(target_family = "windows")]
    fn schedule_dx12_idle_cleanup(&self, window_bytes: u64) {
        self.drawn.set(i_slint_core::animations::current_tick());
        self.dx12_window_bytes.set(window_bytes);
        if !self.idle.running() {
            let wait = std::time::Duration::from_millis(
                UNUSED_FOR_MS.load(std::sync::atomic::Ordering::Relaxed).saturating_add(500),
            );
            dx12_idle_cleanup_soon(
                &self.idle,
                wait,
                self.drawn.clone(),
                self.dx12_window_bytes.clone(),
                Rc::downgrade(&self.cleaned),
                Rc::downgrade(&self.gr_context),
                Rc::downgrade(&self.wgpu),
            );
        }
    }

    /// featherplay patch (GPU): draws a frame directly into the next backbuffer of an offscreen
    /// [`FlipSeqScreen`] (2 alternating textures, `age = 0, 0, 2, 2, ...`, no `KeptFrame`).
    fn draw_flip_seq_screen(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        scale: f32,
        callback: &dyn Fn(
            &skia_safe::Canvas,
            Option<&mut skia_safe::gpu::DirectContext>,
            u8,
        ) -> Result<Option<DirtyRegion>, PlatformError>,
    ) -> Result<(), PlatformError> {
        let (idx, age, has_valid_front, target) = {
            let mut screen = self.screen.borrow_mut();
            let Some(OffscreenScreen::FlipSeq(fs)) = screen.as_mut() else {
                return Err("draw_flip_seq_screen called without FlipSeqScreen".into());
            };
            if fs.scale != scale {
                fs.invalidate_age();
                fs.scale = scale;
            }
            let idx = fs.next_idx;
            let age =
                fs.drawn_at[idx].map_or(0, |prev| (fs.frame_id - prev).min(u8::MAX as u64) as u8);
            (idx, age, fs.has_valid_front(), fs.buffers[idx].clone())
        };

        let mut skia_surface = self
            .backend
            .make_surface(gr_context, &target)
            .ok_or_else(|| PlatformError::from("Failed to create Skia surface from WGPU"))?;

        let region = {
            let _active_surface = crate::ActiveSurfaceGuard::new(skia_surface.clone());
            match callback(skia_surface.canvas(), Some(gr_context), age) {
                Ok(region) => region,
                Err(err) => {
                    if let Some(OffscreenScreen::FlipSeq(fs)) = self.screen.borrow_mut().as_mut() {
                        fs.invalidate_age();
                    }
                    return Err(err);
                }
            }
        };

        let size = target.size();
        let whole = u64::from(size.width) * u64::from(size.height);
        let empty = region.as_ref().is_some_and(|r| r.iter().all(|b| b.is_empty()));
        if has_valid_front && empty {
            drop(skia_surface);
            self.clean_up(gr_context, whole * 4);
            return Ok(());
        }

        GPU_LAST_BUFFER_AGE.store(age, std::sync::atomic::Ordering::Relaxed);

        self.backend.release_surface(gr_context, &mut skia_surface)?;
        drop(skia_surface);
        self.flush_and_submit(gr_context)?;

        if let Some(OffscreenScreen::FlipSeq(fs)) = self.screen.borrow_mut().as_mut() {
            fs.drawn_at[idx] = Some(fs.frame_id);
            fs.frame_id += 1;
            fs.last_presented = idx;
            fs.next_idx = 1 - idx;
        }

        let drawn = region.map_or(whole, |region| {
            ((crate::covered_area(&region) * scale * scale) as u64).min(whole)
        });
        GPU_DRAWN_PIXELS.fetch_add(drawn, std::sync::atomic::Ordering::Relaxed);
        GPU_PRESENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.clean_up(gr_context, whole * 4);
        Ok(())
    }

    /// featherplay patch (GPU, change 39): what the screen of a surface made by
    /// [`Self::new_screen`] shows, as RGBA (premultiplied, as drawn); `None` for any other.
    pub(crate) fn read_screen(
        &self,
    ) -> Option<i_slint_core::graphics::SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>>
    {
        let screen = match self.screen.borrow().as_ref()? {
            OffscreenScreen::Kept(tex) => tex.clone(),
            OffscreenScreen::FlipSeq(fs) => fs.buffers[fs.last_presented].clone(),
        };
        let size = screen.size();
        let width = size.width as usize * 4;
        let row = (size.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("featherplay screen read"),
            size: u64::from(row) * u64::from(size.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder =
            self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("featherplay screen read"),
            });
        encoder.copy_texture_to_buffer(
            screen.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            size,
        );
        // Leave the texture in COLOR_TARGET state so Skia can wrap it directly on the next
        // FlipSeq frame without a state mismatch against COPY_SRC.
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture: &screen,
                selector: None,
                state: wgpu::TextureUses::COLOR_TARGET,
            }),
        );
        self.wgpu.queue.submit(Some(encoder.finish()));
        buffer.map_async(wgpu::MapMode::Read, .., |_| {});
        self.wgpu.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let bytes = buffer.get_mapped_range(..).ok()?;
        let mut out = i_slint_core::graphics::SharedPixelBuffer::new(size.width, size.height);
        for (to, from) in out.make_mut_bytes().chunks_exact_mut(width).zip(bytes.chunks(row as usize)) {
            for (to, from) in to.chunks_exact_mut(4).zip(from[..width].chunks_exact(4)) {
                to.copy_from_slice(&[from[2], from[1], from[0], from[3]]);
            }
        }
        Some(out)
    }

    /// Moves `texture` to a color target through wgpu, before Skia draws into it as one.
    /// The application may have left it in another layout, such as by sampling it.
    /// Going through wgpu keeps wgpu's record of the layout true, see `release_vulkan_surface`.
    pub(crate) fn transition_to_color_target(
        &self,
        texture: &wgpu::Texture,
    ) -> Result<(), PlatformError> {
        let needed = match self.backend {
            #[cfg(target_vendor = "apple")]
            Backend::Metal => wgpu::TextureUsages::RENDER_ATTACHMENT,
            #[cfg(target_family = "windows")]
            Backend::Dx12 => wgpu::TextureUsages::RENDER_ATTACHMENT,
            // Skia's Vulkan backend only wraps images it can copy from and into.
            #[cfg(skia_wgpu_vulkan)]
            Backend::Vulkan { .. } => {
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST
            }
        };
        let missing = needed - texture.usage();
        if !missing.is_empty() {
            return Err(format!("The texture to render into lacks {missing:?} usage").into());
        }
        let mut encoder =
            self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Skia render target transition encoder"),
            });
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture,
                selector: None,
                state: wgpu::TextureUses::COLOR_TARGET,
            }),
        );
        self.wgpu.queue.submit(Some(encoder.finish()));
        Ok(())
    }

    /// Transitions any imported wgpu textures to sampling state and flushes
    /// the Skia graphics context. Must be called after rendering to ensure
    /// Skia's GPU work is submitted.
    pub(crate) fn flush_and_submit(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
    ) -> Result<(), PlatformError> {
        let textures_to_transition = self.textures_to_transition_for_sampling.take();
        if !textures_to_transition.is_empty() {
            let mut encoder =
                self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Skia texture transition encoder"),
                });
            encoder.transition_resources(
                std::iter::empty(),
                textures_to_transition.iter().map(|texture| wgpu::TextureTransition {
                    texture,
                    selector: None,
                    state: wgpu::TextureUses::RESOURCE,
                }),
            );
            self.wgpu.queue.submit(Some(encoder.finish()));
        }

        if gr_context.submit(None) {
            Ok(())
        } else {
            Err("Skia renderer: submitting the rendering to the GPU failed".into())
        }
    }
}

/// The wgpu stack a surface renders with.
///
/// [`SkiaSharedContext`] caches the one the first window created, so that later windows it can
/// serve reuse it instead of creating their own.
/// That cache holds a weak reference and every surface a strong one, so the resources go away
/// with the last surface using them.
/// Were they to outlive the surfaces, they'd be destroyed whenever the last renderer happens to
/// be dropped, and tearing a wgpu device down from a thread-local destructor aborts the process
/// on macOS, where the Metal backend needs an autorelease pool that is gone by then.
/// A window that is still shown owns its surface, so that case remains.
pub(crate) struct SharedWgpuState {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// featherplay patch (GPU): the wgpu stack [`prepare`] is making on a thread of its own, for
/// the first window surface to take ([`WGPUSurface::new`]).
static PREPARED: std::sync::Mutex<
    Option<std::thread::JoinHandle<Result<SharedWgpuState, String>>>,
> = std::sync::Mutex::new(None);

/// featherplay patch (GPU): starts making the instance, adapter, device and queue a window
/// with no graphics API asked for would make (`init_instance_adapter_device_queue_surface`),
/// on a thread, so that the window's first surface finds them made. The adapter is picked
/// without the window's surface; the surface checks it can present to the window.
pub(crate) fn prepare() {
    let mut slot = PREPARED.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = std::thread::Builder::new()
            .name("featherplay-gpu".into())
            .spawn(warm::make_prepared_warm)
            .ok();
    }
}

/// featherplay patch (GPU): what [`prepare`] made, waited for; `None` without one.
fn take_prepared() -> Option<Result<SharedWgpuState, String>> {
    let handle = PREPARED.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    Some(handle.join().unwrap_or_else(|_| Err("preparing the GPU panicked".into())))
}

/// featherplay patch (GPU, change 56): drops any unused pre-warmed GPU device and Skia context
/// sitting in `PREPARED` / `WARMED` (e.g. if a background `prepare_gpu` was never consumed or a
/// surface is torn down while hidden), preventing a second D3D12 device from pinning ~160–240 MB.
pub(crate) fn discard_prepared() {
    warm::discard();
    if let Some(handle) = PREPARED.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = handle.join();
    }
    // Re-check in case the joining thread populated `WARMED` right before exiting.
    warm::discard();
}

/// featherplay patch (GPU): as `init_instance_adapter_device_queue_surface` does for no
/// requested graphics API, less the surface, with a smaller view heap, no optional features,
/// FXC as wgpu's shader compiler and no indirect-call validation.
/// `FEATHERPLAY_GPU_FAIL` set fails it as a machine with no adapter would, to test the
/// software fallback.
fn make_prepared() -> Result<SharedWgpuState, String> {
    use i_slint_core::graphics::wgpu_30 as slint_wgpu;
    if std::env::var_os("FEATHERPLAY_GPU_FAIL").is_some() {
        return Err("Failed to find an appropriate adapter: FEATHERPLAY_GPU_FAIL is set".into());
    }
    let backends = slint_wgpu::mask_backends(
        wgpu::Backends::from_env().unwrap_or_default(),
        slint_wgpu::default_backends_to_avoid(),
    );
    // Skia compiles its shaders with FXC itself, and wgpu needs no DXC for its own few, so
    // `Auto` would only load whatever `dxcompiler.dll` it finds on the PATH.
    let mut backend_options = slint_wgpu::default_backend_options();
    backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
    // Without VALIDATION_INDIRECT_CALL: with it the device compiles compute pipelines to check
    // indirect draws (17-20 ms of making it), and nothing here draws indirectly through wgpu.
    let flags =
        wgpu::InstanceFlags::from_build_config() - wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        flags: flags.with_env(),
        backend_options,
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: None,
    });
    let adapter = spin_on::spin_on(wgpu::util::initialize_adapter_from_env_or_default(
        &instance, None,
    ))
    .map_err(|e| format!("Failed to find an appropriate adapter: {e}"))?;
    // wgpu makes its shader-visible view heap this size: a million by default, which is half
    // of making the device (25 of 50 ms on D3D12) and 32 MB. Skia draws through D3D12 with
    // heaps of its own; wgpu only clears and transitions the frame, with no bind group.
    let mut required_limits = adapter.limits();
    required_limits.max_non_sampler_bindings = required_limits.max_non_sampler_bindings.min(65_536);
    let (device, queue) = spin_on::spin_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        // Skia needs no wgpu feature, and asking for all of them turned on
        // MAPPABLE_PRIMARY_BUFFERS (and wgpu's warning about it on a discrete card).
        required_features: wgpu::Features::empty(),
        required_limits,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        // featherplay patch (GPU, change 44): wgpu's own textures are the window's (the kept
        // frame, made again for each size), each in a block of its own, so one let go of is
        // given back at once; in a shared block up to 64 MB stayed reserved after resizes.
        memory_hints: wgpu::MemoryHints::Manual {
            suballocated_device_memory_block_size: (4 << 20)..(8 << 20),
        },
        trace: wgpu::Trace::default(),
    }))
    .map_err(|e| format!("Failed to create device: {e}"))?;
    Ok(SharedWgpuState { instance, adapter, device, queue })
}

/// Whether `device` offers everything `settings` asks of it.
///
/// The instance and adapter parts of the settings are covered by
/// [`adapter_matches_graphics_api_request`].
#[cfg(feature = "unstable-wgpu-30")]
fn device_satisfies_settings(
    device: &wgpu::Device,
    settings: &i_slint_core::graphics::wgpu_30::api::WGPUSettings,
) -> bool {
    device.features().contains(settings.device_required_features)
        && settings.device_required_limits.check_limits(&device.limits())
}

fn adapter_matches_graphics_api_request(
    adapter: &wgpu::Adapter,
    requested_graphics_api: Option<&RequestedGraphicsAPI>,
) -> bool {
    let backend = adapter.get_info().backend;

    #[cfg_attr(slint_nightly_test, allow(non_exhaustive_omitted_patterns))]
    match requested_graphics_api {
        None => true,
        Some(RequestedGraphicsAPI::Metal) => backend == wgpu::Backend::Metal,
        Some(RequestedGraphicsAPI::Vulkan) => backend == wgpu::Backend::Vulkan,
        Some(RequestedGraphicsAPI::Direct3D) => backend == wgpu::Backend::Dx12,
        #[cfg(feature = "unstable-wgpu-30")]
        Some(RequestedGraphicsAPI::WGPU30(
            i_slint_core::graphics::wgpu_30::api::WGPUConfiguration::Automatic(settings),
        )) => {
            let backend_bit = match backend {
                wgpu::Backend::Vulkan => wgpu::Backends::VULKAN,
                wgpu::Backend::Metal => wgpu::Backends::METAL,
                wgpu::Backend::Dx12 => wgpu::Backends::DX12,
                wgpu::Backend::Gl => wgpu::Backends::GL,
                wgpu::Backend::BrowserWebGpu => wgpu::Backends::BROWSER_WEBGPU,
                _ => return false,
            };
            settings.backends.contains(backend_bit)
        }
        Some(_) => false,
    }
}

impl crate::Surface for WGPUSurface {
    fn new(
        shared_context: &SkiaSharedContext,
        window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
        display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
        size: PhysicalWindowSize,
        requested_graphics_api: Option<RequestedGraphicsAPI>,
        transparent: bool,
    ) -> Result<Self, PlatformError> {
        let make_target = || -> Box<dyn wgpu::DisplayAndWindowHandle + 'static> {
            Box::new(WindowAndDisplayHandle(window_handle.clone(), display_handle.clone()))
        };

        #[cfg(feature = "unstable-wgpu-30")]
        let manual_configuration = matches!(
            &requested_graphics_api,
            Some(RequestedGraphicsAPI::WGPU30(
                i_slint_core::graphics::wgpu_30::api::WGPUConfiguration::Manual { .. }
            ))
        );
        #[cfg(not(feature = "unstable-wgpu-30"))]
        let manual_configuration = false;

        #[cfg(feature = "unstable-wgpu-30")]
        #[cfg_attr(slint_nightly_test, allow(non_exhaustive_omitted_patterns))]
        let requested_settings = match &requested_graphics_api {
            Some(RequestedGraphicsAPI::WGPU30(
                i_slint_core::graphics::wgpu_30::api::WGPUConfiguration::Automatic(settings),
            )) => Some(settings.clone()),
            _ => None,
        };

        // try to reuse old / shared graphics primitives from previous windows with matching
        // settings
        if !manual_configuration {
            let shared_state = shared_context.0.wgpu_30_state.borrow().upgrade();
            if let Some(shared) = shared_state {
                #[cfg(feature = "unstable-wgpu-30")]
                let settings_compatible = requested_settings
                    .as_ref()
                    .is_none_or(|settings| device_satisfies_settings(&shared.device, settings));
                #[cfg(not(feature = "unstable-wgpu-30"))]
                let settings_compatible = true;
                if settings_compatible
                    && adapter_matches_graphics_api_request(
                        &shared.adapter,
                        requested_graphics_api.as_ref(),
                    )
                {
                    #[cfg(target_family = "windows")]
                    if requested_graphics_api.is_none()
                        && flip_sequential_enabled()
                        && shared.adapter.get_info().backend == wgpu::Backend::Dx12
                        && let Some(hwnd) = win32_hwnd(&*window_handle)
                    {
                        match Self::init_with_dx12_swapchain(shared.clone(), hwnd, size) {
                            Ok(surface) => {
                                discard_prepared();
                                return Ok(surface);
                            }
                            Err(err) => {
                                i_slint_core::debug_log!(
                                    "Failed to create DX12 FLIP_SEQUENTIAL swapchain on shared device: {err}. Falling back to wgpu surface"
                                );
                            }
                        }
                    }
                    if let Ok(surface) = shared.instance.create_surface(make_target())
                        && shared.adapter.is_surface_supported(&surface)
                    {
                        match Self::init_with_parts(shared, surface, size, transparent) {
                            Ok(surface) => {
                                discard_prepared();
                                return Ok(surface);
                            }
                            Err(err) => {
                                // The shared device may be lost. Drop it and start over.
                                i_slint_core::debug_log!(
                                    "Failed to reuse the shared WGPU device: {err} . Re-initializing"
                                );
                                shared_context.0.wgpu_30_state.take();
                            }
                        }
                    }
                }
            }
        }

        // featherplay patch (GPU): for a window that asks for no graphics API, the stack
        // `prepare` made, or one made now the same way (a window shown again after its
        // surface was let go of). Its failure is the window's, which falls back to software;
        // an adapter that can't present to this window leaves it to the usual path below.
        if requested_graphics_api.is_none() {
            let wgpu = take_prepared().unwrap_or_else(make_prepared);
            let wgpu = Rc::new(wgpu.map_err(PlatformError::from)?);
            #[cfg(target_family = "windows")]
            if flip_sequential_enabled()
                && wgpu.adapter.get_info().backend == wgpu::Backend::Dx12
                && let Some(hwnd) = win32_hwnd(&*window_handle)
            {
                match Self::init_with_dx12_swapchain(wgpu.clone(), hwnd, size) {
                    Ok(new_surface) => {
                        *shared_context.0.wgpu_30_state.borrow_mut() = Rc::downgrade(&wgpu);
                        return Ok(new_surface);
                    }
                    Err(err) => {
                        i_slint_core::debug_log!(
                            "Failed to create DX12 FLIP_SEQUENTIAL swapchain: {err}. Falling back to wgpu surface"
                        );
                    }
                }
            }
            let surface = wgpu
                .instance
                .create_surface(make_target())
                .map_err(|e| format!("Error creating wgpu window surface: {e}"))?;
            if wgpu.adapter.is_surface_supported(&surface) {
                let new_surface = Self::init_with_parts(wgpu.clone(), surface, size, transparent)?;
                *shared_context.0.wgpu_30_state.borrow_mut() = Rc::downgrade(&wgpu);
                return Ok(new_surface);
            }
        }

        let (instance, adapter, device, queue, surface) =
            i_slint_core::graphics::wgpu_30::init_instance_adapter_device_queue_surface(
                make_target(),
                requested_graphics_api,
                i_slint_core::graphics::wgpu_30::default_backends_to_avoid(),
            )?;
        let wgpu = Rc::new(SharedWgpuState { instance, adapter, device, queue });
        let new_surface = Self::init_with_parts(wgpu.clone(), surface, size, transparent)?;
        if !manual_configuration {
            *shared_context.0.wgpu_30_state.borrow_mut() = Rc::downgrade(&wgpu);
        }
        Ok(new_surface)
    }

    fn name(&self) -> &'static str {
        #[cfg(target_family = "windows")]
        if self.is_dx12_swapchain {
            return "wgpu";
        }
        if self.surface.is_some() { "wgpu" } else { "wgpu-texture" }
    }

    // featherplay patch (GPU): for the app's Settings (`on_drawing`).
    fn adapter_name(&self) -> String {
        self.wgpu.adapter.get_info().name
    }

    fn resize_event(&self, size: PhysicalWindowSize) -> Result<(), PlatformError> {
        #[cfg(target_family = "windows")]
        if self.is_dx12_swapchain {
            let gr_context = &mut self.gr_context.borrow_mut();
            if let Some(sc) = self.dx12_swapchain.borrow_mut().as_mut() {
                sc.resize(gr_context, size.width, size.height).map_err(PlatformError::from)?;
            }
            return Ok(());
        }
        // featherplay patch (GPU, change 39): a screen takes the new size as a swapchain does.
        let screen_needs_resize = match self.screen.borrow().as_ref() {
            Some(OffscreenScreen::Kept(tex)) => {
                let had = tex.size();
                ((had.width, had.height) != (size.width.max(1), size.height.max(1)))
                    .then_some(false)
            }
            Some(OffscreenScreen::FlipSeq(fs)) => {
                let had = fs.size();
                ((had.width, had.height) != (size.width.max(1), size.height.max(1)))
                    .then_some(true)
            }
            None => None,
        };
        if let Some(is_flip_seq) = screen_needs_resize {
            if is_flip_seq {
                let _ = self.gr_context.borrow_mut().flush_submit_and_sync_cpu();
                self.screen.replace(Some(OffscreenScreen::FlipSeq(FlipSeqScreen::new(self, size))));
            } else {
                self.kept_presented.set(false);
                self.screen.replace(Some(OffscreenScreen::Kept(self.frame_texture(
                    "featherplay screen",
                    size,
                    None,
                ))));
            }
        }
        let mut surface_config_opt = self.surface_config.borrow_mut();
        let (Some(surface_config), Some(surface)) = (surface_config_opt.as_mut(), &self.surface)
        else {
            return Ok(());
        };

        // Skip reconfigure if size hasn't changed — DRM/KMS surfaces don't
        // support being reconfigured.
        if surface_config.width == size.width && surface_config.height == size.height {
            return Ok(());
        }

        {
            let gr_context = &mut self.gr_context.borrow_mut();
            // This is brute force, but for the lack of access to the fences this seems to work: Avoid any pending work so that
            // IDXGISwapChain::ResizeBuffers doesn't complain that the surface is still in use.
            gr_context
                .flush_submit_and_sync_cpu()
                .map_err(|err| format!("Skia renderer: {err}"))?;
        }

        surface_config.width = size.width;
        surface_config.height = size.height;
        self.kept_presented.set(false);

        surface.configure(&self.wgpu.device, surface_config);
        Ok(())
    }

    fn render(
        &self,
        window: &Window,
        _size: PhysicalWindowSize,
        callback: &dyn Fn(
            &skia_safe::Canvas,
            Option<&mut skia_safe::gpu::DirectContext>,
            u8,
        ) -> Result<Option<DirtyRegion>, PlatformError>,
        pre_present_callback: &RefCell<Option<Box<dyn FnMut()>>>,
    ) -> Result<DrawOutcome, PlatformError> {
        #[cfg(target_family = "windows")]
        if self.is_dx12_swapchain {
            let gr_context = &mut self.gr_context.borrow_mut();
            let scale = window.scale_factor();
            let (index, age, has_valid_front, mut skia_surface, (width, height)) = {
                let mut sc_opt = self.dx12_swapchain.borrow_mut();
                let Some(sc) = sc_opt.as_mut() else {
                    return Err("DX12 swapchain missing".into());
                };
                let dims = sc.size();
                match sc.acquire(gr_context, scale).map_err(PlatformError::from)? {
                    dx12::AcquireOutcome::Ready { index, age, surface } => {
                        (index, age, sc.has_valid_front(), surface, dims)
                    }
                    dx12::AcquireOutcome::Timeout => return Ok(DrawOutcome::Timeout),
                }
            };
            let region = {
                let _active_surface = crate::ActiveSurfaceGuard::new(skia_surface.clone());
                match callback(skia_surface.canvas(), Some(gr_context), age) {
                    Ok(region) => region,
                    Err(err) => {
                        if let Some(sc) = self.dx12_swapchain.borrow_mut().as_mut() {
                            sc.invalidate_age();
                        }
                        return Err(err);
                    }
                }
            };
            let whole = u64::from(width) * u64::from(height);
            let empty = region.as_ref().is_some_and(|r| r.iter().all(|b| b.is_empty()));
            if has_valid_front && empty {
                // Nothing was drawn into `skia_surface` (backbuffer stayed in `PRESENT` state):
                // skip flush, command submission, and `Present`. `sc.waitable_acquired` remains
                // `true` so the next `acquire()` reuses the held waitable semaphore token.
                drop(skia_surface);
                self.clean_up(gr_context, whole * 4);
                return Ok(DrawOutcome::Success);
            }
            GPU_LAST_BUFFER_AGE.store(age, std::sync::atomic::Ordering::Relaxed);
            gr_context
                .flush_surface_with_access(
                    &mut skia_surface,
                    skia_safe::surfaces::BackendSurfaceAccess::Present,
                    &skia_safe::gpu::FlushInfo::default(),
                )
                .map_err(|err| {
                    PlatformError::from(format!("Skia flush for present failed: {err}"))
                })?;
            drop(skia_surface);
            self.flush_and_submit(gr_context)?;

            if let Some(pre_present_callback) = pre_present_callback.borrow_mut().as_mut() {
                pre_present_callback();
            }

            let present_outcome = {
                let mut sc_opt = self.dx12_swapchain.borrow_mut();
                let Some(sc) = sc_opt.as_mut() else {
                    return Err("DX12 swapchain missing".into());
                };
                sc.present(index).map_err(PlatformError::from)?
            };
            // featherplay patch (change 63): an occluded present is a frame shown as far as the
            // window goes. `DrawOutcome::Occluded` made winit ask for the frame again at every
            // refresh, each one drawn whole, for as long as the window stayed occluded.
            if matches!(present_outcome, dx12::PresentOutcome::Occluded) {
                GPU_OCCLUDED_PRESENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            let drawn = region.map_or(whole, |region| {
                ((crate::covered_area(&region) * scale * scale) as u64).min(whole)
            });
            GPU_DRAWN_PIXELS.fetch_add(drawn, std::sync::atomic::Ordering::Relaxed);
            GPU_PRESENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.clean_up(gr_context, whole * 4);
            self.schedule_dx12_idle_cleanup(whole * 4);
            return Ok(DrawOutcome::Success);
        }

        // featherplay patch (GPU, change 39): a screen draws as a window does, less the present.
        enum ScreenKind {
            Kept(wgpu::Texture),
            FlipSeq,
        }
        let screen_kind = match self.screen.borrow().as_ref() {
            Some(OffscreenScreen::Kept(tex)) => Some(ScreenKind::Kept(tex.clone())),
            Some(OffscreenScreen::FlipSeq(_)) => Some(ScreenKind::FlipSeq),
            None => None,
        };
        if let Some(kind) = screen_kind {
            let gr_context = &mut self.gr_context.borrow_mut();
            match kind {
                ScreenKind::Kept(screen) => {
                    let _ = self.draw_frame(
                        gr_context,
                        &screen,
                        false,
                        window.scale_factor(),
                        callback,
                    )?;
                }
                ScreenKind::FlipSeq => {
                    self.draw_flip_seq_screen(gr_context, window.scale_factor(), callback)?;
                }
            }
            return Ok(DrawOutcome::Success);
        }
        let (Some(surface), Some(surface_config)) = (&self.surface, &*self.surface_config.borrow())
        else {
            return Err("WGPUSurface::render() called on offscreen surface".into());
        };

        let gr_context = &mut self.gr_context.borrow_mut();
        let scale = window.scale_factor();

        // featherplay patch (GPU, change 39 & 57): when drawing through `KeptFrame`, render into
        // our own texture BEFORE calling `surface.get_current_texture()` so an empty dirty region
        // skips without acquiring and discarding a swapchain texture (`wgpu-hal`'s DX12
        // `discard_texture` does not release its DXGI frame-latency waitable semaphore).
        let extent = wgpu::Extent3d {
            width: surface_config.width.max(1),
            height: surface_config.height.max(1),
            depth_or_array_layers: 1,
        };
        if let Some((kept_tex, age)) = self.kept_for_desc(extent, surface_config.format, scale) {
            let valid_front = age == 1 && self.kept_presented.get();
            let mut skia_surface = self
                .backend
                .make_surface(gr_context, &kept_tex)
                .ok_or_else(|| PlatformError::from("Failed to create Skia surface from WGPU"))?;

            self.kept_valid_front.set(valid_front);
            let region_result = {
                let _active_surface = crate::ActiveSurfaceGuard::new(skia_surface.clone());
                callback(skia_surface.canvas(), Some(gr_context), age)
            };
            self.kept_valid_front.set(false);
            let region = region_result?;

            let whole = u64::from(extent.width) * u64::from(extent.height);
            let empty = region.as_ref().is_some_and(|r| r.iter().all(|b| b.is_empty()));
            if valid_front && empty {
                if let Some(kept) = self.kept.borrow_mut().as_mut() {
                    kept.fresh = true;
                }
                drop(skia_surface);
                self.clean_up(gr_context, whole * 4);
                return Ok(DrawOutcome::Success);
            }

            GPU_LAST_BUFFER_AGE.store(age, std::sync::atomic::Ordering::Relaxed);
            self.backend.release_surface(gr_context, &mut skia_surface)?;
            drop(skia_surface);
            self.flush_and_submit(gr_context)?;

            if let Some(kept) = self.kept.borrow_mut().as_mut() {
                kept.fresh = true;
                self.drawn.set(i_slint_core::animations::current_tick());
                if !self.idle.running() {
                    self.idle_soon(KEEP_IDLE);
                }
            }

            let frame = match self.acquire_surface_texture(surface, surface_config, false)? {
                Ok(t) => t,
                Err(outcome) => {
                    self.kept_presented.set(false);
                    return Ok(outcome);
                }
            };

            let mut encoder =
                self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Skia present ordering encoder"),
                });
            encoder.copy_texture_to_texture(
                kept_tex.as_image_copy(),
                frame.texture.as_image_copy(),
                frame.texture.size(),
            );
            encoder.transition_resources(
                std::iter::empty(),
                [
                    wgpu::TextureTransition {
                        texture: &kept_tex,
                        selector: None,
                        state: wgpu::TextureUses::COLOR_TARGET,
                    },
                    wgpu::TextureTransition {
                        texture: &frame.texture,
                        selector: None,
                        state: wgpu::TextureUses::PRESENT,
                    },
                ]
                .into_iter(),
            );
            self.wgpu.queue.submit(Some(encoder.finish()));

            self.kept_presented.set(true);
            let drawn = region.map_or(whole, |region| {
                ((crate::covered_area(&region) * scale * scale) as u64).min(whole)
            });
            GPU_DRAWN_PIXELS.fetch_add(drawn, std::sync::atomic::Ordering::Relaxed);
            GPU_PRESENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.clean_up(gr_context, whole * 4);

            if let Some(pre_present_callback) = pre_present_callback.borrow_mut().as_mut() {
                pre_present_callback();
            }

            self.wgpu.queue.present(frame);
            return Ok(DrawOutcome::Success);
        }

        let frame = match self.acquire_surface_texture(surface, surface_config, true)? {
            Ok(t) => t,
            Err(outcome) => return Ok(outcome),
        };

        // Straight-to-swapchain path (`!keeps`, live resize, or whole-frame run): `kept_for`
        // returns `None` (`valid_front == false`), so `draw_frame` always draws and presents.
        let _ = self.draw_frame(gr_context, &frame.texture, true, scale, callback)?;

        if let Some(pre_present_callback) = pre_present_callback.borrow_mut().as_mut() {
            pre_present_callback();
        }

        self.wgpu.queue.present(frame);

        Ok(DrawOutcome::Success)
    }

    fn bits_per_pixel(&self) -> Result<u8, PlatformError> {
        if let Some(surface_config) = &*self.surface_config.borrow() {
            Ok(match surface_config.format {
                wgpu_30::TextureFormat::Rgba8Unorm
                | wgpu_30::TextureFormat::Rgba8UnormSrgb
                | wgpu_30::TextureFormat::Bgra8Unorm
                | wgpu_30::TextureFormat::Bgra8UnormSrgb => 32,
                fmt => return Err(format!("Unsupported surface format {:#?}", fmt).into()),
            })
        } else {
            // All supported render-target formats (Rgba8Unorm, Bgra8Unorm, and sRGB variants) are 32bpp.
            Ok(32)
        }
    }

    // featherplay patch (GPU, change 39): a surface that keeps its frame (or uses a 2-buffer
    // FLIP_SEQUENTIAL swapchain) draws only the damage.
    fn use_partial_rendering(&self) -> bool {
        self.keeps || self.flip_seq
    }

    // featherplay patch (GPU, change 57): whether this surface already displays a valid front
    // buffer at the current size, scale, and lifecycle.
    fn has_valid_front_buffer(&self) -> bool {
        #[cfg(target_family = "windows")]
        if self.is_dx12_swapchain {
            return self
                .dx12_swapchain
                .try_borrow()
                .ok()
                .is_some_and(|sc| sc.as_ref().is_some_and(|sc| sc.has_valid_front()));
        }
        if let Ok(screen) = self.screen.try_borrow()
            && let Some(OffscreenScreen::FlipSeq(fs)) = screen.as_ref()
        {
            return fs.has_valid_front();
        }
        self.kept_valid_front.get()
    }

    // featherplay patch (GPU, change 39): the kept frame goes with a window that shows nothing.
    // featherplay patch (GPU, change 42): and so does everything Skia holds that nothing uses
    // (the layers Slint has just let go of, uploads it can make again, the glyph atlas; a
    // cover's texture stays), freed now: Skia and wgpu let go of what a frame used only at a
    // later submission, and a window that shows nothing submits nothing.
    fn release_buffer(&self) {
        self.kept.take();
        self.kept_presented.set(false);
        self.kept_valid_front.set(false);
        self.idle.stop();
        #[cfg(target_family = "windows")]
        if let Some(sc) = self.dx12_swapchain.borrow_mut().as_mut() {
            sc.invalidate_age();
        }
        if let Some(OffscreenScreen::FlipSeq(fs)) = self.screen.borrow_mut().as_mut() {
            fs.invalidate_age();
        }
        let gr_context = &mut self.gr_context.borrow_mut();
        gr_context.free_gpu_resources();
        let _ = gr_context.flush_submit_and_sync_cpu();
        let _ = self.wgpu.device.poll(wgpu::PollType::wait_indefinitely());
    }

    // featherplay patch (GPU, change 39): counts the frames in a row that changed most of the
    // window by themselves.
    fn frame_damage(&self, covered: f32) {
        let whole = self.whole_frames.get();
        self.whole_frames.set(if covered >= WHOLE_SHARE { whole.saturating_add(1) } else { 0 });
    }

    #[cfg(feature = "unstable-wgpu-30")]
    fn with_graphics_api(&self, callback: &mut dyn FnMut(GraphicsAPI<'_>)) {
        let api = i_slint_core::graphics::create_graphics_api_wgpu_30(
            self.wgpu.instance.clone(),
            self.wgpu.device.clone(),
            self.wgpu.queue.clone(),
        );
        callback(api)
    }

    #[cfg(any(feature = "unstable-wgpu-29", feature = "unstable-wgpu-30"))]
    fn import_wgpu_texture(
        &self,
        canvas: &skia_safe::Canvas,
        any_wgpu_texture: &i_slint_core::graphics::WGPUTexture,
    ) -> Option<skia_safe::Image> {
        let texture: wgpu_30::Texture = match any_wgpu_texture {
            #[cfg(feature = "unstable-wgpu-30")]
            i_slint_core::graphics::WGPUTexture::WGPU30Texture(texture) => texture.clone(),
            // The enum's variants follow i-slint-core's `unstable-wgpu-*` features, which
            // another crate can enable without this one's — so a texture of a wgpu version
            // this surface wasn't built for can exist even when no arm above names it.
            #[allow(unreachable_patterns)]
            _ => return None,
        };

        // Skia won't submit commands right away, so remember the texture and transition before
        // submitting.
        self.textures_to_transition_for_sampling.borrow_mut().push(texture.clone());

        self.backend.import_texture(canvas, texture)
    }

    fn presentation_may_use_transparency(&self) -> bool {
        use wgpu::CompositeAlphaMode::{PostMultiplied, PreMultiplied};
        #[cfg(target_family = "windows")]
        if self.is_dx12_swapchain {
            return true;
        }
        self.surface_config.try_borrow().ok().is_some_and(|config| {
            config
                .as_ref()
                .is_some_and(|config| matches!(config.alpha_mode, PreMultiplied | PostMultiplied))
        })
    }

    fn render_snapshot(
        &self,
        size: PhysicalWindowSize,
        render_callback: &mut dyn FnMut(
            &skia_safe::Canvas,
            &mut skia_safe::gpu::DirectContext,
        ) -> Result<(), PlatformError>,
    ) -> Option<
        Result<
            i_slint_core::graphics::SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>,
            PlatformError,
        >,
    > {
        // A rendering notifier taking a snapshot runs while `render()` holds the context.
        let gr_context = &mut *self.gr_context.try_borrow_mut().ok()?;
        Some(crate::render_snapshot_on_gpu(gr_context, size, &mut |canvas, gr_context| {
            render_callback(canvas, gr_context)?;
            self.flush_and_submit(gr_context)
        }))
    }

    fn set_transparent(&self, transparent: bool) -> Result<(), PlatformError> {
        // DXGI's `ResizeBuffers`, which wgpu uses to reconfigure a swap chain, can't change
        // its alpha mode.
        if self.wgpu.adapter.get_info().backend == wgpu::Backend::Dx12 {
            return Ok(());
        }
        let Some(mode) = composite_alpha_mode(transparent, &self.alpha_modes) else {
            return Ok(());
        };

        let mut surface_config_opt = self.surface_config.borrow_mut();
        let (Some(surface_config), Some(surface)) = (surface_config_opt.as_mut(), &self.surface)
        else {
            return Ok(());
        };
        if surface_config.alpha_mode != mode {
            surface_config.alpha_mode = mode;
            surface.configure(&self.wgpu.device, surface_config);
        }
        Ok(())
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn free_gpu_resources(&self) {
        self.gr_context.borrow_mut().free_gpu_resources();
    }
}

struct WindowAndDisplayHandle(
    Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
    Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
);

impl raw_window_handle::HasWindowHandle for WindowAndDisplayHandle {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        self.0.window_handle()
    }
}

impl raw_window_handle::HasDisplayHandle for WindowAndDisplayHandle {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        self.1.display_handle()
    }
}

pub(crate) enum Backend {
    #[cfg(target_vendor = "apple")]
    Metal,
    #[cfg(target_family = "windows")]
    Dx12,
    #[cfg(skia_wgpu_vulkan)]
    Vulkan {
        /// The family Skia has to hand the swapchain image back to, see
        /// [`Backend::release_swapchain_surface`].
        queue_family_index: u32,
    },
}

impl Backend {
    pub(crate) fn new(
        adapter: &wgpu::Adapter,
        _device: &wgpu::Device,
    ) -> Result<Self, PlatformError> {
        match adapter.get_info().backend {
            wgpu_30::Backend::Noop => {
                Err(PlatformError::from("Cannot use WGPU Noop backend with Skia"))
            }
            #[cfg(skia_wgpu_vulkan)]
            wgpu_30::Backend::Vulkan => Ok(Self::Vulkan {
                // SAFETY: `_device` is a Vulkan device, as the adapter's backend just said.
                queue_family_index: unsafe { vulkan::queue_family_index(_device) }.ok_or_else(
                    || {
                        PlatformError::from(
                            "Cannot query the queue family of the WGPU Vulkan device",
                        )
                    },
                )?,
            }),
            #[cfg(target_vendor = "apple")]
            wgpu_30::Backend::Metal => Ok(Self::Metal),
            #[cfg(target_family = "windows")]
            wgpu_30::Backend::Dx12 => Ok(Self::Dx12),
            other => Err(PlatformError::from(format!(
                "Unsupported WGPU backend for use with Skia: {}",
                other
            ))),
        }
    }

    pub(crate) fn make_context(
        &self,
        _adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Option<skia_safe::gpu::DirectContext> {
        let mut ctx = match self {
            #[cfg(target_vendor = "apple")]
            Self::Metal => metal::make_metal_context(device, queue),
            #[cfg(target_family = "windows")]
            Self::Dx12 => unsafe { dx12::make_dx12_context(&_adapter, &device, &queue) },
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { .. } => unsafe { vulkan::make_vulkan_context(device, queue) },
        }?;
        // featherplay patch (GPU, change 57): cap Ganesh's GPU resource cache below its 256 MB default.
        ctx.set_resource_cache_limit(GPU_RESOURCE_CACHE_LIMIT);
        Some(ctx)
    }

    /// Wraps `texture` for Skia to draw into, as the color target
    /// [`WGPUSurface::transition_to_color_target`] made it.
    /// Pair every call with [`Self::release_surface`].
    pub(crate) fn make_surface(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        texture: &wgpu::Texture,
    ) -> Option<skia_safe::Surface> {
        match self {
            #[cfg(target_vendor = "apple")]
            Self::Metal => unsafe { metal::make_metal_surface(gr_context, texture) },
            // featherplay patch (GPU, change 39): wgpu made it a colour target.
            #[cfg(target_family = "windows")]
            Self::Dx12 => unsafe {
                dx12::make_dx12_surface(
                    gr_context,
                    texture,
                    windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATE_RENDER_TARGET,
                )
            },
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { .. } => unsafe {
                vulkan::make_vulkan_surface(
                    gr_context,
                    texture,
                    skia_safe::gpu::vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                )
            },
        }
    }

    /// Like [`Self::make_surface`], but for the swapchain image handed out by
    /// [`wgpu::Surface::get_current_texture`].
    ///
    /// wgpu returns surface textures to their `PRESENT` state at the end of every submission,
    /// so that is the layout Skia finds the image in, not the color-attachment one a plain
    /// render target is left in. Pair every call with [`Self::release_swapchain_surface`].
    pub(crate) fn make_swapchain_surface(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        texture: &wgpu::Texture,
    ) -> Option<skia_safe::Surface> {
        match self {
            #[cfg(target_vendor = "apple")]
            Self::Metal => unsafe { metal::make_metal_surface(gr_context, texture) },
            #[cfg(target_family = "windows")]
            Self::Dx12 => unsafe {
                dx12::make_dx12_surface(
                    gr_context,
                    texture,
                    windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATE_PRESENT,
                )
            },
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { .. } => unsafe {
                vulkan::make_vulkan_surface(
                    gr_context,
                    texture,
                    skia_safe::gpu::vk::ImageLayout::PRESENT_SRC_KHR,
                )
            },
        }
    }

    /// Hands a surface made by [`Self::make_swapchain_surface`] back in the state
    /// [`wgpu::Queue::present`] expects to find it in.
    pub(crate) fn release_swapchain_surface(
        &self,
        _gr_context: &mut skia_safe::gpu::DirectContext,
        _skia_surface: &mut skia_safe::Surface,
    ) -> Result<(), PlatformError> {
        match self {
            // Metal and D3D12 have no image layout for Skia to hand back.
            #[cfg(target_vendor = "apple")]
            Self::Metal => Ok(()),
            #[cfg(target_family = "windows")]
            Self::Dx12 => Ok(()),
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { queue_family_index } => vulkan::release_vulkan_surface(
                _gr_context,
                _skia_surface,
                skia_safe::gpu::vk::ImageLayout::PRESENT_SRC_KHR,
                *queue_family_index,
            ),
        }
    }

    /// Hands a surface made by [`Self::make_surface`] back as the color target wgpu records it
    /// as, whatever layouts Skia moved it through while drawing.
    pub(crate) fn release_surface(
        &self,
        _gr_context: &mut skia_safe::gpu::DirectContext,
        _skia_surface: &mut skia_safe::Surface,
    ) -> Result<(), PlatformError> {
        match self {
            // Metal and D3D12 have no image layout for Skia to hand back.
            #[cfg(target_vendor = "apple")]
            Self::Metal => Ok(()),
            #[cfg(target_family = "windows")]
            Self::Dx12 => Ok(()),
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { queue_family_index } => vulkan::release_vulkan_surface(
                _gr_context,
                _skia_surface,
                skia_safe::gpu::vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                *queue_family_index,
            ),
        }
    }

    #[cfg_attr(not(feature = "unstable-wgpu-30"), allow(dead_code))]
    pub(crate) fn import_texture(
        &self,
        canvas: &skia_safe::Canvas,
        texture: wgpu::Texture,
    ) -> Option<skia_safe::Image> {
        match self {
            #[cfg(target_vendor = "apple")]
            Self::Metal => unsafe { metal::import_metal_texture(canvas, texture) },
            #[cfg(target_family = "windows")]
            Self::Dx12 => unsafe { dx12::import_dx12_texture(canvas, texture) },
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { .. } => unsafe { vulkan::import_vulkan_texture(canvas, texture) },
        }
    }
}
