//! The player bar's visualizer (`ui/bar_scope.slint`; Settings › Window › Player bar
//! visualizer, `bar_visualizer`): off, the spectrum as full-bar bars with hanging peak caps and
//! a subtle bass-reactive floor glow, or the waveform as a full-bar oscilloscope line rendered
//! as a dual-bloom halo and lagged mirrored echo ribbon. Bars run left to right from bass to
//! treble, density-fitted to the player bar's width. The motion is Spotifast's player bar (MIT);
//! `featherplay_audio::Scope` has it.
//!
//! It costs nothing unless it's drawn: the output's tap (`featherplay_audio::set_scope`) and
//! the clock run only while the setting isn't Off, Windows' animation effects are on
//! (`Theme.motion`; without them it draws nothing, and the setting is kept), the bar is visible
//! (`BarScope.room`), a song plays and the window shows. Then a 30 fps clock reads the tap and
//! writes the bars, peak caps, bass level or line points into models, a row only when it
//! changed: plain rectangles (`bar_scope.slint`), as a path set anew each frame made the GPU
//! renderer open another 64 MB heap at 4K. How many bars and points there are follows the player
//! bar's width (`BarScope.span`). On a pause (or digital silence in Line mode) the bars, peak
//! caps and bass glow settle to rest while the line damps and fades out, and then the clock
//! stops until sound plays again.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use featherplay_audio::{Scope, set_scope};
use featherplay_store::BarVisualizer;
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::app::Ctx;
use crate::pages::settings;
use crate::ui::{AppWindow, BarScope, BarScopeMode, Theme};

/// One frame: 30 fps, the playing mark's rate.
const FRAME: Duration = Duration::from_millis(33);
/// How often the clock looks while the window is minimised and nothing will say when it's
/// back (`tick`).
const MINIMISED_LOOK: Duration = Duration::from_millis(500);
/// Bars: one every `BAR_SLOT` pixels of the player bar, between `MIN_BARS` and `MAX_BARS`
/// (128 matches the analysis' maximum band count).
const BAR_SLOT: f32 = 9.0;
const MIN_BARS: usize = 48;
const MAX_BARS: usize = 128;
/// Line: a point every `POINT_SLOT` pixels, between `MIN_POINTS` and `MAX_POINTS`.
const POINT_SLOT: f32 = 10.0;
const MIN_POINTS: usize = 64;
const MAX_POINTS: usize = 144;
/// Line opacity fade rates (per second): quick rise when sound arrives (~125 ms), gentle decay
/// when paused or during digital silence (~220 ms) while damping the trace toward the midline.
const LINE_FADE_IN: f32 = 8.0;
const LINE_FADE_OUT: f32 = 4.5;
const LINE_DAMP: f32 = 8.0;
/// Peak amplitude below which a waveform frame counts as digital silence (avoids a static flat
/// wire cutting across the bar during silent intros, outros or pause drain).
const LINE_SILENCE: f32 = 0.008;

/// How many of `slot` fit `span`, within `min` and `max`.
fn fit(span: f32, slot: f32, min: usize, max: usize) -> usize {
    ((span / slot).round() as usize).clamp(min, max)
}

/// Quantises a 0..1 bar or peak height onto 256ths so tiny jitter isn't pushed to the model;
/// values under a 64th drop to 0.
fn quantize_bar(v: f32) -> f32 {
    if v >= 1.0 / 64.0 {
        (v.min(1.0) * 256.0).round() / 256.0
    } else {
        0.0
    }
}

/// Quantises a 0..1 bass floor-glow level onto 128ths; values under a 64th drop to 0.
fn quantize_bass(v: f32) -> f32 {
    if v >= 1.0 / 64.0 {
        (v.min(1.0) * 128.0).round() / 128.0
    } else {
        0.0
    }
}

/// Fast attack on bass hits, gentler release so the floor glow breathes smoothly.
fn smooth_bass(prev: f32, target: f32) -> f32 {
    let next = if target >= prev {
        prev + (target - prev) * 0.65
    } else {
        prev + (target - prev) * 0.25
    };
    quantize_bass(next)
}

/// What one frame shows: the bars' heights and hanging peak caps (`0..1`, left = bass to
/// right = treble), the bass floor glow energy (`0..1`), or the line's points from -1 to 1
/// (`BarScope.points`), shown while `line` is on.
#[derive(Default)]
struct Shapes {
    bars: Vec<f32>,
    peaks: Vec<f32>,
    bass: f32,
    points: Vec<f32>,
    line: bool,
    line_alpha: f32,
}

impl Shapes {
    fn clear_bars(&mut self) {
        self.bars.fill(0.0);
        self.peaks.fill(0.0);
        self.bass = 0.0;
    }

    /// Fits the bars, peak caps and line points to a player bar `span` pixels wide.
    #[cfg(test)]
    fn fit(&mut self, span: f32) {
        self.fit_for(span, BarVisualizer::Blocks);
        self.fit_for(span, BarVisualizer::Line);
    }

    fn fit_for(&mut self, span: f32, mode: BarVisualizer) {
        match mode {
            BarVisualizer::Blocks => {
                let n = fit(span, BAR_SLOT, MIN_BARS, MAX_BARS);
                self.bars.resize(n, 0.0);
                self.peaks.resize(n, 0.0);
            }
            BarVisualizer::Line => {
                self.points
                    .resize(fit(span, POINT_SLOT, MIN_POINTS, MAX_POINTS), 0.0);
            }
            BarVisualizer::Off => {}
        }
    }

    /// The spectrum's `levels` and `peaks` (0 to 1, bass to treble, 1:1 left to right) on 256ths
    /// so a bar that barely moved isn't set again; under a 64th, none. `bass` (0 to 1) is
    /// quantised on 128ths.
    fn bars(&mut self, levels: &[f32], peaks: &[f32], bass: f32) {
        for (i, o) in self.bars.iter_mut().enumerate() {
            *o = quantize_bar(levels.get(i).copied().unwrap_or(0.0));
        }
        for (i, o) in self.peaks.iter_mut().enumerate() {
            *o = quantize_bar(peaks.get(i).copied().unwrap_or(0.0));
        }
        self.bass = quantize_bass(bass);
    }

    /// The waveform: `points` as the line, on 128ths.
    fn line(&mut self, points: &[f32]) {
        for (o, &p) in self.points.iter_mut().zip(points) {
            *o = (p * 128.0).round() / 128.0;
        }
        self.line = true;
    }

    /// Steps the line's opacity envelope over `dt` seconds: rises cleanly when `active` (audible
    /// non-silent audio), and otherwise gently damps the previous waveform toward the midline
    /// while fading opacity to 0 so pausing or silent gaps never leave a harsh flatline or pop.
    /// Returns true while the line is active or still fading out.
    fn step_line_fade(&mut self, active: bool, dt: f32) -> bool {
        if active {
            self.line_alpha = (self.line_alpha + LINE_FADE_IN * dt).min(1.0);
            self.line = true;
            return true;
        }
        if self.line_alpha <= 0.0 {
            self.line = false;
            return false;
        }
        self.line_alpha = (self.line_alpha - LINE_FADE_OUT * dt).max(0.0);
        if self.line_alpha < 1.0 / 128.0 {
            self.line_alpha = 0.0;
            self.points.fill(0.0);
            self.line = false;
            return false;
        }
        let damp = (-LINE_DAMP * dt).exp();
        for p in &mut self.points {
            *p = ((*p * damp) * 128.0).round() / 128.0;
        }
        self.line = true;
        true
    }

    /// Sets what changed in the active mode's model(s), leaving inactive models untouched on the
    /// hot 30 fps tick (mode switches call `clear_models` in `refresh`).
    fn sync_model(model: &Rows, values: &[f32]) {
        if model.row_count() != values.len() {
            model.set_vec(values.to_vec());
            return;
        }
        for (i, &v) in values.iter().enumerate() {
            if model.row_data(i) != Some(v) {
                model.set_row_data(i, v);
            }
        }
    }

    fn show_for(&self, ui: &AppWindow, mode: BarVisualizer) {
        MODELS.with(|(bars, peaks, points)| match mode {
            BarVisualizer::Blocks => {
                Self::sync_model(bars, &self.bars);
                Self::sync_model(peaks, &self.peaks);
            }
            BarVisualizer::Line => {
                Self::sync_model(points, &self.points);
            }
            BarVisualizer::Off => {
                if bars.row_count() != 0 {
                    bars.set_vec(Vec::new());
                }
                if peaks.row_count() != 0 {
                    peaks.set_vec(Vec::new());
                }
                if points.row_count() != 0 {
                    points.set_vec(Vec::new());
                }
            }
        });
        let data = ui.global::<BarScope>();
        if data.get_bass() != self.bass {
            data.set_bass(self.bass);
        }
        let alpha = (self.line_alpha.clamp(0.0, 1.0) * 128.0).round() / 128.0;
        if data.get_line_alpha() != alpha {
            data.set_line_alpha(alpha);
        }
        if data.get_line_on() != self.line {
            data.set_line_on(self.line);
        }
    }

    fn clear_all(&mut self, ui: &AppWindow) {
        self.bars.clear();
        self.peaks.clear();
        self.bass = 0.0;
        self.points.clear();
        self.line = false;
        self.line_alpha = 0.0;
        self.show_for(ui, BarVisualizer::Off);
    }
}

/// A model of one value a row: a bar's height, a peak cap's height or a point's.
type Rows = Rc<VecModel<f32>>;

thread_local! {
    /// The bars', peaks' and line's models, made once (`attach`) and fitted to the bar's width.
    static MODELS: (Rows, Rows, Rows) = Default::default();
}

/// Puts the models on `ui`'s `BarScope` (the window, or a snapshot's).
fn attach(ui: &AppWindow) {
    let data = ui.global::<BarScope>();
    MODELS.with(|(bars, peaks, points)| {
        data.set_bars(ModelRc::from(bars.clone()));
        data.set_peaks(ModelRc::from(peaks.clone()));
        data.set_points(ModelRc::from(points.clone()));
    });
}

struct State {
    /// The setting.
    setting: Cell<BarVisualizer>,
    /// Sound is coming out (`PlayerState::audible`).
    audible: Cell<bool>,
    timer: Timer,
    /// When the clock last ticked, for how far the bars fall; none until it ticks after a start.
    last: Cell<Option<Instant>>,
    scope: RefCell<Option<Scope>>,
    shapes: RefCell<Shapes>,
}

thread_local! {
    static STATE: Rc<State> = Rc::new(State {
        setting: Cell::new(BarVisualizer::Off),
        audible: Cell::new(false),
        timer: Timer::default(),
        last: Cell::new(None),
        scope: RefCell::default(),
        shapes: RefCell::default(),
    });
}

/// Once at startup, after the settings: shows the saved setting, and follows the bar's visibility.
pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    attach(&ui);
    let weak = Rc::downgrade(ctx);
    ui.global::<BarScope>().on_room_changed(move || {
        if let Some(ctx) = weak.upgrade() {
            refresh(&ctx);
        }
    });
    set(ctx, settings::bar_visualizer());
}

/// The setting changed (Settings' row): draws in the new mode, from rest, or stops.
pub fn set(ctx: &Rc<Ctx>, setting: BarVisualizer) {
    STATE.with(|s| {
        s.setting.set(setting);
        // A new mode starts from rest.
        s.scope.borrow_mut().take();
    });
    refresh(ctx);
}

/// The player's state changed: the clock runs while sound comes out.
pub fn player_changed(ctx: &Rc<Ctx>, audible: bool) {
    STATE.with(|s| s.audible.set(audible));
    wake(ctx);
}

/// The window shows again (from the tray or the taskbar): the clock comes back if sound plays.
pub fn showing(ctx: &Rc<Ctx>) {
    wake(ctx);
}

/// What draws now: the setting, unless there's no motion or the bar is hidden.
fn drawn(ui: &AppWindow, setting: BarVisualizer) -> BarVisualizer {
    let room = ui.global::<BarScope>().get_room();
    if ui.global::<Theme>().get_motion() && room {
        setting
    } else {
        BarVisualizer::Off
    }
}

/// Applies what draws: the mode on the bar, the tap and the analysis made or dropped, the
/// clock started or stopped.
fn refresh(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let state = STATE.with(Rc::clone);
    let mode = drawn(&ui, state.setting.get());
    // The clock starts again below (`wake`) if something draws.
    rest(&state);
    if mode == BarVisualizer::Off {
        // The scope holds an FFT and its buffers: dropped while nothing draws.
        state.scope.borrow_mut().take();
    }
    let mut shapes = state.shapes.borrow_mut();
    shapes.clear_all(&ui);
    drop(shapes);
    show_mode(&ui, mode);
    wake(ctx);
}

/// The mode.
fn show_mode(ui: &AppWindow, mode: BarVisualizer) {
    let data = ui.global::<BarScope>();
    data.set_mode(match mode {
        BarVisualizer::Off => BarScopeMode::Off,
        BarVisualizer::Blocks => BarScopeMode::Blocks,
        BarVisualizer::Line => BarScopeMode::Line,
    });
}

/// Whether the clock runs: only while something draws, sound plays and the window shows, and
/// on a pause until the bars and peak caps are at rest.
pub fn runs() -> bool {
    STATE.with(|s| s.timer.running())
}

/// Whether the output's tap and the analysis are on (`Scope` made).
pub fn analyses() -> bool {
    STATE.with(|s| s.scope.borrow().is_some())
}

/// For `--snapshot --visualizer`: the mode, drawn still from a deterministic musical spectrum
/// (with hanging peak caps and bass glow) or waveform, with no tap and no clock; drawn again as
/// the player bar's width changes.
pub fn show_still(ui: &AppWindow, mode: BarVisualizer) {
    attach(ui);
    if mode == BarVisualizer::Off {
        return;
    }
    show_mode(ui, mode);
    still(ui, mode);
    let weak = ui.as_weak();
    ui.global::<BarScope>().on_span_changed(move || {
        if let Some(ui) = weak.upgrade() {
            still(&ui, mode);
        }
    });
}

fn still(ui: &AppWindow, mode: BarVisualizer) {
    let mut shapes = Shapes::default();
    shapes.fit_for(ui.global::<BarScope>().get_span(), mode);
    if mode == BarVisualizer::Blocks {
        let n = shapes.bars.len();
        let denom = n.saturating_sub(1).max(1) as f32;
        let mut levels = Vec::with_capacity(n);
        let mut peaks = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / denom;
            let bass = 0.78 * (-((t - 0.055) / 0.13).powi(2)).exp();
            let low_mid = 0.56 * (-((t - 0.24) / 0.16).powi(2)).exp();
            let mid = 0.58 * (-((t - 0.48) / 0.18).powi(2)).exp();
            let hi_mid = 0.42 * (-((t - 0.72) / 0.16).powi(2)).exp();
            let air = 0.24 * (-((t - 0.90) / 0.11).powi(2)).exp();
            let base_env = bass
                .max(low_mid * 0.92)
                .max(mid * 0.90)
                .max(hi_mid * 0.88)
                .max(air * 0.85)
                + 0.12 * (1.0 - t);
            let fi = i as f32;
            let modulation = 0.13 * (t * 29.0 + 0.6).sin()
                + 0.09 * (t * 53.0 - 1.1).sin()
                + 0.065 * (t * 97.0 + 2.3).cos()
                + 0.055 * (fi * 1.85 + 0.4).sin()
                + 0.04 * (fi * 3.35 - 0.9).cos();
            let v = (base_env + modulation).clamp(0.06, 0.94);
            let decay_hang = 0.11 * (t * 21.0 + 2.2).sin().max(0.0).powf(1.6)
                + 0.08 * (t * 47.0 - 0.5).cos().max(0.0).powf(1.8)
                + 0.045 * (fi * 2.1 + 1.1).sin().max(0.0);
            levels.push(v);
            peaks.push((v + decay_hang).min(0.98));
        }
        shapes.bars(&levels, &peaks, 0.82);
    } else {
        let n = shapes.points.len();
        let denom = n.saturating_sub(1).max(1) as f32;
        let points: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / denom;
                let x = t * std::f32::consts::TAU;
                let phr = 0.66
                    + 0.34 * (-((t - 0.14) / 0.10).powi(2)).exp()
                    + 0.40 * (-((t - 0.40) / 0.12).powi(2)).exp()
                    + 0.38 * (-((t - 0.72) / 0.11).powi(2)).exp()
                    + 0.24 * (-((t - 0.90) / 0.07).powi(2)).exp()
                    - 0.18 * (-((t - 0.27) / 0.06).powi(2)).exp()
                    - 0.20 * (-((t - 0.58) / 0.06).powi(2)).exp();
                let raw = 0.52 * (2.5 * x + 0.4).sin()
                    + 0.30 * (7.0 * x - 0.9).sin()
                    + 0.20 * (15.0 * x + 1.5).sin()
                    + 0.11 * (29.0 * x - 0.3).sin()
                    + 0.06 * (53.0 * x + 2.2).sin();
                (raw * phr).clamp(-0.96, 0.96)
            })
            .collect();
        shapes.line(&points);
        shapes.line_alpha = 1.0;
    }
    shapes.show_for(ui, mode);
}

/// Starts the clock if it should run and doesn't.
fn wake(ctx: &Rc<Ctx>) {
    let state = STATE.with(Rc::clone);
    let Some(ui) = ctx.window() else { return };
    if drawn(&ui, state.setting.get()) == BarVisualizer::Off
        || !state.audible.get()
        || state.timer.running()
        || crate::memory::is_hidden()
    {
        return;
    }
    // The analysis is made on first use, and the tap turned on with it.
    state.scope.borrow_mut().get_or_insert_with(Scope::new);
    set_scope(true);
    state.last.set(None);
    let weak = Rc::downgrade(ctx);
    state.timer.start(TimerMode::Repeated, FRAME, move || {
        let Some(ctx) = weak.upgrade() else { return };
        tick(&ctx);
    });
}

/// Stops the clock and the tap; the analysis keeps where its bars were, for a quick return.
fn rest(state: &State) {
    state.timer.stop();
    set_scope(false);
}

fn tick(ctx: &Rc<Ctx>) {
    let state = STATE.with(Rc::clone);
    let Some(ui) = ctx.window() else { return };
    // In the tray or minimised on Windows (`memory::hidden`), nothing shows: the clock stops,
    // and comes back with the window (`showing`).
    if crate::memory::is_hidden() {
        rest(&state);
        return;
    }
    // Minimised where nothing says so when the window comes back (Linux and macOS have no
    // `when_minimised`): the clock only looks twice a second, and the tap rests meanwhile.
    if ui.window().is_minimized() {
        if state.timer.interval() != MINIMISED_LOOK {
            state.timer.set_interval(MINIMISED_LOOK);
            set_scope(false);
        }
        return;
    }
    if state.timer.interval() != FRAME {
        state.timer.set_interval(FRAME);
        set_scope(true);
        state.last.set(None);
    }
    let mut scope = state.scope.borrow_mut();
    let Some(scope) = scope.as_mut() else {
        rest(&state);
        return;
    };
    let now = Instant::now();
    let elapsed = state
        .last
        .replace(Some(now))
        .map_or(FRAME, |last| now.saturating_duration_since(last));
    let mode = drawn(&ui, state.setting.get());
    let span = ui.global::<BarScope>().get_span();
    let dt = elapsed.as_secs_f32().clamp(0.0, 0.25);
    let mut shapes = state.shapes.borrow_mut();
    shapes.fit_for(span, mode);
    let moving = match mode {
        BarVisualizer::Off => {
            shapes.clear_bars();
            shapes.line = false;
            shapes.line_alpha = 0.0;
            false
        }
        BarVisualizer::Blocks => {
            let prev_bass = shapes.bass;
            shapes.clear_bars();
            shapes.line = false;
            shapes.line_alpha = 0.0;
            let showing = scope.spectrum(shapes.bars.len(), dt);
            if showing {
                let bass = smooth_bass(prev_bass, scope.bass());
                shapes.bars(scope.levels(), scope.peaks(), bass);
            } else if prev_bass > 0.0 {
                shapes.bass = smooth_bass(prev_bass, 0.0);
            }
            showing || shapes.bass > 0.0
        }
        BarVisualizer::Line => {
            let active = if state.audible.get() {
                let (points, sounding) = scope.wave(shapes.points.len());
                let has_signal = sounding && points.iter().any(|p| p.abs() >= LINE_SILENCE);
                if has_signal {
                    shapes.line(points);
                }
                has_signal
            } else {
                false
            };
            shapes.step_line_fade(active, dt)
        }
    };
    shapes.show_for(&ui, mode);
    // At rest after a pause: the clock waits for the next sound (`player_changed`).
    if !moving && !state.audible.get() {
        rest(&state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_draws_nothing_and_a_flat_line() {
        let mut shapes = Shapes::default();
        shapes.fit(1080.0);
        let n = shapes.bars.len();
        shapes.bars(&vec![0.0; n], &vec![0.0; n], 0.0);
        shapes.line(&vec![0.0; shapes.points.len()]);
        assert_eq!(shapes.bass, 0.0);
        assert!(
            shapes
                .bars
                .iter()
                .chain(&shapes.peaks)
                .chain(&shapes.points)
                .all(|&v| v == 0.0)
        );
    }

    #[test]
    fn the_bars_and_points_fit_the_bar_width() {
        let mut shapes = Shapes::default();
        // 1100 px window: a 1080 px bar.
        shapes.fit(1080.0);
        assert_eq!((shapes.bars.len(), shapes.points.len()), (120, 108));
        assert_eq!(shapes.peaks.len(), shapes.bars.len());
        // 2560 px window: a 2540 px bar hits the caps cleanly.
        shapes.fit(2540.0);
        assert_eq!(
            (shapes.bars.len(), shapes.points.len()),
            (MAX_BARS, MAX_POINTS)
        );
        // Narrow bar keeps a crisp minimum, 4K never asks for more than the analysis gives.
        shapes.fit(40.0);
        assert_eq!(
            (shapes.bars.len(), shapes.points.len()),
            (MIN_BARS, MIN_POINTS)
        );
        shapes.fit(4000.0);
        assert_eq!(
            (shapes.bars.len(), shapes.points.len()),
            (MAX_BARS, MAX_POINTS)
        );
        const { assert!(MAX_BARS <= 128, "more bands than the analysis gives") };
    }

    #[test]
    fn bars_map_bass_to_treble_left_to_right_with_peak_caps() {
        let mut shapes = Shapes::default();
        shapes.fit(900.0);
        let n = shapes.bars.len();
        let levels: Vec<f32> = (0..n).map(|b| 1.0 - b as f32 / n as f32).collect();
        let peaks: Vec<f32> = levels.iter().map(|&v| (v + 0.1).min(1.0)).collect();
        shapes.bars(&levels, &peaks, 0.75);
        assert_eq!(shapes.bars[0], 1.0);
        assert!(
            shapes.bars[0] > shapes.bars[n / 2] && shapes.bars[n / 2] > shapes.bars[n - 1],
            "expected bass-to-treble left-to-right: {:?}",
            shapes.bars
        );
        assert!(
            shapes.peaks.iter().zip(&shapes.bars).all(|(&p, &b)| p >= b),
            "peak caps dropped below bars"
        );
        assert!(shapes.peaks[n / 2] > shapes.bars[n / 2]);
        assert_eq!(shapes.bass, 0.75);
    }

    #[test]
    fn line_fades_in_on_signal_and_damps_and_fades_out_on_pause_or_silence() {
        let mut shapes = Shapes::default();
        shapes.fit_for(1080.0, BarVisualizer::Line);
        let wave = vec![0.8; shapes.points.len()];
        shapes.line(&wave);
        // Active signal ramps opacity up to 1.0 smoothly.
        for _ in 0..6 {
            assert!(shapes.step_line_fade(true, 1.0 / 30.0));
        }
        assert_eq!(shapes.line_alpha, 1.0);
        assert!(shapes.line);

        // Pausing or hitting silence damps amplitude while fading opacity down without snapping.
        assert!(shapes.step_line_fade(false, 1.0 / 30.0));
        assert!(shapes.line_alpha < 1.0 && shapes.line_alpha > 0.0);
        assert!(shapes.points[0] < 0.8 && shapes.points[0] > 0.0);

        // Within ~300 ms it reaches full rest and clears points + line.
        let mut moving = true;
        for _ in 0..12 {
            moving = shapes.step_line_fade(false, 1.0 / 30.0);
        }
        assert!(!moving);
        assert_eq!(shapes.line_alpha, 0.0);
        assert!(!shapes.line);
        assert!(shapes.points.iter().all(|&p| p == 0.0));
    }

    #[test]
    fn bass_glow_decays_smoothly_to_rest_and_fit_for_only_resizes_active_mode() {
        let mut shapes = Shapes::default();
        shapes.fit_for(1080.0, BarVisualizer::Blocks);
        assert!(!shapes.bars.is_empty() && !shapes.peaks.is_empty());
        assert!(shapes.points.is_empty());

        // Fast attack on a bass hit.
        let mut bass = smooth_bass(0.0, 1.0);
        assert!(bass > 0.6, "expected fast attack: {bass}");
        bass = smooth_bass(bass, 1.0);
        assert!(bass > 0.85, "{bass}");

        // Release toward 0.0 steps down monotonically without snapping on the first frame,
        // reaching full rest well inside paused_idle's 800 ms window (< 20 frames at 30 fps).
        let mut prev = 1.0;
        let mut frames = 0;
        while prev > 0.0 && frames < 24 {
            let next = smooth_bass(prev, 0.0);
            assert!(next < prev, "bass stalled at {prev} -> {next}");
            if frames == 0 {
                assert!(next > 0.5, "bass snapped to rest on first frame: {next}");
            }
            prev = next;
            frames += 1;
        }
        assert_eq!(prev, 0.0);
        assert!(frames <= 16, "bass took {frames} frames to settle");
    }
}
