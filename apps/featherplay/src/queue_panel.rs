//! The Up next panel (ui/queue_panel.slint); the now-playing page's Up next
//! tab shows the same `QueueData`. Edits are applied to the list at once and sent to the
//! controller, whose state then confirms them; the panel's open state is saved in the
//! settings and restored at startup. Now playing's "Playing from" opens the queue's source
//! from here too.
//!
//! A new state edits the rows in place when only a few changed (the next song drops the first
//! row), and covers are asked for only for the rows on screen and a few either side
//! (`ShownRows`, through `prepare`): a queue of thousands decodes a screenful, and the covers of
//! rows scrolled far off are let go of, so scrolling through it doesn't keep them all.
//!
//! The rows are the queue's own tracks as the controller's state shares them
//! (`SharedTracks`), each row made as Slint asks for it (`UpNext`): a queue of thousands holds
//! no rows of its own, only the covers near the screen.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use featherplay_core::model::Track;
use slint::{ComponentHandle, Image, Model, ModelNotify, ModelRc, ModelTracker, SharedString};

use crate::app::Ctx;
use crate::controller::{Action, PlayerState, QueueAction, SharedTracks};
use crate::router::Page;
use crate::ui::{Frame, NowPlayingData, QueueData, SongList, TrackRow};
use crate::ui_bridge::{shown, to_row, to_rows};

/// Row covers, in logical pixels.
const COVER: u32 = 40;
/// Rows either side of those on screen whose covers are asked for too: a scroll's next.
const AHEAD: usize = 10;
/// Rows either side of those on screen whose covers are kept; those further off are let go of
/// (asked for again as they come back, from the covers' in-memory cache while it has them).
const KEEP: usize = 60;
/// A change of more rows than this (gone and added, not counting songs added at the end)
/// builds the list again rather than editing it row by row.
const EDIT_MAX: usize = 32;

/// Up next's rows (`QueueData.upcoming`): row `k` is `tracks[order[k]]`, made when Slint asks
/// for it, with its song's cover when one is in.
#[derive(Default)]
struct UpNext {
    /// The upcoming tracks, shared with the controller's state.
    tracks: RefCell<SharedTracks>,
    /// Which of `tracks` each row shows, after an edit made here (a move, a removal) until
    /// the controller's state has it; `None`: all of them, in order.
    order: RefCell<Option<Vec<usize>>>,
    /// The covers of the songs on screen and near, by id: `None` asked for, not in yet.
    covers: RefCell<HashMap<SharedString, Option<Image>>>,
    notify: ModelNotify,
}

impl UpNext {
    /// Which of `tracks` row `k` shows.
    fn at(&self, k: usize) -> Option<usize> {
        match &*self.order.borrow() {
            Some(order) => order.get(k).copied(),
            None => (k < self.tracks.borrow().len()).then_some(k),
        }
    }

    /// Row `k`'s song id and cover URL, without copying the track.
    fn id_url(&self, k: usize) -> Option<(SharedString, Option<String>)> {
        let j = self.at(k)?;
        let tracks = self.tracks.borrow();
        let t = tracks.get(j)?;
        Some((t.id.0.as_str().into(), t.thumbnail.clone()))
    }

    fn id_is(&self, k: usize, id: &str) -> bool {
        self.at(k)
            .and_then(|j| self.tracks.borrow().get(j).map(|t| t.id.0 == id))
            .unwrap_or(false)
    }

    /// The order the rows show the tracks in, to edit: the rows move, the tracks don't.
    fn edit_order(&self) -> std::cell::RefMut<'_, Vec<usize>> {
        let len = self.tracks.borrow().len();
        std::cell::RefMut::map(self.order.borrow_mut(), |o| {
            o.get_or_insert_with(|| (0..len).collect())
        })
    }

    /// Tells Slint the rows of `id` in `rows` changed (its cover came or went).
    fn changed(&self, id: &str, rows: impl Iterator<Item = usize>) {
        for k in rows {
            if self.id_is(k, id) {
                self.notify.row_changed(k);
            }
        }
    }
}

impl Model for UpNext {
    type Data = TrackRow;

    fn row_count(&self) -> usize {
        match &*self.order.borrow() {
            Some(order) => order.len(),
            None => self.tracks.borrow().len(),
        }
    }

    fn row_data(&self, k: usize) -> Option<TrackRow> {
        let j = self.at(k)?;
        let tracks = self.tracks.borrow();
        let mut row = to_row(tracks.get(j)?, k);
        if let Some(Some(cover)) = self.covers.borrow().get(row.id.as_str()) {
            row.cover = cover.clone();
        }
        Some(row)
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The upcoming rows shown.
#[derive(Default)]
struct Shown {
    rows: Option<Rc<UpNext>>,
    /// The rows on screen: the frame's panel or the sheet (0), Now playing's side panel (1).
    on_screen: [Option<(usize, usize)>; 2],
    /// Bumped on `release_covers`, so late decodes don't repopulate reclaimed rows.
    cover_generation: u64,
    /// The track last shown in `QueueData.current`.
    current: Option<Track>,
    /// The last raw `playing_from.label` set into `QueueData.playing_from`.
    playing_from_label: Option<String>,
    /// Last `autoplay_at` written to `QueueData`.
    autoplay_at: Option<i32>,
    /// Last `has_current` written to `QueueData`.
    has_current: Option<bool>,
}

impl Shown {
    /// Shows `upcoming` in `rows`. Unchanged, nothing changes. A few rows gone or added (the
    /// next song, Previous, Play next, Add to queue, songs added at the end) are edited in
    /// place, so the list keeps its rows and its scroll; anything more builds it again. A
    /// song still in the list keeps its cover wherever it moved. Returns whether it changed.
    fn follow(rows: &UpNext, upcoming: &SharedTracks) -> bool {
        {
            // The same tracks (a new position, a pause): nothing to look at.
            let tracks = rows.tracks.borrow();
            if rows.order.borrow().is_none()
                && tracks.len() == upcoming.len()
                && std::ptr::eq(tracks.as_ptr(), upcoming.as_ptr())
            {
                return false;
            }
        }
        let n = rows.row_count();
        let (prefix, suffix) = {
            let tracks = rows.tracks.borrow();
            let shown = || (0..n).filter_map(|k| rows.at(k)).map(|j| &tracks[j].id);
            let prefix = shown()
                .zip(upcoming.iter())
                .take_while(|(a, t)| **a == t.id)
                .count();
            let m = upcoming.len();
            let suffix = shown()
                .rev()
                .zip(upcoming.iter().rev())
                .take(n.min(m) - prefix)
                .take_while(|(a, t)| **a == t.id)
                .count();
            (prefix, suffix)
        };
        let m = upcoming.len();
        // The same songs: shown from the new tracks (the old ones are let go of), as they are.
        *rows.tracks.borrow_mut() = upcoming.clone();
        *rows.order.borrow_mut() = None;
        if prefix == n && n == m {
            return false;
        }
        let (gone, added) = (n - prefix - suffix, m - prefix - suffix);
        let appended = gone == 0 && suffix == 0;
        if gone + added > EDIT_MAX && !appended {
            rows.notify.reset();
            return true;
        }
        let replaced = gone.min(added);
        for k in prefix..prefix + replaced {
            rows.notify.row_changed(k);
        }
        if gone > replaced {
            rows.notify.row_removed(prefix + replaced, gone - replaced);
        }
        if added > replaced {
            rows.notify.row_added(prefix + replaced, added - replaced);
        }
        true
    }

    /// The window of rows whose covers are kept, about those on screen in `part`.
    fn kept(&self, part: usize) -> Option<(usize, usize)> {
        let (first, last) = self.on_screen[part]?;
        Some((first.saturating_sub(KEEP), last.saturating_add(KEEP)))
    }

    /// The rows on screen and `AHEAD` either side whose covers weren't asked for yet: marked
    /// asked, with their urls. Now playing's side panel counts only on its page.
    fn wanted(&self, now_playing: bool) -> Vec<(SharedString, String)> {
        let Some(rows) = &self.rows else {
            return Vec::new();
        };
        let len = rows.row_count();
        let mut wanted = Vec::new();
        let mut covers = rows.covers.borrow_mut();
        for (part, range) in self.on_screen.into_iter().enumerate() {
            let Some((first, last)) = range else { continue };
            if len == 0 || (part == 1 && !now_playing) {
                continue;
            }
            let end = last.saturating_add(AHEAD).min(len - 1);
            for k in first.saturating_sub(AHEAD)..=end {
                let Some((id, url)) = rows.id_url(k) else {
                    continue;
                };
                if covers.contains_key(&id) {
                    continue;
                }
                covers.insert(id.clone(), None);
                if let Some(url) = url {
                    wanted.push((id, url));
                }
            }
        }
        wanted
    }

    /// The songs of the rows in `ranges`.
    fn ids_in(&self, ranges: impl Iterator<Item = (usize, usize)>) -> HashSet<SharedString> {
        let Some(rows) = &self.rows else {
            return HashSet::new();
        };
        let len = rows.row_count();
        ranges
            .flat_map(|(lo, hi)| lo..=hi.min(len.saturating_sub(1)))
            .filter_map(|k| rows.id_url(k).map(|(id, _)| id))
            .collect()
    }

    /// Lets go of the covers of songs whose rows are all more than `KEEP` from those on
    /// screen in every place Up next shows (not while it shows in none: closed, or not said
    /// yet). Asked for again as they come back.
    fn let_go_far(&self) {
        let Some(rows) = &self.rows else { return };
        if self.on_screen.iter().all(Option::is_none) {
            return;
        }
        let near = self.ids_in((0..2).filter_map(|p| self.kept(p)));
        rows.covers.borrow_mut().retain(|id, _| near.contains(id));
    }

    /// The rows where a cover for `id` lands: those near the screen, or every row while Up
    /// next shows in no place.
    fn near_rows(&self, len: usize) -> Vec<(usize, usize)> {
        let near: Vec<(usize, usize)> = (0..2).filter_map(|p| self.kept(p)).collect();
        if near.is_empty() {
            vec![(0, len.saturating_sub(1))]
        } else {
            near
        }
    }

    /// The decoded cover already shown for `id` in the upcoming rows, if any.
    fn cover_of(&self, id: &str) -> Option<Image> {
        self.rows
            .as_ref()?
            .covers
            .borrow()
            .get(id)
            .cloned()
            .flatten()
    }

    /// Drops decoded covers from the upcoming rows but those the GPU has drawn on screen, so
    /// visible rows reload when restored (`restore_covers`). The rows on screen keep their
    /// GPU-drawn covers across `let_go` so the first restored frame shows them without
    /// flashing blank; the others the GPU drew as they scrolled by go.
    fn release_covers(&mut self) {
        self.cover_generation = self.cover_generation.wrapping_add(1);
        let Some(rows) = self.rows.clone() else {
            return;
        };
        let under_bar = crate::pages::content::UNDER_BAR;
        let on_screen = self.ids_in(
            self.on_screen
                .iter()
                .flatten()
                .map(|&(first, last)| (first, last.saturating_add(under_bar))),
        );
        let mut gone = Vec::new();
        rows.covers.borrow_mut().retain(|id, cover| {
            let keep = cover.as_ref().is_some_and(|c| {
                on_screen.contains(id) && i_slint_renderer_skia::is_cover_on_gpu(c)
            });
            if !keep && cover.is_some() {
                gone.push(id.clone());
            }
            keep
        });
        let len = rows.row_count();
        for id in gone {
            for (lo, hi) in self.near_rows(len) {
                rows.changed(&id, lo..=hi.min(len.saturating_sub(1)));
            }
        }
    }
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::new(Shown::default());
    /// The page that shows where the queue came from, if one does.
    static SOURCE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

/// Drops decoded row covers held by `QueueData.upcoming` (and `QueueData.current` if off-GPU)
/// after the window has been hidden long enough to reclaim kept memory (`memory::let_go_of_kept`).
pub fn release_covers(ctx: &Ctx) {
    SHOWN.with(|s| s.borrow_mut().release_covers());
    if let Some(ui) = ctx.window() {
        let data = ui.global::<QueueData>();
        let mut cur = data.get_current();
        if cur.cover.size().width > 0 && !i_slint_renderer_skia::is_cover_on_gpu(&cur.cover) {
            cur.cover = Image::default();
            data.set_current(cur);
        }
    }
}

/// Reloads covers for currently visible upcoming rows and `QueueData.current` when the window
/// shows again.
pub fn restore_covers(ctx: &Ctx) {
    if crate::memory::is_hidden() {
        return;
    }
    load_shown(ctx);
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<QueueData>();
    let cur = data.get_current();
    if cur.cover.size().width > 0 || cur.id.is_empty() {
        return;
    }
    let url = SHOWN.with(|s| {
        s.borrow()
            .current
            .as_ref()
            .filter(|t| t.id.0.as_str() == cur.id.as_str())
            .and_then(|t| t.thumbnail.clone())
    });
    if let Some(url) = url {
        load_current_cover(ctx, &ui, cur.id, &url);
    }
}

fn load_current_cover(ctx: &Ctx, ui: &crate::ui::AppWindow, id: SharedString, url: &str) {
    let weak = ui.as_weak();
    let generation = SHOWN.with(|s| s.borrow().cover_generation);
    ctx.covers.load(url, COVER, move |img| {
        if SHOWN.with(|s| s.borrow().cover_generation != generation) {
            return;
        }
        let Some(ui) = weak.upgrade() else { return };
        let data = ui.global::<QueueData>();
        let mut row: TrackRow = data.get_current();
        if row.id == id && row.cover != img {
            row.cover = img;
            data.set_current(row);
        }
    });
}

pub fn init(ctx: &Rc<Ctx>) {
    SHOWN.with(|s| {
        let generation = s.borrow().cover_generation.wrapping_add(1);
        *s.borrow_mut() = Shown {
            cover_generation: generation,
            ..Shown::default()
        };
    });
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<QueueData>();
    let c = ctx.clone();
    data.on_move(move |from, to| {
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
            return;
        };
        if move_row(from, to) {
            c.send(Action::Queue(QueueAction::Move { from, to }));
            load_shown(&c);
        }
    });
    let c = ctx.clone();
    data.on_play_next(move |i| {
        if let Ok(i) = usize::try_from(i) {
            play_next_at(&c, i);
        }
    });
    let c = ctx.clone();
    data.on_remove(move |i| {
        let Ok(i) = usize::try_from(i) else { return };
        if edit(|rows| {
            let mut order = rows.edit_order();
            if i >= order.len() {
                return false;
            }
            order.remove(i);
            drop(order);
            rows.notify.row_removed(i, 1);
            true
        }) {
            c.send(Action::Queue(QueueAction::Remove(i)));
            // A row comes up from below the list's end.
            load_shown(&c);
        }
    });
    let c = ctx.clone();
    data.on_clear(move || {
        edit(|rows| {
            rows.edit_order().clear();
            rows.notify.reset();
            true
        });
        c.send(Action::Queue(QueueAction::Clear));
    });
    let c = ctx.clone();
    data.on_play(move |i| {
        if let Ok(i) = usize::try_from(i) {
            c.send(Action::Queue(QueueAction::SkipTo(i)));
        }
    });
    let c = ctx.clone();
    data.on_open_source(move || open_source(&c));
    let c = ctx.clone();
    ui.global::<Frame>().on_queue_toggled(move |open| {
        log!("queue panel {open}");
        c.send(Action::Queue(QueueAction::PanelOpen(open)));
    });
    let c = ctx.clone();
    ui.global::<Frame>().on_side_toggled(move |open| {
        log!("now playing side panel {open}");
        c.send(Action::Queue(QueueAction::SidePanelOpen(open)));
    });
}

/// Moves row `from` to `to` in the shown rows, before the controller's state has it.
/// Returns whether both are rows.
fn move_row(from: usize, to: usize) -> bool {
    edit(|rows| {
        let len = rows.row_count();
        if from >= len || to >= len {
            return false;
        }
        if from != to {
            let mut order = rows.edit_order();
            let j = order.remove(from);
            order.insert(to, j);
            drop(order);
            rows.notify.row_removed(from, 1);
            rows.notify.row_added(to, 1);
        }
        true
    })
}

/// Play next on row `k`: it moves to the top, and the controller makes it the user's pick
/// (no longer an Autoplay track) even when it was on top already.
fn play_next_at(ctx: &Rc<Ctx>, k: usize) {
    if move_row(k, 0) {
        ctx.send(Action::Queue(QueueAction::PlayNextUpcoming(k)));
        load_shown(ctx);
    }
}

/// The song menu's Play next, opened on Up next's row `k` showing song `id`: that row plays
/// next, or the row showing `id` now if the list moved while the menu was open (the song
/// ended). Returns the track, for the toast; `None` when no row shows it any more.
pub fn play_next_row(ctx: &Rc<Ctx>, k: usize, id: &str) -> Option<Track> {
    let (k, track) = SHOWN.with(|s| {
        let s = s.borrow();
        let rows = s.rows.as_ref()?;
        let k = if rows.id_is(k, id) {
            k
        } else {
            (0..rows.row_count()).find(|&j| rows.id_is(j, id))?
        };
        let track = rows.tracks.borrow().get(rows.at(k)?)?.clone();
        Some((k, track))
    })?;
    play_next_at(ctx, k);
    Some(track)
}

/// The song `id` as Up next's rows hold it, for the song menu opened on one of them: an
/// Autoplay song no page showed is known only here.
pub fn upcoming_track(id: &str) -> Option<Track> {
    SHOWN.with(|s| {
        let s = s.borrow();
        let rows = s.rows.as_ref()?;
        let tracks = rows.tracks.borrow();
        tracks.iter().find(|t| t.id.0 == id).cloned()
    })
}

/// "Playing from" was clicked: the source's page; for one without a page (a radio,
/// Autoplay), Up next, in Now playing's side panel there (shown if it was hidden) and in the
/// frame's panel elsewhere.
fn open_source(ctx: &Rc<Ctx>) {
    if let Some(page) = SOURCE.with(|s| s.borrow().clone()) {
        ctx.navigate(page);
        return;
    }
    show_up_next(ctx);
}

/// Shows Up next: in Now playing's side panel there (shown if it was hidden), in the frame's
/// panel elsewhere (Home's "Show all"), and in a window too narrow for either, in the sheet.
pub fn show_up_next(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    ui.global::<NowPlayingData>().set_tab(0);
    let frame = ui.global::<Frame>();
    if ui.get_sheet() {
        frame.set_sheet_open(true);
    } else if ctx.current_page() == Page::NowPlaying {
        if !frame.get_side_open() {
            frame.set_side_open(true);
            frame.invoke_side_toggled(true);
        }
    } else if !frame.get_queue_open() {
        frame.set_queue_open(true);
        frame.invoke_queue_toggled(true);
    }
}

/// Opens the panel if it was open when the app last ran, and hides Now playing's side panel
/// if it was hidden. Not called for `--snapshot`.
pub fn restore(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let (queue_open, side_open) = crate::pages::settings::panels_at_start();
    if queue_open {
        ui.global::<Frame>().set_queue_open(true);
    }
    if !side_open {
        ui.global::<Frame>().set_side_open(false);
    }
}

/// Applies `f` to the shown rows; the autoplay divider moves with the rows above it.
fn edit(f: impl FnOnce(&UpNext) -> bool) -> bool {
    let Some(rows) = SHOWN.with(|s| s.borrow().rows.clone()) else {
        return false;
    };
    f(&rows)
}

/// Up next in the frame's panel or the sheet (`part` 0) or in Now playing's side panel (1)
/// shows rows `first` to `last` (none when `last < first`): their covers are asked for, and
/// a few either side.
pub fn rows_shown(ctx: &Rc<Ctx>, part: i32, first: i32, last: i32) {
    let Some(part) = usize::try_from(part).ok().filter(|&p| p < 2) else {
        return;
    };
    let range = match (usize::try_from(first), usize::try_from(last)) {
        (Ok(first), Ok(last)) if first <= last => Some((first, last)),
        _ => None,
    };
    SHOWN.with(|s| s.borrow_mut().on_screen[part] = range);
    if range.is_some() {
        load_shown(ctx);
    }
}

/// Asks for the covers of the rows on screen (and `AHEAD` either side) not asked for yet.
fn load_shown(ctx: &Ctx) {
    if crate::memory::is_hidden() {
        return;
    }
    let now_playing = ctx.current_page() == Page::NowPlaying;
    let (wanted, generation) = SHOWN.with(|s| {
        let s = s.borrow();
        s.let_go_far();
        (s.wanted(now_playing), s.cover_generation)
    });
    // Outside the borrow: a cover already in memory comes at once.
    for (id, url) in wanted {
        ctx.covers.load(&url, COVER, move |img| {
            SHOWN.with(|s| {
                let s = s.borrow();
                let Some(rows) = s.rows.as_ref().filter(|_| s.cover_generation == generation)
                else {
                    return;
                };
                // Still asked for: not let go of since, scrolled far off while it was decoded.
                {
                    let mut covers = rows.covers.borrow_mut();
                    let Some(slot @ None) = covers.get_mut(&id) else {
                        return;
                    };
                    *slot = Some(img);
                }
                let len = rows.row_count();
                for (lo, hi) in s.near_rows(len) {
                    rows.changed(&id, lo..=hi.min(len.saturating_sub(1)));
                }
            });
        });
    }
}

pub fn update(ctx: &Rc<Ctx>, state: &PlayerState) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<QueueData>();
    let from = &state.queue.playing_from;
    let label_changed = SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        if s.playing_from_label.as_deref() == Some(from.label.as_str()) {
            false
        } else {
            s.playing_from_label = Some(from.label.clone());
            true
        }
    });
    if label_changed {
        data.set_playing_from(shown(&from.label));
    }
    SOURCE.with(|s| *s.borrow_mut() = from.page.clone().map(Page::from));
    let autoplay_at = state
        .queue
        .autoplay_at
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(-1);
    let autoplay_changed =
        SHOWN.with(|s| s.borrow_mut().autoplay_at.replace(autoplay_at)) != Some(autoplay_at);
    if autoplay_changed {
        data.set_autoplay_at(autoplay_at);
    }
    let current_changed = SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        if s.current.as_ref() == state.current.as_ref() {
            false
        } else {
            s.current = state.current.clone();
            true
        }
    });
    if current_changed {
        if let Some(t) = &state.current {
            let mut row = to_rows(std::slice::from_ref(t)).remove(0);
            row.playing = true;
            // Keep the cover already shown for the same track, or reuse the one already shown in
            // Up next so promoting `upcoming[0]` to current never flashes blank.
            let old = data.get_current();
            let load = if old.id == row.id {
                row.cover = if old.cover.size().width > 0 {
                    old.cover
                } else {
                    SHOWN
                        .with(|s| s.borrow().cover_of(row.id.as_str()))
                        .unwrap_or_default()
                };
                if row.cover.size().width == 0 {
                    t.thumbnail.clone()
                } else {
                    None
                }
            } else {
                if let Some(cover) = SHOWN.with(|s| s.borrow().cover_of(row.id.as_str())) {
                    row.cover = cover;
                }
                t.thumbnail.clone()
            };
            let id = row.id.clone();
            // Set before loading: a cover already in memory arrives at once and finds this row.
            data.set_current(row);
            if let Some(url) = load
                && !crate::memory::is_hidden()
            {
                load_current_cover(ctx, &ui, id, &url);
            }
        } else {
            data.set_current(TrackRow::default());
        }
    }
    let has_current = state.current.is_some();
    let has_current_changed =
        SHOWN.with(|s| s.borrow_mut().has_current.replace(has_current)) != Some(has_current);
    if has_current_changed {
        data.set_has_current(has_current);
    }

    let changed = SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        match s.rows.clone() {
            Some(rows) => Shown::follow(&rows, &state.upcoming),
            None => {
                let rows = Rc::new(UpNext {
                    tracks: RefCell::new(state.upcoming.clone()),
                    ..UpNext::default()
                });
                data.set_upcoming(ModelRc::from(rows.clone()));
                s.rows = Some(rows);
                true
            }
        }
    });
    if changed {
        crate::prepare::rows_changed(SongList::UpNext);
        load_shown(ctx);
    }
}
