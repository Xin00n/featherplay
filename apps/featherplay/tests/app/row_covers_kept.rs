//! A long song list scrolled from top to bottom keeps only the covers of the rows near those
//! on screen (`TrackList::rows_shown`, and Up next's own): the rows far off let theirs go,
//! the rows on screen show their own, a cover that arrives after its row scrolled far off
//! isn't kept, and scrolled back, the rows get theirs again. On the offscreen platform with
//! the covers already in the disk cache (nothing is fetched).

use std::path::Path;
use std::time::Duration;

use featherplay::offscreen::Pump;
use featherplay::pages::content::TrackList;
use featherplay::ui::{AppWindow, Frame, QueueData, Theme, TrackRow};
use featherplay::{busy, queue_panel};
use featherplay_core::model::Track;
use slint::{ComponentHandle, Model, ModelRc};

use crate::support;
use crate::upnext_rows::{cache_cover, play, shown_colour, shows, track};

const WAIT: Duration = Duration::from_secs(10);
/// Songs in the list: several times the rows kept.
const SONGS: usize = 400;
/// Rows on screen at once, as a list in a window 800 px tall shows them.
const SCREEN: usize = 12;
/// The most rows that may hold a cover: those on screen, `KEEP` (60) either side.
const MOST: usize = SCREEN + 2 * 60;

/// The covers asked for so far, in.
fn settle(pump: &Pump) {
    assert!(pump.until(|| busy::pending() == 0, WAIT), "the covers came");
}

fn covered(rows: &ModelRc<TrackRow>) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, r)| shown_colour(r).is_some())
        .map(|(i, _)| i)
        .collect()
}

fn songs(home: &str) -> (support::Bare, Vec<Track>) {
    let home =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{home}-{}", std::process::id()));
    let cache = home.join("cache");
    let _ = std::fs::remove_dir_all(&cache);
    for i in 0..SONGS {
        cache_cover(&cache, i);
    }
    let bare = support::bare(cache, None);
    bare.ui
        .window()
        .set_size(slint::PhysicalSize::new(1280, 800));
    bare.ui.global::<Theme>().set_still(true);
    (bare, (0..SONGS).map(track).collect())
}

fn shut(bare: support::Bare) {
    let support::Bare { ui, runtime, .. } = bare;
    drop::<AppWindow>(ui);
    runtime.shutdown_timeout(Duration::from_secs(1));
}

#[test]
fn a_long_list_keeps_the_covers_near_the_rows_on_screen() {
    let (bare, tracks) = songs("row-covers-kept");
    let (ctx, pump) = (&bare.ctx, &bare.pump);
    let (mut list, rows) = TrackList::new(tracks, ctx);

    // Covers asked for as rows showed, then scrolled far off before they came: not kept.
    list.rows_shown(&ctx.covers, 200, 211);
    list.rows_shown(&ctx.covers, 0, SCREEN as i32 - 1);
    settle(pump);
    assert!(
        covered(&rows).iter().all(|&i| i < SCREEN + 60),
        "a late cover landed far off: {:?}",
        covered(&rows)
    );

    // Scrolled down to the end a few rows at a time: each row asks for its cover as it shows
    // (`cover-needed`), and the list says which rows show.
    let mut most = 0;
    for first in (0..=SONGS - SCREEN).step_by(4) {
        let last = first + SCREEN - 1;
        for i in first..=last {
            list.need_cover(&ctx.covers, i);
        }
        list.rows_shown(&ctx.covers, first as i32, last as i32);
        settle(pump);
        most = most.max(covered(&rows).len());
    }
    assert!(most <= MOST, "{most} rows held covers at once, of {SONGS}");
    let (first, last) = (SONGS - SCREEN, SONGS - 1);
    for i in first..=last {
        let row = rows.row_data(i).expect("row");
        assert!(shows(&row, i), "row {i} on screen shows its own cover");
    }
    assert!(
        covered(&rows).iter().all(|&i| i + 60 >= first),
        "a row far above the screen kept its cover: {:?}",
        covered(&rows)
    );

    // Back at the top: the rows on screen have their covers again, from the covers' memory.
    list.rows_shown(&ctx.covers, 0, SCREEN as i32 - 1);
    for i in 0..SCREEN {
        let row = rows.row_data(i).expect("row");
        assert!(shows(&row, i), "row {i} got its cover back");
    }
    drop(list);
    shut(bare);
}

#[test]
fn up_next_scrolled_through_a_long_queue_keeps_the_covers_near_the_rows_on_screen() {
    let (bare, _) = songs("upnext-covers-kept");
    let (ui, ctx, pump) = (&bare.ui, &bare.ctx, &bare.pump);
    ui.global::<Frame>().set_queue_open(true);
    let all: Vec<usize> = (0..SONGS).collect();
    play(ctx, &all);
    let rows = ui.global::<QueueData>().get_upcoming();
    let upcoming = SONGS - 1;

    let mut most = 0;
    for first in (0..=upcoming - SCREEN).step_by(4) {
        queue_panel::rows_shown(ctx, 0, first as i32, (first + SCREEN - 1) as i32);
        settle(pump);
        most = most.max(covered(&rows).len());
    }
    assert!(
        most <= MOST,
        "{most} rows held covers at once, of {upcoming}"
    );
    let first = upcoming - SCREEN;
    for i in first..upcoming {
        let row = rows.row_data(i).expect("row");
        assert!(shows(&row, i + 1), "row {i} on screen shows its own cover");
    }

    // Back at the top: the rows on screen have their covers again.
    queue_panel::rows_shown(ctx, 0, 0, SCREEN as i32 - 1);
    settle(pump);
    for i in 0..SCREEN {
        let row = rows.row_data(i).expect("row");
        assert!(shows(&row, i + 1), "row {i} got its cover back");
    }
    assert!(
        covered(&rows).iter().all(|&i| i < SCREEN + 60),
        "{:?}",
        covered(&rows)
    );
    shut(bare);
}
