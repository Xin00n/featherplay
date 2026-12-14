//! While sound plays, the seek line's end moves on a physical pixel at a time (`bar::next_step`):
//! a tick each time it reaches the next pixel of the line, and only the line's thin box
//! repaints then; the times still change once a second. Paused, or with nothing showing the
//! time, nothing ticks. On the offscreen platform with the fixtures, presenting, the clock
//! frozen; no window is shown.

use std::time::Duration;

use featherplay::snapshot::Scene;
use featherplay::ui::Player;
use featherplay::{memory, offscreen};
use slint::ComponentHandle;

/// One frame at 125 Hz: the tick lands at most this late, a hundredth of a pixel here.
const FRAME: Duration = Duration::from_millis(8);

/// Whether a timer is due within `within`.
fn ticks_within(within: Duration) -> bool {
    slint::platform::duration_until_next_timer_update().is_some_and(|t| t <= within)
}

/// Plays `frames` frames and returns the line's end (physical pixels from its start) after
/// each, checking what each one repaints if `damage`.
fn run(scene: &Scene, frames: u32, damage: bool) -> Vec<f32> {
    let w = scene.ui.window();
    let p = scene.ui.global::<Player>();
    let scale = w.scale_factor();
    let mut ends = Vec::new();
    for _ in 0..frames {
        let (line, secs) = (p.get_line_s(), p.get_position_s());
        offscreen::advance(FRAME);
        let shown = offscreen::present(w).expect("present");
        // A step of the line alone repaints its 4 px fill; one with the time, the times' row.
        if let Some((_, y0, _, y1)) = shown.bounds.filter(|_| damage) {
            let tall = if p.get_position_s() != secs {
                16.0
            } else {
                assert_ne!(
                    p.get_line_s(),
                    line,
                    "a frame repainted with nothing moving"
                );
                6.0
            };
            assert!(
                (y1 - y0) as f32 <= tall * scale,
                "a playing frame repainted {} px tall, more than the line's box",
                y1 - y0
            );
        }
        ends.push(p.get_line_s() / p.get_duration_s() * p.get_line_px());
    }
    ends
}

/// The steps between the ends, and ticks per second.
fn steps(ends: &[f32]) -> (Vec<f32>, f32) {
    let moves: Vec<f32> = ends
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|d| *d > 0.0)
        .collect();
    let rate = moves.len() as f32 / (ends.len() as f32 * FRAME.as_secs_f32());
    (moves, rate)
}

#[test]
fn the_seek_line_moves_by_the_pixel_and_only_while_the_time_shows() {
    let scene = Scene::new(1100, 800, true, true).expect("scene");
    scene.open("settings").expect("settings");
    scene.sound(true).expect("playing");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    let p = scene.ui.global::<Player>();
    // The line reports its length, and the clock's next tick follows it.
    idle(&scene, 150);
    let px = p.get_line_px();
    let d = p.get_duration_s();
    assert!(px > 100.0, "the bar's line reported {px} px");

    // Eight seconds: each move is a pixel or less, and there's one for each pixel.
    let ends = run(&scene, 1000, true);
    let (moves, rate) = steps(&ends);
    let far = ends.last().unwrap() - ends[0];
    assert!(
        moves.iter().all(|m| *m <= 1.02),
        "the line's end jumped more than a pixel: {:?}",
        moves.iter().copied().fold(0.0, f32::max)
    );
    assert!(
        moves.len() as f32 >= far.floor(),
        "{} moves for {far} px",
        moves.len()
    );
    eprintln!(
        "seek line at 1100 px: {px} px for {d} s, {rate:.2} ticks a second (a 4-minute song: {:.2} pixel steps a second)",
        px / 240.0
    );

    // At 4K (150 %), the same line is longer and steps more often.
    w.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    w.set_size(slint::LogicalSize::new(2560.0, 1440.0));
    idle(&scene, 150);
    let px4 = p.get_line_px();
    let (moves, rate) = steps(&run(&scene, 500, false));
    assert!(px4 > px, "the 4K line reported {px4} px");
    assert!(
        moves.iter().all(|m| *m <= 1.02),
        "a step of more than a pixel at 4K"
    );
    eprintln!(
        "seek line at 4K: {px4} px for {d} s, {rate:.2} ticks a second (a 4-minute song: {:.2} pixel steps a second)",
        px4 / 240.0
    );

    // Paused: nothing ticks.
    scene.sound(false).expect("paused");
    scene.settle_once();
    idle(&scene, 5);
    assert!(
        !ticks_within(Duration::from_secs(1)),
        "something ticks while paused"
    );

    // Playing, minimised with the mini player closed: the next tick arms no other.
    scene.sound(true).expect("playing");
    scene.settle_once();
    idle(&scene, 5);
    assert!(ticks_within(Duration::from_secs(1)), "playing doesn't tick");
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    idle(&scene, 150);
    assert!(
        slint::platform::duration_until_next_timer_update()
            .is_none_or(|t| t > memory::KEEP_FOR_RESTORE - Duration::from_secs(10)),
        "something still ticks while minimised"
    );
}

/// `n` frames, their repaints unchecked.
fn idle(scene: &Scene, n: u32) {
    for _ in 0..n {
        offscreen::advance(FRAME);
        let _ = offscreen::present(scene.ui.window());
    }
}
