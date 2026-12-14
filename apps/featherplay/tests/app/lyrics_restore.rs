//! The lyrics stop while the window shows nothing (minimised to the taskbar, or in the tray),
//! and catch up when it shows again: the first frame back already shows the line playing, lit
//! where the view keeps it, with nothing gliding there from the line left behind. On the
//! offscreen platform with the fixtures (the song at 2:41, line 15 playing, the lines 11 s
//! apart) and a frozen clock; no window is shown. The narrow layout's lyrics and the side
//! tab draw their lines with the same `SyncedLines`. Opening the view in a window already
//! shown isn't a catch-up: a line change in its first second eases as any other.

use std::time::Duration;

use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, LyricsData, LyricsState, Theme};
use featherplay::{memory, offscreen};
use slint::ComponentHandle;

use crate::support::{FRAME_60, frame};

const W: u32 = 1280;
const H: u32 = 800;

/// Moves the frozen clock on by `ms` with nothing drawn, as while the window shows nothing.
fn away_for(scene: &Scene, ms: u64) {
    for _ in 0..ms / 20 {
        offscreen::advance(Duration::from_millis(20));
        scene.run_queued();
    }
}

/// Moves the frozen clock on by `ms`, a frame every 16 ms.
fn shown_for(scene: &Scene, ms: u64) {
    for _ in 0..ms.div_ceil(16) {
        offscreen::advance(FRAME_60);
        scene.run_queued();
        offscreen::present(scene.ui.window()).expect("present");
    }
}

/// The full view's lyrics column at this size: right of the cover, left of the side panel,
/// between the header and the player bar.
const COLUMN: (u32, u32, u32, u32) = (260, 56, 860, 690);

/// How many pixels of the lyrics column differ between two frames.
fn column_changed(a: &image::RgbaImage, b: &image::RgbaImage) -> usize {
    let (x0, y0, x1, y1) = COLUMN;
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| a.get_pixel(x, y) != b.get_pixel(x, y))
        .count()
}

#[test]
fn the_lyrics_show_the_line_playing_in_the_first_frame_back() {
    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.sound(true).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.theme(true);
    scene.ui.show().expect("show");
    let data = scene.ui.global::<LyricsData>();
    data.invoke_toggle_view();
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    offscreen::freeze_clock();
    // The song back at 2:41 on the frozen clock: the setup above ran on the real one, and a
    // slow setup under load would move where the lines below fall.
    scene.sound(true).expect("player");
    shown_for(&scene, 1500);
    let w = scene.ui.window();

    // Away 20 s, 25 s, then 40 s: two lines on, past a verse's gap the second time, and the
    // third past the hidden window's memory release (`memory::hidden`, 30 s), after which the
    // view comes back a moment after the window does.
    for (tray, away) in [(false, 20_000), (true, 25_000), (false, 40_000)] {
        let how = if tray { "the tray" } else { "the taskbar" };
        let how = format!("{how} after {} s", away / 1000);
        let left = data.get_current();
        assert!(left >= 0, "no line playing before {how}");
        // Nothing follows the song meanwhile.
        if tray {
            scene.ui.global::<Frame>().set_hidden(true);
        } else {
            w.set_minimized(true);
        }
        memory::hidden(&scene.ctx, true);
        away_for(&scene, away);
        assert_eq!(
            data.get_current(),
            left,
            "the lines followed the song in {how}"
        );

        // Back: the first frame, with no time passed, shows the line playing lit.
        if tray {
            scene.ui.global::<Frame>().set_hidden(false);
        } else {
            w.set_minimized(false);
        }
        memory::hidden(&scene.ctx, false);
        scene.run_queued();
        let back = frame(&scene);
        assert!(data.get_catching_up(), "back from {how}: no catch-up");
        let now = data.get_current();
        assert!(
            now > left,
            "back from {how}: still on line {left}, not the one playing"
        );
        // Then as long as any glide or fade would take: the view stays as it was.
        shown_for(&scene, 1500);
        assert_eq!(data.get_current(), now, "the fixture's next line came");
        let settled = frame(&scene);
        let moved = column_changed(&back, &settled);
        assert!(
            moved == 0,
            "back from {how}: the lyrics moved on to line {now} after the first frame ({moved} px)"
        );
    }
}

#[test]
fn opening_the_view_eases_from_its_first_frame() {
    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.sound(true).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.ui.show().expect("show");
    let data = scene.ui.global::<LyricsData>();
    offscreen::freeze_clock();
    shown_for(&scene, 500);
    data.invoke_toggle_view();
    scene.run_queued();
    assert!(data.get_wanted(), "the view didn't open");
    // Through the second a catch-up would last: line changes, a click's glide and the fades
    // ease.
    for ms in (0..1200).step_by(16) {
        assert!(
            !data.get_catching_up(),
            "{ms} ms after the view opened, its line changes snap"
        );
        shown_for(&scene, 16);
    }
}

#[test]
fn hidden_window_with_desktop_lyrics_marks_main_away_and_snaps_on_restore() {
    use featherplay::ui::NowPlayingData;

    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.sound(true).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.theme(true);
    scene.ui.show().expect("show");
    let data = scene.ui.global::<LyricsData>();
    let np = scene.ui.global::<NowPlayingData>();
    data.invoke_toggle_view();
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(data.get_decorations_on_screen());
    assert!(!np.get_window_away());

    // Keep `LyricsData.desktop = true` so `LyricsWatch.live` stays true while hidden.
    data.set_desktop(true);
    offscreen::freeze_clock();
    // The song back at 2:41 on the frozen clock: the setup above ran on the real one, and
    // under load it took long enough to bring a line change into the 1.5 s after the restore.
    scene.sound(true).expect("player");
    shown_for(&scene, 200);

    // Hide main window in the tray: `window-away` flips true and `decorations-on-screen` flips
    // false so hidden main-window `LyricsView` stops animating and 60 Hz word ticks stop.
    scene.ui.global::<Frame>().set_hidden(true);
    scene.run_queued();
    offscreen::present(scene.ui.window()).expect("present");
    assert!(np.get_window_away(), "window-away not set while hidden");
    assert!(
        !data.get_decorations_on_screen(),
        "decorations-on-screen stayed true while hidden with desktop lyrics open"
    );
    assert!(
        data.get_on_screen(),
        "desktop lyrics should keep on-screen true"
    );

    // Advance 25 s while hidden so desktop lyrics advances several lines.
    let left = data.get_current();
    away_for(&scene, 25_000);
    assert!(
        data.get_current() > left,
        "desktop lyrics did not advance while hidden"
    );

    // Restore: `shown` runs before `main-live`/`live`, setting `catching-up = true` and
    // `window-away = false` so the first frame back snaps cleanly without gliding.
    scene.ui.global::<Frame>().set_hidden(false);
    scene.run_queued();
    let back = frame(&scene);
    assert!(
        !np.get_window_away(),
        "window-away stayed true after restore"
    );
    assert!(
        data.get_decorations_on_screen(),
        "decorations-on-screen not restored"
    );
    assert!(
        data.get_catching_up(),
        "catching-up not set on restore with desktop lyrics"
    );
    let now = data.get_current();
    shown_for(&scene, 1500);
    assert_eq!(data.get_current(), now);
    let settled = frame(&scene);
    assert_eq!(
        column_changed(&back, &settled),
        0,
        "lyrics glided after restore while desktop lyrics was open"
    );
}
