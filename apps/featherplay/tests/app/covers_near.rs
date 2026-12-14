//! Home's shelves and Library's grids ask for their cards' covers as the cards come within a
//! screen of the view, and let go of those more than another screen away (`covers::NearCards`):
//! scrolling, no card on screen ever shows its empty tile for want of a cover it had, and a
//! long page holds only the covers near what shows. On the offscreen platform (Home at
//! 1920x1245, 150 %; the grid at 1100x760, 100 %, where its 21 albums run to several screens),
//! on the big fixtures (`memory::big_fixtures`), with art on every card, decoded in real time
//! as the frames go at 240 Hz.

use std::collections::HashSet;
use std::time::Duration;

use crate::support::{bar_y, label, scene_at};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{CardItem, HomeData, LibraryData, Theme};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc};

/// The window, physical pixels, and its scale.
type Size = (u32, u32, f32);
const HOME: Size = (1920, 1245, 1.5);
const GRID: Size = (1100, 760, 1.0);

fn scene(page: &str, (w, h, scale): Size) -> Scene {
    let dir = crate::memory::big_fixtures();
    // SAFETY: set before the scene starts any other thread.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURES_DIR", dir) };
    let scene = scene_at(w, h, scale, page, false);
    scene.settle();
    let _ = crate::support::frames(scene.ui.window(), 30, |_| {});
    scene
}

/// The cards wholly on screen, below `top` (the list's top: a card scrolled under the page's
/// head is clipped) and above the bar, whose art shows the empty tile.
fn blank_cards(scene: &Scene, titles: &HashSet<String>, top: f32) -> usize {
    let w = scene.ui.window();
    let scale = w.scale_factor();
    let empty = scene.ui.global::<Theme>().get_cover_empty();
    let shot = offscreen::shown(w).expect("shown");
    let (pw, ph) = (shot.width() as f32, shot.height() as f32);
    let floor = bar_y(scene) - 40.0;
    label::shown_where(w, |_, l| titles.contains(l))
        .iter()
        .map(label::rect)
        // A card, not its title's text: the art makes it taller than a line.
        .filter(|r| r.height() > 100.0)
        .filter(|r| {
            // Near the art's top-left corner, inside its rounding and clear of a placeholder's
            // glyph in the middle.
            let (x, y) = (r.min_x() + r.width() * 0.15, r.min_y() + r.width() * 0.15);
            if x < 0.0 || r.min_y() < top || y > floor || x * scale >= pw || y * scale >= ph {
                return false;
            }
            let p = shot.as_slice()
                [(y * scale) as usize * shot.width() as usize + (x * scale) as usize];
            (p.r, p.g, p.b) == (empty.red(), empty.green(), empty.blue())
        })
        .count()
}

/// Frames at 240 Hz, the loads coming in as real time passes, `notches` of the wheel every
/// eighth frame for `events` events, then the scroll's ease; the most blank cards a frame
/// showed.
fn scroll(scene: &Scene, titles: &HashSet<String>, top: f32, events: u32, notches: f32) -> usize {
    let w = scene.ui.window();
    let size = w.size().to_logical(w.scale_factor());
    let at = LogicalPosition::new(size.width * 0.4, size.height * 0.5);
    w.dispatch_event(slint::platform::WindowEvent::PointerMoved { position: at });
    let mut worst = 0;
    for i in 0..events * 8 + 60 {
        if i < events * 8 && i % 8 == 0 {
            offscreen::wheel(w, at, notches);
        }
        std::thread::sleep(Duration::from_millis(4));
        scene.run_queued();
        offscreen::advance(crate::support::FRAME_240);
        offscreen::present(w).expect("present");
        worst = worst.max(blank_cards(scene, titles, top));
    }
    worst
}

/// Where the list's first cards start, scrolled to the top: the list's top.
fn list_top(scene: &Scene, titles: &HashSet<String>) -> f32 {
    label::shown_where(scene.ui.window(), |_, l| titles.contains(l))
        .iter()
        .map(label::rect)
        .filter(|r| r.height() > 100.0)
        .map(|r| r.min_y())
        .fold(f32::MAX, f32::min)
}

fn titles(models: impl Iterator<Item = ModelRc<CardItem>>) -> HashSet<String> {
    models
        .flat_map(|m| m.iter().map(|c| c.title.to_string()).collect::<Vec<_>>())
        .filter(|t| !t.is_empty())
        .collect()
}

fn home_cards(scene: &Scene) -> Vec<CardItem> {
    let d = scene.ui.global::<HomeData>();
    d.get_shelves()
        .iter()
        .flat_map(|s| s.items.iter().collect::<Vec<_>>())
        .collect()
}

#[test]
fn home_scrolled_down_and_back_never_shows_an_empty_card_and_keeps_only_the_near_covers() {
    let scene = scene("home", HOME);
    let titles = titles(
        scene
            .ui
            .global::<HomeData>()
            .get_shelves()
            .iter()
            .map(|s| s.items),
    );
    // The page runs up under the clear top bar, whose controls may cover a card's corner.
    let top = scene.ui.global::<Theme>().get_page_top();
    assert_eq!(
        blank_cards(&scene, &titles, top),
        0,
        "Home opened with empty cards"
    );
    let down = scroll(&scene, &titles, top, 12, -8.0);
    let with = |cards: &[CardItem]| cards.iter().filter(|c| c.cover.size().width > 0).count();
    let cards = home_cards(&scene);
    let at_end = with(&cards);
    // The first shelves are far above: their covers went.
    let first = scene
        .ui
        .global::<HomeData>()
        .get_shelves()
        .row_data(0)
        .expect("a shelf");
    assert_eq!(
        with(&first.items.iter().collect::<Vec<_>>()),
        0,
        "the top shelf kept its covers"
    );
    let up = scroll(&scene, &titles, top, 12, 8.0);
    println!(
        "Home: {} cards, {at_end} with covers at the end; most empty cards in a frame: {down} down, {up} up",
        cards.len()
    );
    assert!(at_end < cards.len(), "every card kept its cover");
    assert_eq!(down + up, 0, "cards on screen waited for their covers");
}

#[test]
fn a_library_grid_scrolled_never_shows_an_empty_card_and_lets_far_covers_go() {
    let scene = scene("library-albums", GRID);
    let d = scene.ui.global::<LibraryData>();
    let titles = titles(std::iter::once(d.get_cards()));
    let top = list_top(&scene, &titles);
    assert_eq!(
        blank_cards(&scene, &titles, top),
        0,
        "the grid opened with empty cards"
    );
    let down = scroll(&scene, &titles, top, 12, -8.0);
    let cards: Vec<CardItem> = d.get_cards().iter().collect();
    let first = cards.first().expect("cards");
    let last = cards.last().expect("cards");
    assert_eq!(
        first.cover.size().width,
        0,
        "the grid's first card kept its cover"
    );
    assert!(
        last.cover.size().width > 0,
        "the grid's last card has no cover"
    );
    let up = scroll(&scene, &titles, top, 12, 8.0);
    assert!(
        d.get_cards()
            .row_data(0)
            .is_some_and(|c| c.cover.size().width > 0),
        "the first card's cover didn't come back"
    );
    println!(
        "Library albums: {} cards; most empty in a frame: {down} down, {up} up",
        cards.len()
    );
    assert_eq!(down + up, 0, "cards on screen waited for their covers");
}
