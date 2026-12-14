//! Library page (ui/pages/library.slint): Liked and Songs (song rows, covers as they scroll
//! in; Songs are the songs saved to the library), Playlists, Albums and Artists (card grids;
//! the artists the account subscribes to).
//!
//! Each list shows at once from what it last held: still in memory from an earlier visit,
//! or the on-disk cache of the last good result (`featherplay_store::LibraryCache`, per
//! identity), read off the UI thread. One call per visit refreshes it behind that, and the
//! fresh result updates the rows in place, so the list keeps its scroll position and the
//! skeleton shows only when there is nothing at all to show. A good result replaces the
//! cache; a failed refresh keeps the list on screen. Saves and subscriptions made here this
//! run are laid over each list read (`saves::lay_over_*`), so a change shows before the
//! service lists it.
//!
//! Each tab shows its list through the filter field (a title holding what's typed, in any
//! case) and the sort (the service's order, or by title A to Z or Z to A): a view over the
//! list last read (`LIKED_ALL`, `SONGS_ALL`, `Cards::all`), rebuilt as either changes, so
//! rows and a play from them follow what shows. A refresh, a like or a save keeps both. The
//! filter starts empty on another tab; the sort stays for every tab. Both reset when the
//! account or identity changes (`forget`).

use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::time::Instant;

use featherplay_core::model::{LikeStatus, Track};
use featherplay_core::text::plain_char;
use featherplay_store::{LibraryCache, LibraryList, Paths, Settings};
use featherplay_ytm::{AlbumSummary, ApiError, ArtistSummary, PlaylistSummary};

use featherplay_controller::catalog::Source;
use slint::{ComponentHandle, Model};

use crate::app::Ctx;
use crate::busy::Busy;
use crate::controller::PlayerState;
use crate::covers::NearCards;
use crate::pages::content::{self, CARD_COVER, TrackList};
use crate::router::LibraryTab;
use crate::sidebar;
use crate::ui::{AppWindow, CardItem, ChoiceMenu, LibraryData, PageKind};
use crate::ui_bridge::{album_card, artist_card, model, playlist_card};

thread_local! {
    static LIKED: RefCell<Option<TrackList>> = const { RefCell::new(None) };
    static SONGS: RefCell<Option<TrackList>> = const { RefCell::new(None) };
    /// Liked's and Songs' whole lists as last read, in the service's order; their rows show
    /// those the filter keeps, in the sort's order (`show_songs`). The tracks are the copies
    /// the rows and the song menu share (`song_menu::share`): pointers, not a second list.
    static LIKED_ALL: RefCell<Vec<Rc<Track>>> = const { RefCell::new(Vec::new()) };
    static SONGS_ALL: RefCell<Vec<Rc<Track>>> = const { RefCell::new(Vec::new()) };
    /// The filter and the sort each tab's list was last shown through, by tab: a list kept
    /// from before shows again only when they changed since (`reshow`).
    static SHOWN_WITH: RefCell<[View; 5]> = RefCell::default();
    /// The card tab `LibraryData.cards` holds, and its cards.
    static CARDS: RefCell<Option<Cards>> = const { RefCell::new(None) };
    /// How many cards the grid last said were near with its top in view (`cards_near`).
    static TOP_NEAR: Cell<Option<usize>> = const { Cell::new(None) };
    /// Bumped when the account or identity changes: results asked for before are dropped.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    /// The account changes seen so far (the first is startup's, which changes nothing).
    static ACCOUNT_EVENTS: Cell<u64> = const { Cell::new(0) };
}

/// Once at startup: connect `LibraryData`'s callbacks.
pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<LibraryData>();
    let c = ctx.clone();
    data.on_filter_changed(move || reshow(&c));
    let c = ctx.clone();
    data.on_view_picked(move |list| crate::pages::settings::set_library_list_view(&c, list));
    let c = ctx.clone();
    ui.global::<ChoiceMenu>()
        .on_library_sort_picked(move |order| {
            if let Some(ui) = c.window() {
                ui.global::<LibraryData>().set_order(order);
                reshow(&c);
            }
        });
    let c = ctx.clone();
    data.on_play(move |i| with_shown(&c, |l| l.play(&c, i.max(0) as usize, false)));
    let c = ctx.clone();
    data.on_like(move |i| {
        if let Some(cell) = shown_cell(&c) {
            cell.with(|l| content::toggle_like_cell(l, &c, i));
        }
    });
    let c = ctx.clone();
    data.on_cover_needed(move |i| {
        with_shown(&c, |l| l.need_cover(&c.covers, i.max(0) as usize));
    });
    let c = ctx.clone();
    data.on_play_card(move |it| content::play_card(&c, &it));
    let c = ctx.clone();
    data.on_cards_near(move |first, last| {
        cards_near(&c, first.max(0) as usize, last.max(0) as usize)
    });
    let c = ctx.clone();
    data.on_retry(move || {
        // While the stored session can't connect, this load waits for a reconnect.
        c.reconnect();
        if let Some(ui) = c.window() {
            open(
                &c,
                LibraryTab::from_index(ui.global::<LibraryData>().get_tab()),
            );
        }
    });
}

/// A grid tab's cards, their covers asked for as they come near (`CardGrid.near`), and the
/// cards the grid last said were near.
struct Cards {
    tab: LibraryTab,
    near: NearCards,
    shown: Option<(usize, usize)>,
    /// The tab's whole list as last read, in the service's order, each card with its cover's
    /// URL; the grid shows those the filter keeps, in the sort's order (`show_cards`).
    all: Vec<(CardItem, Option<String>)>,
}

/// A filter and a sort (`LibraryData.filter`, `order`).
type View = (slint::SharedString, i32);

/// The filter and the sort on the page now, noted as the ones `tab`'s list shows through.
fn shown_with(data: &LibraryData, tab: LibraryTab) -> View {
    let view = (data.get_filter(), data.get_order());
    SHOWN_WITH.with_borrow_mut(|w| w[tab.index() as usize] = view.clone());
    view
}

/// The filter or the sort changed: the tab shown shows its list through them again, from the
/// list last read (no request). A list kept from before that shows through them already is
/// left as it is: a tab opened again doesn't rebuild its rows.
fn reshow(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<LibraryData>();
    let tab = LibraryTab::from_index(data.get_tab());
    let now = (data.get_filter(), data.get_order());
    if SHOWN_WITH.with_borrow(|w| w[tab.index() as usize] == now) {
        return;
    }
    if let (Some(cell), Some(all)) = (cell(tab), all_of(tab)) {
        // Not before the tab's first list: that comes from the cache or a refresh.
        if cell.with_borrow(Option::is_some) {
            show_songs(ctx, &ui, tab, all.take());
        }
        return;
    }
    let cards = CARDS.with_borrow_mut(|c| {
        c.as_mut()
            .filter(|c| c.tab == tab)
            .map(|c| std::mem::take(&mut c.all))
    });
    if let Some(items) = cards {
        show_cards(ctx, &ui, tab, items);
    }
}

/// The items of a list that show, as indices into it: those whose title holds `query` (in any
/// case, its ends trimmed), in the list's order (`order` 0) or by title, A to Z (1) or Z to A
/// (2), titles alike keeping the list's order. Titles are read as they show (`text::plain`).
/// No track or card is copied, and no title: a few thousand songs filter as they're typed.
fn shown_order<S: AsRef<str>>(
    titles: impl Iterator<Item = S>,
    query: &str,
    order: i32,
) -> Vec<usize> {
    let query: Vec<char> = folded(query.trim()).collect();
    let mut kept: Vec<(usize, S)> = titles
        .enumerate()
        .filter(|(_, title)| holds(title.as_ref(), &query))
        .collect();
    let by_title = |a: &S, b: &S| folded(a.as_ref()).cmp(folded(b.as_ref()));
    match order {
        1 => kept.sort_by(|(_, a), (_, b)| by_title(a, b)),
        2 => kept.sort_by(|(_, a), (_, b)| by_title(b, a)),
        _ => {}
    }
    kept.into_iter().map(|(i, _)| i).collect()
}

/// `s` as compared: as it shows, in lowercase.
fn folded(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().map(plain_char).flat_map(char::to_lowercase)
}

/// Whether `title` holds `query` (`folded`).
fn holds(title: &str, query: &[char]) -> bool {
    query.is_empty()
        || title.char_indices().any(|(at, _)| {
            let mut rest = folded(&title[at..]);
            query.iter().all(|q| rest.next() == Some(*q))
        })
}

/// The grid's cards `first` to `last` are within a screen of the view: their covers come,
/// and those of cards more than another screen away go (the range is three screens, so a
/// screen's worth of cards either side of it is kept, and a card scrolled back and forth
/// doesn't wait for its cover again).
fn cards_near(ctx: &Ctx, first: usize, last: usize) {
    if first == 0 {
        TOP_NEAR.set(Some(last + 1));
    }
    CARDS.with_borrow_mut(|c| {
        let Some(c) = c.as_mut() else { return };
        c.shown = Some((first, last));
        ask_near(ctx, c);
    });
}

/// Until the grid tells its range: about the cards two windows high hold, as wide as the
/// window (a card and its gap 192 px wide, a line 250 px high, logical: content.slint's
/// `Grid`, Standard).
fn first_screens(ui: &AppWindow) -> usize {
    let w = ui.window();
    let size = w.size().to_logical(w.scale_factor());
    let per_row = (size.width / 192.0).ceil().max(1.0);
    let lines = (2.0 * size.height / 250.0).ceil().max(1.0);
    (per_row * lines) as usize
}

fn ask_near(ctx: &Ctx, c: &mut Cards) {
    let Some((first, last)) = c.shown else { return };
    let screen = (last + 1 - first).div_ceil(3);
    c.near.ask(&ctx.covers, first..=last);
    c.near
        .keep(&ctx.covers, first.saturating_sub(screen)..=last + screen);
}

/// A song list's thread-local slot.
type ListCell = std::thread::LocalKey<RefCell<Option<TrackList>>>;

/// The song list of `tab`: Liked's, or Songs'.
fn cell(tab: LibraryTab) -> Option<&'static ListCell> {
    match tab {
        LibraryTab::Liked => Some(&LIKED),
        LibraryTab::Songs => Some(&SONGS),
        _ => None,
    }
}

/// The whole list of `tab`, Liked's or Songs' (`LIKED_ALL`).
fn all_of(tab: LibraryTab) -> Option<&'static AllCell> {
    match tab {
        LibraryTab::Liked => Some(&LIKED_ALL),
        LibraryTab::Songs => Some(&SONGS_ALL),
        _ => None,
    }
}

/// A song list's whole list, as last read.
type AllCell = std::thread::LocalKey<RefCell<Vec<Rc<Track>>>>;

/// The song list the page shows (`LibraryData.liked`), if it shows one.
fn shown_cell(ctx: &Ctx) -> Option<&'static ListCell> {
    let ui = ctx.window()?;
    cell(LibraryTab::from_index(ui.global::<LibraryData>().get_tab()))
}

fn with_shown(ctx: &Ctx, f: impl FnOnce(&mut TrackList)) {
    if let Some(cell) = shown_cell(ctx) {
        with_list(cell, f);
    }
}

fn with_list(cell: &'static ListCell, f: impl FnOnce(&mut TrackList)) {
    cell.with(|l| {
        if let Some(list) = l.borrow_mut().as_mut() {
            f(list);
        }
    });
}

/// Both song lists, Liked's and Songs'.
fn each_list(mut f: impl FnMut(&mut TrackList)) {
    with_list(&LIKED, &mut f);
    with_list(&SONGS, &mut f);
}

/// Drops decoded row covers held by the song lists when leaving Library or switching off
/// their tab.
pub fn release_covers() {
    each_list(|l| l.release_covers());
}

/// Drops off-GPU decoded row covers while the window is hidden (`memory::let_go_of_kept`).
pub fn release_off_gpu_covers() {
    each_list(|l| l.release_off_gpu_covers());
}

/// Reloads row covers released during hide when the window shows again.
pub fn restore_covers(covers: &crate::covers::Covers) {
    each_list(|l| l.restore_covers(covers));
}

/// The song list shown shows rows `first` to `last` (`TrackList::rows_shown`).
pub fn rows_shown(ctx: &Ctx, first: i32, last: i32) {
    with_shown(ctx, |l| l.rows_shown(&ctx.covers, first, last));
}

/// Updates `liked` on both song lists' rows matching `id` (`rows` is the one shown, if any).
/// A like can come while a list is borrowed (a callback from inside its work): that list is
/// skipped rather than borrowed again, and the rows shown are updated by themselves.
pub fn set_liked(rows: &slint::ModelRc<crate::ui::TrackRow>, id: &str, liked: bool) {
    let mut done = false;
    for cell in [&LIKED, &SONGS] {
        cell.with(|l| {
            if let Ok(list) = l.try_borrow()
                && let Some(list) = list.as_ref()
            {
                done |= list.owns_model(rows);
                list.set_liked(id, liked);
            }
        });
    }
    if !done {
        content::set_liked(rows, id, liked);
    }
    // The whole lists too, so a filter or sort after it shows the heart as it is now: the
    // song's copy there is replaced (the rows keep theirs, whose heart they set above).
    let like = if liked {
        LikeStatus::Like
    } else {
        LikeStatus::Indifferent
    };
    for all in [&LIKED_ALL, &SONGS_ALL] {
        all.with(|all| {
            if let Ok(mut all) = all.try_borrow_mut() {
                for t in all.iter_mut().filter(|t| t.id.0 == id && t.like != like) {
                    Rc::make_mut(t).like = like;
                }
            }
        });
    }
}

fn generation() -> u64 {
    GENERATION.with(Cell::get)
}

/// Whether `tab`'s list is on the page already (from memory, the cache or a refresh).
fn showing(tab: LibraryTab) -> bool {
    match cell(tab) {
        Some(cell) => cell.with(|l| l.borrow().is_some()),
        None => CARDS.with(|c| c.borrow().as_ref().is_some_and(|c| c.tab == tab)),
    }
}

/// The page is being shown.
pub fn open(ctx: &Rc<Ctx>, tab: LibraryTab) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<LibraryData>();
    // The filter names the tab's things: another tab starts without it.
    if data.get_tab() != tab.index() {
        data.set_filter("".into());
    }
    data.set_tab(tab.index());
    data.set_error("".into());
    // A list kept from before shows through the filter and sort as they are now.
    reshow(ctx);
    // Another grid tab's cards go; the song lists' rows stay for when they're shown again,
    // but their decoded row covers are let go while another tab is active.
    release_covers();
    match cell(tab) {
        // The list kept for this tab, until the cache or a refresh brings one.
        Some(cell) => data.set_liked(cell.with_borrow(|l| {
            l.as_ref()
                .map(|l| slint::ModelRc::from(l.rows.clone()))
                .unwrap_or_default()
        })),
        None if !showing(tab) => {
            CARDS.with(|c| *c.borrow_mut() = None);
            data.set_cards(Default::default());
        }
        None => {}
    }
    data.set_loading(true);
    let started = Instant::now();
    if !showing(tab) {
        show_cached(ctx, tab, started);
    }
    refresh(ctx, tab, started);
}

/// Forgets the lists on the page and in memory (not the cache on disk); loads asked for
/// before are dropped.
pub fn forget(ctx: &Ctx) {
    GENERATION.with(|g| g.set(g.get() + 1));
    LIKED.with(|l| *l.borrow_mut() = None);
    SONGS.with(|l| *l.borrow_mut() = None);
    LIKED_ALL.take();
    SONGS_ALL.take();
    CARDS.with(|c| *c.borrow_mut() = None);
    if let Some(ui) = ctx.window() {
        let data = ui.global::<LibraryData>();
        data.set_liked(Default::default());
        data.set_cards(Default::default());
        data.set_filter("".into());
        data.set_order(0);
    }
}

/// Which identity's cache to read: the live session's; while the stored session is still
/// connecting or can't connect, the one the account menu saved (`Settings::identity`); none
/// signed out or with fixtures.
enum CacheKey {
    Known(String),
    Saved,
}

impl CacheKey {
    fn of(source: &Source, pending: bool) -> Option<CacheKey> {
        match source {
            Source::Live(api) => Some(CacheKey::Known(api.identity().key())),
            Source::Unreachable => Some(CacheKey::Saved),
            Source::SignedOut(_) if pending => Some(CacheKey::Saved),
            Source::SignedOut(_) | Source::Fixtures(_) => None,
        }
    }

    /// Blocks (the settings file).
    fn resolve(self, paths: &Paths) -> String {
        match self {
            CacheKey::Known(key) => key,
            CacheKey::Saved => Settings::load(paths).identity.unwrap_or_default(),
        }
    }
}

/// The identity key of the session a result came from, to cache it under.
pub(crate) fn source_key(source: &Source) -> Option<String> {
    match source {
        Source::Live(api) => Some(api.identity().key()),
        _ => None,
    }
}

fn list_of(tab: LibraryTab) -> LibraryList {
    match tab {
        LibraryTab::Liked => LibraryList::Liked,
        LibraryTab::Songs => LibraryList::Songs,
        LibraryTab::Playlists => LibraryList::Playlists,
        LibraryTab::Albums => LibraryList::Albums,
        LibraryTab::Artists => LibraryList::Artists,
    }
}

/// A tab's list as the API gives it, so the cache holds no UI types.
enum Lists {
    Liked(Vec<Track>),
    Songs(Vec<Track>),
    Playlists(Vec<PlaylistSummary>),
    Albums(Vec<AlbumSummary>),
    Artists(Vec<ArtistSummary>),
}

impl Lists {
    fn len(&self) -> usize {
        match self {
            Lists::Liked(l) | Lists::Songs(l) => l.len(),
            Lists::Playlists(l) => l.len(),
            Lists::Albums(l) => l.len(),
            Lists::Artists(l) => l.len(),
        }
    }

    fn read(cache: &LibraryCache, key: &str, tab: LibraryTab) -> Option<Lists> {
        let list = list_of(tab);
        Some(match tab {
            LibraryTab::Liked => Lists::Liked(cache.load(key, list)?),
            LibraryTab::Songs => Lists::Songs(cache.load(key, list)?),
            LibraryTab::Playlists => Lists::Playlists(cache.load(key, list)?),
            LibraryTab::Albums => Lists::Albums(cache.load(key, list)?),
            LibraryTab::Artists => Lists::Artists(cache.load(key, list)?),
        })
    }

    async fn fetch(source: &Source, tab: LibraryTab) -> Result<Lists, ApiError> {
        Ok(match tab {
            LibraryTab::Liked => Lists::Liked(source.liked_songs().await?),
            LibraryTab::Songs => Lists::Songs(source.library_songs().await?),
            LibraryTab::Playlists => Lists::Playlists(source.library_playlists().await?),
            LibraryTab::Albums => Lists::Albums(source.library_albums().await?),
            LibraryTab::Artists => Lists::Artists(source.library_artists().await?),
        })
    }

    /// Lays the changes made here over the list (`saves`).
    fn lay_over(&mut self) {
        match self {
            Lists::Liked(_) => {}
            Lists::Songs(l) => crate::saves::lay_over_songs(l),
            Lists::Playlists(l) => crate::saves::lay_over_playlists(l),
            Lists::Albums(l) => crate::saves::lay_over_albums(l),
            Lists::Artists(l) => crate::saves::lay_over_artists(l),
        }
    }

    /// Replaces the cache of `key`'s list, off the UI thread.
    fn save(&self, ctx: &Ctx, key: String, tab: LibraryTab) {
        type Save = Box<dyn FnOnce(&LibraryCache, &str, LibraryList) -> io::Result<()> + Send>;
        let save: Save = match self {
            Lists::Liked(l) | Lists::Songs(l) => {
                let l = l.clone();
                Box::new(move |c, k, list| c.save(k, list, &l))
            }
            Lists::Playlists(l) => {
                let l = l.clone();
                Box::new(move |c, k, list| c.save(k, list, &l))
            }
            Lists::Albums(l) => {
                let l = l.clone();
                Box::new(move |c, k, list| c.save(k, list, &l))
            }
            Lists::Artists(l) => {
                let l = l.clone();
                Box::new(move |c, k, list| c.save(k, list, &l))
            }
        };
        featherplay_controller::task::blocking_detached(ctx.catalog.runtime(), move || {
            let cache = LibraryCache::new(&Paths::resolve());
            if let Err(e) = save(&cache, &key, list_of(tab)) {
                log!("library cache: saving {tab:?} failed: {}", e.kind());
            }
        });
    }
}

/// Shows the cached list of `tab`, if there is one, unless the page has moved on or a
/// fresh result got there first.
fn show_cached(ctx: &Rc<Ctx>, tab: LibraryTab, started: Instant) {
    let Some(key) = CacheKey::of(&ctx.catalog.source(), ctx.session_pending()) else {
        return;
    };
    let (visit, generation_then) = (ctx.visit(), generation());
    let busy = Busy::start();
    let task = featherplay_controller::task::blocking_on(ctx.catalog.runtime(), move || {
        let paths = Paths::resolve();
        let key = key.resolve(&paths);
        Lists::read(&LibraryCache::new(&paths), &key, tab)
    });
    let ctx = ctx.clone();
    let spawned = crate::app::spawn_local(async move {
        let mut cached = task.await.ok().flatten();
        if let Some(lists) = &mut cached {
            lists.lay_over();
        }
        let current = visit == ctx.visit() && generation_then == generation();
        if let Some(lists) = cached
            && current
            && !showing(tab)
            && let Some(ui) = ctx.window()
        {
            log!(
                "library {tab:?}: {} from the cache in {} ms",
                lists.len(),
                started.elapsed().as_millis()
            );
            show(&ctx, &ui, tab, lists);
        }
        drop(busy);
    });
    if let Err(e) = spawned {
        log!("library cache: {e}");
    }
}

/// One call for `tab`'s list; a good result updates the page in place and the cache.
fn refresh(ctx: &Rc<Ctx>, tab: LibraryTab, started: Instant) {
    let generation_then = generation();
    ctx.load_for_page(
        move |source| async move {
            let key = source_key(&source);
            (key, Lists::fetch(&source, tab).await)
        },
        move |ctx, ui, (key, result)| {
            if generation_then != generation() {
                return;
            }
            ui.global::<LibraryData>().set_loading(false);
            match result {
                Ok(mut lists) => {
                    lists.lay_over();
                    log!(
                        "library {tab:?}: {} fetched in {} ms",
                        lists.len(),
                        started.elapsed().as_millis()
                    );
                    if let Some(key) = key {
                        lists.save(ctx, key, tab);
                    }
                    show(ctx, ui, tab, lists);
                }
                Err(e) => failed(ctx, ui, tab, &e),
            }
        },
    );
}

/// A refresh failed. A list on the page stays, unless the session has ended.
fn failed(ctx: &Ctx, ui: &AppWindow, tab: LibraryTab, e: &ApiError) {
    let what = match tab {
        LibraryTab::Liked => "liked songs",
        LibraryTab::Songs => "library songs",
        LibraryTab::Playlists => "library playlists",
        LibraryTab::Albums => "library albums",
        LibraryTab::Artists => "library artists",
    };
    if showing(tab) && !matches!(e, ApiError::AuthExpired) {
        log!("{what}: refreshing failed, the last list stays: {e}");
        return;
    }
    if showing(tab) {
        forget(ctx);
    }
    ui.global::<LibraryData>()
        .set_error(content::error_text(what, e).into());
}

fn show(ctx: &Rc<Ctx>, ui: &AppWindow, tab: LibraryTab, lists: Lists) {
    let cards = |items: Vec<(CardItem, Option<String>)>| show_cards(ctx, ui, tab, items);
    // For a pin from a card (`item_menu`) before the sidebar has loaded that list: its title
    // and cover in Shortcuts. The playlists' list loads with the sidebar.
    match &lists {
        Lists::Albums(list) => sidebar::seen(list.iter().map(sidebar::album_entry)),
        Lists::Artists(list) => sidebar::seen(list.iter().map(sidebar::artist_entry)),
        _ => {}
    }
    match lists {
        Lists::Liked(tracks) => {
            show_songs(ctx, ui, LibraryTab::Liked, crate::song_menu::share(tracks));
        }
        Lists::Songs(tracks) => {
            show_songs(ctx, ui, LibraryTab::Songs, crate::song_menu::share(tracks));
        }
        Lists::Playlists(mut list) => cards({
            sidebar::with_made(&mut list);
            list.into_iter()
                // Liked songs has its own tab and its own sidebar row.
                .filter(|p| !crate::pages::playlist::is_liked_songs(&p.id))
                .map(|p| (playlist_card(&p), p.thumbnail))
                .collect()
        }),
        Lists::Albums(list) => cards(
            list.into_iter()
                .map(|a| (album_card(&a), a.thumbnail))
                .collect(),
        ),
        Lists::Artists(list) => cards(
            list.into_iter()
                .map(|a| (artist_card(&a), a.thumbnail))
                .collect(),
        ),
    }
}

/// `tab`'s whole list (`all`, kept for the filter and sort) shows those the filter keeps, in
/// the sort's order. The first list builds the rows; later ones update them in place.
fn show_songs(ctx: &Rc<Ctx>, ui: &AppWindow, tab: LibraryTab, all: Vec<Rc<Track>>) {
    let (Some(cell), Some(all_cell)) = (cell(tab), all_of(tab)) else {
        return;
    };
    let data = ui.global::<LibraryData>();
    let (filter, order) = shown_with(&data, tab);
    let order = shown_order(all.iter().map(|t| t.display_title()), &filter, order);
    let tracks: Vec<Rc<Track>> = order.into_iter().map(|i| all[i].clone()).collect();
    all_cell.set(all);
    let Some(tracks) = cell.with(|l| content::refill(&mut l.borrow_mut(), tracks, ctx)) else {
        return;
    };
    let (list, model) = TrackList::new_shared(tracks, ctx);
    list.hint_first(ctx);
    cell.with(|l| *l.borrow_mut() = Some(list));
    data.set_liked(model);
}

/// Cards for a grid tab, from its whole list (`all`, kept for the filter and sort): a new
/// model for a new tab, else the rows updated in place. A card still in the list keeps its
/// loaded cover. Covers come as the grid says its cards are near (`cards_near`): a library
/// of hundreds of albums decoded every one as it arrived, and kept them all.
fn show_cards(
    ctx: &Rc<Ctx>,
    ui: &AppWindow,
    tab: LibraryTab,
    all: Vec<(CardItem, Option<String>)>,
) {
    let data = ui.global::<LibraryData>();
    let (filter, order) = shown_with(&data, tab);
    let items: Vec<(CardItem, Option<String>)> =
        shown_order(all.iter().map(|(c, _)| c.title.as_str()), &filter, order)
            .into_iter()
            .map(|i| all[i].clone())
            .collect();
    let existing = CARDS.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|c| c.tab == tab)
            .map(|c| c.near.model().clone())
    });
    let Some(rows) = existing else {
        let (items, urls): (Vec<_>, Vec<_>) = items.into_iter().unzip();
        let (rows, model) = model(items);
        let mut near = NearCards::new(PageKind::Library, rows, urls, (CARD_COVER, CARD_COVER));
        // Asked for now, before the grid tells its range, so the covers come no later than
        // when every card's were asked for here: as many as the grid last said were near its
        // top, or about what two windows hold.
        let first = TOP_NEAR.get().unwrap_or_else(|| first_screens(ui));
        near.ask(&ctx.covers, 0..=first.saturating_sub(1));
        CARDS.with(|c| {
            *c.borrow_mut() = Some(Cards {
                tab,
                near,
                shown: None,
                all,
            })
        });
        data.set_cards(model);
        return;
    };
    let loaded: std::collections::HashMap<slint::SharedString, slint::Image> = rows
        .iter()
        .filter(|r| r.cover.size().width > 0)
        .map(|r| (r.id, r.cover))
        .collect();
    let count = items.len();
    let mut urls = Vec::with_capacity(count);
    for (i, (mut item, url)) in items.into_iter().enumerate() {
        if let Some(img) = loaded.get(item.id.as_str()) {
            item.cover = img.clone();
        }
        urls.push(url);
        if i < rows.row_count() {
            if rows.row_data(i).as_ref() != Some(&item) {
                rows.set_row_data(i, item);
            }
        } else {
            rows.push(item);
        }
    }
    while rows.row_count() > count {
        rows.remove(rows.row_count() - 1);
    }
    CARDS.with_borrow_mut(|c| {
        let Some(c) = c.as_mut() else { return };
        c.all = all;
        c.near.renew(urls);
        // The grid says again only if its range moved: the cards near it now come at once.
        ask_near(ctx, c);
    });
}

/// The controller's state changed (track, play/pause, queue).
pub fn player_changed(_ctx: &Rc<Ctx>, state: &PlayerState) {
    each_list(|l| l.follow(Some(state)));
}

/// A save or subscription changed `tab`'s list (`saves`): shown now, it's read again; any
/// other time its next read has the change laid over.
pub fn changed(ctx: &Rc<Ctx>, tab: LibraryTab) {
    if ctx.current_page() == (crate::router::Page::Library { tab }) {
        refresh(ctx, tab, Instant::now());
    }
}

/// Signed in or out, or another session: the lists were someone else's (startup's first
/// news changes nothing). A Library on screen loads again.
pub fn account_changed(ctx: &Rc<Ctx>, _signed_in: bool) {
    let first = ACCOUNT_EVENTS.with(|n| {
        n.set(n.get() + 1);
        n.get() == 1
    });
    if !first {
        identity_changed(ctx);
    }
}

/// The app acts as another identity: its lists are another's.
pub fn identity_changed(ctx: &Rc<Ctx>) {
    forget(ctx);
    crate::saves::forget();
    if let crate::router::Page::Library { tab } = ctx.current_page() {
        open(ctx, tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::TrackRow;
    use slint::VecModel;

    fn shown(titles: &[&str], query: &str, order: i32) -> Vec<usize> {
        shown_order(titles.iter(), query, order)
    }

    #[test]
    fn the_filter_keeps_titles_holding_the_query_in_any_case() {
        let titles = [
            "Around the World",
            "Digital Love",
            "One More Time",
            "AROUND",
        ];
        assert_eq!(shown(&titles, "", 0), [0, 1, 2, 3]);
        assert_eq!(shown(&titles, "  around ", 0), [0, 3]);
        assert_eq!(shown(&titles, "e T", 0), [2]);
        assert!(shown(&titles, "aerodynamic", 0).is_empty());
        // As the titles show: styled maths letters as plain ones, and non-ASCII case.
        assert_eq!(shown(&["𝙡𝙪𝙪", "Ébène", "x"], "LUU", 0), [0]);
        assert_eq!(shown(&["𝙡𝙪𝙪", "Ébène", "x"], "éB", 0), [1]);
    }

    #[test]
    fn the_sort_orders_by_title_and_keeps_the_list_order_for_ties() {
        let titles = ["b", "A", "c", "a", "B"];
        assert_eq!(shown(&titles, "", 1), [1, 3, 0, 4, 2]);
        assert_eq!(shown(&titles, "", 2), [2, 0, 4, 1, 3]);
        // Filtered, then sorted.
        assert_eq!(shown(&titles, "b", 2), [0, 4]);
        // Anything else is the list's order.
        assert_eq!(shown(&titles, "", 7), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_like_while_a_song_list_is_borrowed_updates_the_rows_shown() {
        let rows = Rc::new(VecModel::from(vec![TrackRow {
            id: "song".into(),
            ..Default::default()
        }]));
        let shown = slint::ModelRc::from(rows.clone());
        for cell in [&LIKED, &SONGS] {
            cell.with(|l| {
                let _held = l.borrow_mut();
                set_liked(&shown, "song", true);
            });
            assert!(rows.row_data(0).expect("the row").liked);
            rows.set_row_data(
                0,
                TrackRow {
                    id: "song".into(),
                    ..Default::default()
                },
            );
        }
    }
}
