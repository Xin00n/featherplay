//! Save to library and Subscribe: the album and playlist headers' bookmark
//! (`ui/pages/content.slint`'s `SaveButton`), the artist's Subscribe pill (`SubscribePill`)
//! and the song menu's Save to library. Each press is one write to the account, never
//! retried; signed out, it asks to sign in instead, as the hearts do.
//!
//! The control switches at once. A press while its write is on its way is ignored; when the
//! write fails, the control switches back and an error toast says why. A save or removal
//! says so in a toast; Subscribe has none (the pill says Subscribed), and Unsubscribe's
//! offers Undo, which subscribes again.
//!
//! What was changed here this run is kept: a page shown again from what it showed
//! (`pages::ahead`) shows the change, and the library's lists as they're fetched again (the
//! Library page's, the sidebar's) are laid over with it (`lay_over_*`) until the service
//! lists the change itself, which it may take a moment to do. The lists on screen are
//! fetched again at once.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use featherplay_core::model::{ArtistId, LibraryToggle, PlaylistId, Track};
use featherplay_core::tr;
use featherplay_ytm::convert::bare_playlist_id;
use featherplay_ytm::{AlbumSummary, ApiError, ArtistSummary, PlaylistSummary};
use slint::ComponentHandle;

use crate::app::Ctx;
use crate::library_list::Kind;
use crate::playlist_menu::failure_text;
use crate::router::LibraryTab;
use crate::ui::{AlbumData, ArtistData, PlaylistData};

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// What's been changed here this run.
#[derive(Default)]
struct State {
    /// Albums (by page id) and playlists (by bare id): saved or not.
    lists: HashMap<String, bool>,
    /// Artists, by page id: subscribed or not.
    artists: HashMap<String, bool>,
    /// Songs, by id: saved or not.
    songs: HashMap<String, bool>,
    /// The keys above whose write is on its way.
    busy: HashSet<String>,
    /// The changes the library's lists may not have yet, newest first.
    albums_list: Vec<(AlbumSummary, bool)>,
    playlists_list: Vec<(PlaylistSummary, bool)>,
    artists_list: Vec<(ArtistSummary, bool)>,
    songs_list: Vec<(Track, bool)>,
}

/// Whether album or playlist `id` is saved: as changed here, else as `loaded`.
pub fn list_saved(id: &str, loaded: Option<bool>) -> bool {
    STATE
        .with_borrow(|s| s.lists.get(bare_playlist_id(id)).copied())
        .or(loaded)
        .unwrap_or(false)
}

/// Whether artist `id` is subscribed to: as changed here, else as `loaded`.
pub fn subscribed(id: &str, loaded: bool) -> bool {
    STATE
        .with_borrow(|s| s.artists.get(id).copied())
        .unwrap_or(loaded)
}

/// The song's place in the library as the song menu shows it (`SongMenu.library`): 0 when
/// its row gave no tokens, 1 not saved, 2 saved (as changed here, else as loaded).
pub fn song_state(id: &str, library: Option<&LibraryToggle>) -> i32 {
    let Some(l) = library else { return 0 };
    let saved = STATE
        .with_borrow(|s| s.songs.get(id).copied())
        .unwrap_or(l.saved);
    if saved { 2 } else { 1 }
}

/// An album page's bookmark (`AlbumData.save`): saves the album by its audio playlist, or
/// removes it.
pub fn toggle_album(ctx: &Rc<Ctx>, album: AlbumSummary, list: PlaylistId) {
    let id = album.id.0.clone();
    toggle_list(ctx, id, list, Bookmarked::Album(album));
}

/// A playlist page's bookmark (`PlaylistData.save`), on someone else's playlist.
pub fn toggle_playlist(ctx: &Rc<Ctx>, playlist: PlaylistSummary) {
    let id = bare_playlist_id(&playlist.id.0).to_string();
    toggle_list(
        ctx,
        id.clone(),
        PlaylistId(id),
        Bookmarked::Playlist(playlist),
    );
}

/// What a header's bookmark saves.
enum Bookmarked {
    Album(AlbumSummary),
    Playlist(PlaylistSummary),
}

/// The bookmark on the page of `item` (its key `id`), which saves or removes `list`: one
/// path for albums and playlists, so the write and its answer are compiled once.
fn toggle_list(ctx: &Rc<Ctx>, id: String, list: PlaylistId, item: Bookmarked) {
    let (kind, why) = match item {
        Bookmarked::Album(_) => (Kind::Album, tr!("Sign in to save albums to your library")),
        Bookmarked::Playlist(_) => (
            Kind::Playlist,
            tr!("Sign in to save playlists to your library"),
        ),
    };
    if ctx.needs_account(why) || !start(&id) {
        return;
    }
    let save = !shown_saved(ctx, kind);
    set_list(ctx, kind, &id, save);
    let title = match &item {
        Bookmarked::Album(a) => a.title.clone(),
        Bookmarked::Playlist(p) => p.title.clone(),
    };
    if kind == Kind::Playlist {
        crate::pages::ahead::forget_playlist(&list);
    }
    ctx.load(
        move |source| async move {
            if save {
                source.save_to_library(&list).await
            } else {
                source.remove_playlist_from_library(&list).await
            }
        },
        move |ctx, _, result| {
            finish(&id);
            match result {
                Ok(()) => {
                    STATE.with_borrow_mut(|s| {
                        s.lists.insert(id.clone(), save);
                        match item {
                            Bookmarked::Album(a) => note(&mut s.albums_list, a, save, |a| &a.id.0),
                            Bookmarked::Playlist(p) => {
                                note(&mut s.playlists_list, p, save, |p| {
                                    bare_playlist_id(&p.id.0)
                                });
                            }
                        }
                    });
                    saved_toast(ctx, &title, save);
                    if kind == Kind::Album {
                        crate::sidebar::library_changed(ctx, Kind::Album);
                        crate::pages::library::changed(ctx, LibraryTab::Albums);
                    } else {
                        crate::sidebar::load_playlists(ctx);
                        crate::pages::library::changed(ctx, LibraryTab::Playlists);
                    }
                }
                Err(e) => {
                    set_list(ctx, kind, &id, !save);
                    write_failed(ctx, &title, save, &e);
                }
            }
        },
    );
}

/// The artist page's Subscribe pill (`ArtistData.subscribe`): subscribes to `channel` (the
/// header's, `Artist::subscribe_to`), or unsubscribes without asking, with Undo in the toast.
pub fn toggle_subscribe(ctx: &Rc<Ctx>, artist: ArtistSummary, channel: ArtistId) {
    let on = !shown_subscribed(ctx, &artist.id.0);
    subscribe(ctx, artist, channel, on);
}

fn subscribe(ctx: &Rc<Ctx>, artist: ArtistSummary, channel: ArtistId, on: bool) {
    let id = artist.id.0.clone();
    if ctx.needs_account(tr!("Sign in to subscribe to artists")) || !start(&id) {
        return;
    }
    set_subscribed(ctx, &id, on);
    let sent = channel.clone();
    ctx.load(
        move |source| async move { source.subscribe(&sent, on).await },
        move |ctx, _, result| {
            finish(&id);
            let name = crate::ui_bridge::shown(&artist.name).to_string();
            match result {
                Ok(()) => {
                    STATE.with_borrow_mut(|s| {
                        s.artists.insert(id.clone(), on);
                        note(&mut s.artists_list, artist.clone(), on, |a| &a.id.0);
                    });
                    if !on {
                        crate::toast::show_with(
                            ctx,
                            &tr!("Unsubscribed from {}", name),
                            tr!("Undo"),
                            move |c| subscribe(c, artist.clone(), channel.clone(), true),
                        );
                    }
                    crate::sidebar::library_changed(ctx, Kind::Artist);
                    crate::pages::library::changed(ctx, LibraryTab::Artists);
                }
                Err(e) => {
                    set_subscribed(ctx, &id, !on);
                    let failed = if on {
                        tr!("Couldn't subscribe to {}.", name)
                    } else {
                        tr!("Couldn't unsubscribe from {}.", name)
                    };
                    ctx.toast_error(&failure_text(&failed, &e));
                }
            }
        },
    );
}

/// The song menu's Save to library (`save`) or Remove from library, with the token the song's
/// row gave for it.
pub fn toggle_song(ctx: &Rc<Ctx>, track: Track, save: bool) {
    let id = track.id.0.clone();
    if ctx.needs_account(tr!("Sign in to save songs to your library")) {
        return;
    }
    let Some(library) = track.library.as_deref() else {
        return;
    };
    let token = if save { &library.add } else { &library.remove }.clone();
    if !start(&id) {
        return;
    }
    let before = STATE.with_borrow_mut(|s| s.songs.insert(id.clone(), save));
    let title = track.display_title().to_string();
    ctx.load(
        move |source| async move { source.song_library(&token).await },
        move |ctx, _, result| {
            finish(&id);
            match result {
                Ok(()) => {
                    STATE.with_borrow_mut(|s| note(&mut s.songs_list, track, save, |t| &t.id.0));
                    saved_toast(ctx, &title, save);
                    crate::pages::library::changed(ctx, LibraryTab::Songs);
                }
                Err(e) => {
                    STATE.with_borrow_mut(|s| match before {
                        Some(b) => s.songs.insert(id.clone(), b),
                        None => s.songs.remove(&id),
                    });
                    write_failed(ctx, &title, save, &e);
                }
            }
        },
    );
}

/// Marks `key`'s write as on its way; `false` when one already is.
fn start(key: &str) -> bool {
    STATE.with_borrow_mut(|s| s.busy.insert(key.to_string()))
}

fn finish(key: &str) {
    STATE.with_borrow_mut(|s| s.busy.remove(key));
}

/// Whether the album or playlist page shows its bookmark filled now.
fn shown_saved(ctx: &Ctx, kind: Kind) -> bool {
    let Some(ui) = ctx.window() else { return false };
    match kind {
        Kind::Album => ui.global::<AlbumData>().get_saved(),
        _ => ui.global::<PlaylistData>().get_saved(),
    }
}

fn shown_subscribed(ctx: &Ctx, id: &str) -> bool {
    ctx.window().is_some_and(|ui| {
        let data = ui.global::<ArtistData>();
        data.get_id() == id && data.get_subscribed()
    })
}

/// The bookmark on album or playlist `id`'s page, if that page is the one shown.
fn set_list(ctx: &Ctx, kind: Kind, id: &str, saved: bool) {
    let Some(ui) = ctx.window() else { return };
    match kind {
        Kind::Album => {
            let data = ui.global::<AlbumData>();
            if data.get_id() == id {
                data.set_saved(saved);
            }
        }
        _ => {
            let data = ui.global::<PlaylistData>();
            if bare_playlist_id(&data.get_id()) == id {
                data.set_saved(saved);
            }
        }
    }
}

fn set_subscribed(ctx: &Ctx, id: &str, on: bool) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<ArtistData>();
    if data.get_id() == id {
        data.set_subscribed(on);
    }
}

fn quoted(name: &str) -> String {
    format!("\u{201C}{}\u{201D}", crate::ui_bridge::shown(name))
}

fn saved_toast(ctx: &Ctx, title: &str, saved: bool) {
    ctx.toast(&if saved {
        tr!("Saved {} to your library", quoted(title))
    } else {
        tr!("Removed {} from your library", quoted(title))
    });
}

fn write_failed(ctx: &Ctx, title: &str, save: bool, e: &ApiError) {
    let failed = if save {
        tr!("Couldn't save {}.", quoted(title))
    } else {
        tr!("Couldn't remove {}.", quoted(title))
    };
    ctx.toast_error(&failure_text(&failed, e));
}

/// Notes a change for the lists: the newest per item, first.
fn note<T>(changes: &mut Vec<(T, bool)>, item: T, saved: bool, key: impl Fn(&T) -> &str) {
    changes.retain(|(c, _)| key(c) != key(&item));
    changes.insert(0, (item, saved));
}

/// Lays the changes made here over a list as fetched: a saved item it doesn't have yet goes
/// to its top, a removed one it still has goes. Changes the list has already are no longer
/// kept.
fn lay_over<T: Clone>(changes: &mut Vec<(T, bool)>, list: &mut Vec<T>, key: impl Fn(&T) -> &str) {
    changes.retain(|(c, saved)| list.iter().any(|x| key(x) == key(c)) != *saved);
    for (c, saved) in changes.iter().rev() {
        if *saved {
            list.insert(0, c.clone());
        } else {
            list.retain(|x| key(x) != key(c));
        }
    }
}

pub fn lay_over_albums(list: &mut Vec<AlbumSummary>) {
    STATE.with_borrow_mut(|s| lay_over(&mut s.albums_list, list, |a| &a.id.0));
}

pub fn lay_over_playlists(list: &mut Vec<PlaylistSummary>) {
    STATE.with_borrow_mut(|s| lay_over(&mut s.playlists_list, list, |p| bare_playlist_id(&p.id.0)));
}

pub fn lay_over_artists(list: &mut Vec<ArtistSummary>) {
    STATE.with_borrow_mut(|s| lay_over(&mut s.artists_list, list, |a| &a.id.0));
}

pub fn lay_over_songs(list: &mut Vec<Track>) {
    STATE.with_borrow_mut(|s| lay_over(&mut s.songs_list, list, |t| &t.id.0));
}

/// Playlist `id` left the library another way (the playlist menu's Remove from library or
/// Delete): its page shows it unsaved, and the lists leave it out while the service still
/// lists it (it does for a while after the write), as they do after a bookmark's removal.
pub fn removed_elsewhere(id: &str) {
    let id = bare_playlist_id(id);
    STATE.with_borrow_mut(|s| {
        s.lists.insert(id.to_string(), false);
        let gone = PlaylistSummary {
            id: PlaylistId(id.to_string()),
            title: String::new(),
            author: None,
            count: None,
            views: None,
            avatar: None,
            thumbnail: None,
            owned: false,
        };
        note(&mut s.playlists_list, gone, false, |p| {
            bare_playlist_id(&p.id.0)
        });
    });
}

/// Another account or identity: what was changed here was the other's.
pub fn forget() {
    STATE.with_borrow_mut(|s| *s = State::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_stays_over_the_list_until_the_list_has_it() {
        fn key(s: &String) -> &str {
            s
        }
        let mut changes = Vec::new();
        note(&mut changes, "new".to_string(), true, key);
        note(&mut changes, "gone".to_string(), false, key);
        // Fetched before the service had either: both laid over.
        let mut list = vec!["gone".to_string(), "kept".to_string()];
        lay_over(&mut changes, &mut list, key);
        assert_eq!(list, ["new", "kept"]);
        assert_eq!(changes.len(), 2);
        // Fetched once it has both: nothing more to lay over.
        let mut list = vec!["new".to_string(), "kept".to_string()];
        lay_over(&mut changes, &mut list, key);
        assert_eq!(list, ["new", "kept"]);
        assert!(changes.is_empty());
        // Saved, then removed again: the newest wins.
        note(&mut changes, "x".to_string(), true, key);
        note(&mut changes, "x".to_string(), false, key);
        let mut list = vec!["x".to_string()];
        lay_over(&mut changes, &mut list, key);
        assert!(list.is_empty());
    }
}
