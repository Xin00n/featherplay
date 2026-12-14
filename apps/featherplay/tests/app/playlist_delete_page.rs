//! Where the window stays after the sidebar's ⋯ › Delete… or Remove from library, on the
//! offscreen platform with fixture data (the fixtures take every write; nothing goes out):
//! Library › Playlists and any other page stay put, so several playlists can go one after
//! another; only the gone playlist's own page leaves, back to the page before it (issue #35).

use featherplay::router::{LibraryTab, Page};
use featherplay::snapshot::Scene;
use featherplay::ui::{LibraryData, PlaylistData, SidebarData, Theme};
use featherplay_core::model::PlaylistId;
use featherplay_ytm::convert::bare_playlist_id;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalPosition, Model};

use crate::support::{click, click_with, label};

/// The middle of the first shown element labelled `name` that starts in the sidebar.
fn in_sidebar(scene: &Scene, name: &str) -> LogicalPosition {
    let side = scene.ui.global::<Theme>().get_sidebar_w();
    let found = label::shown_where(scene, |item, l| {
        l == name && label::rect(item).min_x() < side
    });
    let c = label::rect(
        found
            .first()
            .unwrap_or_else(|| panic!("no {name:?} in the sidebar")),
    )
    .center();
    LogicalPosition::new(c.x, c.y)
}

/// The sidebar's `i`th playlist: (id, title).
fn playlist(scene: &Scene, i: usize) -> (String, String) {
    let p = scene
        .ui
        .global::<SidebarData>()
        .get_playlists()
        .row_data(i)
        .expect("a fixture playlist");
    (p.id.to_string(), p.title.to_string())
}

/// Deletes the sidebar's playlist titled `title` through its menu and the confirmation.
fn delete(scene: &Scene, title: &str) {
    click_with(scene, in_sidebar(scene, title), PointerEventButton::Right);
    click(scene, in_sidebar(scene, "Delete…"));
    scene.settle();
    label::click(scene, "Delete");
    scene.settle();
}

/// Removes the sidebar's saved playlist titled `title` from the library through its menu.
fn remove(scene: &Scene, title: &str) {
    click_with(scene, in_sidebar(scene, title), PointerEventButton::Right);
    click(scene, in_sidebar(scene, "Remove from library"));
    scene.settle();
}

const PLAYLISTS: Page = Page::Library {
    tab: LibraryTab::Playlists,
};

#[test]
fn library_playlists_stays_after_a_delete_and_a_removal() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("library-playlists").expect("library");
    scene.settle();
    let (_, own) = playlist(&scene, 0);
    let (_, saved) = playlist(&scene, 1);
    assert_eq!(scene.ctx.current_page(), PLAYLISTS);

    delete(&scene, &own);
    assert_eq!(
        scene.ctx.current_page(),
        PLAYLISTS,
        "a delete left Library › Playlists"
    );
    remove(&scene, &saved);
    assert_eq!(
        scene.ctx.current_page(),
        PLAYLISTS,
        "Remove from library left Library › Playlists"
    );
}

#[test]
fn another_page_stays_after_a_delete() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("album").expect("album");
    scene.settle();
    let album = scene.ctx.current_page();
    assert!(matches!(album, Page::Album { .. }));
    let (_, own) = playlist(&scene, 0);
    delete(&scene, &own);
    assert_eq!(scene.ctx.current_page(), album, "a delete left the album");
}

/// The usual way to clear out playlists: open one from Library › Playlists, delete it with
/// the page's ⋯, and land back on Library › Playlists. Back doesn't lead to it again.
#[test]
fn a_deleted_playlists_page_goes_back_to_library_playlists() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("library-playlists").expect("library");
    scene.settle();
    let (own_id, own) = playlist(&scene, 0);
    // Opened as its Library card opens it.
    let card = scene
        .ui
        .global::<LibraryData>()
        .get_cards()
        .iter()
        .find(|c| bare_playlist_id(&c.id) == own_id)
        .expect("the own playlist's card in Library");
    let page = Page::Playlist {
        id: PlaylistId(card.id.to_string()),
    };
    scene.ctx.navigate(page.clone());
    scene.settle();
    assert_eq!(scene.ui.global::<PlaylistData>().get_title(), own);

    label::click(&scene, "More");
    label::click(&scene, "Delete…");
    label::click(&scene, "Delete");
    scene.settle();
    assert_eq!(
        scene.ctx.current_page(),
        PLAYLISTS,
        "deleting from the playlist's page didn't go back to Library › Playlists"
    );
    scene.ctx.back();
    scene.settle();
    assert_ne!(
        scene.ctx.current_page(),
        page,
        "Back led to the deleted playlist"
    );
}
