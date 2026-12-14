//! `YtMusic`: the requests. Parsing lives in `convert`.
//!
//! Every method sends its request once and never retries. A 401/403, or a
//! signed-out response on a library call, becomes `ApiError::AuthExpired`.
//!
//! Signed out (`YtMusic::guest`), the client reads the catalogue as a visitor: search,
//! albums, artists, public playlists, Home, Explore, radio and lyrics. What belongs to an
//! account (the library, Liked songs, the history, ratings, playlist edits, the account
//! menu) is `ApiError::SignInRequired`, without a request.
//!
//! Identities: one cookie session can act as any Google account signed in to its cookie
//! jar, and as any of their brand (channel) accounts. The identity goes in two headers,
//! as yt-dlp sends them: `X-Goog-AuthUser` (the account's index in the jar) and
//! `X-Goog-PageId` (the brand account's page id). ytmusicapi puts the brand id in the
//! body instead (`context.user.onBehalfOfUser`), which ytmapi-rs 0.3.3's typed queries
//! can't carry: their context is fixed (and nests `user` under `client`). The headers are
//! default headers of the reqwest client handed to ytmapi-rs, so every request carries
//! them, typed and raw alike. The SAPISIDHASH is the same for every identity (checked
//! live: each identity's library reads differently). Switching builds a new client
//! around the same `BrowserToken`, with no request.

mod guest;
mod http;
mod page;
pub(crate) mod plays;
mod query;
#[cfg(test)]
mod tests;

use std::fmt;
use std::future::Future;
use std::ops::ControlFlow;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use featherplay_core::model::{AlbumId, ArtistId, LikeStatus, PlaylistId, Track, TrackId};
use ytmapi_rs::YtMusicBuilder;
use ytmapi_rs::auth::{AuthToken, BrowserToken};
use ytmapi_rs::common::{
    AlbumID, ApiOutcome, ArtistChannelID, FeedbackTokenAddToLibrary, LikeStatus as YtLike,
    LyricsID, PlaylistID, VideoID, YoutubeID,
};
use ytmapi_rs::query::playlist::{DuplicateHandlingMode, PrivacyStatus};
use ytmapi_rs::query::search::{
    AlbumsFilter, ArtistsFilter, FilteredSearch, PlaylistsFilter, SongsFilter, VideosFilter,
};
use ytmapi_rs::query::{
    AddPlaylistItemsQuery, CreatePlaylistQuery, DeletePlaylistQuery, EditPlaylistQuery,
    EditSongLibraryStatusQuery, GetAlbumQuery, GetArtistQuery, GetLibraryAlbumsQuery,
    GetLibraryArtistSubscriptionsQuery, GetLibraryPlaylistsQuery, GetLibrarySongsQuery,
    GetLyricsIDQuery, GetLyricsQuery, GetPlaylistTracksQuery, GetSearchSuggestionsQuery,
    GetWatchPlaylistQuery, PostQuery, Query, RatePlaylistQuery, RateSongQuery, SearchQuery,
    SubscribeArtistQuery, UnsubscribeArtistsQuery,
};

use self::guest::{GuestToken, plausible_version};
use self::http::{account_client, empty, guest_error, guest_reply, http_client, refused};
use self::query::{
    AccountMenuQuery, AccountSwitcherQuery, Browse, HomeQuery, MOBILE_BROWSE_URL, MoveInPlaylist,
    Post, mobile_browse,
};
use crate::convert::{self, PlaylistRest, map_error};
use crate::{
    AccountIdentity, AccountInfo, Album, AlbumSummary, ApiError, Artist, ArtistSummary, BrowseRef,
    Charts, HistoryDay, HomeFeed, HomeShelf, Identity, MoodPage, MoodSection, Playlist,
    PlaylistMove, PlaylistPart, PlaylistSummary, Releases, SearchFilter, SearchResults,
    SearchSuggestions, SongLyrics,
};

/// Upper bound on continuation pages for one list (about 100 rows per page).
const MAX_PAGES: usize = 50;
/// Upper bounds on a discography (`artist_releases`): its pages, the first included, and
/// its releases. One page held 92 (2026-11-26).
const RELEASE_PAGES: usize = 10;
const MAX_RELEASES: usize = 500;

/// The Google account index header (`authuser`).
const AUTH_USER: &str = "x-goog-authuser";
/// The brand account header (the delegated session's page id).
const PAGE_ID: &str = "x-goog-pageid";

/// A request's future, boxed in this crate (`raw_post`).
type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T, ApiError>> + Send + 'a>>;

/// A client for YouTube Music: signed in and acting as one identity, or signed out
/// (`guest`). Cheap to clone. Rebuilds its underlying HTTP client automatically when
/// `featherplay_proxy::route()` changes (DoH or custom proxy).
#[derive(Clone)]
pub struct YtMusic {
    session: Session,
    identity: Identity,
    /// `session_number`.
    number: u64,
    /// Without the session or the identity headers: the mobile lyrics request.
    public: Arc<Mutex<(u64, reqwest::Client)>>,
}

#[derive(Clone)]
enum Session {
    Account {
        /// Route-tracked HTTP client and ytmapi-rs handle for this identity.
        state: Arc<Mutex<AccountState>>,
        /// Resumed with a kept client version (`resume`): its own sign-in, done once.
        refresh: Option<Arc<Refresh>>,
    },
    /// No cookies, route-tracked.
    Guest(Arc<Mutex<(u64, ytmapi_rs::YtMusic<GuestToken>)>>),
}

struct AccountState {
    route: u64,
    refreshed: bool,
    http: reqwest::Client,
    inner: ytmapi_rs::YtMusic<BrowserToken>,
    token: BrowserToken,
}

/// A resumed session's sign-in, as `connect` does it: in the background (`refresh`), or
/// when a request is refused before that's done. Shared by one identity's clones; once it's
/// in, their requests go out with its version.
struct Refresh {
    cookies: String,
    token: tokio::sync::OnceCell<BrowserToken>,
}

impl Refresh {
    fn new(cookies: String) -> Arc<Refresh> {
        Arc::new(Refresh {
            cookies,
            token: tokio::sync::OnceCell::new(),
        })
    }
}

/// `YtMusic::session_number` for `token`: a hash of its `SAPISID` cookie, which the cookie
/// jar's sign-in keeps (a reconnect with the same cookies has the same number). Never 0.
/// Not kept anywhere: it only tells two clients of this run apart.
fn session_of(token: &BrowserToken) -> u64 {
    use std::hash::{Hash, Hasher};
    let sapisid = serde_json::to_value(token)
        .ok()
        .and_then(|v| v.get("sapisid")?.as_str().map(str::to_string))
        .unwrap_or_default();
    let mut h = std::hash::DefaultHasher::new();
    sapisid.hash(&mut h);
    h.finish().max(1)
}

impl fmt::Debug for YtMusic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("YtMusic { .. }")
    }
}

impl YtMusic {
    /// `cookies` is the browser's `cookie:` header for music.youtube.com. Acts as the
    /// identity last chosen in that browser.
    pub async fn from_cookie_header(cookies: &str) -> Result<YtMusic, ApiError> {
        YtMusic::connect(cookies, &Identity::default()).await
    }

    /// Signs in with `cookies` (one request, for the client version) and acts as
    /// `identity`.
    pub async fn connect(cookies: &str, identity: &Identity) -> Result<YtMusic, ApiError> {
        let token = page::sign_in(&http_client(identity)?, page::PAGE_URL, cookies.trim()).await?;
        YtMusic::with_token(token, identity.clone())
    }

    /// Signs in with `cookies` and the client version an earlier `connect` read
    /// (`client_version`), and acts as `identity`. Sends nothing: the request `connect`
    /// waits for is left out, so the first page's request can go at once. The cookies are
    /// checked as `connect` checks them (a `SAPISID`, else `AuthExpired`); an odd version is
    /// a `Parse` error, and the caller connects instead.
    pub fn resume(
        cookies: &str,
        identity: &Identity,
        client_version: &str,
    ) -> Result<YtMusic, ApiError> {
        if !plausible_version(client_version) {
            return Err(ApiError::Parse("the kept client version isn't one".into()));
        }
        let cookies = cookies.trim();
        let sapisid = page::sapisid(cookies).ok_or(ApiError::AuthExpired)?;
        let token = page::token(cookies, sapisid, client_version)?;
        YtMusic::resumed(token, cookies.to_string(), identity.clone())
    }

    /// The client version a signed-in client sends (to keep for `resume`): a resumed one's
    /// fresh version once `refresh` has it. `None` for a visitor's, which is worked out
    /// from the date.
    pub fn client_version(&self) -> Option<String> {
        self.account_snapshot()
            .ok()
            .map(|(_, _, token)| token.client_version().into_owned())
    }

    /// A resumed session (`resume`) signs in as `connect` does, once (one request for the
    /// page), and its requests use the fresh version from then on. Returns that version;
    /// `None` without a request when the client wasn't resumed. A failure is `connect`'s
    /// (`AuthExpired` for refused cookies, `Network` otherwise), and a later call tries
    /// again. Boxed (`raw_post`).
    #[inline(never)]
    pub fn refresh(&self) -> Boxed<'_, Option<String>> {
        Box::pin(async move {
            let Session::Account {
                refresh: Some(refresh),
                ..
            } = &self.session
            else {
                return Ok(None);
            };
            let (_, http, _) = self.account_snapshot()?;
            let fresh = refresh
                .token
                .get_or_try_init(|| page::sign_in(&http, page::PAGE_URL, &refresh.cookies))
                .await?;
            Ok(Some(fresh.client_version().into_owned()))
        })
    }

    /// Signed out: the catalogue as a visitor, without cookies. Sends nothing. With no HTTP
    /// client to be had, every request fails as a network error, as with no network (logged).
    pub fn guest() -> Result<YtMusic, ApiError> {
        let route = featherplay_proxy::route();
        // Both of a visitor's clients are the default identity's: one client, one pool.
        let http = http_client(&Identity::default()).unwrap_or_else(|e| {
            log::warn!("{e}; offline");
            featherplay_proxy::offline()
        });
        let client = ytmapi_rs::Client::new_from_reqwest_client(http.clone());
        let inner = YtMusicBuilder::new_with_client(client)
            .with_auth_token(GuestToken)
            .build()
            .map_err(map_error)?;
        Ok(YtMusic {
            session: Session::Guest(Arc::new(Mutex::new((route, inner)))),
            identity: Identity::default(),
            number: 0,
            public: Arc::new(Mutex::new((route, http))),
        })
    }

    /// Whether this client has an account (`connect`), rather than being a visitor
    /// (`guest`).
    pub fn signed_in(&self) -> bool {
        matches!(self.session, Session::Account { .. })
    }

    /// The same session acting as `identity`. Sends nothing. A resumed session not
    /// refreshed yet stays resumed (with a `refresh` of its own: this identity's).
    pub fn as_identity(&self, identity: &Identity) -> Result<YtMusic, ApiError> {
        let Session::Account { state, refresh } = &self.session else {
            return Err(ApiError::SignInRequired);
        };
        let (token, refresh) = match refresh {
            Some(r) => match r.token.get() {
                Some(fresh) => (fresh.clone(), None),
                None => {
                    let base = state
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .token
                        .clone();
                    (base, Some(Refresh::new(r.cookies.clone())))
                }
            },
            None => (
                state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .token
                    .clone(),
                None,
            ),
        };
        YtMusic::account_session(token, refresh, identity.clone(), self.number)
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Which sign-in this client belongs to: the same for every client of one cookie
    /// session (its identities, a reconnect), another for another sign-in; 0 for a visitor.
    /// Two sign-ins' own identities (`Identity::default`) can be two Google accounts.
    pub fn session_number(&self) -> u64 {
        self.number
    }

    fn with_token(token: BrowserToken, identity: Identity) -> Result<YtMusic, ApiError> {
        let number = session_of(&token);
        YtMusic::account_session(token, None, identity, number)
    }

    fn resumed(
        token: BrowserToken,
        cookies: String,
        identity: Identity,
    ) -> Result<YtMusic, ApiError> {
        let number = session_of(&token);
        YtMusic::account_session(token, Some(Refresh::new(cookies)), identity, number)
    }

    fn account_session(
        token: BrowserToken,
        refresh: Option<Arc<Refresh>>,
        identity: Identity,
        number: u64,
    ) -> Result<YtMusic, ApiError> {
        let route = featherplay_proxy::route();
        let http = http_client(&identity)?;
        // The default identity's client sends no identity headers, so it's the public one
        // too, as a visitor's: one pool, and the lyrics request may go on an open connection.
        let public = if identity.is_default() {
            http.clone()
        } else {
            http_client(&Identity::default())?
        };
        let inner = account_client(&token, http.clone())?;
        Ok(YtMusic {
            session: Session::Account {
                state: Arc::new(Mutex::new(AccountState {
                    route,
                    refreshed: false,
                    http,
                    inner,
                    token,
                })),
                refresh,
            },
            identity,
            number,
            public: Arc::new(Mutex::new((route, public))),
        })
    }

    /// The public HTTP client for the current route.
    fn public_http(&self) -> reqwest::Client {
        let mut guard = self.public.lock().unwrap_or_else(PoisonError::into_inner);
        let route = featherplay_proxy::route();
        if guard.0 != route {
            match http_client(&Identity::default()) {
                Ok(client) => guard.1 = client,
                Err(e) => log::warn!("ytm: public client wasn't rebuilt: {e}"),
            }
            guard.0 = route;
        }
        guard.1.clone()
    }

    /// The guest ytmapi-rs client for the current route.
    fn guest_client(
        guest: &Mutex<(u64, ytmapi_rs::YtMusic<GuestToken>)>,
    ) -> ytmapi_rs::YtMusic<GuestToken> {
        let mut guard = guest.lock().unwrap_or_else(PoisonError::into_inner);
        let route = featherplay_proxy::route();
        if guard.0 != route {
            match http_client(&Identity::default()).and_then(|http| {
                let client = ytmapi_rs::Client::new_from_reqwest_client(http);
                YtMusicBuilder::new_with_client(client)
                    .with_auth_token(GuestToken)
                    .build()
                    .map_err(map_error)
            }) {
                Ok(inner) => guard.1 = inner,
                Err(e) => log::warn!("ytm: guest client wasn't rebuilt: {e}"),
            }
            guard.0 = route;
        }
        guard.1.clone()
    }

    /// Uses the filtered search: ytmapi-rs 0.3.3 can't parse the current
    /// unfiltered search layout.
    pub async fn search(&self, q: &str, f: SearchFilter) -> Result<SearchResults, ApiError> {
        let mut out = SearchResults::default();
        match f {
            SearchFilter::Songs => {
                let query: SearchQuery<FilteredSearch<SongsFilter>> = q.into();
                out.songs = convert::search_songs(&self.raw(&query).await?)?;
            }
            SearchFilter::Videos => {
                let query: SearchQuery<FilteredSearch<VideosFilter>> = q.into();
                out.songs = convert::search_videos(&self.raw(&query).await?)?;
            }
            SearchFilter::Albums => {
                let query: SearchQuery<FilteredSearch<AlbumsFilter>> = q.into();
                out.albums = convert::search_albums(&self.raw(&query).await?)?;
            }
            SearchFilter::Artists => {
                let query: SearchQuery<FilteredSearch<ArtistsFilter>> = q.into();
                out.artists = convert::search_artists(&self.raw(&query).await?)?;
            }
            SearchFilter::Playlists => {
                let query: SearchQuery<FilteredSearch<PlaylistsFilter>> = q.into();
                out.playlists = convert::search_playlists(&self.raw(&query).await?)?;
            }
        }
        Ok(out)
    }

    /// The filtered search's raw JSON, as `search` gets it. For recording fixtures: scrub
    /// it before it's stored anywhere. One request, read-only.
    pub async fn search_raw(&self, q: &str, f: SearchFilter) -> Result<String, ApiError> {
        match f {
            SearchFilter::Songs => {
                let query: SearchQuery<FilteredSearch<SongsFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Videos => {
                let query: SearchQuery<FilteredSearch<VideosFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Albums => {
                let query: SearchQuery<FilteredSearch<AlbumsFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Artists => {
                let query: SearchQuery<FilteredSearch<ArtistsFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Playlists => {
                let query: SearchQuery<FilteredSearch<PlaylistsFilter>> = q.into();
                self.raw(&query).await
            }
        }
    }

    /// What YouTube Music suggests while `q` is typed: completions, then a few direct
    /// results. One request, read-only.
    pub async fn search_suggestions(&self, q: &str) -> Result<SearchSuggestions, ApiError> {
        convert::search_suggestions(&self.search_suggestions_raw(q).await?)
    }

    /// What YouTube Music suggests while `q` is typed (`music/get_search_suggestions`), raw:
    /// query completions, then a few direct results. ytmapi-rs 0.3.3 has the query but
    /// parses only the completions. One request, read-only; for recording fixtures, scrub
    /// it first (a signed-in reply lists the account's past searches).
    pub async fn search_suggestions_raw(&self, q: &str) -> Result<String, ApiError> {
        self.raw(&GetSearchSuggestionsQuery::new(q)).await
    }

    /// The first page, then its continuations one after another, at most `MAX_PAGES`, each
    /// read as it comes (`PlaylistPaging`). Our own paging: ytmapi-rs's stream finds the next
    /// token by parsing the page with its typed parser, so a page it can't read silently ends
    /// the list there. A mix's pages never run out of tokens; `PlaylistPaging` tells where
    /// its list ends. A signed-out first page is `AuthExpired` and nothing more is fetched.
    pub async fn liked_songs(&self) -> Result<Vec<Track>, ApiError> {
        self.account()?;
        let query = GetPlaylistTracksQuery::new(PlaylistID::from_raw("VLLM"));
        let base = Post::of(&query);
        let mut paging = convert::PlaylistPaging::default();
        let mut page = paging.read_as(&self.raw_post(base.clone()).await?, true)?;
        let mut tracks = std::mem::take(&mut page.tracks);
        while let Some(t) = page.token.take()
            && paging.pages() < MAX_PAGES
        {
            page = paging.read(&self.raw_post(base.next(t)).await?)?;
            tracks.append(&mut page.tracks);
        }
        Ok(tracks)
    }

    /// Parsed from raw JSON with our own paging: ytmapi-rs 0.3.3 fails on
    /// library playlists whose subtitle has no track count.
    pub async fn library_playlists(&self) -> Result<Vec<PlaylistSummary>, ApiError> {
        self.library_pages(
            Post::of(&GetLibraryPlaylistsQuery),
            convert::library_playlists_page,
        )
        .await
    }

    /// Parsed from raw JSON with our own paging: ytmapi-rs 0.3.3 fails on an
    /// empty album library.
    pub async fn library_albums(&self) -> Result<Vec<AlbumSummary>, ApiError> {
        self.library_pages(
            Post::of(&GetLibraryAlbumsQuery::default()),
            convert::library_albums_page,
        )
        .await
    }

    /// The artists the account subscribes to (the library's Artists as YouTube Music shows
    /// it), paged from raw JSON (`library_pages`, by the shelf's tokens) and read a row at a
    /// time.
    pub async fn library_subscriptions(&self) -> Result<Vec<ArtistSummary>, ApiError> {
        self.library_pages(
            Post::of(&GetLibraryArtistSubscriptionsQuery::default()),
            convert::library_subscriptions_page,
        )
        .await
    }

    /// The songs saved to the account's library (its Songs list), paged and read from raw
    /// JSON as `library_subscriptions`, each row as a playlist's.
    pub async fn library_songs(&self) -> Result<Vec<Track>, ApiError> {
        self.library_pages(
            Post::of(&GetLibrarySongsQuery::default()),
            convert::library_songs_page,
        )
        .await
    }

    /// Accepts the id with or without the `VL` browse prefix. Liked songs
    /// (`LM`) is the account's own, so a signed-out page is `AuthExpired`,
    /// as in `liked_songs`, and a guest's is `SignInRequired`.
    pub async fn playlist(&self, id: &PlaylistId) -> Result<Playlist, ApiError> {
        let mut whole: Option<Playlist> = None;
        let pages = self
            .playlist_by_page(id, |part| {
                match (part, &mut whole) {
                    (PlaylistPart::First(p), _) => whole = Some(p),
                    (PlaylistPart::More { tracks, entries }, Some(p)) => {
                        p.tracks.extend(tracks);
                        p.entries.extend(entries);
                    }
                    (PlaylistPart::More { .. }, None) => {}
                }
                ControlFlow::Continue(())
            })
            .await?;
        let mut playlist = whole.ok_or_else(empty)?;
        playlist.pages = pages;
        Ok(playlist)
    }

    /// `playlist` a page at a time: each is handed to `each` as soon as it's read, before
    /// the next is asked for, so a long list (a mix of 500 songs is 19 pages, ~10 s) shows
    /// its first songs after one request. Pages are fetched one after another, at most
    /// `MAX_PAGES`, to the end of the list (`PlaylistPaging`), or until `each` breaks.
    /// Returns how many pages were read. A page that fails after the first ends it with
    /// that error; the pages handed on stay handed on.
    pub async fn playlist_by_page(
        &self,
        id: &PlaylistId,
        mut each: impl FnMut(PlaylistPart) -> ControlFlow<()> + Send,
    ) -> Result<usize, ApiError> {
        let (first, rest) = self.playlist_first(id).await?;
        let query = playlist_query(id);
        let base = Post::of(&query);
        let base = &base;
        let fetch = move |token: String| self.raw_post(base.next(token));
        follow_playlist(first, rest, fetch, &mut each).await
    }

    /// A playlist's first page, one request: its header and songs, and where the list goes
    /// on (`playlist_rest`), if it does. Liked songs as in `playlist`.
    pub async fn playlist_first(
        &self,
        id: &PlaylistId,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        let signed_in = convert::bare_playlist_id(&id.0) == "LM";
        if signed_in {
            self.account()?;
        }
        let raw = self.raw(&playlist_query(id)).await?;
        match convert::first_page(&raw, id, signed_in) {
            // A podcast's list (a pasted `playlist?list=PL…`) has no header there: its show
            // page has, one more request.
            Err(e) => match convert::podcast_show(&raw, &id.0) {
                Some(show) => {
                    let show = PlaylistId(show);
                    convert::first_page(&self.raw(&playlist_query(&show)).await?, &show, false)
                }
                None => Err(e),
            },
            ok => ok,
        }
    }

    /// The rest of a playlist from where `playlist_first` stopped, a page at a time as
    /// `playlist_by_page` reads them. Returns how many pages were read, the first included.
    pub async fn playlist_rest(
        &self,
        rest: PlaylistRest,
        mut each: impl FnMut(PlaylistPart) -> ControlFlow<()> + Send,
    ) -> Result<usize, ApiError> {
        let query = playlist_query(rest.id());
        let base = Post::of(&query);
        let base = &base;
        let fetch = move |token: String| self.raw_post(base.next(token));
        follow_rest(rest, fetch, &mut each).await
    }

    pub async fn album(&self, id: &AlbumId) -> Result<Album, ApiError> {
        let query = GetAlbumQuery::new(AlbumID::from_raw(id.0.as_str()));
        convert::album(&self.raw(&query).await?, id)
    }

    pub async fn artist(&self, id: &ArtistId) -> Result<Artist, ApiError> {
        let query = GetArtistQuery::new(ArtistChannelID::from_raw(id.0.as_str()));
        convert::artist(&self.raw(&query).await?)
    }

    /// An artist's discography from `Artist::albums_all` or `singles_all`, or one of its
    /// chips or sort orders (`Releases::chips`, `sorts`): every release, read as the
    /// first page and its grid continuations one after another, at most `RELEASE_PAGES`
    /// and `MAX_RELEASES`. Read-only; signed in or not.
    pub async fn artist_releases(&self, at: &BrowseRef) -> Result<Releases, ApiError> {
        let query = Browse {
            id: &at.id,
            params: at.params.as_deref(),
            country: None,
        };
        let base = Post::of(&query);
        let base = &base;
        follow_releases(self.raw_post(base.clone()).await?, |token| {
            self.raw_post(base.next(token))
        })
        .await
    }

    /// The first batch of the watch playlist ("radio") for `seed`.
    pub async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>, ApiError> {
        let query = GetWatchPlaylistQuery::new_from_video_id(VideoID::from_raw(seed.0.as_str()));
        convert::radio(&self.raw(&query).await?)
    }

    /// One track by its id, for a pasted link: the same watch-playlist request as `radio`,
    /// once, keeping only the seed. `None` when the id doesn't play. Read-only.
    pub async fn track(&self, id: &TrackId) -> Result<Option<Track>, ApiError> {
        let query = GetWatchPlaylistQuery::new_from_video_id(VideoID::from_raw(id.0.as_str()));
        convert::seed_track(&self.raw(&query).await?, id)
    }

    /// The track's own lyrics from its Lyrics tab: the watch-next request for the tab's
    /// browse id, then the tab's page as the mobile app gets it (`mobile_browse`), for timed
    /// lines. Most songs have none; then, or if that request fails, the page as the web
    /// gets it, for the plain text with its verse breaks (the mobile page's untimed lines
    /// have none). One request when the track has no lyrics, three at most. Read-only.
    pub async fn lyrics(&self, id: &TrackId) -> Result<Option<SongLyrics>, ApiError> {
        let Some(browse_id) = self.lyrics_browse_id(id).await? else {
            return Ok(None);
        };
        let public = self.public_http();
        let timed = mobile_browse(&public, MOBILE_BROWSE_URL, &browse_id)
            .await
            .and_then(|raw| convert::timed_lyrics(&raw));
        if let Ok(Some(timed)) = timed {
            return Ok(Some(SongLyrics::Timed(timed)));
        }
        let page = GetLyricsQuery::new(LyricsID::from_raw(browse_id));
        Ok(convert::lyrics(&self.raw(&page).await?)?.map(SongLyrics::Plain))
    }

    /// The Lyrics tab's page as the mobile app gets it, raw (`mobile_browse`), after the
    /// watch-next request for its browse id. `None` when the track has no lyrics. For
    /// recording the fixture. Read-only.
    pub async fn timed_lyrics_raw(&self, id: &TrackId) -> Result<Option<String>, ApiError> {
        let Some(browse_id) = self.lyrics_browse_id(id).await? else {
            return Ok(None);
        };
        let public = self.public_http();
        mobile_browse(&public, MOBILE_BROWSE_URL, &browse_id)
            .await
            .map(Some)
    }

    /// The browse id of the track's Lyrics tab, from the watch-next request; `None` when the
    /// track has no lyrics.
    async fn lyrics_browse_id(&self, id: &TrackId) -> Result<Option<String>, ApiError> {
        let next = GetLyricsIDQuery::new(VideoID::from_raw(id.0.as_str()));
        convert::lyrics_browse_id(&self.raw(&next).await?)
    }

    pub async fn rate(&self, id: &TrackId, s: LikeStatus) -> Result<(), ApiError> {
        let rating = match s {
            LikeStatus::Like => YtLike::Liked,
            LikeStatus::Dislike => YtLike::Disliked,
            LikeStatus::Indifferent => YtLike::Indifferent,
        };
        let query = RateSongQuery::new(VideoID::from_raw(id.0.as_str()), rating);
        self.account()?.0.query(query).await.map_err(map_error)
    }

    /// Fails if a track is already in the playlist (the API's default).
    pub async fn add_to_playlist(&self, p: &PlaylistId, ids: &[TrackId]) -> Result<(), ApiError> {
        if ids.is_empty() {
            return Ok(());
        }
        let query = AddPlaylistItemsQuery::new_from_videos(
            PlaylistID::from_raw(convert::bare_playlist_id(&p.0)),
            ids.iter().map(|t| VideoID::from_raw(t.0.as_str())),
            DuplicateHandlingMode::default(),
        );
        self.account()?
            .0
            .query(query)
            .await
            .map(|_| ())
            .map_err(map_error)
    }

    /// Creates a private playlist called `title` with `tracks` in it, in their order (none
    /// makes an empty one), and returns its id. One write, with the songs in it: the
    /// service's create request takes them.
    pub async fn create_playlist(
        &self,
        title: &str,
        tracks: &[TrackId],
    ) -> Result<PlaylistId, ApiError> {
        let query = CreatePlaylistQuery::new(title, None, PrivacyStatus::Private);
        let client = self.account()?.0;
        let id = if tracks.is_empty() {
            client.query(query).await
        } else {
            let videos = tracks.iter().map(|t| VideoID::from_raw(t.0.as_str()));
            client.query(query.with_video_ids(videos)).await
        }
        .map_err(map_error)?;
        Ok(PlaylistId(id.get_raw().to_string()))
    }

    /// Moves songs within one of the account's own playlists (`Playlist::editable`): each
    /// of `moves` in turn, all in one write. Nothing is sent for none. The service says
    /// whether it took them; a refusal is a `Parse` error.
    pub async fn move_in_playlist(
        &self,
        p: &PlaylistId,
        moves: &[PlaylistMove],
    ) -> Result<(), ApiError> {
        if moves.is_empty() {
            return Ok(());
        }
        let query = MoveInPlaylist {
            playlist: convert::bare_playlist_id(&p.0),
            moves,
        };
        // Sent once, as the other writes are: no refresh-and-again (`raw_account`).
        let raw = self
            .account()?
            .0
            .raw_json_query::<Post>(&Post::of(&query))
            .await
            .map_err(map_error)?;
        convert::edit_outcome(&raw, "move")
    }

    /// Renames one of the account's own playlists. One write.
    pub async fn rename_playlist(&self, p: &PlaylistId, title: &str) -> Result<(), ApiError> {
        let query = EditPlaylistQuery::new_title(
            PlaylistID::from_raw(convert::bare_playlist_id(&p.0)),
            title,
        );
        match self.account()?.0.query(query).await.map_err(map_error)? {
            ApiOutcome::Success => Ok(()),
            ApiOutcome::Failure => Err(ApiError::Parse("the rename was refused".into())),
        }
    }

    /// Deletes one of the account's own playlists. One write; it can't be undone.
    pub async fn delete_playlist(&self, p: &PlaylistId) -> Result<(), ApiError> {
        let query = DeletePlaylistQuery::new(PlaylistID::from_raw(convert::bare_playlist_id(&p.0)));
        self.account()?.0.query(query).await.map_err(map_error)
    }

    /// Removes someone else's playlist from the library (YouTube Music's "Remove playlist
    /// from library": the playlist's rating back to indifferent). One write.
    pub async fn remove_playlist_from_library(&self, p: &PlaylistId) -> Result<(), ApiError> {
        let query = RatePlaylistQuery::new(
            PlaylistID::from_raw(convert::bare_playlist_id(&p.0)),
            YtLike::Indifferent,
        );
        self.account()?.0.query(query).await.map_err(map_error)
    }

    /// Saves someone else's playlist, or an album by its audio playlist (`Album::playlist`), to
    /// the library: the list's rating to like, as the page's save toggle sends it. One write;
    /// `remove_playlist_from_library` undoes it.
    pub async fn save_playlist_to_library(&self, p: &PlaylistId) -> Result<(), ApiError> {
        let query = RatePlaylistQuery::new(
            PlaylistID::from_raw(convert::bare_playlist_id(&p.0)),
            YtLike::Liked,
        );
        self.account()?.0.query(query).await.map_err(map_error)
    }

    /// Saves a song to the library, or removes it, with the token its row gave for that
    /// (`LibraryToggle::token`). One write; the service says whether it took it, and a
    /// refusal is a `Parse` error. (ytmapi-rs notes it may not work for brand accounts.)
    pub async fn song_library(&self, token: &str) -> Result<(), ApiError> {
        // The request is the same for either: the token itself says save or remove.
        let query = EditSongLibraryStatusQuery::new_from_add_to_library_feedback_tokens([
            FeedbackTokenAddToLibrary::from_raw(token),
        ]);
        let outcomes = self.account()?.0.query(query).await.map_err(map_error)?;
        match outcomes.as_slice() {
            [ApiOutcome::Success] => Ok(()),
            _ => Err(ApiError::Parse("the library change was refused".into())),
        }
    }

    /// Subscribes to the artist's `channel` (`Artist::subscribe_to`), or unsubscribes. One
    /// write; the service's answer has to say it took it.
    pub async fn subscribe(&self, channel: &ArtistId, on: bool) -> Result<(), ApiError> {
        let id = ArtistChannelID::from_raw(channel.0.as_str());
        let client = self.account()?.0;
        if on {
            client.query(SubscribeArtistQuery::new(id)).await
        } else {
            client.query(UnsubscribeArtistsQuery::new([id])).await
        }
        .map_err(map_error)
    }

    /// The first batch of a playlist's radio: songs like the playlist's.
    pub async fn playlist_radio(&self, p: &PlaylistId) -> Result<Vec<Track>, ApiError> {
        let query = GetWatchPlaylistQuery::new_from_playlist_id(PlaylistID::from_raw(
            convert::playlist_radio_id(&p.0),
        ));
        convert::radio(&self.raw(&query).await?)
    }

    /// The Home feed: the first page and at most one continuation page, and the token of
    /// the page after them (`home_more`). Parsed from raw JSON: ytmapi-rs 0.3.3 has no Home
    /// query. A continuation that fails (network or shape) leaves the first page's shelves.
    pub async fn home(&self) -> Result<HomeFeed, ApiError> {
        // Each page is parsed once, the first before the next is asked for.
        let first = convert::feed_page(&self.raw(&HomeQuery).await?);
        if self.signed_in() && first.logged_in == Some(false) {
            return Err(ApiError::AuthExpired);
        }
        let mut feed = HomeFeed {
            shelves: first.items?,
            more: first.token,
        };
        if let Some(token) = feed.more.clone()
            && let Ok(page) = self.raw_post(Post::of(&HomeQuery).next(token)).await
        {
            feed.more_from(convert::feed_page(&page));
        }
        Ok(feed)
    }

    /// The next page of the Home feed, from `HomeFeed::more`: one request. Home asks for it
    /// as the user scrolls near the end.
    pub async fn home_more(&self, token: &str) -> Result<HomeFeed, ApiError> {
        let query = Post::of(&HomeQuery).next(token.to_string());
        convert::home_more(&self.raw_post(query).await?)
    }

    /// Explore's new releases: albums and singles, then music videos. One request.
    pub async fn new_releases(&self) -> Result<Vec<HomeShelf>, ApiError> {
        convert::new_releases(&self.browse_raw("FEmusic_new_releases", None, None).await?)
    }

    /// Explore's charts for `country` (a code from `Charts::countries`), or for the
    /// account's country. One request.
    pub async fn charts(&self, country: Option<&str>) -> Result<Charts, ApiError> {
        convert::charts(&self.browse_raw("FEmusic_charts", None, country).await?)
    }

    /// Explore's moods and genres. One request.
    pub async fn moods(&self) -> Result<Vec<MoodSection>, ApiError> {
        convert::moods(
            &self
                .browse_raw("FEmusic_moods_and_genres", None, None)
                .await?,
        )
    }

    /// A mood or genre's curated playlists, from its `Mood::params`. One request.
    pub async fn mood_playlists(&self, params: &str) -> Result<MoodPage, ApiError> {
        let raw = self
            .browse_raw("FEmusic_moods_and_genres_category", Some(params), None)
            .await?;
        convert::mood_playlists(&raw)
    }

    /// The listening history, newest day first: the first page (about 200 plays across
    /// devices). One request; signed out, `AuthExpired`; a guest's, `SignInRequired`.
    pub async fn history(&self) -> Result<Vec<HistoryDay>, ApiError> {
        self.account()?;
        convert::history(&self.browse_raw("FEmusic_history", None, None).await?)
    }

    /// The signed-in account's name, handle and photo, from the account menu.
    /// ytmapi-rs 0.3.3 has no account query; this is the request ytmusicapi's
    /// `get_account_info` sends. Read-only.
    pub async fn account_info(&self) -> Result<AccountInfo, ApiError> {
        convert::account_info(&self.account_menu_raw().await?)
    }

    /// Every identity the account switcher lists (the Google accounts signed in to the
    /// cookie jar and their brand accounts), with the one this client acts as marked
    /// `active`. The request YouTube Music's own "Switch account" sends. Read-only. Boxed
    /// (`raw_post`).
    #[inline(never)]
    pub fn accounts(&self) -> Boxed<'_, Vec<AccountIdentity>> {
        Box::pin(async move {
            convert::accounts(
                &self.raw_account(&AccountSwitcherQuery).await?,
                &self.identity,
            )
        })
    }

    /// The account menu's raw JSON, for recording the fixture. It holds the
    /// account's personal data: scrub it before it's stored anywhere.
    pub async fn account_menu_raw(&self) -> Result<String, ApiError> {
        self.account_post(&Post::of(&AccountMenuQuery)).await
    }

    /// One `browse` page as raw JSON: `id` (`FEmusic_charts`, …), with the page's `params`
    /// (a mood's playlists) and the charts' `country`, when given. For recording fixtures:
    /// the history is personal data, so scrub it before it's stored anywhere.
    pub async fn browse_raw(
        &self,
        id: &str,
        params: Option<&str>,
        country: Option<&str>,
    ) -> Result<String, ApiError> {
        self.raw(&Browse {
            id,
            params,
            country,
        })
        .await
    }

    /// A catalogue request, signed in or not: `query` as a `Post`, sent by `raw_post`.
    /// The bounds keep account-only queries out.
    fn raw<'a, Q>(
        &'a self,
        query: &'a Q,
    ) -> impl Future<Output = Result<String, ApiError>> + Send + 'a
    where
        Q: Query<BrowserToken> + Query<GuestToken> + PostQuery,
    {
        self.raw_post(Post::of(query))
    }

    /// A catalogue request, signed in or not. A guest is never told its session ended: a
    /// 401/403 to a visitor asks for an account.
    ///
    /// Boxed here, as `account_post`, `refresh` and `accounts` are: a future is compiled
    /// in each crate that polls it, and the app and the controller crate both reach these.
    #[inline(never)]
    fn raw_post<'a>(&'a self, query: Post<'a>) -> Boxed<'a, String> {
        Box::pin(async move {
            match &self.session {
                Session::Account { .. } => self.account_post(&query).await,
                Session::Guest(guest) => Self::guest_client(guest)
                    .raw_json_query::<Post>(&query)
                    .await
                    .map_err(|e| guest_error(map_error(e)))
                    .and_then(guest_reply),
            }
        })
    }

    /// A request about the account: `SignInRequired` for a guest, sending nothing. A
    /// resumed session's refused request (any error but 401/403: maybe an old client
    /// version) refreshes, once per session, and goes once more if it went with another
    /// version than the fresh one.
    async fn raw_account<Q: Query<BrowserToken>>(&self, query: &Q) -> Result<String, ApiError> {
        let (client, _, token) = self.account_snapshot()?;
        let raw = client.raw_json_query::<Q>(query).await.map_err(map_error)?;
        if !self.is_resumed() || !refused(&raw) {
            return Ok(raw);
        }
        // The version this request went with: a refresh may have landed meanwhile.
        let sent = token.client_version().into_owned();
        match self.refresh().await {
            Ok(Some(fresh)) if fresh != sent => {
                log::info!("the kept client version was refused; trying with the fresh one");
                self.account_snapshot()?
                    .0
                    .raw_json_query::<Q>(query)
                    .await
                    .map_err(map_error)
            }
            _ => Ok(raw),
        }
    }

    /// `raw_account` for a `Post`, which most account requests are. Boxed (`raw_post`).
    #[inline(never)]
    fn account_post<'a>(&'a self, query: &'a Post<'_>) -> Boxed<'a, String> {
        Box::pin(self.raw_account(query))
    }

    /// A resumed session (`resume`), refreshed or not.
    fn is_resumed(&self) -> bool {
        matches!(
            &self.session,
            Session::Account {
                refresh: Some(_),
                ..
            }
        )
    }

    /// The signed-in client and its token (a resumed session's fresh ones once they're in),
    /// rebuilt whenever the network route changes; or `SignInRequired`.
    fn account(&self) -> Result<(ytmapi_rs::YtMusic<BrowserToken>, BrowserToken), ApiError> {
        let (inner, _, token) = self.account_snapshot()?;
        Ok((inner, token))
    }

    /// The signed-in client, its HTTP client, and its token (a resumed session's fresh ones
    /// once they're in), rebuilt whenever the network route changes; or `SignInRequired`.
    fn account_snapshot(
        &self,
    ) -> Result<
        (
            ytmapi_rs::YtMusic<BrowserToken>,
            reqwest::Client,
            BrowserToken,
        ),
        ApiError,
    > {
        let Session::Account { state, refresh } = &self.session else {
            return Err(ApiError::SignInRequired);
        };
        let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
        let route = featherplay_proxy::route();
        let fresh_token = refresh.as_ref().and_then(|r| r.token.get());
        let needs_route = guard.route != route;
        let needs_token = fresh_token.is_some() && !guard.refreshed;
        if needs_route || needs_token {
            if needs_route {
                match http_client(&self.identity) {
                    Ok(http) => guard.http = http,
                    Err(e) => log::warn!("ytm: account client wasn't rebuilt: {e}"),
                }
                guard.route = route;
            }
            if let Some(fresh) = fresh_token {
                guard.token = fresh.clone();
                guard.refreshed = true;
            }
            match account_client(&guard.token, guard.http.clone()) {
                Ok(inner) => guard.inner = inner,
                Err(e) => log::warn!("ytm: account handle wasn't rebuilt: {e}"),
            }
        }
        Ok((guard.inner.clone(), guard.http.clone(), guard.token.clone()))
    }

    /// A library list (a grid, or the artists' shelf): the first page, then its continuations
    /// one after another, at most `MAX_PAGES`, each read by `read` (its raw JSON and its
    /// index) as it comes. Our own paging: ytmapi-rs's stream finds the next token with its
    /// typed parser, so a row it can't read silently ended the list there. A signed-out first
    /// page is `AuthExpired` and nothing more is fetched; a page that doesn't read ends it
    /// with its error.
    async fn library_pages<T>(
        &self,
        base: Post<'_>,
        read: fn(&str, usize) -> convert::Page<Vec<T>>,
    ) -> Result<Vec<T>, ApiError> {
        let first = read(&self.account_post(&base).await?, 0);
        if first.logged_in == Some(false) {
            return Err(ApiError::AuthExpired);
        }
        let mut items = first.items?;
        let mut token = first.token;
        let mut pages = 1;
        while let Some(t) = token.take()
            && pages < MAX_PAGES
        {
            let page = read(&self.account_post(&base.next(t)).await?, pages);
            pages += 1;
            items.extend(page.items?);
            token = page.token;
        }
        Ok(items)
    }
}

/// The request for a playlist's first page; its continuations are asked with the same.
fn playlist_query(id: &PlaylistId) -> GetPlaylistTracksQuery<'static> {
    GetPlaylistTracksQuery::new(PlaylistID::from_raw(convert::browse_playlist_id(&id.0)))
}

/// A discography from its `first` page, then each next page `fetch` gets by its token,
/// to the end of the grid, `RELEASE_PAGES`, `MAX_RELEASES`, or a page that adds nothing new.
async fn follow_releases<F, Fut>(first: String, mut fetch: F) -> Result<Releases, ApiError>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<String, ApiError>>,
{
    let (mut releases, mut token) = convert::releases_page(&first)?;
    let mut pages = 1;
    while let Some(t) = token.take()
        && pages < RELEASE_PAGES
        && releases.items.len() < MAX_RELEASES
    {
        let (page, next) = convert::releases_page(&fetch(t).await?)?;
        pages += 1;
        let before = releases.items.len();
        for r in page.items {
            if !releases.items.iter().any(|o| o.album.id == r.album.id) {
                releases.items.push(r);
            }
        }
        if releases.items.len() > before {
            token = next;
        }
    }
    releases.items.truncate(MAX_RELEASES);
    Ok(releases)
}

/// Follows a playlist from its `first` page and where the list goes on after it (`rest`):
/// hands `first` to `each`, then the pages after as `follow_rest` does. Returns how many
/// pages were read.
async fn follow_playlist<F, Fut>(
    first: Playlist,
    rest: Option<PlaylistRest>,
    fetch: F,
    each: &mut impl FnMut(PlaylistPart) -> ControlFlow<()>,
) -> Result<usize, ApiError>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<String, ApiError>>,
{
    if each(PlaylistPart::First(first)).is_break() {
        return Ok(1);
    }
    match rest {
        Some(rest) => follow_rest(rest, fetch, each).await,
        None => Ok(1),
    }
}

/// Asks `fetch` for each page after `rest` by its token and hands its songs to `each`, to
/// the end of the list, `MAX_PAGES`, or until `each` breaks. Returns how many pages were
/// read, the first included.
async fn follow_rest<F, Fut>(
    mut rest: PlaylistRest,
    mut fetch: F,
    each: &mut impl FnMut(PlaylistPart) -> ControlFlow<()>,
) -> Result<usize, ApiError>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<String, ApiError>>,
{
    while rest.pages() < MAX_PAGES {
        let page = fetch(rest.token().to_string()).await?;
        let pages = rest.pages() + 1;
        let (rows, next) = rest.read(&page)?;
        let (tracks, entries) = (rows.tracks, rows.entries);
        if each(PlaylistPart::More { tracks, entries }).is_break() {
            return Ok(pages);
        }
        match next {
            Some(next) => rest = next,
            None => return Ok(pages),
        }
    }
    Ok(rest.pages())
}
