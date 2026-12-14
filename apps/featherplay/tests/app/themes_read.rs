//! The themes folder is read off the UI thread, on the offscreen platform with fixture data
//! (no window is shown): a theme file in use colours the first frame, as before; half a
//! second after the window is back, the folder is looked at again on another thread, and an
//! edit to the file in use shows once that read is in. The restore doesn't make the Theme
//! row's gallery: that waits for Settings to open.

use std::time::Duration;

use featherplay::snapshot::Scene;
use featherplay::ui::{SettingsData, Theme};
use featherplay::{memory, offscreen};
use featherplay_store::Paths;
use slint::{Color, ComponentHandle, Model};

fn theme_file(accent: &str) -> String {
    format!("name = \"Pink Mocha\"\nextends = \"catppuccin-mocha\"\naccent = \"{accent}\"\n")
}

#[test]
fn a_theme_file_is_read_off_the_ui_thread_after_a_restore() {
    let paths = Paths::resolve();
    let dir = paths.themes();
    std::fs::create_dir_all(&dir).expect("themes folder");
    let pink = dir.join("pink.toml");
    std::fs::write(&pink, theme_file("#F5C2E7")).expect("pink");
    std::fs::create_dir_all(&paths.config).expect("config");
    std::fs::write(
        paths.config.join("settings.toml"),
        "colour_theme = \"custom\"\ncustom_theme = \"pink\"\n",
    )
    .expect("settings");

    // The file in use colours the window from the start.
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    let theme = scene.ui.global::<Theme>();
    assert!(theme.get_themed());
    assert_eq!(theme.get_accent(), Color::from_rgb_u8(0xF5, 0xC2, 0xE7));
    scene.settle();

    // Edited while the window was away.
    offscreen::freeze_clock();
    memory::hidden(&scene.ctx, true);
    std::fs::write(&pink, theme_file("#A6E3A1")).expect("edit");
    memory::hidden(&scene.ctx, false);
    // Half a second on, the timers run but nothing that came back from another thread does
    // yet: a read on the UI thread would have shown the edit already.
    offscreen::advance(Duration::from_millis(600));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        theme.get_accent(),
        Color::from_rgb_u8(0xF5, 0xC2, 0xE7),
        "the themes folder was read on the UI thread"
    );
    scene.settle();
    assert_eq!(
        theme.get_accent(),
        Color::from_rgb_u8(0xA6, 0xE3, 0xA1),
        "the edit didn't show"
    );
    assert_eq!(
        scene
            .ui
            .global::<SettingsData>()
            .get_colour_themes()
            .row_count(),
        0,
        "the restore made the gallery, with Settings never opened"
    );
}
