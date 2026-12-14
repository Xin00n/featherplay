//! A window back after its GPU surface went (hidden past `KEEP_FOR_RESTORE`) is cloaked from
//! the start of its restore (WM_QUERYOPEN: `memory::restore_starts`) until the GPU presents its
//! first frame, or `FIRST_FRAME_WAIT` has passed; a window whose surface was kept is never
//! cloaked. Offscreen there's no DWM: a stand-in window records each cloak and uncloak with how
//! many frames the GPU had presented by then. Skipped with no GPU adapter.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::support::scene_at;
use featherplay::app::NativeWindow;
use featherplay::memory::{self, FIRST_FRAME_WAIT, KEEP_FOR_RESTORE};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use slint::ComponentHandle;

/// The main window's DWM side: each cloak (`true`) and uncloak, and the GPU's presents then.
#[derive(Default)]
struct Dwm(RefCell<Vec<(bool, u64)>>);

impl NativeWindow for Dwm {
    fn minimise(&self) {}
    fn is_minimised(&self) -> bool {
        false
    }
    fn bring_forward(&self) {}
    fn animations_enabled(&self) -> bool {
        true
    }
    fn cloak(&self, cloaked: bool) -> Result<(), String> {
        self.0.borrow_mut().push((cloaked, presents()));
        Ok(())
    }
}

fn presents() -> u64 {
    #[cfg(feature = "gpu")]
    return i_slint_renderer_skia::wgpu_30_surface::GPU_PRESENTS
        .load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(feature = "gpu"))]
    0
}

/// Home on the GPU, the stand-in in place of the window's Win32 side.
fn scene() -> Option<(Scene, Rc<Dwm>)> {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return None;
    }
    let scene = scene_at(1280, 800, 1.0, "home", false);
    let dwm = Rc::new(Dwm::default());
    scene.ctx.set_native(dwm.clone());
    Some((scene, dwm))
}

/// Minimised for `hidden`, then on its way back as the app's is: WM_QUERYOPEN, WM_SIZE
/// (`memory::restored`) and, a turn later, `memory::hidden(false)`.
fn hide_and_restore(scene: &Scene, hidden: Duration) {
    let w = scene.ui.window();
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    offscreen::advance(hidden);
    memory::restore_starts(&scene.ctx);
    w.set_minimized(false);
    memory::restored(&scene.ctx);
    memory::hidden(&scene.ctx, false);
}

/// A WM_PAINT: the renderer draws and presents.
fn paint(scene: &Scene) {
    let w = scene.ui.window();
    memory::painting(&mut || {
        offscreen::present(w).expect("present");
    });
}

#[test]
fn a_restore_after_the_gpu_surface_went_is_cloaked_until_its_first_frame() {
    let Some((scene, dwm)) = scene() else { return };
    hide_and_restore(&scene, KEEP_FOR_RESTORE + Duration::from_secs(1));
    let cloaked = dwm.0.borrow().clone();
    assert_eq!(
        cloaked.len(),
        1,
        "not cloaked from the restore's start: {cloaked:?}"
    );
    assert!(cloaked[0].0);
    paint(&scene);
    let shown = dwm.0.borrow().clone();
    assert_eq!(shown.len(), 2, "not shown with its first frame: {shown:?}");
    assert!(!shown[1].0);
    assert!(
        shown[1].1 > shown[0].1,
        "shown before the GPU presented a frame: {shown:?}"
    );
    // The wait's timer went with it: nothing more.
    offscreen::advance(FIRST_FRAME_WAIT * 2);
    paint(&scene);
    assert_eq!(dwm.0.borrow().len(), 2);
}

#[test]
fn a_window_whose_first_frame_is_late_shows_its_ground_after_the_wait() {
    let Some((scene, dwm)) = scene() else { return };
    hide_and_restore(&scene, KEEP_FOR_RESTORE + Duration::from_secs(1));
    offscreen::advance(FIRST_FRAME_WAIT - Duration::from_millis(10));
    assert_eq!(dwm.0.borrow().len(), 1, "shown before the wait was over");
    offscreen::advance(FIRST_FRAME_WAIT);
    let shown = dwm.0.borrow().clone();
    assert_eq!(shown.len(), 2, "still cloaked after the wait: {shown:?}");
    assert!(!shown[1].0);
    assert_eq!(shown[1].1, shown[0].1, "a frame came: {shown:?}");
}

#[test]
fn a_restore_with_its_gpu_surface_kept_is_never_cloaked() {
    let Some((scene, dwm)) = scene() else { return };
    hide_and_restore(&scene, Duration::from_secs(5));
    paint(&scene);
    offscreen::advance(FIRST_FRAME_WAIT * 2);
    assert!(dwm.0.borrow().is_empty(), "cloaked: {:?}", dwm.0.borrow());
}
