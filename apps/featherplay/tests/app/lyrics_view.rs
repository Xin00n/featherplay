//! The full lyrics view is optional: Now playing shows the cover until the user turns lyrics
//! on, with the "Lyrics" pill on the stage or the microphone in the player bar. The bar's
//! button works from any page: it opens Now playing in lyrics mode. The choice lasts the
//! session (the next song keeps it, a restart doesn't), and no lyrics are looked up until a
//! lyrics view is on screen. On the offscreen platform with the fixtures; no window is shown.

use featherplay::offscreen;
use featherplay::router::Page;
use featherplay::snapshot::Scene;
use featherplay::ui::{LyricsData, LyricsState, NowPlayingData, Player, Theme};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, ModelRc};

use crate::support::{self, FRAME_60, frame, own_home};

const W: u32 = 1280;
const H: u32 = 800;

/// The bar's microphone, the first of its right-hand buttons (bottom_bar.slint): the bar is
/// `bar-inset` in from the window's edges, and the row ends `s3` in from the bar's right.
/// Its buttons, left to right: Lyrics 36, Not for me 32, Like 36, Mute 36, the volume 88, a
/// gap of 8, Up next 36, 4 apart.
fn bar_lyrics(scene: &Scene) -> LogicalPosition {
    let t = scene.ui.global::<Theme>();
    let bar_w = W as f32 - 2.0 * t.get_bar_inset();
    let row_w = 36.0 + 32.0 + 36.0 + 36.0 + 88.0 + 8.0 + 36.0 + 6.0 * 4.0;
    // The right-hand group sits as far in from the bar's end as from its top and bottom.
    let end_gap = (t.get_bar_h() - 36.0) / 2.0;
    let x = t.get_bar_inset() + bar_w - end_gap - row_w + 18.0;
    let y = H as f32 - t.get_bar_clear() + t.get_bar_h() / 2.0;
    LogicalPosition::new(x, y)
}

fn click(scene: &Scene, at: LogicalPosition) {
    support::click(scene, at);
    // Away again, so the next click is a fresh hover.
    scene.ui.window().dispatch_event(WindowEvent::PointerExited);
    scene.settle();
}

/// Nothing was looked up: the lyrics' state is where a fresh start leaves it.
fn untouched(scene: &Scene) -> bool {
    scene.ui.global::<LyricsData>().get_state() == LyricsState::Idle
}

/// One test: the platform can be installed once per process.
#[test]
fn lyrics_are_an_optional_view_that_lasts_the_session() {
    let scene = Scene::new(W, H, true, false).expect("scene");
    let data = scene.ui.global::<LyricsData>();
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();

    // A fresh start: the cover, not the lyrics, and nothing looked up.
    assert!(!data.get_full(), "lyrics on at startup");
    assert!(untouched(&scene), "lyrics looked up on Home");

    // Now playing on its cover, then with Related picked: still nothing looked up.
    scene.open("now-playing").expect("now playing");
    scene.settle();
    assert!(!data.get_full(), "Now playing opened on the lyrics");
    assert!(
        untouched(&scene),
        "lyrics looked up with only the cover shown"
    );
    let np = scene.ui.global::<NowPlayingData>();
    np.set_tab(1);
    np.invoke_tab_selected(1);
    scene.settle();
    assert!(untouched(&scene), "lyrics looked up with Related shown");
    np.set_tab(0);
    np.invoke_tab_selected(0);
    scene.ctx.back();
    scene.settle();
    assert_eq!(scene.ctx.current_page(), Page::Home);

    // The bar's microphone, from Home: Now playing opens in lyrics mode, and they load.
    click(&scene, bar_lyrics(&scene));
    assert_eq!(
        scene.ctx.current_page(),
        Page::NowPlaying,
        "the bar's Lyrics didn't open Now playing"
    );
    assert!(data.get_full(), "Now playing didn't open on the lyrics");
    assert_eq!(
        data.get_state(),
        LyricsState::Synced,
        "the lyrics didn't load"
    );

    // The next song keeps the lyrics on.
    scene.play_track(false, 1).expect("next track");
    scene.settle();
    assert!(data.get_full(), "a new song turned the lyrics off");

    // Leaving Now playing and coming back by the bar's cover: still on.
    scene.ctx.back();
    scene.settle();
    assert!(data.get_full(), "leaving Now playing turned the lyrics off");
    // Off screen, a new song isn't looked up.
    data.set_state(LyricsState::Idle);
    scene.play_track(false, 2).expect("another track");
    assert!(
        untouched(&scene),
        "lyrics looked up while no lyrics view is shown"
    );
    scene.settle();
    scene.open("now-playing").expect("now playing");
    scene.settle();
    assert!(data.get_full(), "Now playing came back without the lyrics");
    assert_eq!(data.get_state(), LyricsState::Synced);

    // On Now playing, the bar's microphone turns them off again: the cover is back.
    click(&scene, bar_lyrics(&scene));
    assert_eq!(scene.ctx.current_page(), Page::NowPlaying);
    assert!(
        !data.get_full(),
        "the bar's Lyrics didn't turn the lyrics off"
    );
}

/// Counts pixels in `area` (`x0, y0, x1, y1`) that differ between two rendered frames.
fn diff_pixels(
    a: &image::RgbaImage,
    b: &image::RgbaImage,
    (x0, y0, x1, y1): (u32, u32, u32, u32),
) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| a.get_pixel(x, y) != b.get_pixel(x, y))
        .count()
}

/// Advances the frozen clock by `total_ms` in 16 ms frames (presenting each frame so timers
/// and Slint animations step deterministically).
fn advance_ms(scene: &Scene, total_ms: u64) {
    let w = scene.ui.window();
    for _ in 0..total_ms.div_ceil(16) {
        offscreen::advance(FRAME_60);
        scene.run_queued();
        offscreen::present(w).expect("present");
    }
}

/// Writes a fixture LRCLIB record with a 16 s instrumental gap spanning the fixture's start
/// position (`2:41` = 161 s): gap from 159 s to 175 s (lead-in at 173.8 s).
fn instrumental_fixture_lyrics() {
    let mut synced = String::from(
        "\
[02:35.00] Before the instrumental break begins\n\
[02:39.00]\n\
[02:55.00] Vocals return right on the beat\n\
[02:59.00] Another sung line right after\n\
[03:03.00] Carrying the chorus forward\n",
    );
    let mut plain = String::from(
        "\
Before the instrumental break begins\n\
\n\
Vocals return right on the beat\n\
Another sung line right after\n\
Carrying the chorus forward\n",
    );
    for i in 0..16u32 {
        let secs = 187 + i * 4;
        let text = format!("Verse line {} keeping the list scrollable", i + 1);
        synced.push_str(&format!("[{:02}:{:02}.00] {text}\n", secs / 60, secs % 60));
        plain.push_str(&text);
        plain.push('\n');
    }
    let record = serde_json::json!({
        "id": 99, "name": "Solo", "trackName": "Solo", "artistName": "Fixture",
        "albumName": "Fixture", "duration": 367.0, "instrumental": false,
        "plainLyrics": plain, "syncedLyrics": synced,
    });
    let file = own_home().join("lyrics-instrumental.json");
    std::fs::write(&file, record.to_string()).expect("lyrics file");
    // SAFETY: set before the scene starts any other thread.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURE_LYRICS", file) };
}

/// Writes a fixture LRCLIB record whose first line comes at 3:20, so the fixture's position
/// (`2:41`) is 39 s into its intro.
fn long_intro_fixture_lyrics() {
    let mut synced = String::new();
    let mut plain = String::new();
    for i in 0..20u32 {
        let secs = 200 + i * 4;
        let text = format!("Sung line {} after a long intro", i + 1);
        synced.push_str(&format!("[{:02}:{:02}.00] {text}\n", secs / 60, secs % 60));
        plain.push_str(&text);
        plain.push('\n');
    }
    let record = serde_json::json!({
        "id": 98, "name": "Intro", "trackName": "Intro", "artistName": "Fixture",
        "albumName": "Fixture", "duration": 367.0, "instrumental": false,
        "plainLyrics": plain, "syncedLyrics": synced,
    });
    let file = own_home().join("lyrics-intro.json");
    std::fs::write(&file, record.to_string()).expect("lyrics file");
    // SAFETY: set before the scene starts any other thread.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURE_LYRICS", file) };
}

/// A song's intro, however long, isn't an instrumental break: playing through it, the lines
/// show, none lit, as they do paused. They faded out there (2026-12-05: a song started again
/// from its start emptied the view for the 14 s before its first line).
#[test]
fn an_intro_shows_its_lines_none_lit() {
    long_intro_fixture_lyrics();
    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.sound(true).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();
    let data = scene.ui.global::<LyricsData>();
    data.invoke_toggle_view();
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    offscreen::freeze_clock();
    // Past the instrumental fade's 500 ms.
    advance_ms(&scene, 700);
    assert_eq!(data.get_current(), -1, "a line lit before the first one");
    let full_area = (420, 120, 820, 620);
    let playing = frame(&scene);
    let faded = data.get_instrumental();

    // Paused there: nothing fades, so the lines show as they should.
    scene.sound(false).expect("pause");
    advance_ms(&scene, 700);
    let paused = frame(&scene);
    let missing = diff_pixels(&playing, &paused, full_area);
    assert_eq!(
        missing, 0,
        "the intro's lines differ from paused ({missing} px)"
    );
    assert!(!faded, "the intro counts as a break");
}

/// A >= 10 s instrumental break fades synced lyrics out while playing, reveals them cleanly
/// (unblurred, no glow) on mouse movement, fades them back out after 2.5 s of rest, fades them
/// back in during lead-in before vocals return, and clears immediately with zero timers left
/// armed when paused. Verified in both the full Now Playing view and the side-panel Lyrics tab.
#[test]
fn instrumental_break_fades_out_reveals_on_mouse_move_and_clears_on_pause() {
    instrumental_fixture_lyrics();
    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.sound(true).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();

    let data = scene.ui.global::<LyricsData>();
    let np = scene.ui.global::<NowPlayingData>();
    let w = scene.ui.window();

    // Freeze the clock right after opening the full lyrics view at 161 s (inside the 159..175 s
    // instrumental break), with glow & DoF effects enabled.
    data.set_effects(true);
    data.invoke_toggle_view();
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(
        data.get_instrumental(),
        "16 s instrumental gap did not set LyricsData.instrumental"
    );
    assert_eq!(
        data.get_next_peek().as_str(),
        "Vocals return right on the beat",
        "instrumental overlay did not populate the upcoming vocal line"
    );
    assert_eq!(
        data.get_next_peek_index(),
        2,
        "instrumental overlay did not point to the next vocal line index"
    );
    offscreen::freeze_clock();
    // Let the lyrics toggle and 500 ms instrumental fade-out settle.
    advance_ms(&scene, 700);
    assert!(
        !w.has_active_animations(),
        "animations still running after instrumental fade-out settled"
    );

    // Full view lyrics column (x ~ 420..820, y ~ 120..620 at 1280x800).
    let full_area = (420, 120, 820, 620);
    let faded_out = frame(&scene);

    // Move the pointer inside the lyrics column: lyrics smoothly fade back in.
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(560.0, 220.0),
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(566.0, 220.0),
    });
    advance_ms(&scene, 300);
    let revealed_effects_on = frame(&scene);
    let shown_px = diff_pixels(&faded_out, &revealed_effects_on, full_area);
    assert!(
        shown_px > 500,
        "moving pointer during instrumental break did not reveal lyrics ({shown_px} px)"
    );

    // While revealed during an instrumental break, no DoF blur or glow should be applied:
    // toggling `effects` off and back on must produce pixel-identical lyrics.
    data.set_effects(false);
    advance_ms(&scene, 300);
    let revealed_effects_off = frame(&scene);
    assert_eq!(
        diff_pixels(&revealed_effects_on, &revealed_effects_off, full_area),
        0,
        "lyrics were blurred or glowing while revealed during an instrumental break"
    );
    data.set_effects(true);
    advance_ms(&scene, 300);

    // Rest the pointer for > 2.5 s + 500 ms fade-out: lyrics fade back out cleanly.
    advance_ms(&scene, 3200);
    let faded_again = frame(&scene);
    assert_eq!(
        diff_pixels(&faded_out, &faded_again, full_area),
        0,
        "lyrics did not fade back out after pointer rested for 2.5 s"
    );
    assert!(
        !w.has_active_animations(),
        "animations still running after peek-hide fade-out"
    );

    // Advance into the 1.2 s lead-in before 175 s. The position ran in real time until the
    // clock froze, so on a busy machine it starts later than 161 s: step until the fade lifts
    // (at 173.8 s) instead of counting from an assumed start, then let the lines fade in.
    let mut waited = 0;
    while data.get_instrumental() && waited < 14_000 {
        advance_ms(&scene, 100);
        waited += 100;
    }
    advance_ms(&scene, 500);
    assert!(
        !data.get_instrumental(),
        "lyrics did not leave instrumental fade during lead-in before vocals"
    );
    assert!(
        data.get_instrumental_gap(),
        "lead-in did not keep instrumental_gap active before next line"
    );
    let lead_in = frame(&scene);
    assert!(
        diff_pixels(&faded_out, &lead_in, full_area) > 500,
        "lyrics did not fade back in before vocals resumed"
    );

    // Advance past 175 s so line 2 ("Vocals return right on the beat") begins.
    advance_ms(&scene, 1400);
    assert_eq!(data.get_current(), 2, "vocals did not advance to line 2");
    assert!(!data.get_instrumental());
    assert!(!data.get_instrumental_gap());

    // Active line with effects enabled should render glow / DoF cleanly in both dark and light
    // themes (differing from `effects = false`), while `current < 0` (pre-first-line intro even
    // when < 10 s) must have zero blur and zero glow.
    w.dispatch_event(WindowEvent::PointerExited);
    advance_ms(&scene, 350);
    let active_dark_on = frame(&scene);
    data.set_effects(false);
    advance_ms(&scene, 350);
    let active_dark_off = frame(&scene);
    assert!(
        diff_pixels(&active_dark_on, &active_dark_off, full_area) > 200,
        "effects had no visible glow/DoF on active line in dark theme"
    );
    scene.theme(false);
    data.set_effects(true);
    advance_ms(&scene, 400);
    let active_light_on = frame(&scene);
    data.set_effects(false);
    advance_ms(&scene, 350);
    let active_light_off = frame(&scene);
    assert!(
        diff_pixels(&active_light_on, &active_light_off, full_area) > 200,
        "effects had no visible glow/DoF on active line in light theme"
    );
    scene.theme(true);
    data.set_effects(true);
    advance_ms(&scene, 400);

    // Pre-first-line (`current = -1`, non-instrumental) must have zero blur or glow.
    data.set_current(-1);
    advance_ms(&scene, 600);
    assert!(
        !w.has_active_animations(),
        "animations still running after settling pre-first-line state"
    );
    let intro_on = frame(&scene);
    data.set_effects(false);
    advance_ms(&scene, 350);
    let intro_off = frame(&scene);
    assert_eq!(
        diff_pixels(&intro_on, &intro_off, full_area),
        0,
        "pre-first-line lyrics (current < 0) were blurred or glowing"
    );
    data.set_effects(true);
    advance_ms(&scene, 350);

    // Pause during the instrumental break (`sound(false)` resets position to 161 s, paused):
    // `instrumental` clears immediately, lyrics stay visible, and zero timers remain armed.
    scene.sound(true).expect("resume inside solo");
    advance_ms(&scene, 700);
    assert!(
        data.get_instrumental(),
        "expected instrumental break at 161 s"
    );
    // Mouse wheel scroll while faded out must pass through to `Flickable` and reveal lyrics.
    w.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(560.0, 220.0),
        delta_x: 0.0,
        delta_y: -40.0,
    });
    advance_ms(&scene, 550);
    let scrolled_frame = frame(&scene);
    assert!(
        diff_pixels(&faded_out, &scrolled_frame, full_area) > 500,
        "mouse wheel scrolling while faded out did not reveal lyrics"
    );
    // Let the 5 s manual-scroll hold expire so auto-follow hides lyrics again, then test click
    // to seek while peeking (pointer handling must not block clicking a lyric line).
    // The line is found by its label: the column sits higher or lower with each system's top row.
    advance_ms(&scene, 5600);
    let vocals = support::label::centre(&scene, "Vocals return right on the beat");
    w.dispatch_event(WindowEvent::PointerMoved { position: vocals });
    advance_ms(&scene, 250);
    support::click(&scene, vocals);
    advance_ms(&scene, 100);
    assert!(
        !data.get_instrumental(),
        "clicking a lyric line while peeking did not seek out of the instrumental break"
    );

    // Return to the solo, move pointer to start peek-hide, then pause: `instrumental` clears
    // immediately and stops the peek-hide timer so zero timers remain armed while paused.
    scene
        .sound(true)
        .expect("resume inside solo for pause check");
    advance_ms(&scene, 700);
    assert!(
        data.get_instrumental(),
        "expected instrumental break at 161 s"
    );
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(580.0, 240.0),
    });
    advance_ms(&scene, 100);
    w.dispatch_event(WindowEvent::PointerExited);
    scene.sound(false).expect("pause");
    assert!(
        !data.get_instrumental(),
        "pausing during an instrumental break did not clear instrumental"
    );
    advance_ms(&scene, 700);
    let paused_frame = frame(&scene);
    assert!(
        diff_pixels(&faded_out, &paused_frame, full_area) > 500,
        "lyrics stayed hidden after pausing"
    );
    assert!(
        !w.has_active_animations(),
        "animations still running while paused"
    );
    // Let any transient UI timers settle, then assert zero timers are left armed while paused.
    advance_ms(&scene, 100);
    assert_eq!(
        slint::platform::duration_until_next_timer_update(),
        None,
        "timers stayed armed while paused during an instrumental break"
    );

    // Side-panel Lyrics tab consistency: close full view, switch to Lyrics tab, play in solo.
    // Resuming from pause holds the instrumental fade-out for the 3 s grace window, then fades.
    data.invoke_toggle_view();
    advance_ms(&scene, 400);
    np.set_tab(2);
    np.invoke_tab_selected(2);
    advance_ms(&scene, 32);
    scene.sound(true).expect("play in solo on side tab");
    advance_ms(&scene, 700);
    assert!(
        !data.get_instrumental(),
        "resuming from pause inside a solo should hold fade-out during the 3 s grace window"
    );
    advance_ms(&scene, 3000);
    assert!(
        data.get_instrumental(),
        "instrumental fade-out should engage once the 3 s resume grace expires"
    );
    let side_area = (920, 140, 1240, 620);
    let side_faded = frame(&scene);
    // Pointer move inside the side tab reveals its lyrics, then resting hides them again.
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(1050.0, 220.0),
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(1058.0, 220.0),
    });
    advance_ms(&scene, 300);
    let side_revealed = frame(&scene);
    assert!(
        diff_pixels(&side_faded, &side_revealed, side_area) > 200,
        "side-panel Lyrics tab did not reveal on pointer move"
    );
    advance_ms(&scene, 3200);
    let side_faded_again = frame(&scene);
    assert_eq!(
        diff_pixels(&side_faded, &side_faded_again, side_area),
        0,
        "side-panel Lyrics tab did not fade back out after pointer rest"
    );
}

/// The full view open and playing at 4K 150 %, frosted glass and Lyrics glow and depth on, the
/// lines moved on a few times: a frame repaints what moves (the seek line, the playing mark in
/// Up next's current row), never more than 1 % of the window. Two leaks (2026-12-03): the Up
/// next card's glass kept a blur element at radius 0 on Now playing, and Slint repaints all of
/// a blur element when anything under it changes, so each step of the playing mark repainted
/// the whole card (13.6 % of the window); and a line that had been the one playing and was
/// then blurred kept repainting every frame (vendored renderer, change 66), 2.8 % for two.
#[test]
fn the_playing_full_view_repaints_only_what_moves() {
    let scene = crate::lyrics_frames::scene();
    scene.ui.global::<Theme>().set_frosted(true);
    let data = scene.ui.global::<LyricsData>();
    data.set_effects(true);
    data.invoke_toggle_view();
    support::idle(&scene, 400);
    assert!(data.get_shown(), "the full view didn't open");
    for line in 20..23 {
        data.set_current(line);
        support::idle(&scene, 200);
    }
    let player = scene.ui.global::<Player>();
    let window = 3840.0 * 2160.0;
    // A second of frames, the seek line moved on in each (the bar's clock does ~30 a second).
    let shares: Vec<f64> = (0..240)
        .map(|_| {
            let at = player.get_position_s() + 0.03;
            player.set_position_s(at);
            player.set_line_s(at);
            support::step(&scene).damaged as f64 / window * 100.0
        })
        .collect();
    let worst = shares.iter().copied().fold(0.0, f64::max);
    println!(
        "playing full view: median {:.3} %, worst {worst:.3} % of the window repainted a frame",
        support::quantile(&shares, 0.5)
    );
    assert!(
        worst < 1.0,
        "a frame of the playing full view repainted {worst:.2} % of the window"
    );
}

/// Slow-motion verification of lyric transitions with `effects = true`: advancing `current`
/// by 1 line must evolve smoothly across early (32-96 ms), middle (128-224 ms), and late
/// (256-384 ms, past the 220 ms DoF blur) frames on both the leaving and entering lines without
/// snapping; consecutive line steps restart the glide timer cleanly; returning `current` to `-1`
/// scrolls back to the top; seeking while paused updates lyrics immediately; and `Idle + has-track`
/// renders the skeleton instead of a blank panel.
#[test]
fn slow_motion_transitions_seek_while_paused_intro_reset_and_idle_skeleton() {
    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.sound(false).expect("player paused");
    scene.open("now-playing").expect("now playing");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();

    let data = scene.ui.global::<LyricsData>();
    let player = scene.ui.global::<Player>();
    let w = scene.ui.window();
    data.set_effects(true);
    data.invoke_toggle_view();
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    offscreen::freeze_clock();

    // 1. Paused seek via the player bar's seek callback updates `LyricsData.current` immediately.
    let before_seek = data.get_current();
    assert!(
        before_seek > 5,
        "fixture starts mid-song (line {before_seek})"
    );
    player.invoke_seek(0.0);
    scene.run_queued();
    assert_eq!(
        data.get_current(),
        -1,
        "seeking to 0:00 while paused did not update LyricsData.current to -1"
    );

    // 2. Returning `current` to -1 from mid-song scrolls the viewport back to the top.
    let lines = featherplay::lyrics::synced_lines();
    let first_text = lines
        .iter()
        .find(|l| !l.text.trim().is_empty())
        .expect("first line")
        .text
        .clone();
    let second_text = lines
        .iter()
        .filter(|l| !l.text.trim().is_empty())
        .nth(1)
        .expect("second line")
        .text
        .clone();
    advance_ms(&scene, 600);
    let top_y_at_start = support::label::rects(&scene, &first_text)
        .into_iter()
        .next()
        .expect("first line rect at start")
        .origin
        .y;
    data.set_current(15);
    advance_ms(&scene, 700);
    let mid_first = support::label::rects(&scene, &first_text)
        .into_iter()
        .next();
    assert!(
        mid_first.is_none_or(|r| r.origin.y < top_y_at_start - 100.0),
        "viewport did not scroll down for line 15 ({mid_first:?} vs {top_y_at_start})"
    );
    data.set_current(-1);
    advance_ms(&scene, 700);
    let top_y_after_restart = support::label::rects(&scene, &first_text)
        .into_iter()
        .next()
        .expect("first line rect after restart")
        .origin
        .y;
    assert!(
        (top_y_after_restart - top_y_at_start).abs() < 4.0,
        "setting current = -1 left viewport stranded at y={top_y_after_restart} (expected ~{top_y_at_start})"
    );

    // 3. Slow-motion line transition (line 0 -> line 1, no scroll movement at top of list):
    // both leaving and entering lines must progress smoothly across early, middle, and late
    // frames (catching 0.5 px blur cutoff snaps and hollow-pass freezes after 220 ms).
    let first_idx = lines
        .iter()
        .position(|l| l.text == first_text)
        .expect("first idx") as i32;
    let second_idx = lines
        .iter()
        .position(|l| l.text == second_text)
        .expect("second idx") as i32;
    data.set_current(first_idx);
    advance_ms(&scene, 650);
    assert!(
        !w.has_active_animations(),
        "animations still running before transition"
    );
    let rect_box = |text: &str| -> (u32, u32, u32, u32) {
        let r = support::label::rects(&scene, text)
            .into_iter()
            .next()
            .expect("line rect");
        (
            (r.origin.x - 16.0).max(0.0) as u32,
            (r.origin.y - 16.0).max(0.0) as u32,
            ((r.origin.x + r.size.width + 16.0) as u32).min(W),
            ((r.origin.y + r.size.height + 16.0) as u32).min(H),
        )
    };
    let leaving_box = rect_box(&first_text);
    let entering_box = rect_box(&second_text);

    data.set_current(second_idx);
    scene.run_queued();
    let mut prev = frame(&scene);
    let mut leaving_diffs = Vec::new();
    let mut entering_diffs = Vec::new();
    for step_idx in 1..=14 {
        advance_ms(&scene, 32);
        let cur = frame(&scene);
        let ld = diff_pixels(&prev, &cur, leaving_box);
        let ed = diff_pixels(&prev, &cur, entering_box);
        leaving_diffs.push((step_idx * 32, ld));
        entering_diffs.push((step_idx * 32, ed));
        prev = cur;
    }
    let window_sum = |diffs: &[(i32, usize)], lo: i32, hi: i32| -> usize {
        diffs
            .iter()
            .filter(|&&(t, _)| t >= lo && t <= hi)
            .map(|&(_, d)| d)
            .sum()
    };
    for (name, diffs) in [("leaving", &leaving_diffs), ("entering", &entering_diffs)] {
        assert!(
            window_sum(diffs, 32, 96) > 50,
            "{name} line did not animate in early frames (32..96 ms): {diffs:?}"
        );
        assert!(
            window_sum(diffs, 128, 224) > 50,
            "{name} line did not animate in middle frames (128..224 ms): {diffs:?}"
        );
        assert!(
            window_sum(diffs, 256, 384) > 50,
            "{name} line froze in late frames (256..384 ms, past 220 ms DoF): {diffs:?}"
        );
    }

    // 4. Consecutive line glides restart `glide-end`: stepping at 0 ms and again at 256 ms
    // keeps animations alive past the original 520 ms deadline (e.g. at 576 ms).
    data.set_current(14);
    advance_ms(&scene, 700);
    data.set_current(15);
    advance_ms(&scene, 256);
    data.set_current(16);
    advance_ms(&scene, 320); // 576 ms after line 15, 320 ms after line 16 (< 520 ms)
    assert!(
        w.has_active_animations(),
        "consecutive glide snapped early at original 520 ms timer instead of restarting"
    );
    advance_ms(&scene, 400);

    // 5. `Idle + has-track` draws the skeleton, as `Loading` does, rather than a blank pane.
    // The blank pane to compare with: the same view with no line, no credit and no skeleton.
    let full_area = (420, 120, 820, 500);
    data.set_credit("".into());
    data.set_lines(ModelRc::default());
    advance_ms(&scene, 32);
    let blank_frame = frame(&scene);
    // Past the skeleton's delay (`t-skeleton-delay`) and its fade in.
    data.set_state(LyricsState::Idle);
    advance_ms(&scene, 400);
    let idle_frame = frame(&scene);
    // `held` keeps the full view open through the lookup.
    data.set_state(LyricsState::Loading);
    advance_ms(&scene, 400);
    let loading_frame = frame(&scene);
    let idle_bars = diff_pixels(&blank_frame, &idle_frame, full_area);
    let loading_bars = diff_pixels(&blank_frame, &loading_frame, full_area);
    assert!(
        idle_bars > 2000 && loading_bars > 2000,
        "Idle + has-track drew {idle_bars} px of skeleton over the blank pane, Loading {loading_bars} px"
    );
}

/// In the side tab, "Timed by line" keeps its room in the card's top row from the moment it
/// may come, while Lyrictified and Unison may still answer: once they have, with no timing by
/// the word, it fades in and the lines stay where they are.
#[test]
fn the_side_cards_status_never_moves_the_lines() {
    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.sound(false).expect("player paused");
    scene.open("now-playing").expect("now playing");
    scene.ui.show().expect("show");
    scene.settle();
    let data = scene.ui.global::<LyricsData>();
    let np = scene.ui.global::<NowPlayingData>();
    np.set_tab(2);
    np.invoke_tab_selected(2);
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    offscreen::freeze_clock();

    data.set_word_timed(true);
    data.set_words_pending(true);
    advance_ms(&scene, 600);
    let lines = featherplay::lyrics::synced_lines();
    let current = usize::try_from(data.get_current()).expect("a line plays at 2:41");
    let text = lines[current].text.trim().to_owned();
    // In the side tab, right of the stage (the full view, out of sight, keeps its lines too).
    let at = |what: &str| {
        support::label::rects(&scene, &text)
            .into_iter()
            .filter(|r| r.origin.x > W as f32 * 0.6)
            .map(|r| r.origin.y)
            .next()
            .unwrap_or_else(|| panic!("{what}: the side tab doesn't show the line playing"))
    };
    let pending = at("pending");
    assert!(!support::label::shows(&scene, "Timed by line"));

    data.set_words_pending(false);
    advance_ms(&scene, 600);
    assert!(data.get_timed_by_line());
    assert!(support::label::shows(&scene, "Timed by line"));
    assert_eq!(
        at("answered"),
        pending,
        "the lines moved when the status came"
    );
}
