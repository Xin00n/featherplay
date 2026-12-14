//! The lyrics fade where they used to pop. A song change: as the next song's lookup starts,
//! the lines of the song left fade out over `t-fast` (they were dropped in one frame); the
//! next song's lines fade in over `t-page` as they come (they appeared in one frame, over the
//! skeleton dropped in the same one). A translation or romanization fades in as it lands under
//! its line. Now playing's full view, motion on, the clock frozen; the test plays the lookup's
//! part. No window is shown.

use crate::support::{far, idle, label, scene_at, shown, step};
use featherplay::ui::{LyricDecoration, LyricsData, LyricsState};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

/// The pixels that are another colour altogether in `b` than in `a`: text come or gone.
fn changed(a: &image::RgbaImage, b: &image::RgbaImage) -> usize {
    a.pixels()
        .zip(b.pixels())
        .filter(|(p, q)| far(p.0, q.0))
        .count()
}

#[test]
fn a_song_change_fades_the_lines_out_and_in() {
    let scene = scene_at(1280, 800, 1.0, "now-playing", false);
    let data = scene.ui.global::<LyricsData>();
    data.invoke_toggle_view();
    idle(&scene, 150);
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(data.get_showing(), "the full view didn't open");
    let rest = shown(&scene);

    // The lookup starts: the lines are still there in its first frame, gone a moment later.
    data.set_state(LyricsState::Loading);
    step(&scene);
    let first = changed(&rest, &shown(&scene));
    idle(&scene, 60);
    let gone = changed(&rest, &shown(&scene));
    assert!(gone > 2000, "the lines didn't go ({gone} px changed)");
    assert!(
        first * 10 < gone,
        "the lines left dropped at once: {first} px changed in the first frame, {gone} once gone"
    );

    // The lines come: barely there in their first frame, then as they were.
    idle(&scene, 100);
    data.set_track_gen(data.get_track_gen() + 1);
    data.set_state(LyricsState::Synced);
    step(&scene);
    let coming = changed(&rest, &shown(&scene));
    idle(&scene, 150);
    let back = changed(&rest, &shown(&scene));
    assert!(
        coming > gone / 2,
        "the lines popped in: {coming} px off in their first frame, {gone} with none"
    );
    assert!(back * 10 < gone, "the lines didn't settle ({back} px off)");
}

/// The pixels inside `r` that are another colour altogether in `b` than in `a`.
fn changed_in(a: &image::RgbaImage, b: &image::RgbaImage, r: label::LogicalRect) -> usize {
    let (x0, y0) = (r.min_x().max(0.0) as u32, r.min_y().max(0.0) as u32);
    let x1 = (r.max_x() as u32).min(a.width());
    let y1 = (r.max_y() as u32).min(a.height());
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| far(a.get_pixel(x, y).0, b.get_pixel(x, y).0))
        .count()
}

/// A translation landing under a line fades in, where it appeared in one frame.
#[test]
fn a_translation_fades_in_as_it_lands() {
    let scene = scene_at(1280, 800, 1.0, "now-playing", false);
    let data = scene.ui.global::<LyricsData>();
    data.invoke_toggle_view();
    idle(&scene, 150);
    assert!(data.get_showing(), "the full view didn't open");
    let n = data.get_lines().row_count();
    let current = usize::try_from(data.get_current()).expect("a line playing");
    let rows: Vec<LyricDecoration> = (0..n)
        .map(|i| LyricDecoration {
            romanization: "".into(),
            translation: format!("Translated line {i}").into(),
        })
        .collect();
    data.set_translation_on(true);
    data.set_has_translation(true);
    data.set_decorations(ModelRc::new(VecModel::from(rows)));
    step(&scene);
    let first = shown(&scene);
    let name = format!("Translated line {current}");
    let r = label::rects(&scene, &name)[0];
    idle(&scene, 100);
    let rest = shown(&scene);
    let ink = changed_in(&first, &rest, r);
    assert!(
        ink > 50,
        "the translation showed in full in its first frame ({ink} px from its rest)"
    );
    idle(&scene, 10);
    assert_eq!(changed_in(&rest, &shown(&scene), r), 0, "it didn't settle");
}
