//! Cover art: fetched with reqwest into an LRU disk cache in `{cache}/covers` (capped at
//! `DISK_CAP`), cropped to the shape it shows in (square, or 16:9 for video tiles) and resized
//! to the displayed size on tokio's blocking pool, and
//! handed to the UI thread as a `SharedPixelBuffer`. The UI thread never waits: a call
//! either answers from the in-memory cache at once or answers later.
//!
//! With `--fixtures`, covers come from the design-covers folder and nothing is fetched.
//!
//! A page's cards (`cards`) and its big single covers (`single`) belong to the page: while
//! it isn't shown (another page is, or the window is minimised or in the tray, `show`), they
//! are let go, and they're asked for again when it shows. A Home's cards decoded at 4K come
//! to 40 MB or more, and the models of the pages left behind kept them all for good
//! (2026-10-31: 210 MB private while playing minimised). Showing a page again answers from
//! the in-memory cache when its covers are still there, with nothing fetched or decoded again.
//! While the window shows nothing, that cache keeps the covers of the page it showed and
//! lets go of the rest, where emptying it had every cover decoded again on each show from the
//! tray (2026-11-08: 18 covers, 0.3-0.4 s of decode work). The page it showed keeps its cards'
//! covers too, so the first frame back draws them: they came back a few a frame and faded in
//! over blank tiles (2026-11-28). Past the hold for a quick restore (`let_go`), only the ones
//! on screen stay.
//!
//! A long list of cards (Home's shelves, Library's grids) asks for its covers as the cards
//! come near the view, and lets go of those far off (`NearCards`): it had every card's decoded
//! as the list came and kept them all, past this cache's cap.
//!
//! Cards get their covers a few a frame (`PACE_PER_TICK` every `PACE_TICK`), not all in the
//! frame they're ready: each one's first draw makes its layer, the art resampled to the card's
//! size (~0.7 ms at 4K), and a page shown again with its covers in memory drew them all in
//! its first frame (Explore, ~20 ms; measured 2026-11-01). They fade
//! in over their empty tiles as covers from the disk do, top shelf first.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use featherplay_controller::fixtures::Fixtures;
use sha2::{Digest, Sha256};
use slint::{
    Image, Model, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel,
};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use crate::busy::Busy;
use crate::ui::{CardItem, PageKind};

/// The disk cache's size limit; the least recently used files go first.
pub const DISK_CAP: u64 = 200 * 1024 * 1024;
/// Decoded images kept in memory, in bytes of RGBA.
const MEMORY_CAP: usize = 8 * 1024 * 1024;
/// Downloads at once.
const PARALLEL_FETCHES: usize = 6;
/// Covers read from the disk or decoded at once, on tokio's blocking pool (`off_thread`). The
/// pool makes a thread for each task that finds none idle and keeps it ten seconds, so a
/// page's covers asked for together made one each: in the 4K memory test, runs where ~95
/// came at once held ~9 MB more private memory to the end (their stacks, 2026-11-20).
const PARALLEL_DECODES: usize = 4;
static DECODING: Semaphore = Semaphore::const_new(PARALLEL_DECODES);
/// A cover bigger than this is refused.
const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Minimum age before a disk cache hit reopens the file to refresh its modified time.
const MTIME_REFRESH_INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);
/// Sizes requested from the image CDN; the smallest one that covers the display is used.
const BUCKETS: [u32; 4] = [120, 226, 544, 1200];
/// Card covers handed over each tick of the pacer, and the tick: a frame at 240 Hz.
const PACE_PER_TICK: usize = 2;
const PACE_TICK: Duration = Duration::from_millis(4);

/// URL, physical width and height, and how the picture is made to fit them.
type Key = (String, u32, u32, Shape);

/// How a cover is made to fit its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shape {
    /// The centre cropped to the size's shape (`decode`).
    Centre,
    /// The artist page's banner (`decode_banner`): cropped from the top, with the page's
    /// ground (`0xRRGGBB`) faded in towards the foot.
    Banner(u32),
}

/// The size of a `single` cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Single {
    /// Square, at this many logical pixels.
    Square(u32),
    /// The artist banner at this physical width and height, on this ground (`Shape::Banner`).
    Banner(u32, u32, u32),
}
/// Called with the cover, or `None` when it couldn't be loaded.
type Waiter = Box<dyn FnOnce(Option<Image>)>;

/// The UI thread's handle. Cheap to clone.
#[derive(Clone)]
pub struct Covers(Rc<Inner>);

struct Inner {
    rt: Handle,
    disk: Arc<DiskCache>,
    fixtures: Option<Arc<Fixtures>>,
    memory: RefCell<Memory>,
    waiting: RefCell<HashMap<Key, Vec<Waiter>>>,
    scale: Cell<f32>,
    /// The page on screen; `None` while the window shows nothing (minimised, in the tray).
    shown: Cell<Option<PageKind>>,
    /// The window has shown nothing long enough that the in-memory cache keeps nothing
    /// (`let_go`), until a page shows again.
    bare: Cell<bool>,
    /// The covers pages hold (`cards`, `single`).
    held: RefCell<Vec<Held>>,
    /// Card covers ready to show, in the order they came, and the timer handing them over.
    paced: RefCell<VecDeque<Box<dyn FnOnce()>>>,
    pacer: Timer,
    /// `later`: whether requests hold their fetch back now, the ones held, and the timer that
    /// starts them.
    holding: Cell<bool>,
    held_back: RefCell<Vec<(Key, Busy)>>,
    starter: Timer,
}

/// Covers a page holds, let go while it isn't shown.
struct Held {
    page: PageKind,
    what: Holder,
}

#[derive(Clone)]
enum Holder {
    /// A model of cards: each card's cover by its id.
    Cards {
        model: Weak<VecModel<CardItem>>,
        urls: HashMap<SharedString, String>,
        width: u32,
        height: u32,
    },
    /// One cover in a property (`slot` names it; a new one replaces the last). `current` tracks
    /// the image currently held in that property so visible GPU-backed single covers survive
    /// `show(None)` / `let_go` just like `Cards` covers, while off-page and off-screen singles
    /// are still released. `set` gets `None` when the cover couldn't be loaded.
    Single {
        slot: &'static str,
        url: String,
        size: Single,
        set: Rc<dyn Fn(Option<Image>)>,
        current: Rc<RefCell<Option<Image>>>,
    },
}

impl Covers {
    pub fn new(rt: Handle, cache_dir: PathBuf, fixtures: Option<Arc<Fixtures>>) -> Covers {
        Covers(Rc::new(Inner {
            rt,
            disk: Arc::new(DiskCache::new(cache_dir.join("covers"))),
            fixtures,
            memory: RefCell::new(Memory::default()),
            waiting: RefCell::new(HashMap::new()),
            scale: Cell::new(1.0),
            shown: Cell::new(Some(PageKind::Home)),
            bare: Cell::new(false),
            held: RefCell::new(Vec::new()),
            paced: RefCell::new(VecDeque::new()),
            pacer: Timer::default(),
            holding: Cell::new(false),
            held_back: RefCell::new(Vec::new()),
            starter: Timer::default(),
        }))
    }

    /// Runs `f`; the covers it asks for that aren't in memory start fetching and decoding a
    /// frame later. Home's next page lands in a frame of its own that way: its covers decoding
    /// on other threads while that frame rendered made the frame cost up to half as much again
    /// (shared cores and memory bandwidth; 2026-11-20).
    pub fn later<R>(&self, f: impl FnOnce() -> R) -> R {
        let was = self.0.holding.replace(true);
        let r = f();
        self.0.holding.set(was);
        r
    }

    /// `done`, run by the pacer: a few card covers a tick, in the order they're ready.
    fn paced(&self, done: impl FnOnce(Image) + 'static) -> impl FnOnce(Image) + 'static {
        let owner = Rc::downgrade(&self.0);
        move |img| {
            let Some(inner) = owner.upgrade() else { return };
            inner
                .paced
                .borrow_mut()
                .push_back(Box::new(move || done(img)));
            if !inner.pacer.running() {
                let owner = Rc::downgrade(&inner);
                // The first tick hands nothing over: it falls in the frame the cards were made
                // in (a page shown), which has the most to draw already.
                let mut first = true;
                inner.pacer.start(TimerMode::Repeated, PACE_TICK, move || {
                    if std::mem::take(&mut first) {
                        return;
                    }
                    let Some(inner) = owner.upgrade() else { return };
                    for _ in 0..PACE_PER_TICK {
                        // Popped before it runs: a cover's callback may queue another.
                        let next = inner.paced.borrow_mut().pop_front();
                        let Some(next) = next else { break };
                        next();
                        #[cfg(feature = "perf-harness")]
                        crate::perf::mark(crate::perf::Mark::CoverShown);
                    }
                    if inner.paced.borrow().is_empty() {
                        inner.pacer.stop();
                    }
                });
            }
        }
    }

    /// Whether the pacer still holds covers to hand over (the performance harness waits).
    #[cfg(feature = "perf-harness")]
    pub fn pacing(&self) -> bool {
        !self.0.paced.borrow().is_empty()
    }

    /// Hands every card cover the pacer still holds over at once: `--snapshot` renders the
    /// one frame after everything has arrived.
    pub fn flush(&self) {
        loop {
            let next = self.0.paced.borrow_mut().pop_front();
            let Some(next) = next else { break };
            next();
        }
        self.0.pacer.stop();
    }

    /// The page now on screen, or `None` when the window shows nothing. Every other page's
    /// covers are let go. With `None`, the in-memory cache keeps only those of the page that
    /// was shown, and that page keeps the ones its cards show that the cache keeps or the GPU
    /// has drawn (on screen; not a banner), so the window back on screen draws them in its
    /// first frame (`let_go` says how long). This one's covers that were let go are asked for
    /// again.
    pub fn show(&self, page: Option<PageKind>) {
        let before = self.0.shown.replace(page);
        let was_bare = if let Some(current) = page {
            let was_bare = self.0.bare.replace(false);
            let mut keep = self.keys_of(current);
            if let Some(b) = before {
                keep.extend(self.keys_of(b));
            }
            self.0.memory.borrow_mut().retain(&keep);
            crate::memory::compact_heaps();
            was_bare
        } else {
            let keep = before.map(|p| self.keys_of(p)).unwrap_or_default();
            self.0.memory.borrow_mut().retain(&keep);
            false
        };
        if before == page {
            return;
        }
        // Covers on their way to the page that went would be dropped when their turn came.
        self.0.paced.borrow_mut().clear();
        self.0.pacer.stop();
        // Dead models go; a refill below may add entries, so work on a copy of the list.
        let held: Vec<(PageKind, Holder)> = {
            let mut held = self.0.held.borrow_mut();
            held.retain(|h| h.what.alive());
            held.iter().map(|h| (h.page, h.what.clone())).collect()
        };
        // After a >30 s hide (`was_bare`), a GPU window kept its visible on-screen covers and only
        // refills clipped off-screen cards: deliver them directly as they decode without arming
        // the 4 ms pacer timer.
        let direct_offscreen = was_bare
            && page.is_some_and(|p| {
                held.iter()
                    .any(|(owner, what)| *owner == p && what.has_kept_cover())
            });
        let kept = if page.is_none() { before } else { None };
        for (owner, what) in held {
            if Some(owner) == page {
                what.refill(self, owner, false, direct_offscreen);
            } else if Some(owner) == kept && !what.is_banner() {
                what.release(&self.0, |cover, key| {
                    i_slint_renderer_skia::is_cover_on_gpu(cover)
                        || self.0.memory.borrow().items.contains_key(key)
                });
            } else {
                what.release(&self.0, |_, _| false);
            }
        }
    }

    /// The in-memory cache's keys of the covers `page` holds, kept while the window shows
    /// nothing.
    fn keys_of(&self, page: PageKind) -> HashSet<Key> {
        let held = self.0.held.borrow();
        let mut keys = HashSet::new();
        for h in held.iter().filter(|h| h.page == page && h.what.alive()) {
            match &h.what {
                Holder::Cards {
                    urls,
                    width,
                    height,
                    ..
                } => keys.extend(urls.values().map(|u| self.key(u, *width, *height))),
                // Not a banner: 7 to 10 MB at 4K, it's made again when the page shows (the
                // square photo it replaced was mostly gone from the memory by then too).
                Holder::Single {
                    size: Single::Banner(..),
                    ..
                } => {}
                Holder::Single { url, size, .. } => {
                    keys.insert(self.single_key(url, *size));
                }
            }
        }
        keys
    }

    /// The covers of `model`'s cards (`urls[i]` for row `i`), square at `px`, held by `page`:
    /// loaded now if it's on screen, else when it shows.
    pub fn cards(
        &self,
        page: PageKind,
        model: &Rc<VecModel<CardItem>>,
        urls: Vec<Option<String>>,
        px: u32,
    ) {
        self.cards_sized(page, model, urls, px, px);
    }

    /// As `cards`, for a sparse list of `(row_index, url)` pairs (e.g. newly scrolled-into-view
    /// cards): inspects only those rows instead of scanning the entire model.
    pub fn cards_indices(
        &self,
        page: PageKind,
        model: &Rc<VecModel<CardItem>>,
        items: Vec<(usize, String)>,
        px: u32,
    ) {
        self.cards_indices_sized(page, model, items, px, px);
    }

    /// As `cards`, 16:9 at `width` logical pixels wide (centre-cropped, so a 4:3 video
    /// thumbnail loses its letterbox): video tiles.
    pub fn cards_wide(
        &self,
        page: PageKind,
        model: &Rc<VecModel<CardItem>>,
        urls: Vec<Option<String>>,
        width: u32,
    ) {
        self.cards_sized(page, model, urls, width, wide_height(width));
    }

    fn cards_sized(
        &self,
        page: PageKind,
        model: &Rc<VecModel<CardItem>>,
        urls: Vec<Option<String>>,
        width: u32,
        height: u32,
    ) {
        let items: Vec<(usize, String)> = urls
            .into_iter()
            .enumerate()
            .filter_map(|(i, url)| Some((i, url?)))
            .collect();
        self.cards_indices_sized(page, model, items, width, height);
    }

    pub(crate) fn cards_indices_sized(
        &self,
        page: PageKind,
        model: &Rc<VecModel<CardItem>>,
        items: Vec<(usize, String)>,
        width: u32,
        height: u32,
    ) {
        let mut asked: HashMap<SharedString, String> = HashMap::with_capacity(items.len());
        let mut rows_to_load: Vec<(usize, CardItem, String)> = Vec::with_capacity(items.len());
        for (i, url) in items {
            if let Some(row) = model.row_data(i) {
                asked.insert(row.id.clone(), url.clone());
                rows_to_load.push((i, row, url));
            }
        }
        if asked.is_empty() {
            return;
        }
        {
            let mut held = self.0.held.borrow_mut();
            held.retain(|h| h.what.alive());
            // More cards for a model already held (a list updated in place) join its entry.
            let same = held.iter_mut().find(|h| {
                matches!(&h.what, Holder::Cards { model: m, width: w, height: ht, .. }
                    if m.as_ptr() == Rc::as_ptr(model) && *w == width && *ht == height)
            });
            match same {
                Some(Held {
                    what: Holder::Cards { urls, .. },
                    ..
                }) => urls.extend(asked),
                _ => held.push(Held {
                    page,
                    what: Holder::Cards {
                        model: Rc::downgrade(model),
                        urls: asked,
                        width,
                        height,
                    },
                }),
            }
        }
        if self.0.shown.get() == Some(page) {
            let weak_model = Rc::downgrade(model);
            for (i, row, url) in rows_to_load {
                if row.cover.size().width > 0 {
                    continue;
                }
                self.load_card_row(page, &weak_model, i, row.id, &url, width, height, false);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn load_card_row(
        &self,
        page: PageKind,
        model: &Weak<VecModel<CardItem>>,
        row_index: usize,
        id: SharedString,
        url: &str,
        width: u32,
        height: u32,
        direct: bool,
    ) {
        let weak = model.clone();
        let owner = Rc::downgrade(&self.0);
        let (size, key) = ((width, height), self.key(url, width, height));
        let apply = move |img| {
            let Some(rows) = weak.upgrade() else { return };
            let Some(inner) = owner.upgrade() else { return };
            if inner.shown.get() != Some(page) {
                return;
            }
            // Resized or rescaled since: the cards wait for their covers at the new size. Let
            // go of since (`forget_cards`): the card stays empty.
            if !inner.wants(weak.as_ptr(), size, &id) || inner.key(&key.0, size.0, size.1) != key {
                inner.memory.borrow_mut().remove(&key);
                return;
            }
            // The row is still the card the cover was asked for.
            if let Some(mut row) = rows.row_data(row_index)
                && row.id == id
            {
                row.cover = img;
                rows.set_row_data(row_index, row);
            }
        };
        if direct {
            self.load_sized(url, width, height, move |img| {
                apply(img);
                #[cfg(feature = "perf-harness")]
                crate::perf::mark(crate::perf::Mark::CoverShown);
            });
        } else {
            let done = self.paced(apply);
            self.load_sized(url, width, height, done);
        }
    }

    /// `model`'s cards (held by `cards`) now show at `px`: their covers are decoded again at
    /// that size, off the UI thread as always, each one shown scaled until its new one
    /// replaces it, so none goes blank. The old size's leave the in-memory cache. Nothing
    /// happens at the size they're held at.
    pub fn resize_cards(&self, model: &Rc<VecModel<CardItem>>, px: u32) {
        let found = self
            .0
            .held
            .borrow_mut()
            .iter_mut()
            .find_map(|h| match &mut h.what {
                Holder::Cards {
                    model: m,
                    width,
                    height,
                    ..
                } if m.as_ptr() == Rc::as_ptr(model) => {
                    let old = (*width, *height);
                    (*width, *height) = (px, px);
                    Some((h.page, h.what.clone(), old))
                }
                _ => None,
            });
        let Some((page, what, (width, height))) = found else {
            return;
        };
        if (width, height) == (px, px) {
            return;
        }
        if let Holder::Cards { urls, .. } = &what {
            let mut memory = self.0.memory.borrow_mut();
            for url in urls.values() {
                memory.remove(&self.key(url, width, height));
            }
        }
        if self.0.shown.get() == Some(page) {
            what.refill(self, page, true, false);
        }
    }

    /// Rows `rows` of `model` (held by `cards`) no longer want their covers: each card's goes
    /// (its place empty) and isn't asked for again when the page shows again, nor handed over
    /// if it's on its way. The in-memory cache keeps it as it keeps any other, so a card asked
    /// for again soon (`cards_indices`) has it at once.
    pub fn forget_cards(
        &self,
        model: &Rc<VecModel<CardItem>>,
        rows: impl IntoIterator<Item = usize>,
    ) {
        let mut held = self.0.held.borrow_mut();
        let Some(urls) = held.iter_mut().find_map(|h| match &mut h.what {
            Holder::Cards { model: m, urls, .. } if m.as_ptr() == Rc::as_ptr(model) => Some(urls),
            _ => None,
        }) else {
            return;
        };
        let mut emptied = Vec::new();
        for i in rows {
            let Some(mut row) = model.row_data(i) else {
                continue;
            };
            urls.remove(&row.id);
            if row.cover.size().width > 0 {
                row.cover = Image::default();
                emptied.push((i, row));
            }
        }
        // Set once the list is let go: a card set may run a model listener that reads it.
        drop(held);
        for (i, row) in emptied {
            model.set_row_data(i, row);
        }
    }

    /// One cover, square at `px`, for a property of `page` (`slot` names it): `set` gets it
    /// now if the page is on screen, else when it shows, and an empty image when it's let go.
    /// `set` should check it's still wanted, as a `load` callback does.
    pub fn single(
        &self,
        page: PageKind,
        slot: &'static str,
        url: &str,
        px: u32,
        set: impl Fn(Image) + 'static,
    ) {
        self.try_single(page, slot, url, px, move |img| {
            if let Some(img) = img {
                set(img);
            }
        });
    }

    /// As `single`, but `set` also hears of a failure, with `None` (asked again when the page
    /// shows again).
    pub fn try_single(
        &self,
        page: PageKind,
        slot: &'static str,
        url: &str,
        px: u32,
        set: impl Fn(Option<Image>) + 'static,
    ) {
        self.hold_single(page, slot, url, Single::Square(px), Rc::new(set));
    }

    /// The artist page's banner for `page` (`slot` names it), held as `single` holds a cover:
    /// the photo at `url` cropped from the top to `width`×`height` physical pixels, with the
    /// page's `ground` (`0xRRGGBB`) faded in towards the foot, so the page draws it as it is,
    /// opaque, without scaling it or blending a gradient over it in every frame. A banner at
    /// another size or on another ground replaces the last one, which the memory lets go.
    pub fn banner(
        &self,
        page: PageKind,
        slot: &'static str,
        url: &str,
        (width, height): (u32, u32),
        ground: u32,
        set: impl Fn(Image) + 'static,
    ) {
        let size = Single::Banner(width.max(1), height.max(1), ground & 0xFF_FF_FF);
        let set = move |img: Option<Image>| {
            if let Some(img) = img {
                set(img);
            }
        };
        self.hold_single(page, slot, url, size, Rc::new(set));
    }

    fn hold_single(
        &self,
        page: PageKind,
        slot: &'static str,
        url: &str,
        size: Single,
        set: Rc<dyn Fn(Option<Image>)>,
    ) {
        let what = Holder::Single {
            slot,
            url: url.to_string(),
            size,
            set,
            current: Rc::new(RefCell::new(None)),
        };
        let replaced = {
            let mut held = self.0.held.borrow_mut();
            let at = held.iter().position(|h| {
                h.page == page && matches!(&h.what, Holder::Single { slot: s, .. } if *s == slot)
            });
            let old = at.map(|i| held.remove(i));
            held.push(Held {
                page,
                what: what.clone(),
            });
            old
        };
        // A banner is its page's alone: the one it replaces leaves the memory too (a resize
        // would otherwise leave a few behind, 7 MB or more each).
        if let Some(Held {
            what:
                Holder::Single {
                    url: old_url,
                    size: old @ Single::Banner(..),
                    ..
                },
            ..
        }) = replaced
            && (old_url.as_str(), old) != (url, size)
        {
            let key = self.single_key(&old_url, old);
            self.0.memory.borrow_mut().remove(&key);
        }
        if self.0.shown.get() == Some(page) {
            what.refill(self, page, false, false);
        }
    }

    /// The window still shows nothing (`show(None)`) a while on: the in-memory cache lets go of
    /// the covers it kept for the restore, and keeps none that arrive until a page shows
    /// again. The page that was shown keeps its cards' covers the GPU has drawn (on screen:
    /// read back into pixels as the GPU's surface goes, they're drawn in the first frame back;
    /// on a big Home at 2970x1836, 6 MB of the 24 it kept until then) and its single covers;
    /// its other cards' go (in software, all of them), asked for again as it shows.
    pub fn let_go(&self) {
        if self.0.shown.get().is_some() {
            return;
        }
        self.0.bare.set(true);
        self.0.memory.borrow_mut().retain(&HashSet::new());
        // Drop the in-memory cover disk-cache directory index (~500 KB and thousands of small
        // heap strings at a full cache); reads never consult it, and writes rescan lazily.
        self.0.disk.clear_index();
        let held: Vec<Holder> = self
            .0
            .held
            .borrow()
            .iter()
            .map(|h| h.what.clone())
            .collect();
        for what in held {
            what.release(&self.0, |cover, _| {
                i_slint_renderer_skia::is_cover_on_gpu(cover)
            });
        }
    }

    /// The GPU's context went before the textures of some covers could be read back (a lost
    /// device; the renderer's change 40): those draw nothing. They leave the in-memory cache,
    /// and the shown page's covers are asked for again (decoded off the UI thread, as on a
    /// new scale). Returns whether any was lost: the covers held outside pages are then asked
    /// for again too.
    pub fn lost(&self) -> bool {
        if !i_slint_renderer_skia::covers_lost() {
            return false;
        }
        {
            let mut memory = self.0.memory.borrow_mut();
            memory
                .items
                .retain(|_, (img, _, _)| !i_slint_renderer_skia::is_lost_cover(img));
            memory.bytes = memory.items.values().map(|(_, _, bytes)| bytes).sum();
        }
        self.ask_again();
        true
    }

    /// Every cover the shown page holds is asked for again, each shown as it is until its
    /// new one replaces it.
    fn ask_again(&self) {
        let Some(page) = self.0.shown.get() else {
            return;
        };
        let held: Vec<Holder> = self
            .0
            .held
            .borrow()
            .iter()
            .filter(|h| h.page == page && h.what.alive())
            .map(|h| h.what.clone())
            .collect();
        for what in held {
            what.refill(self, page, true, false);
        }
    }

    /// Bytes of decoded covers in the in-memory cache.
    pub fn cached_bytes(&self) -> usize {
        self.0.memory.borrow().bytes
    }

    /// Returns the largest square cover already decoded in memory for `url` (for example a row
    /// or bar thumbnail), without starting a download or decode.
    pub fn cached_largest(&self, url: &str) -> Option<Image> {
        self.0.memory.borrow().largest_square(url)
    }

    /// The window's scale factor: covers are decoded at physical size. A new one (the
    /// window's first, when pages were made before the window was, or another screen's) has
    /// the covers pages hold decoded again at it, off the UI thread as always, each shown at
    /// the old one until its new one replaces it; the old scale's leave the in-memory cache.
    /// A start whose Home came from the disk before the window was made had its cards decoded
    /// at 1.0 and drawn blurred at 150 % until Home was left and shown again. Returns whether
    /// it's a new scale: the covers held outside pages are then asked for again
    /// (`Ctx::set_scale`).
    pub fn set_scale(&self, scale: f32) -> bool {
        if !scale.is_finite() || scale <= 0.0 || self.0.scale.get() == scale {
            return false;
        }
        let mut pages: Vec<PageKind> = Vec::new();
        for h in self.0.held.borrow().iter() {
            if !pages.contains(&h.page) {
                pages.push(h.page);
            }
        }
        let old: Vec<Key> = pages.into_iter().flat_map(|p| self.keys_of(p)).collect();
        self.0.scale.set(scale);
        {
            let mut memory = self.0.memory.borrow_mut();
            for key in &old {
                memory.remove(key);
            }
        }
        self.ask_again();
        true
    }

    /// Calls `done` with the cover, square (centre-cropped) at `px` logical pixels: at once
    /// from memory, or later on the UI thread. Nothing is called if it can't be loaded.
    pub fn load(&self, url: &str, px: u32, done: impl FnOnce(Image) + 'static) {
        self.load_sized(url, px, px, done);
    }

    /// As `load`, but `done` also hears of a failure, with `None` (an empty `url` included).
    pub fn try_load(&self, url: &str, px: u32, done: impl FnOnce(Option<Image>) + 'static) {
        self.request(url, px, px, Box::new(done));
    }

    fn load_sized(&self, url: &str, width: u32, height: u32, done: impl FnOnce(Image) + 'static) {
        self.request(url, width, height, only_found(done));
    }

    /// The in-memory cache's key for `url` at `width`×`height` logical pixels.
    fn key(&self, url: &str, width: u32, height: u32) -> Key {
        self.0.key(url, width, height)
    }

    /// The in-memory cache's key for a `single` cover.
    fn single_key(&self, url: &str, size: Single) -> Key {
        self.0.single_key(url, size)
    }

    /// A `single` cover, as `try_load` gives one.
    fn load_single(&self, url: &str, size: Single, done: Waiter) {
        match size {
            Single::Square(px) => self.request(url, px, px, done),
            Single::Banner(..) if !url.is_empty() => {
                self.request_key(self.single_key(url, size), done);
            }
            Single::Banner(..) => done(None),
        }
    }

    /// Boxed, as `request_key` is: compiled once rather than for each kind of `done`.
    fn request(&self, url: &str, width: u32, height: u32, done: Waiter) {
        if url.is_empty() || width == 0 || height == 0 {
            done(None);
            return;
        }
        self.request_key(self.key(url, width, height), done);
    }

    fn request_key(&self, key: Key, done: Waiter) {
        let cached = self.0.memory.borrow_mut().get(&key);
        if let Some(img) = cached {
            done(Some(img));
            return;
        }
        {
            let mut waiting = self.0.waiting.borrow_mut();
            if let Some(list) = waiting.get_mut(&key) {
                list.push(done);
                return;
            }
            waiting.insert(key.clone(), vec![done]);
        }
        let busy = Busy::start();
        if self.0.holding.get() {
            self.0.held_back.borrow_mut().push((key, busy));
            if !self.0.starter.running() {
                let owner = Rc::downgrade(&self.0);
                // Two ticks: the first may come before the frame that draws `f`'s changes (the
                // offscreen tests run the timers before they render), the second after it.
                let mut first = true;
                self.0
                    .starter
                    .start(TimerMode::Repeated, Duration::ZERO, move || {
                        if std::mem::take(&mut first) {
                            return;
                        }
                        let Some(inner) = owner.upgrade() else { return };
                        inner.starter.stop();
                        let held = std::mem::take(&mut *inner.held_back.borrow_mut());
                        let this = Covers(inner);
                        for (key, busy) in held {
                            this.start(key, busy);
                        }
                    });
            }
            return;
        }
        self.start(key, busy);
    }

    /// Fetches and decodes `key` off the UI thread; its waiters hear of it when it's done.
    fn start(&self, key: Key, busy: Busy) {
        let task = featherplay_controller::task::spawn_on(
            &self.0.rt,
            fetch(
                self.0.disk.clone(),
                self.0.fixtures.clone(),
                key.0.clone(),
                key.1,
                key.2,
                key.3,
            ),
        );
        let this = self.clone();
        let stuck = key.clone();
        let spawned = crate::app::spawn_local(async move {
            let result = task.await.unwrap_or_else(|e| Err(format!("task: {e}")));
            this.finish(key, result);
            drop(busy);
        });
        if let Err(e) = spawned {
            log!("covers: {e}");
            // Nothing will finish it: its callers hear it failed.
            self.finish(stuck, Err(e.to_string()));
        }
    }

    /// Loads `urls[i]` into row `i` of `model` with `set`, square at `px`. Replace the model
    /// rather than reorder it while covers load: a late cover goes to the row it was asked for.
    pub fn fill<T, F>(&self, model: &Rc<VecModel<T>>, urls: Vec<Option<String>>, px: u32, set: F)
    where
        T: Clone + 'static,
        F: Fn(&mut T, Image) + Clone + 'static,
    {
        self.fill_sized(model, urls, px, px, set);
    }

    fn fill_sized<T, F>(
        &self,
        model: &Rc<VecModel<T>>,
        urls: Vec<Option<String>>,
        width: u32,
        height: u32,
        set: F,
    ) where
        T: Clone + 'static,
        F: Fn(&mut T, Image) + Clone + 'static,
    {
        for (i, url) in urls.into_iter().enumerate() {
            let Some(url) = url else { continue };
            let weak = Rc::downgrade(model);
            let set = set.clone();
            self.load_sized(&url, width, height, move |img| {
                let Some(model) = weak.upgrade() else { return };
                if let Some(mut row) = model.row_data(i) {
                    set(&mut row, img);
                    model.set_row_data(i, row);
                }
            });
        }
    }

    fn finish(&self, key: Key, result: Result<SharedPixelBuffer<Rgba8Pixel>, String>) {
        let waiters = self.0.waiting.borrow_mut().remove(&key).unwrap_or_default();
        match result {
            Ok(buffer) => {
                // Kept once, as a texture, while the window draws on the GPU (the renderer's
                // change 40).
                let img = i_slint_renderer_skia::cover_image(buffer);
                if !self.0.bare.get() {
                    self.0.memory.borrow_mut().put(key, img.clone());
                }
                for done in waiters {
                    done(Some(img.clone()));
                }
                #[cfg(feature = "perf-harness")]
                crate::perf::mark(crate::perf::Mark::Cover);
            }
            Err(e) => {
                // Fixtures: most video thumbnails were never downloaded; that's expected.
                if self.0.fixtures.is_none() {
                    log!("cover {}: {e}", short(&key.0));
                }
                for done in waiters {
                    done(None);
                }
            }
        }
    }
}

impl Inner {
    /// `Covers::key`.
    fn key(&self, url: &str, width: u32, height: u32) -> Key {
        let phys = |px: u32| ((px as f32) * self.scale.get()).round().max(1.0) as u32;
        (url.to_string(), phys(width), phys(height), Shape::Centre)
    }

    /// `Covers::single_key`.
    fn single_key(&self, url: &str, size: Single) -> Key {
        match size {
            Single::Square(px) => self.key(url, px, px),
            Single::Banner(width, height, ground) => {
                (url.to_string(), width, height, Shape::Banner(ground))
            }
        }
    }

    /// Whether the card `id` of `model` is held at `size` (logical pixels).
    fn wants(&self, model: *const VecModel<CardItem>, size: (u32, u32), id: &SharedString) -> bool {
        self.held.borrow().iter().any(|h| {
            matches!(&h.what, Holder::Cards { model: m, width, height, urls }
                if m.as_ptr() == model && (*width, *height) == size && urls.contains_key(id))
        })
    }
}

impl Holder {
    fn alive(&self) -> bool {
        match self {
            Holder::Cards { model, .. } => model.strong_count() > 0,
            Holder::Single { .. } => true,
        }
    }

    /// An artist page's banner, too big to keep while the window shows nothing.
    fn is_banner(&self) -> bool {
        matches!(
            self,
            Holder::Single {
                size: Single::Banner(..),
                ..
            }
        )
    }

    /// Whether this holder already keeps at least one cover (e.g. visible GPU-drawn covers kept
    /// across `let_go`).
    fn has_kept_cover(&self) -> bool {
        match self {
            Holder::Cards { model, .. } => model.upgrade().is_some_and(|rows| {
                (0..rows.row_count())
                    .any(|i| rows.row_data(i).is_some_and(|r| r.cover.size().width > 0))
            }),
            Holder::Single { current, .. } => current
                .borrow()
                .as_ref()
                .is_some_and(|img| img.size().width > 0),
        }
    }

    /// Lets the covers go, except those `keep` says to keep (given the cover and its key): cards
    /// keep their places empty, and single covers are cleared when not kept.
    fn release(&self, inner: &Inner, keep: impl Fn(&Image, &Key) -> bool) {
        match self {
            Holder::Cards {
                model,
                urls,
                width,
                height,
            } => {
                let Some(model) = model.upgrade() else { return };
                for i in 0..model.row_count() {
                    if let Some(mut row) = model.row_data(i)
                        && row.cover.size().width > 0
                        && let Some(url) = urls.get(&row.id)
                        && !keep(&row.cover, &inner.key(url, *width, *height))
                    {
                        row.cover = Image::default();
                        model.set_row_data(i, row);
                    }
                }
            }
            Holder::Single {
                url,
                size,
                set,
                current,
                ..
            } => {
                let should_keep = current.borrow().as_ref().is_some_and(|img| {
                    img.size().width > 0 && keep(img, &inner.single_key(url, *size))
                });
                if !should_keep {
                    *current.borrow_mut() = None;
                    set(Some(Image::default()));
                }
            }
        }
    }

    /// Asks again for the covers `release` let go (or that were never loaded), or with
    /// `again` for every cover (`Covers::resize_cards`, `Covers::ask_again`); an answer that
    /// comes after the page has gone again, or for a size the covers no longer show at, is
    /// dropped. When `direct` is true (off-screen refill after a GPU restore whose visible covers
    /// are already shown), covers are applied directly as they decode instead of going through
    /// the 4 ms pacer.
    fn refill(&self, covers: &Covers, page: PageKind, again: bool, direct: bool) {
        let owner = Rc::downgrade(&covers.0);
        let showing = move || {
            owner
                .upgrade()
                .is_some_and(|inner| inner.shown.get() == Some(page))
        };
        match self {
            Holder::Cards {
                model,
                urls,
                width,
                height,
            } => {
                let Some(rows) = model.upgrade() else { return };
                for i in 0..rows.row_count() {
                    let Some(row) = rows.row_data(i) else {
                        continue;
                    };
                    let Some(url) = urls.get(&row.id) else {
                        continue;
                    };
                    if row.cover.size().width > 0 && !again {
                        continue;
                    }
                    covers.load_card_row(page, model, i, row.id, url, *width, *height, direct);
                }
            }
            Holder::Single {
                url,
                size,
                set,
                current,
                ..
            } => {
                if !again
                    && current
                        .borrow()
                        .as_ref()
                        .is_some_and(|img| img.size().width > 0)
                {
                    return;
                }
                let set = set.clone();
                let current_slot = current.clone();
                let (owner, key) = (Rc::downgrade(&covers.0), covers.single_key(url, *size));
                let size = *size;
                let done = move |img: Option<Image>| {
                    // Rescaled since: the one at the new scale is on its way.
                    let current_scale = owner
                        .upgrade()
                        .is_some_and(|i| i.single_key(&key.0, size) == key);
                    if showing() && current_scale {
                        // A failure leaves nothing held: the page showing again asks again.
                        if let Some(img) = &img {
                            *current_slot.borrow_mut() = Some(img.clone());
                        }
                        set(img);
                    }
                };
                covers.load_single(url, size, Box::new(done));
            }
        }
    }
}

/// `done` as a waiter, called only with a cover.
fn only_found(done: impl FnOnce(Image) + 'static) -> Waiter {
    Box::new(move |img| {
        if let Some(img) = img {
            done(img);
        }
    })
}

/// The URL without its query and size suffix, for the log.
fn short(url: &str) -> &str {
    let end = url.find(['=', '?']).unwrap_or(url.len());
    let start = end.saturating_sub(24);
    url.get(start..end).unwrap_or(url)
}

async fn fetch(
    disk: Arc<DiskCache>,
    fixtures: Option<Arc<Fixtures>>,
    url: String,
    width: u32,
    height: u32,
    shape: Shape,
) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    if let Some(f) = fixtures {
        let path = f
            .cover_file(&url)
            .ok_or("not among the design covers")?
            .to_path_buf();
        return off_thread(move || {
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            decode_timed(&bytes, width, height, shape)
        })
        .await?;
    }
    let sized = sized_url(&url, bucket(width.max(height)));
    let name = file_name(&sized);
    let cache = disk.clone();
    let key = name.clone();
    let hit = off_thread(move || {
        let Some(bytes) = cache.read(&key) else {
            return Ok(None);
        };
        decode_timed(&bytes, width, height, shape).map(Some)
    })
    .await??;
    if let Some(decoded) = hit {
        return Ok(decoded);
    }
    let bytes = disk.download(&name, &sized).await?;
    off_thread(move || decode_timed(&bytes, width, height, shape)).await?
}

fn decode_timed(
    bytes: &[u8],
    width: u32,
    height: u32,
    shape: Shape,
) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    #[cfg(feature = "perf-harness")]
    let started = std::time::Instant::now();
    let decoded = match shape {
        Shape::Centre => decode(bytes, width, height),
        Shape::Banner(ground) => decode_banner(bytes, width, height, ground),
    };
    #[cfg(feature = "perf-harness")]
    crate::perf::decoded(started.elapsed().as_secs_f64() * 1000.0);
    decoded
}

/// `work` on tokio's blocking pool, at most `PARALLEL_DECODES` at once.
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let _permit = DECODING.acquire().await.map_err(|e| e.to_string())?;
    featherplay_controller::task::blocking(work)
        .await
        .map_err(|e| e.to_string())
}

/// Decodes, crops the centre to `width`:`height` and resizes to `width`×`height`. A 4:3
/// video thumbnail letterboxed around a 16:9 picture (YouTube's `hqdefault` and
/// `sddefault`, which some playlists show) is cropped from the picture, not the bands, so a
/// square cover shows no black bars.
fn decode(bytes: &[u8], width: u32, height: u32) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    #[cfg(feature = "perf-harness")]
    let started = std::time::Instant::now();
    let img = image::load_from_memory(bytes).map_err(|e| format!("decode: {e}"))?;
    #[cfg(feature = "perf-harness")]
    crate::perf::decoded_alone(started.elapsed().as_secs_f64() * 1000.0);
    // A JPEG is RGB: read as it is, not copied to RGBA first.
    match img {
        image::DynamicImage::ImageRgb8(img) => fit(&img, width, height),
        img => fit(&img.into_rgba8(), width, height),
    }
}

/// `decode`'s crop and resize of the decoded image.
fn fit<P: image::Pixel<Subpixel = u8> + 'static>(
    img: &resize::Source<P>,
    width: u32,
    height: u32,
) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    let band = letterbox(img);
    let (iw, ih) = (u64::from(img.width()), u64::from(img.height() - 2 * band));
    let (w, h) = (u64::from(width), u64::from(height));
    // The largest centred rectangle of the wanted shape, inside the bands.
    let (cw, ch) = if iw * h > ih * w {
        (ih * w / h, ih)
    } else {
        (iw, iw * h / w)
    };
    if cw == 0 || ch == 0 {
        return Err("empty image".into());
    }
    let (cw, ch) = (cw as u32, ch as u32);
    let x = (img.width() - cw) / 2;
    let y = (img.height() - ch) / 2;
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    if (cw, ch) == (width, height) {
        // The crop's rows, copied straight into the buffer the UI gets.
        let c = usize::from(P::CHANNEL_COUNT);
        let (stride, row) = (img.width() as usize * c, cw as usize * c);
        let rows = out.make_mut_bytes().chunks_exact_mut(cw as usize * 4);
        for (i, o) in rows.enumerate() {
            let at = (y as usize + i) * stride + x as usize * c;
            resize::to_rgba(&img.as_raw()[at..at + row], c, o);
        }
        return Ok(out);
    }
    // Resized from the crop in place, straight into the buffer the UI gets: a copy of the
    // crop would be a whole image more (a 1,200 px cover's is 5.8 MB).
    resize::catmull_rom_into(img, (x, y, cw, ch), width, height, out.make_mut_bytes());
    Ok(out)
}

/// The artist page's banner, `width`×`height`: the photo scaled to cover it, centred across
/// and cropped from the top (as the page's `image-fit: cover` with `vertical-alignment: top`
/// showed it), then `ground` (`0xRRGGBB`) faded in down its height as the page's gradient
/// did (`banner_fade`). Opaque.
fn decode_banner(
    bytes: &[u8],
    width: u32,
    height: u32,
    ground: u32,
) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("decode: {e}"))?;
    let mut out = match img {
        image::DynamicImage::ImageRgb8(img) => fit_banner(&img, width, height)?,
        img => fit_banner(&img.into_rgba8(), width, height)?,
    };
    let pixels = out.make_mut_bytes();
    let g = [(ground >> 16) & 0xFF, (ground >> 8) & 0xFF, ground & 0xFF].map(|c| c as f32);
    for (y, row) in pixels.chunks_exact_mut(width as usize * 4).enumerate() {
        let a = banner_fade((y as f32 + 0.5) / height as f32);
        let inv = 1.0 - a;
        let lut: [[u8; 256]; 3] = std::array::from_fn(|ch| {
            let ga = g[ch] * a;
            std::array::from_fn(|v| (v as f32 * inv + ga).round() as u8)
        });
        for px in row.as_chunks_mut::<4>().0 {
            px[0] = lut[0][px[0] as usize];
            px[1] = lut[1][px[1] as usize];
            px[2] = lut[2][px[2] as usize];
            px[3] = 255;
        }
    }
    Ok(out)
}

/// `decode_banner`'s photo scaled to cover `width`×`height`, centred across, from the top.
fn fit_banner<P: image::Pixel<Subpixel = u8> + 'static>(
    img: &resize::Source<P>,
    width: u32,
    height: u32,
) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    let (iw, ih) = (u64::from(img.width()), u64::from(img.height()));
    let (w, h) = (u64::from(width), u64::from(height));
    // The largest rectangle of the banner's shape, centred across, from the top.
    let (cw, ch) = if iw * h > ih * w {
        (ih * w / h, ih)
    } else {
        (iw, iw * h / w)
    };
    if cw == 0 || ch == 0 {
        return Err("empty image".into());
    }
    let (cw, ch) = (cw as u32, ch as u32);
    let x = (img.width() - cw) / 2;
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    resize::catmull_rom_into(img, (x, 0, cw, ch), width, height, out.make_mut_bytes());
    Ok(out)
}

/// How much of the ground covers the banner at `t` of its height (0 at the top, 1 at the
/// foot): the artist page's gradient, linear between its stops.
fn banner_fade(t: f32) -> f32 {
    const STOPS: [(f32, f32); 4] = [(0.0, 0.0), (0.3, 0.1), (0.65, 0.7), (1.0, 1.0)];
    let t = t.clamp(0.0, 1.0);
    STOPS.windows(2).find(|w| t <= w[1].0).map_or(1.0, |w| {
        let ((t0, a0), (t1, a1)) = (w[0], w[1]);
        a0 + (a1 - a0) * (t - t0) / (t1 - t0)
    })
}

/// The rows of black above (and as many below) a 16:9 picture in a 4:3 image, or 0 when the
/// image isn't one: both bands, an eighth of the height each, are all but black.
fn letterbox<P: image::Pixel<Subpixel = u8> + 'static>(img: &resize::Source<P>) -> u32 {
    let (w, h) = (img.width(), img.height());
    if w == 0 || u64::from(w) * 3 != u64::from(h) * 4 {
        return 0;
    }
    let band = h / 8;
    let dark = |y: u32| {
        (0..w)
            .step_by(4)
            .all(|x| img.get_pixel(x, y).channels()[..3].iter().all(|&c| c < 24))
    };
    let rows = (0..band).chain(h - band..h);
    if band > 0 && rows.step_by(2).all(dark) {
        band
    } else {
        0
    }
}

/// The height of a 16:9 picture `width` wide.
pub(crate) fn wide_height(width: u32) -> u32 {
    ((f64::from(width) * 9.0 / 16.0).round() as u32).max(1)
}

fn bucket(px: u32) -> u32 {
    BUCKETS
        .into_iter()
        .find(|&b| b >= px)
        .unwrap_or(BUCKETS[BUCKETS.len() - 1])
}

/// Asks the image CDN for `size` pixels: `…=w544-h544-l90-rj` becomes `…=w{size}-h{size}-l90-rj`.
/// URLs without size parameters (video thumbnails) are left alone.
pub fn sized_url(url: &str, size: u32) -> String {
    let Some((base, params)) = url.rsplit_once('=') else {
        return url.to_string();
    };
    if base.contains('?')
        || (!base.contains("googleusercontent.com") && !base.contains("ggpht.com"))
    {
        return url.to_string();
    }
    let is_dim = |p: &str, c: char| {
        p.strip_prefix(c)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut sized = false;
    let parts: Vec<String> = params
        .split('-')
        .map(|p| {
            if is_dim(p, 'w') {
                sized = true;
                format!("w{size}")
            } else if is_dim(p, 'h') {
                sized = true;
                format!("h{size}")
            } else if is_dim(p, 's') {
                sized = true;
                format!("s{size}")
            } else {
                p.to_string()
            }
        })
        .collect();
    if sized {
        format!("{base}={}", parts.join("-"))
    } else {
        url.to_string()
    }
}

/// Decoded covers by (url, physical size), least recently used out first.
#[derive(Default)]
struct Memory {
    items: HashMap<Key, (Image, u64, usize)>,
    bytes: usize,
    tick: u64,
}

impl Memory {
    /// Lets go of every cover but those `keep` names.
    fn retain(&mut self, keep: &HashSet<Key>) {
        self.items.retain(|key, _| keep.contains(key));
        self.bytes = self.items.values().map(|(_, _, bytes)| bytes).sum();
    }

    fn get(&mut self, key: &Key) -> Option<Image> {
        self.tick += 1;
        let tick = self.tick;
        self.items.get_mut(key).map(|(img, used, _)| {
            *used = tick;
            img.clone()
        })
    }

    fn largest_square(&self, url: &str) -> Option<Image> {
        if url.is_empty() {
            return None;
        }
        self.items
            .iter()
            .filter(|((u, w, h, shape), _)| u == url && *w == *h && *shape == Shape::Centre)
            .max_by_key(|((_, w, _, _), _)| *w)
            .map(|(_, (img, _, _))| img.clone())
    }

    fn remove(&mut self, key: &Key) {
        if let Some((_, _, bytes)) = self.items.remove(key) {
            self.bytes -= bytes;
        }
    }

    fn put(&mut self, key: Key, img: Image) {
        let size = img.size();
        let bytes = (size.width * size.height * 4) as usize;
        self.tick += 1;
        if let Some((_, _, old)) = self.items.insert(key, (img, self.tick, bytes)) {
            self.bytes -= old;
        }
        self.bytes += bytes;
        while self.bytes > MEMORY_CAP && self.items.len() > 1 {
            let Some(oldest) = self
                .items
                .iter()
                .min_by_key(|(_, (_, used, _))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.remove(&oldest);
        }
    }
}

type DownloadResult = Result<Arc<[u8]>, String>;
type InFlightReceiver = tokio::sync::watch::Receiver<Option<DownloadResult>>;

/// Downloaded files, named by the SHA-256 of their URL. A hit refreshes the file's
/// modified time (throttled to `MTIME_REFRESH_INTERVAL`), which is the LRU order.
struct DiskCache {
    dir: PathBuf,
    client: featherplay_proxy::Fresh,
    permits: Semaphore,
    /// Serialises background disk writes and the first lazy `scan()` off the `DECODING` pool.
    write_gate: Semaphore,
    /// Covers currently being downloaded over HTTP, keyed by cache filename, so concurrent
    /// requests mapping to the same CDN bucket share a single network download.
    in_flight: Mutex<HashMap<String, InFlightReceiver>>,
    /// Covers queued or currently being persisted, by file name, to deduplicate concurrent writes
    /// and serve immediate reads before the atomic rename completes.
    writing: Mutex<HashMap<String, Arc<[u8]>>>,
    index: Mutex<Option<Index>>,
}

/// Removes an in-flight key from `DiskCache::in_flight` when its download finishes, cancels,
/// or panics.
struct InFlightDownload {
    disk: Arc<DiskCache>,
    name: String,
}

impl Drop for InFlightDownload {
    fn drop(&mut self) {
        self.disk
            .in_flight
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.name);
    }
}

/// Bytes returned by `DiskCache::read`: either read from disk or shared from an in-flight write.
enum CachedBytes {
    Owned(Vec<u8>),
    Shared(Arc<[u8]>),
}

impl std::ops::Deref for CachedBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            CachedBytes::Owned(v) => v,
            CachedBytes::Shared(a) => a,
        }
    }
}

/// Removes an in-flight key from `DiskCache::writing` when its persistence task finishes or cancels.
struct InFlightWrite {
    disk: Arc<DiskCache>,
    name: String,
}

impl Drop for InFlightWrite {
    fn drop(&mut self) {
        self.disk
            .writing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.name);
    }
}

#[derive(Default)]
struct Index {
    files: HashMap<String, (u64, SystemTime)>,
    total: u64,
}

impl DiskCache {
    fn new(dir: PathBuf) -> DiskCache {
        DiskCache {
            dir,
            client: featherplay_proxy::Fresh::or_offline(|| {
                featherplay_proxy::client()
                    .timeout(std::time::Duration::from_secs(20))
                    .pool_max_idle_per_host(4)
                    .pool_idle_timeout(Duration::from_secs(30))
                    .build()
            }),
            permits: Semaphore::new(PARALLEL_FETCHES),
            write_gate: Semaphore::new(1),
            in_flight: Mutex::new(HashMap::new()),
            writing: Mutex::new(HashMap::new()),
            index: Mutex::new(None),
        }
    }

    /// Downloads `url` under `name`, deduplicating concurrent requests for the same cache key
    /// and persisting the bytes once on success.
    async fn download(self: &Arc<Self>, name: &str, url: &str) -> DownloadResult {
        self.download_with(name, || self.fetch_bytes(url)).await
    }

    /// Deduplicates an in-flight download for `name` across concurrent callers. If the leader
    /// is cancelled or panics before sending a result, its drop guard removes the entry and
    /// waiting followers loop to retry cleanly.
    async fn download_with<F, Fut>(self: &Arc<Self>, name: &str, mut run: F) -> DownloadResult
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = DownloadResult>,
    {
        loop {
            let role = {
                let mut in_flight = self.in_flight.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(rx) = in_flight.get(name) {
                    Err(rx.clone())
                } else if let Some(bytes) = self
                    .writing
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(name)
                    .cloned()
                {
                    return Ok(bytes);
                } else {
                    let (tx, rx) = tokio::sync::watch::channel(None);
                    in_flight.insert(name.to_owned(), rx);
                    Ok(tx)
                }
            };
            match role {
                Ok(tx) => {
                    let guard = InFlightDownload {
                        disk: self.clone(),
                        name: name.to_owned(),
                    };
                    let result = run().await;
                    if let Ok(ref bytes) = result {
                        self.persist(name.to_owned(), bytes.clone());
                    }
                    drop(guard);
                    let _ = tx.send(Some(result.clone()));
                    return result;
                }
                Err(mut rx) => {
                    if let Ok(val) = rx.wait_for(Option::is_some).await
                        && let Some(result) = val.clone()
                    {
                        return result;
                    }
                }
            }
        }
    }

    /// Performs a single HTTP download of `url`, bounded by `PARALLEL_FETCHES` and `MAX_BYTES`.
    async fn fetch_bytes(&self, url: &str) -> DownloadResult {
        let _permit = self.permits.acquire().await.map_err(|e| e.to_string())?;
        let resp = self
            .client
            .client()
            .get(url)
            .send()
            .await
            .map_err(|e| format!("fetch: {}", e.without_url()))?;
        if !resp.status().is_success() {
            return Err(format!("fetch: HTTP {}", resp.status().as_u16()));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("fetch: {}", e.without_url()))?;
        if bytes.len() > MAX_BYTES {
            return Err(format!("{} bytes, too big", bytes.len()));
        }
        Ok(Arc::from(bytes.as_ref()))
    }

    /// Persists `bytes` under `name` in the background, off the `DECODING` pool and deduplicated
    /// per hash key.
    fn persist(self: &Arc<Self>, name: String, bytes: Arc<[u8]>) {
        {
            let mut writing = self.writing.lock().unwrap_or_else(|p| p.into_inner());
            if writing.contains_key(&name) {
                return;
            }
            writing.insert(name.clone(), bytes.clone());
        }
        let guard = InFlightWrite {
            disk: self.clone(),
            name: name.clone(),
        };
        let this = self.clone();
        featherplay_controller::task::spawn_detached(async move {
            let _guard = guard;
            let Ok(_permit) = this.write_gate.acquire().await else {
                return;
            };
            let disk = this.clone();
            let _ = featherplay_controller::task::blocking(move || {
                disk.write(&name, &bytes);
            })
            .await;
        });
    }

    /// Drops the in-memory directory index so its `HashMap` and per-filename strings don't stay
    /// pinned while the window is hidden. Disk reads open files directly without consulting the
    /// index; the next write lazily rescans the directory off the UI thread.
    fn clear_index(&self) {
        *self.index() = None;
    }

    /// The index, `None` until it's scanned. A panic while it was held may have left its
    /// total half-updated, so a poisoned index is dropped and the folder scanned again.
    fn index(&self) -> MutexGuard<'_, Option<Index>> {
        self.index.lock().unwrap_or_else(|poisoned| {
            self.index.clear_poison();
            let mut index = poisoned.into_inner();
            *index = None;
            index
        })
    }

    /// A hit, read read-only; its modified time is refreshed only when older than
    /// `MTIME_REFRESH_INTERVAL`, avoiding a write-open on every hit. The index is brought up to
    /// date only if it has been scanned: a scan reads that time from the disk, so a session whose
    /// covers all come from the disk never scans the folder (6,000 files at the cap) nor keeps its
    /// index.
    fn read(&self, name: &str) -> Option<CachedBytes> {
        use std::io::Read;

        if let Some(bytes) = self
            .writing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(name)
            .cloned()
        {
            return Some(CachedBytes::Shared(bytes));
        }
        let path = self.dir.join(name);
        let mut f = std::fs::File::open(&path).ok()?;
        let meta = f.metadata().ok();
        let cap = meta
            .as_ref()
            .and_then(|m| usize::try_from(m.len()).ok())
            .map_or(0, |n| n.min(MAX_BYTES + 1));
        let mut bytes = Vec::with_capacity(cap);
        f.read_to_end(&mut bytes).ok()?;
        drop(f);

        let now = SystemTime::now();
        let stale = meta.and_then(|m| m.modified().ok()).is_some_and(|t| {
            now.duration_since(t)
                .is_ok_and(|age| age >= MTIME_REFRESH_INTERVAL)
        });
        if stale
            && let Ok(wf) = std::fs::File::options().write(true).open(&path)
            && wf.set_modified(now).is_ok()
            && let Some(index) = self.index().as_mut()
            && let Some(entry) = index.files.get_mut(name)
        {
            entry.1 = now;
        }
        Some(CachedBytes::Owned(bytes))
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        if let Err(e) = std::fs::create_dir_all(&self.dir) {
            log!("covers: {}: {}", self.dir.display(), e.kind());
            return;
        }
        let path = self.dir.join(name);
        let tmp = self.dir.join(format!("{name}.part"));
        if std::fs::write(&tmp, bytes).is_err() || std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        if self.index().is_none() {
            let scanned = self.scan();
            let mut index = self.index();
            if index.is_none() {
                *index = Some(scanned);
            }
        }
        let mut index = self.index();
        let index = index.get_or_insert_with(|| self.scan());
        let size = bytes.len() as u64;
        if let Some((old, _)) = index
            .files
            .insert(name.to_string(), (size, SystemTime::now()))
        {
            index.total -= old;
        }
        index.total += size;
        if index.total > DISK_CAP {
            self.evict(index);
        }
    }

    /// Deletes the least recently used files down to 90 % of the cap.
    fn evict(&self, index: &mut Index) {
        let mut files: Vec<(String, u64, SystemTime)> = index
            .files
            .iter()
            .map(|(n, (s, t))| (n.clone(), *s, *t))
            .collect();
        files.sort_by_key(|(_, _, t)| *t);
        let target = DISK_CAP / 10 * 9;
        let mut removed = 0;
        for (name, size, _) in files {
            if index.total <= target {
                break;
            }
            if std::fs::remove_file(self.dir.join(&name)).is_ok() {
                index.files.remove(&name);
                index.total -= size;
                removed += 1;
            }
        }
        log!(
            "covers: evicted {removed} files, {} MB left",
            index.total / 1024 / 1024
        );
    }

    fn scan(&self) -> Index {
        let mut index = Index::default();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return index;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            if name.ends_with(".part") {
                let _ = std::fs::remove_file(entry.path());
                continue;
            }
            let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            index.total += meta.len();
            index.files.insert(name, (meta.len(), used));
        }
        index
    }
}

fn file_name(url: &str) -> String {
    let digest = Sha256::digest(url.as_bytes());
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("{hex}.img")
}

mod near;
mod resize;
pub use near::NearCards;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod disk_tests {
    use super::*;

    /// Fresh hits open read-only and leave mtime untouched; hits older than 12 hours refresh mtime.
    #[test]
    fn read_throttles_mtime_refresh_to_twelve_hours() {
        let Some(dir) = crate::testing::scratch("covers-mtime-throttle") else {
            return;
        };
        let fresh_path = dir.join("fresh.img");
        let stale_path = dir.join("stale.img");
        std::fs::write(&fresh_path, b"fresh").unwrap();
        std::fs::write(&stale_path, b"stale").unwrap();

        let now = SystemTime::now();
        let fresh_time = now - Duration::from_secs(60 * 60);
        let stale_time = now - (MTIME_REFRESH_INTERVAL + Duration::from_secs(60 * 60));
        std::fs::File::options()
            .write(true)
            .open(&fresh_path)
            .unwrap()
            .set_modified(fresh_time)
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&stale_path)
            .unwrap()
            .set_modified(stale_time)
            .unwrap();
        let fresh_before = std::fs::metadata(&fresh_path).unwrap().modified().unwrap();
        let stale_before = std::fs::metadata(&stale_path).unwrap().modified().unwrap();

        let orig_perms = std::fs::metadata(&fresh_path).unwrap().permissions();
        let mut perms = orig_perms.clone();
        perms.set_readonly(true);
        std::fs::set_permissions(&fresh_path, perms).unwrap();

        let cache = DiskCache::new(dir.clone());
        let fresh_read = cache.read("fresh.img");
        let stale_read = cache.read("stale.img");

        let fresh_after = std::fs::metadata(&fresh_path).unwrap().modified().unwrap();
        let stale_after = std::fs::metadata(&stale_path).unwrap().modified().unwrap();

        let _ = std::fs::set_permissions(&fresh_path, orig_perms);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(fresh_read.as_deref(), Some(&b"fresh"[..]));
        assert_eq!(stale_read.as_deref(), Some(&b"stale"[..]));
        assert_eq!(fresh_after, fresh_before, "fresh hit must not bump mtime");
        assert!(stale_after > stale_before, "stale hit must bump mtime");
    }

    /// Background persistence deduplicates in-flight keys, serves reads immediately before rename,
    /// and atomically writes the file and updates the index once released.
    #[tokio::test]
    async fn persist_deduplicates_serves_in_flight_and_writes_atomically() {
        let Some(dir) = crate::testing::scratch("covers-async-persist") else {
            return;
        };
        let cache = Arc::new(DiskCache::new(dir.clone()));

        let hold = cache.write_gate.acquire().await.unwrap();
        cache.persist("dup.img".into(), Arc::from(&b"first"[..]));
        cache.persist("dup.img".into(), Arc::from(&b"second"[..]));

        assert_eq!(
            cache.read("dup.img").as_deref(),
            Some(&b"first"[..]),
            "in-flight write is immediately readable and deduplicated"
        );
        assert!(
            !dir.join("dup.img").exists(),
            "write waits on background gate off the decode path"
        );

        drop(hold);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !cache.writing.lock().unwrap().is_empty() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "background persist timed out"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        let on_disk = std::fs::read(dir.join("dup.img")).unwrap();
        let part_exists = dir.join("dup.img.part").exists();
        let indexed = cache.index.lock().unwrap().as_ref().map(|i| i.total);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(on_disk, b"first");
        assert!(!part_exists, "atomic rename leaves no .part file");
        assert_eq!(indexed, Some(5));
    }

    /// Concurrent requests mapping to the same cache filename share one HTTP download, and a
    /// cancelled leader cleans up its in-flight slot so a waiting follower retries and succeeds.
    #[tokio::test]
    async fn download_deduplicates_concurrent_requests_and_recovers_from_cancel() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let Some(dir) = crate::testing::scratch("covers-inflight-dedup") else {
            return;
        };
        let cache = Arc::new(DiskCache::new(dir.clone()));

        // 1. Three concurrent requests share a single fetch.
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(tokio::sync::Notify::new());
        let started = Arc::new(tokio::sync::Notify::new());

        let mut handles = Vec::new();
        for _ in 0..3 {
            let cache = cache.clone();
            let calls = calls.clone();
            let gate = gate.clone();
            let started = started.clone();
            handles.push(tokio::spawn(async move {
                cache
                    .download_with("shared.img", || {
                        let calls = calls.clone();
                        let gate = gate.clone();
                        let started = started.clone();
                        async move {
                            calls.fetch_add(1, Ordering::SeqCst);
                            started.notify_one();
                            gate.notified().await;
                            Ok(Arc::from(&b"cover-bytes"[..]))
                        }
                    })
                    .await
            }));
        }

        started.notified().await;
        // Let the other two tasks attach as followers before releasing the leader.
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1, "only one leader fetches");
        gate.notify_waiters();

        for h in handles {
            let bytes = h.await.unwrap().unwrap();
            assert_eq!(bytes.as_ref(), b"cover-bytes");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(cache.in_flight.lock().unwrap().is_empty());

        // 2. If the leader is cancelled mid-flight, its Drop guard clears the slot and the
        // follower retries cleanly.
        let attempts = Arc::new(AtomicUsize::new(0));
        let leader_started = Arc::new(tokio::sync::Notify::new());

        let c1 = cache.clone();
        let a1 = attempts.clone();
        let s1 = leader_started.clone();
        let leader = tokio::spawn(async move {
            c1.download_with("cancel.img", || {
                let a1 = a1.clone();
                let s1 = s1.clone();
                async move {
                    a1.fetch_add(1, Ordering::SeqCst);
                    s1.notify_one();
                    std::future::pending::<DownloadResult>().await
                }
            })
            .await
        });

        leader_started.notified().await;

        let c2 = cache.clone();
        let a2 = attempts.clone();
        let follower = tokio::spawn(async move {
            c2.download_with("cancel.img", || {
                let a2 = a2.clone();
                async move {
                    a2.fetch_add(1, Ordering::SeqCst);
                    Ok(Arc::from(&b"recovered"[..]))
                }
            })
            .await
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        leader.abort();
        let _ = leader.await;

        let recovered = follower.await.unwrap().unwrap();
        assert_eq!(recovered.as_ref(), b"recovered");
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert!(cache.in_flight.lock().unwrap().is_empty());

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !cache.writing.lock().unwrap().is_empty() {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `decode_banner`'s per-row RGB LUT matches direct per-pixel rounding bit-for-bit across all
    /// 256 channel values.
    #[test]
    fn decode_banner_lut_matches_per_pixel_rounding() {
        let (w, h) = (256u32, 17u32);
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([x as u8, ((x + y * 13) % 256) as u8, (255 - x) as u8])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png)
            .expect("png");
        let png = png.into_inner();
        let ground = 0x18_24_3C;
        let g = [(ground >> 16) & 0xFF, (ground >> 8) & 0xFF, ground & 0xFF].map(|c| c as f32);

        let decoded = decode_banner(&png, w, h, ground).expect("banner");
        let mut expected = fit_banner(&img, w, h).expect("fit");
        for (y, row) in expected
            .make_mut_bytes()
            .chunks_exact_mut(w as usize * 4)
            .enumerate()
        {
            let a = banner_fade((y as f32 + 0.5) / h as f32);
            for px in row.as_chunks_mut::<4>().0 {
                for (c, g) in px[..3].iter_mut().zip(g) {
                    *c = (f32::from(*c) * (1.0 - a) + g * a).round() as u8;
                }
                px[3] = 255;
            }
        }
        assert_eq!(decoded.as_bytes(), expected.as_bytes());
    }

    /// `DiskCache::clear_index` releases the in-memory directory index while keeping disk reads
    /// working without a rescan; a subsequent write lazily rescans the directory.
    #[test]
    fn clear_index_drops_entries_and_subsequent_write_rescans() {
        let Some(dir) = crate::testing::scratch("covers-clear-index") else {
            return;
        };
        let cache = DiskCache::new(dir.clone());
        cache.write("first.img", b"hello");
        assert!(cache.index().as_ref().is_some_and(|i| i.files.len() == 1));

        cache.clear_index();
        assert!(cache.index().is_none(), "clear_index should drop the index");

        // Reads never trigger a directory scan.
        let hit = cache.read("first.img").expect("disk hit after clear_index");
        assert_eq!(&*hit, b"hello");
        assert!(
            cache.index().is_none(),
            "read should not rescan after clear_index"
        );

        // Next write rescans and sees both the old file and the new one.
        cache.write("second.img", b"world!");
        {
            let guard = cache.index();
            let idx = guard.as_ref().expect("write should lazily rescan");
            assert_eq!(idx.files.len(), 2);
            assert_eq!(idx.total, 11);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn largest_square_picks_biggest_matching_centre_cover() {
        let mut mem = Memory::default();
        let make = |w: u32, h: u32| {
            Image::from_rgba8(slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h))
        };
        mem.put(("u1".into(), 60, 60, Shape::Centre), make(60, 60));
        mem.put(("u1".into(), 120, 120, Shape::Centre), make(120, 120));
        mem.put(("u1".into(), 400, 200, Shape::Banner(0)), make(400, 200));
        mem.put(("u2".into(), 600, 600, Shape::Centre), make(600, 600));

        let picked = mem.largest_square("u1").expect("matching square cover");
        assert_eq!(picked.size().width, 120);
        assert!(mem.largest_square("missing").is_none());
        assert!(mem.largest_square("").is_none());
    }
}
