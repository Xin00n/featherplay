//! The accent (the Accent setting): from the current cover by default ("From the cover"),
//! one of a few fixed colours, or the user's own (`custom`). From the cover, black-and-white
//! art, a song with no art and a cover that fails to load take the neutral accent
//! (`colour::neutral`); red, the logo's, is left for when nothing plays, and is the first
//! preset.
//!
//! From the cover: once per track, the cover at `COVER_PX` is copied out and its colour is extracted on tokio's blocking pool (`colour`), with the accents for
//! both themes. That happens whatever the setting and whatever page is shown: the same colour
//! paints the lyrics' panel (`lyrics::set_cover`) and Now playing's wash
//! (`now_playing::set_cover_colour`), so a song that changes on another page repaints them
//! too, and no cover is worked out twice.
//! Back on the UI thread the accents go into `Theme.follow-*`, crossfading over `Theme.t-colour`
//! (300 ms; instant when Windows' animation effects are off, or while the window is
//! minimized or hidden and the mini player isn't open). The open mini player takes every
//! step of it into its own `Theme` (`mini::follow_changed`). A theme switch crossfades
//! everything, these colours included, with one timer of its own (`theme_changed`). Nothing
//! else animates; nothing runs while the track and the theme stay the same, so a paused or
//! idle player costs nothing.

pub mod backdrop;
pub mod colour;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use featherplay_store::{Accent, AccentColour};
use slint::{Color, ComponentHandle, Timer, TimerMode};

use crate::app::Ctx;
use crate::controller::PlayerState;
use crate::ui::Theme;
use colour::{Lch, Palette, Rgb};

/// The cover size the colours are taken from. Not the bar's (`bar::cover_px`): the colours
/// stay as they were made from this one.
const COVER_PX: u32 = 48;
/// About one frame at 60 Hz.
const FRAME: Duration = Duration::from_millis(16);

/// A fixed accent for the dark and the light theme, as `0xRRGGBB`. AA against every resting
/// surface, and under `Theme.on-accent` (checked in the tests). `Cover` falls back to red.
pub fn preset(accent: Accent) -> (u32, u32) {
    match accent {
        Accent::Cover | Accent::Red => (0xFF3B55, 0xCC1036),
        Accent::Rose => (0xFF6B9A, 0xC2185B),
        Accent::Amber => (0xFFB020, 0x9A5B00),
        Accent::Teal => (0x2DD4BF, 0x0F766E),
        Accent::Violet => (0xB69CFF, 0x6D4AE0),
        // Needs its colour: see `custom` and `fixed`.
        Accent::Custom => (0xFF3B55, 0xCC1036),
    }
}

/// The most chroma (OKLCH) a custom accent keeps: neon beyond it vibrates against the greys.
/// The cover accents stop at the same value.
pub const CUSTOM_CHROMA: f32 = 0.20;
/// The hue slider's lightness and chroma: a clear mid colour, which `custom` then lifts on
/// dark and deepens on light.
const SLIDER_L: f32 = 0.65;
const SLIDER_C: f32 = 0.16;

/// The user's colour for the dark and the light theme, as `0xRRGGBB`: its hue kept, its
/// chroma capped at `CUSTOM_CHROMA`, and its lightness moved only as far as AA needs against
/// every resting surface and under `Theme.on-accent`, as the presets have.
pub fn custom(c: AccentColour) -> (u32, u32) {
    let typed = colour::to_lch(colour::hex(c.0));
    let lch = Lch {
        c: typed.c.min(CUSTOM_CHROMA),
        ..typed
    };
    (
        to_hex(colour::readable(lch, true)),
        to_hex(colour::readable(lch, false)),
    )
}

/// The fixed accent for each theme: a preset, or the custom colour.
pub fn fixed(accent: Accent, custom_colour: AccentColour) -> (u32, u32) {
    match accent {
        Accent::Custom => custom(custom_colour),
        other => preset(other),
    }
}

/// The colour at `degrees` on the hue slider.
pub fn hue_colour(degrees: f32) -> AccentColour {
    AccentColour(to_hex(colour::to_srgb(Lch {
        l: SLIDER_L,
        c: SLIDER_C,
        h: degrees.to_radians(),
    })))
}

/// Where `c` sits on the hue slider, in degrees from 0 to 360.
pub fn hue(c: AccentColour) -> f32 {
    colour::to_lch(colour::hex(c.0))
        .h
        .to_degrees()
        .rem_euclid(360.0)
}

/// What the current cover gives.
#[derive(Clone, Copy, Debug, Default)]
enum Colours {
    /// Being extracted.
    Pending,
    /// Nothing playing: the plain colours, red.
    #[default]
    Plain,
    /// Dark and light palettes: the cover's, or the neutral ones for grey, missing or failed
    /// art.
    Cover(Palette, Palette),
}

impl Colours {
    fn neutral() -> Colours {
        Colours::Cover(colour::neutral(true), colour::neutral(false))
    }
}

#[derive(Default)]
struct State {
    /// The setting is "From the cover".
    enabled: bool,
    /// The cover the colours belong to (or are being made for): `None` with nothing
    /// playing, empty for a song with no art.
    url: Option<String>,
    colours: Colours,
    /// Which theme's colours are shown, once some are.
    shown_dark: Option<bool>,
    /// The colours `follow-*` show or fade to (never `Pending`): while a new cover's are
    /// worked out, a theme switch shows these for the new theme.
    on_screen: Colours,
    /// A cover's colours have been shown since launch. The first ones appear at once, so
    /// the window doesn't open on red and then fade.
    cover_shown: bool,
    /// Bumped per cover, so a late extraction for an old track is dropped.
    generation: u64,
    /// Cover extraction for the current `url`/`generation` was deferred while hidden.
    deferred: bool,
    fade: Option<Rc<Timer>>,
    /// A theme switch's crossfade, while it runs (`theme_changed`), and the timer that steps
    /// it, kept from one switch to the next (it stops itself, from its own callback).
    switch: Option<Switch>,
    switch_timer: Rc<Timer>,
    /// A crossfade's next cover (`prepare`), and its turn while it runs.
    ahead: Option<Ahead>,
}

/// What a cover's art gives: its colour, both themes' palettes and both themes' fields.
type Found = (Lch, (Palette, Palette), [backdrop::Field; 2]);

/// The cover a crossfade is bringing in (`crate::turn`): its colours, worked out ahead so
/// its turn can start from the first frame, and the turn once it runs.
struct Ahead {
    url: String,
    found: Option<Found>,
    /// `follow-*`'s colours at the turn's start and at its end, and whether the end's
    /// accent is the neutral one.
    turn: Option<([Color; 3], [Color; 3], bool)>,
}

/// A theme switch on its way: `Theme.switch-shade` from `from` to `to` (1 dark, 0 light),
/// and the cover colours by the same amount while the accent follows the cover.
struct Switch {
    from: f32,
    to: f32,
    /// `follow-*`'s colours at the start and at the end, and whether the end's accent is the
    /// neutral one. A new cover's colours known meanwhile move the end (`show`).
    follow: Option<([Color; 3], [Color; 3], bool)>,
    /// The end is on screen: the next step ends the switch.
    landed: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    /// The colours of the covers worked out lately (`cover_seed`, `washes`), newest last.
    static SEEDS: RefCell<VecDeque<(SeedKey, Lch)>> = const { RefCell::new(VecDeque::new()) };
}

/// How many covers' colours are remembered.
const SEEDS_KEPT: usize = 32;

/// A cover as its colour was worked out: its URL, at a size in physical pixels.
type SeedKey = (String, u32, u32);

fn seed_key(url: &str, img: &slint::Image) -> SeedKey {
    let size = img.size();
    (url.to_string(), size.width, size.height)
}

/// The colour worked out for `key` lately, if any; it's then the newest again.
fn known_seed(key: &SeedKey) -> Option<Lch> {
    SEEDS.with_borrow_mut(|seeds| {
        let i = seeds.iter().position(|(k, _)| k == key)?;
        let found = seeds.remove(i)?;
        let seed = found.1;
        seeds.push_back(found);
        Some(seed)
    })
}

fn remember_seed(key: SeedKey, seed: Lch) {
    SEEDS.with_borrow_mut(|seeds| {
        seeds.retain(|(k, _)| *k != key);
        if seeds.len() == SEEDS_KEPT {
            seeds.pop_front();
        }
        seeds.push_back((key, seed));
    });
}

/// Applies the Accent setting. A fixed colour shows at once; "From the cover" fades from
/// what's on screen to the current cover's colours. `from_theme` (`Settings::theme_accent`):
/// under a colour theme, its own accent instead, fixed; the Default theme has none, so
/// `accent` shows there.
pub fn set_accent(ctx: &Rc<Ctx>, accent: Accent, custom_colour: AccentColour, from_theme: bool) {
    let Some(ui) = ctx.window() else { return };
    let theme = ui.global::<Theme>();
    let from_theme = from_theme && theme.get_themed();
    theme.set_theme_accent(from_theme);
    let (dark, light) = fixed(accent, custom_colour);
    theme.set_preset_dark(to_color(colour::hex(dark)));
    theme.set_preset_light(to_color(colour::hex(light)));

    let on = accent == Accent::Cover && !from_theme;
    let was = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().enabled, on));
    if was != on {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.fade = None;
            s.shown_dark = None;
            s.on_screen = Colours::Plain;
        });
        if on {
            // Start from what the window shows, the plain colours, so the first fade is smooth.
            set(
                &theme,
                [theme.get_accent(), theme.get_bar(), theme.get_base_text2()],
            );
            theme.set_follow_neutral(false);
        }
        theme.set_follow(on);
    }
    // Grey art's lyrics take the fixed accent, or from the cover a graphite panel.
    crate::lyrics::refresh_inks(&ui);
    if was == on || !on {
        return;
    }
    match ctx.player() {
        Some(state) => player_changed(ctx, &state),
        None => refresh(ctx),
    }
}

/// The theme flipped (the setting, or Windows' app mode under System): every colour
/// crossfades to the new theme's together, over `Theme.t-switch` with an ease-out; at once
/// without motion, or with nothing on screen to see it. One timer steps
/// `Theme.switch-shade`, which every theme colour is mixed by (`Theme.pick`), the cover
/// colours (`follow-*`) by the same eased amount, the title bar, and the open mini player's
/// copies of them, so the window, its bar and the mini player are at one blend in every
/// frame. Meanwhile `Theme.switching` zeroes the colour transitions, so neither the bar's
/// own crossfade nor a hover's fades on behind the switch. It stops once the new theme is
/// on screen: nothing runs after.
pub fn theme_changed(ctx: &Rc<Ctx>) {
    // A crossfade's turn on its way lands first: its colours are the old theme's.
    crate::turn::interrupt(ctx);
    let Some(ui) = ctx.window() else { return };
    let theme = ui.global::<Theme>();
    let dark = theme.get_dark();
    let to = if dark { 1.0 } else { 0.0 };
    // From the old theme, or from where a switch still running has got to.
    let from = if theme.get_switching() {
        theme.get_switch_shade()
    } else {
        1.0 - to
    };
    // The cover colours go to the known ones for the new theme; while a new cover's are
    // worked out, to the ones on screen (each cover keeps both themes' palettes), and the new
    // cover's crossfade in once known, as for any new song. A song's crossfade still running
    // gives way: the switch ends on its colours.
    let colours = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.fade = None;
        s.switch = None;
        let colours = match s.colours {
            Colours::Pending => s.on_screen,
            known => known,
        };
        s.enabled.then_some(colours)
    });
    // The new theme's plain colours, read with `shade` at rest.
    theme.set_switching(false);
    let follow = colours.map(|colours| {
        let (end, neutral) = target(&theme, colours, dark);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.shown_dark = Some(dark);
            s.on_screen = colours;
            s.cover_shown |= matches!(colours, Colours::Cover(..));
        });
        if neutral {
            theme.set_follow_neutral(true);
        }
        (follow_colours(&theme), end, neutral)
    });

    let window = ui.window();
    let on_screen = (window.is_visible() && !window.is_minimized()) || crate::mini::is_open();
    let duration = Duration::from_millis(theme.get_t_switch().max(0) as u64);
    // At once: the new theme in the next frame, `switching` on for that one frame only.
    let (start, duration) = if duration.is_zero() || !on_screen || from == to {
        (to, Duration::ZERO)
    } else {
        (from, duration)
    };
    let timer = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.switch = Some(Switch {
            from: start,
            to,
            follow,
            landed: false,
        });
        s.switch_timer.clone()
    });
    theme.set_switching(true);
    // The start on screen (the old theme, until the first step), or the end at once.
    step(&ui, if duration.is_zero() { 1.0 } else { 0.0 });
    crate::mini::theme_changed(ctx);
    crate::desktop_lyrics::theme_changed(ctx);
    crate::quick_search::theme_changed(ctx);
    crate::pages::sign_in::theme_changed(ctx);

    let began = i_slint_core::animations::current_tick();
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, FRAME, move || {
        let Some(ui) = weak.upgrade() else { return };
        // The animation clock, which the offscreen tests step as they draw frames.
        let elapsed = i_slint_core::animations::current_tick() - began;
        let t = if duration.is_zero() {
            1.0
        } else {
            (elapsed.as_secs_f32() / duration.as_secs_f32()).min(1.0)
        };
        step(&ui, ease_out(t));
    });
}

/// Keeps the colours as they are until the event loop's next turn, just before the theme
/// may flip (the setting picked, Windows' colours changing): the flip's first frame can be
/// drawn before `theme_changed` hears of it, and would show the new theme for that frame,
/// then fade from the old. The next turn's timers run before its change handlers, so this
/// lets go just before `theme_changed` starts the crossfade from the same colours; when
/// nothing flips, it only lets go.
pub fn hold(ui: &crate::ui::AppWindow) {
    let theme = ui.global::<Theme>();
    if theme.get_switching() {
        return;
    }
    theme.set_switch_shade(theme.get_shade());
    theme.set_switching(true);
    crate::mini::follow_changed(&theme, false);
    let weak = ui.as_weak();
    Timer::single_shot(Duration::ZERO, move || {
        if let Some(ui) = weak.upgrade()
            && STATE.with(|s| s.borrow().switch.is_none())
        {
            let theme = ui.global::<Theme>();
            theme.set_switching(false);
            crate::mini::follow_changed(&theme, false);
        }
    });
}

/// A step of the theme switch at `eased` (0 to 1): the shade and the cover colours, the
/// title bar and the mini player. The first step at 1 shows the new theme; the next ends
/// the switch, so `switching` goes off with nothing left to change (no transition starts).
fn step(ui: &crate::ui::AppWindow, eased: f32) {
    /// What a step shows.
    enum Step {
        At {
            shade: f32,
            follow: Option<[Color; 3]>,
            /// The end's neutral flag, on the step that lands.
            neutral: Option<bool>,
        },
        End,
    }
    let theme = ui.global::<Theme>();
    let next = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let switch = s.switch.as_mut()?;
        if switch.landed {
            s.switch = None;
            s.switch_timer.stop();
            return Some(Step::End);
        }
        switch.landed = eased >= 1.0;
        let follow = switch
            .follow
            .map(|(from, to, _)| std::array::from_fn(|i| mix(from[i], to[i], eased)));
        Some(Step::At {
            shade: switch.from + (switch.to - switch.from) * eased,
            follow,
            neutral: switch
                .follow
                .filter(|_| switch.landed)
                .map(|(.., neutral)| neutral),
        })
    });
    match next {
        None => return,
        Some(Step::End) => {
            theme.set_switching(false);
            crate::quick_search::follow_changed(&theme);
        }
        Some(Step::At {
            shade,
            follow,
            neutral,
        }) => {
            theme.set_switch_shade(shade);
            if let Some(now) = follow {
                set(&theme, now);
            }
            if let Some(neutral) = neutral {
                theme.set_follow_neutral(neutral);
            }
            title_bar(ui);
        }
    }
    crate::mini::follow_changed(&theme, true);
}

/// The title bar in the window's colours as they are (`title_bar::colours`): its caption
/// buttons turn dark or light halfway through a switch.
fn title_bar(ui: &crate::ui::AppWindow) {
    if let Some(native) = Ctx::get().and_then(|c| c.native()) {
        crate::title_bar::colours(ui, &*native);
    }
}

/// The colours `follow-*` show now.
fn follow_colours(theme: &Theme) -> [Color; 3] {
    [
        theme.get_follow_accent(),
        theme.get_follow_bar(),
        theme.get_follow_text2(),
    ]
}

/// What `follow-*` show for `colours` in the theme (`dark`), and whether that's the neutral
/// accent. The plain colours are the theme's own, as `Theme` has them now.
fn target(theme: &Theme, colours: Colours, dark: bool) -> ([Color; 3], bool) {
    match colours {
        Colours::Cover(d, l) => {
            let p = if dark { d } else { l };
            ([p.accent, p.bar, p.text2].map(to_color), p.neutral)
        }
        Colours::Plain | Colours::Pending => (
            [
                theme.get_plain_accent(),
                theme.get_plain_bar(),
                theme.get_plain_text2(),
            ],
            false,
        ),
    }
}

/// Shows the known colours for the current theme, unless they're already on screen.
fn refresh(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let dark = ui.global::<Theme>().get_dark();
    let colours = STATE.with(|s| {
        let s = s.borrow();
        let due = s.enabled && s.shown_dark != Some(dark);
        due.then_some(s.colours)
    });
    match colours {
        None | Some(Colours::Pending) => {}
        Some(c) => show(ctx, c, dark),
    }
}

/// The player changed: on a new cover, extract its colour and crossfade to it. Whatever the
/// Accent setting: the lyrics' panel and Now playing's wash take the colour too.
pub fn player_changed(ctx: &Rc<Ctx>, state: &PlayerState) {
    let url = state
        .current
        .as_ref()
        .map(|t| t.thumbnail.clone().unwrap_or_default());
    let extract_for = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.url == url {
            return None;
        }
        s.url = url.clone();
        s.generation += 1;
        s.deferred = false;
        s.shown_dark = None;
        s.colours = match url.as_deref() {
            None => Colours::Plain,
            Some("") => Colours::neutral(),
            Some(_) => Colours::Pending,
        };
        Some(s.generation)
    });
    // A crossfade's next cover, worked out ahead: no second extraction. Another song's
    // cover lets it go.
    let ahead = extract_for.and_then(|_| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let matches = s
                .ahead
                .as_ref()
                .map(|a| Some(a.url.as_str()) == url.as_deref());
            match matches {
                Some(true) => s
                    .ahead
                    .as_ref()
                    .and_then(|a| a.found.clone().map(|f| (f, a.turn.is_some()))),
                Some(false) => {
                    s.ahead = None;
                    None
                }
                None => None,
            }
        })
    });
    if let (Some(_), Some(url), Some((found, turning))) = (extract_for, url.as_deref(), ahead) {
        adopt(ctx, url, found, turning);
        return;
    }
    match (extract_for, url) {
        // Same cover: only the setting or the theme may have changed.
        (None, _) => refresh(ctx),
        (Some(generation), Some(url)) if !url.is_empty() => extract(ctx, url, generation),
        // Nothing playing, or a song with no art.
        (Some(_), url) => {
            cover_colour(ctx, url.as_deref().unwrap_or_default(), None);
            refresh(ctx);
        }
    }
}

/// The current cover's colour and field are known (`None`: no cover): what the lyrics' panel
/// and Now playing's ground are made from.
fn cover_colour(ctx: &Rc<Ctx>, url: &str, found: Option<(Lch, [backdrop::Field; 2])>) {
    let Some(ui) = ctx.window() else { return };
    let (seed, fields) = match found {
        Some((seed, fields)) => (Some(seed), fields),
        None => (None, backdrop::plain()),
    };
    crate::lyrics::set_cover(&ui, seed);
    crate::pages::now_playing::set_wash(&ui, seed.map(washes_for));
    crate::pages::now_playing::set_field(ctx, url, fields);
}

/// Whether cover colour extraction can wait: the main window is hidden and neither the mini
/// player nor desktop lyrics need cover colours right now.
fn should_defer() -> bool {
    crate::memory::is_hidden() && !crate::mini::is_open() && !crate::desktop_lyrics::is_open()
}

/// The main window, mini player, or desktop lyrics now show: run any cover colour extraction
/// that was deferred while hidden.
pub fn showing(ctx: &Rc<Ctx>) {
    if should_defer() {
        return;
    }
    let pending = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !std::mem::take(&mut s.deferred) {
            return None;
        }
        let url = s.url.clone().filter(|u| !u.is_empty())?;
        Some((url, s.generation))
    });
    if let Some((url, generation)) = pending {
        extract(ctx, url, generation);
    }
}

fn extract(ctx: &Rc<Ctx>, url: String, generation: u64) {
    if should_defer() {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.generation == generation {
                s.deferred = true;
            }
        });
        return;
    }
    STATE.with(|s| s.borrow_mut().deferred = false);
    let c = ctx.clone();
    let wanted = url.clone();
    ctx.covers.try_load(&wanted, COVER_PX, move |img| {
        if STATE.with(|s| s.borrow().generation != generation) {
            return;
        }
        let Some(buffer) = img.and_then(|img| i_slint_renderer_skia::image_pixels(&img)) else {
            // The cover failed to load: neutral, as for a song with no art.
            no_colour(&c);
            return;
        };
        c.load(
            move |_| async move {
                featherplay_controller::task::blocking(move || work(&buffer))
                    .await
                    .ok()
                    .flatten()
            },
            move |ctx, _, found| {
                let Some((seed, palettes, fields)) = found else {
                    // The extraction failed: as a cover that failed to load.
                    if STATE.with(|s| s.borrow().generation == generation) {
                        no_colour(ctx);
                    }
                    return;
                };
                let current = STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let current = s.generation == generation;
                    if current {
                        let (dark, light) = palettes;
                        s.colours = Colours::Cover(dark, light);
                        // A theme switch meanwhile showed the last cover's colours.
                        s.shown_dark = None;
                    }
                    current
                });
                if current {
                    // On Now playing they land with the cover's art, in one frame.
                    let to = url.clone();
                    crate::pages::now_playing::land_colours(
                        ctx,
                        &url,
                        true,
                        Box::new(move |ctx| {
                            cover_colour(ctx, &to, Some((seed, fields)));
                            refresh(ctx);
                        }),
                    );
                }
            },
        );
    });
}

/// A cover's colour, palettes and fields, from its pixels (off the UI thread).
fn work(buffer: &slint::SharedPixelBuffer<slint::Rgba8Pixel>) -> Option<Found> {
    let view = rgba_view(buffer)?;
    let seed = colour::dominant(&view);
    Some((seed, colour::palettes_for(seed), backdrop::fields(&view)?))
}

/// The current song's cover is the one worked out ahead (`prepare`). While its turn runs
/// (`turning`) `follow-*` are on their way there already, so only what switches at the
/// crossing lands, now: the lyrics' inks, Now playing's wash and the field's inks (the
/// field's own turn carries on, `backdrop::turn_step`). Otherwise as a cover just extracted.
fn adopt(ctx: &Rc<Ctx>, url: &str, (seed, (dark, light), fields): Found, turning: bool) {
    let dark_now = ctx
        .window()
        .is_some_and(|ui| ui.global::<Theme>().get_dark());
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.colours = Colours::Cover(dark, light);
        if turning {
            s.shown_dark = Some(dark_now);
            s.on_screen = s.colours;
            s.cover_shown = true;
        }
    });
    let to = url.to_owned();
    crate::pages::now_playing::land_colours(
        ctx,
        url,
        !turning,
        Box::new(move |ctx| {
            cover_colour(ctx, &to, Some((seed, fields)));
            if !turning {
                refresh(ctx);
            }
        }),
    );
}

/// A crossfade is bringing in the song whose cover is at `url` (`crate::turn`): its colours
/// and its field are worked out now, off the UI thread, so its turn can start on time.
pub fn prepare(ctx: &Rc<Ctx>, url: &str) {
    if should_defer() {
        return;
    }
    STATE.with(|s| {
        s.borrow_mut().ahead = Some(Ahead {
            url: url.to_owned(),
            found: None,
            turn: None,
        })
    });
    let c = ctx.clone();
    let wanted = url.to_owned();
    ctx.covers.try_load(url, COVER_PX, move |img| {
        let Some(buffer) = img.and_then(|img| i_slint_renderer_skia::image_pixels(&img)) else {
            return;
        };
        c.load(
            move |_| async move {
                featherplay_controller::task::blocking(move || work(&buffer))
                    .await
                    .ok()
                    .flatten()
            },
            move |ctx, _, found| {
                let Some(found) = found else { return };
                let small = [found.2[0].small.clone(), found.2[1].small.clone()];
                let cards = [found.2[0].ink.ground, found.2[1].ink.ground];
                let kept = STATE.with(|s| match s.borrow_mut().ahead.as_mut() {
                    Some(a) if a.url == wanted => {
                        a.found = Some(found);
                        true
                    }
                    _ => false,
                });
                if kept {
                    crate::pages::now_playing::backdrop_prepare(ctx, &wanted, small, cards);
                }
            },
        );
    });
}

/// The turn to the cover at `url` starts: `follow-*` will move from what shows to its
/// colours (`turn_step`). Not if they aren't known yet, or a theme switch is running: then
/// they land at the crossing, as on a cut.
pub fn turn_begin(ctx: &Rc<Ctx>, url: &str) {
    let Some(ui) = ctx.window() else { return };
    let theme = ui.global::<Theme>();
    let palettes = STATE.with(|s| {
        let s = s.borrow();
        if s.switch.is_some() {
            return None;
        }
        s.ahead
            .as_ref()
            .filter(|a| a.url == url)
            .and_then(|a| a.found.as_ref())
            .map(|f| (f.0, f.1))
    });
    let Some((seed, (dark, light))) = palettes else {
        return;
    };
    let (to, neutral) = target(&theme, Colours::Cover(dark, light), theme.get_dark());
    let from = [theme.get_accent(), theme.get_bar(), theme.get_base_text2()];
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        // A song's fade still running gives way.
        s.fade = None;
        if let Some(a) = s.ahead.as_mut() {
            a.turn = Some((from, to, neutral));
        }
    });
    // As `show`: the neutral glow comes as the colours start towards it.
    if neutral {
        theme.set_follow_neutral(true);
    }
    // The lyrics' panels ease to the new cover's ground over the turn; their inks switch at
    // the crossing.
    crate::lyrics::turn_grounds(&ui, Some(seed));
}

/// A frame of the turn: `follow-*` `amount` of the way (eased) to the new cover's.
pub fn turn_step(ui: &crate::ui::AppWindow, amount: f32) {
    let Some((from, to, _)) = STATE.with(|s| s.borrow().ahead.as_ref().and_then(|a| a.turn)) else {
        return;
    };
    let theme = ui.global::<Theme>();
    set(&theme, std::array::from_fn(|i| mix(from[i], to[i], amount)));
    crate::mini::follow_changed(&theme, amount >= 1.0);
}

/// The turn is over, or cut short: `follow-*` are the new cover's.
pub fn turn_end(ctx: &Rc<Ctx>) {
    let turn = STATE.with(|s| s.borrow_mut().ahead.as_mut().and_then(|a| a.turn.take()));
    let (Some((_, to, neutral)), Some(ui)) = (turn, ctx.window()) else {
        return;
    };
    let theme = ui.global::<Theme>();
    set(&theme, to);
    theme.set_follow_neutral(neutral);
    crate::mini::follow_changed(&theme, true);
}

/// The current song's cover gave no colour (it failed to load, or its colour couldn't be
/// worked out): the neutral colours, as for a song with no art.
fn no_colour(ctx: &Rc<Ctx>) {
    let url = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.colours = Colours::neutral();
        s.shown_dark = None;
        s.url.clone().unwrap_or_default()
    });
    let to = url.clone();
    crate::pages::now_playing::land_colours(
        ctx,
        &url,
        false,
        Box::new(move |ctx| {
            cover_colour(ctx, &to, None);
            refresh(ctx);
        }),
    );
}

/// Crossfades `Theme.follow-*` from what's on screen to `colours` for the theme.
fn show(ctx: &Rc<Ctx>, colours: Colours, dark: bool) {
    let Some(ui) = ctx.window() else { return };
    let theme = ui.global::<Theme>();
    let from = [theme.get_accent(), theme.get_bar(), theme.get_base_text2()];
    // During a theme switch the plain colours are read for its end, the new theme.
    let switching = theme.get_switching();
    theme.set_switching(false);
    let (to, neutral) = target(&theme, colours, dark);
    theme.set_switching(switching);
    // A theme switch running fades the cover colours too: it takes these as its end.
    let retargeted = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let follow = s.switch.as_mut().and_then(|w| w.follow.as_mut())?;
        follow.1 = to;
        follow.2 = neutral;
        s.shown_dark = Some(dark);
        if !matches!(colours, Colours::Pending) {
            s.on_screen = colours;
        }
        s.cover_shown |= matches!(colours, Colours::Cover(..));
        Some(())
    });
    if retargeted.is_some() {
        if neutral {
            theme.set_follow_neutral(true);
        }
        return;
    }
    // The neutral glow and hover come at once, as the colours start towards the neutral
    // accent; they go once the fade away from it ends, so the glow never lights up in a
    // half-faded near-white.
    if neutral {
        theme.set_follow_neutral(true);
    }
    let first = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.shown_dark = Some(dark);
        if !matches!(colours, Colours::Pending) {
            s.on_screen = colours;
        }
        let cover = matches!(colours, Colours::Cover(..));
        let first = cover && !s.cover_shown;
        s.cover_shown |= cover;
        first
    });

    // The mini player shows the same fade, so it runs while only the mini player is open.
    // Not on Now playing: there the song's colours land in one frame with its art and field,
    // which can't fade (`now_playing::land_colours`), so its glow and tints don't catch up.
    let window = ui.window();
    let on_screen = (window.is_visible() && !window.is_minimized()) || crate::mini::is_open();
    let duration = Duration::from_millis(theme.get_t_colour().max(0) as u64);
    let page = ui.global::<crate::ui::NowPlayingData>().get_page_shown();
    if duration.is_zero() || !on_screen || first || from == to || page {
        set(&theme, to);
        theme.set_follow_neutral(neutral);
        crate::mini::follow_changed(&theme, true);
        STATE.with(|s| s.borrow_mut().fade = None);
        return;
    }
    crate::mini::follow_changed(&theme, false);
    let timer = Rc::new(Timer::default());
    let began = i_slint_core::animations::current_tick();
    let weak = ui.as_weak();
    let stop = Rc::downgrade(&timer);
    timer.start(TimerMode::Repeated, FRAME, move || {
        // The animation clock, as the theme switch's: the offscreen tests step it as they
        // draw frames, so a busy machine can't end the fade between their steps.
        let elapsed = (i_slint_core::animations::current_tick() - began).as_secs_f32();
        let t = (elapsed / duration.as_secs_f32()).min(1.0);
        if let Some(ui) = weak.upgrade() {
            let theme = ui.global::<Theme>();
            let eased = ease_out(t);
            let now = std::array::from_fn(|i| mix(from[i], to[i], eased));
            set(&theme, now);
            if t >= 1.0 {
                theme.set_follow_neutral(neutral);
            }
            crate::mini::follow_changed(&theme, t >= 1.0);
        }
        if t >= 1.0
            && let Some(timer) = stop.upgrade()
        {
            timer.stop();
        }
    });
    // Replacing the previous fade stops it.
    STATE.with(|s| s.borrow_mut().fade = Some(timer));
}

fn set(theme: &Theme, [accent, bar, text2]: [Color; 3]) {
    theme.set_follow_accent(accent);
    theme.set_follow_bar(bar);
    theme.set_follow_text2(text2);
}

fn to_hex(rgb: Rgb) -> u32 {
    let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32);
    r << 16 | g << 8 | b
}

fn to_rgb(c: Color) -> Rgb {
    [c.red(), c.green(), c.blue()].map(|v| f32::from(v) / 255.0)
}

pub(crate) fn to_color(rgb: Rgb) -> Color {
    let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color::from_rgb_u8(r, g, b)
}

pub(crate) fn mix(a: Color, b: Color, t: f32) -> Color {
    let ch = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color::from_argb_u8(
        ch(a.alpha(), b.alpha()),
        ch(a.red(), b.red()),
        ch(a.green(), b.green()),
        ch(a.blue(), b.blue()),
    )
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// A cover's soft wash for each theme, as straight-alpha colours to lay over the ground: the
/// album and playlist header and the now-playing stage. Unlike the accent it
/// doesn't depend on the setting: the wash is always on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Washes {
    pub dark: Color,
    pub light: Color,
}

/// Works out `img`'s washes (the cover at `url`) off the UI thread, then calls `done` on it.
/// One short job per cover, on the cover's own pixels; a cover worked out lately (a page
/// visited again) calls `done` at once, without reading its pixels back.
pub fn washes(ctx: &Rc<Ctx>, url: &str, img: &slint::Image, done: impl FnOnce(Washes) + 'static) {
    cover_seed(ctx, url, img, move |seed| done(washes_for(seed)));
}

/// The washes for a cover's colour (`colour::washes`), as `washes` gives them.
pub fn washes_for(seed: Lch) -> Washes {
    translucent(colour::washes(seed))
}

fn translucent((dark, light): (Rgb, Rgb)) -> Washes {
    Washes {
        dark: with_alpha(dark, colour::WASH_ALPHA_DARK),
        light: with_alpha(light, colour::WASH_ALPHA_LIGHT),
    }
}

/// The lyrics' colours for one cover: the cover-colour panel and its three levels of text.
/// `dark`, the deep panel of the dark theme (`colour::lyric_panel`), for the lyrics and Home's
/// band; `tint`, the light theme's light tint with dark text (`colour::light_tint`), for the
/// same two; `light`, a softer deep panel, for the desktop lyrics' strip in the light theme.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricInks {
    pub dark: crate::ui::LyricInk,
    pub light: crate::ui::LyricInk,
    pub tint: crate::ui::LyricInk,
}

/// The inks for a cover's `seed` (`None`: no cover). With a fixed accent (`fixed`,
/// `Theme.preset-dark`) grey art and no cover take it; from the cover (`None`) they take a
/// graphite panel, as `colour::lyric_seed`.
pub fn lyric_inks_for(seed: Option<Lch>, fixed: Option<Color>) -> LyricInks {
    let ink = lyric_ink;
    let grey = Lch {
        l: 0.5,
        c: 0.0,
        h: 0.0,
    };
    let seed = colour::lyric_seed(seed.unwrap_or(grey), fixed.map(to_rgb));
    LyricInks {
        dark: ink(colour::lyric_panel(seed, true)),
        light: ink(colour::lyric_panel(seed, false)),
        tint: ink(colour::light_tint(seed)),
    }
}

/// An ink as the UI holds it.
pub(crate) fn lyric_ink(i: colour::LyricInk) -> crate::ui::LyricInk {
    crate::ui::LyricInk {
        ground: to_color(i.ground),
        current: to_color(i.current),
        next: to_color(i.next),
        past: to_color(i.past),
    }
}

/// Works out `img`'s colour (the cover at `url`) off the UI thread (`colour::dominant`), then
/// calls `done` with it on the UI thread: what the lyrics' panel, Home's band (a featured
/// pick's) and the headers' washes are made from. The last `SEEDS_KEPT` covers' are
/// remembered, by URL and size: one of them calls `done` at once, without reading the cover
/// back (on the GPU, a sync of a millisecond or more on the UI thread) or working it out.
pub fn cover_seed(ctx: &Rc<Ctx>, url: &str, img: &slint::Image, done: impl FnOnce(Lch) + 'static) {
    let key = seed_key(url, img);
    if let Some(seed) = known_seed(&key) {
        done(seed);
        return;
    }
    let Some(buffer) = i_slint_renderer_skia::image_pixels(img) else {
        return;
    };
    let done: Box<dyn FnOnce(Lch)> = Box::new(done);
    ctx.load(
        move |_| async move {
            featherplay_controller::task::blocking(move || {
                Some(colour::dominant(&rgba_view(&buffer)?))
            })
            .await
            .ok()
            .flatten()
        },
        move |_, _, seed| {
            if let Some(seed) = seed {
                remember_seed(key, seed);
                done(seed);
            }
        },
    );
}

/// A cover's pixels as an image, borrowed: `image_pixels` shares a decoded cover's buffer,
/// so the blocking task reads the pixels in place and the UI thread copies none.
fn rgba_view(
    buffer: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
) -> Option<image::ImageBuffer<image::Rgba<u8>, &[u8]>> {
    image::ImageBuffer::from_raw(buffer.width(), buffer.height(), buffer.as_bytes())
}

fn with_alpha(rgb: Rgb, alpha: f32) -> Color {
    let c = to_color(rgb);
    Color::from_argb_u8((alpha * 255.0).round() as u8, c.red(), c.green(), c.blue())
}

#[cfg(test)]
mod tests {
    use super::*;
    use colour::{ACCENT_MIN, DARK, LIGHT, contrast};

    /// A cover's colour is remembered by URL and size, a lookup makes it the newest again,
    /// and past `SEEDS_KEPT` the oldest goes.
    #[test]
    fn cover_colours_are_remembered_by_url_and_size_the_oldest_going_first() {
        let seed = |l: f32| Lch { l, c: 0.1, h: 1.0 };
        let key = |i: usize, px: u32| (format!("https://covers/{i}"), px, px);
        for i in 0..SEEDS_KEPT {
            remember_seed(key(i, 200), seed(i as f32));
        }
        assert_eq!(known_seed(&key(3, 200)), Some(seed(3.0)));
        assert_eq!(
            known_seed(&key(3, 300)),
            None,
            "another size is another cover"
        );
        // One more: the oldest (0) goes; 3, looked up just now, stays.
        remember_seed(key(SEEDS_KEPT, 200), seed(99.0));
        assert_eq!(known_seed(&key(0, 200)), None);
        assert_eq!(known_seed(&key(3, 200)), Some(seed(3.0)));
        assert_eq!(known_seed(&key(SEEDS_KEPT, 200)), Some(seed(99.0)));
        SEEDS.with_borrow(|s| assert_eq!(s.len(), SEEDS_KEPT));
    }

    fn seeds() -> impl Iterator<Item = Lch> {
        [0.1, 0.4, 0.6, 0.9].into_iter().flat_map(|l| {
            [0.0, 0.05, 0.12, 0.3].into_iter().flat_map(move |c| {
                (0..360).step_by(30).map(move |deg| Lch {
                    l,
                    c,
                    h: (deg as f32).to_radians(),
                })
            })
        })
    }

    #[test]
    fn text_stays_readable_on_every_wash() {
        // text2's plain greys, #AAAAAA dark and #606060 light.
        let text2_dark = colour::hex(0xAAAAAA);
        let text2_light = colour::hex(0x606060);
        for seed in seeds() {
            let d = colour::wash_on_ground(seed, true);
            let l = colour::wash_on_ground(seed, false);
            assert!(contrast(DARK.text1, d) >= 7.0, "dark {seed:?}");
            assert!(contrast(LIGHT.text1, l) >= 7.0, "light {seed:?}");
            assert!(contrast(text2_dark, d) >= 4.5, "dark text2 {seed:?}");
            assert!(contrast(text2_light, l) >= 4.5, "light text2 {seed:?}");
        }
    }

    #[test]
    fn every_preset_is_aa_on_every_surface() {
        for accent in Accent::ALL {
            let (dark, light) = preset(accent);
            for (g, hex) in [(&DARK, dark), (&LIGHT, light)] {
                let a = colour::hex(hex);
                let [panel, card] = g.surfaces;
                for surface in [g.ground, panel, card] {
                    let ratio = contrast(a, surface);
                    assert!(ratio >= ACCENT_MIN, "{accent:?} {hex:06X}: {ratio}");
                }
                let on = contrast(g.on_accent, a);
                assert!(on >= 4.5, "on-accent on {accent:?} {hex:06X}: {on}");
            }
        }
    }

    #[test]
    fn presets_still_mark_on_any_wash() {
        // A fixed accent over another cover's wash: still 3:1, WCAG's bar for marks.
        for accent in Accent::ALL {
            let (dark, light) = preset(accent);
            for seed in seeds() {
                let d = contrast(colour::hex(dark), colour::wash_on_ground(seed, true));
                let l = contrast(colour::hex(light), colour::wash_on_ground(seed, false));
                assert!(d >= 3.0 && l >= 3.0, "{accent:?} {seed:?}: {d} {l}");
            }
        }
    }

    /// Custom colours as typed: every hue, from black to white, grey to neon.
    fn typed() -> impl Iterator<Item = AccentColour> {
        let swept = [0.0, 0.2, 0.45, 0.65, 0.85, 1.0].into_iter().flat_map(|l| {
            [0.0, 0.05, 0.15, 0.4].into_iter().flat_map(move |c| {
                (0..360).step_by(15).map(move |deg| Lch {
                    l,
                    c,
                    h: (deg as f32).to_radians(),
                })
            })
        });
        swept
            .map(|lch| AccentColour(to_hex(colour::to_srgb(lch))))
            .chain(
                [
                    0x000000, 0xFFFFFF, 0x0F0F0F, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00,
                ]
                .map(AccentColour),
            )
    }

    #[test]
    fn a_custom_colour_is_clamped_to_aa_on_every_surface() {
        for typed in typed() {
            let (dark, light) = custom(typed);
            for (g, hex) in [(&DARK, dark), (&LIGHT, light)] {
                let a = colour::hex(hex);
                let [panel, card] = g.surfaces;
                for surface in [g.ground, panel, card] {
                    let ratio = contrast(a, surface);
                    assert!(ratio >= ACCENT_MIN, "{typed} as {hex:06X}: {ratio}");
                }
                let on = contrast(g.on_accent, a);
                assert!(on >= 4.5, "on-accent on {typed} as {hex:06X}: {on}");
            }
            for seed in seeds() {
                let d = contrast(colour::hex(dark), colour::wash_on_ground(seed, true));
                let l = contrast(colour::hex(light), colour::wash_on_ground(seed, false));
                assert!(d >= 3.0 && l >= 3.0, "{typed} on {seed:?}: {d} {l}");
            }
        }
    }

    #[test]
    fn a_custom_colour_that_already_reads_is_kept() {
        // The teal preset's two shades pass on their own theme as they are.
        assert_eq!(custom(AccentColour(0x2DD4BF)).0, 0x2DD4BF);
        assert_eq!(custom(AccentColour(0x0F766E)).1, 0x0F766E);
    }

    #[test]
    fn a_custom_colour_keeps_its_hue_and_loses_only_neon() {
        for typed in typed() {
            let lch = colour::to_lch(colour::hex(typed.0));
            if lch.c < 0.06 || !(0.1..0.95).contains(&lch.l) {
                continue;
            }
            let (dark, light) = custom(typed);
            for hex in [dark, light] {
                let got = colour::to_lch(colour::hex(hex));
                let turn = (got.h - lch.h).to_degrees().rem_euclid(360.0);
                let off = turn.min(360.0 - turn);
                assert!(off < 12.0, "{typed} became {hex:06X}, {off} degrees off");
                assert!(
                    got.c <= CUSTOM_CHROMA + 0.01,
                    "{typed} became {hex:06X}: {got:?}"
                );
            }
        }
    }

    #[test]
    fn the_hue_slider_and_the_colour_agree() {
        for deg in (0..360).step_by(5) {
            let c = hue_colour(deg as f32);
            let back = hue(c);
            let off = (back - deg as f32).rem_euclid(360.0);
            assert!(
                off.min(360.0 - off) < 3.0,
                "{deg} gave {c}, read back as {back}"
            );
        }
    }

    #[test]
    fn rust_and_the_theme_agree() {
        // The red `ui/theme.slint` starts on before Rust applies the setting.
        let theme = include_str!("../ui/theme.slint");
        for line in [
            "in-out property <color> preset-dark: #FF3B55;",
            "in-out property <color> preset-light: #CC1036;",
        ] {
            assert!(theme.contains(line), "theme.slint lacks {line:?}");
        }
        // The cover setting falls back to the brand red, the ground tables' accent.
        assert_eq!(preset(Accent::Cover), preset(Accent::Red), "cover");
        let (dark, light) = preset(Accent::Red);
        assert_eq!(colour::hex(dark), DARK.accent, "dark");
        assert_eq!(colour::hex(light), LIGHT.accent, "light");
    }

    /// The fixed accents a grey cover falls back to: red (the "From the cover" setting), each
    /// preset and custom colours, as `Theme.preset-dark` holds them.
    fn fallbacks() -> Vec<colour::Rgb> {
        Accent::ALL
            .map(|a| colour::hex(preset(a).0))
            .into_iter()
            .chain(typed().map(|t| colour::hex(custom(t).0)))
            .collect()
    }

    fn degrees_apart(a: f32, b: f32) -> f32 {
        let d = (a - b).to_degrees().rem_euclid(360.0);
        d.min(360.0 - d)
    }

    #[test]
    fn grey_art_gives_the_lyrics_panel_the_accent_colour() {
        let grey = Lch {
            l: 0.5,
            c: 0.0,
            h: 0.0,
        };
        for accent in fallbacks() {
            let want = colour::to_lch(accent);
            if want.c < colour::NEUTRAL_CHROMA {
                continue;
            }
            for dark in [true, false] {
                let ink = colour::lyric_panel(colour::lyric_seed(grey, Some(accent)), dark);
                let got = colour::to_lch(ink.ground);
                assert!(
                    got.c >= 0.035,
                    "{accent:?} dark={dark}: a grey panel ({got:?})"
                );
                let off = degrees_apart(got.h, want.h);
                assert!(off <= 25.0, "{accent:?} dark={dark}: hue {off}° off");
            }
        }
    }

    #[test]
    fn from_the_cover_grey_and_missing_art_give_a_graphite_lyrics_panel() {
        let grey = Lch {
            l: 0.3,
            c: 0.01,
            h: 1.0,
        };
        for seed in [Some(grey), None] {
            let inks = lyric_inks_for(seed, None);
            for ink in [inks.dark, inks.light] {
                let g = ink.ground;
                let spread =
                    g.red().max(g.green()).max(g.blue()) - g.red().min(g.green()).min(g.blue());
                assert!(spread <= 4, "{seed:?}: not a grey panel: {g:?}");
                let white = contrast(to_rgb(ink.current), to_rgb(g));
                assert!(white >= colour::LYRIC_CURRENT, "{seed:?}: white at {white}");
            }
        }
    }

    #[test]
    fn colourful_art_keeps_its_own_lyrics_panel_whatever_the_accent() {
        let blue = Lch {
            l: 0.5,
            c: 0.12,
            h: 4.4,
        };
        for accent in fallbacks() {
            assert_eq!(colour::lyric_seed(blue, Some(accent)), blue);
        }
    }

    #[test]
    fn lyrics_on_an_accent_panel_keep_their_contrast_floors() {
        let grey = Lch {
            l: 0.2,
            c: 0.01,
            h: 1.0,
        };
        for accent in fallbacks() {
            for dark in [true, false] {
                let ink = colour::lyric_panel(colour::lyric_seed(grey, Some(accent)), dark);
                let what = format!("{accent:?} dark={dark}");
                let (c, n, p) = (
                    contrast(ink.current, ink.ground),
                    contrast(ink.next, ink.ground),
                    contrast(ink.past, ink.ground),
                );
                assert!(c >= colour::LYRIC_CURRENT, "{what}: current {c}");
                assert!(n >= colour::LYRIC_NEXT, "{what}: next {n}");
                assert!(p >= colour::LYRIC_PAST, "{what}: past {p}");
            }
        }
    }
}
