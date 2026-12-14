//! Settings' search, on the offscreen platform with fixture data (no window is shown): on
//! Settings the top bar's field is the settings search, Ctrl+K and Ctrl+F both put the keys
//! in it; typing hides the rows not found and the sections left without any, the index
//! listing the others with their counts; nothing found shows the empty state; the first
//! Escape clears the field, the next leaves it. No suggestions drop down there, Enter does
//! nothing, a link after the results searches music for the text, and leaving Settings
//! brings the music's text back. On other pages, the settings that match follow the music's
//! suggestions unless "Show settings in search suggestions" is off, and picking one opens
//! Settings at its row, lit, its switch taking the keys when picked with the keyboard.

use std::time::Duration;

use featherplay::offscreen;
use featherplay::router::Page;
use featherplay::snapshot::Scene;
use featherplay::ui::{
    ChoiceMenu, SettingId, SettingKey, SettingsData, SettingsSearch, SuggestionKind, TopBarData,
};
use i_slint_core::accessibility::{AccessibilityAction, AccessibleStringProperty};
use i_slint_core::items::AccessibleRole;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model, Rgba8Pixel, SharedPixelBuffer, SharedString};

use crate::support::{self, label, pixels};

/// At 1920 wide the index sits left of the column, 40 px into the page past the sidebar.
const INDEX_LEFT: usize = 240 + 40;
const INDEX_RIGHT: usize = INDEX_LEFT + 184;

fn tap(w: &slint::Window, text: SharedString) {
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

fn ctrl(scene: &Scene, key: &str) {
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    tap(w, key.into());
    w.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    scene.settle();
}

fn type_text(scene: &Scene, text: &str) {
    for c in text.chars() {
        tap(scene.ui.window(), c.to_string().into());
    }
    scene.settle();
}

/// The window at this size, at 100 %.
fn resize(scene: &Scene, width: u32, height: u32) {
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    support::resize(w, width, height);
}

/// Settings at 1920 × 1080 with every section made, the keys in the window.
fn settings() -> Scene {
    let scene = Scene::new(1920, 1080, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("settings").expect("settings");
    scene.settle();
    support::settle_settings(&scene);
    scene
        .ui
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene
}

/// The top in the window of the first visible element labelled `name`.
fn find(scene: &Scene, name: &str) -> Option<f32> {
    label::find(scene, name).map(|item| label::rect(&item).origin.y)
}

fn counts(scene: &Scene) -> Vec<i32> {
    scene
        .ui
        .global::<SettingsSearch>()
        .get_counts()
        .iter()
        .collect()
}

/// The section index's entries: runs of rows of the index column that hold anything but
/// the ground.
fn index_entries(s: &SharedPixelBuffer<Rgba8Pixel>) -> usize {
    let px = |x: usize, y: usize| s.as_slice()[y * s.width() as usize + x];
    let ground = px(INDEX_RIGHT + 8, 150);
    let busy: Vec<usize> = (150..900)
        .filter(|&y| (INDEX_LEFT..INDEX_RIGHT).any(|x| px(x, y) != ground))
        .collect();
    busy.windows(2).filter(|w| w[1] != w[0] + 1).count() + usize::from(!busy.is_empty())
}

#[test]
fn typing_filters_the_rows_and_the_index_counts_them() {
    let scene = settings();
    let search = scene.ui.global::<SettingsSearch>();
    if pixels::checked() {
        assert_eq!(
            index_entries(&scene.ui.window().take_snapshot().unwrap()),
            9
        );
    }

    // Ctrl+F puts the keys in the field: what's typed filters the page.
    ctrl(&scene, "f");
    type_text(&scene, "volume");
    assert_eq!(search.get_query(), "volume");
    assert!(search.get_active());
    // Volume step in Playback; Even out loudness (its line) and Match song volumes in Sound.
    assert_eq!(counts(&scene), [1, 2, 0, 0, 0, 0, 0, 0]);
    assert_eq!(search.get_total(), 3);
    assert!(find(&scene, "Volume step").is_some());
    assert!(find(&scene, "Match song volumes").is_some());
    assert!(find(&scene, "Crossfade").is_none(), "a row not found shows");
    assert!(
        find(&scene, "Appearance").is_none(),
        "a section with none found shows"
    );
    // The words found are marked: "Volume" of the title, and the typed part of "volumes".
    let hit = search.invoke_hit(SettingId::VolumeStep);
    let marks: Vec<_> = hit.title_marks.iter().map(|m| (m.start, m.end)).collect();
    assert_eq!(marks, [(0, 6)]);
    let hit = search.invoke_hit(SettingId::MatchVolumes);
    let marks: Vec<_> = hit.title_marks.iter().map(|m| (m.start, m.end)).collect();
    assert_eq!(marks, [(11, 17)]);
    // The index lists the two sections.
    let shot = scene.ui.window().take_snapshot().unwrap();
    pixels::save("volume", &shot);
    if pixels::checked() {
        assert_eq!(index_entries(&shot), 2);
    }

    // The first Escape clears the field: the whole page again.
    tap(scene.ui.window(), Key::Escape.into());
    scene.settle();
    assert_eq!(search.get_query(), "");
    assert!(!search.get_active());
    assert!(find(&scene, "Crossfade").is_some());
    // The keys stay in the field until the next Escape, which leaves it.
    type_text(&scene, "dark");
    // Window's Theme and Appearance.
    assert_eq!(counts(&scene), [0, 0, 0, 0, 0, 0, 2, 0]);
    tap(scene.ui.window(), Key::Escape.into());
    tap(scene.ui.window(), Key::Escape.into());
    scene.settle();
    type_text(&scene, "xy");
    assert_eq!(search.get_query(), "", "the field kept the keys");

    // A switch turned on runs the search again: Sleep timer's Fade out row shows, found by
    // its line.
    ctrl(&scene, "f");
    type_text(&scene, "sleep timer");
    assert_eq!(search.get_total(), 1, "sleep timer: its switch");
    assert_eq!(counts(&scene), [1, 0, 0, 0, 0, 0, 0, 0]);
    scene
        .ui
        .global::<SettingsData>()
        .invoke_toggled(SettingKey::SleepTimer, true);
    scene.settle();
    assert_eq!(search.get_total(), 2, "sleep timer on: and its fade");
}

/// The expander button of the row named `name`, on the page (the bar has buttons of the same
/// name).
fn expander(scene: &Scene, name: &str) -> Option<i_slint_core::item_tree::ItemRc> {
    let bar = support::bar_y(scene);
    label::shown_where(scene, |item, l| {
        l == name
            && item.accessible_role() == AccessibleRole::Button
            && item.accessible_string_property(AccessibleStringProperty::Expandable)
                == Some("true".into())
            && label::rect(item).max_y() < bar
    })
    .into_iter()
    .next()
}

/// Whether the expander of the row named `name` is open (`None`: no expander shows).
fn expanded(scene: &Scene, name: &str) -> Option<bool> {
    expander(scene, name)
        .and_then(|b| b.accessible_string_property(AccessibleStringProperty::Expanded))
        .map(|v| v == "true")
}

#[test]
fn the_search_opens_an_expander_with_a_row_found_inside() {
    let scene = settings();
    // Tall enough for Sound's output device above the player bar.
    resize(&scene, 1920, 2200);
    scene
        .ui
        .global::<SettingsData>()
        .invoke_toggled(SettingKey::SleepTimer, true);
    scene.settle();
    support::settle_settings(&scene);
    // Turned on, the Sleep timer opens on its Fade out, a step in from the head's title;
    // closed, the row goes.
    assert_eq!(expanded(&scene, "Sleep timer"), Some(true));
    let title_x = |name: &str| {
        label::shown_where(&scene, |item, l| {
            l == name && item.accessible_role() == AccessibleRole::Text
        })
        .first()
        .map(|item| label::rect(item).origin.x)
    };
    let (head, child) = (title_x("Sleep timer"), title_x("Fade out"));
    assert_eq!(
        child.zip(head).map(|(c, h)| c - h),
        Some(24.0),
        "Fade out isn't 24 px in"
    );
    expander(&scene, "Sleep timer")
        .expect("Sleep timer's expander")
        .accessible_action(&AccessibilityAction::Default);
    scene.settle();
    assert_eq!(expanded(&scene, "Sleep timer"), Some(false), "not closed");
    assert!(find(&scene, "Fade out").is_none(), "Fade out shows closed");

    // "No fade" is one of Fade out's chips only: the head shows, uncounted, open on it.
    ctrl(&scene, "f");
    type_text(&scene, "no fade");
    assert_eq!(scene.ui.global::<SettingsSearch>().get_total(), 1);
    assert_eq!(
        expanded(&scene, "Sleep timer"),
        Some(true),
        "the search didn't open it"
    );
    assert!(find(&scene, "Fade out").is_some());

    // A dropdown's row found by a choice's name alone says which; nothing opens.
    tap(scene.ui.window(), Key::Escape.into());
    scene.ui.global::<SettingsData>().set_has_tray(true);
    type_text(&scene, "keep playing");
    assert!(
        find(&scene, "Matches “Keep playing in the tray”").is_some(),
        "no hint under When I close the window"
    );
    assert!(!scene.ui.global::<ChoiceMenu>().get_open());
    // With the search gone, the Sleep timer is closed again, as it was left.
    tap(scene.ui.window(), Key::Escape.into());
    scene.settle();
    assert_eq!(
        expanded(&scene, "Sleep timer"),
        Some(false),
        "it forgot it was closed"
    );
}

#[test]
fn nothing_found_shows_the_empty_state() {
    let scene = settings();
    ctrl(&scene, "f");
    type_text(&scene, "weather");
    let search = scene.ui.global::<SettingsSearch>();
    assert!(search.get_active());
    assert_eq!(search.get_total(), 0);
    assert!(find(&scene, "No settings match “weather”").is_some());
    assert!(find(&scene, "Search music for “weather”").is_some());
    assert!(find(&scene, "Prefer song versions").is_none());
    // One letter filters nothing.
    tap(scene.ui.window(), Key::Escape.into());
    type_text(&scene, "s");
    assert!(!search.get_active());
    assert!(find(&scene, "Prefer song versions").is_some());
}

#[test]
fn the_top_bar_is_the_settings_search_on_settings() {
    let scene = settings();
    offscreen::freeze_clock();
    let field = scene.ui.global::<TopBarData>();
    let search = scene.ui.global::<SettingsSearch>();
    // One field, the top bar's: it stays put while the page scrolls.
    let top = find(&scene, "Search settings").expect("the field");
    assert!(top < 64.0, "the field isn't in the top bar");
    scene
        .ui
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(1800.0, 500.0),
            delta_x: 0.0,
            delta_y: -1500.0,
        });
    scene.settle();
    assert_eq!(find(&scene, "Search settings"), Some(top));

    // Ctrl+K puts the keys in it: what's typed filters the page, and nothing drops down.
    ctrl(&scene, "k");
    type_text(&scene, "tray");
    assert_eq!(field.get_query(), "tray");
    assert_eq!(search.get_query(), "tray");
    assert!(search.get_active());
    offscreen::advance(Duration::from_millis(1000));
    scene.settle();
    assert_eq!(field.get_suggestions().row_count(), 0);
    // Enter stays on Settings.
    tap(scene.ui.window(), Key::Return.into());
    scene.settle();
    assert_eq!(scene.ctx.current_page(), Page::Settings);
    assert_eq!(search.get_query(), "tray");
    // Ctrl+F selects the text: what's typed next replaces it.
    ctrl(&scene, "f");
    type_text(&scene, "dark");
    assert_eq!(search.get_query(), "dark");
    // Window's Theme and Appearance.
    assert_eq!(counts(&scene), [0, 0, 0, 0, 0, 0, 2, 0]);

    // Leaving Settings and coming back, the search is gone.
    scene.open("home").expect("home");
    scene.settle();
    assert_eq!(field.get_query(), "");
    scene.open("settings").expect("settings");
    scene.settle();
    assert_eq!(search.get_query(), "");
    assert_eq!(field.get_query(), "");
    assert!(!search.get_active());
}

#[test]
fn leaving_settings_brings_the_music_text_back() {
    let scene = Scene::new(1568, 980, true, false).expect("scene");
    scene.open("home").expect("home");
    scene.settle();
    offscreen::freeze_clock();
    scene
        .ui
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let field = scene.ui.global::<TopBarData>();
    suggest(&scene, "daft");
    scene.open("settings").expect("settings");
    scene.settle();
    assert_eq!(field.get_query(), "", "the music's text over Settings");
    ctrl(&scene, "k");
    type_text(&scene, "cross");
    scene.ctx.back();
    scene.settle();
    assert_eq!(scene.ctx.current_page(), Page::Home);
    assert_eq!(field.get_query(), "daft");
}

#[test]
fn the_link_after_the_results_searches_music() {
    let scene = settings();
    ctrl(&scene, "f");
    type_text(&scene, "cross");
    assert!(find(&scene, "Search music for “cross”").is_some());
    // Tab from the field reaches it; Enter opens Search with the text.
    tap(scene.ui.window(), Key::Tab.into());
    tap(scene.ui.window(), Key::Return.into());
    scene.settle();
    assert_eq!(
        scene.ctx.current_page(),
        Page::Search {
            query: "cross".into()
        }
    );
    assert_eq!(scene.ui.global::<TopBarData>().get_query(), "cross");
}

/// Home with `text` typed in the top bar, its suggestions in.
fn suggest(scene: &Scene, text: &str) {
    ctrl(scene, "k");
    for c in text.chars() {
        tap(scene.ui.window(), c.to_string().into());
        offscreen::advance(Duration::from_millis(50));
        scene.run_queued();
    }
    offscreen::advance(Duration::from_millis(400));
    scene.settle();
}

fn settings_rows(scene: &Scene) -> Vec<String> {
    let field = scene.ui.global::<TopBarData>();
    field
        .get_suggestions()
        .iter()
        .filter(|s| s.kind == SuggestionKind::Setting)
        .map(|s| format!("{} | {}", s.title, s.subtitle))
        .collect()
}

#[test]
fn a_suggestion_opens_settings_at_its_row() {
    let scene = Scene::new(1568, 980, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();
    offscreen::freeze_clock();
    scene
        .ui
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let field = scene.ui.global::<TopBarData>();

    // After the music, the settings found by name or keyword ("ReplayGain" isn't typed).
    suggest(&scene, "match song");
    assert_eq!(
        settings_rows(&scene),
        ["Match song volumes | Setting • Sound"]
    );
    let from = field.get_settings_from();
    assert!(from > 0, "the settings don't follow the music");
    for _ in 0..=from {
        tap(scene.ui.window(), Key::DownArrow.into());
    }
    assert_eq!(field.get_highlighted(), from);
    tap(scene.ui.window(), Key::Return.into());
    scene.settle();

    // Settings, the top bar emptied, the row lit and on screen.
    assert_eq!(scene.ctx.current_page(), Page::Settings);
    assert_eq!(field.get_query(), "");
    let search = scene.ui.global::<SettingsSearch>();
    assert_eq!(search.get_lit(), SettingId::MatchVolumes);
    assert!(search.get_lit_on());
    // The clock is frozen: advance the page's ticks (its sections made, then the row asked
    // where it is, then the scroll).
    support::settle_settings(&scene);
    let y = find(&scene, "Match song volumes").expect("the row");
    // On the reading line, a third of the way down the page above the bar.
    let reading = 64.0 + (980.0 - 64.0 - 98.0) / 3.0;
    assert!(
        (y - reading).abs() < 40.0,
        "the row is at {y}, the reading line at {reading}"
    );
    // Picked with the keyboard, its switch has the keys: Enter flips it.
    let data = scene.ui.global::<SettingsData>();
    assert!(data.get_match_volumes());
    tap(scene.ui.window(), Key::Return.into());
    assert!(
        !data.get_match_volumes(),
        "the row's switch didn't get the keys"
    );
    // The light goes after 1.2 s.
    offscreen::advance(Duration::from_millis(1300));
    scene.settle();
    assert!(!search.get_lit_on());
}

#[test]
fn the_switch_keeps_settings_out_of_the_suggestions() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("home").expect("home");
    scene.settle();
    offscreen::freeze_clock();
    scene
        .ui
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    // On: Crossfade is among the suggestions (Fade on skip shows only while it's on).
    suggest(&scene, "crossf");
    assert_eq!(settings_rows(&scene), ["Crossfade | Setting • Playback"]);
    tap(scene.ui.window(), Key::Escape.into());
    tap(scene.ui.window(), Key::Escape.into());

    let data = scene.ui.global::<SettingsData>();
    data.invoke_toggled(SettingKey::SettingsInSuggestions, false);
    assert!(!data.get_settings_in_suggestions());
    suggest(&scene, "crossf");
    assert!(settings_rows(&scene).is_empty());
    assert_eq!(scene.ui.global::<TopBarData>().get_settings_from(), -1);
    // The music's suggestions still show.
    assert!(
        scene
            .ui
            .global::<TopBarData>()
            .get_suggestions()
            .row_count()
            > 0
    );
}

#[test]
fn search_finds_discord_custom_app_id_even_while_discord_is_off() {
    let scene = settings();
    scene.ui.global::<SettingsData>().set_discord(false);
    scene.settle();
    ctrl(&scene, "f");
    type_text(&scene, "app id");
    let search = scene.ui.global::<SettingsSearch>();
    assert!(search.get_active());
    assert_eq!(counts(&scene), [0, 0, 0, 0, 1, 0, 0, 0]);
    assert!(
        find(&scene, "Custom app ID").is_some(),
        "searching 'app id' should find Custom app ID"
    );
}

#[test]
fn search_finds_proxy_and_proxy_setting_updates_youtube_proxied() {
    let scene = settings();
    ctrl(&scene, "f");
    type_text(&scene, "socks5");
    let search = scene.ui.global::<SettingsSearch>();
    assert!(search.get_active());
    assert!(
        find(&scene, "Proxy").is_some(),
        "searching 'socks5' should find Proxy"
    );

    let data = scene.ui.global::<SettingsData>();
    data.invoke_proxy_entered("not-a-proxy".into());
    assert!(!data.get_proxy_error().is_empty());
    assert_eq!(data.get_proxy(), "");

    data.invoke_proxy_entered(" socks5://127.0.0.1:1080 ".into());
    assert_eq!(data.get_proxy_error(), "");
    assert_eq!(data.get_proxy(), "socks5://127.0.0.1:1080");
    assert_eq!(data.get_proxy_input(), "socks5://127.0.0.1:1080");
    assert!(!data.get_proxy_has_auth());
    assert!(data.get_youtube_proxied());

    // Saving credentials via the masked credentials row never leaves the password in UI state.
    data.invoke_proxy_auth_entered("ada".into(), "s3cret@1".into());
    assert_eq!(data.get_proxy_auth_error(), "");
    assert!(data.get_proxy_has_auth());
    assert_eq!(data.get_proxy_username(), "ada");
    assert_eq!(data.get_proxy_username_input(), "ada");
    assert_eq!(data.get_proxy_password_input(), "");
    assert_eq!(data.get_proxy(), "socks5://127.0.0.1:1080");
    assert!(!data.get_proxy_input().contains("s3cret"));
    assert!(featherplay_proxy::custom().unwrap().has_auth());

    // Pasting user:pass@ into the Proxy field splits credentials out of the address field.
    data.invoke_proxy_entered("http://bob:hunter2@proxy.example:8080".into());
    assert_eq!(data.get_proxy_error(), "");
    assert_eq!(data.get_proxy(), "http://proxy.example:8080");
    assert_eq!(data.get_proxy_input(), "http://proxy.example:8080");
    assert!(!data.get_proxy_input().contains("hunter2"));
    assert!(data.get_proxy_has_auth());
    assert_eq!(data.get_proxy_username(), "bob");
    assert_eq!(data.get_proxy_password_input(), "");
    assert!(featherplay_proxy::custom().unwrap().has_auth());

    // Changing port on the same host keeps credentials attached.
    data.invoke_proxy_entered("https://proxy.example:8443".into());
    assert_eq!(data.get_proxy(), "https://proxy.example:8443");
    assert!(data.get_proxy_has_auth());
    assert_eq!(data.get_proxy_username(), "bob");
    assert!(featherplay_proxy::custom().unwrap().has_auth());

    // Removing credentials keeps the proxy address.
    data.invoke_proxy_auth_cleared();
    assert!(!data.get_proxy_has_auth());
    assert_eq!(data.get_proxy_username(), "");
    assert_eq!(data.get_proxy_password_input(), "");
    assert_eq!(data.get_proxy(), "https://proxy.example:8443");
    assert!(!featherplay_proxy::custom().unwrap().has_auth());

    data.invoke_proxy_entered("".into());
    assert_eq!(data.get_proxy_error(), "");
    assert_eq!(data.get_proxy(), "");
    assert_eq!(data.get_proxy_input(), "");
    assert!(!data.get_proxy_has_auth());
    featherplay_proxy::clear_custom();
}
