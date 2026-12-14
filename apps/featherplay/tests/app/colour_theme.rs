//! The colour themes, on the offscreen platform with fixture data (no window is shown): a theme
//! picked in Settings' Theme row (an expander) colours the window in its palette, brings its
//! own light or dark, and takes its own accent; it's saved; back to the default, the greys, the
//! Appearance setting's mode and the cover's accent come back. Under a theme, Appearance shows
//! a line instead of its control. A theme file of the user's is a card too; one that can't be
//! used is no card but a line with Why?; an edit to the one in use shows on Reload. The
//! gallery's tiles and the accent swatches are tab stops that Enter picks.

use featherplay::controller::{AccountAction, Action, Change};
use featherplay::snapshot::Scene;
use featherplay::ui::{SettingsData, Theme};
use featherplay_store::{Accent, ColourTheme, Paths};
use i_slint_core::accessibility::AccessibleStringProperty;
use i_slint_core::item_tree::ParentItemTraversalMode;
use i_slint_core::window::WindowInner;
use slint::platform::{Key, WindowEvent};
use slint::{Color, ComponentHandle, SharedString};

use crate::support::label;

/// Settings, on its Window section: wide enough for the section index, whose "Window" scrolls
/// to the Theme row once the page has made its sections below the fold, one a tick after its
/// first frame.
fn window_settings() -> Scene {
    let scene = Scene::new(1920, 1600, true, false).expect("scene");
    scene.open("settings").expect("settings");
    scene.settle();
    for _ in 0..12 {
        scene.ui.window().take_snapshot().expect("snapshot");
        std::thread::sleep(std::time::Duration::from_millis(2));
        scene.settle_once();
    }
    label::press(&scene, "Window");
    scene.settle();
    // The Theme row's gallery opens from its head's button, which names the theme picked.
    label::press(&scene, "Theme: Default");
    scene.settle();
    scene.take_actions();
    scene
}

/// The label of the element with the keys, or of the nearest element round it that has one.
fn focused_label(scene: &Scene) -> Option<String> {
    let mut item = WindowInner::from_pub(scene.ui.window())
        .focus_item
        .borrow()
        .upgrade();
    while let Some(i) = item {
        if let Some(l) = i.accessible_string_property(AccessibleStringProperty::Label)
            && !l.is_empty()
        {
            return Some(l.to_string());
        }
        item = i.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    None
}

fn tap(scene: &Scene, key: Key) {
    let w = scene.ui.window();
    let text: SharedString = key.into();
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
    scene.settle();
}

/// Tabs until the element labelled `name` has the keys; false if it never does.
fn tab_to(scene: &Scene, name: &str) -> bool {
    (0..300).any(|_| {
        tap(scene, Key::Tab);
        focused_label(scene).as_deref() == Some(name)
    })
}

/// The theme and accent choices the window saved since the last call.
fn saved(scene: &Scene) -> (Vec<ColourTheme>, Vec<Accent>) {
    let (mut themes, mut accents) = (Vec::new(), Vec::new());
    for a in scene.take_actions() {
        match a {
            Action::Account(AccountAction::Set(Change::ColourTheme(t))) => themes.push(t),
            Action::Account(AccountAction::Set(Change::Accent(a))) => accents.push(a),
            _ => {}
        }
    }
    (themes, accents)
}

#[test]
fn a_theme_colours_the_window_brings_its_mode_and_accent_and_is_saved() {
    let scene = window_settings();
    let theme = scene.ui.global::<Theme>();
    assert!(!theme.get_themed() && theme.get_dark(), "the default, dark");
    assert!(
        label::shows(&scene, "Dark"),
        "Appearance's control under the default"
    );
    // A light palette: its page, light, and Latte's own (text-deep) Mauve.
    label::press(&scene, "Catppuccin Latte");
    assert!(theme.get_themed());
    assert!(!theme.get_dark(), "Latte is light");
    assert_eq!(theme.get_ground(), Color::from_rgb_u8(0xEF, 0xF1, 0xF5));
    assert_eq!(theme.get_accent(), Color::from_rgb_u8(0x7C, 0x3D, 0xD4));
    assert_eq!(saved(&scene), (vec![ColourTheme::CatppuccinLatte], vec![]));
    let data = scene.ui.global::<SettingsData>();
    assert_eq!(data.get_colour_theme(), 2, "Latte's card is picked");
    // The theme's own accent tints the bar's glass at 40 % of the cover's 14 %.
    let tint = theme.get_glass_bar_tint().alpha();
    assert!((10..=16).contains(&tint), "the bar's tint is {tint}/255");
    // Appearance names the theme instead of a control that would do nothing.
    assert!(label::shows(
        &scene,
        "Catppuccin Latte is a light theme. Appearance applies to the Default theme."
    ));
    assert!(
        !label::shows(&scene, "Dark"),
        "Appearance's control under a theme"
    );

    // Another theme keeps the accent choice, now its palette's.
    label::press(&scene, "Dracula");
    assert!(theme.get_dark(), "Dracula is dark");
    assert_eq!(theme.get_accent(), Color::from_rgb_u8(0xBD, 0x93, 0xF9));
    assert_eq!(saved(&scene), (vec![ColourTheme::Dracula], vec![]));

    // Back to the default: the greys, the Appearance setting's dark, the cover's accent.
    label::press(&scene, "Default");
    assert!(!theme.get_themed() && theme.get_dark());
    assert_eq!(theme.get_ground(), Color::from_rgb_u8(0x0F, 0x0F, 0x0F));
    assert_eq!(saved(&scene), (vec![ColourTheme::Default], vec![]));
}

#[test]
fn a_theme_file_is_a_card_used_when_it_can_be_and_read_again_on_reload() {
    let dir = Paths::resolve().themes();
    std::fs::create_dir_all(&dir).expect("themes folder");
    let pink = dir.join("pink.toml");
    std::fs::write(
        &pink,
        "name = \"Pink Mocha\"\nextends = \"catppuccin-mocha\"\naccent = \"#F5C2E7\"\n",
    )
    .expect("pink");
    std::fs::write(dir.join("broken.toml"), "extends = \"solarized\"\n").expect("broken");
    // Settings reads the folder as it opens.
    let scene = window_settings();
    let theme = scene.ui.global::<Theme>();
    let data = scene.ui.global::<SettingsData>();

    // Not a card: one line names it, and its Why? says what's wrong.
    assert!(!label::shows(&scene, "broken"));
    assert!(data.get_theme_note_error());
    assert_eq!(data.get_theme_note(), "Not used: broken.toml.");
    assert!(
        data.get_theme_why().starts_with("broken.toml: extends"),
        "{}",
        data.get_theme_why()
    );
    assert!(
        label::shows(&scene, "Reload"),
        "Reload once a file is there"
    );
    label::press(&scene, "Why?");
    assert!(data.get_theme_why_open());

    label::press(&scene, "Pink Mocha");
    assert!(theme.get_themed());
    assert_eq!(theme.get_accent(), Color::from_rgb_u8(0xF5, 0xC2, 0xE7));
    assert_eq!(
        theme.get_ground(),
        Color::from_rgb_u8(0x18, 0x18, 0x25),
        "Mocha's page"
    );
    assert_eq!(
        data.get_theme_note(),
        "Not used: broken.toml.",
        "the broken one is still named"
    );
    let files: Vec<Option<String>> = scene
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::Account(AccountAction::Set(Change::CustomTheme(f))) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(files, [Some("pink".to_owned())]);

    // Edited while it's on: Reload shows it.
    std::fs::write(
        &pink,
        "name = \"Pink Mocha\"\nextends = \"catppuccin-mocha\"\naccent = \"#A6E3A1\"\n",
    )
    .expect("edit");
    label::press(&scene, "Reload");
    assert_eq!(theme.get_accent(), Color::from_rgb_u8(0xA6, 0xE3, 0xA1));
}

#[test]
fn without_theme_files_reload_doesnt_show() {
    let scene = window_settings();
    assert!(label::shows(&scene, "Open themes folder"));
    assert!(!label::shows(&scene, "Reload"));
    assert_eq!(scene.ui.global::<SettingsData>().get_theme_note(), "");
}

#[test]
fn the_keys_reach_the_theme_tiles_and_the_accent_swatches_and_enter_picks() {
    let scene = window_settings();
    let theme = scene.ui.global::<Theme>();
    // The page makes its far sections again as the keys travel, the gallery folded: Enter on
    // the Theme row's button opens it, and Tab goes on into it, tile by tile.
    assert!(
        tab_to(&scene, "Theme: Default"),
        "Tab never reached the Theme row"
    );
    let expanded = |scene: &Scene| {
        label::any_where(scene, |_, l| l == "Theme: Default")[0]
            .accessible_string_property(AccessibleStringProperty::Expanded)
            .as_deref()
            == Some("true")
    };
    if !expanded(&scene) {
        tap(&scene, Key::Return);
        // As it unfolds.
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            scene.settle_once();
        }
        assert!(expanded(&scene), "Enter didn't open the gallery");
    } else {
        // Open, it comes into view once the keys are on its button.
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            scene.settle_once();
        }
    }
    tap(&scene, Key::Tab);
    assert_eq!(focused_label(&scene).as_deref(), Some("Default"));
    tap(&scene, Key::Tab);
    assert_eq!(focused_label(&scene).as_deref(), Some("Catppuccin Mocha"));
    assert!(tab_to(&scene, "Nord"), "Tab never reached Nord's tile");
    tap(&scene, Key::Return);
    assert!(theme.get_themed());
    assert_eq!(theme.get_ground(), Color::from_rgb_u8(0x2E, 0x34, 0x40));
    assert_eq!(saved(&scene), (vec![ColourTheme::Nord], vec![]));
    assert!(tab_to(&scene, "Teal"), "Tab never reached the Teal swatch");
    tap(&scene, Key::Return);
    assert_eq!(saved(&scene), (vec![], vec![Accent::Teal]));
}

#[test]
fn a_theme_keeps_the_users_accent_for_the_default() {
    let scene = window_settings();
    let theme = scene.ui.global::<Theme>();
    label::press(&scene, "Teal");
    let teal = theme.get_accent();
    assert_eq!(saved(&scene), (vec![], vec![Accent::Teal]));
    // A theme shows its own accent, and leaves the user's alone.
    label::press(&scene, "Dracula");
    assert_eq!(theme.get_accent(), Color::from_rgb_u8(0xBD, 0x93, 0xF9));
    assert_eq!(saved(&scene), (vec![ColourTheme::Dracula], vec![]));
    assert_eq!(featherplay::pages::settings::accent(), Accent::Teal);
    // Back to the Default: Teal again.
    label::press(&scene, "Default");
    assert_eq!(theme.get_accent(), teal);
    assert_eq!(saved(&scene), (vec![ColourTheme::Default], vec![]));
}
