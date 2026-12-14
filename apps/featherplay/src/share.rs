//! Copy link, in the song menu, the album page's ⋯, the item menu (every card, the playlist
//! and artist pages' ⋯) and the sidebar's menu: the item's link on the music site
//! (`featherplay_controller::link::share_link`) on the clipboard, through the window's hidden
//! field (`AppWindow.copy-text`), and the toast "Link copied". An album's link is its audio
//! playlist's (`OLAK5uy_…`, what YouTube Music's own Share gives) once its page has been
//! open this run, else its page's (`browse/MPREb_…`).

use featherplay_controller::link::{Link, share_link};
use featherplay_core::model::{AlbumId, ArtistId, PlaylistId, TrackId};
use featherplay_core::tr;

use crate::app::Ctx;
use crate::pages::album;
use crate::ui::ItemKind;

/// Puts `to`'s link on the clipboard and says so.
pub fn copy(ctx: &Ctx, to: &Link) {
    let Some(ui) = ctx.window() else { return };
    ui.invoke_copy_text(share_link(to).into());
    ctx.toast(tr!("Link copied"));
}

/// A song's link.
pub fn song(id: &str) -> Link {
    Link::Track(TrackId(id.to_string()))
}

/// What a card or a sidebar entry of `kind` `id` links to.
pub fn item(kind: ItemKind, id: &str) -> Link {
    match kind {
        ItemKind::Album => album_link(id),
        ItemKind::Artist => Link::Artist(ArtistId(id.to_string())),
        ItemKind::Song => song(id),
        ItemKind::Playlist => Link::Playlist(PlaylistId(id.to_string())),
    }
}

/// An album's link: its audio playlist when known (`album::audio_playlist`), else its page.
pub fn album_link(id: &str) -> Link {
    match album::audio_playlist(id) {
        Some(list) => Link::Playlist(list),
        None => Link::Album(AlbumId(id.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_card_links_to_its_own_page() {
        let cases = [
            (ItemKind::Song, "UjiL0RxrDAI", "watch?v=UjiL0RxrDAI"),
            (ItemKind::Artist, "UCabc", "channel/UCabc"),
            (ItemKind::Playlist, "VLPLabc", "playlist?list=PLabc"),
            // Never opened, so its playlist isn't known: its page.
            (ItemKind::Album, "MPREb_unopened", "browse/MPREb_unopened"),
        ];
        for (kind, id, want) in cases {
            assert_eq!(
                share_link(&item(kind, id)),
                format!("https://music.youtube.com/{want}"),
                "{kind:?}"
            );
        }
    }
}
