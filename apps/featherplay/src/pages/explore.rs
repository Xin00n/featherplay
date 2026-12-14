//! Explore (ui/pages/explore.slint): New releases, Charts and Moods & genres, and a mood's
//! page of curated playlists (`open_mood`).
//!
//! Each tab's page is fetched once (one call) the first time it's shown and kept for the
//! session, so switching tabs is instant; a sign-in, sign-out or identity switch drops them.
//! Picking a country fetches its charts (one call). A result that arrives after the user has
//! moved on is kept for when the tab shows again.

use std::cell::RefCell;
use std::rc::Rc;

use featherplay_core::model::Track;
use featherplay_ytm::{ApiError, Charts, HomeItem, HomeShelf, MoodSection, Trend};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use crate::app::Ctx;
use crate::controller::{Action, PlayerState};
use crate::pages::content::{self, ROW_COVER};
use crate::pages::home;
use crate::router::{ExploreTab, Page};
use crate::song_menu;
use crate::ui::{
    ChartArtistRow, ExploreData, HomeShelfRow, MoodData, MoodGroup, MoodTile, PageKind,
};
use crate::ui_bridge::{artist_card, model};

/// What the tabs have loaded this session.
#[derive(Default)]
struct State {
    releases: Option<Vec<HomeShelf>>,
    charts: Option<Charts>,
    moods: Option<Vec<MoodSection>>,
    /// A tab's fetch is on its way.
    fetching: [bool; 3],
    /// Bumped on an account change, so an answer for the old session is dropped.
    session: u64,
    /// The mood page's shelves, for its song lookups.
    mood: Vec<HomeShelf>,
    /// Currently displayed `ExploreData.artists` model and its cover URLs, for releasing off-GPU
    /// covers on hide when Explore is active and reloading them on unhide.
    artist_rows: Option<Rc<VecModel<ChartArtistRow>>>,
    artist_urls: Vec<Option<String>>,
    /// Bumped whenever `artist_rows` is replaced or its covers are released.
    artist_cover_gen: u64,
    /// Covers for `artist_rows` were released or deferred while hidden and need reloading.
    artist_covers_released: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<ExploreData>();
    let c = ctx.clone();
    data.on_play_song(move |id| {
        if let Some(t) = find_track(&id) {
            play_song(&c, t);
        }
    });
    let c = ctx.clone();
    data.on_play_card(move |it| content::play_card(&c, &it));
    let c = ctx.clone();
    data.on_pick_country(move |i| pick_country(&c, i.max(0) as usize));
    let c = ctx.clone();
    data.on_retry(move || {
        c.reconnect();
        if let Page::Explore { tab } = c.current_page() {
            fetch(&c, tab, None);
        }
    });

    let mood = ui.global::<MoodData>();
    let c = ctx.clone();
    mood.on_play_card(move |it| content::play_card(&c, &it));
    let c = ctx.clone();
    mood.on_retry(move || {
        c.reconnect();
        if let Page::Mood { params, title } = c.current_page() {
            open_mood(&c, &params, &title);
        }
    });
}

/// The page is being shown on `tab`.
pub fn open(ctx: &Rc<Ctx>, tab: ExploreTab) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<ExploreData>();
    data.set_tab(tab.index());
    data.set_error("".into());
    if !show(ctx, tab) {
        clear(ctx);
        data.set_loading(true);
        fetch(ctx, tab, None);
    }
}

/// Empties what the page shows, before another tab's content arrives or when reclaiming hidden
/// memory while Explore isn't active.
fn clear(ctx: &Ctx) {
    STATE.with_borrow_mut(|s| {
        s.artist_rows = None;
        s.artist_urls.clear();
        s.artist_covers_released = false;
        s.artist_cover_gen = s.artist_cover_gen.wrapping_add(1);
    });
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<ExploreData>();
    data.set_shelves(ModelRc::default());
    data.set_artists(ModelRc::default());
    data.set_moods(ModelRc::default());
}

/// Drops Explore / Mood UI models and unmanaged covers when the window has been hidden long
/// enough to reclaim kept memory (`memory::let_go_of_kept`). When Explore isn't active its UI
/// models are cleared outright (rebuilt from cached tab state on revisit); when Explore is
/// active, visible GPU-drawn chart artist covers stay so the first restored frame never flashes.
pub fn release_memory(ctx: &Ctx) {
    let page = ctx.current_page();
    if !matches!(page, Page::Explore { .. }) {
        clear(ctx);
    } else {
        STATE.with_borrow_mut(|s| {
            s.artist_cover_gen = s.artist_cover_gen.wrapping_add(1);
            let Some(rows) = s.artist_rows.as_ref() else {
                return;
            };
            let mut need_restore = false;
            for i in 0..rows.row_count() {
                let Some(mut row) = rows.row_data(i) else {
                    continue;
                };
                if row.item.cover.size().width == 0 {
                    if s.artist_urls.get(i).and_then(Option::as_ref).is_some() {
                        need_restore = true;
                    }
                    continue;
                }
                if i_slint_renderer_skia::is_cover_on_gpu(&row.item.cover) {
                    continue;
                }
                row.item.cover = Image::default();
                rows.set_row_data(i, row);
                need_restore = true;
            }
            s.artist_covers_released |= need_restore;
        });
    }
    if !matches!(page, Page::Mood { .. })
        && let Some(ui) = ctx.window()
    {
        ui.global::<MoodData>().set_shelves(ModelRc::default());
    }
}

/// Reloads chart artist covers dropped during hide when Explore is active and shows again.
pub fn restore_covers(ctx: &Ctx) {
    if crate::memory::is_hidden() || !matches!(ctx.current_page(), Page::Explore { .. }) {
        return;
    }
    let work = STATE.with_borrow_mut(|s| {
        if !std::mem::take(&mut s.artist_covers_released) {
            return None;
        }
        let rows = s.artist_rows.clone()?;
        Some((rows, s.artist_urls.clone(), s.artist_cover_gen))
    });
    if let Some((rows, urls, generation)) = work {
        fill_artist_covers(ctx, &rows, &urls, generation);
    }
}

/// One call for `tab` (charts for `country`, or the account's), unless one is on its way.
fn fetch(ctx: &Rc<Ctx>, tab: ExploreTab, country: Option<String>) {
    let i = tab.index() as usize;
    let session = STATE.with_borrow_mut(|s| {
        let busy = std::mem::replace(&mut s.fetching[i], true);
        (!busy).then_some(s.session)
    });
    let Some(session) = session else { return };
    if let Some(ui) = ctx.window() {
        ui.global::<ExploreData>().set_loading(true);
    }
    ctx.load(
        move |source| async move {
            match tab {
                ExploreTab::NewReleases => source.new_releases().await.map(Loaded::Releases),
                ExploreTab::Charts => source.charts(country.as_deref()).await.map(Loaded::Charts),
                ExploreTab::Moods => source.moods().await.map(Loaded::Moods),
            }
        },
        move |ctx, ui, result: Result<Loaded, ApiError>| {
            // What came is kept as it is, not copied.
            let kept = STATE.with_borrow_mut(|s| {
                if s.session != session {
                    return None;
                }
                s.fetching[i] = false;
                Some(result.map(|loaded| match loaded {
                    Loaded::Releases(r) => s.releases = Some(r),
                    Loaded::Charts(c) => s.charts = Some(c),
                    Loaded::Moods(m) => s.moods = Some(m),
                }))
            });
            let showing = ctx.current_page() == Page::Explore { tab };
            let Some(kept) = kept.filter(|_| showing) else {
                return;
            };
            let data = ui.global::<ExploreData>();
            data.set_loading(false);
            match kept {
                Ok(()) => {
                    show(ctx, tab);
                }
                Err(e) => data.set_error(content::error_text("explore", &e).into()),
            }
        },
    );
}

/// What a tab's call brought.
enum Loaded {
    Releases(Vec<HomeShelf>),
    Charts(Charts),
    Moods(Vec<MoodSection>),
}

/// Shows `tab` from what's loaded. False when nothing is yet.
fn show(ctx: &Ctx, tab: ExploreTab) -> bool {
    let Some(ui) = ctx.window() else { return false };
    let data = ui.global::<ExploreData>();
    let shown = STATE.with_borrow(|s| match tab {
        ExploreTab::NewReleases => s.releases.as_ref().map(|r| {
            data.set_shelves(shelf_rows(ctx, r, PageKind::Explore));
            data.set_artists(ModelRc::default());
            data.set_moods(ModelRc::default());
            None
        }),
        ExploreTab::Charts => s.charts.as_ref().map(|c| {
            data.set_shelves(shelf_rows(
                ctx,
                &c.shelves[..c.shelves.len().min(1)],
                PageKind::Explore,
            ));
            let (rows, model, urls) = artist_rows(c);
            data.set_artists(model);
            let names: Vec<SharedString> =
                c.countries.iter().map(|k| k.name.as_str().into()).collect();
            data.set_countries(ModelRc::new(VecModel::from(names)));
            data.set_country(country_index(c));
            data.set_moods(ModelRc::default());
            Some((rows, urls))
        }),
        ExploreTab::Moods => s.moods.as_ref().map(|m| {
            data.set_shelves(ModelRc::default());
            data.set_artists(ModelRc::default());
            data.set_moods(mood_groups(m));
            None
        }),
    });
    let Some(artists) = shown else {
        return false;
    };
    let hidden = crate::memory::is_hidden();
    let generation = STATE.with_borrow_mut(|s| {
        s.artist_cover_gen = s.artist_cover_gen.wrapping_add(1);
        match &artists {
            Some((rows, urls)) => {
                s.artist_rows = Some(rows.clone());
                s.artist_urls = urls.clone();
                s.artist_covers_released = hidden;
            }
            None => {
                s.artist_rows = None;
                s.artist_urls.clear();
                s.artist_covers_released = false;
            }
        }
        s.artist_cover_gen
    });
    if let Some((rows, urls)) = artists
        && !hidden
    {
        fill_artist_covers(ctx, &rows, &urls, generation);
    }
    data.set_loading(STATE.with_borrow(|s| s.fetching[tab.index() as usize]));
    true
}

/// The index of the shown country in the picker, -1 when the charts don't say.
pub fn country_index(c: &Charts) -> i32 {
    c.country
        .as_deref()
        .and_then(|code| c.countries.iter().position(|k| k.code == code))
        .map_or(-1, |i| i as i32)
}

/// The shelves without the service's own channels as card authors ("YouTube Charts",
/// "YouTube Music" on editorial playlists): the app names no Google marks.
pub fn unbranded(shelves: &[HomeShelf]) -> Vec<HomeShelf> {
    let mut out = shelves.to_vec();
    for item in out.iter_mut().flat_map(|s| &mut s.items) {
        if let HomeItem::Playlist(p) = item
            && p.author
                .as_deref()
                .is_some_and(|a| a.starts_with("YouTube"))
        {
            p.author = None;
        }
    }
    out
}

fn shelf_rows(ctx: &Ctx, shelves: &[HomeShelf], page: PageKind) -> ModelRc<HomeShelfRow> {
    let shelves = &unbranded(shelves);
    crate::sidebar::seen_on_shelves(shelves);
    let rows: Vec<HomeShelfRow> = home::arrange(shelves)
        .into_iter()
        .map(|(i, shape)| home::shelf_row(ctx, &shelves[i], shape, page))
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn artist_rows(
    c: &Charts,
) -> (
    Rc<VecModel<ChartArtistRow>>,
    ModelRc<ChartArtistRow>,
    Vec<Option<String>>,
) {
    crate::sidebar::seen(
        c.artists
            .iter()
            .map(|a| crate::sidebar::artist_entry(&a.artist)),
    );
    let rows = c
        .artists
        .iter()
        .map(|a| ChartArtistRow {
            rank: a.rank.to_string().into(),
            item: artist_card(&a.artist),
            subscribers: a.subscribers.as_deref().unwrap_or_default().into(),
            trend: match a.trend {
                Trend::Up => 1,
                Trend::Down => -1,
                Trend::Same => 0,
            },
        })
        .collect();
    let urls = c
        .artists
        .iter()
        .map(|a| a.artist.thumbnail.clone())
        .collect();
    let (rows, model) = model(rows);
    (rows, model, urls)
}

fn fill_artist_covers(
    ctx: &Ctx,
    rows: &Rc<VecModel<ChartArtistRow>>,
    urls: &[Option<String>],
    generation: u64,
) {
    for (i, url) in urls.iter().enumerate() {
        let Some(url) = url.as_deref() else { continue };
        let Some(row) = rows.row_data(i) else {
            continue;
        };
        if row.item.cover.size().width > 0 {
            continue;
        }
        let weak = Rc::downgrade(rows);
        let id = row.item.id;
        ctx.covers.load(url, ROW_COVER, move |img| {
            if STATE.with_borrow(|s| s.artist_cover_gen != generation) {
                return;
            }
            let Some(rows) = weak.upgrade() else { return };
            if let Some(mut row) = rows.row_data(i)
                && row.item.id == id
            {
                row.item.cover = img;
                rows.set_row_data(i, row);
            }
        });
    }
}

pub fn mood_groups(sections: &[MoodSection]) -> ModelRc<MoodGroup> {
    let groups: Vec<MoodGroup> = sections
        .iter()
        .map(|s| MoodGroup {
            title: s.title.as_str().into(),
            moods: ModelRc::new(VecModel::from(
                s.moods
                    .iter()
                    .map(|m| MoodTile {
                        title: m.title.as_str().into(),
                        params: m.params.as_str().into(),
                    })
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();
    ModelRc::new(VecModel::from(groups))
}

/// A country picked in the charts: its charts, fetched once.
fn pick_country(ctx: &Rc<Ctx>, i: usize) {
    let code = STATE.with_borrow(|s| {
        let c = s.charts.as_ref()?;
        let picked = c.countries.get(i)?;
        (c.country.as_deref() != Some(picked.code.as_str())).then(|| picked.code.clone())
    });
    if let Some(code) = code {
        fetch(ctx, ExploreTab::Charts, Some(code));
    }
}

fn find_track(id: &str) -> Option<Track> {
    STATE.with_borrow(|s| {
        let charts = s.charts.iter().flat_map(|c| &c.shelves);
        s.releases
            .iter()
            .flatten()
            .chain(charts)
            .chain(&s.mood)
            .flat_map(|s| &s.items)
            .find_map(|i| match i {
                HomeItem::Track(t) if t.id.0 == id => Some(t.clone()),
                _ => None,
            })
    })
}

fn play_song(ctx: &Ctx, t: Track) {
    song_menu::remember(std::slice::from_ref(&t));
    ctx.send(Action::Play {
        tracks: vec![t],
        start: 0,
        radio: true,
    });
}

/// A mood or genre's page: its name at once, then its playlists (one call).
pub fn open_mood(ctx: &Rc<Ctx>, params: &str, title: &str) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<MoodData>();
    data.set_title(title.into());
    data.set_error("".into());
    data.set_shelves(ModelRc::default());
    data.set_loading(true);
    let params = params.to_string();
    ctx.load_for_page(
        move |source| async move { source.mood_playlists(&params).await },
        |ctx, ui, result| {
            let data = ui.global::<MoodData>();
            data.set_loading(false);
            match result {
                Ok(page) => {
                    if !page.title.is_empty() {
                        data.set_title(page.title.as_str().into());
                    }
                    data.set_shelves(shelf_rows(ctx, &page.shelves, PageKind::Mood));
                    STATE.with_borrow_mut(|s| s.mood = page.shelves);
                }
                Err(e) => data.set_error(content::error_text("mood", &e).into()),
            }
        },
    );
}

pub fn player_changed(_ctx: &Rc<Ctx>, _state: &PlayerState) {}

/// A new session (or none): what was loaded belonged to the old one.
pub fn account_changed(ctx: &Rc<Ctx>, _signed_in: bool) {
    STATE.with_borrow_mut(|s| {
        let session = s.session + 1;
        let artist_cover_gen = s.artist_cover_gen.wrapping_add(1);
        *s = State {
            session,
            artist_cover_gen,
            ..State::default()
        };
    });
    if let Page::Explore { tab } = ctx.current_page() {
        open(ctx, tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_ytm::Country;

    fn charts(country: Option<&str>) -> Charts {
        Charts {
            country: country.map(str::to_string),
            countries: ["IT", "ZZ", "AR"]
                .iter()
                .map(|c| Country {
                    code: c.to_string(),
                    name: c.to_string(),
                })
                .collect(),
            ..Charts::default()
        }
    }

    fn chart_playlist(author: Option<&str>) -> HomeShelf {
        HomeShelf {
            title: "Video charts".into(),
            strapline: None,
            items: vec![HomeItem::Playlist(featherplay_ytm::PlaylistSummary {
                id: featherplay_core::model::PlaylistId("PLx".into()),
                title: "Top 100".into(),
                author: author.map(str::to_string),
                count: None,
                views: None,
                avatar: None,
                thumbnail: None,
                owned: false,
            })],
        }
    }

    fn author(shelves: &[HomeShelf]) -> Option<String> {
        match &shelves[0].items[0] {
            HomeItem::Playlist(p) => p.author.clone(),
            _ => None,
        }
    }

    #[test]
    fn the_services_own_channels_are_not_named_on_cards_and_other_authors_stay() {
        // (author, shown)
        for (by, want) in [("YouTube Charts", None), ("Kocky Ka", Some("Kocky Ka"))] {
            let shown = unbranded(&[chart_playlist(Some(by))]);
            assert_eq!(author(&shown).as_deref(), want, "{by}");
        }
    }

    #[test]
    fn the_picker_marks_the_country_shown_or_none_the_menu_lacks() {
        // (country shown, marked row)
        for (shown, want) in [(Some("ZZ"), 1), (Some("FR"), -1), (None, -1)] {
            assert_eq!(country_index(&charts(shown)), want, "{shown:?}");
        }
    }
}
