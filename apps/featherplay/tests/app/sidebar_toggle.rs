//! The sidebar folded to its rail by the user (issue #19), on the offscreen platform with
//! fixture data (no window is shown): the toggle, pressed by its label, folds the sidebar and
//! unfolds it, the page taking the room, and the choice is saved and comes back at the next
//! start; Ctrl+B does the same, and where the rail is forced opens the drawer instead; on the
//! rail, a cover names its playlist in a tip beside it.

use featherplay::controller::{AccountAction, Action, Change};
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, SidebarData, Theme};
use featherplay_store::{Paths, Settings};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, SharedString};

use crate::support::{self, label};

/// Home at `width` × 800, still, with the keys in the window.
fn home(width: u32) -> Scene {
    let scene = Scene::new(width, 800, true, false).expect("scene");
    scene.open("home").expect("page");
    scene.settle();
    scene
        .ui
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene
}

/// The sidebar choices the window saved since the last call.
fn saved(scene: &Scene) -> Vec<bool> {
    scene
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::Account(AccountAction::Set(Change::SidebarCollapsed(c))) => Some(c),
            _ => None,
        })
        .collect()
}

fn ctrl_b(scene: &Scene) {
    let w = scene.ui.window();
    let (ctrl, b): (SharedString, SharedString) = (Key::Control.into(), "b".into());
    w.dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    w.dispatch_event(WindowEvent::KeyPressed { text: b.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text: b });
    w.dispatch_event(WindowEvent::KeyReleased { text: ctrl });
    scene.settle();
}

#[test]
fn the_toggle_folds_and_unfolds_the_sidebar_and_the_choice_is_saved() {
    let scene = home(1400);
    let theme = scene.ui.global::<Theme>();
    assert_eq!(scene.ui.get_page_x(), theme.get_sidebar_w());
    scene.take_actions();
    let at = |name: &str| label::rects(&scene, name)[0].min_x();
    let (toggle, back, forward) = (at("Sidebar"), at("Back"), at("Forward"));

    label::press(&scene, "Sidebar");
    assert_eq!(scene.ui.get_page_x(), theme.get_rail_w(), "not folded");
    assert_eq!(scene.ui.get_page_width(), 1400.0 - theme.get_rail_w());
    assert!(scene.ui.global::<Frame>().get_sidebar_collapsed());
    assert_eq!(saved(&scene), [true]);
    // The toggle, Back and Forward stand still; beside a rail the user chose, the search field
    // after them keeps its full width (440 px beside the forced rail, the text's room 48 px
    // in from its start).
    let x = |name: &str| label::rects(&scene, name)[0].min_x();
    let folded = (x("Sidebar"), x("Back"), x("Forward"));
    if cfg!(windows) {
        assert_eq!(folded, (toggle, back, forward));
    } else {
        // Under the system's title bar the row leads the window (12, 52, 92), and on the
        // rail the toggle sits on its axis (18, 84, 124).
        assert_eq!((toggle, back, forward), (12.0, 52.0, 92.0));
        assert_eq!(folded, (18.0, 84.0, 124.0));
    }
    let field = label::rects(&scene, "Search")[0];
    assert!(
        field.width() > 440.0 - 48.0,
        "the field narrowed: {field:?}"
    );

    label::press(&scene, "Sidebar");
    assert_eq!(scene.ui.get_page_x(), theme.get_sidebar_w(), "not unfolded");
    assert_eq!(saved(&scene), [false]);
}

/// The choice saved by a run: the next start opens folded, at once.
#[test]
fn a_folded_sidebar_comes_back_folded_at_the_next_start() {
    let paths = Paths::resolve();
    let mut settings = Settings::load(&paths);
    Change::SidebarCollapsed(true).apply(&mut settings);
    settings.save(&paths).expect("settings saved");

    let scene = home(1400);
    assert_eq!(
        scene.ui.get_page_x(),
        scene.ui.global::<Theme>().get_rail_w()
    );
    assert!(scene.ui.global::<Frame>().get_sidebar_collapsed());
}

#[test]
fn ctrl_b_folds_the_sidebar_and_where_the_rail_is_forced_opens_the_drawer() {
    let scene = home(1400);
    let (theme, frame) = (scene.ui.global::<Theme>(), scene.ui.global::<Frame>());
    ctrl_b(&scene);
    assert_eq!(
        scene.ui.get_page_x(),
        theme.get_rail_w(),
        "Ctrl+B didn't fold it"
    );
    ctrl_b(&scene);
    assert_eq!(
        scene.ui.get_page_x(),
        theme.get_sidebar_w(),
        "nor unfold it"
    );

    // At 1000 px the rail is forced: the full sidebar opens over it as the drawer, and the
    // choice is left as it was.
    support::resize(scene.ui.window(), 1000, 800);
    scene.settle();
    ctrl_b(&scene);
    assert!(frame.get_drawer_open(), "no drawer over the forced rail");
    assert_eq!(scene.ui.get_page_x(), theme.get_rail_w(), "the page moved");
    let library = label::rects(&scene, "Library");
    assert!(
        library.iter().any(|r| r.width() > 200.0),
        "the drawer isn't the full sidebar: {library:?}"
    );
    ctrl_b(&scene);
    assert!(!frame.get_drawer_open(), "Ctrl+B didn't close it");
    assert!(!frame.get_sidebar_collapsed());
}

#[test]
fn on_the_rail_a_cover_names_its_playlist_in_a_tip_beside_it() {
    let scene = home(1000);
    let item = scene
        .ui
        .global::<SidebarData>()
        .get_items()
        .row_data(0)
        .expect("a playlist in the list");
    let row = label::rects(&scene, &item.title)
        .into_iter()
        .find(|r| r.max_x() <= 72.0)
        .expect("the playlist's row on the rail");
    let (title, line) = (item.title.as_str(), item.subtitle.as_str());
    assert!(!line.is_empty(), "the fixture's playlist has no line");
    let beside = |text: &str| {
        label::rects(&scene, text)
            .into_iter()
            .any(|r| r.min_x() >= 72.0 && r.min_y() <= row.max_y() && r.max_y() >= row.min_y())
    };
    assert!(!beside(title), "a tip before the pointer came");

    let c = row.center();
    support::point(&scene, LogicalPosition::new(c.x, c.y));
    scene.settle();
    assert!(
        beside(title) && beside(line),
        "no tip names {title:?}, {line:?}"
    );

    support::point(&scene, LogicalPosition::new(600.0, 400.0));
    scene.settle();
    assert!(!beside(title), "the tip stayed after the pointer left");
}
