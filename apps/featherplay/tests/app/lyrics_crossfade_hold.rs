//! A crossfade starting well after the song's last state came: until the crossing the song
//! that's ending runs on from where it is, in the bar's clock and in both lyrics views (Now
//! playing's full view and the mini player's), not from where that state had it. Before
//! (0.10.0 and since 0.7), it went back by all the time since that state, 35 s in the owner's
//! log of 2026-12-11. On the offscreen platform with the fixtures (the song at 2:41, the
//! recorded lyrics a line every 11 s) and a frozen clock; no window is shown.

use std::time::Duration;

use featherplay::snapshot::Scene;
use featherplay::ui::{LyricsData, LyricsState};
use featherplay::{bar, mini, offscreen};
use slint::ComponentHandle;

const STEP: Duration = Duration::from_millis(10);

fn run_for(scene: &Scene, d: Duration) {
    let mut t = Duration::ZERO;
    while t < d {
        offscreen::advance(STEP);
        t += STEP;
        scene.run_queued();
    }
}

#[test]
fn the_song_ending_runs_on_from_where_it_is_until_the_crossing() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.sound(true).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.ui.show().expect("show");
    scene.settle();
    let data = scene.ui.global::<LyricsData>();
    data.invoke_toggle_view();
    let mini = mini::create_for_snapshot(&scene.ctx, true).expect("mini player");
    mini.show().expect("show");
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced, "no lyrics");
    offscreen::freeze_clock();
    scene.sound(true).expect("player");
    scene.run_queued();

    // 12 s on from the song's last state: past the next line.
    let started = bar::position().expect("a track");
    run_for(&scene, Duration::from_secs(12));
    let at = bar::position().expect("a track");
    let line = data.get_current();
    assert!(at >= started + Duration::from_secs(12), "the clock stood");

    scene
        .crossfade_to(1, Duration::from_secs(2))
        .expect("crossfade");
    scene.run_queued();
    let mini_data = mini.global::<LyricsData>();
    let check = |what: &str, want: Duration| {
        let now = bar::position().expect("a track");
        let off = now.as_secs_f64() - want.as_secs_f64();
        assert!(
            off.abs() < 0.05,
            "{what}: the bar's clock went from {want:?} to {now:?}"
        );
        assert_eq!(data.get_current(), line, "{what}: the full view's line");
        assert_eq!(
            mini_data.get_current(),
            line,
            "{what}: the mini player's line"
        );
    };
    check("as the crossfade starts", at);
    // The crossing is at the fade's middle, 1 s in.
    run_for(&scene, Duration::from_millis(500));
    check("halfway to the crossing", at + Duration::from_millis(500));
}
