//! The song menu (ui/song_menu.slint): Play next, Add to queue, Like or Dislike, Add to
//! playlist, Start radio, then Save to library (`saves::toggle_song`, offered when the song's
//! row gave its library tokens) and Copy link (`share`). Rows open it from Slint with the row's `TrackRow`; the actions
//! need the full `Track`, so pages hand their loaded tracks to `remember` first.
//!
//! Likes from the menu and from the hearts in the rows go through `set_like`, which sends one
//! `Action::Rate` and flips the heart on every page's rows at once.
//!
//! A song row or card the pointer rests on (`RowHover`) sends `Action::Prefetch` with its
//! remembered track, so the controller resolves it before the click.

use std::borrow::Borrow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use featherplay_core::model::{LikeStatus, PlaylistId, Track, TrackId};
use featherplay_core::tr;
use slint::{ComponentHandle, Model};

use crate::app::Ctx;
use crate::controller::Action;
use crate::pages::{self, content};
use crate::router::Page;
use crate::toast;
use crate::ui::{
    AlbumData, ArtistData, HistoryData, HomeData, LibraryData, Player, PlaylistData, RowHover,
    SearchData, SongMenu, Theme,
};

/// Tracks remembered for the menu; the map starts over past this.
const KNOWN_CAP: usize = 20_000;

/// A remembered track, found by its id. Shared with the page lists that show it
/// (`share`), so a long list's songs aren't held twice.
struct Known(Rc<Track>);

impl Borrow<str> for Known {
    fn borrow(&self) -> &str {
        &self.0.id.0
    }
}

impl Hash for Known {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.id.0.as_str().hash(state);
    }
}

impl PartialEq for Known {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl Eq for Known {}

thread_local! {
    static KNOWN: RefCell<HashSet<Known>> = RefCell::new(HashSet::new());
}

/// Room for `more` tracks: the remembered ones start over past `KNOWN_CAP`.
fn make_room(known: &mut HashSet<Known>, more: usize) {
    if known.len() + more > KNOWN_CAP {
        known.clear();
        known.shrink_to_fit();
    }
}

/// Remembers `t` in `known`, as `remember` says, and returns the copy remembered.
fn keep(known: &mut HashSet<Known>, t: Rc<Track>) -> Rc<Track> {
    let Some(Known(old)) = known.take(t.id.0.as_str()) else {
        known.insert(Known(t.clone()));
        return t;
    };
    // Compared without the known tokens when the copy has none, so a copy that differs only
    // in them isn't copied again each time it's shown.
    let kept = match (&t.library, &old.library) {
        (None, Some(tokens)) => Some(tokens.clone()),
        _ => None,
    };
    let new = match kept {
        None if *old == *t => old,
        None => t,
        Some(tokens) => {
            let with = Track {
                library: Some(tokens),
                ..(*t).clone()
            };
            if *old == with { old } else { Rc::new(with) }
        }
    };
    known.insert(Known(new.clone()));
    new
}

/// Lets the menu find these tracks by id: one copy of each, none of a track remembered as
/// it is (a page shown again). A copy without library tokens (a Home card's, the queue's)
/// keeps the ones known: Save to library stays offered.
pub fn remember<'a>(tracks: impl IntoIterator<Item = &'a Track>) {
    let tracks = tracks.into_iter();
    KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        let (least, most) = tracks.size_hint();
        make_room(&mut k, most.unwrap_or(least));
        for t in tracks {
            let unchanged = k.get(t.id.0.as_str()).is_some_and(|known| *known.0 == *t);
            if !unchanged {
                make_room(&mut k, 1);
                keep(&mut k, Rc::new(t.clone()));
            }
        }
    });
}

/// A page list's tracks, remembered as `remember` does, each as the one copy the list and
/// the menu share: the copy remembered already when it's the same (Liked songs shown on the
/// Library page and as a playlist hold their songs once), else `t`. A copy without the
/// known library tokens stays the list's own, and the known one keeps them.
pub fn share(tracks: Vec<Track>) -> Vec<Rc<Track>> {
    KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        make_room(&mut k, tracks.len());
        // Not `collect`ed from `tracks`: that would keep their allocation, 22 times the size.
        let mut shared = Vec::with_capacity(tracks.len());
        for t in tracks {
            if let Some(known) = k.get(t.id.0.as_str())
                && *known.0 == t
            {
                shared.push(known.0.clone());
                continue;
            }
            make_room(&mut k, 1);
            let t = Rc::new(t);
            let known = keep(&mut k, t.clone());
            shared.push(if known.library == t.library { known } else { t });
        }
        shared
    })
}

/// A remembered track, by id.
pub fn find(id: &str) -> Option<Track> {
    KNOWN.with(|k| k.borrow().get(id).map(|t| Track::clone(&t.0)))
}

/// A rating made here, for the remembered track: its rows and the pages shown again from
/// what they showed (`pages::ahead`) read it.
pub fn remember_rating(id: &TrackId, status: LikeStatus) {
    KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        if let Some(Known(mut t)) = k.take(id.0.as_str()) {
            // The list's copy keeps what it was loaded with, as before.
            Rc::make_mut(&mut t).like = status;
            k.insert(Known(t));
        }
    });
}

/// A remembered track's rating, with the likes made since it was loaded.
pub fn like_of(id: &TrackId) -> Option<LikeStatus> {
    KNOWN.with(|k| k.borrow().get(id.0.as_str()).map(|t| t.0.like))
}

pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let c = ctx.clone();
    ui.global::<RowHover>().on_rested(move |id| {
        let track = find(&id);
        if matches!(c.current_page(), Page::NowPlaying)
            && let Some(url) = track.as_ref().and_then(|t| t.thumbnail.as_deref())
        {
            // At the bar's size: small, it shows on Now playing until the page's size
            // arrives (`landing`), and a page-size copy per row rested on would push the
            // covers on screen out of the memory cache.
            crate::bar::prefetch_cover(&c, url);
        }
        c.send(Action::WakeOutput);
        c.send(Action::Prefetch {
            id: TrackId(id.into()),
            track,
        });
    });
    let menu = ui.global::<SongMenu>();

    let c = ctx.clone();
    menu.on_opened(move |id| {
        let Some(ui) = c.window() else { return };
        // An Autoplay song in Up next that no page showed: its actions find it from here on.
        if find(&id).is_none()
            && let Some(t) = crate::queue_panel::upcoming_track(&id)
        {
            remember(std::iter::once(&t));
        }
        let menu = ui.global::<SongMenu>();
        // Album rows carry no per-row cover; inject the album's header cover when opened from it.
        // (The `opened` this `show` calls again is dropped, as a callback can't run inside itself:
        // the rest is set up below.)
        let mut row = menu.get_track();
        if row.cover.size().width == 0
            && matches!(c.current_page(), Page::Album { .. })
            && crate::pages::album::has_track(id.as_str())
        {
            let cover = ui.global::<AlbumData>().get_cover();
            if cover.size().width > 0 {
                row.cover = cover;
                menu.invoke_show(
                    row,
                    menu.get_anchor_x(),
                    menu.get_anchor_y(),
                    menu.get_anchor_top(),
                );
            }
        }
        // The library playlists the sidebar knows, without Liked songs; reuses loaded covers from
        // `SidebarData.items` and lazily decodes any missing ones only when the menu opens.
        menu.set_signed_in(!c.signed_out());
        menu.set_playlists(crate::sidebar::playlists_for_menu(&c));
        menu.set_named(id.starts_with(featherplay_controller::stats::import::NAMED));
        menu.set_library(KNOWN.with_borrow(|k| {
            crate::saves::song_state(&id, k.get(id.as_str()).and_then(|t| t.0.library.as_deref()))
        }));
        crate::pages::stats::menu_line(&c, id.to_string());
    });

    let c = ctx.clone();
    menu.on_play_next(move |id| {
        let Some(ui) = c.window() else { return };
        // Opened on an Up next row: that row moves rather than the song going in twice.
        if let Ok(k) = usize::try_from(ui.global::<SongMenu>().get_queue_index())
            && let Some(t) = crate::queue_panel::play_next_row(&c, k, &id)
        {
            c.toast(&tr!("Playing next: {}", t.display_title()));
            return;
        }
        match find(&id) {
            Some(t) => {
                c.toast(&tr!("Playing next: {}", t.display_title()));
                c.send(Action::PlayNext(t));
            }
            None => log!("play next: unknown track {id}"),
        }
    });
    let c = ctx.clone();
    menu.on_add_to_queue(move |id| match find(&id) {
        Some(t) => {
            c.toast(&tr!("Added to queue: {}", t.display_title()));
            c.send(Action::AddToQueue(t));
        }
        None => log!("add to queue: unknown track {id}"),
    });
    let c = ctx.clone();
    menu.on_like(move |id, liked| set_like(&c, &TrackId(id.into()), liked));
    let c = ctx.clone();
    menu.on_dislike(move |id| {
        if !c.needs_account(tr!("Sign in to rate songs")) {
            rate(&c, &TrackId(id.into()), LikeStatus::Dislike);
        }
    });
    let c = ctx.clone();
    menu.on_add_signed_out(move || {
        c.needs_account(tr!("Sign in to add songs to your playlists"));
    });
    let c = ctx.clone();
    menu.on_add_to_playlist(move |track, playlist| {
        let name = c.window().and_then(|ui| {
            let playlists = ui.global::<SongMenu>().get_playlists();
            playlists
                .iter()
                .find(|p| p.id == playlist)
                .map(|p| p.title.to_string())
        });
        let id = PlaylistId(playlist.to_string());
        crate::pages::ahead::forget_playlist(&id);
        c.send(Action::AddToPlaylist {
            playlist: id.clone(),
            tracks: vec![TrackId(track.into())],
        });
        if let Some(name) = name {
            toast::show_with(&c, &tr!("Saved to {}", name), tr!("View"), move |c| {
                c.navigate(Page::Playlist { id: id.clone() })
            });
        }
    });
    let c = ctx.clone();
    menu.on_start_radio(move |id| c.send(Action::Radio(TrackId(id.into()))));
    let c = ctx.clone();
    menu.on_save(move |id, save| match find(&id) {
        Some(t) => crate::saves::toggle_song(&c, t, save),
        None => log!("save to library: unknown track {id}"),
    });
    let c = ctx.clone();
    menu.on_copy_link(move |id| crate::share::copy(&c, &crate::share::song(&id)));
    let c = ctx.clone();
    menu.on_search_named(move |id| {
        if let Some(t) = find(&id) {
            c.navigate(Page::Search {
                query: format!("{} {}", crate::ui_bridge::artist_names(&t.artists), t.title),
            });
        }
    });
}

/// Likes (`true`) or removes the like of a track.
pub fn set_like(ctx: &Ctx, id: &TrackId, liked: bool) {
    if ctx.needs_account(tr!("Sign in to like songs")) {
        return;
    }
    let status = if liked {
        LikeStatus::Like
    } else {
        LikeStatus::Indifferent
    };
    rate(ctx, id, status);
    ctx.toast(if liked {
        tr!("Added to Liked songs")
    } else {
        tr!("Removed from Liked songs")
    });
}

/// One write to the account; the hearts flip at once on every page and in the bar (the
/// controller's state puts the bar back if the write fails).
pub fn rate(ctx: &Ctx, id: &TrackId, status: LikeStatus) {
    ctx.send(Action::Rate(id.clone(), status));
    show_rating(ctx, id, status);
}

/// Shows a rating everywhere the track is: the hearts on every page's rows and in the bar,
/// and the remembered track. `rate` sends the write first; the album menu's job, after its
/// own write went through.
pub fn show_rating(ctx: &Ctx, id: &TrackId, status: LikeStatus) {
    remember_rating(id, status);
    let Some(ui) = ctx.window() else { return };
    let liked = status == LikeStatus::Like;
    pages::album::set_liked(&ui.global::<AlbumData>().get_tracks(), &id.0, liked);
    pages::playlist::set_liked(&ui.global::<PlaylistData>().get_tracks(), &id.0, liked);
    pages::library::set_liked(&ui.global::<LibraryData>().get_liked(), &id.0, liked);
    pages::history::set_liked(&ui.global::<HistoryData>().get_tracks(), &id.0, liked);
    pages::search::set_liked(&ui.global::<SearchData>().get_songs(), &id.0, liked);
    let artist = ui.global::<ArtistData>();
    pages::artist::set_liked(&artist.get_top_songs(), &artist.get_videos(), &id.0, liked);
    content::set_liked(&ui.global::<HomeData>().get_next(), &id.0, liked);
    // Home's band: its heart, on a fresh start (resuming it follows the bar's).
    let home = ui.global::<HomeData>();
    let mut band = home.get_track();
    if band.id.as_str() == id.0 && band.liked != liked {
        band.liked = liked;
        home.set_track(band);
    }
    let player = ui.global::<Player>();
    if player.get_track_id().as_str() == id.0 {
        player.set_liked(liked);
        player.set_disliked(status == LikeStatus::Dislike);
    }
}

/// `--snapshot album-menu`: opens the menu on the album's third track where its ⋯ opens it
/// (ui/pages/album.slint: 8 px in from the row's bottom right; without the Up next panel),
/// so the menu flips to the left of the anchor.
pub fn show_for_snapshot(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    let Some(row) = ui.global::<AlbumData>().get_tracks().row_data(2) else {
        return;
    };
    let size = ui.window().size().to_logical(ui.window().scale_factor());
    let t = ui.global::<Theme>();
    let side = if size.width >= t.get_wide_min() {
        t.get_sidebar_w()
    } else {
        t.get_rail_w()
    };
    let cover_h = if size.width - side >= 900.0 {
        232.0
    } else {
        200.0
    };
    // The album page runs up under the top bar, so its header (`header-h`) starts below it,
    // in window coordinates as in the page's.
    let header_h = t.get_top_bar_h() + t.get_page_top() + cover_h + t.get_s6();
    let x = size.width - t.get_page_pad();
    let top = header_h + 2.0 * t.get_track_row_h();
    let y = top + t.get_track_row_h() - 8.0;
    ui.global::<SongMenu>().invoke_show(row, x, y, top);
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::VideoType;

    use super::*;

    fn track(id: &str, title: &str) -> Track {
        Track {
            id: TrackId(id.into()),
            title: title.into(),
            artists: Vec::new(),
            album: None,
            duration: None,
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            counterpart: None,
            library: None,
        }
    }

    #[test]
    fn remembered_again_the_newest_wins() {
        let a = track("a", "A");
        remember([&a, &track("b", "B")]);
        remember(std::slice::from_ref(&a));
        assert_eq!(find("a"), Some(a));
        // A rating made here holds until the track is remembered as loaded again.
        remember_rating(&TrackId("b".into()), LikeStatus::Like);
        assert_eq!(like_of(&TrackId("b".into())), Some(LikeStatus::Like));
        remember(&[track("b", "B, retitled")]);
        assert_eq!(
            find("b").map(|t| (t.title, t.like)),
            Some(("B, retitled".into(), LikeStatus::Indifferent))
        );
    }

    /// A list's tracks are the menu's: the same song shown in a second list (Liked songs as a
    /// playlist) is the same copy; one that differs is the list's own and remembered as it
    /// is, but without the tokens known it stays the list's and the menu keeps the tokens.
    #[test]
    fn lists_share_their_tracks_with_the_menu() {
        let first = share(vec![track("s1", "One"), track("s2", "Two")]);
        let again = share(vec![track("s1", "One"), track("s2", "Two, retitled")]);
        assert!(Rc::ptr_eq(&first[0], &again[0]), "the same song, one copy");
        assert!(!Rc::ptr_eq(&first[1], &again[1]));
        assert_eq!(find("s2").map(|t| t.title), Some("Two, retitled".into()));

        let tokens = Some(std::sync::Arc::new(
            featherplay_core::model::LibraryToggle {
                saved: false,
                add: "a".into(),
                remove: "r".into(),
            },
        ));
        let with = share(vec![Track {
            library: tokens.clone(),
            ..track("s3", "Three")
        }]);
        let without = share(vec![track("s3", "Three")]);
        assert!(!Rc::ptr_eq(&with[0], &without[0]));
        assert_eq!(without[0].library, None, "the list's copy as it came");
        assert_eq!(
            find("s3").map(|t| t.library),
            Some(tokens),
            "the menu keeps them"
        );
    }

    #[test]
    fn a_copy_without_library_tokens_keeps_the_known_ones() {
        let toggle = |add: &str| {
            Some(std::sync::Arc::new(
                featherplay_core::model::LibraryToggle {
                    saved: false,
                    add: add.into(),
                    remove: "r".into(),
                },
            ))
        };
        let with = Track {
            library: toggle("a1"),
            ..track("lib", "L")
        };
        remember(std::slice::from_ref(&with));
        // The same song without tokens (a Home card's): the tokens stay.
        remember(&[track("lib", "L")]);
        assert_eq!(find("lib"), Some(with.clone()));
        // Retitled, still without: the title changes, the tokens stay.
        remember(&[track("lib", "L2")]);
        assert_eq!(
            find("lib").map(|t| (t.title, t.library)),
            Some(("L2".into(), toggle("a1")))
        );
        // With other tokens: they replace the known ones.
        let other = Track {
            library: toggle("a2"),
            ..track("lib", "L2")
        };
        remember(std::slice::from_ref(&other));
        assert_eq!(find("lib"), Some(other));
    }
}
