//! Album page (ui/pages/album.slint): the header, then the numbered track list. One call
//! per visit, started early when the pointer rested on its card (`ahead`); the tracks stay
//! here for Play, Shuffle and the song menu. The header's bookmark saves the album to the
//! library by its audio playlist (`saves::toggle_album`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use featherplay_controller::stats::CountOf;
use featherplay_core::model::{AlbumId, PlaylistId, Track};
use featherplay_core::tr;
use slint::ComponentHandle;

use crate::app::Ctx;
use crate::controller::PlayerState;
use crate::follow;
use crate::pages::ahead;
use crate::pages::content::{self, HEADER_COVER, TrackList};
use crate::router::Page;
use crate::ui::{AlbumData, PageKind};
use crate::ui_bridge::{artist_names, shown};

const COVER_SLOT: &str = "album cover";

thread_local! {
    static LIST: RefCell<Option<TrackList>> = const { RefCell::new(None) };
    /// The album shown and its audio playlist, once loaded: what the bookmark saves.
    static SHOWN: RefCell<Option<(featherplay_ytm::AlbumSummary, PlaylistId)>> = const { RefCell::new(None) };
    /// The audio playlist of every album opened this run (Copy link's, `share::album_link`).
    static PLAYLISTS: RefCell<HashMap<String, PlaylistId>> = RefCell::new(HashMap::new());
}

/// Album `id`'s audio playlist (`OLAK5uy_…`), if its page has been open this run.
pub fn audio_playlist(id: &str) -> Option<PlaylistId> {
    PLAYLISTS.with_borrow(|p| p.get(id).cloned())
}

/// Once at startup: connect `AlbumData`'s callbacks.
pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<AlbumData>();
    let c = ctx.clone();
    data.on_play(move |i| with_list(|l| l.play(&c, i.max(0) as usize, false)));
    let c = ctx.clone();
    data.on_shuffle(move || with_list(|l| l.shuffle(&c)));
    let c = ctx.clone();
    data.on_like(move |i| LIST.with(|l| content::toggle_like_cell(l, &c, i)));
    let c = ctx.clone();
    data.on_save(move || {
        if let Some((album, list)) = SHOWN.with_borrow(Clone::clone) {
            crate::saves::toggle_album(&c, album, list);
        }
    });
    let c = ctx.clone();
    data.on_retry(move || {
        // While the stored session can't connect, this load waits for a reconnect.
        c.reconnect();
        if let Some(ui) = c.window() {
            let id = AlbumId(ui.global::<AlbumData>().get_id().to_string());
            open(&c, &id);
        }
    });
}

/// The album on screen: its tracks in order, as loaded (none until it has loaded).
pub fn tracks() -> Vec<Track> {
    LIST.with(|l| {
        l.borrow()
            .as_ref()
            .map(TrackList::to_vec)
            .unwrap_or_default()
    })
}

/// Whether `id` is among the shown album's tracks (for injecting `AlbumData.cover` into `SongMenu`).
pub fn has_track(id: &str) -> bool {
    LIST.with(|l| {
        l.borrow()
            .as_ref()
            .is_some_and(|list| list.tracks().iter().any(|t| t.id.0 == id))
    })
}

/// Updates `liked` on `rows` matching `id` without cloning non-matching `TrackRow`s.
pub fn set_liked(rows: &slint::ModelRc<crate::ui::TrackRow>, id: &str, liked: bool) {
    LIST.with(|l| content::set_liked_cell(l, rows, id, liked));
}

fn with_list(f: impl FnOnce(&mut TrackList)) {
    LIST.with(|l| {
        if let Some(list) = l.borrow_mut().as_mut() {
            f(list);
        }
    });
}

/// The page is being shown.
pub fn open(ctx: &Rc<Ctx>, id: &AlbumId) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<AlbumData>();
    data.set_id(id.0.as_str().into());
    ui.global::<crate::ui::AlbumMenu>()
        .set_pinned(crate::sidebar::is_pinned(
            crate::library_list::Kind::Album,
            &id.0,
        ));
    data.set_loading(true);
    data.set_error("".into());
    data.set_title("".into());
    data.set_artist("".into());
    data.set_artist_id("".into());
    data.set_kind("".into());
    data.set_meta("".into());
    data.set_cover(Default::default());
    ctx.covers
        .single(PageKind::Album, COVER_SLOT, "", HEADER_COVER, |_| {});
    data.set_wash_dark(Default::default());
    data.set_wash_light(Default::default());
    data.set_compilation(false);
    data.set_tracks(Default::default());
    data.set_can_save(false);
    data.set_saved(false);
    LIST.with(|l| *l.borrow_mut() = None);
    SHOWN.with_borrow_mut(|s| *s = None);

    let ahead = ahead::album(ctx, id);
    let read_ahead = if ahead.is_some() { " (read ahead)" } else { "" };
    let (page, asked) = (Page::Album { id: id.clone() }, ahead::changes());
    let id = id.clone();
    ctx.load_for_page(
        move |source| async move {
            let started = Instant::now();
            let album = ahead::or_fetch(ahead, ahead::Answer::album, source.album(&id)).await;
            (album, started.elapsed())
        },
        move |ctx, ui, (result, took)| {
            let data = ui.global::<AlbumData>();
            data.set_loading(false);
            let album = match result {
                Ok(album) => {
                    // One request: album pages have no continuations.
                    log!(
                        "album: {} tracks fetched in {} ms{read_ahead}",
                        album.tracks.len(),
                        took.as_millis()
                    );
                    ahead::showing(&page, ahead::Answer::Album(Ok(album.clone())), asked);
                    album
                }
                Err(e) => {
                    data.set_error(content::error_text("album", &e).into());
                    return;
                }
            };
            let s = &album.summary;
            crate::sidebar::opened(ctx, crate::sidebar::album_entry(s));
            data.set_title(shown(&s.title));
            data.set_artist(shown(&artist_names(&s.artists)));
            data.set_artist_id(
                s.artists
                    .iter()
                    .find_map(|a| a.id.as_ref())
                    .map(|id| id.0.as_str())
                    .unwrap_or_default()
                    .into(),
            );
            let n = content::songs(album.tracks.len());
            let length = content::total_length(&album.tracks).unwrap_or_default();
            let year = s.year.clone().unwrap_or_default();
            data.set_kind(content::meta(&[tr!("Album"), &year]).into());
            data.set_meta(content::meta(&[&n, &length]).into());
            let wanted = data.get_id();
            crate::pages::stats::header_line(
                ctx,
                CountOf::Album,
                wanted.to_string(),
                move |ui, line| {
                    let data = ui.global::<AlbumData>();
                    if data.get_id() == wanted {
                        data.set_meta(format!("{} · {line}", content::meta(&[&n, &length])).into());
                    }
                },
            );
            data.set_compilation(content::is_compilation(&s.artists, &album.tracks));
            data.set_saved(crate::saves::list_saved(&s.id.0, album.saved));
            data.set_can_save(album.playlist.is_some());
            if let Some(list) = &album.playlist {
                PLAYLISTS.with_borrow_mut(|p| p.insert(s.id.0.clone(), list.clone()));
                SHOWN.with_borrow_mut(|shown| *shown = Some((s.clone(), list.clone())));
            }
            let (list, model) = TrackList::new(album.tracks, ctx);
            list.hint_first(ctx);
            data.set_tracks(model);
            LIST.with(|l| *l.borrow_mut() = Some(list));
            if let Some(url) = &album.summary.thumbnail {
                let weak = ui.as_weak();
                let wanted = data.get_id();
                let (c, cover) = (ctx.clone(), url.clone());
                ctx.covers
                    .single(PageKind::Album, COVER_SLOT, url, HEADER_COVER, move |img| {
                        let Some(ui) = weak.upgrade() else { return };
                        let data = ui.global::<AlbumData>();
                        if data.get_id() != wanted {
                            return;
                        }
                        if img.size().width > 0 {
                            let wash_weak = ui.as_weak();
                            let wash_wanted = wanted.clone();
                            follow::washes(&c, &cover, &img, move |w| {
                                let Some(ui) = wash_weak.upgrade() else {
                                    return;
                                };
                                let data = ui.global::<AlbumData>();
                                if data.get_id() == wash_wanted {
                                    data.set_wash_dark(w.dark);
                                    data.set_wash_light(w.light);
                                }
                            });
                        }
                        data.set_cover(img);
                    });
            }
        },
    );
}

/// The controller's state changed (track, play/pause, queue).
pub fn player_changed(_ctx: &Rc<Ctx>, state: &PlayerState) {
    with_list(|l| l.follow(Some(state)));
}

/// Signed in or out.
pub fn account_changed(_ctx: &Rc<Ctx>, _signed_in: bool) {}
