//! What the renderer keeps of the fonts once the window has shown nothing for a while, on the
//! offscreen platform with fixture data (no window is shown): the typefaces of the fallback
//! fonts a title in other scripts needed go once no text draws with them, and stay while one on
//! screen does, so the first frame after a restore needn't make them again (the vendored
//! renderer's change 69, `fonts::let_go`).

use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::support::{frames, scene_at, settle_in_frames};
use featherplay::{memory, offscreen};
use i_slint_renderer_skia::{NOTDEF_GLYPHS, font_cache_len};
use slint::ComponentHandle;

const SCRIPTS: &str = "月亮代表我的心 봄날 तुम ही हो 🔥";
const ARTISTS: &[&str] = &["邓丽君", "방탄소년단", "فيروز"];

/// Hidden for longer than what's kept for a quick restore, then shown again.
fn hidden_a_while(scene: &featherplay::snapshot::Scene) -> usize {
    let w = scene.ui.window();
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    scene.settle();
    offscreen::advance(memory::KEEP_FOR_RESTORE + Duration::from_secs(1));
    scene.settle();
    let kept = font_cache_len();
    w.set_minimized(false);
    memory::hidden(&scene.ctx, false);
    frames(w, 2, |_| {});
    kept
}

#[test]
fn fallback_fonts_go_once_no_text_draws_with_them_and_stay_while_one_does() {
    let scene = scene_at(1280, 800, 1.0, "now-playing", true);
    let w = scene.ui.window();
    let latin = font_cache_len();
    scene.play_credited(0, SCRIPTS, ARTISTS).expect("player");
    settle_in_frames(&scene);
    frames(w, 10, |_| {});
    let with_scripts = font_cache_len();
    assert!(with_scripts > latin, "the scripts took no fallback font");

    // On screen while hidden: kept, and drawn again without a box.
    let boxes = NOTDEF_GLYPHS.load(Ordering::Relaxed);
    assert_eq!(
        hidden_a_while(&scene),
        with_scripts,
        "a font on screen went"
    );
    assert_eq!(
        font_cache_len(),
        with_scripts,
        "the restore made a font again"
    );
    assert_eq!(
        NOTDEF_GLYPHS.load(Ordering::Relaxed),
        boxes,
        "boxes after the restore"
    );

    // Gone from the screen before the window hid: let go of, the UI's own fonts kept.
    scene
        .play_credited(0, "Around the World", &["Daft Punk"])
        .expect("player");
    settle_in_frames(&scene);
    frames(w, 10, |_| {});
    let kept = hidden_a_while(&scene);
    assert!(
        kept < with_scripts && kept >= latin,
        "{kept} typefaces kept: {latin} for Latin, {with_scripts} with the scripts"
    );

    // Needed again: made again from their files, without a box.
    scene.play_credited(0, SCRIPTS, ARTISTS).expect("player");
    settle_in_frames(&scene);
    frames(w, 10, |_| {});
    assert_eq!(font_cache_len(), with_scripts);
    assert_eq!(
        NOTDEF_GLYPHS.load(Ordering::Relaxed),
        boxes,
        "boxes after the fonts came back"
    );
}
