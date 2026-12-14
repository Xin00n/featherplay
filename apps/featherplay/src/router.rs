//! Pages and the back/forward history. Pure; `app::Ctx::navigate` applies a page to the
//! window (sets `Nav`, calls the page's `open`).

use featherplay_controller::place::Place;
use featherplay_core::model::{AlbumId, ArtistId, PlaylistId};
use featherplay_ytm::BrowseRef;

use crate::ui::PageKind;

/// The back stack keeps at most this many pages.
const MAX_HISTORY: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryTab {
    Liked,
    Songs,
    Playlists,
    Albums,
    Artists,
}

impl LibraryTab {
    pub fn from_index(i: i32) -> LibraryTab {
        match i {
            1 => LibraryTab::Songs,
            2 => LibraryTab::Playlists,
            3 => LibraryTab::Albums,
            4 => LibraryTab::Artists,
            _ => LibraryTab::Liked,
        }
    }

    pub fn index(self) -> i32 {
        self as i32
    }
}

/// Explore's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExploreTab {
    NewReleases,
    Charts,
    Moods,
}

impl ExploreTab {
    pub fn from_index(i: i32) -> ExploreTab {
        match i {
            1 => ExploreTab::Charts,
            2 => ExploreTab::Moods,
            _ => ExploreTab::NewReleases,
        }
    }

    pub fn index(self) -> i32 {
        self as i32
    }
}

/// The artist a list behind one of its shelves' "Show all" is from: the page's header and
/// its way back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FromArtist {
    pub id: ArtistId,
    pub name: String,
    /// The artist's photo, the header's cover.
    pub photo: Option<String>,
}

/// An artist's discography: its albums (`tab` 0) or singles and EPs (1), each kind's page as
/// the artist page linked it (`kinds`), and the page shown (`at`: the kind's, or one of its
/// sort orders).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discography {
    pub artist: FromArtist,
    pub kinds: [Option<BrowseRef>; 2],
    pub tab: usize,
    pub at: BrowseRef,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Explore {
        tab: ExploreTab,
    },
    /// A mood or genre's playlists: its browse `params`, and its name for the title until
    /// the page has loaded.
    Mood {
        params: String,
        title: String,
    },
    /// The listening history.
    History,
    /// What was played on this PC (the play record).
    Stats,
    Library {
        tab: LibraryTab,
    },
    Album {
        id: AlbumId,
    },
    /// `"LM"` is Liked songs.
    Playlist {
        id: PlaylistId,
    },
    Artist {
        id: ArtistId,
    },
    /// An artist's songs or videos (`videos`), all of them: the playlist page, titled for the
    /// artist.
    ArtistSongs {
        id: PlaylistId,
        artist: FromArtist,
        videos: bool,
    },
    /// An artist's albums or singles, all of them.
    Discography(Box<Discography>),
    Search {
        query: String,
    },
    NowPlaying,
    Settings,
    About,
    SignIn,
}

impl Page {
    pub fn kind(&self) -> PageKind {
        match self {
            Page::Home => PageKind::Home,
            Page::Explore { .. } => PageKind::Explore,
            Page::Mood { .. } => PageKind::Mood,
            Page::History => PageKind::History,
            Page::Stats => PageKind::Stats,
            Page::Library { .. } => PageKind::Library,
            Page::Album { .. } => PageKind::Album,
            Page::Playlist { .. } => PageKind::Playlist,
            Page::Artist { .. } => PageKind::Artist,
            Page::ArtistSongs { .. } => PageKind::Playlist,
            Page::Discography(_) => PageKind::Discography,
            Page::Search { .. } => PageKind::Search,
            Page::NowPlaying => PageKind::NowPlaying,
            Page::Settings => PageKind::Settings,
            Page::About => PageKind::About,
            Page::SignIn => PageKind::SignIn,
        }
    }

    /// The pages `Nav.go(kind)` can open: the ones without a parameter.
    pub fn from_kind(kind: PageKind) -> Option<Page> {
        Some(match kind {
            PageKind::Home => Page::Home,
            PageKind::Explore => Page::Explore {
                tab: ExploreTab::NewReleases,
            },
            PageKind::History => Page::History,
            PageKind::Stats => Page::Stats,
            PageKind::Library => Page::Library {
                tab: LibraryTab::Liked,
            },
            PageKind::NowPlaying => Page::NowPlaying,
            PageKind::Settings => Page::Settings,
            PageKind::About => Page::About,
            PageKind::SignIn => Page::SignIn,
            _ => return None,
        })
    }

    /// The album, playlist or artist id, for the sidebar's highlight.
    pub fn id(&self) -> &str {
        match self {
            Page::Album { id } => &id.0,
            Page::Playlist { id } => &id.0,
            Page::Artist { id } => &id.0,
            _ => "",
        }
    }

    /// The query of a search page.
    pub fn query(&self) -> Option<&str> {
        match self {
            Page::Search { query } => Some(query),
            _ => None,
        }
    }

    /// Same page with another parameter that replaces the current entry instead of
    /// adding one (switching Library or Explore tabs, a discography's kind or order).
    fn replaces(&self, other: &Page) -> bool {
        match (self, other) {
            (Page::Discography(a), Page::Discography(b)) => a.artist.id == b.artist.id,
            _ => matches!(
                (self, other),
                (Page::Library { .. }, Page::Library { .. })
                    | (Page::Explore { .. }, Page::Explore { .. })
            ),
        }
    }
}

/// The page that shows a place the controller crate names.
impl From<Place> for Page {
    fn from(place: Place) -> Page {
        match place {
            Place::Album(id) => Page::Album { id },
            Place::Playlist(id) => Page::Playlist { id },
            Place::Artist(id) => Page::Artist { id },
            Place::History => Page::History,
        }
    }
}

#[derive(Debug)]
pub struct History {
    back: Vec<Page>,
    current: Page,
    forward: Vec<Page>,
}

impl History {
    pub fn new(start: Page) -> History {
        History {
            back: Vec::new(),
            current: start,
            forward: Vec::new(),
        }
    }

    pub fn current(&self) -> &Page {
        &self.current
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Opens `page`. Returns false if it's already the current page.
    pub fn push(&mut self, page: Page) -> bool {
        if page == self.current {
            return false;
        }
        if !page.replaces(&self.current) {
            let previous = std::mem::replace(&mut self.current, page);
            self.back.push(previous);
            if self.back.len() > MAX_HISTORY {
                self.back.remove(0);
            }
        } else {
            self.current = page;
        }
        self.forward.clear();
        true
    }

    pub fn back(&mut self) -> bool {
        let Some(page) = self.back.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.current, page);
        self.forward.push(current);
        true
    }

    pub fn forward(&mut self) -> bool {
        let Some(page) = self.forward.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.current, page);
        self.back.push(current);
        true
    }

    /// Removes every occurrence of `target` from Back, Forward and the current page (leaving
    /// Back/Forward without adjacent duplicates). Returns `true` if the current page changed.
    pub fn drop_page(&mut self, target: &Page) -> bool {
        self.back.retain(|p| p != target);
        self.back.dedup();
        self.forward.retain(|p| p != target);
        self.forward.dedup();
        let moved = if &self.current == target {
            self.current = self.back.pop().unwrap_or(Page::Home);
            true
        } else {
            false
        };
        while self.back.last() == Some(&self.current) {
            self.back.pop();
        }
        while self.forward.last() == Some(&self.current) {
            self.forward.pop();
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str) -> Page {
        Page::Album {
            id: AlbumId(id.into()),
        }
    }

    #[test]
    fn back_and_forward_walk_the_history() {
        let mut h = History::new(Page::Home);
        assert!(h.push(album("a")));
        assert!(h.push(album("b")));
        assert!(h.back());
        assert_eq!(h.current(), &album("a"));
        assert!(h.forward());
        assert_eq!(h.current(), &album("b"));
        assert!(!h.forward());
        h.back();
        h.push(Page::Settings);
        assert!(!h.can_forward(), "a new page clears forward");
    }

    #[test]
    fn same_page_is_not_pushed_and_tabs_replace() {
        let mut h = History::new(Page::Home);
        assert!(!h.push(Page::Home));
        h.push(Page::Library {
            tab: LibraryTab::Liked,
        });
        h.push(Page::Library {
            tab: LibraryTab::Albums,
        });
        h.back();
        assert_eq!(h.current(), &Page::Home);
    }

    #[test]
    fn explore_tabs_replace_the_entry_and_a_mood_adds_one() {
        let mut h = History::new(Page::Home);
        h.push(Page::Explore {
            tab: ExploreTab::NewReleases,
        });
        h.push(Page::Explore {
            tab: ExploreTab::Moods,
        });
        h.push(Page::Mood {
            params: "p".into(),
            title: "Chill".into(),
        });
        h.back();
        assert_eq!(
            h.current(),
            &Page::Explore {
                tab: ExploreTab::Moods
            }
        );
        h.back();
        assert_eq!(h.current(), &Page::Home);
    }

    #[test]
    fn a_discographys_kinds_and_orders_replace_its_entry() {
        let disco = |tab: usize, params: &str| {
            Page::Discography(Box::new(Discography {
                artist: FromArtist {
                    id: ArtistId("UCa".into()),
                    name: "A".into(),
                    photo: None,
                },
                kinds: [None, None],
                tab,
                at: BrowseRef {
                    id: "MPADUCa".into(),
                    params: Some(params.into()),
                },
            }))
        };
        let artist = Page::Artist {
            id: ArtistId("UCa".into()),
        };
        let mut h = History::new(Page::Home);
        h.push(artist.clone());
        h.push(disco(0, "albums"));
        h.push(disco(1, "singles"));
        h.push(disco(1, "singles by date"));
        assert_eq!(h.current(), &disco(1, "singles by date"));
        h.back();
        assert_eq!(h.current(), &artist, "Back returns to the artist page");
    }

    #[test]
    fn explore_and_history_open_from_their_kind() {
        assert_eq!(
            Page::from_kind(PageKind::Explore),
            Some(Page::Explore {
                tab: ExploreTab::NewReleases
            })
        );
        assert_eq!(Page::from_kind(PageKind::History), Some(Page::History));
        assert_eq!(ExploreTab::from_index(2), ExploreTab::Moods);
        assert_eq!(ExploreTab::Charts.index(), 1);
    }

    #[test]
    fn back_and_forward_land_on_each_search_query() {
        let search = |q: &str| Page::Search { query: q.into() };
        let mut h = History::new(Page::Home);
        h.push(search("daft punk"));
        h.push(album("a"));
        h.push(search("moby"));
        h.back();
        assert_eq!(h.current().query(), None);
        h.back();
        assert_eq!(h.current().query(), Some("daft punk"));
        h.forward();
        h.forward();
        assert_eq!(h.current().query(), Some("moby"));
    }

    #[test]
    fn drop_page_removes_entries_from_history_and_leaves_current() {
        let mut h = History::new(Page::Home);
        h.push(Page::Stats);
        h.push(Page::Settings);
        assert!(!h.drop_page(&Page::Stats));
        assert!(h.back());
        assert_eq!(h.current(), &Page::Home, "Stats skipped in Back");
        assert!(h.forward());
        assert_eq!(h.current(), &Page::Settings);

        h.push(Page::Stats);
        assert!(h.drop_page(&Page::Stats));
        assert_eq!(h.current(), &Page::Settings, "leaves Stats when current");
        assert!(!h.can_forward());
    }
}
