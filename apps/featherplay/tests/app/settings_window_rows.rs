//! Settings › Window controls: Language as a dropdown menu (mouse and keyboard), Background
//! disabled while a colour theme is active (keeping the saved choice for Default), and the
//! whole Theme row opening and closing the theme gallery.

use featherplay::controller::{AccountAction, Action, Change};
use featherplay::snapshot::Scene;
use featherplay::ui::{ChoiceMenu, SettingId, SettingsData, Theme};
use featherplay_store::Backdrop;
use i_slint_core::accessibility::{AccessibilityAction, AccessibleStringProperty};
use i_slint_core::items::AccessibleRole;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, SharedString};

use crate::support::{self, label};

fn tap(scene: &Scene, key: Key) {
    let w = scene.ui.window();
    let text: SharedString = key.into();
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
    scene.settle();
}

/// Settings at 1920×1600, scrolled to its Window section with every section built.
fn window_settings() -> Scene {
    let scene = Scene::new(1920, 1600, true, false).expect("scene");
    scene.open("settings").expect("settings");
    scene.settle();
    support::settle_settings(&scene);
    label::press(&scene, "Window");
    scene.settle();
    scene.take_actions();
    scene
}

fn combobox(scene: &Scene, name: &str) -> (label::ItemRc, String) {
    let item = label::shown_where(scene, |item, l| {
        l == name && item.accessible_role() == AccessibleRole::Combobox
    })
    .into_iter()
    .next()
    .unwrap_or_else(|| panic!("no visible {name:?} combobox"));
    let value = item
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap_or_default()
        .to_string();
    (item, value)
}

fn tab(scene: &Scene, name: &str) -> label::ItemRc {
    label::shown_where(scene, |item, l| {
        l == name && item.accessible_role() == AccessibleRole::Tab
    })
    .into_iter()
    .next()
    .unwrap_or_else(|| panic!("no visible {name:?} tab"))
}

fn theme_expanded(scene: &Scene, name: &str) -> bool {
    let btn = label::shown_where(scene, |item, l| {
        l == name && item.accessible_role() == AccessibleRole::Button
    })
    .into_iter()
    .next()
    .unwrap_or_else(|| panic!("no visible {name:?} expander button"));
    btn.accessible_string_property(AccessibleStringProperty::Expanded)
        .as_deref()
        == Some("true")
}

#[test]
fn language_dropdown_picks_a_language_by_mouse_and_keyboard() {
    let scene = window_settings();
    let menu = scene.ui.global::<ChoiceMenu>();
    let data = scene.ui.global::<SettingsData>();
    assert!(
        data.get_offer_languages(),
        "bundled translations should offer the Language row"
    );

    // Starts on System (first choice).
    let (item, value) = combobox(&scene, "Language");
    assert!(
        value.starts_with("System ("),
        "expected System first, got {value:?}"
    );
    assert_eq!(data.get_language(), 0);

    // Mouse: click the dropdown, then click Português (Brasil) in the menu.
    let c = label::rect(&item).center();
    support::click(&scene, LogicalPosition::new(c.x, c.y));
    scene.settle();
    assert!(
        menu.get_open() && menu.get_setting() == SettingId::Language,
        "Language menu did not open"
    );
    let pt = label::shown_where(&scene, |item, l| {
        l == "Português (Brasil)" && item.accessible_role() == AccessibleRole::RadioButton
    })
    .into_iter()
    .next()
    .expect("Português (Brasil) choice");
    let pt_c = label::rect(&pt).center();
    support::click(&scene, LogicalPosition::new(pt_c.x, pt_c.y));
    scene.settle();
    assert!(!menu.get_open(), "picking a language should close the menu");
    assert_eq!(combobox(&scene, "Idioma").1, "Português (Brasil)");
    let saved: Vec<String> = scene
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::Account(AccountAction::Set(Change::Language(code))) => Some(code),
            _ => None,
        })
        .collect();
    assert_eq!(saved, ["pt-BR"]);

    // Keyboard: focus returned to the dropdown; Enter opens it, Up moves to English, Enter picks.
    tap(&scene, Key::Return);
    assert!(
        menu.get_open() && menu.get_setting() == SettingId::Language,
        "Enter should reopen the Language menu"
    );
    tap(&scene, Key::UpArrow);
    tap(&scene, Key::Return);
    assert!(!menu.get_open());
    assert_eq!(data.get_language(), 1);
    assert_eq!(combobox(&scene, "Language").1, "English");
    let saved: Vec<String> = scene
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::Account(AccountAction::Set(Change::Language(code))) => Some(code),
            _ => None,
        })
        .collect();
    assert_eq!(saved, ["en"]);
}

#[test]
fn background_control_ignores_clicks_under_a_theme_and_keeps_choice() {
    let scene = window_settings();
    let data = scene.ui.global::<SettingsData>();
    let theme = scene.ui.global::<Theme>();
    data.set_offer_backdrop(true);
    scene.settle();

    // Under Default theme, picking Mica works and is saved.
    let mica = tab(&scene, "Mica");
    let c = label::rect(&mica).center();
    support::click(&scene, LogicalPosition::new(c.x, c.y));
    scene.settle();
    assert_eq!(data.get_backdrop(), 1);
    assert_eq!(featherplay::pages::settings::backdrop(), Backdrop::Mica);

    // Enable a colour theme: Background stays on Mica and ignores clicks and accessible actions.
    label::press(&scene, "Theme: Default");
    label::press(&scene, "Nord");
    assert!(theme.get_themed());
    scene.take_actions();

    let solid = tab(&scene, "Solid");
    let solid_c = label::rect(&solid).center();
    support::click(&scene, LogicalPosition::new(solid_c.x, solid_c.y));
    scene.settle();
    solid.accessible_action(&AccessibilityAction::Default);
    scene.settle();

    let mica_alt = tab(&scene, "Mica Alt");
    let alt_c = label::rect(&mica_alt).center();
    support::click(&scene, LogicalPosition::new(alt_c.x, alt_c.y));
    scene.settle();

    assert_eq!(
        data.get_backdrop(),
        1,
        "Background should keep Mica selected under a theme"
    );
    assert_eq!(featherplay::pages::settings::backdrop(), Backdrop::Mica);
    let backdrop_changes: Vec<Backdrop> = scene
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::Account(AccountAction::Set(Change::Backdrop(b))) => Some(b),
            _ => None,
        })
        .collect();
    assert!(
        backdrop_changes.is_empty(),
        "clicking Background under a theme saved {backdrop_changes:?}"
    );

    // Back to Default: Mica is still selected, and clicking Mica Alt works again.
    label::press(&scene, "Default");
    assert!(!theme.get_themed());
    assert_eq!(data.get_backdrop(), 1);
    let mica_alt = tab(&scene, "Mica Alt");
    let alt_c = label::rect(&mica_alt).center();
    support::click(&scene, LogicalPosition::new(alt_c.x, alt_c.y));
    scene.settle();
    assert_eq!(data.get_backdrop(), 2);
    assert_eq!(featherplay::pages::settings::backdrop(), Backdrop::MicaAlt);
}

#[test]
fn clicking_the_theme_rows_label_opens_and_closes_the_gallery() {
    let scene = window_settings();
    assert!(!theme_expanded(&scene, "Theme: Default"));
    assert!(!label::shows(&scene, "Catppuccin Mocha"));

    // Click the Theme row's label on the left side of the row: opens the gallery.
    let title = label::shown_where(&scene, |item, l| {
        l == "Theme" && item.accessible_role() == AccessibleRole::Text
    })
    .into_iter()
    .next()
    .expect("Theme row label");
    let c = label::rect(&title).center();
    support::click(&scene, LogicalPosition::new(c.x, c.y));
    scene.settle();
    assert!(
        theme_expanded(&scene, "Theme: Default"),
        "clicking the Theme label should open the gallery"
    );
    assert!(label::shows(&scene, "Catppuccin Mocha"));

    // Clicking the label again closes the gallery.
    support::click(&scene, LogicalPosition::new(c.x, c.y));
    scene.settle();
    assert!(
        !theme_expanded(&scene, "Theme: Default"),
        "clicking the Theme label again should close the gallery"
    );
    assert!(!label::shows(&scene, "Catppuccin Mocha"));

    // Keyboard: Enter on the focused Theme row toggles it open and closed.
    tap(&scene, Key::Return);
    assert!(
        theme_expanded(&scene, "Theme: Default"),
        "Enter should open the gallery"
    );
    tap(&scene, Key::Return);
    assert!(
        !theme_expanded(&scene, "Theme: Default"),
        "Enter again should close the gallery"
    );
}
