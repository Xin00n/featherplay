//! A page list's rows (`content::TrackList`): each made from the list's track when Slint asks
//! for it, with the few things a row has of its own (its heart, the playing mark, a pick,
//! its cover) kept beside the tracks. A list of 5,000 songs holds no rows, only the tracks it
//! shares with the song menu and the covers near the screen; a materialised row was ~460
//! bytes and eight strings, 2.2 MB for such a list. Slint asks for a row as it makes it (a
//! scroll's new rows) and when it's said to have changed, so a frame asks for none.

use std::any::Any;
use std::cell::{Ref, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use featherplay_core::model::{LikeStatus, Track};
use slint::{Image, Model, ModelNotify, ModelTracker};

use crate::ui::TrackRow;
use crate::ui_bridge::to_row;

/// What a row has of its own, as bits.
const LIKED: u8 = 1;
const PLAYING: u8 = 2;
const SELECTED: u8 = 4;

#[derive(Default)]
pub struct ListRows {
    tracks: RefCell<Vec<Rc<Track>>>,
    /// Each row's `LIKED`, `PLAYING` and `SELECTED`.
    marks: RefCell<Vec<u8>>,
    /// The covers rows show, by row.
    covers: RefCell<HashMap<usize, Image>>,
    /// Rows given other text than their track's (an artist's video rows show their views
    /// where an album would be), as given, by row.
    edited: RefCell<HashMap<usize, TrackRow>>,
    notify: ModelNotify,
}

fn marks_of(t: &Track) -> u8 {
    if t.like == LikeStatus::Like { LIKED } else { 0 }
}

impl ListRows {
    pub fn new(tracks: Vec<Rc<Track>>) -> ListRows {
        ListRows {
            marks: RefCell::new(tracks.iter().map(|t| marks_of(t)).collect()),
            tracks: RefCell::new(tracks),
            ..ListRows::default()
        }
    }

    /// The tracks, in row order.
    pub fn tracks(&self) -> Ref<'_, Vec<Rc<Track>>> {
        self.tracks.borrow()
    }

    pub fn len(&self) -> usize {
        self.tracks.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Row `k` as its track makes it, without what the row has of its own.
    fn made(&self, k: usize) -> Option<TrackRow> {
        self.tracks.borrow().get(k).map(|t| to_row(t, k))
    }

    /// `tracks` in place of the rows' tracks, each row with its new track's heart, unpicked
    /// and not playing, and with `covers` (by row). Slint hears of the rows whose track
    /// changed (another, or a copy that isn't the same) or whose cover did, and of the rows
    /// added or gone at the end, so a list on screen keeps its scroll and doesn't flash.
    pub fn set_tracks(&self, tracks: Vec<Rc<Track>>, covers: HashMap<usize, Image>) {
        let (n, m) = (self.len(), tracks.len());
        let changed: Vec<usize> = {
            let old = self.tracks.borrow();
            let marks = self.marks.borrow();
            let old_covers = self.covers.borrow();
            let edited = self.edited.borrow();
            (0..n.min(m))
                .filter(|&k| {
                    !Rc::ptr_eq(&old[k], &tracks[k])
                        || marks[k] != marks_of(&tracks[k])
                        || old_covers.get(&k) != covers.get(&k)
                        || edited.contains_key(&k)
                })
                .collect()
        };
        *self.marks.borrow_mut() = tracks.iter().map(|t| marks_of(t)).collect();
        *self.tracks.borrow_mut() = tracks;
        *self.covers.borrow_mut() = covers;
        self.edited.borrow_mut().clear();
        for k in changed {
            self.notify.row_changed(k);
        }
        if m > n {
            self.notify.row_added(n, m - n);
        } else if n > m {
            self.notify.row_removed(m, n - m);
        }
    }

    /// Adds `tracks` after the rows, `playing` marking the rows of the song playing.
    pub fn extend(&self, tracks: Vec<Rc<Track>>, playing: impl Fn(&Track) -> bool) {
        let n = self.len();
        let added = tracks.len();
        self.marks.borrow_mut().extend(
            tracks
                .iter()
                .map(|t| marks_of(t) | if playing(t) { PLAYING } else { 0 }),
        );
        self.tracks.borrow_mut().extend(tracks);
        if added > 0 {
            self.notify.row_added(n, added);
        }
    }

    /// Row `lo + k` becomes the one that was at `lo + window[k]`, with all it has of its own.
    pub fn permute(&self, lo: usize, window: &[usize]) {
        {
            let mut tracks = self.tracks.borrow_mut();
            let mut marks = self.marks.borrow_mut();
            let old_tracks: Vec<Rc<Track>> = tracks[lo..lo + window.len()].to_vec();
            let old_marks: Vec<u8> = marks[lo..lo + window.len()].to_vec();
            for (k, &was) in window.iter().enumerate() {
                tracks[lo + k] = old_tracks[was].clone();
                marks[lo + k] = old_marks[was];
            }
            moved(&mut self.covers.borrow_mut(), lo, window);
            moved(&mut self.edited.borrow_mut(), lo, window);
        }
        for (k, &was) in window.iter().enumerate() {
            if k != was {
                self.notify.row_changed(lo + k);
            }
        }
    }

    fn mark(&self, k: usize, bit: u8) -> bool {
        self.marks.borrow().get(k).is_some_and(|m| m & bit != 0)
    }

    /// Sets or clears `bit` of row `k`; Slint hears of it when it changed.
    fn set_mark(&self, k: usize, bit: u8, on: bool) {
        let changed = {
            let mut marks = self.marks.borrow_mut();
            let Some(m) = marks.get_mut(k) else { return };
            let was = *m;
            *m = if on { was | bit } else { was & !bit };
            *m != was
        };
        if changed {
            self.notify.row_changed(k);
        }
    }

    pub fn liked(&self, k: usize) -> bool {
        self.mark(k, LIKED)
    }

    pub fn set_liked(&self, k: usize, liked: bool) {
        self.set_mark(k, LIKED, liked);
    }

    /// Whether row `k` is marked playing, without making the row.
    pub fn playing(&self, k: usize) -> bool {
        self.mark(k, PLAYING)
    }

    pub fn set_playing(&self, k: usize, playing: bool) {
        self.set_mark(k, PLAYING, playing);
    }

    /// Whether row `k` is picked (an editable playlist's rows, to move).
    pub fn selected(&self, k: usize) -> bool {
        self.mark(k, SELECTED)
    }

    pub fn set_selected(&self, k: usize, selected: bool) {
        self.set_mark(k, SELECTED, selected);
    }

    /// Whether row `k` shows a cover.
    pub fn has_cover(&self, k: usize) -> bool {
        self.covers.borrow().contains_key(&k)
    }

    /// The cover row `k` shows, if any.
    pub fn cover(&self, k: usize) -> Option<Image> {
        self.covers.borrow().get(&k).cloned()
    }

    /// Row `k` shows `cover` (none when it's empty).
    pub fn set_cover(&self, k: usize, cover: Image) {
        if k >= self.len() {
            return;
        }
        let changed = {
            let mut covers = self.covers.borrow_mut();
            if cover.size().width == 0 {
                covers.remove(&k).is_some()
            } else {
                covers.insert(k, cover.clone()) != Some(cover)
            }
        };
        if changed {
            self.notify.row_changed(k);
        }
    }

    /// Whether `rows` is this model.
    pub fn is(&self, rows: &slint::ModelRc<TrackRow>) -> bool {
        rows.as_any()
            .downcast_ref::<ListRows>()
            .is_some_and(|m| std::ptr::eq(m, self))
    }
}

/// Row `lo + k`'s entry in `map` becomes the one row `lo + window[k]` had.
fn moved<T>(map: &mut HashMap<usize, T>, lo: usize, window: &[usize]) {
    let mut taken: Vec<Option<T>> = (0..window.len()).map(|k| map.remove(&(lo + k))).collect();
    for (k, &was) in window.iter().enumerate() {
        if let Some(v) = taken[was].take() {
            map.insert(lo + k, v);
        }
    }
}

impl Model for ListRows {
    type Data = TrackRow;

    fn row_count(&self) -> usize {
        self.len()
    }

    fn row_data(&self, k: usize) -> Option<TrackRow> {
        let mut row = match self.edited.borrow().get(&k) {
            Some(row) => TrackRow {
                index: slint::format!("{}", k + 1),
                ..row.clone()
            },
            None => self.made(k)?,
        };
        let marks = *self.marks.borrow().get(k)?;
        row.liked = marks & LIKED != 0;
        row.playing = marks & PLAYING != 0;
        row.selected = marks & SELECTED != 0;
        if let Some(cover) = self.covers.borrow().get(&k) {
            row.cover = cover.clone();
        }
        Some(row)
    }

    /// A row set from outside (a heart, a pick, a page's own text): what it has of its own is
    /// kept beside the track, and text other than the track's as given.
    fn set_row_data(&self, k: usize, row: TrackRow) {
        let Some(made) = self.made(k) else { return };
        let marks = (if row.liked { LIKED } else { 0 })
            | (if row.playing { PLAYING } else { 0 })
            | (if row.selected { SELECTED } else { 0 });
        if let Some(m) = self.marks.borrow_mut().get_mut(k) {
            *m = marks;
        }
        {
            let mut covers = self.covers.borrow_mut();
            if row.cover.size().width > 0 {
                covers.insert(k, row.cover.clone());
            } else {
                covers.remove(&k);
            }
        }
        let text = TrackRow {
            cover: Image::default(),
            liked: made.liked,
            playing: made.playing,
            selected: made.selected,
            ..row
        };
        if text == made {
            self.edited.borrow_mut().remove(&k);
        } else {
            self.edited.borrow_mut().insert(k, text);
        }
        self.notify.row_changed(k);
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::{TrackId, VideoType};

    use super::*;

    fn track(id: &str) -> Rc<Track> {
        Rc::new(Track {
            id: TrackId(id.into()),
            title: id.to_uppercase(),
            artists: Vec::new(),
            album: None,
            duration: None,
            video_type: VideoType::Song,
            thumbnail: None,
            like: if id == "b" {
                LikeStatus::Like
            } else {
                LikeStatus::Indifferent
            },
            counterpart: None,
            library: None,
        })
    }

    fn ids(rows: &ListRows) -> Vec<String> {
        rows.iter()
            .map(|r| format!("{}{}", r.index, r.id))
            .collect()
    }

    /// Rows are their tracks' rows, numbered by place, with what each has of its own; text
    /// set from outside stays, and a move takes it all along.
    #[test]
    fn rows_are_made_from_the_tracks_and_keep_their_own() {
        let rows = ListRows::new(vec![track("a"), track("b"), track("c")]);
        assert_eq!(ids(&rows), ["1a", "2b", "3c"]);
        assert!(rows.liked(1) && !rows.liked(0), "the heart from the track");

        let mut row = rows.row_data(2).unwrap();
        row.album = "1M views".into();
        row.selected = true;
        rows.set_row_data(2, row);
        rows.set_cover(2, Image::from_rgba8(slint::SharedPixelBuffer::new(2, 2)));
        let row = rows.row_data(2).unwrap();
        assert_eq!((row.album.as_str(), row.selected), ("1M views", true));
        assert!(row.cover.size().width > 0);

        rows.permute(0, &[2, 0, 1]);
        assert_eq!(ids(&rows), ["1c", "2a", "3b"]);
        let row = rows.row_data(0).unwrap();
        assert_eq!((row.album.as_str(), row.selected), ("1M views", true));
        assert!(rows.has_cover(0) && !rows.has_cover(2));
        assert!(rows.liked(2), "the heart moved with its row");
    }
}
