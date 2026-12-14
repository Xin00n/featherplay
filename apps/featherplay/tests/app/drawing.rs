//! What draws the window (Settings › Window › Performance): the chips pick the graphics card
//! or the processor; with the graphics card unusable a row says the processor draws, with
//! "Why?". The hidden-window restore hold is in `covers_kept.rs`.

use std::time::Duration;

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::SettingsData;
use i_slint_core::accessibility::AccessibilityAction;
use i_slint_core::items::AccessibleRole;
use slint::ComponentHandle;

use crate::support::label;

const FALLBACK: &str = "Drawing with the processor for now: the graphics card couldn't be used.";
const PROCESSOR: &str = "Drawing with the processor";

/// The elements labelled `name`, below the fold or not (the page isn't scrolled).
fn made(scene: &Scene, name: &str) -> usize {
    label::any_where(scene, |_, l| l == name).len()
}

/// The processor's status lines: "Drawing with the processor", with its name after a middle
/// dot where the machine says it.
fn processor_lines(scene: &Scene) -> usize {
    label::any_where(scene, |_, l| {
        l == PROCESSOR || l.starts_with(&format!("{PROCESSOR} · "))
    })
    .len()
}

/// Presses the chip or button labelled `name`, as a screen reader does.
fn press(scene: &Scene, name: &str) {
    let pressable = |role| matches!(role, AccessibleRole::Tab | AccessibleRole::Button);
    let items = label::any_where(scene, |i, l| l == name && pressable(i.accessible_role()));
    assert_eq!(items.len(), 1, "{name}");
    items[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
}

#[test]
fn the_chips_pick_what_draws_and_a_fallback_says_why() {
    let scene = Scene::new(1100, 900, true, false).expect("scene");
    scene.open("settings").expect("settings");
    scene.settle();
    // The Window section's rows are made a tick each after the page's first frame.
    offscreen::freeze_clock();
    for _ in 0..8 {
        scene.ui.window().take_snapshot().expect("snapshot");
        offscreen::advance(Duration::from_millis(2));
        scene.settle_once();
    }
    let data = scene.ui.global::<SettingsData>();
    if !cfg!(windows) {
        assert_eq!(
            made(&scene, "Draw with"),
            0,
            "Linux draws with the processor"
        );
        return;
    }
    assert!(data.get_processor_draws(), "the processor by default");
    assert_eq!(processor_lines(&scene), 1);
    press(&scene, "Graphics card");
    assert!(!data.get_processor_draws());

    // The status line says what the window's last surface drew with, as the renderer tells
    // it (`app::drawn_with`; offscreen nothing does): the card's name, trademark signs out.
    featherplay::app::drawn_with(Some("Intel(R) UHD Graphics 770"));
    scene.settle();
    assert_eq!(
        made(
            &scene,
            "Drawing with the graphics card · Intel UHD Graphics 770"
        ),
        1
    );
    featherplay::app::drawn_with(Some(""));
    scene.settle();
    assert_eq!(made(&scene, "Drawing with the graphics card"), 1);

    press(&scene, "Processor");
    assert!(data.get_processor_draws());
    featherplay::app::drawn_with(None);
    scene.settle();
    assert_eq!(processor_lines(&scene), 1);
    press(&scene, "Graphics card");
    assert!(!data.get_processor_draws());

    // The graphics card picked but unusable: the pick stays, the one line says the processor
    // draws for now, with "Why?".
    assert_eq!(made(&scene, FALLBACK), 0);
    data.set_drawing_fallback(true);
    scene.settle();
    assert_eq!(made(&scene, FALLBACK), 1);
    assert_eq!(processor_lines(&scene), 0, "one line, not two");
    press(&scene, "Why?");
    assert!(data.get_drawing_why());
    assert!(!label::any_where(&scene, |_, l| l.contains("Remote Desktop")).is_empty());
    // The processor picked: it draws by choice, and the line says so.
    press(&scene, "Processor");
    assert_eq!(made(&scene, FALLBACK), 0);
    assert_eq!(processor_lines(&scene), 1);
    assert!(label::any_where(&scene, |_, l| l.contains("Remote Desktop")).is_empty());
}

#[test]
fn switching_gpu_and_cpu_does_not_shift_draw_with() {
    if !cfg!(windows) {
        return;
    }
    let scene = Scene::new(1280, 6000, true, false).expect("scene");
    scene.open("settings").expect("settings");
    scene.settle();
    crate::support::settle_settings(&scene);
    let data = scene.ui.global::<SettingsData>();
    assert!(data.get_frosted_glass());
    assert!(data.get_lyrics_effects());

    for width in [1280u32, 1568u32] {
        crate::support::resize(scene.ui.window(), width, 6000);
        scene.settle();

        let draw_with_y = || {
            let items = label::any_where(&scene, |_, l| l == "Draw with");
            assert_eq!(items.len(), 1, "{width} px: Draw with row");
            label::rect(&items[0]).origin.y
        };

        featherplay::app::drawn_with(Some("NVIDIA GeForce RTX 4090"));
        scene.settle();
        let gpu_y = draw_with_y();
        assert_eq!(
            made(&scene, "Solid for now: needs graphics card drawing."),
            0
        );
        assert_eq!(made(&scene, "Off for now: needs graphics card drawing."), 0);

        press(&scene, "Processor");
        featherplay::app::drawn_with(None);
        scene.settle();
        assert_eq!(
            made(&scene, "Solid for now: needs graphics card drawing."),
            1
        );
        assert_eq!(made(&scene, "Off for now: needs graphics card drawing."), 1);
        let cpu_y = draw_with_y();
        assert!(
            (cpu_y - gpu_y).abs() < 0.5,
            "{width} px: Draw with shifted from {gpu_y} to {cpu_y} when switching GPU -> CPU"
        );

        press(&scene, "Graphics card");
        featherplay::app::drawn_with(Some("NVIDIA GeForce RTX 4090"));
        scene.settle();
        let gpu_y_again = draw_with_y();
        assert!(
            (gpu_y_again - gpu_y).abs() < 0.5,
            "{width} px: Draw with shifted from {gpu_y} to {gpu_y_again} when switching CPU -> GPU"
        );
    }
}
