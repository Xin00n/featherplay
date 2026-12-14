//! A playlist removed from the library another way than its page's bookmark (the sidebar's
//! ⋯ › Remove from library, or Delete… for the account's own), on the offscreen platform with
//! fixture data (the fixtures take every write and still list the playlist after it, as the
//! service does for a while; nothing goes out): the page shows it unsaved when opened again,
//! and the lists don't bring it back.

use featherplay::snapshot::Scene;
use featherplay::ui::{HomeData, LibraryData, PlaylistData, PlaylistMenu, SidebarData, Theme};
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalPosition, Model};

use crate::support::{click, click_with, label};

/// Whether the sidebar lists playlist `id`.
fn listed(scene: &Scene, id: &str) -> bool {
    let items = scene.ui.global::<SidebarData>().get_items();
    items.iter().any(|i| i.id == id)
}

/// The middle of the first shown element labelled `name` that starts in the sidebar (the
/// sidebar and its menus, not the page beside them).
fn in_sidebar(scene: &Scene, name: &str) -> LogicalPosition {
    let side = scene.ui.global::<Theme>().get_sidebar_w();
    let found = label::shown_where(scene, |item, l| {
        l == name && label::rect(item).min_x() < side
    });
    let c = label::rect(found.first().expect("in the sidebar")).center();
    LogicalPosition::new(c.x, c.y)
}

#[test]
fn a_playlist_removed_elsewhere_stays_removed() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    let ui = &scene.ui;
    scene.open("playlist-other").expect("playlist");
    scene.settle();
    let data = ui.global::<PlaylistData>();
    let id = data.get_id().to_string();
    assert!(!data.get_saved());
    label::click(&scene, "Save to library");
    scene.settle();
    assert!(data.get_saved());
    // The fixtures' library doesn't list it: the save is laid over the sidebar's list, at
    // its top.
    let first = ui
        .global::<SidebarData>()
        .get_items()
        .row_data(0)
        .expect("an entry");
    assert_eq!(
        first.id, id,
        "the saved playlist isn't first in the sidebar"
    );

    // Removed from the sidebar's menu instead of the bookmark.
    let at = in_sidebar(&scene, &first.title);
    click_with(&scene, at, PointerEventButton::Right);
    assert_eq!(ui.global::<PlaylistMenu>().get_item().id, id);
    click(&scene, in_sidebar(&scene, "Remove from library"));
    scene.settle();
    assert!(
        !listed(&scene, &id),
        "the removed playlist came back in the sidebar"
    );

    // Its page again: the bookmark is empty, so a click saves rather than removes.
    scene.open("playlist-other").expect("playlist");
    scene.settle();
    assert!(!data.get_saved(), "the page still shows it saved");
    assert!(!listed(&scene, &id));
}

/// A library playlist removed with the sidebar's ⋯ › Remove from library leaves the sidebar
/// though the service (here, the fixtures) still lists it for a while after the write.
#[test]
fn a_library_playlist_removed_from_the_sidebar_leaves_it() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    let ui = &scene.ui;
    scene.open("home").expect("home");
    scene.settle();
    let items: Vec<_> = ui.global::<SidebarData>().get_items().iter().collect();
    let removable = items.iter().find(|item| {
        let at = in_sidebar(&scene, &item.title);
        click_with(&scene, at, PointerEventButton::Right);
        let offered = label::shows(&scene, "Remove from library");
        if !offered {
            ui.global::<PlaylistMenu>().invoke_close();
            scene.settle();
        }
        offered
    });
    let item = removable.expect("a saved playlist in the fixtures' sidebar");
    click(&scene, in_sidebar(&scene, "Remove from library"));
    scene.settle();
    assert!(
        !listed(&scene, &item.id),
        "the removed playlist stayed in the sidebar"
    );
}

/// The account's own playlist deleted with the sidebar's ⋯ › Delete… and its confirmation,
/// while Library › Playlists shows: it leaves the sidebar, the Library page and Home's
/// Shortcuts though the service (here, the fixtures) still lists it for a while after the
/// write.
#[test]
fn an_own_playlist_deleted_from_the_sidebar_leaves_the_lists() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    let ui = &scene.ui;
    scene.open("home").expect("home");
    scene.settle();
    let own = ui
        .global::<SidebarData>()
        .get_playlists()
        .row_data(0)
        .expect("the account's own playlist");
    let in_shortcuts = |scene: &Scene| {
        let tiles = scene.ui.global::<HomeData>().get_shortcuts();
        tiles.iter().any(|s| s.id == own.id)
    };
    assert!(
        in_shortcuts(&scene),
        "the fixtures' own playlist isn't in Shortcuts"
    );
    scene.open("library-playlists").expect("library");
    scene.settle();
    let in_library = |scene: &Scene| {
        let cards = scene.ui.global::<LibraryData>().get_cards();
        cards.iter().any(|c| c.id == own.id)
    };
    assert!(listed(&scene, &own.id) && in_library(&scene));

    click_with(
        &scene,
        in_sidebar(&scene, &own.title),
        PointerEventButton::Right,
    );
    assert_eq!(ui.global::<PlaylistMenu>().get_item().id, own.id);
    click(&scene, in_sidebar(&scene, "Delete…"));
    scene.settle();
    label::click(&scene, "Delete");
    scene.settle();
    assert!(
        !listed(&scene, &own.id),
        "the deleted playlist stayed in the sidebar"
    );
    assert!(
        !in_library(&scene),
        "the deleted playlist stayed in Library"
    );

    scene.open("home").expect("home");
    scene.settle();
    assert!(
        !in_shortcuts(&scene),
        "the deleted playlist stayed in Shortcuts"
    );
}
