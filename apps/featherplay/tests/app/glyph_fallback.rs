//! Titles in other scripts and in styled Unicode find a font, on the offscreen platform (no
//! window is shown): Now playing, the bar and Up next draw them without one `.notdef` box.
//! The users' examples (2026-11-01) were Mathematical Alphanumeric Symbols, which no font in
//! the text's family list has, and Japanese with fullwidth brackets. Since 2026-11-08 the
//! styled letters are shown as plain ones (`text::plain`). Drawing them doesn't copy the
//! fallback fonts into private memory.

use std::sync::atomic::Ordering;

use featherplay::snapshot::{SCRIPT_TITLES, Scene};
use featherplay::ui::{Frame, Player, QueueData};
use featherplay_core::text::plain;
use i_slint_renderer_skia::NOTDEF_GLYPHS;
use slint::{ComponentHandle, Model};

/// One test: the platform can be installed once per process.
#[test]
fn titles_in_other_scripts_draw_no_notdef_boxes() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play_titled(SCRIPT_TITLES).expect("play");
    scene.open("now-playing-scripts").expect("now playing");
    scene.ui.global::<Frame>().set_queue_open(true);
    scene.settle();

    // The titles are the ones on screen, styled letters plain: the first plays (the bar and
    // Now playing), the rest are Up next.
    let (styled, artist) = SCRIPT_TITLES[0];
    let player = scene.ui.global::<Player>();
    assert_ne!(player.get_title(), styled, "styled letters on screen");
    assert_eq!(player.get_title(), plain(styled));
    assert_eq!(player.get_artist(), plain(artist));
    let queue = scene.ui.global::<QueueData>();
    assert_eq!(queue.get_current().title, plain(styled));
    let upcoming: Vec<_> = queue.get_upcoming().iter().map(|r| r.title).collect();
    for (title, _) in &SCRIPT_TITLES[1..] {
        assert!(
            upcoming.iter().any(|t| t == title),
            "{title} is not in Up next"
        );
    }

    let before = NOTDEF_GLYPHS.load(Ordering::Relaxed);
    let private_before = crate::support::private_mb();
    let shot = scene.ui.window().take_snapshot().expect("render");
    let grew = crate::support::private_mb() - private_before;
    let boxes = NOTDEF_GLYPHS.load(Ordering::Relaxed) - before;
    // To look at: which fallback font drew each script (CI's Linux job keeps it).
    crate::support::pixels::save("scripts", &shot);
    assert_eq!(boxes, 0, "{boxes} glyphs drew as .notdef boxes");
    // The fallback fonts are read where the font files are mapped, not copied into private
    // memory (Slint 1.19 does it; on 1.18 the vendored renderer's change 20 did): 12 MB on
    // Windows with the frame, 109 MB when each font was copied (2026-11-13). On macOS Skia's
    // font manager is CoreText's, which builds structures of its own for each font it's
    // handed (fontique maps the files there too): 60-63 MB for these scripts' fallbacks
    // (PingFang, Hiragino, Apple SD Gothic Neo; macOS 15, 2026-11-29). A copy of each font
    // would add their whole size on top.
    let limit = if cfg!(target_os = "macos") {
        80.0
    } else {
        40.0
    };
    assert!(
        grew < limit,
        "private memory grew {grew:.1} MB drawing the scripts"
    );
}
