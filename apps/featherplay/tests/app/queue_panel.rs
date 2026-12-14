//! The Up next panel's pointer handling, on the offscreen platform (no window is shown):
//! drag to reorder, click to play, the × on hover to remove. A row lights (its hover tile and
//! ×) only while the pointer is on that row, and only once the pointer has moved onto it: a
//! row that slides under a resting pointer (the list shifted when a row was played or
//! removed) stays quiet, and a row that slid away from the pointer doesn't keep its hover.

use std::cell::RefCell;
use std::rc::Rc;

use featherplay::offscreen;
use featherplay::ui::{AppWindow, Frame, QueueData, Theme, TrackRow};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, VecModel};

use crate::support::{click, point, press, release};

fn row(id: &str) -> TrackRow {
    TrackRow {
        id: id.into(),
        title: format!("Title {id}").into(),
        artist: "Artist".into(),
        duration: "3:00".into(),
        ..Default::default()
    }
}

fn rows(ids: &[&str]) -> Rc<VecModel<TrackRow>> {
    Rc::new(VecModel::from(
        ids.iter().map(|id| row(id)).collect::<Vec<_>>(),
    ))
}

/// The panel is 400 px on the right at 1280 px; its list starts below the tabs (64), the
/// header (Clear alone, 32 + 8: there's no "Playing from" here) and the pinned row (56 + 8).
/// Rows are 56 px.
const PANEL_X: f32 = 1280.0 - 400.0;
fn row_y(i: usize) -> f32 {
    64.0 + 40.0 + 56.0 + 8.0 + i as f32 * 56.0 + 28.0
}

fn at(x: f32, y: f32) -> LogicalPosition {
    LogicalPosition::new(x, y)
}

/// On row `i`'s title.
fn on_row(i: usize) -> LogicalPosition {
    at(PANEL_X + 120.0, row_y(i))
}

/// Whether row `i` shows the hover tile: the pixel left of its cover differs from the same
/// pixel on row 6, which the pointer never visits.
fn lit(w: &slint::Window, i: usize) -> bool {
    slint::platform::update_timers_and_animations();
    let shot = w.take_snapshot().expect("snapshot");
    let px = |y: f32| shot.as_slice()[y as usize * shot.width() as usize + PANEL_X as usize + 20];
    px(row_y(i)) != px(row_y(6))
}

/// One test: the platform can be installed once per process.
#[test]
fn drag_reorders_click_plays_hover_removes_and_follows_the_pointer() {
    let _pump = offscreen::install().expect("platform");
    let ui = AppWindow::new().expect("window");
    ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
    ui.global::<Theme>().set_still(true);
    ui.show().expect("show");
    let w = ui.window();

    let data = ui.global::<QueueData>();
    data.set_current(row("now"));
    data.set_has_current(true);
    data.set_upcoming(ModelRc::from(rows(&["a", "b", "c", "d", "e"])));
    ui.global::<Frame>().set_queue_open(true);

    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    let l = log.clone();
    data.on_move(move |from, to| l.borrow_mut().push(format!("move {from} {to}")));
    let l = log.clone();
    data.on_play(move |i| l.borrow_mut().push(format!("play {i}")));
    let l = log.clone();
    data.on_play_next(move |i| l.borrow_mut().push(format!("play next {i}")));
    let l = log.clone();
    data.on_remove(move |i| l.borrow_mut().push(format!("remove {i}")));

    // Drag the first row down two rows.
    press(w, on_row(0));
    for step in 1..=10 {
        point(w, at(PANEL_X + 120.0, row_y(0) + step as f32 * 11.2));
    }
    release(w, on_row(2));
    assert_eq!(*log.borrow(), ["move 0 2"], "a drag reorders");

    // A click (no movement) plays the row.
    log.borrow_mut().clear();
    click(w, on_row(3));
    assert_eq!(*log.borrow(), ["play 3"], "a click plays");

    // A small wobble is still a click, not a drag.
    log.borrow_mut().clear();
    press(w, on_row(1));
    let wobble = at(PANEL_X + 120.0, row_y(1) + 2.0);
    point(w, wobble);
    release(w, wobble);
    assert_eq!(*log.borrow(), ["play 1"], "a wobble is a click");

    // The Play next button moves an upcoming track to the front.
    log.borrow_mut().clear();
    let play_next_x = 1280.0 - 16.0 - 8.0 - 54.0;
    click(w, at(play_next_x, row_y(3)));
    assert_eq!(
        *log.borrow(),
        ["play next 3"],
        "Play next moves the selected track to the front"
    );
    point(w, at(300.0, 400.0));

    // Row 0 is already next, so clicking at Play next's x-coordinate plays it instead.
    log.borrow_mut().clear();
    click(w, at(play_next_x, row_y(0)));
    assert_eq!(
        *log.borrow(),
        ["play 0"],
        "row 0 hides Play next so clicking there plays it"
    );
    point(w, at(300.0, 400.0));

    // Hovering shows the × at the row's right end; it removes the row.
    log.borrow_mut().clear();
    click(w, at(1280.0 - 16.0 - 4.0 - 18.0, row_y(4)));
    assert_eq!(*log.borrow(), ["remove 4"], "the × removes");
    point(w, at(300.0, 400.0));

    let ids = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];

    // Plain hover lights the row under the pointer, and only that one.
    data.set_upcoming(ModelRc::from(rows(&ids)));
    point(w, on_row(1));
    assert!(lit(w, 1), "hovering a row lights it");
    assert!(!lit(w, 0), "the row above stays quiet");
    point(w, at(300.0, 400.0));
    assert!(!lit(w, 1), "leaving the row clears it");

    // A row is removed above the hovered one: the hovered row slides up, away from the
    // pointer, and the one below slides under it.
    let model = rows(&ids);
    data.set_upcoming(ModelRc::from(model.clone()));
    point(w, on_row(1));
    assert!(lit(w, 1), "hovering a row lights it");
    model.remove(0);
    assert!(
        !lit(w, 0),
        "the row that slid away from the pointer kept its hover"
    );
    assert!(
        !lit(w, 1),
        "the row that slid under the resting pointer lit up"
    );
    // Windows sends a move at the same place now and then (a window above changed).
    point(w, on_row(1));
    assert!(
        !lit(w, 1),
        "a move without movement lit the row that slid under the pointer"
    );
    point(w, at(PANEL_X + 124.0, row_y(1) + 1.0));
    assert!(lit(w, 1), "moving the pointer lights the row it's on");
    point(w, at(300.0, 400.0));

    // Clicking a row plays it: the controller's next state drops it from the list, so the
    // next row takes its place under the pointer.
    data.set_upcoming(ModelRc::from(rows(&ids)));
    click(w, on_row(0));
    data.set_upcoming(ModelRc::from(rows(&ids[1..])));
    point(w, on_row(0));
    assert!(
        !lit(w, 0),
        "the next row lit up under the pointer that played the row before it"
    );
    point(w, at(PANEL_X + 124.0, row_y(0) + 1.0));
    assert!(lit(w, 0), "moving the pointer lights the row it's on");
    point(w, at(300.0, 400.0));

    // Play next moves the hovered row to the front: neither the row that moved away nor
    // the row that slid under the resting pointer stays lit.
    let model = rows(&ids);
    data.set_upcoming(ModelRc::from(model.clone()));
    point(w, on_row(3));
    assert!(lit(w, 3), "hovering row 3 lights it");
    let moved = model.row_data(3).unwrap();
    model.remove(3);
    model.insert(0, moved);
    assert!(!lit(w, 0), "the row moved to the front kept its hover");
    assert!(
        !lit(w, 3),
        "the row that slid under the resting pointer lit up"
    );
    point(w, on_row(3));
    assert!(
        !lit(w, 3),
        "a move without movement lit the row that slid under the pointer"
    );
}
