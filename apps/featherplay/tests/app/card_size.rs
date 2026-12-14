//! Responsive card grid sizing and persisted `CardSize` (Compact / Standard / Large) across
//! `CardGrid` pages, with synced controls on Library's header row and in Settings > Window.
//! Offscreen platform with fixture data; no window is shown.

use featherplay::snapshot::Scene;
use featherplay::ui::{Grid, LibraryData, SettingId, SettingsData, SettingsSearch, Theme};
use featherplay_store::{CardSize, Paths, Settings};
use i_slint_core::accessibility::{AccessibilityAction, AccessibleStringProperty};
use i_slint_core::items::AccessibleRole;
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Model};

use crate::support::{self, label};

fn resize(scene: &Scene, width: u32, height: u32) {
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    support::resize(w, width, height);
    scene.settle();
    w.take_snapshot().expect("frame");
    scene.settle();
}

/// First-row card widths on Library's current grid tab (matched by the fixture cards' titles).
fn first_row_cards(scene: &Scene) -> Vec<label::LogicalRect> {
    let cards = scene.ui.global::<LibraryData>().get_cards();
    let titles: Vec<String> = (0..cards.row_count())
        .filter_map(|i| cards.row_data(i))
        .map(|c| c.title.to_string())
        .collect();
    let mut rects: Vec<label::LogicalRect> = titles
        .iter()
        .filter_map(|title| {
            label::shown_where(scene, |item, l| {
                l == title && item.accessible_role() == AccessibleRole::Button
            })
            .into_iter()
            .next()
            .map(|item| label::rect(&item))
        })
        .collect();
    rects.sort_by(|a, b| {
        a.origin
            .y
            .total_cmp(&b.origin.y)
            .then_with(|| a.origin.x.total_cmp(&b.origin.x))
    });
    let Some(top_y) = rects.first().map(|r| r.origin.y) else {
        return Vec::new();
    };
    rects
        .into_iter()
        .filter(|r| (r.origin.y - top_y).abs() < 2.0)
        .collect()
}

fn tab_by_label(scene: &Scene, name: &str) -> Vec<i_slint_core::item_tree::ItemRc> {
    label::shown_where(scene, |item, l| {
        l == name && item.accessible_role() == AccessibleRole::Tab
    })
}

fn is_selected(item: &i_slint_core::item_tree::ItemRc) -> bool {
    item.accessible_string_property(AccessibleStringProperty::ItemSelected)
        .as_deref()
        == Some("true")
}

#[test]
fn responsive_grid_formula_and_card_widths_follow_window_width_and_card_size() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("library-playlists").expect("library playlists");
    resize(&scene, 1280, 800);

    let grid = scene.ui.global::<Grid>();
    // Horizontal shelves (`Grid.per-row`) stay capped at 5 regardless of card size.
    assert_eq!(grid.invoke_per_row(960.0), 5);
    assert_eq!(grid.invoke_per_row(1600.0), 5);
    assert_eq!(grid.invoke_per_row(2240.0), 5);

    // Vertical grids scale with both content width and CardSize (0 Compact, 1 Standard, 2 Large).
    assert_eq!(grid.invoke_grid_gap(0), 16.0);
    assert_eq!(grid.invoke_grid_gap(1), 20.0);
    assert_eq!(grid.invoke_grid_gap(2), 20.0);

    // 1280 px window -> 960 px inner width (240 sidebar, 40 pad each side).
    assert_eq!(grid.invoke_grid_per_row(960.0, 0), 6);
    assert_eq!(grid.invoke_grid_per_row(960.0, 1), 5);
    assert_eq!(grid.invoke_grid_per_row(960.0, 2), 4);
    assert_eq!(grid.invoke_grid_card(960.0, 6, 16.0), 146.0);
    assert_eq!(grid.invoke_grid_card(960.0, 5, 20.0), 176.0);
    assert_eq!(grid.invoke_grid_card(960.0, 4, 20.0), 225.0);

    // 1920 px window -> 1600 px inner width.
    assert_eq!(grid.invoke_grid_per_row(1600.0, 0), 10);
    assert_eq!(grid.invoke_grid_per_row(1600.0, 1), 8);
    assert_eq!(grid.invoke_grid_per_row(1600.0, 2), 6);

    // 2560 px window -> 2240 px inner width.
    assert_eq!(grid.invoke_grid_per_row(2240.0, 0), 15);
    assert_eq!(grid.invoke_grid_per_row(2240.0, 1), 11);
    assert_eq!(grid.invoke_grid_per_row(2240.0, 2), 9);

    // Where Large's own count would match Standard's, it holds one fewer; at 2 both stay 2.
    for (width, standard, large) in [
        (700.0, 3, 2),
        (763.0, 3, 2),
        (940.0, 4, 3),
        (959.0, 4, 3),
        (400.0, 2, 2),
    ] {
        assert_eq!(
            grid.invoke_grid_per_row(width, 1),
            standard,
            "Standard at {width}"
        );
        assert_eq!(
            grid.invoke_grid_per_row(width, 2),
            large,
            "Large at {width}"
        );
    }

    // Actual rendered cards on Library > Playlists at 1280 px across all three densities.
    let data = scene.ui.global::<SettingsData>();
    let standard = first_row_cards(&scene);
    assert_eq!(standard.len(), 5, "Standard at 1280 px: {standard:?}");
    assert!((standard[0].width() - 176.0).abs() < 1.0);

    data.invoke_pick_card_size(0);
    scene.settle();
    let compact = first_row_cards(&scene);
    assert_eq!(compact.len(), 6, "Compact at 1280 px: {compact:?}");
    assert!((compact[0].width() - 146.0).abs() < 1.0);

    data.invoke_pick_card_size(2);
    scene.settle();
    let large = first_row_cards(&scene);
    assert_eq!(large.len(), 4, "Large at 1280 px: {large:?}");
    assert!((large[0].width() - 225.0).abs() < 1.0);

    // Wider window (1920 px) puts more cards on the first row in Standard.
    data.invoke_pick_card_size(1);
    resize(&scene, 1920, 1080);
    let wide = first_row_cards(&scene);
    let total = scene.ui.global::<LibraryData>().get_cards().row_count();
    assert_eq!(
        wide.len(),
        total.min(8),
        "Standard at 1920 px should fit up to 8 per row: {wide:?}"
    );
    assert!((wide[0].width() - 182.0).abs() < 1.0);
}

#[test]
fn library_and_settings_controls_stay_in_sync_and_hide_on_liked() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("library").expect("library liked");
    resize(&scene, 1280, 800);

    // Liked tab (song list): no density control.
    assert!(tab_by_label(&scene, "Compact").is_empty());

    // Playlists tab (card grid): the view capsule, its sizes under New playlist's row.
    scene.open("library-playlists").expect("library playlists");
    scene.settle();
    let compact_tabs = tab_by_label(&scene, "Compact");
    let standard_tabs = tab_by_label(&scene, "Standard");
    let large_tabs = tab_by_label(&scene, "Large");
    assert_eq!(compact_tabs.len(), 1);
    assert_eq!(standard_tabs.len(), 1);
    assert_eq!(large_tabs.len(), 1);
    assert!(is_selected(&standard_tabs[0]));

    let new_playlist = label::find(&scene, "New playlist").expect("New playlist pill");
    assert!(
        label::rect(&large_tabs[0]).min_y() >= label::rect(&new_playlist).max_y(),
        "the view capsule shares New playlist's row"
    );

    // Clicking Compact on Library updates Theme, SettingsData and the saved setting.
    compact_tabs[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
    assert_eq!(scene.ui.global::<Theme>().get_card_size(), 0);
    assert_eq!(scene.ui.global::<SettingsData>().get_card_size(), 0);
    assert_eq!(featherplay::pages::settings::card_size(), CardSize::Compact);

    // A narrow window keeps it, on the filter's row, beside the sort.
    resize(&scene, 480, 800);
    let compact = tab_by_label(&scene, "Compact");
    assert_eq!(compact.len(), 1, "the view capsule went at 480 px");
    let sort = label::find(&scene, "Sort by").expect("the sort");
    let list = tab_by_label(&scene, "List");
    assert_eq!(list.len(), 1);
    assert!(
        label::rect(&sort).max_x() <= label::rect(&list[0]).min_x(),
        "the sort overlaps the view capsule at 480 px"
    );
    resize(&scene, 1280, 800);

    // Opening Settings > Window reflects Compact, and searching "density" finds Card size.
    scene.open("settings").expect("settings");
    scene.settle();
    support::settle_settings(&scene);
    let search = scene.ui.global::<SettingsSearch>();
    search.invoke_edited("density".into());
    scene.settle();
    assert!(!search.invoke_hit(SettingId::CardSize).hidden);
    assert!(label::find(&scene, "Card size").is_some());

    let settings_compact = tab_by_label(&scene, "Compact");
    assert_eq!(settings_compact.len(), 1);
    assert!(is_selected(&settings_compact[0]));

    // Picking Large in Settings > Window syncs back to Theme and Library.
    let settings_large = tab_by_label(&scene, "Large");
    assert_eq!(settings_large.len(), 1);
    settings_large[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
    assert_eq!(scene.ui.global::<SettingsData>().get_card_size(), 2);
    assert_eq!(scene.ui.global::<Theme>().get_card_size(), 2);
    assert_eq!(featherplay::pages::settings::card_size(), CardSize::Large);

    scene.open("library-playlists").expect("library playlists");
    scene.settle();
    let large_after = tab_by_label(&scene, "Large");
    assert_eq!(large_after.len(), 1);
    assert!(is_selected(&large_after[0]));
}

#[test]
fn saved_card_size_applies_at_startup_before_settings_is_opened() {
    let paths = Paths::resolve();
    let saved = Settings {
        card_size: CardSize::Compact,
        ..Settings::default()
    };
    saved.save(&paths).expect("save settings");

    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("library-playlists").expect("library playlists");
    resize(&scene, 1280, 800);

    assert_eq!(scene.ui.global::<Theme>().get_card_size(), 0);
    assert_eq!(scene.ui.global::<SettingsData>().get_card_size(), 0);
    assert_eq!(featherplay::pages::settings::card_size(), CardSize::Compact);
    assert_eq!(first_row_cards(&scene).len(), 6);
}

#[test]
fn the_list_view_is_kept_between_runs() {
    let paths = Paths::resolve();
    let saved = Settings {
        library_list_view: true,
        ..Settings::default()
    };
    saved.save(&paths).expect("save settings");

    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("library-playlists").expect("library playlists");
    resize(&scene, 1280, 800);
    assert_eq!(scene.ui.global::<LibraryData>().get_view(), 1);
    let list = tab_by_label(&scene, "List");
    assert_eq!(list.len(), 1);
    assert!(is_selected(&list[0]));

    // A card size goes back to the grid, and that is saved too.
    tab_by_label(&scene, "Standard")[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
    assert_eq!(scene.ui.global::<LibraryData>().get_view(), 0);
    assert!(!featherplay::pages::settings::library_list_view());
    list[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
    assert!(featherplay::pages::settings::library_list_view());
}

/// Library's shown tabs: its five chips, and the view capsule's four when it shows.
fn shown_tabs(scene: &Scene) -> usize {
    label::shown_where(scene, |item, _| {
        item.accessible_role() == AccessibleRole::Tab
    })
    .len()
}

#[test]
fn the_view_capsule_leaves_the_chips_their_row() {
    let scene = Scene::new(480, 900, true, false).expect("scene");
    scene.open("library-artists").expect("library artists");
    resize(&scene, 480, 900);
    // The capsule is on the filter's row, so it stays in a narrow window in a longer
    // translation too, and the chips keep their row to themselves.
    for language in ["en", "pt-BR"] {
        featherplay::language::apply(language);
        resize(&scene, 480, 900);
        assert_eq!(
            shown_tabs(&scene),
            9,
            "{language}: chips and capsule at 480 px"
        );
        let chips = tab_by_label(
            &scene,
            if language == "en" {
                "Artists"
            } else {
                "Artistas"
            },
        );
        let large = tab_by_label(&scene, if language == "en" { "Large" } else { "Grande" });
        assert!(
            label::rect(&large[0]).min_y() >= label::rect(&chips[0]).max_y(),
            "{language}: the capsule shares the chips' row"
        );
    }
    featherplay::language::apply("en");
}

#[test]
fn new_playlist_turns_round_where_the_chips_would_shorten_their_labels() {
    let scene = Scene::new(1280, 900, true, false).expect("scene");
    scene.open("library").expect("library");
    resize(&scene, 1280, 900);
    scene.open("library-playlists").expect("library playlists");
    scene.settle();
    let width = |scene: &Scene, name: &str| {
        label::rect(&label::find(scene, name).expect("New playlist")).width()
    };
    assert!(
        width(&scene, "New playlist") > 60.0,
        "the pill lost its label at 1280 px"
    );
    for (language, name) in [("en", "New playlist"), ("pt-BR", "Nova playlist")] {
        featherplay::language::apply(language);
        resize(&scene, 480, 900);
        // Found by its label: the round button keeps it for screen readers.
        assert!(
            (width(&scene, name) - 36.0).abs() < 0.5,
            "{language}: New playlist kept its label at 480 px"
        );
    }
    featherplay::language::apply("en");
}
