//! Translations end to end. Offscreen (no window is shown), the test language (`qps-ploc`,
//! every string in brackets) translates a rendered page and a toast the Rust side shows, and
//! English comes back on the spot. Release builds don't bundle the test language (`build.rs`),
//! so these tests are debug-only. The static `.pot`/`.po`/marker checks live in
//! `src/language.rs`.

use featherplay::language;
use featherplay::snapshot::Scene;
use featherplay::ui::{Player, SettingsData, Toast};
use slint::{ComponentHandle, Model};

use crate::support::label;

/// Whether an element of the window has `text` as its accessible label, as a `Text` does
/// its text.
fn shows(scene: &Scene, text: &str) -> bool {
    !label::any_where(scene, |_, l| l == text).is_empty()
}

#[test]
#[cfg_attr(not(debug_assertions), ignore)]
fn the_test_language_translates_a_rendered_page_and_english_comes_back_on_the_spot() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("home").expect("home");
    scene.settle();
    language::apply(language::PSEUDO);
    scene.settle();
    assert_eq!(
        (shows(&scene, "[Settings]"), shows(&scene, "Settings")),
        (true, false),
        "the test language: [Settings], not Settings"
    );
    language::apply("en");
    scene.settle();
    assert_eq!(
        (shows(&scene, "Settings"), shows(&scene, "[Settings]")),
        (true, false),
        "English again: Settings, not [Settings]"
    );
}

#[test]
#[cfg_attr(not(debug_assertions), ignore)]
fn the_test_language_translates_a_toast_from_rust() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();
    language::apply(language::PSEUDO);
    scene.ui.global::<Player>().invoke_not_for_me();
    let toast = scene.ui.global::<Toast>();
    assert_eq!(
        (toast.get_text().as_str(), toast.get_action().as_str()),
        ("[Marked as not for me]", "[Undo]")
    );
}

/// Picking a language in Settings applies it, to the page and to the texts Rust filled in.
#[test]
#[cfg_attr(not(debug_assertions), ignore)]
fn picking_a_language_in_settings_applies_it_to_the_texts_rust_filled_in_too() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("settings").expect("settings");
    scene.settle();
    let data = scene.ui.global::<SettingsData>();
    // The page lists the choices in this order (`settings/window.rs`).
    let at = language::choices(true)
        .iter()
        .position(|c| c.code == language::PSEUDO)
        .expect("the test language is listed in debug builds");
    data.invoke_pick_language(at as i32);
    scene.settle();
    assert_eq!(
        (data.get_language(), shows(&scene, "[Settings]")),
        (at as i32, true)
    );
    assert_eq!(
        data.get_language_names()
            .row_data(0)
            .unwrap_or_default()
            .as_str(),
        "[System (English)]",
        "a text Rust filled in"
    );
    assert_eq!(
        data.get_offer_languages(),
        language::bundled().iter().any(|c| *c != language::PSEUDO),
        "the row shows for a real language, never for the test language alone"
    );
}

/// The start-up path (`language::for_setting`): `FEATHERPLAY_LANGUAGE` shows the test
/// language whatever the setting and the system's languages; System alone never picks it.
#[test]
#[cfg_attr(not(debug_assertions), ignore)]
fn the_variable_shows_the_test_language_at_start_up() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("home").expect("home");
    scene.settle();
    let system = [language::PSEUDO.to_string()];
    let bundled = language::bundled();
    assert_eq!(
        language::choose(language::SYSTEM, None, &system, &bundled),
        ""
    );
    language::apply(&language::choose(
        language::SYSTEM,
        Some(language::PSEUDO),
        &system,
        &bundled,
    ));
    scene.settle();
    assert_eq!(
        (shows(&scene, "[Settings]"), shows(&scene, "Settings")),
        (true, false)
    );
}
