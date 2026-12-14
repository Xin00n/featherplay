//! The credit under the lines moves with the last line through a glide, in the side tab and
//! in Now playing's full view, forward and back: it is the last child of the lines' layout, so
//! it rides the scroller directly unless it lags as the lines do. Read frame by frame on the
//! frozen clock (16 ms frames), the drawn y of the credit and of the last line's text from the
//! accessibility tree: their shifts must agree within a pixel for the whole glide, and settle
//! at 0. Also: a wheel scroll stays direct, and with motion off nothing glides.
//!
//! With `LYRICS_CREDIT_SHOTS=<dir>` it saves the worst frame of each glide (and the side tab
//! and full view, dark and light, at rest) as PNGs.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{LyricsData, NowPlayingData, Theme};
use i_slint_core::items::AccessibleRole;
use slint::{ComponentHandle, Model};

use crate::support::{self, FRAME_60, label};

const W: u32 = 1280;
const H: u32 = 800;

/// A box in window coordinates: x0, y0, x1, y1.
type Area = (f32, f32, f32, f32);

/// The full view's lyrics column (now_playing.slint's `fl-*`), inside the edges' fades.
fn full_column(t: &Theme) -> Area {
    let side = if W as f32 >= t.get_wide_min() {
        t.get_nowplaying_side_w()
    } else {
        t.get_panel_w()
    };
    let stage = W as f32 - side;
    let pad = t.get_page_pad();
    let cover = (stage * 0.2).clamp(160.0, 280.0);
    let lyrics_w = (stage - 2.0 * pad - cover - t.get_s9()).min(720.0);
    let x = pad.max((stage - cover - t.get_s9() - lyrics_w) / 2.0);
    let lyrics_x = x + cover + t.get_s9();
    let edge = t.get_lyric_edge();
    let drop = if cfg!(windows) { -16.0 } else { 0.0 };
    (
        lyrics_x,
        72.0 + drop + edge,
        lyrics_x + lyrics_w,
        H as f32 - t.get_bar_clear() - edge,
    )
}

/// The side tab's card (`SideTabs` puts the view 64 px down; the card is `s4` in), inside the
/// edges' fades.
fn side_card(t: &Theme) -> Area {
    let side = t.get_nowplaying_side_w();
    let x0 = W as f32 - side + t.get_s4();
    let edge = t.get_lyric_edge();
    (
        x0,
        64.0 + t.get_panel_top() + edge,
        W as f32 - t.get_s4(),
        H as f32 - t.get_bar_clear() - t.get_s2() - edge,
    )
}

fn inside(r: &label::LogicalRect, (x0, y0, x1, y1): Area) -> bool {
    let c = r.center();
    c.x >= x0 && c.x <= x1 && c.y >= y0 && c.y <= y1
}

/// The top of the bottom-most drawn text `text` in `area`: the item's geometry, so a look drawn
/// off its layout slot is where it is drawn.
fn text_y(scene: &Scene, text: &str, area: Area) -> f32 {
    label::shown_where(scene, |item, l| {
        l == text && item.accessible_role() == AccessibleRole::Text
    })
    .into_iter()
    .map(|item| label::rect(&item))
    .filter(|r| inside(r, area))
    .map(|r| r.min_y())
    .reduce(f32::max)
    .unwrap_or_else(|| panic!("no drawn text {text:?} in {area:?}"))
}

/// The layout slot's top of the line whose accessible label is `text` (its root button).
fn line_slot_y(scene: &Scene, text: &str, area: Area) -> f32 {
    label::shown_where(scene, |item, l| {
        l == text && item.accessible_role() == AccessibleRole::Button
    })
    .into_iter()
    .map(|item| label::rect(&item))
    .filter(|r| inside(r, area))
    .map(|r| r.min_y())
    .reduce(f32::max)
    .unwrap_or_else(|| panic!("no line {text:?} in {area:?}"))
}

fn save(scene: &Scene, name: &str) {
    let Some(dir) = std::env::var_os("LYRICS_CREDIT_SHOTS") else {
        return;
    };
    let px = offscreen::shown(scene.ui.window()).expect("shown");
    let img =
        image::RgbaImage::from_raw(px.width(), px.height(), px.as_bytes().to_vec()).expect("image");
    img.save(std::path::Path::new(&dir).join(name))
        .expect("png");
}

/// One 60 Hz frame on the frozen clock.
fn step(scene: &Scene) {
    offscreen::advance(FRAME_60);
    scene.run_queued();
    offscreen::present(scene.ui.window()).expect("present");
}

/// Frames until nothing animates (at most 120: a glide and its stagger last 520 ms).
fn rest(scene: &Scene) {
    for _ in 0..120 {
        step(scene);
        if !scene.ui.window().has_active_animations() {
            return;
        }
    }
    panic!("animations never rested");
}

fn scene() -> Scene {
    support::long_lyrics();
    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();
    let np = scene.ui.global::<NowPlayingData>();
    np.set_tab(2);
    np.invoke_tab_selected(2);
    scene.settle();
    offscreen::freeze_clock();
    for _ in 0..60 {
        step(&scene);
    }
    let data = scene.ui.global::<LyricsData>();
    assert_eq!(data.get_state(), featherplay::ui::LyricsState::Synced);
    scene
}

/// The last line with text, and the credit: what the credit must move with.
fn last_line(data: &LyricsData) -> (usize, String) {
    let lines = data.get_lines();
    let mut last = lines.row_count() - 1;
    while last > 0 && lines.row_data(last).expect("line").is_empty() {
        last -= 1;
    }
    (last, lines.row_data(last).expect("line").to_string())
}

/// One line change, frame by frame: the drawn shifts of the credit and of the last line,
/// against where they rested.
fn glide(scene: &Scene, area: Area, from: i32, to: i32, shot: &str) -> (f32, f32) {
    let data = scene.ui.global::<LyricsData>();
    data.set_current(from);
    rest(scene);
    let (last, last_text) = last_line(&data);
    assert!(
        last as i32 - to >= 4,
        "line {last} is too near {to} to saturate"
    );
    let credit_text = data.get_credit().to_string();
    assert!(!credit_text.is_empty(), "no credit to measure");
    let (c0, l0) = (
        text_y(scene, &credit_text, area),
        text_y(scene, &last_text, area),
    );
    assert!(
        c0 > l0,
        "the credit is not under the last line: {c0} / {l0}"
    );
    // The credit has no accessible layout slot of its own; the last line's is the reference.
    // Their resting gap is fixed (the layout doesn't move in a glide), so how the gap changes
    // is the credit's lag minus the line's.
    let gap = c0 - l0;
    let slot = line_slot_y(scene, &last_text, area);
    let rest_gap = l0 - slot;

    data.set_current(to);
    let mut worst = 0.0f32;
    let mut moved = 0.0f32;
    for frame in 0..80 {
        step(scene);
        let (c, l) = (
            text_y(scene, &credit_text, area),
            text_y(scene, &last_text, area),
        );
        let apart = ((c - l) - gap).abs();
        moved = moved.max((l - line_slot_y(scene, &last_text, area) - rest_gap).abs());
        if apart > worst {
            worst = apart;
            save(scene, &format!("{shot}-{frame:02}-worst.png"));
        }
        assert!(
            apart <= 1.0,
            "{shot}, frame {frame}: the credit lags {apart:.1} px from the last line"
        );
        if !scene.ui.window().has_active_animations() {
            break;
        }
    }
    assert!(
        moved > 5.0,
        "{shot}: the lines never glided ({moved:.1} px)"
    );
    let (c, l) = (
        text_y(scene, &credit_text, area),
        text_y(scene, &last_text, area),
    );
    assert!(
        ((c - l) - gap).abs() <= 0.5,
        "{shot}: did not settle: the credit is {:.1} px off the last line",
        (c - l) - gap
    );
    (worst, moved)
}

fn on_view(view: &str, area: Area, base: i32, scene: &Scene, worst: &mut f32) {
    let (w, _) = glide(scene, area, base, base + 1, &format!("{view}-forward"));
    *worst = worst.max(w);
    let (w, _) = glide(scene, area, base + 1, base, &format!("{view}-back"));
    *worst = worst.max(w);
}

#[test]
fn the_credit_glides_with_the_last_line() {
    let scene = scene();
    let t = scene.ui.global::<Theme>();
    let data = scene.ui.global::<LyricsData>();
    let (last, _) = last_line(&data);
    let base = (last as i32 - 5).max(0);

    let mut worst = 0.0f32;
    // The side tab.
    on_view("side", side_card(&t), base, &scene, &mut worst);

    // Motion off: the line change lands at once and nothing moves after.
    let data = scene.ui.global::<LyricsData>();
    let area = side_card(&t);
    let (_, last_text) = last_line(&data);
    let credit_text = data.get_credit().to_string();
    data.set_current(base);
    rest(&scene);
    t.set_motion(false);
    rest(&scene);
    let (c0, l0) = (
        text_y(&scene, &credit_text, area),
        text_y(&scene, &last_text, area),
    );
    data.set_current(base + 1);
    step(&scene);
    let (c1, l1) = (
        text_y(&scene, &credit_text, area),
        text_y(&scene, &last_text, area),
    );
    assert!(
        ((c1 - c0) - (l1 - l0)).abs() <= 1.0,
        "motion off: the credit moved {:.1} px, the last line {:.1} px",
        c1 - c0,
        l1 - l0
    );
    for _ in 0..12 {
        step(&scene);
    }
    let (c2, l2) = (
        text_y(&scene, &credit_text, area),
        text_y(&scene, &last_text, area),
    );
    assert!(
        (c2 - c1).abs() <= 0.5 && (l2 - l1).abs() <= 0.5,
        "motion off: something moved after the line change (credit {:.1}, line {:.1})",
        c2 - c1,
        l2 - l1
    );
    t.set_motion(true);
    data.set_current(last as i32);
    rest(&scene);

    // A wheel scroll stays direct: the line's look sits on its layout slot every frame, and
    // the credit moves with it. On the last line the credit is well inside the view.
    let slot = line_slot_y(&scene, &last_text, area);
    let rest_gap = text_y(&scene, &last_text, area) - slot;
    let gap = text_y(&scene, &credit_text, area) - text_y(&scene, &last_text, area);
    let at = label::centre(&scene, &last_text);
    for frame in 0..24 {
        if frame % 8 == 0 {
            offscreen::wheel(scene.ui.window(), at, 1.0);
        }
        step(&scene);
        let shift =
            text_y(&scene, &last_text, area) - line_slot_y(&scene, &last_text, area) - rest_gap;
        assert!(
            shift.abs() <= 1.0,
            "wheel, frame {frame}: the line lagged {shift:.1} px"
        );
        let apart = text_y(&scene, &credit_text, area) - text_y(&scene, &last_text, area) - gap;
        assert!(
            apart.abs() <= 1.0,
            "wheel, frame {frame}: the credit is {apart:.1} px off the last line"
        );
    }
    rest(&scene);

    // Now playing's full view.
    data.set_full(true);
    rest(&scene);
    on_view("full", full_column(&t), base, &scene, &mut worst);

    // The snapshots: both views at rest, dark and light.
    data.set_full(false);
    for dark in [true, false] {
        scene.theme(dark);
        rest(&scene);
        let light = if dark { "dark" } else { "light" };
        save(&scene, &format!("side-{light}.png"));
        data.set_full(true);
        rest(&scene);
        save(&scene, &format!("full-{light}.png"));
        data.set_full(false);
        rest(&scene);
    }

    println!("worst credit/last-line mismatch: {worst:.2} px");
}
