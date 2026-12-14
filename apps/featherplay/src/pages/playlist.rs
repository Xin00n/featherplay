//! Playlist page (ui/pages/playlist.slint), also Liked songs (`"LM"`): the header, then song
//! rows whose covers load as they scroll into view. One load per visit, a page at a time:
//! the header and the first songs show as soon as the first page is read, and the songs of
//! each later page follow them as it comes, with the count and length in the header. The
//! first page may have been read already, when the pointer rested on its card (`ahead`).
//!
//! An artist's songs or videos (the artist page's "Show all") are playlists too, shown here
//! with a header of the artist's: "All songs" or "Videos", the artist's name linking back, and
//! the artist's photo, round (`open_from_artist`).
//!
//! Someone else's playlist has the header's bookmark, which saves it to the library
//! (`saves::toggle_playlist`); the account's own and Liked songs don't.

use std::cell::{Cell, RefCell};
use std::ops::ControlFlow;
use std::rc::Rc;
use std::time::{Duration, Instant};

use featherplay_controller::catalog::Source;
use featherplay_controller::place::Place;
use featherplay_core::model::{PlaylistId, Track};
use featherplay_core::tr;
use featherplay_ytm::{ApiError, Playlist, PlaylistPart, PlaylistSummary};
use slint::ComponentHandle;
use tokio::sync::mpsc::UnboundedSender;

use crate::app::Ctx;
use crate::controller::{PlayerState, PlayingFrom};
use crate::follow;
use crate::pages::ahead;
use crate::pages::content::{self, Arriving, HEADER_COVER, TrackList};
use crate::router::FromArtist;
use crate::ui::{AppWindow, PageKind, PlaylistData};

pub mod reorder;

const COVER_SLOT: &str = "playlist cover";

thread_local! {
    static LIST: RefCell<Option<TrackList>> = const { RefCell::new(None) };
    /// `open`s, counted: a load's late pages never land in a later one's list, even on the
    /// same visit (Liked songs opens again for another account).
    static OPENED: Cell<u64> = const { Cell::new(0) };
    /// The playlist shown, once its first page is in: what the bookmark saves.
    static SHOWN: RefCell<Option<PlaylistSummary>> = const { RefCell::new(None) };
}

/// Drops decoded row covers held by the playlist's `TrackList` when leaving the page.
pub fn release_covers() {
    with_list(|l| l.release_covers());
}

/// Drops off-GPU decoded row covers while the window is hidden (`memory::let_go_of_kept`).
pub fn release_off_gpu_covers() {
    with_list(|l| l.release_off_gpu_covers());
}

/// Reloads row covers released during hide when the window shows again.
pub fn restore_covers(covers: &crate::covers::Covers) {
    with_list(|l| l.restore_covers(covers));
}

/// The list shows rows `first` to `last` (`TrackList::rows_shown`).
pub fn rows_shown(covers: &crate::covers::Covers, first: i32, last: i32) {
    with_list(|l| l.rows_shown(covers, first, last));
}

/// Updates `liked` on `rows` matching `id` without cloning non-matching `TrackRow`s.
pub fn set_liked(rows: &slint::ModelRc<crate::ui::TrackRow>, id: &str, liked: bool) {
    LIST.with(|l| content::set_liked_cell(l, rows, id, liked));
}

/// What a playlist's load sends from the runtime (`fetch`): each page as it's read, then
/// the end, with the time since the load started.
pub enum Part {
    Page(PlaylistPart, Duration),
    /// The pages read, or the error that ended the load.
    End(Result<usize, ApiError>, Duration),
}

/// How long a playlist made here (`playlist_menu::made_here`) may take to read: the service
/// answers one just made as not found for a moment (between 0.4 and 1.7 s when measured).
/// Three more reads while it does, 3 s of waiting in all.
const MADE_WAITS: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_millis(1000),
    Duration::from_millis(1500),
];

/// Reads playlist `id` a page at a time onto `parts`, the first one from `ahead` when it was
/// read ahead, and asks for no more pages once they're no longer wanted (`parts` is closed).
/// One `made` here is read again while it's not found yet (`MADE_WAITS`).
pub async fn fetch(
    source: Source,
    id: PlaylistId,
    made: bool,
    ahead: Option<ahead::Ahead>,
    parts: UnboundedSender<Part>,
) {
    let started = Instant::now();
    let send = |part| match parts.send(Part::Page(part, started.elapsed())) {
        Ok(()) => ControlFlow::Continue(()),
        Err(_) => ControlFlow::Break(()),
    };
    let waits: &[Duration] = if made { &MADE_WAITS } else { &[] };
    let mut ahead = ahead;
    let (source, id) = (&source, &id);
    let first = until_found(waits, move || {
        ahead::or_fetch(
            ahead.take(),
            ahead::Answer::playlist,
            source.playlist_first(id),
        )
    });
    let result = match first.await {
        Ok((first, rest)) => {
            let wanted = send(PlaylistPart::First(first)).is_continue();
            match rest {
                Some(rest) if wanted => source.playlist_rest(rest, send).await,
                _ => Ok(1),
            }
        }
        Err(e) => Err(e),
    };
    // Nobody may be listening any more.
    let _ = parts.send(Part::End(result, started.elapsed()));
}

/// `read`, and again after each of `waits` while it answers `NotFound`: the last answer.
async fn until_found<T, F: Future<Output = Result<T, ApiError>>>(
    waits: &[Duration],
    mut read: impl FnMut() -> F,
) -> Result<T, ApiError> {
    let mut answer = read().await;
    for wait in waits {
        if !matches!(answer, Err(ApiError::NotFound)) {
            break;
        }
        tokio::time::sleep(*wait).await;
        answer = read().await;
    }
    answer
}

/// The page's title and the Up next panel's "Playing from" for Liked songs.
pub fn liked_songs() -> &'static str {
    tr!("Liked songs")
}

/// Liked songs, as the sidebar and the Home feed name it.
pub fn is_liked_songs(id: &PlaylistId) -> bool {
    matches!(id.0.as_str(), "LM" | "VLLM")
}

/// Once at startup: connect `PlaylistData`'s callbacks.
pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<PlaylistData>();
    let c = ctx.clone();
    data.on_play(move |i| {
        with_list(|l| l.play(&c, i.max(0) as usize, false));
    });
    let c = ctx.clone();
    data.on_shuffle(move || {
        with_list(|l| l.shuffle(&c));
    });
    let c = ctx.clone();
    data.on_like(move |i| LIST.with(|l| content::toggle_like_cell(l, &c, i)));
    let c = ctx.clone();
    data.on_cover_needed(move |i| {
        with_list(|l| l.need_cover(&c.covers, i.max(0) as usize));
    });
    let c = ctx.clone();
    data.on_pick(move |i, ctrl, shift| reorder::pick(&c, i.max(0) as usize, ctrl, shift));
    let c = ctx.clone();
    data.on_pick_all(move || reorder::pick_all(&c));
    let c = ctx.clone();
    data.on_unpick(move || reorder::unpick(&c));
    let c = ctx.clone();
    data.on_drag_start(move |i| reorder::drag_start(&c, i.max(0) as usize));
    let c = ctx.clone();
    data.on_drop_picked(move |i| reorder::drop_picked(&c, i.max(0) as usize));
    let c = ctx.clone();
    data.on_move_picked(move |key| reorder::key_move(&c, key));
    data.on_is_own(|id| crate::playlist_menu::owned(&id));
    let c = ctx.clone();
    data.on_save(move || {
        if let Some(p) = SHOWN.with_borrow(Clone::clone) {
            crate::saves::toggle_playlist(&c, p);
        }
    });
    let c = ctx.clone();
    data.on_retry(move || {
        // While the stored session can't connect, this load waits for a reconnect.
        c.reconnect();
        // The page as it was opened, an artist's header and all.
        c.show_current();
    });
}

fn with_list<T>(f: impl FnOnce(&mut TrackList) -> T) -> Option<T> {
    LIST.with(|l| l.borrow_mut().as_mut().map(f))
}

/// The page is being shown.
pub fn open(ctx: &Rc<Ctx>, id: &PlaylistId) {
    open_with(ctx, id, None);
}

/// An artist's songs, or with `videos` its videos, as the page shows them from the artist's
/// "Show all": titled for the artist, its photo the cover.
pub fn open_from_artist(ctx: &Rc<Ctx>, id: &PlaylistId, artist: &FromArtist, videos: bool) {
    open_with(ctx, id, Some((artist, videos)));
}

fn open_with(ctx: &Rc<Ctx>, id: &PlaylistId, from: Option<(&FromArtist, bool)>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<PlaylistData>();
    let liked = is_liked_songs(id);
    data.set_id(id.0.as_str().into());
    data.set_liked_songs(liked);
    data.set_loading(true);
    data.set_error("".into());
    data.set_title(if liked { liked_songs() } else { "" }.into());
    data.set_kind(tr!("Playlist").into());
    data.set_byline("".into());
    data.set_meta("".into());
    data.set_cover(Default::default());
    ctx.covers
        .single(PageKind::Playlist, COVER_SLOT, "", HEADER_COVER, |_| {});
    data.set_wash_dark(Default::default());
    data.set_wash_light(Default::default());
    data.set_tracks(Default::default());
    data.set_editable(false);
    data.set_can_save(false);
    data.set_saved(false);
    SHOWN.with_borrow_mut(|s| *s = None);
    data.set_more_coming(false);
    data.set_dragging(false);
    data.set_picked_count(0);
    data.set_picked_first(-1);
    data.set_picked_last(-1);
    reorder::opened();
    data.set_artist_id("".into());
    data.set_round(false);
    if let Some((artist, videos)) = from {
        data.set_title(
            if videos {
                tr!("Videos")
            } else {
                tr!("All songs")
            }
            .into(),
        );
        data.set_kind("".into());
        data.set_byline(crate::ui_bridge::shown(&artist.name));
        data.set_artist_id(artist.id.0.as_str().into());
        data.set_round(true);
        if let Some(url) = &artist.photo {
            header_cover(ctx, &ui, url);
        }
    }
    let from = from.map(|(artist, _)| artist.clone());
    LIST.with(|l| *l.borrow_mut() = None);
    let opened = OPENED.with(|o| {
        o.set(o.get() + 1);
        o.get()
    });
    // Signed out, Liked songs is the account's: the page asks to sign in instead.
    if liked && ctx.signed_out() {
        data.set_loading(false);
        return;
    }

    let page = ctx.current_page();
    let place = match &from {
        Some(artist) => Place::Artist(artist.id.clone()),
        None => Place::Playlist(id.clone()),
    };
    let visit = ctx.visit();
    // A play from the list while its pages arrive: the ones to come join its queue, even
    // once the page is left.
    let arriving = Arriving::default();
    let mut tracks = 0;
    let wanted = id.clone();
    let made = crate::playlist_menu::made_here(&id.0);
    let ahead = ahead::playlist(ctx, id);
    let read_ahead = if ahead.is_some() { " (read ahead)" } else { "" };
    // Its header, kept with the whole list once it's in, for Back and Forward (`ahead`),
    // unless it's changed here meanwhile.
    let mut summary = None;
    let mut saved = None;
    let asked = ahead::changes();
    ctx.stream(
        // Liked songs loads like any playlist; the header shown for it is ours.
        move |source, parts| fetch(source, wanted, made, ahead, parts),
        move |ctx, ui, part| {
            let here = ctx.visit() == visit && OPENED.with(Cell::get) == opened;
            match part {
                Part::Page(PlaylistPart::First(p), took) => {
                    if !here {
                        return ControlFlow::Break(());
                    }
                    tracks = p.tracks.len();
                    summary = Some(p.summary.clone());
                    saved = p.saved;
                    log!(
                        "playlist: first page, {tracks} tracks in {} ms{read_ahead}",
                        took.as_millis()
                    );
                    show(ctx, ui, p, place.clone(), from.as_ref(), &arriving);
                    ControlFlow::Continue(())
                }
                Part::Page(
                    PlaylistPart::More {
                        tracks: more,
                        entries,
                    },
                    _,
                ) => {
                    tracks += more.len();
                    let joined = arriving.join(ctx, &more);
                    if here {
                        with_list(|l| {
                            l.append(more);
                            l.entries.extend(entries);
                            set_meta(ui, &l.tracks());
                        });
                    }
                    if here || joined {
                        ControlFlow::Continue(())
                    } else {
                        ControlFlow::Break(())
                    }
                }
                Part::End(result, took) => {
                    match result {
                        // The page count includes the first: continuations are the rest.
                        Ok(pages) => {
                            log!(
                                "playlist: {tracks} tracks fetched in {} ms ({} continuation(s))",
                                took.as_millis(),
                                pages.saturating_sub(1)
                            );
                            if here && let Some(summary) = summary.take() {
                                with_list(|l| {
                                    let whole = Playlist {
                                        summary,
                                        tracks: l.to_vec(),
                                        pages,
                                        entries: l.entries.clone(),
                                        editable: l.editable,
                                        saved,
                                    };
                                    ahead::showing(
                                        &page,
                                        ahead::Answer::Playlist(Ok((whole, None))),
                                        asked,
                                    );
                                });
                            }
                        }
                        Err(e) if here && ui.global::<PlaylistData>().get_loading() => {
                            let data = ui.global::<PlaylistData>();
                            data.set_loading(false);
                            data.set_error(content::error_text("playlist", &e).into());
                        }
                        // The songs shown stay; the list ends there.
                        Err(e) => log!("playlist: a later page didn't load: {e}"),
                    }
                    if here {
                        with_list(|l| l.arriving = None);
                        ui.global::<PlaylistData>().set_more_coming(false);
                    }
                    ControlFlow::Break(())
                }
            }
        },
    );
}

/// The first page has arrived: the header, the songs so far, and the list that plays them.
/// An artist's list keeps the artist's header, and plays as from the artist's page.
fn show(
    ctx: &Rc<Ctx>,
    ui: &AppWindow,
    playlist: Playlist,
    place: Place,
    from: Option<&FromArtist>,
    arriving: &Arriving,
) {
    let data = ui.global::<PlaylistData>();
    data.set_loading(false);
    let liked = data.get_liked_songs();
    let s = &playlist.summary;
    if from.is_none() {
        crate::sidebar::opened(ctx, crate::sidebar::playlist_entry(s));
    }
    set_meta(ui, &playlist.tracks);
    // Liked songs shows its own heart instead of the service's artwork.
    if !liked && from.is_none() {
        data.set_title(crate::ui_bridge::shown(&s.title));
        data.set_byline(crate::ui_bridge::shown(
            s.author.as_deref().unwrap_or_default(),
        ));
        if let Some(url) = &s.thumbnail {
            header_cover(ctx, ui, url);
        }
    }
    let label = match from {
        Some(artist) => artist.name.clone(),
        None if liked => liked_songs().into(),
        None => s.title.clone(),
    };
    let (mut list, model) = TrackList::new(playlist.tracks, ctx);
    list.entries = playlist.entries;
    list.editable = playlist.editable;
    data.set_editable(playlist.editable);
    // Someone else's: neither the account's own nor Liked songs, nor an artist's list. Signed
    // out the page has no toggle, and the bookmark asks to sign in.
    let own = playlist.editable || crate::playlist_menu::owned(&s.id.0);
    let toggle = playlist.saved.is_some() || ctx.signed_out();
    data.set_can_save(!liked && from.is_none() && !own && toggle);
    data.set_saved(crate::saves::list_saved(&s.id.0, playlist.saved));
    SHOWN.with_borrow_mut(|shown| *shown = Some(s.clone()));
    data.set_more_coming(true);
    list.from = PlayingFrom::on_page(label, place);
    list.arriving = Some(arriving.clone());
    list.hint_first(ctx);
    data.set_tracks(model);
    LIST.with(|l| *l.borrow_mut() = Some(list));
}

/// The header's cover from `url`, and its washes, unless another playlist opened meanwhile.
fn header_cover(ctx: &Rc<Ctx>, ui: &AppWindow, url: &str) {
    let weak = ui.as_weak();
    let wanted = ui.global::<PlaylistData>().get_id();
    let (c, cover) = (ctx.clone(), url.to_string());
    ctx.covers.single(
        PageKind::Playlist,
        COVER_SLOT,
        url,
        HEADER_COVER,
        move |img| {
            let Some(ui) = weak.upgrade() else { return };
            let data = ui.global::<PlaylistData>();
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
                    let data = ui.global::<PlaylistData>();
                    if data.get_id() == wash_wanted {
                        data.set_wash_dark(w.dark);
                        data.set_wash_light(w.light);
                    }
                });
            }
            data.set_cover(img);
        },
    );
}

/// The header's song count and length, for the songs arrived so far. An empty playlist
/// says it has no songs yet, and one made here this run that it's private.
fn set_meta<T: std::borrow::Borrow<Track>>(ui: &AppWindow, tracks: &[T]) {
    let data = ui.global::<PlaylistData>();
    if tracks.is_empty() {
        let made = crate::playlist_menu::made_here(&data.get_id());
        data.set_meta(if made {
            tr!("Private, no songs yet").into()
        } else {
            tr!("No songs yet").into()
        });
        return;
    }
    let n = content::songs(tracks.len());
    let length = content::total_length(tracks).unwrap_or_default();
    data.set_meta(content::meta(&[n.as_str(), &length]).into());
}

/// The controller's state changed (track, play/pause, queue).
pub fn player_changed(_ctx: &Rc<Ctx>, state: &PlayerState) {
    with_list(|l| l.follow(Some(state)));
}

/// Signed in or out: Liked songs on screen is another account's, or none, so it opens again.
pub fn account_changed(ctx: &Rc<Ctx>, _signed_in: bool) {
    if let crate::router::Page::Playlist { id } = ctx.current_page()
        && is_liked_songs(&id)
    {
        open(ctx, &id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A playlist just made reads as not found for a moment: it's read again until it's
    /// there, and no more than the waits allow.
    #[tokio::test]
    async fn a_new_playlist_is_read_again_until_found() {
        let waits = [Duration::from_millis(1); 3];
        let answers = |found_at: usize| {
            let mut reads = 0;
            move || {
                reads += 1;
                let answer = if reads >= found_at {
                    Ok(reads)
                } else {
                    Err(ApiError::NotFound)
                };
                std::future::ready(answer)
            }
        };
        assert_eq!(until_found(&waits, answers(3)).await, Ok(3));
        assert_eq!(
            until_found(&waits, answers(5)).await,
            Err(ApiError::NotFound)
        );
        // Another error, or no waits (a playlist not made here), is answered at once.
        let mut reads = 0;
        let other = until_found(&waits, || {
            reads += 1;
            std::future::ready(Err::<(), _>(ApiError::AuthExpired))
        });
        assert_eq!(other.await, Err(ApiError::AuthExpired));
        assert_eq!(reads, 1);
        assert_eq!(until_found(&[], answers(2)).await, Err(ApiError::NotFound));
    }
}
