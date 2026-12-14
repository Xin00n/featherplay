//! Private memory: what the app lets go of while its window shows nothing, and the log line
//! that lets a measurement see it.
//!
//! Minimised or hidden in the tray, the window shows nothing, so the other pages' covers, the
//! in-memory cover cache but for the shown page's covers (`Covers::show(None)`), the cover's
//! blurred backdrop (`now_playing::release_backdrop`), any stale `Image` bindings still pinned
//! in hidden or parked Slint items (`flush_stale_images`), the renderer's layers, images and
//! text, and the window's pixel buffer (32 MB at 4K; `vendor/i-slint-renderer-skia/VENDORED.md`,
//! change 5) all go. Shown again, the first frame paints the window whole, as it does after a
//! restore anyway (`repaint`), with the page's covers in it.
//!
//! What's kept for a quick restore is kept through the first `KEEP_FOR_RESTORE` hidden, in
//! either renderer: the shown page's decoded covers (15 MB or more for a 4K Home) and a GPU
//! surface (a `gpu` build's main window), so a restore soon after draws at once. Then most of
//! it goes (`let_go_of_kept`): the covers but those on screen (`Covers::let_go`; on the GPU
//! they're read back into pixels, a few MB, and drawn in the first frame back; the others are
//! decoded again after it), and the GPU surface with its device, most of a GPU window's
//! memory. Keeping the device instead held 190-205 MB hidden against 145-175 (offscreen at
//! 2970x1836, 2026-11-28). Back on screen after that, the window would show an empty bitmap
//! until the new surface's first frame (some 0.1 s at 4K in a release build): its device starts
//! on the renderer's thread at the first sign of the restore (`restoring`), the window stays
//! cloaked until that frame (`restore_starts`, at most `FIRST_FRAME_WAIT`), and it's painted its
//! ground meanwhile, which shows if the frame is late (`restored`).
//!
//! While sound plays, the private bytes go to the log once a minute (`tick`, on a timer of its
//! own that runs only while sound plays, so nothing runs for it while paused).

use std::cell::Cell;
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use i_slint_core::item_tree::ItemRc;
use i_slint_core::items::{ClippedImage, ImageItem};
use i_slint_core::properties::ChangeTracker;
use i_slint_core::window::WindowInner;
use slint::{ComponentHandle, Timer, TimerMode};

use crate::app::Ctx;
use crate::ui::Theme;

pub(crate) use featherplay_platform::memory::compact_heaps;
pub use featherplay_platform::memory::private_bytes;

/// How often `tick` logs.
const EVERY: Duration = Duration::from_secs(60);
/// How long a hidden window keeps what a quick restore draws with: the shown page's covers and
/// its GPU surface.
pub const KEEP_FOR_RESTORE: Duration = Duration::from_secs(30);
/// Delay after dropping the GPU surface before running a follow-up heap compaction: the D3D12
/// driver releases its private heaps asynchronously ~7-10 s after device teardown.
const COMPACT_AFTER_GPU_DROP: Duration = Duration::from_secs(12);
/// How long a window back after its GPU surface went stays cloaked waiting for its first frame,
/// at most (`restore_starts`); then it shows its ground until the frame. A release build drew
/// that frame 44-88 ms after the restore's WM_SIZE (1100x760 to 4K, 2026-12-04), a debug one in
/// 200-250 ms at 2970x1836: past this the device is unusually slow, and a restore that waits
/// longer than this, with nothing on screen, would feel slow itself.
pub const FIRST_FRAME_WAIT: Duration = Duration::from_millis(250);
/// Delay after `let_go_of_kept` in software mode before running a follow-up heap compaction:
/// gives `Action::TrimMemory` on the controller thread and idle cover-decode workers time to
/// drop their allocations before returning freed heap pages to the OS.
const COMPACT_AFTER_TRIM: Duration = Duration::from_secs(2);

thread_local! {
    /// The window shows nothing (minimised or in the tray).
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
    /// When `tick` last logged.
    static LOGGED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// `tick`'s timer, running while sound plays.
    static LOG_TIMER: Timer = Timer::default();
    /// Lets go of what's kept for a quick restore `KEEP_FOR_RESTORE` after the window was hidden.
    static KEEP_TIMER: Timer = Timer::default();
    /// Compacts process heaps once D3D12's asynchronous teardown finishes after `let_go_of_kept`.
    static COMPACT_TIMER: Timer = Timer::default();
    /// The GPU surface and its device went while the window was hidden (`let_go_of_kept`),
    /// and the way back hasn't started making the device again yet (`restoring`).
    static DEVICE_GONE: Cell<bool> = const { Cell::new(false) };
    /// The same, and the window back on screen hasn't been painted its ground yet (`restored`).
    static GROUND_DUE: Cell<bool> = const { Cell::new(false) };
    /// When the window, on its way back after its GPU surface went, was cloaked until its first
    /// frame (`restore_starts`); `None` when it isn't.
    static CLOAKED_SINCE: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Shows a cloaked window `FIRST_FRAME_WAIT` after its restore started, framed or not.
    static UNCLOAK_TIMER: Timer = Timer::default();
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1024.0 / 1024.0
}

/// A breakdown for the log, so a growing figure names what holds it. Windows only: elsewhere
/// the allocator's counts aren't available, and the ordinary line says enough.
#[cfg(windows)]
fn report(stage: &str, ctx: &Ctx, before: u64) {
    let after = private_bytes();
    let (allocated, committed) = featherplay_platform::memory::heap_summary();
    let regions: usize = featherplay_platform::memory::private_allocations()
        .iter()
        .sum();
    let (charge, peak) = featherplay_platform::memory::commit_charge().unwrap_or((0, 0));
    log!(
        "memory {stage}: private {:.0} MB ({:+.0}), heaps {:.0} allocated {:.0} committed, regions {:.0}, commit {:.0} peak {:.0}, covers {:.1}",
        mb(after),
        mb(after.wrapping_sub(before)),
        mb(allocated as u64),
        mb(committed as u64),
        mb(regions as u64),
        mb(charge as u64),
        mb(peak as u64),
        mb(ctx.covers.cached_bytes() as u64),
    );
}

#[cfg(not(windows))]
fn report(stage: &str, ctx: &Ctx, before: u64) {
    let after = private_bytes();
    log!(
        "memory {stage}: private {:.0} MB ({:+.0}), covers {:.1}",
        mb(after),
        mb(after.wrapping_sub(before)),
        mb(ctx.covers.cached_bytes() as u64)
    );
}

/// The window was minimised or hidden in the tray (`true`), or shows again.
pub fn hidden(ctx: &Ctx, hidden: bool) {
    if HIDDEN.replace(hidden) == hidden {
        return;
    }
    // Nothing on screen to resolve ahead of a click, until it shows again.
    crate::prepare::hidden(ctx, hidden);
    if hidden {
        gpu_went(false);
        COMPACT_TIMER.with(Timer::stop);
        crate::bar::stop_timer_if_hidden();
        let before = private_bytes();
        ctx.covers.show(None);
        crate::pages::ahead::clear();
        if let Some(ui) = ctx.window() {
            crate::pages::now_playing::release_backdrop(&ui);
            flush_stale_images(ui.window());
            release_drawing(ui.window());
        }
        KEEP_TIMER.with(|t| t.start(TimerMode::SingleShot, KEEP_FOR_RESTORE, let_go_of_kept));
        compact_heaps();
        report("minimised", ctx, before);
        log!(
            "window shows nothing: private {:.0} MB, {:.0} MB after letting go",
            mb(before),
            mb(private_bytes())
        );
    } else {
        restoring();
        KEEP_TIMER.with(Timer::stop);
        COMPACT_TIMER.with(Timer::stop);
        // The covers the page kept draw in the first frame; those it let go of (cards never
        // drawn) are decoded after it, not beside the GPU's start and that frame.
        ctx.covers.later(|| {
            let page = ctx.current_page().kind();
            ctx.covers.show(Some(page));
            crate::pages::content::restore_active_page_covers(ctx, page);
            crate::queue_panel::restore_covers(ctx);
            crate::sidebar::restore_covers(ctx);
            crate::pages::now_playing::restore_related_covers(ctx);
            crate::pages::explore::restore_covers(ctx);
        });
        if let Some(ui) = ctx.window() {
            resume_drawing(ui.window());
        }
        // The bar's clock stopped while nothing showed the time, cover extraction waited while
        // hidden, and Home's band didn't follow the player.
        if let Some(ctx) = Ctx::get() {
            crate::pages::now_playing::restore_backdrop(&ctx);
            crate::bar::showing(&ctx);
            crate::follow::showing(&ctx);
            crate::visualizer::showing(&ctx);
            crate::pages::home::shown_again(&ctx);
            // A theme file may have been edited meanwhile: looked at once the window is back
            // on screen, so its first frame doesn't wait on the disk.
            let weak = std::rc::Rc::downgrade(&ctx);
            slint::Timer::single_shot(THEMES_AFTER_RESTORE, move || {
                if let Some(ctx) = weak.upgrade() {
                    crate::pages::settings::reload_themes(&ctx);
                }
            });
        }
    }
}

/// How long after the window is back the themes folder is looked at again (`hidden`).
const THEMES_AFTER_RESTORE: Duration = Duration::from_millis(500);

/// Whether the window shows nothing (`hidden`).
pub fn is_hidden() -> bool {
    HIDDEN.get()
}

/// Whether the hidden window still keeps what a quick restore draws with: `KEEP_FOR_RESTORE`
/// hasn't passed since it was hidden.
pub fn keeps_for_restore() -> bool {
    KEEP_TIMER.with(Timer::running)
}

/// The window has shown nothing for `KEEP_FOR_RESTORE`: the shown page's decoded covers go,
/// and where the GPU may draw, a second zero size lets go of its GPU surface and device
/// (VENDORED.md, change 29).
fn let_go_of_kept() {
    if !is_hidden() {
        return;
    }
    let Some(ctx) = Ctx::get() else { return };
    let before = private_bytes();
    let page = ctx.current_page().kind();
    ctx.covers.let_go();
    crate::pages::content::release_other_pages(Some(page));
    crate::pages::content::release_active_page_off_gpu(page);
    crate::queue_panel::release_covers(&ctx);
    crate::sidebar::release_covers(&ctx);
    crate::pages::now_playing::release_memory(&ctx);
    crate::pages::explore::release_memory(&ctx);
    crate::lyrics::release_memory(&ctx);
    crate::fonts::let_go(&ctx);
    ctx.send(crate::controller::Action::TrimMemory);
    if let Some(ui) = ctx.window() {
        // Re-evaluate every `ImageItem` and `ClippedImage` source binding across the item tree
        // (including `visible: false` items and cleared cards/rows) before dropping the GPU
        // surface or compacting heaps, so Slint drops stale `SharedPixelBuffer`s and GPU `Cover`
        // handles instead of retaining them (or reading cleared covers back from VRAM).
        flush_stale_images(ui.window());
        if crate::app::gpu_may_draw() {
            i_slint_renderer_skia::drop_gpu_on_next_zero_resize();
            release_drawing(ui.window());
            i_slint_renderer_skia::discard_prepared_gpu();
            gpu_went(true);
        }
    }
    // D3D12 releases its driver heaps asynchronously ~7-10 s after device drop, and
    // `Action::TrimMemory` runs asynchronously on the controller thread; run a single-shot
    // follow-up heap compaction once that settles if the window is still hidden.
    let compact_delay = if crate::app::gpu_may_draw() {
        COMPACT_AFTER_GPU_DROP
    } else {
        COMPACT_AFTER_TRIM
    };
    COMPACT_TIMER.with(|t| {
        t.start(TimerMode::SingleShot, compact_delay, || {
            if is_hidden() {
                compact_heaps();
            }
        });
    });
    compact_heaps();
    report("minimised released", &ctx, before);
    log!(
        "window still shows nothing: private {:.0} MB, {:.0} MB after letting go of what was kept for a restore",
        mb(before),
        mb(private_bytes())
    );
}

/// The GPU surface and device went while hidden (`true`), or a new hide starts (`false`).
fn gpu_went(went: bool) {
    DEVICE_GONE.set(went);
    GROUND_DUE.set(went);
}

/// Called when a live GPU surface has been created (`app::drawn_with`): clears `DEVICE_GONE` so a
/// later `restoring()` cannot spawn an orphaned background `prepare_gpu()` beside the live device.
pub fn gpu_rebuilt() {
    DEVICE_GONE.set(false);
}

/// Whether the GPU device went and isn't being made again yet; asked once.
fn device_due() -> bool {
    DEVICE_GONE.replace(false)
}

/// Whether the GPU surface went and the window back on screen isn't painted yet; asked once.
fn ground_due() -> bool {
    GROUND_DUE.replace(false)
}

/// The window is on its way back on screen: a GPU device let go of while it was hidden starts
/// being made again on the renderer's own thread (`prepare_gpu`), once, while the UI thread
/// gets on with the restore; the surface `resume_drawing` makes takes it.
pub fn restoring() {
    if device_due() {
        i_slint_renderer_skia::warm_visual_effects(
            crate::pages::settings::frosted_glass() || crate::pages::settings::lyrics_effects(),
        );
        i_slint_renderer_skia::prepare_gpu();
    }
}

/// A minimised window starts coming back, from its taskbar button, Alt+Tab or the tray
/// (WM_QUERYOPEN), before Windows shows it at its size. If its GPU surface went while it was
/// hidden, Windows would show it as an empty bitmap, then its ground (`restored`), until the
/// new surface's first frame: it's cloaked instead until the GPU presents that frame in it
/// (`painting`), or `FIRST_FRAME_WAIT` has passed, when its ground shows until the frame. A
/// surface kept draws at once, and the processor's frame is drawn at the restore: neither is
/// cloaked.
pub fn restore_starts(ctx: &Ctx) {
    if !GROUND_DUE.get() || CLOAKED_SINCE.get().is_some() {
        return;
    }
    let Some(native) = ctx.native() else { return };
    if let Err(e) = native.cloak(true) {
        log!("window back after its GPU surface went: cloak: {e}");
        return;
    }
    CLOAKED_SINCE.set(Some(Instant::now()));
    UNCLOAK_TIMER.with(|t| {
        t.start(TimerMode::SingleShot, FIRST_FRAME_WAIT, || uncloak(false));
    });
}

/// Runs a paint of the main window, `paint` (its WM_PAINT, where the renderer draws and
/// presents). A paint that presented a GPU frame while the window waits cloaked for its first
/// one (`restore_starts`) shows the window with it.
pub fn painting(paint: &mut dyn FnMut()) {
    if CLOAKED_SINCE.get().is_none() {
        paint();
        return;
    }
    let before = gpu_presents();
    paint();
    if gpu_presents() > before {
        uncloak(true);
    }
}

/// The frames the GPU has presented so far, in any window.
fn gpu_presents() -> u64 {
    #[cfg(feature = "gpu")]
    return i_slint_renderer_skia::wgpu_30_surface::GPU_PRESENTS
        .load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(feature = "gpu"))]
    0
}

/// The window cloaked for its restore shows again: with its first frame (`framed`), or with its
/// ground once `FIRST_FRAME_WAIT` has passed without one.
fn uncloak(framed: bool) {
    let Some(since) = CLOAKED_SINCE.take() else {
        return;
    };
    UNCLOAK_TIMER.with(Timer::stop);
    if let Some(native) = Ctx::get().and_then(|ctx| ctx.native())
        && let Err(e) = native.cloak(false)
    {
        log!("window back after its GPU surface went: uncloak: {e}");
    }
    let ms = since.elapsed().as_secs_f64() * 1000.0;
    if framed {
        log!(
            "window back after its GPU surface went: shown with its first frame, {ms:.0} ms after the restore started"
        );
    } else {
        log!(
            "window back after its GPU surface went: no frame yet {ms:.0} ms after the restore started, shown with its ground"
        );
    }
}

/// The window is back on screen, restored from the taskbar or the tray (its WM_SIZE), before
/// its first frame. If its GPU surface went while it was hidden, Windows would show the window
/// black until the new surface's first frame: it's painted the theme's ground for that, once,
/// and the device starts (`restoring`). Cloaked meanwhile (`restore_starts`), the ground shows
/// only if that frame is late. A surface kept draws at once and needs neither. On a
/// system backdrop it's cleared instead: the GPU's frames are see-through there, composed over
/// what's painted (`backdrop::clear_under`), so a ground would stay under every frame after.
pub fn restored(ctx: &Ctx) {
    restoring();
    if !ground_due() {
        return;
    }
    let (Some(ui), Some(native)) = (ctx.window(), ctx.native()) else {
        return;
    };
    let started = Instant::now();
    let theme = ui.global::<Theme>();
    match native.paint((!theme.get_see_through()).then(|| theme.get_ground())) {
        Ok(()) => log!(
            "window back after its GPU surface went: ground painted in {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0
        ),
        Err(e) => log!("window back after its GPU surface went: ground: {e}"),
    }
}

/// Evaluates dirty `changed` handlers and every `ImageItem` / `ClippedImage` `source` binding
/// across the whole item tree, including `visible: false` and clipped subtrees.
///
/// Slint evaluates `Property<Image>` bindings lazily when painted. While the window is hidden,
/// `release_drawing`'s `PictureRecorder` pass skips `visible: false` items (such as `FieldPiece`
/// in `bottom_bar.slint` and `NowPlaying`'s backdrop once `NowPlayingData.backdrop` is cleared),
/// and `let_go_of_kept` runs after the renderer is already parked, so cleared covers would
/// otherwise stay pinned in cached `Image` property values until the window is restored.
pub(crate) fn flush_stale_images(window: &slint::Window) {
    ChangeTracker::run_change_handlers();
    let root = ItemRc::new_root(WindowInner::from_pub(window).component());
    root.visit_descendants(|item| {
        if let Some(img) = item.downcast::<ImageItem>() {
            let _ = img.as_pin_ref().source();
        } else if let Some(img) = item.downcast::<ClippedImage>() {
            let _ = img.as_pin_ref().source();
        }
        ControlFlow::<()>::Continue(())
    });
}

/// The renderer lets go of its caches and the window's pixel buffer: a zero size, which the
/// vendored skia renderer takes for that (VENDORED.md, change 5).
pub(crate) fn release_drawing(window: &slint::Window) {
    let adapter = WindowInner::from_pub(window).window_adapter();
    if let Err(e) = adapter.renderer().resize(slint::PhysicalSize::new(0, 0)) {
        log!("memory: letting the renderer go: {e}");
    }
}

/// The renderer draws again, the whole window: its size (a restore passes it too, but this
/// doesn't depend on that), then a repaint of everything.
pub(crate) fn resume_drawing(window: &slint::Window) {
    let size = window.size();
    if size.width == 0 || size.height == 0 {
        return;
    }
    let adapter = WindowInner::from_pub(window).window_adapter();
    if let Err(e) = adapter.renderer().resize(size) {
        log!("memory: drawing again: {e}");
    }
    crate::repaint::all(window);
}

/// Sound plays (`true`) or stopped: the memory log's timer runs only while it plays, shown or
/// not. The first line comes as sound starts, if a minute has passed since the last.
pub fn playing(on: bool) {
    LOG_TIMER.with(|timer| {
        if !on {
            timer.stop();
            return;
        }
        if timer.running() {
            return;
        }
        compact_heaps();
        if let Some(ctx) = Ctx::get() {
            tick(&ctx);
        }
        timer.start(TimerMode::Repeated, EVERY, || {
            if let Some(ctx) = Ctx::get() {
                tick(&ctx);
            }
        });
    });
}

/// Logs the private bytes, once a minute at most, and compacts the heap.
fn tick(ctx: &Ctx) {
    let now = Instant::now();
    let due = LOGGED.get().is_none_or(|t| now.duration_since(t) >= EVERY);
    if !due {
        return;
    }
    LOGGED.set(Some(now));
    compact_heaps();
    report("playing", ctx, private_bytes());
    log!(
        "memory: private {:.0} MB, decoded covers cached {:.1} MB{}",
        mb(private_bytes()),
        mb(ctx.covers.cached_bytes() as u64),
        if is_hidden() { ", window hidden" } else { "" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restore_after_the_gpu_went_makes_its_device_and_paints_the_ground_once() {
        gpu_went(true);
        assert!(device_due(), "the device is made again");
        assert!(!device_due(), "once");
        assert!(ground_due(), "the ground is painted");
        assert!(!ground_due(), "once");
        // Hidden again before a restore asked: a new hide owes nothing until its own letting go.
        gpu_went(true);
        gpu_went(false);
        assert!(!device_due());
        assert!(!ground_due());
        // If a live GPU surface was already rebuilt before `restoring()`, `device_due()` is cleared.
        gpu_went(true);
        gpu_rebuilt();
        assert!(!device_due());
        assert!(ground_due());
    }
}
