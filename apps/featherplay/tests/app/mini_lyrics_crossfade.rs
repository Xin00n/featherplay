//! A song a crossfade brings in, with the main window hidden in the tray and the mini player
//! open on its lyrics: the lines light as they're sung, from the first one. The window holds
//! the new song's state until the crossing, the fade's middle, and its clock then starts
//! from where the song is by then, not from its start. On the offscreen platform with the
//! fixtures (the recorded lyrics: the first line at 0:12.4, the next 11 s later) and a frozen
//! clock; no window is shown.

use std::cell::Cell;
use std::time::Duration;

use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, LyricsData, LyricsState};
use featherplay::{bar, busy, lyrics, memory, mini, offscreen};
use slint::ComponentHandle;

const FADE: Duration = Duration::from_secs(2);

#[test]
fn a_crossfaded_songs_lyrics_follow_it_in_the_mini_player_with_the_window_hidden() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.sound(true).expect("player");
    // In the tray: the main window shows nothing.
    scene.ui.global::<Frame>().set_hidden(true);
    memory::hidden(&scene.ctx, true);
    let mini = mini::create_for_snapshot(&scene.ctx, true).expect("mini player");
    mini.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    scene.sound(true).expect("player");
    scene.run_queued();

    scene.crossfade_to(1, FADE).expect("crossfade");
    let data = mini.global::<LyricsData>();
    // How far the song is, on the frozen clock, since the crossfade began.
    let played = Cell::new(Duration::ZERO);
    let run_to = |to: Duration| {
        while played.get() < to {
            offscreen::advance(Duration::from_millis(10));
            played.set(played.get() + Duration::from_millis(10));
            scene.run_queued();
            // A lookup on another thread lands before the clock moves on.
            if busy::on_threads() > 0 {
                scene.settle_threads();
            }
        }
    };

    // The lookup waits a second after the crossing.
    run_to(Duration::from_secs(4));
    assert_eq!(
        data.get_state(),
        LyricsState::Synced,
        "no lyrics in the mini player"
    );
    let lines = lyrics::synced_lines();
    let first = lines.first().expect("synced lines").start;
    let second = lines[1].start;

    let at = |what: &str| {
        let clock = bar::position().expect("a track");
        let played = played.get();
        let gap = clock.as_secs_f64() - played.as_secs_f64();
        assert!(
            gap.abs() < 0.05,
            "{what}: the clock says {clock:?}, {played:?} into the song ({gap:+.2} s)"
        );
    };
    at("before the first line");

    let margin = Duration::from_millis(300);
    run_to(first - margin);
    assert_eq!(data.get_current(), -1, "a line lit before it was sung");
    run_to(first + margin);
    at("in the first line");
    assert_eq!(
        data.get_current(),
        0,
        "the first line wasn't lit {margin:?} after it was sung"
    );
    run_to(second + margin);
    at("in the second line");
    assert_eq!(
        data.get_current(),
        1,
        "the second line wasn't lit {margin:?} after it was sung"
    );
}
