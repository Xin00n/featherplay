//! The lyrics menu (the ⋯ beside the Lyrics pill on Now playing's full view) and "Choose
//! other lyrics": the text size for the app (saved as a setting, Ctrl+= and Ctrl+- too), the
//! lines half a second sooner or later for this song (kept on this PC, noted in the credit,
//! Reset), and LRCLIB's matches for the song, a pick used at once and kept for the song;
//! "None of these" says so in the view, with the ways back; Large lays out in the narrowest
//! window. On the offscreen platform with the demo
//! fixtures; no window is shown.

use std::time::{Duration, Instant};

use featherplay::snapshot::Scene;
use featherplay::ui::{
    ChooseState, Frame, LyricsChoose, LyricsData, LyricsMenu, LyricsState, NowPlayingData, Theme,
};
use featherplay_store::{LyricsChoices, LyricsPick, Paths};
use i_slint_core::accessibility::AccessibilityAction;
use i_slint_core::items::AccessibleRole;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model};

use crate::support;
use crate::support::label::{self, ItemRc, LogicalRect};

/// Now playing's full lyrics view on the demo set's first song, its synced lines in.
fn scene() -> Scene {
    scene_at(1280, 800)
}

/// The same in a window `width` by `height`.
fn scene_at(width: u32, height: u32) -> Scene {
    // SAFETY: set before anything reads it, on the test's only thread so far (nextest runs
    // each test in its own process).
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURES", "demo") };
    let scene = Scene::new(width, height, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.settle();
    scene.ui.global::<LyricsData>().invoke_toggle_view();
    scene.settle();
    let data = scene.ui.global::<LyricsData>();
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(data.get_showing(), "the full view didn't open");
    scene
}

/// The playing song's choices as saved (they're written off the UI thread).
fn saved(scene: &Scene, ok: impl Fn(&featherplay_store::LyricsChoice) -> bool) -> bool {
    let id = scene
        .ctx
        .player()
        .and_then(|s| s.current)
        .expect("a song")
        .id;
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if ok(&LyricsChoices::load(&Paths::resolve()).get(&id.0)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// The visible buttons whose accessible label is `label`.
fn find(scene: &Scene, name: &str) -> Vec<ItemRc> {
    label::shown_where(scene, |item, l| {
        l == name && item.accessible_role() == AccessibleRole::Button
    })
}

fn press(scene: &Scene, label: &str) {
    let found = find(scene, label);
    assert_eq!(found.len(), 1, "{} visible say {label:?}", found.len());
    found[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
}

fn ctrl(scene: &Scene, key: &str) {
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    w.dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    w.dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    w.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    scene.settle();
}

#[test]
fn the_menu_sizes_the_lines_and_moves_them_for_this_song() {
    let scene = scene();
    let data = scene.ui.global::<LyricsData>();
    let menu = scene.ui.global::<LyricsMenu>();
    // The ⋯ is made as a frame is: one first, so it's there to open its menu.
    scene.ui.window().take_snapshot().expect("frame");
    menu.set_open_asked(menu.get_open_asked() + 1);
    scene.settle();
    assert!(menu.get_open(), "the ⋯ didn't open the menu");

    // Text size: shown at once and saved as a setting.
    scene.take_actions();
    data.invoke_pick_size(2);
    scene.settle();
    assert_eq!(data.get_size(), 2);
    let actions = format!("{:?}", scene.take_actions());
    assert!(actions.contains("LyricsSize(Large)"), "{actions}");

    // Timing: the lines move later, the credit says so, and it's kept for the song.
    let on_time = data.get_current();
    assert!(on_time > 0, "no line playing at 2:41");
    assert!(!data.get_timing_moved());
    for _ in 0..30 {
        data.invoke_move_timing(1);
    }
    scene.settle();
    assert_eq!(data.get_timing(), "10 s later", "it stops at 10 s");
    assert!(data.get_timing_moved());
    assert!(
        data.get_current() < on_time,
        "the line playing didn't move back: {} vs {on_time}",
        data.get_current()
    );
    assert!(
        data.get_credit().ends_with(" · 10 s later for this song"),
        "{}",
        data.get_credit()
    );
    assert!(
        saved(&scene, |c| c.nudge_ms == 10_000),
        "the timing wasn't kept"
    );
    assert!(menu.get_open(), "moving the lines closed the menu");

    // Reset: on time again, and nothing kept.
    data.invoke_reset_timing();
    scene.settle();
    assert_eq!(data.get_current(), on_time);
    assert_eq!(data.get_timing(), "On time");
    assert!(!data.get_credit().contains("for this song"));
    assert!(saved(&scene, |c| c.nudge_ms == 0));

    // Ctrl+- and Ctrl+= step the size while the lyrics show (the menu closed first, by
    // Escape: keys wait under it).
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    w.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Escape.into(),
    });
    scene.settle();
    assert!(!menu.get_open());
    ctrl(&scene, "-");
    assert_eq!(data.get_size(), 1);
    ctrl(&scene, "-");
    ctrl(&scene, "-");
    assert_eq!(data.get_size(), 0, "past Small");
    ctrl(&scene, "=");
    assert_eq!(data.get_size(), 1);
}

#[test]
fn another_match_picked_is_used_at_once_and_kept_for_the_song() {
    let scene = scene();
    let data = scene.ui.global::<LyricsData>();
    let choose = scene.ui.global::<LyricsChoose>();
    let first_line = |scene: &Scene| {
        scene
            .ui
            .global::<LyricsData>()
            .get_lines()
            .iter()
            .find(|l| !l.is_empty())
            .unwrap_or_default()
    };
    let automatic = first_line(&scene);

    data.invoke_choose();
    scene.settle();
    assert!(choose.get_open());
    assert_eq!(choose.get_state(), ChooseState::List);
    let matches = choose.get_matches();
    assert_eq!(matches.row_count(), 4);
    let in_use: Vec<bool> = matches.iter().map(|m| m.in_use).collect();
    assert_eq!(
        in_use,
        [true, false, false, false],
        "the lyrics shown are marked"
    );
    assert!(!choose.get_picked());

    // The live recording: its lines replace the automatic match's, and it's kept.
    let live_first = matches.row_data(1).expect("row").first_line;
    choose.invoke_pick(1);
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert_eq!(first_line(&scene), live_first);
    assert_ne!(first_line(&scene), automatic);
    assert!(data.get_picked());
    assert!(saved(&scene, |c| matches!(
        c.pick,
        Some(LyricsPick::Lrclib { id: 2, .. })
    )));

    // Opened again: the pick is in use, and the foot offers the automatic match back.
    data.invoke_choose();
    scene.settle();
    assert!(choose.get_picked());
    let in_use: Vec<bool> = choose.get_matches().iter().map(|m| m.in_use).collect();
    assert_eq!(in_use, [false, true, false, false]);
    choose.invoke_automatic();
    choose.set_open(false);
    scene.settle();
    assert_eq!(first_line(&scene), automatic);
    assert!(!data.get_picked());
    assert!(saved(&scene, |c| c.pick.is_none()));

    // None of these: no lyrics for this song, said so.
    choose.invoke_pick_none();
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::None);
    assert_eq!(data.get_why(), "You chose no lyrics for this song.");
}

/// A closed dialog's matches go once the window has been hidden a while; opened again, it
/// searches and lists them as before.
#[test]
fn a_closed_dialogs_matches_go_while_hidden_and_come_back_when_it_opens() {
    let scene = scene();
    let data = scene.ui.global::<LyricsData>();
    let choose = scene.ui.global::<LyricsChoose>();
    data.invoke_choose();
    scene.settle();
    assert_eq!(choose.get_matches().row_count(), 4);
    choose.set_open(false);
    scene.settle();

    scene.ui.window().set_minimized(true);
    featherplay::memory::hidden(&scene.ctx, true);
    featherplay::offscreen::advance(featherplay::memory::KEEP_FOR_RESTORE + Duration::from_secs(1));
    scene.run_queued();
    assert_eq!(choose.get_matches().row_count(), 0, "kept while hidden");
    scene.ui.window().set_minimized(false);
    featherplay::memory::hidden(&scene.ctx, false);
    scene.settle();

    data.invoke_choose();
    scene.settle();
    assert_eq!(choose.get_state(), ChooseState::List);
    assert_eq!(choose.get_matches().row_count(), 4);
}

#[test]
fn none_of_these_says_so_with_the_ways_back_in_the_view_its_menu_and_the_side_tab() {
    let scene = scene();
    let data = scene.ui.global::<LyricsData>();
    let choose = scene.ui.global::<LyricsChoose>();
    let menu = scene.ui.global::<LyricsMenu>();
    choose.invoke_pick_none();
    choose.set_open(false);
    scene.settle();
    assert!(data.get_chose_none());
    assert!(
        data.get_showing(),
        "the view closed, and its ⋯ menu with it"
    );
    assert!(saved(&scene, |c| matches!(c.pick, Some(LyricsPick::None))));

    // The ⋯ menu stays, Choose other lyrics… in it as in the view.
    scene.ui.window().take_snapshot().expect("frame");
    menu.set_open_asked(menu.get_open_asked() + 1);
    scene.settle();
    assert!(menu.get_open(), "no ⋯ to open the menu");
    assert_eq!(find(&scene, "Choose other lyrics…").len(), 2);
    menu.invoke_close();
    scene.settle();

    // The view's ways back: the dialog, and the automatic match.
    press(&scene, "Choose other lyrics…");
    assert!(
        choose.get_open(),
        "Choose other lyrics… didn't open the dialog"
    );
    choose.set_open(false);
    scene.settle();
    press(&scene, "Use the automatic match");
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(!data.get_picked());
    assert!(saved(&scene, |c| c.pick.is_none()));

    // The side tab offers them too, and the toggle opens the view again on the song.
    choose.invoke_pick_none();
    scene.settle();
    data.invoke_toggle_view();
    scene.ui.global::<Frame>().set_side_open(true);
    let np = scene.ui.global::<NowPlayingData>();
    np.set_tab(2);
    np.invoke_tab_selected(2);
    scene.settle();
    assert!(!data.get_showing());
    assert_eq!(find(&scene, "Choose other lyrics…").len(), 1);
    assert_eq!(find(&scene, "Use the automatic match").len(), 1);
    data.invoke_toggle_view();
    scene.settle();
    assert!(data.get_showing(), "the toggle didn't open the view");
}

/// Where every lyric line of a lyrics view lies, in window coordinates, top to bottom: the
/// lines whose left edge is in `from..to` (the full view's column, or the side tab's).
fn line_rects(scene: &Scene, from: f32, to: f32) -> Vec<LogicalRect> {
    let lines: Vec<String> = scene
        .ui
        .global::<LyricsData>()
        .get_lines()
        .iter()
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect();
    let mut rects: Vec<LogicalRect> = label::any_where(scene, |item, v| {
        item.accessible_role() == AccessibleRole::Button && lines.iter().any(|l| l == v)
    })
    .iter()
    .map(label::rect)
    .filter(|r| (from..to).contains(&r.origin.x) && r.size.height > 0.0)
    .collect();
    rects.sort_by(|a, b| a.origin.y.total_cmp(&b.origin.y));
    rects
}

/// The lines don't overlap, stay inside `right`, and the long ones wrap (taller than one
/// line of type `size`).
fn assert_laid_out(rects: &[LogicalRect], right: f32, size: f32, view: &str) {
    assert!(rects.len() > 5, "{view}: {} lines found", rects.len());
    for pair in rects.windows(2) {
        assert!(
            pair[1].origin.y >= pair[0].origin.y + pair[0].size.height - 0.5,
            "{view}: lines overlap: {:?} and {:?}",
            pair[0],
            pair[1]
        );
    }
    for r in rects {
        assert!(
            r.origin.x + r.size.width <= right + 0.5,
            "{view}: past the edge: {r:?}"
        );
    }
    assert!(
        rects.iter().any(|r| r.size.height > 2.0 * size),
        "{view}: no line wraps at Large"
    );
}

#[test]
fn large_text_fits_the_narrowest_window_in_the_full_view_and_the_side_tab() {
    // SAFETY: as in `scene`.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURES", "demo") };
    // The window's least width: the full view stacks under the song's header, its lines the
    // window's width less the padding, at the side tab's Large size (24 px).
    let scene = Scene::new(480, 640, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.settle();
    let data = scene.ui.global::<LyricsData>();
    data.invoke_pick_size(2);
    data.invoke_toggle_view();
    scene.settle();
    scene.ui.window().take_snapshot().expect("frame");
    assert!(data.get_showing());
    // Each line is its row, whose hover tile reaches 12 px past the 20 px padding: rows that
    // start there (the Up next sheet keeps a Lyrics tab of its own, further in).
    assert_laid_out(&line_rects(&scene, 0.0, 20.0), 472.0, 24.0, "the full view");

    // The side tab, in the narrowest window with Now playing's side panel: 960 px. Below
    // `wide-min` the panel is `panel-w` wide; the stage is the rest. Open, as the side tab
    // needs it.
    support::resize(scene.ui.window(), 960, 640);
    scene.ui.global::<Frame>().set_side_open(true);
    scene.settle();
    scene.ui.window().take_snapshot().expect("frame");
    let t = scene.ui.global::<Theme>();
    let stage = 960.0 - t.get_panel_w();

    // The side tab, at Large.
    data.invoke_toggle_view();
    let np = scene.ui.global::<NowPlayingData>();
    np.set_tab(2);
    np.invoke_tab_selected(2);
    scene.settle();
    scene.ui.window().take_snapshot().expect("frame");
    assert!(!data.get_showing());
    assert_laid_out(
        &line_rects(&scene, stage, 960.0),
        960.0,
        24.0,
        "the side tab",
    );
}

#[test]
fn reset_puts_the_lyrics_back_to_their_defaults_and_keeps_what_is_on() {
    use featherplay::pages::settings;
    use featherplay_store::{DesktopLyrics, StripPlace, StripSize};

    let scene = scene();
    let data = scene.ui.global::<LyricsData>();
    assert!(!data.get_resettable(), "nothing to reset at the defaults");

    // Large, the lines a second later for this song, the strip moved, larger and locked.
    data.invoke_pick_size(2);
    data.invoke_move_timing(1);
    data.invoke_move_timing(1);
    let moved = DesktopLyrics {
        on: true,
        locked: true,
        size: StripSize::Large,
        place: Some(StripPlace {
            x: 400,
            bottom: 700,
            screen: [0, 0, 1280, 760],
        }),
        hinted: true,
    };
    settings::set_desktop_lyrics(&scene.ctx, moved);
    scene.settle();
    assert!(data.get_resettable());
    assert!(saved(&scene, |c| c.nudge_ms == 1_000));

    data.invoke_reset();
    scene.settle();
    assert_eq!(data.get_size(), 1, "Medium again");
    assert_eq!(data.get_timing(), "On time");
    assert_eq!(
        settings::desktop_lyrics(),
        DesktopLyrics {
            on: true,
            hinted: true,
            ..DesktopLyrics::default()
        },
        "the strip's size, place and lock back, desktop lyrics still on"
    );
    assert!(saved(&scene, |c| c.nudge_ms == 0));
    assert!(
        scene
            .ui
            .global::<featherplay::ui::SettingsData>()
            .get_lyrics(),
        "Show lyrics stays on"
    );
    assert!(!data.get_resettable(), "the link goes once all is back");
}

#[test]
fn lyrics_timed_by_the_word_from_the_menu_is_the_setting_shown_in_settings() {
    let scene = scene();
    let menu = scene.ui.global::<LyricsMenu>();
    let settings = scene.ui.global::<featherplay::ui::SettingsData>();
    assert!(!settings.get_lyrics_word_timed(), "off by default");
    scene.ui.window().take_snapshot().expect("frame");
    menu.set_open_asked(menu.get_open_asked() + 1);
    scene.settle();
    assert!(menu.get_open(), "the ⋯ didn't open the menu");

    let switch = label::shown_where(&scene, |item, l| {
        l == "Lyrics timed by the word" && item.accessible_role() == AccessibleRole::Switch
    });
    assert_eq!(switch.len(), 1, "the menu's switch isn't on screen");
    scene.take_actions();
    switch[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
    assert!(!menu.get_open(), "the menu stayed open");
    assert!(
        settings.get_lyrics_word_timed(),
        "Settings doesn't show it on"
    );
    assert!(featherplay::pages::settings::lyrics_word_timed());
    let actions = format!("{:?}", scene.take_actions());
    assert!(actions.contains("LyricsWordTimed(true)"), "{actions}");
}

#[test]
fn lyrics_asked_by_the_word_but_timed_by_line_say_so_beside_the_tools() {
    let scene = scene_at(1700, 900);
    let data = scene.ui.global::<LyricsData>();
    let shown = |scene: &Scene| {
        label::shown_where(scene, |item, l| {
            l == "Timed by line" && item.accessible_role() == AccessibleRole::Text
        })
        .len()
    };
    assert_eq!(shown(&scene), 0, "said with lyrics timed by the word off");
    scene
        .ui
        .global::<featherplay::ui::SettingsData>()
        .invoke_toggled(featherplay::ui::SettingKey::LyricsWordTimed, true);
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    // Lyrictified or Unison may still answer with timing by the word: not said yet.
    data.set_words_pending(true);
    scene.settle();
    assert!(!data.get_timed_by_line(), "said while a source may answer");
    assert_eq!(shown(&scene), 0, "said while a source may answer");
    data.set_words_pending(false);
    scene.settle();
    assert!(
        data.get_timed_by_line(),
        "the demo song's lines have no word timing"
    );
    assert_eq!(shown(&scene), 1, "\"Timed by line\" isn't beside the tools");
    assert!(
        label::shows(&scene, "Playing from"),
        "\"Playing from\" gave way with room for both"
    );
}

#[test]
fn timed_by_line_coming_late_should_never_move_playing_from() {
    // "Playing from"'s button, where it is and how much of it shows.
    let source = |scene: &Scene| {
        label::shown_where(scene, |item, l| {
            l.starts_with("Playing from ") && item.accessible_role() == AccessibleRole::Button
        })
        .first()
        .map(label::rect)
    };
    let scene = scene();
    let data = scene.ui.global::<LyricsData>();
    scene
        .ui
        .global::<featherplay::ui::SettingsData>()
        .invoke_toggled(featherplay::ui::SettingKey::LyricsWordTimed, true);
    // A source too long for the room beside the tools: its label is cut short.
    scene
        .ui
        .global::<featherplay::ui::QueueData>()
        .set_playing_from("A playlist with a name far too long for the header's middle".into());
    let mut said = 0;
    for width in [1100, 1280, 1400, 1700] {
        support::resize(scene.ui.window(), width, 800);
        scene.settle();
        data.set_words_pending(true);
        scene.settle();
        let pending = source(&scene);
        assert!(pending.is_some(), "no \"Playing from\" at {width} px");
        data.set_words_pending(false);
        scene.settle();
        assert_eq!(
            source(&scene),
            pending,
            "\"Playing from\" moved at {width} px"
        );
        said += label::shown_where(&scene, |item, l| {
            l == "Timed by line" && item.accessible_role() == AccessibleRole::Text
        })
        .len();
    }
    assert!(said > 0, "\"Timed by line\" never came");
}

#[test]
fn timed_by_line_not_synced_and_synced_unavailable_share_the_same_header_row() {
    let scene = scene_at(1700, 900);
    let data = scene.ui.global::<LyricsData>();
    scene
        .ui
        .global::<featherplay::ui::SettingsData>()
        .invoke_toggled(featherplay::ui::SettingKey::LyricsWordTimed, true);
    data.set_words_pending(false);
    scene.settle();

    let status_rect = |scene: &Scene, text: &str| {
        let items = label::shown_where(scene, |item, l| {
            l == text && item.accessible_role() == AccessibleRole::Text
        });
        assert_eq!(items.len(), 1, "expected exactly one {text:?} status label");
        label::rect(&items[0])
    };

    let by_line = status_rect(&scene, "Timed by line");

    // Plain (unsynced) lyrics: "Not synced" in the exact same header row.
    data.set_state(LyricsState::Plain);
    data.set_synced_unavailable(false);
    scene.settle();
    let not_synced = status_rect(&scene, "Not synced");
    assert!(
        (by_line.origin.y - not_synced.origin.y).abs() < 1.0
            && (by_line.size.height - not_synced.size.height).abs() < 1.0,
        "\"Not synced\" y/h ({not_synced:?}) differs from \"Timed by line\" ({by_line:?})"
    );

    // LRCLIB outage fallback: "Synced unavailable" in the exact same header row.
    data.set_synced_unavailable(true);
    scene.settle();
    let unavailable = status_rect(&scene, "Synced unavailable");
    assert!(
        (by_line.origin.y - unavailable.origin.y).abs() < 1.0
            && (by_line.size.height - unavailable.size.height).abs() < 1.0,
        "\"Synced unavailable\" y/h ({unavailable:?}) differs from \"Timed by line\" ({by_line:?})"
    );
}
