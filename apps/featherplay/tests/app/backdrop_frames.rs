//! On a system backdrop (Mica, Mica Alt) the window's ground is see-through, and what
//! the screen shows must still be exactly the scene: no old frame showing through a new one.
//! Each step of a run (a page switch, a Settings section, a scroll, a hover, the theme, the
//! backdrop, the sidebar folding, a dialog, a resize, a restore) leaves the window showing
//! what a whole frame of the scene draws, on the processor and, in a `gpu` build, on the GPU.
//!
//! On the GPU, DWM composes the surface's see-through frames over the window's own bitmap,
//! which GDI and the processor paint (`backdrop::clear_under`). A stand-in window keeps that
//! bitmap here, as a frame the processor drew before a switch to the GPU or a restore's paint
//! left it, and the screen is the GPU's frame over it: anything left there is a ghost.

use std::cell::RefCell;
use std::time::Duration;

use crate::support::{click, frames, label, point, resize, wheel_run};
use featherplay::app::NativeWindow;
use featherplay::memory::{self, KEEP_FOR_RESTORE};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{PlaylistDialog, PlaylistMenu, Theme};
use i_slint_core::items::AccessibleRole;
use slint::{Color, ComponentHandle, LogicalPosition, Rgba8Pixel, SharedPixelBuffer, Window};

/// The window's own bitmap under a GPU surface (premultiplied RGBA), as the stand-in window
/// keeps it.
#[derive(Default)]
struct Bitmap(RefCell<Vec<Rgba8Pixel>>);

impl NativeWindow for Bitmap {
    fn minimise(&self) {}
    fn is_minimised(&self) -> bool {
        false
    }
    fn bring_forward(&self) {}
    fn animations_enabled(&self) -> bool {
        true
    }
    /// GDI's fill: every pixel's alpha written 0, so a colour adds itself to what's over it.
    fn paint(&self, ground: Option<Color>) -> Result<(), String> {
        let (r, g, b) = ground.map_or((0, 0, 0), |c| (c.red(), c.green(), c.blue()));
        self.0.borrow_mut().fill(Rgba8Pixel { r, g, b, a: 0 });
        Ok(())
    }
}

/// `p` premultiplied, as the window's surfaces hold their pixels (a snapshot's aren't).
fn premultiplied(p: &Rgba8Pixel) -> Rgba8Pixel {
    let m = |c: u8| ((u16::from(c) * u16::from(p.a) + 127) / 255) as u8;
    Rgba8Pixel {
        r: m(p.r),
        g: m(p.g),
        b: m(p.b),
        a: p.a,
    }
}

/// What the screen shows: the window's frame, over the bitmap under it on the GPU
/// (premultiplied "over": the frame plus the bitmap where the frame lets it through).
fn screen(w: &Window, under: Option<&Bitmap>) -> SharedPixelBuffer<Rgba8Pixel> {
    let mut shown = offscreen::shown(w).expect("shown");
    if let Some(under) = under {
        let mut under = under.0.borrow_mut();
        // A new size is a new bitmap, which Slint's window clears to transparent black on
        // its WM_ERASEBKGND while a GPU surface draws see-through.
        if under.len() != shown.as_slice().len() {
            *under = vec![Rgba8Pixel::default(); shown.as_slice().len()];
        }
        for (p, u) in shown.make_mut_slice().iter_mut().zip(under.iter()) {
            let over = |top: u8, below: u8| {
                let let_through = u16::from(below) * u16::from(255 - p.a) / 255;
                (u16::from(top) + let_through).min(255) as u8
            };
            *p = Rgba8Pixel {
                r: over(p.r, u.r),
                g: over(p.g, u.g),
                b: over(p.b, u.b),
                a: over(p.a, u.a),
            };
        }
    }
    shown
}

/// The screen shows what a whole frame of the scene draws (`take_snapshot`), but for a few
/// levels where a scaled image is cut by a frame's dirty rectangle (Skia crops the draw to the
/// clip, which moves the coordinates it interpolates); an old frame showing through is tens of
/// levels off, at the least on its text.
fn shows_the_scene(w: &Window, under: Option<&Bitmap>, what: &str) {
    let shown = screen(w, under);
    let whole = w.take_snapshot().expect("snapshot");
    assert_eq!(
        (shown.width(), shown.height()),
        (whole.width(), whole.height()),
        "{what}"
    );
    let off = |a: &Rgba8Pixel, b: &Rgba8Pixel| {
        let b = premultiplied(b);
        [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
            .iter()
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0)
    };
    let pairs = || shown.as_slice().iter().zip(whole.as_slice());
    let far = pairs().filter(|(a, b)| off(a, b) > FAR).count();
    if far > 0 {
        let i = pairs().position(|(a, b)| off(a, b) > FAR).unwrap_or(0);
        let (x, y) = (i as u32 % shown.width(), i as u32 / shown.width());
        panic!(
            "{what}: {far} pixels differ from a whole frame, the first at {x},{y}: {:?} against {:?}",
            shown.as_slice()[i],
            premultiplied(&whole.as_slice()[i])
        );
    }
}

/// Levels a pixel may be off a whole frame's (see `shows_the_scene`).
const FAR: u8 = 12;

/// The scene the runs share: Home at 1600 × 1000 (wide enough for Settings' section index),
/// motion on, the clock frozen, presenting.
fn scene() -> Scene {
    let scene = Scene::new(1600, 1000, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    scene
}

/// Settles, draws the frames a change takes, and checks the screen.
fn after(scene: &Scene, under: Option<&Bitmap>, what: &str) {
    scene.settle();
    frames(scene.ui.window(), 90, |_| {});
    shows_the_scene(scene.ui.window(), under, what);
}

fn open(scene: &Scene, under: Option<&Bitmap>, page: &str) {
    scene.open(page).expect("page");
    after(scene, under, page);
}

/// Hidden for `away`, then back: the app's minimise and restore, with Windows' new surface
/// for the window on the processor and, on the GPU, the restore's paint of its bitmap (once
/// the surface went, past `KEEP_FOR_RESTORE`) and the new surface the renderer makes.
fn away_and_back(scene: &Scene, under: Option<&Bitmap>, away: Duration, what: &str) {
    let w = scene.ui.window();
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    offscreen::advance(away);
    scene.settle_once();
    w.set_minimized(false);
    // The GPU surface went (and comes back new) only past the time it's kept for.
    let went = away > KEEP_FOR_RESTORE;
    if let Some(under) = under {
        // What the bitmap may hold by then: an old frame, which the restore paints over.
        let stale = Rgba8Pixel {
            r: 200,
            g: 200,
            b: 200,
            a: 255,
        };
        if went {
            under.0.borrow_mut().fill(stale);
        }
        memory::restored(&scene.ctx);
        if went {
            assert!(
                under.0.borrow().iter().all(|p| *p == Rgba8Pixel::default()),
                "{what}: on a backdrop the restore didn't clear the bitmap"
            );
        }
    }
    memory::hidden(&scene.ctx, false);
    if under.is_none() {
        offscreen::lose_surface(w).expect("lose");
        featherplay::repaint::all(w);
    } else if went {
        featherplay::app::drawn_with(Some(""));
    }
    after(scene, under, what);
}

/// The steps every run takes on a backdrop, each checked.
fn run(scene: &Scene, under: Option<&Bitmap>) {
    let w = scene.ui.window();
    let ui = &scene.ui;
    featherplay::backdrop::show(ui, 1);
    after(scene, under, "Mica on Home");

    // Pages, and a Settings section by its index.
    open(scene, under, "settings");
    let lyrics = label::shown_where(scene, |item, l| {
        l == "Lyrics" && item.accessible_role() == AccessibleRole::Button
    });
    let at = label::rect(lyrics.first().expect("the index's Lyrics")).center();
    click(scene, LogicalPosition::new(at.x, at.y));
    after(scene, under, "Settings' Lyrics section");
    point(scene, LogicalPosition::new(900.0, 400.0));
    after(scene, under, "a Settings row hovered");
    open(scene, under, "home");

    // A scroll, a hover.
    wheel_run(w, LogicalPosition::new(900.0, 600.0), 3, -2.0);
    shows_the_scene(w, under, "Home scrolled");
    point(scene, LogicalPosition::new(700.0, 450.0));
    after(scene, under, "a card hovered");
    open(scene, under, "playlist");
    point(scene, LogicalPosition::new(900.0, 500.0));
    after(scene, under, "a song row hovered");

    // The theme, then the backdrop.
    scene.theme(false);
    after(scene, under, "light");
    scene.theme(true);
    after(scene, under, "dark");
    for (b, what) in [(2, "Mica Alt"), (0, "Solid"), (1, "Mica")] {
        featherplay::backdrop::show(ui, b);
        after(scene, under, what);
    }

    // The sidebar folding and unfolding: mid-slide, then at rest.
    for what in ["folding", "unfolding"] {
        label::act(scene, "Sidebar");
        frames(w, 8, |_| {});
        assert!(w.has_active_animations(), "the sidebar isn't sliding");
        shows_the_scene(w, under, &format!("the sidebar {what}, mid-slide"));
        after(scene, under, &format!("the sidebar {what}, at rest"));
    }

    // A dialog over the page, opening and closing.
    let menu = ui.global::<PlaylistMenu>();
    menu.set_dialog(PlaylistDialog::Create);
    after(scene, under, "a dialog open");
    menu.set_dialog(PlaylistDialog::None);
    after(scene, under, "the dialog closed");

    // Maximised, and back.
    resize(w, 1920, 1080);
    after(scene, under, "maximised");
    resize(w, 1600, 1000);
    after(scene, under, "restored to its size");

    // Minimised and restored, within the time a restore's surface is kept and past it.
    away_and_back(scene, under, Duration::from_secs(5), "back after 5 s");
    away_and_back(
        scene,
        under,
        KEEP_FOR_RESTORE + Duration::from_secs(1),
        "back after 31 s",
    );
}

#[test]
fn on_a_backdrop_the_processor_shows_no_old_frame() {
    let scene = scene();
    run(&scene, None);
}

#[cfg(feature = "gpu")]
#[test]
fn on_a_backdrop_the_gpu_shows_no_old_frame() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    crate::support::fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = scene();
    let w = scene.ui.window();
    // The user's way in: Settings › Window drawn on the processor, on Solid, then the
    // graphics card picked: the processor's last frame stays in the window's bitmap.
    scene.open("settings").expect("settings");
    scene.settle();
    frames(w, 90, |_| {});
    let under = std::rc::Rc::new(Bitmap::default());
    let processor_frame = offscreen::shown(w).expect("shown");
    *under.0.borrow_mut() = processor_frame.as_slice().to_vec();
    scene.ctx.set_native(under.clone());
    featherplay::app::drawn_with(Some(""));
    after(
        &scene,
        Some(&under),
        "Solid on the GPU over the processor's frame",
    );
    scene.open("home").expect("home");
    run(&scene, Some(&under));

    // Switched to the processor, which draws into the bitmap, and back to the GPU.
    featherplay::app::drawn_with(None);
    *under.0.borrow_mut() = offscreen::shown(w).expect("shown").as_slice().to_vec();
    scene.open("settings").expect("settings");
    featherplay::app::drawn_with(Some(""));
    after(
        &scene,
        Some(&under),
        "back on the GPU over the processor's frame",
    );
}

#[cfg(feature = "gpu")]
#[test]
fn on_a_backdrop_flip_sequential_age_2_alternating_frames_show_no_ghost() {
    use std::sync::atomic::Ordering;
    i_slint_renderer_skia::wgpu_30_surface::set_flip_sequential(Some(true));
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    crate::support::fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = scene();
    let w = scene.ui.window();
    let under = std::rc::Rc::new(Bitmap::default());
    scene.ctx.set_native(under.clone());
    featherplay::backdrop::show(&scene.ui, 1);
    after(&scene, Some(&under), "Mica flip-seq initial");

    let last_age =
        || i_slint_renderer_skia::wgpu_30_surface::GPU_LAST_BUFFER_AGE.load(Ordering::Relaxed);

    // Alternate disjoint hovers across age-2 frames on translucent Mica ground, checking both
    // backbuffers against whole-frame snapshots after every single frame.
    for (i, &(x, y)) in [
        (400.0, 420.0),
        (1050.0, 620.0),
        (650.0, 420.0),
        (1250.0, 620.0),
    ]
    .iter()
    .enumerate()
    {
        point(&scene, LogicalPosition::new(x, y));
        frames(w, 1, |_| {});
        assert_eq!(last_age(), 2, "Mica alternating frame {i} age");
        shows_the_scene(w, Some(&under), &format!("Mica age-2 alternating {i}"));
    }

    // Switch Mica -> Mica Alt -> Solid -> Mica, checking every frame across both buffers.
    for (b, label) in [(2, "Mica Alt"), (0, "Solid"), (1, "Mica")] {
        featherplay::backdrop::show(&scene.ui, b);
        scene.settle();
        for step in 0..4 {
            frames(w, 1, |_| {});
            shows_the_scene(w, Some(&under), &format!("{label} flip-seq step {step}"));
        }
    }
}
