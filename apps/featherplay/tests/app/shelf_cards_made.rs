//! Home's, Explore's and the artist page's shelves make the cards a page shows in the frame
//! they come in, and the rest, past the shelf's edge, a few a tick in the frames after
//! (`TileShelf.made`, `Shelf.made`, `ExploreShelf.made`). Nothing that shows comes late, and
//! the rest are all there soon after. On the offscreen platform at 1568x900, presenting, the
//! clock frozen.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{
    ArtistData, CardItem, ExploreData, HomeData, HomeShelfRow, ItemKind, ShelfShape,
};
use i_slint_core::items::AccessibleRole;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::support::{self, label, settle_in_frames};

const WIDTH: f32 = 1568.0;
const CARDS: usize = 30;

fn cards(prefix: &str) -> ModelRc<CardItem> {
    let items: Vec<CardItem> = (0..CARDS)
        .map(|i| CardItem {
            id: format!("MPREb_{prefix}{i}").into(),
            kind: ItemKind::Album,
            title: format!("{prefix} {i}").into(),
            subtitle: "Album".into(),
            ..Default::default()
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

/// The shelf's cards made, and those of them on screen.
fn made(scene: &Scene, prefix: &str) -> (usize, Vec<String>) {
    let tag = format!("{prefix} ");
    let mut made = 0;
    let mut shown = Vec::new();
    label::any_where(scene, |item, l| {
        if l.starts_with(&tag) && item.accessible_role() == AccessibleRole::Button {
            made += 1;
            let r = label::rect(item);
            if r.min_x() < WIDTH && r.max_x() > 0.0 {
                shown.push(l.to_owned());
            }
        }
        false
    });
    shown.sort();
    (made, shown)
}

/// What shows comes in the first frame, not every card; all of them 240 ms on.
fn check(scene: &Scene, page: &str, prefix: &str) {
    let w = scene.ui.window();
    let _ = support::frames(w, 1, |_| {});
    let (first, shown) = made(scene, prefix);
    assert!(!shown.is_empty(), "{page}: no card shows");
    assert!(
        first < CARDS,
        "{page}: the shelf's first frame made all {CARDS} cards, the ones past its edge too"
    );
    let _ = support::frames(w, 60, |_| {});
    let (all, later) = made(scene, prefix);
    assert_eq!(all, CARDS, "{page}: 240 ms on, not every card is made");
    assert_eq!(
        shown, later,
        "{page}: a card on screen came after the first frame"
    );
}

#[test]
fn shelves_make_what_shows_first_and_the_rest_soon_after() {
    let scene = Scene::new(WIDTH as u32, 900, false, true).expect("scene");
    scene.open("home").expect("home");
    scene.settle();
    support::no_shortcuts(&scene);
    offscreen::freeze_clock();

    let shelf = |prefix| HomeShelfRow {
        title: "A long shelf".into(),
        items: cards(prefix),
        shape: ShelfShape::Cards,
        ..Default::default()
    };

    // Home
    let home = scene.ui.global::<HomeData>();
    home.set_shelves(ModelRc::new(VecModel::from(vec![shelf("Tile")])));
    check(&scene, "Home", "Tile");
    home.set_shelves(Default::default());

    // Explore
    scene.open("explore").expect("explore");
    settle_in_frames(&scene);
    let explore = scene.ui.global::<ExploreData>();
    explore.set_shelves(ModelRc::new(VecModel::from(vec![shelf("ExploreCard")])));
    check(&scene, "Explore", "ExploreCard");
    explore.set_shelves(Default::default());

    // Artist
    scene.open("artist").expect("artist");
    settle_in_frames(&scene);
    let artist = scene.ui.global::<ArtistData>();
    artist.set_singles(Default::default());
    artist.set_featured(Default::default());
    artist.set_related(Default::default());
    artist.set_albums(cards("ArtistCard"));
    check(&scene, "artist", "ArtistCard");
}
