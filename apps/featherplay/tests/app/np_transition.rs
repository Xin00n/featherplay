//! Now playing and a page, with Up next open on both, at 1600 × 1000:
//! the frame's panel morphs between the side panel and Now playing's card over several
//! frames, both ways (leaving by Escape, as a click on Back does), its rows moved, never made
//! again, and laid out again at most once; it hands over to the card's own rows (or takes
//! over from them) where they are. Now playing fades in from the first frame, over several,
//! and leaving it's gone by ~90 ms. Leaving, the page under it is laid out once, at its width
//! beside the panel, and the frames after the change repaint little again.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{Nav, PageKind, QueueData, Theme};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model, SharedString};

use crate::support::label::{self, ItemRc, LogicalRect};
use crate::support::{Frame1, idle, pixels, scene_at, show, step};

const W: u32 = 1600;
const H: u32 = 1000;
/// The window, physical pixels.
const WINDOW: f64 = (W * H) as f64;

/// Up next's first row, as a screen reader finds it: the last one shown, the frame's panel's
/// while it's there (it lies over Now playing's card).
fn first_row(scene: &Scene) -> Option<ItemRc> {
    let row = scene.ui.global::<QueueData>().get_upcoming().row_data(0)?;
    label::all(scene, &format!("{}, {}", row.title, row.artist)).pop()
}

/// The frames of the change `go` makes (to `page`), and Up next's first row in each (its
/// element, and where it is), until nothing moves; `each` after every frame.
fn change(
    scene: &Scene,
    page: &str,
    go: impl FnOnce(),
    mut each: impl FnMut(usize),
) -> (Vec<Frame1>, Vec<(ItemRc, LogicalRect)>) {
    go();
    let mut rows = Vec::new();
    let frames = (0..100)
        .map(|i| {
            let f = step(scene);
            each(i);
            if [0, 4, 8, 16, 32, 99].contains(&i) {
                pixels::save(
                    &format!("{page}-{i}"),
                    &offscreen::shown(scene.ui.window()).expect("shown"),
                );
            }
            if let Some(row) = first_row(scene) {
                let r = label::rect(&row);
                rows.push((row, r));
            }
            f
        })
        .collect();
    (frames, rows)
}

/// The rows' runs, one per element, in order.
fn runs(rows: &[(ItemRc, LogicalRect)]) -> Vec<&[(ItemRc, LogicalRect)]> {
    rows.chunk_by(|a, b| a.0 == b.0).collect()
}

/// The frame's panel's row moved over several frames as one element, laid out again at most
/// once; opening Now playing, the card's own row took over from it where it was.
fn morphs(rows: &[(ItemRc, LogicalRect)], way: &str) {
    let runs = runs(rows);
    assert!(
        (1..=2).contains(&runs.len()),
        "{way}: the row was {} elements",
        runs.len()
    );
    let run = runs[0];
    let moved = run
        .windows(2)
        .filter(|w| w[0].1.origin != w[1].1.origin)
        .count();
    assert!(
        moved > 5,
        "{way}: the panel didn't ease: moved in {moved} frames"
    );
    let laid = run
        .windows(2)
        .filter(|w| w[0].1.size != w[1].1.size)
        .count();
    assert!(laid <= 1, "{way}: the row was laid out {laid} times");
    if let Some(card) = runs.get(1) {
        let (a, b) = (run.last().expect("a row").1, card[0].1);
        let jump = (a.origin - b.origin).length();
        assert!(
            jump < 2.0 && a.size == b.size,
            "{way}: the row jumped from {a:?} to {b:?}"
        );
    }
}

/// Whether Now playing shows: its header's "Playing from …".
fn now_playing_shows(scene: &Scene) -> bool {
    let from = scene.ui.global::<QueueData>().get_playing_from();
    label::shows(scene, &format!("Playing from {from}"))
}

/// The most a frame of `frames` from the 80th on repainted, % of the window.
fn after(frames: &[Frame1]) -> f64 {
    frames[80..]
        .iter()
        .map(|f| f.damaged as f64 / WINDOW * 100.0)
        .fold(0.0, f64::max)
}

#[test]
fn up_next_morphs_between_the_side_panel_and_now_playings_card() {
    let scene = scene_at(W, H, 1.0, "home", true);
    idle(&scene, 100);
    let ui = &scene.ui;
    let side = ui.global::<Theme>().get_nowplaying_side_w();
    show(&scene, "now-playing");

    // Back to Home with Escape, as a click on Back goes: the page has its width beside the
    // panel from the first frame on.
    let w = ui.window();
    w.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let escape = || {
        let key: SharedString = Key::Escape.into();
        w.dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        w.dispatch_event(WindowEvent::KeyReleased { text: key });
    };
    let mut widths = Vec::new();
    let mut shows = Vec::new();
    let (frames, rows) = change(&scene, "home", escape, |_| {
        widths.push(ui.get_page_width());
        shows.push(now_playing_shows(&scene));
    });
    assert_eq!(
        ui.global::<Nav>().get_page(),
        PageKind::Home,
        "Escape didn't leave Now playing"
    );
    assert!(
        widths.iter().all(|w| *w == widths[0]) && widths[0] < W as f32 - side,
        "Home was laid out at {widths:?}, not once beside the panel"
    );
    morphs(&rows, "leaving Now playing");
    let worst = |f: &[Frame1]| f[..60].iter().map(Frame1::cpu).fold(0.0, f64::max);
    println!(
        "leaving Now playing: worst frame {:.2} ms (first {:.2})",
        worst(&frames),
        frames[0].cpu()
    );
    // 240 Hz frames: 22 is ~92 ms.
    assert!(
        shows[0] && !shows[22..].contains(&true),
        "Now playing wasn't there, then gone by ~90 ms: {shows:?}"
    );
    assert!(
        after(&frames) < 5.0,
        "leaving Now playing: a frame after it repainted {:.1} %",
        after(&frames)
    );
    idle(&scene, 20);

    // And to Now playing again: the panel becomes the card, then the page's own is there.
    // The stage fades in from the first frame: its cover's middle comes in over several frames.
    let (cx, cy) = (
        ((W as f32 - side) / 2.0) as usize,
        (H as f32 * 0.4) as usize,
    );
    let mut cover = Vec::new();
    let (frames, rows) = change(
        &scene,
        "now-playing",
        || scene.open("now-playing").expect("now playing"),
        |_| {
            let shot = offscreen::shown(w).expect("shown");
            let p = shot.as_slice()[cy * W as usize + cx];
            cover.push([p.r, p.g, p.b]);
        },
    );
    let last = *cover.last().expect("frames");
    let far = |c: &[u8; 3]| {
        (0..3)
            .map(|k| u32::from(c[k].abs_diff(last[k])))
            .sum::<u32>()
            > 30
    };
    let coming = cover.windows(2).filter(|w| w[0] != w[1]).count();
    assert!(
        far(&cover[0]) && coming > 5,
        "Now playing didn't fade in over its first frames: {:?}",
        &cover[..12]
    );
    assert_eq!(
        runs(&rows).len(),
        2,
        "opening Now playing: the card's row never came"
    );
    morphs(&rows, "opening Now playing");
    println!(
        "opening Now playing: worst frame {:.2} ms (first {:.2})",
        worst(&frames),
        frames[0].cpu()
    );
    assert!(
        after(&frames) < 5.0,
        "opening Now playing: a frame after it repainted {:.1} %",
        after(&frames)
    );
}
