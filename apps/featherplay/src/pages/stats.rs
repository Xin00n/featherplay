//! Stats (ui/pages/stats.slint): what was played on this PC, from the play record
//! (`featherplay_controller::stats`), read and tallied off the UI thread each time the page
//! opens or the period changes. The period picked stays for the session.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use featherplay_controller::stats::{
    self, Ask, CountOf, Now, Period, Seen, Top, Unit, View, import,
};
use featherplay_core::model::{ArtistId, Track};
use featherplay_core::{tr, trn};
use featherplay_store::Paths;
use featherplay_store::stats::{PlayRecord, civil};
use featherplay_ytm::SearchFilter;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::app::Ctx;
use crate::controller::{Action, PastListens, PlayerState};
use crate::library_list::Kind;
use crate::pages::content::{self, TrackList};
use crate::router::Page;
use crate::sidebar;
use crate::ui::{
    AppWindow, CardItem, ItemKind, ListenBrainzState, PageKind, SettingsData, SongMenu, StatBar,
    StatFigure, StatMoment, StatSong, StatsData,
};
use crate::ui_bridge::{artist_names, model};

/// Cap on cached artist photo URLs for the session.
const PHOTOS_CAP: usize = 512;
const YEAR_COVER_SLOT: &str = "stats year cover";
const NAMED_ARTIST_SLOTS: [&str; 12] = [
    "stats artist 0",
    "stats artist 1",
    "stats artist 2",
    "stats artist 3",
    "stats artist 4",
    "stats artist 5",
    "stats artist 6",
    "stats artist 7",
    "stats artist 8",
    "stats artist 9",
    "stats artist 10",
    "stats artist 11",
];

thread_local! {
    static ASK: Cell<Ask> = Cell::new(Ask::default());
    static LIST: RefCell<Option<TrackList>> = const { RefCell::new(None) };
    /// Artists' photos found this session (`None`: the artist has none), by id, else name.
    static PHOTOS: RefCell<HashMap<String, Option<String>>> = RefCell::new(HashMap::new());
    /// The snapshots' plays, in place of the record on disk.
    static DEMO: RefCell<Option<Arc<Vec<PlayRecord>>>> = const { RefCell::new(None) };
    /// Whether `YEAR_COVER_SLOT` is currently registered with `Covers`.
    static YEAR_COVER_HELD: Cell<bool> = const { Cell::new(false) };
    /// Highest count of `NAMED_ARTIST_SLOTS` currently registered with `Covers`.
    static NAMED_ARTISTS_HELD: Cell<usize> = const { Cell::new(0) };
}

/// Drops decoded row covers held by Stats' top-songs list when leaving the page.
pub fn release_covers() {
    LIST.with_borrow_mut(|l| {
        if let Some(list) = l.as_mut() {
            list.release_covers();
        }
    });
}

/// Drops off-GPU decoded row covers while the window is hidden (`memory::let_go_of_kept`).
pub fn release_off_gpu_covers() {
    LIST.with_borrow_mut(|l| {
        if let Some(list) = l.as_mut() {
            list.release_off_gpu_covers();
        }
    });
}

/// Reloads row covers released during hide when the window shows again.
pub fn restore_covers(covers: &crate::covers::Covers) {
    LIST.with_borrow_mut(|l| {
        if let Some(list) = l.as_mut() {
            list.restore_covers(covers);
        }
    });
}

fn clear_named_artist_slots(ctx: &Ctx) {
    let used = NAMED_ARTISTS_HELD.replace(0);
    for &slot in &NAMED_ARTIST_SLOTS[..used.min(NAMED_ARTIST_SLOTS.len())] {
        ctx.covers
            .single(PageKind::Stats, slot, "", content::CARD_COVER, |_| {});
    }
}

fn clear_year_cover_slot(ctx: &Ctx) {
    if YEAR_COVER_HELD.replace(false) {
        ctx.covers
            .single(PageKind::Stats, YEAR_COVER_SLOT, "", 112, |_| {});
    }
}

const PERIODS: [Period; 4] = [Period::Week, Period::Month, Period::Year, Period::All];

pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<StatsData>();
    let c = ctx.clone();
    data.on_bring_in(move || {
        bring_in(&c, true);
        c.toast(tr!("Bringing in your ListenBrainz listens…"));
    });
    let c = ctx.clone();
    data.on_pick(move |i| {
        let period = PERIODS[i.clamp(0, 3) as usize];
        ASK.set(Ask { period, back: 0 });
        open(&c);
    });
    let c = ctx.clone();
    data.on_step(move |by| {
        let ask = ASK.get();
        let back = if by < 0 {
            ask.back + 1
        } else {
            ask.back.saturating_sub(1)
        };
        ASK.set(Ask { back, ..ask });
        open(&c);
    });
    let c = ctx.clone();
    data.on_play(move |i| {
        let i = i.max(0) as usize;
        // A listen brought in by name only can't play: it opens a search for it.
        let named = LIST.with_borrow(|l| {
            l.as_ref()
                .and_then(|l| l.tracks().get(i).cloned())
                .filter(|t| t.id.0.starts_with(import::NAMED))
                .map(|t| format!("{} {}", artist_names(&t.artists), t.title))
        });
        match named {
            Some(query) => c.navigate(Page::Search { query }),
            None => LIST.with_borrow(|l| {
                if let Some(list) = l {
                    list.play(&c, i, false);
                }
            }),
        }
    });
    let c = ctx.clone();
    data.on_search(move |name| {
        c.navigate(Page::Search {
            query: name.to_string(),
        });
    });
}

/// The snapshots' plays (`None`: the record on disk).
pub fn use_demo(rows: Option<Vec<PlayRecord>>) {
    DEMO.set(rows.map(Arc::new));
}

/// `--snapshot stats…`: the demo plays of `tracks` (none for `-empty`), on the period the
/// name says.
pub fn show_for_snapshot(kind: &str, tracks: &[Track]) {
    let rows = match kind {
        "-empty" => Vec::new(),
        _ => stats::demo(tracks, Now::current()),
    };
    use_demo(Some(rows));
    let period = match kind {
        "-year" => Period::Year,
        "-week" => Period::Week,
        _ => Period::Month,
    };
    ASK.set(Ask { period, back: 0 });
}

pub fn open(ctx: &Rc<Ctx>) {
    let ask = ASK.get();
    let demo = DEMO.with_borrow(Clone::clone);
    let dir = featherplay_store::stats::dir(&Paths::resolve());
    ctx.load_for_page(
        move |_| async move {
            featherplay_controller::task::blocking(move || {
                let now = Now::current();
                match demo {
                    Some(rows) => stats::view_of(&rows, ask, now),
                    None => stats::view(&dir, ask, now),
                }
            })
            .await
            .ok()
        },
        |ctx, ui, view| {
            // A later pick replaced this one.
            if let Some(v) = view.filter(|v| v.ask == ASK.get()) {
                show(ctx, ui, &v);
            }
        },
    );
}

/// "Clear listening stats", confirmed: removes every play kept on this PC.
pub fn clear(ctx: &Rc<Ctx>) {
    let dir = featherplay_store::stats::dir(&Paths::resolve());
    ctx.load(
        move |_| async move {
            featherplay_controller::task::blocking(move || stats::remove(&dir, None))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()))
        },
        |ctx, _, done| match done {
            Ok(()) => {
                ctx.toast(tr!("Listening stats cleared"));
                if ctx.current_page() == Page::Stats {
                    open(ctx);
                }
            }
            Err(e) => {
                log!("stats: clearing failed: {e}");
                ctx.toast_error(tr!("The listening stats couldn't be cleared"));
            }
        },
    );
}

/// Settings › Stats' Past listens: start bringing the ListenBrainz listens in, or stop.
pub fn bring_in(ctx: &Rc<Ctx>, go: bool) {
    ctx.send(Action::PastListens(go));
    if go && let Some(ui) = ctx.window() {
        let data = ui.global::<SettingsData>();
        data.set_past_going(true);
        data.set_past_line(tr!("Asking ListenBrainz…").into());
    }
}

/// How bringing the listens in goes, from the controller.
pub fn past_listens(ctx: &Rc<Ctx>, p: &PastListens) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    match *p {
        PastListens::Going(n, total) => {
            data.set_past_going(true);
            data.set_past_progress(
                total
                    .filter(|&t| t > 0)
                    .map_or(-1.0, |t| n as f32 / t as f32),
            );
            data.set_past_line(
                match total {
                    Some(t) => tr!("Bringing in… {} of {}", n, t),
                    None => tr!("Bringing in… {}", n),
                }
                .into(),
            );
        }
        PastListens::Done(_) => {
            data.set_past_progress(-1.0);
            show_brought_in(ctx);
            if ctx.current_page() == Page::Stats {
                open(ctx);
            }
        }
        PastListens::Failed => {
            data.set_past_going(false);
            data.set_past_progress(-1.0);
            data.set_past_line(tr!("The listens couldn't be brought in. Try again later.").into());
            data.set_past_brought(0);
            show_brought_in_quietly(ctx);
        }
    }
}

/// Past listens' row from the record: how many were brought in and the latest's day.
pub fn show_brought_in(ctx: &Rc<Ctx>) {
    if let Some(ui) = ctx.window() {
        ui.global::<SettingsData>()
            .set_past_line(SharedString::new());
    }
    show_brought_in_quietly(ctx);
}

/// As `show_brought_in`, leaving the row's line as it is when none were.
fn show_brought_in_quietly(ctx: &Rc<Ctx>) {
    let dir = featherplay_store::stats::dir(&Paths::resolve());
    ctx.load(
        move |_| async move {
            featherplay_controller::task::blocking(move || stats::brought_in(&dir))
                .await
                .unwrap_or_default()
        },
        |_, ui, (n, latest): (u32, Option<i64>)| {
            let data = ui.global::<SettingsData>();
            data.set_past_going(false);
            data.set_past_brought(n as i32);
            if n > 0 {
                let line = trn!(
                    "{} listen brought in, the latest from {}."
                        | "{} listens brought in, the latest from {}." % n,
                    count(n),
                    latest
                        .map(|t| date(t.div_euclid(86_400)))
                        .unwrap_or_default()
                );
                data.set_past_line(line.into());
            }
        },
    );
}

/// "Take them out": removes the listens brought in.
pub fn take_out(ctx: &Rc<Ctx>) {
    let dir = featherplay_store::stats::dir(&Paths::resolve());
    ctx.load(
        move |_| async move {
            featherplay_controller::task::blocking(move || {
                stats::remove(&dir, Some(&|r: &PlayRecord| r.src.is_some()))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()))
        },
        |ctx, _, done| {
            if let Err(e) = done {
                log!("stats: taking the listens out failed: {e}");
                ctx.toast_error(tr!("The listens couldn't be taken out"));
            }
            show_brought_in(ctx);
        },
    );
}

/// "214 plays from you · first heard 3 March" for an artist's or album's header (`key`'s
/// all-time counts), handed to `apply` once read; nothing without plays.
pub fn header_line(
    ctx: &Rc<Ctx>,
    of: CountOf,
    key: String,
    apply: impl FnOnce(&AppWindow, String) + 'static,
) {
    if !crate::pages::settings::keep_listening_stats() {
        return;
    }
    let dir = featherplay_store::stats::dir(&Paths::resolve());
    if DEMO.with_borrow(Option::is_some) {
        return;
    }
    ctx.load_for_page(
        move |_| async move {
            featherplay_controller::task::blocking(move || stats::counts(&dir, of, &key))
                .await
                .ok()
                .flatten()
        },
        move |_, ui, seen| {
            if let Some(line) = seen.and_then(counts_line) {
                apply(ui, line);
            }
        },
    );
}

/// The song menu's last line for `id`: from the index when it's built, else once it is.
pub fn menu_line(ctx: &Rc<Ctx>, id: String) {
    let Some(ui) = ctx.window() else { return };
    let set = |ui: &AppWindow, seen: Option<Seen>| {
        let line = seen.filter(|s| s.plays > 0).map(|s| {
            format!(
                "{} · {}",
                trn!(
                    "Played {} time" | "Played {} times" % s.plays,
                    count(s.plays)
                ),
                tr!("first on {}", date(s.first.div_euclid(86_400)))
            )
        });
        ui.global::<SongMenu>()
            .set_stats_line(line.unwrap_or_default().into());
    };
    if DEMO.with_borrow(Option::is_some) || !crate::pages::settings::keep_listening_stats() {
        return set(&ui, None);
    }
    if let Some(seen) = stats::counts_now(CountOf::Song, &id) {
        return set(&ui, seen);
    }
    set(&ui, None);
    let dir = featherplay_store::stats::dir(&Paths::resolve());
    let key = id.clone();
    ctx.load(
        move |_| async move {
            featherplay_controller::task::blocking(move || stats::counts(&dir, CountOf::Song, &key))
                .await
                .ok()
                .flatten()
        },
        move |_, ui, seen| {
            let menu = ui.global::<SongMenu>();
            if menu.get_open() && menu.get_track().id == id {
                set(ui, seen);
            }
        },
    );
}

/// The counts as a line: "31 plays from you · first heard 1 November", or none.
pub fn counts_line(seen: Seen) -> Option<String> {
    (seen.plays > 0).then(|| {
        tr!(
            "{} from you · first heard {}",
            plays(seen.plays),
            date(seen.first.div_euclid(86_400))
        )
    })
}

pub fn player_changed(_ctx: &Rc<Ctx>, state: &PlayerState) {
    LIST.with_borrow_mut(|l| {
        if let Some(list) = l.as_mut() {
            list.follow(Some(state));
        }
    });
}

fn strings(list: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        list.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

fn show(ctx: &Rc<Ctx>, ui: &AppWindow, v: &View) {
    let data = ui.global::<StatsData>();
    let period = v.ask.period;
    data.set_period(PERIODS.iter().position(|p| *p == period).unwrap_or(1) as i32);
    data.set_step_label(step_label(v).into());
    data.set_can_back(v.can_back);
    data.set_can_forward(v.can_forward());
    data.set_nothing(v.nothing);
    data.set_can_bring_in(
        v.nothing
            && ui.global::<SettingsData>().get_listenbrainz_state() == ListenBrainzState::SignedIn,
    );
    let empty = !v.nothing && v.first.is_none();
    data.set_empty_line(
        if !empty {
            ""
        } else if v.ask.back == 0 {
            tr!("Nothing played yet in this period.")
        } else {
            tr!("Nothing played in this period.")
        }
        .into(),
    );
    data.set_note(
        if v.brought_in > 0 {
            trn!(
                "Includes {} listen brought in from ListenBrainz."
                    | "Includes {} listens brought in from ListenBrainz." % v.brought_in,
                count(v.brought_in)
            )
        } else {
            String::new()
        }
        .into(),
    );
    if v.nothing || empty {
        LIST.set(None);
        clear_named_artist_slots(ctx);
        clear_year_cover_slot(ctx);
        data.set_year_cover(slint::Image::default());
        return;
    }
    // "0 Songs new to you" reads as a fault: the figure goes when there are none.
    let mut figures = vec![
        (listened(v.total.heard), tr!("Listened")),
        (count(v.total.plays), tr!("Plays")),
        (count(v.artists_played), tr!("Artists")),
    ];
    if v.new_songs > 0 {
        figures.push((count(v.new_songs), tr!("Songs new to you")));
    }
    data.set_figures(ModelRc::new(VecModel::from(
        figures
            .into_iter()
            .map(|(value, label)| {
                let (value, unit) = split_unit(&value);
                StatFigure {
                    value: value.into(),
                    unit: unit.into(),
                    label: label.into(),
                }
            })
            .collect::<Vec<_>>(),
    )));
    data.set_average(
        tr!(
            "{} a day on average",
            listened(v.total.heard / v.days_so_far.max(1) as u64)
        )
        .into(),
    );
    data.set_bars(bars(v));
    show_songs(ctx, ui, v);
    show_tiles(ctx, ui, v);
    show_when(ui, v);
    show_moments(ctx, ui, v);
    show_year(ctx, ui, v);
}

fn show_songs(ctx: &Rc<Ctx>, ui: &AppWindow, v: &View) {
    let data = ui.global::<StatsData>();
    let tracks: Vec<Track> = v.songs.iter().map(|t| stats::track(&t.record)).collect();
    let counts: Vec<StatSong> = v
        .songs
        .iter()
        .map(|t| StatSong {
            plays: plays(t.tally.plays).into(),
            time: song_time(t.tally.heard).into(),
            named: t.record.id.starts_with(import::NAMED),
        })
        .collect();
    let (mut list, rows) = TrackList::new(tracks, ctx);
    list.fill_covers(&ctx.covers);
    data.set_songs(rows);
    data.set_song_counts(ModelRc::new(VecModel::from(counts)));
    LIST.set(Some(list));
}

fn show_tiles(ctx: &Rc<Ctx>, ui: &AppWindow, v: &View) {
    let data = ui.global::<StatsData>();
    let artists: Vec<CardItem> = v
        .artists
        .iter()
        .map(|t| CardItem {
            id: artist_id(t).into(),
            kind: ItemKind::Artist,
            title: t.name.as_str().into(),
            subtitle: plays(t.tally.plays).into(),
            round: true,
            ..CardItem::default()
        })
        .collect();
    let (artists, rows) = model(artists);
    data.set_artists(rows);
    artist_photos(ctx, &artists);
    let albums: Vec<CardItem> = v
        .albums
        .iter()
        .map(|t| {
            let r = &t.record;
            let by = artist_names(&stats::track(r).artists);
            CardItem {
                id: if t.key.starts_with(import::NAMED) {
                    SharedString::new()
                } else {
                    t.key.as_str().into()
                },
                kind: ItemKind::Album,
                title: r
                    .album
                    .as_ref()
                    .map(|a| a.title.as_str())
                    .unwrap_or_default()
                    .into(),
                subtitle: content::meta(&[by, plays(t.tally.plays)]).into(),
                ..CardItem::default()
            }
        })
        .collect();
    let urls = v.albums.iter().map(|t| t.record.thumb.clone()).collect();
    let (albums, rows) = model(albums);
    data.set_albums(rows);
    ctx.covers
        .cards(PageKind::Stats, &albums, urls, content::CARD_COVER);
}

/// The top artists' photos, into `cards`: what this session found or the library already
/// knows (`sidebar::known_thumbnail`); the rest off the UI thread, one after another: an
/// artist with an id from its page, one known by name only (brought in) from the artist a
/// search for that name finds under it. An artist without a photo keeps the placeholder.
fn artist_photos(ctx: &Rc<Ctx>, cards: &Rc<VecModel<CardItem>>) {
    clear_named_artist_slots(ctx);
    let mut ready = Vec::new();
    let mut missing = Vec::new();
    for (i, card) in cards.iter().enumerate() {
        let (id, key) = (card.id.as_str(), photo_key(&card));
        let known = PHOTOS.with_borrow(|p| p.get(key).cloned()).or_else(|| {
            (!id.is_empty())
                .then(|| sidebar::known_thumbnail(Kind::Artist, id).map(Some))
                .flatten()
        });
        match known {
            Some(Some(url)) => {
                if !id.is_empty() {
                    ready.push((i, url));
                } else {
                    named_artist_photo(ctx, cards, i, key, &url);
                }
            }
            Some(None) => {}
            None => missing.push((i, id.to_string(), card.title.to_string())),
        }
    }
    if !ready.is_empty() {
        ctx.covers
            .cards_indices(PageKind::Stats, cards, ready, content::CARD_COVER);
    }
    if missing.is_empty() {
        return;
    }
    let weak = Rc::downgrade(cards);
    ctx.load(
        move |source| async move {
            let mut found = Vec::with_capacity(missing.len());
            for (i, id, name) in missing {
                // Fixtures answer any artist or search with theirs: only this artist counts.
                let photo = if id.is_empty() {
                    source.search(&name, SearchFilter::Artists).await.map(|r| {
                        let name = name.to_lowercase();
                        r.artists
                            .into_iter()
                            .find(|a| a.name.to_lowercase() == name)
                    })
                } else {
                    let asked = ArtistId(id.clone());
                    source
                        .artist(&asked)
                        .await
                        .map(|a| (a.summary.id == asked).then_some(a.summary))
                };
                match photo {
                    Ok(photo) => found.push((
                        i,
                        id.is_empty(),
                        if id.is_empty() { name } else { id },
                        photo,
                    )),
                    Err(e) => log!("stats: no photo for an artist: {e}"),
                }
            }
            found
        },
        move |ctx, _, found| {
            let Some(cards) = weak.upgrade() else { return };
            let mut ready = Vec::new();
            for (i, named, key, photo) in found {
                let url = photo.as_ref().and_then(|a| a.thumbnail.clone());
                if let Some(a) = &photo {
                    sidebar::seen([sidebar::artist_entry(a)]);
                }
                PHOTOS.with_borrow_mut(|p| {
                    if !p.contains_key(&key) && p.len() >= PHOTOS_CAP {
                        p.clear();
                        p.shrink_to_fit();
                    }
                    p.insert(key.clone(), url.clone());
                });
                if let Some(url) = url {
                    if named {
                        named_artist_photo(ctx, &cards, i, &key, &url);
                    } else if cards.row_data(i).is_some_and(|c| c.id.as_str() == key) {
                        ready.push((i, url));
                    }
                }
            }
            if !ready.is_empty() {
                ctx.covers
                    .cards_indices(PageKind::Stats, &cards, ready, content::CARD_COVER);
            }
        },
    );
}

/// An artist tile's key in `PHOTOS`: its id, else its name.
fn photo_key(card: &CardItem) -> &str {
    if card.id.is_empty() {
        &card.title
    } else {
        &card.id
    }
}

/// Card `i`'s photo for a ListenBrainz name-only artist (`card.id == ""`), held by `Covers::single`
/// so it releases on page switch and reloads on return without colliding on empty `CardItem.id`.
fn named_artist_photo(
    ctx: &Rc<Ctx>,
    cards: &Rc<VecModel<CardItem>>,
    i: usize,
    key: &str,
    url: &str,
) {
    let weak = Rc::downgrade(cards);
    let key = key.to_string();
    let apply = move |img| {
        if let Some(cards) = weak.upgrade()
            && let Some(mut card) = cards.row_data(i)
            && photo_key(&card) == key
        {
            card.cover = img;
            cards.set_row_data(i, card);
        }
    };
    if let Some(&slot) = NAMED_ARTIST_SLOTS.get(i) {
        NAMED_ARTISTS_HELD.set(NAMED_ARTISTS_HELD.get().max(i + 1));
        ctx.covers
            .single(PageKind::Stats, slot, url, content::CARD_COVER, apply);
    } else {
        ctx.covers.load(url, content::CARD_COVER, apply);
    }
}

/// The artist's channel id, when the line had one (its key is then the id).
fn artist_id(t: &Top) -> String {
    let has_id = t
        .record
        .artists
        .iter()
        .any(|a| a.id.as_deref() == Some(t.key.as_str()));
    if has_id { t.key.clone() } else { String::new() }
}

fn show_when(ui: &AppWindow, v: &View) {
    let data = ui.global::<StatsData>();
    let most = |all: &[u64]| all.iter().copied().max().unwrap_or(0).max(1) as f32;
    let hmax = most(&v.by_hour);
    let hours: Vec<StatBar> = v
        .by_hour
        .iter()
        .enumerate()
        .map(|(h, &heard)| StatBar {
            name: format!("{h:02}:00–{:02}:00", (h + 1) % 24).into(),
            value: listened(heard).into(),
            level: heard as f32 / hmax,
            future: false,
            axis: if [0, 6, 12, 18, 23].contains(&h) {
                format!("{h:02}").into()
            } else {
                SharedString::new()
            },
        })
        .collect();
    data.set_hours(ModelRc::new(VecModel::from(hours)));
    let dmax = most(&v.by_weekday);
    let days: Vec<StatBar> = v
        .by_weekday
        .iter()
        .enumerate()
        .map(|(d, &heard)| StatBar {
            name: weekday(d).into(),
            value: listened(heard).into(),
            level: heard as f32 / dmax,
            future: false,
            axis: weekday_initial(d).into(),
        })
        .collect();
    data.set_days(ModelRc::new(VecModel::from(days)));
    data.set_hours_line(v.peak_hour.map(hours_line).unwrap_or_default().into());
    data.set_days_line(
        v.peak_weekday
            .map(|d| tr!("Most on {}", weekday(d.into())))
            .unwrap_or_default()
            .into(),
    );
}

/// "Mostly in the evening, 20:00 to 23:00": the busiest three hours from `h`.
fn hours_line(h: u8) -> String {
    let (from, to) = (format!("{h:02}:00"), format!("{:02}:00", (h + 3) % 24));
    match (h + 1) % 24 {
        5..=11 => tr!("Mostly in the morning, {} to {}", from, to),
        12..=16 => tr!("Mostly in the afternoon, {} to {}", from, to),
        17..=21 => tr!("Mostly in the evening, {} to {}", from, to),
        _ => tr!("Mostly at night, {} to {}", from, to),
    }
}

fn show_moments(ctx: &Rc<Ctx>, ui: &AppWindow, v: &View) {
    let data = ui.global::<StatsData>();
    let mut rows: Vec<StatMoment> = Vec::new();
    let mut row = |title: String, line: String, value: String| {
        rows.push(StatMoment {
            title: title.into(),
            line: line.into(),
            value: value.into(),
            ..StatMoment::default()
        });
    };
    if let Some((start, n)) = v.streak.filter(|s| s.1 >= 2) {
        let end = start + i64::from(n) - 1;
        let line = if end == v.today {
            tr!("You've played something every day since {}.", date(start))
        } else {
            tr!("From {} to {}.", date(start), date(end))
        };
        row(
            tr!("Days in a row").into(),
            line,
            trn!("{} day" | "{} days" % n, count(n)),
        );
    }
    if let Some((day, heard)) = v.busiest {
        row(
            tr!("Busiest day").into(),
            format!("{} {}", weekday(weekday_of(day)), date(day)),
            listened(heard),
        );
    }
    if v.new_songs > 0 {
        row(
            tr!("New to you").into(),
            tr!("Songs and artists you played for the first time.").into(),
            content::meta(&[
                trn!("{} song" | "{} songs" % v.new_songs, count(v.new_songs)),
                trn!(
                    "{} artist" | "{} artists" % v.new_artists,
                    count(v.new_artists)
                ),
            ]),
        );
    }
    let mut first_cover = None;
    if let Some((r, at)) = &v.first {
        let title = match v.ask.period {
            Period::Week => tr!("First song of the week"),
            Period::Month => tr!("First song of the month"),
            Period::Year => tr!("First song of the year"),
            Period::All => tr!("The first song kept"),
        };
        let day = at.div_euclid(86_400);
        let clock = format!(
            "{:02}:{:02}",
            at.rem_euclid(86_400) / 3600,
            at.rem_euclid(3600) / 60
        );
        rows.push(StatMoment {
            title: title.into(),
            line: tr!("{}, {} at {}", r.title, date(day), clock).into(),
            has_cover: true,
            ..StatMoment::default()
        });
        first_cover = r.thumb.clone().map(|u| (rows.len() - 1, u));
    }
    let (moments, model_rc) = model(rows);
    if let Some((i, url)) = first_cover {
        let weak = Rc::downgrade(&moments);
        ctx.covers.load(&url, content::ROW_COVER, move |img| {
            if let Some(m) = weak.upgrade()
                && let Some(mut row) = m.row_data(i)
            {
                row.cover = img;
                m.set_row_data(i, row);
            }
        });
    }
    data.set_moments(model_rc);
}

fn show_year(ctx: &Rc<Ctx>, ui: &AppWindow, v: &View) {
    let data = ui.global::<StatsData>();
    clear_year_cover_slot(ctx);
    data.set_year_cover(slint::Image::default());
    let year = (v.ask.period == Period::Year && v.total.plays > 0).then(|| civil(v.from).0);
    let Some(year) = year else {
        data.set_year_lines(ModelRc::default());
        return;
    };
    data.set_year_title(tr!("Your {}", year).into());
    let hours = v.total.heard / 3600;
    let mut lines = vec![if hours > 0 {
        tr!(
            "You listened for {}.",
            trn!("{} hour" | "{} hours" % hours, count(hours))
        )
    } else {
        tr!(
            "You listened for {}.",
            tr!("{} min", v.total.heard.div_ceil(60))
        )
    }];
    if let Some(a) = v.artists.first() {
        lines.push(tr!(
            "{} was with you most: {}.",
            a.name,
            plays(a.tally.plays)
        ));
    }
    if let Some(s) = v.songs.first() {
        lines.push(tr!(
            "Your song of the year: {}, {}.",
            s.record.title,
            plays(s.tally.plays)
        ));
        if let Some(url) = &s.record.thumb {
            YEAR_COVER_HELD.set(true);
            let weak = ui.as_weak();
            ctx.covers
                .single(PageKind::Stats, YEAR_COVER_SLOT, url, 112, move |img| {
                    if let Some(ui) = weak.upgrade() {
                        ui.global::<StatsData>().set_year_cover(img);
                    }
                });
        }
    }
    if let Some((name, at)) = &v.first_new_artist {
        lines.push(format!(
            "{} {}",
            trn!(
                "You found {} artist new to you."
                    | "You found {} artists new to you." % v.new_artists,
                count(v.new_artists)
            ),
            tr!(
                "The first was {}, on {}.",
                name,
                date(at.div_euclid(86_400))
            )
        ));
    }
    if let Some(first) = v
        .first_day
        .filter(|d| (v.from..v.to).contains(d) && *d > v.from)
    {
        lines.push(tr!("featherplay began keeping these on {}.", date(first)));
    }
    data.set_year_lines(strings(lines));
}

fn bars(v: &View) -> ModelRc<StatBar> {
    let max = v.slots.iter().map(|s| s.heard).max().unwrap_or(0).max(1) as f32;
    let n = v.slots.len();
    let bars: Vec<StatBar> = v
        .slots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (y, m, d) = civil(s.day);
            let (name, axis) = match s.unit {
                Unit::Day => (
                    format!(
                        "{} {} {}",
                        weekday_short(weekday_of(s.day)),
                        d,
                        month_short(m)
                    ),
                    if v.ask.period == Period::Week {
                        weekday_initial(weekday_of(s.day)).to_string()
                    } else if i % 7 == 0 {
                        d.to_string()
                    } else {
                        String::new()
                    },
                ),
                Unit::Month => (
                    format!("{} {y}", month(m)),
                    if v.ask.period == Period::Year {
                        month_initial(m).to_string()
                    } else if m == 1 || i == 0 {
                        y.to_string()
                    } else {
                        String::new()
                    },
                ),
                Unit::Year => (y.to_string(), y.to_string()),
            };
            StatBar {
                name: name.into(),
                value: listened(s.heard).into(),
                level: s.heard as f32 / max,
                future: s.future,
                axis: if n > 40 && i % 6 != 0 {
                    String::new()
                } else {
                    axis
                }
                .into(),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(bars))
}

/// "November 2026", "2026", "23–29 November"; all time has none.
fn step_label(v: &View) -> String {
    let (y, m, d) = civil(v.from);
    match v.ask.period {
        Period::Week => {
            let (y2, m2, d2) = civil(v.to - 1);
            if m == m2 {
                format!("{d}–{d2} {}", month(m))
            } else if y == y2 {
                format!("{d} {} – {d2} {}", month(m), month(m2))
            } else {
                format!("{d} {} {y} – {d2} {} {y2}", month(m), month(m2))
            }
        }
        Period::Month => format!("{} {y}", month(m)),
        Period::Year => y.to_string(),
        Period::All => String::new(),
    }
}

/// Time listened: "1,204 h 05 min", "38 h 20 min", "45 min".
pub fn listened(secs: u64) -> String {
    let minutes = secs / 60;
    match (minutes / 60, minutes % 60) {
        (0, m) => tr!("{} min", m),
        (h, m) => tr!("{} h {} min", count(h), format!("{m:02}")),
    }
}

/// A top song's time: minutes rounded up ("1 min" for a 30 s play), then as `listened`.
fn song_time(secs: u64) -> String {
    match secs.div_ceil(60) {
        m if m < 60 => tr!("{} min", m),
        m => listened(m * 60),
    }
}

/// A figure's number and what follows it ("38", " h 20 min"), the unit set smaller as the
/// board has it; all of it the number when it doesn't start with one.
fn split_unit(value: &str) -> (&str, &str) {
    let sep = tr!("thousands separator" => ",");
    let mut end = 0;
    while end < value.len() {
        let rest = &value[end..];
        if rest.starts_with(|c: char| c.is_ascii_digit()) {
            end += 1;
        } else if end > 0
            && rest.starts_with(sep)
            && rest[sep.len()..].starts_with(|c: char| c.is_ascii_digit())
        {
            end += sep.len();
        } else {
            break;
        }
    }
    if end == 0 {
        (value, "")
    } else {
        value.split_at(end)
    }
}

/// `n` with its thousands grouped by the language's separator: "3,456".
fn count(n: impl Into<u64>) -> String {
    let digits = n.into().to_string();
    let sep = tr!("thousands separator" => ",");
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * sep.len());
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}

fn plays(n: u32) -> String {
    trn!("{} play" | "{} plays" % n, count(n))
}

/// "16 November".
pub fn date(day: i64) -> String {
    let (_, m, d) = civil(day);
    format!("{d} {}", month(m))
}

/// Monday 0.
fn weekday_of(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

fn month(m: u32) -> &'static str {
    match m {
        1 => tr!("January"),
        2 => tr!("February"),
        3 => tr!("March"),
        4 => tr!("April"),
        5 => tr!("May"),
        6 => tr!("June"),
        7 => tr!("July"),
        8 => tr!("August"),
        9 => tr!("September"),
        10 => tr!("October"),
        11 => tr!("November"),
        _ => tr!("December"),
    }
}

fn month_short(m: u32) -> &'static str {
    match m {
        1 => tr!("month" => "Jan"),
        2 => tr!("month" => "Feb"),
        3 => tr!("month" => "Mar"),
        4 => tr!("month" => "Apr"),
        5 => tr!("month" => "May"),
        6 => tr!("month" => "Jun"),
        7 => tr!("month" => "Jul"),
        8 => tr!("month" => "Aug"),
        9 => tr!("month" => "Sep"),
        10 => tr!("month" => "Oct"),
        11 => tr!("month" => "Nov"),
        _ => tr!("month" => "Dec"),
    }
}

fn month_initial(m: u32) -> &'static str {
    match m {
        1 => tr!("month initial" => "J"),
        2 => tr!("month initial" => "F"),
        3 => tr!("month initial" => "M"),
        4 => tr!("month initial" => "A"),
        5 => tr!("month initial" => "M"),
        6 => tr!("month initial" => "J"),
        7 => tr!("month initial" => "J"),
        8 => tr!("month initial" => "A"),
        9 => tr!("month initial" => "S"),
        10 => tr!("month initial" => "O"),
        11 => tr!("month initial" => "N"),
        _ => tr!("month initial" => "D"),
    }
}

fn weekday(d: usize) -> &'static str {
    match d {
        0 => tr!("Monday"),
        1 => tr!("Tuesday"),
        2 => tr!("Wednesday"),
        3 => tr!("Thursday"),
        4 => tr!("Friday"),
        5 => tr!("Saturday"),
        _ => tr!("Sunday"),
    }
}

fn weekday_short(d: usize) -> &'static str {
    match d {
        0 => tr!("weekday" => "Mon"),
        1 => tr!("weekday" => "Tue"),
        2 => tr!("weekday" => "Wed"),
        3 => tr!("weekday" => "Thu"),
        4 => tr!("weekday" => "Fri"),
        5 => tr!("weekday" => "Sat"),
        _ => tr!("weekday" => "Sun"),
    }
}

fn weekday_initial(d: usize) -> &'static str {
    match d {
        0 => tr!("weekday initial" => "M"),
        1 => tr!("weekday initial" => "T"),
        2 => tr!("weekday initial" => "W"),
        3 => tr!("weekday initial" => "T"),
        4 => tr!("weekday initial" => "F"),
        5 => tr!("weekday initial" => "S"),
        _ => tr!("weekday initial" => "S"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_listened_reads_in_hours_and_minutes() {
        assert_eq!(listened(59), "0 min");
        assert_eq!(listened(45 * 60), "45 min");
        assert_eq!(listened(3 * 3600 + 5 * 60), "3 h 05 min");
        assert_eq!(listened(1204 * 3600), "1,204 h 00 min");
    }

    #[test]
    fn counts_group_their_thousands() {
        assert_eq!(count(7u32), "7");
        assert_eq!(count(999u32), "999");
        assert_eq!(count(3456u32), "3,456");
        assert_eq!(count(1_234_567u64), "1,234,567");
        assert_eq!(plays(1), "1 play");
        assert_eq!(plays(2604), "2,604 plays");
    }

    #[test]
    fn a_figure_splits_its_number_from_its_unit() {
        assert_eq!(split_unit("38 h 20 min"), ("38", " h 20 min"));
        assert_eq!(split_unit("1,204 h 05 min"), ("1,204", " h 05 min"));
        assert_eq!(split_unit("3,482"), ("3,482", ""));
        assert_eq!(split_unit("45 min"), ("45", " min"));
        assert_eq!(split_unit("min 45"), ("min 45", ""));
        assert_eq!(song_time(30), "1 min");
        assert_eq!(song_time(59 * 60 + 30), "1 h 00 min");
        assert_eq!(song_time(994 * 60), "16 h 34 min");
    }
}
