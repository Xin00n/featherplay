//! The player bar's visualizer: a tap on the output, and the analysis the window draws from.
//!
//! The tap is one ring per process, as there's one output: the output callback (`Bus::fill`)
//! writes the mix into it as mono, after the equalizer and the compressor and with the volume
//! taken back out, so the picture follows the sound's shape but not the slider. It writes only
//! while the visualizer is on (`set_scope`), and only stores atomics: nothing on the audio thread
//! locks or allocates. A reader may see a few samples of the next block mixed in; for a
//! picture that's harmless.
//!
//! The window reads the ring on its own clock through a `Scope`: the spectrum as bars spaced
//! by pitch (`spectrum`, with falling peak caps in `peaks` and low-band energy in `bass`), or
//! the latest stretch of the waveform (`wave`). When the output stops (a pause), the ring stops
//! moving: the bars and their caps fall to rest, and the line lies flat.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rustfft::algorithm::Radix4;
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftDirection};

/// Frames the ring holds: a power of two, more than one FFT.
const RING: usize = 4096;
/// The FFT's length: about 46 ms at 44.1 kHz, about 21 Hz a bin.
const FFT: usize = 2048;
/// The lowest and highest frequencies the bands cover.
const LOW_HZ: f32 = 40.0;
const HIGH_HZ: f32 = 16_000.0;
/// The level a band shows as empty, and as full, in dB of a full-scale sine.
const FLOOR_DB: f32 = -66.0;
const CEIL_DB: f32 = -6.0;

static SAMPLES: [AtomicU32; RING] = [const { AtomicU32::new(0) }; RING];
/// Frames written since the start, wrapping; the next one goes at `WRITTEN % RING`.
static WRITTEN: AtomicUsize = AtomicUsize::new(0);
static RATE: AtomicU32 = AtomicU32::new(48_000);
static ON: AtomicBool = AtomicBool::new(false);
/// `WRITTEN` when the tap last came on: frames before it are from an earlier play, and read as
/// silence.
static ENABLED_AT: AtomicUsize = AtomicUsize::new(0);
/// The output counts as stopped once nothing new came for this long. An output callback can
/// fill a whole device buffer at once (4,096 frames, about 43 ms at 96 kHz), longer than a
/// frame of the window's clock, so a tick between two callbacks reads the latest samples again
/// rather than silence.
const STOPPED: Duration = Duration::from_millis(150);

/// Turns the tap on or off. Off, the output callback skips it.
pub fn set_scope(on: bool) {
    if on && !ON.load(Ordering::Relaxed) {
        ENABLED_AT.store(WRITTEN.load(Ordering::Acquire), Ordering::Relaxed);
    }
    ON.store(on, Ordering::Relaxed);
}

/// From the output callback: `buf` is interleaved, whole frames of `channels`, after the master
/// bus at volume `gain`.
pub(crate) fn feed(buf: &[f32], channels: usize, gain: f32, rate: u32) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    RATE.store(rate, Ordering::Relaxed);
    // Muted, there's nothing to undo the volume from: the picture rests, as the sound does.
    // Anything above it is undone, however low: the slider's 2 % is a gain of 8e-6 (its cube).
    let undo = if gain > f32::MIN_POSITIVE {
        1.0 / gain
    } else {
        0.0
    };
    let scale = undo / channels as f32;
    let mut at = WRITTEN.load(Ordering::Relaxed);
    for frame in buf.chunks_exact(channels) {
        let mono = frame.iter().sum::<f32>() * scale;
        SAMPLES[at % RING].store(mono.to_bits(), Ordering::Relaxed);
        at = at.wrapping_add(1);
    }
    WRITTEN.store(at, Ordering::Release);
}

/// Lazily allocated FFT planner state and scratch buffers, created on the first `spectrum()`
/// call so Line mode never allocates them.
struct FftState {
    fft: Radix4<f32>,
    window: Vec<f32>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl FftState {
    fn new() -> Self {
        // Radix-4 alone, scalar: the planner would bring every SIMD algorithm into the exe
        // (about 0.8 MB) for one 2,048-point FFT 30 times a second, a few microseconds each.
        let fft = Radix4::new(FFT, FftDirection::Forward);
        let scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        // Hann: keeps a loud band from smearing over its quiet neighbours.
        let window = (0..FFT)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos())
            .collect();
        FftState {
            fft,
            window,
            buf: vec![Complex32::default(); FFT],
            scratch,
        }
    }
}

/// Reads the ring for the window, on the window's thread. Holds its FFT and buffers (made lazily
/// on the first `spectrum` call), and the bars, peak caps and waveform state it showed last,
/// which move from there.
///
/// The motion is Spotifast's player bar (MIT), itself Winamp's classic analyser and scope: a
/// bar jumps up to its band at once and falls at `FALL`, while its peak cap hangs for
/// `PEAK_HOLD` seconds and then accelerates down under `PEAK_GRAVITY`. `bass()` reports the
/// mean energy of the lowest eighth of the bars. The line locks to a rising zero-crossing,
/// anti-alias downsamples across each `SCOPE_STEP` window, normalises level with a gentle
/// auto-gain envelope into soft `tanh`, and smooths lightly across frames so real music flows
/// without 30 fps phase jitter or aliasing spikes.
pub struct Scope {
    fft: Option<FftState>,
    samples: Vec<f32>,
    /// The ring's count at the last read, and when it last moved: unchanged for `STOPPED`
    /// means the output stopped.
    seen: usize,
    moved: Option<Instant>,
    levels: Vec<f32>,
    peaks: Vec<f32>,
    held: Vec<f32>,
    speed: Vec<f32>,
    points: Vec<f32>,
    /// Auto-gain peak envelope for `wave()` so loud tracks keep crests and quiet ones still read.
    wave_env: f32,
    wave_primed: bool,
}

/// How fast a bar falls, in heights a second: two thirds of Winamp's (twelve sixteenths of a
/// row a sixtieth of a second, over fifteen rows), so a beat's bars settle rather than flicker.
const FALL: f32 = 0.75 / 15.0 * 60.0 * 2.0 / 3.0;
/// Seconds a peak cap hangs above its bar before falling.
const PEAK_HOLD: f32 = 0.35;
/// Downward acceleration of a peak cap once its hold expires, in heights a second squared,
/// crisp enough that caps settle smoothly after a pause.
const PEAK_GRAVITY: f32 = 3.2;
/// Musical high-frequency tilt across the spectrum (0 dB at `LOW_HZ` up to `TILT_DB` at
/// `HIGH_HZ`), countering music's natural pink-noise rolloff so the right third of the bar stays
/// lively.
const TILT_DB: f32 = 6.5;
/// Waveform stride: 6 samples per point (~18 ms across 144 points at 48 kHz, nearly a full
/// 55 Hz bass cycle) with triangle-weighted downsampling and rising zero-crossing lock.
const SCOPE_STEP: usize = 6;
/// Auto-gain target and bounds for the waveform before soft `tanh`.
const WAVE_TARGET: f32 = 0.72;
const WAVE_ENV_FLOOR: f32 = 0.14;
const WAVE_GAIN_MIN: f32 = 1.25;
const WAVE_GAIN_MAX: f32 = 4.8;
/// Frame-to-frame blend for the waveform (new frame share): keeps transients snappy while
/// taming 30 fps flicker.
const WAVE_BLEND: f32 = 0.62;
/// Below this a bar or peak cap is at rest.
const REST: f32 = 0.01;

impl Default for Scope {
    fn default() -> Self {
        Scope::new()
    }
}

impl Scope {
    pub fn new() -> Scope {
        Scope {
            fft: None,
            samples: vec![0.0; FFT],
            seen: WRITTEN.load(Ordering::Relaxed),
            moved: None,
            levels: Vec::new(),
            peaks: Vec::new(),
            held: Vec::new(),
            speed: Vec::new(),
            points: Vec::new(),
            wave_env: 0.25,
            wave_primed: false,
        }
    }

    /// The latest `n` frames (at most `FFT`) into `samples`; false when nothing new came for
    /// `STOPPED` (the output stopped), and then they're silence. Frames from before the tap
    /// came on are silence too.
    fn read(&mut self, n: usize) -> bool {
        self.read_at(n, Instant::now())
    }

    fn read_at(&mut self, n: usize, now: Instant) -> bool {
        let n = n.min(FFT);
        let written = WRITTEN.load(Ordering::Acquire);
        if written != self.seen {
            self.seen = written;
            self.moved = Some(now);
        }
        let fresh = self
            .moved
            .is_some_and(|t| now.saturating_duration_since(t) < STOPPED);
        let out = &mut self.samples[..n];
        if !fresh {
            out.fill(0.0);
            return false;
        }
        // Only what was written since the tap came on: the rest of the ring is older.
        let since = written.wrapping_sub(ENABLED_AT.load(Ordering::Relaxed));
        let old = n.saturating_sub(since);
        out[..old].fill(0.0);
        let start = written.wrapping_sub(n);
        for (i, s) in out.iter_mut().enumerate().skip(old) {
            *s = f32::from_bits(SAMPLES[start.wrapping_add(i) % RING].load(Ordering::Relaxed));
        }
        true
    }

    /// Moves `bands` bars and their peak caps (at most 128) on by `elapsed` seconds toward the
    /// latest spectrum, spaced by pitch, low to high (`levels`, `peaks`, `bass`). True while any
    /// bar or cap shows.
    pub fn spectrum(&mut self, bands: usize, elapsed: f32) -> bool {
        let bands = bands.min(128);
        self.levels.resize(bands, 0.0);
        self.peaks.resize(bands, 0.0);
        self.held.resize(bands, 0.0);
        self.speed.resize(bands, 0.0);
        let mut target = [0.0f32; 128];
        let target = &mut target[..bands];
        if self.read(FFT) {
            let state = self.fft.get_or_insert_with(FftState::new);
            for ((c, &s), &w) in state.buf.iter_mut().zip(&self.samples).zip(&state.window) {
                *c = Complex32::new(s * w, 0.0);
            }
            state
                .fft
                .process_with_scratch(&mut state.buf, &mut state.scratch);
            let rate = RATE.load(Ordering::Relaxed).max(8_000) as f32;
            bands_from(&state.buf[..FFT / 2], rate, target);
        }
        step(
            target,
            elapsed.clamp(0.0, 0.25),
            &mut self.levels,
            &mut self.peaks,
            &mut self.held,
            &mut self.speed,
        )
    }

    /// The bars, from 0 to 1, as `spectrum` last left them.
    pub fn levels(&self) -> &[f32] {
        &self.levels
    }

    /// The peak caps, from 0 to 1, as `spectrum` last left them.
    pub fn peaks(&self) -> &[f32] {
        &self.peaks
    }

    /// The mean energy of the lowest eighth of the spectrum bars, from 0 to 1 (0 when empty).
    pub fn bass(&self) -> f32 {
        if self.levels.is_empty() {
            return 0.0;
        }
        let n = (self.levels.len() / 8).clamp(1, self.levels.len());
        let sum: f32 = self.levels[..n].iter().sum();
        (sum / n as f32).clamp(0.0, 1.0)
    }

    /// The latest stretch of the waveform as `points` values from -1 to 1, locked to a rising
    /// zero-crossing, triangle-downsampled across `SCOPE_STEP` samples, lightly spatially and
    /// temporally smoothed, and shaped by a gentle auto-gain `tanh`. True while sound comes out.
    pub fn wave(&mut self, points: usize) -> (&[f32], bool) {
        let points = points.min(FFT / SCOPE_STEP);
        let resized = self.points.len() != points;
        if resized {
            self.points.resize(points, 0.0);
            self.wave_primed = false;
        }
        let span = points * SCOPE_STEP;
        let need = (span + 600).min(FFT);
        let fresh = self.read(need);
        if !fresh || points == 0 {
            self.points.fill(0.0);
            self.wave_primed = false;
            return (&self.points, false);
        }
        let samples = &self.samples[..need];
        let start = trigger_start(samples, span);
        // Triangle-weighted downsample over each `SCOPE_STEP` (6-sample) window to suppress
        // high-frequency aliasing spikes.
        const WEIGHTS: [f32; SCOPE_STEP] = [1.0, 2.0, 3.0, 3.0, 2.0, 1.0];
        const WEIGHT_SUM: f32 = 12.0;
        let mut raw = [0.0f32; FFT / SCOPE_STEP];
        let raw = &mut raw[..points];
        let mut peak = 0.0f32;
        let (chunks, _) = samples[start..start + span].as_chunks::<SCOPE_STEP>();
        for (slot, chunk) in raw.iter_mut().zip(chunks) {
            let mut acc = 0.0f32;
            for (&s, &w) in chunk.iter().zip(&WEIGHTS) {
                acc += s * w;
            }
            let v = acc / WEIGHT_SUM;
            peak = peak.max(v.abs());
            *slot = v;
        }
        // Auto-gain envelope: fast attack on loud hits, slow release during quieter passages.
        if peak > self.wave_env {
            self.wave_env += (peak - self.wave_env) * 0.35;
        } else {
            self.wave_env += (peak - self.wave_env) * 0.04;
        }
        let gain =
            (WAVE_TARGET / self.wave_env.max(WAVE_ENV_FLOOR)).clamp(WAVE_GAIN_MIN, WAVE_GAIN_MAX);
        // Light 3-tap spatial smooth [0.2, 0.6, 0.2] for organic curves without blurring
        // transients, fused directly into the shaped output to avoid a second buffer.
        for (i, dst) in self.points.iter_mut().enumerate() {
            let prev = raw[i.saturating_sub(1)];
            let next = raw[(i + 1).min(points - 1)];
            let s = 0.2 * prev + 0.6 * raw[i] + 0.2 * next;
            let shaped = (s * gain).tanh();
            *dst = if self.wave_primed {
                *dst + (shaped - *dst) * WAVE_BLEND
            } else {
                shaped
            };
        }
        self.wave_primed = true;
        (&self.points, true)
    }
}

/// Finds a rising zero-crossing near the latest `span` samples of `samples` so periodic bass and
/// vocal waves stay phase-anchored between 30 fps frames instead of jumping horizontally.
fn trigger_start(samples: &[f32], span: usize) -> usize {
    let max_start = samples.len().saturating_sub(span);
    if max_start <= 4 {
        return max_start;
    }
    // Search the newest ~600 samples of headroom (keeps latency under ~12 ms at 48 kHz).
    let search_lo = max_start.saturating_sub(600).max(2);
    let search_hi = max_start.saturating_sub(1);
    let mut best_idx = max_start;
    let mut best_slope = 0.0f32;
    for (offset, w) in samples[search_lo - 2..search_hi + 1].windows(4).enumerate() {
        // Pair-averaged neighbours keep high-frequency hiss from false-triggering.
        let prev = 0.5 * (w[0] + w[1]);
        let curr = 0.5 * (w[2] + w[3]);
        if prev <= 0.0 && curr > 0.0 {
            let slope = curr - prev;
            if slope > best_slope {
                best_slope = slope;
                best_idx = search_lo + offset;
            }
        }
    }
    best_idx
}

/// One step of the bars and their peak caps toward `target` over `elapsed` seconds: bars rise
/// at once and fall at `FALL`; caps hang for `PEAK_HOLD` seconds and then accelerate down under
/// `PEAK_GRAVITY`, never below their bar. True while any bar or cap shows.
fn step(
    target: &[f32],
    elapsed: f32,
    levels: &mut [f32],
    peaks: &mut [f32],
    held: &mut [f32],
    speed: &mut [f32],
) -> bool {
    let n = target
        .len()
        .min(levels.len())
        .min(peaks.len())
        .min(held.len())
        .min(speed.len());
    let fall = FALL * elapsed;
    let gravity = PEAK_GRAVITY * elapsed;
    let mut showing = false;
    for i in 0..n {
        let level = (levels[i] - fall).max(target[i]);
        let level = if level < REST { 0.0 } else { level };
        levels[i] = level;
        if level >= peaks[i] {
            peaks[i] = level;
            held[i] = 0.0;
            speed[i] = 0.0;
        } else if held[i] < PEAK_HOLD {
            held[i] += elapsed;
        } else {
            speed[i] += gravity;
            peaks[i] = (peaks[i] - speed[i] * elapsed).max(level);
        }
        if peaks[i] < REST {
            peaks[i] = 0.0;
        }
        showing |= level > 0.0 || peaks[i] > 0.0;
    }
    showing
}

/// Sums the FFT's `bins` (the first half) at `rate` into `out`, each band a slice of the range
/// from `LOW_HZ` to `HIGH_HZ` equal in pitch, as levels from 0 to 1.
fn bands_from(bins: &[Complex32], rate: f32, out: &mut [f32]) {
    let n = out.len();
    if n == 0 || bins.len() < 2 || !rate.is_finite() || rate <= 0.0 {
        out.fill(0.0);
        return;
    }
    let hz_per_bin = rate / FFT as f32;
    let ratio = (HIGH_HZ / LOW_HZ).powf(1.0 / n as f32);
    // A full-scale sine through the Hann window peaks at FFT / 4 in its bin.
    let full = FFT as f32 / 4.0;
    let mut lo_hz = LOW_HZ;
    let denom = n.saturating_sub(1).max(1) as f32;
    for (idx, level) in out.iter_mut().enumerate() {
        let hi_hz = lo_hz * ratio;
        let peak = if hi_hz - lo_hz < hz_per_bin {
            // Narrower than a bin (the bass): read between the two nearest at its middle, so
            // neighbouring bars don't show one bin twice.
            let at = ((lo_hz * hi_hz).sqrt() / hz_per_bin).clamp(0.0, (bins.len() - 2) as f32);
            let (i, f) = (at as usize, at.fract());
            bins[i].norm_sqr().sqrt() * (1.0 - f) + bins[i + 1].norm_sqr().sqrt() * f
        } else {
            let lo = ((lo_hz / hz_per_bin) as usize).min(bins.len() - 1);
            let hi = ((hi_hz / hz_per_bin).ceil() as usize).clamp(lo + 1, bins.len());
            // The loudest bin in the band: a band of many bins isn't louder for being wide.
            // Compare squared magnitudes and take one sqrt per band instead of hypot per bin.
            bins[lo..hi]
                .iter()
                .map(|c| c.norm_sqr())
                .fold(0.0f32, f32::max)
                .sqrt()
        } / full;
        let tilt = TILT_DB * (idx as f32 / denom);
        let db = 20.0 * peak.max(1e-9).log10() + tilt;
        *level = ((db - FLOOR_DB) / (CEIL_DB - FLOOR_DB)).clamp(0.0, 1.0);
        lo_hz = hi_hz;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, rate: f32, amp: f32) -> Vec<Complex32> {
        let window: Vec<f32> = (0..FFT)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos())
            .collect();
        let mut buf: Vec<Complex32> = (0..FFT)
            .map(|i| {
                let s = amp * (std::f32::consts::TAU * hz * i as f32 / rate).sin();
                Complex32::new(s * window[i], 0.0)
            })
            .collect();
        Radix4::new(FFT, FftDirection::Forward).process(&mut buf);
        buf
    }

    #[test]
    fn a_tone_lights_its_own_band_and_not_the_far_ones() {
        let rate = 48_000.0;
        let mut bands = [0.0; 24];
        bands_from(&sine(1_000.0, rate, 0.5)[..FFT / 2], rate, &mut bands);
        let loudest =
            bands.iter().enumerate().fold(
                (0, 0.0),
                |(bi, bv), (i, &v)| if v > bv { (i, v) } else { (bi, bv) },
            );
        // 1 kHz is log(1000/40) / log(16000/40) of the way along: band 12 of 24.
        assert!((11..=13).contains(&loudest.0), "{bands:?}");
        assert!(loudest.1 > 0.8, "{bands:?}");
        assert!(bands[0] < 0.2 && bands[23] < 0.2, "{bands:?}");
    }

    #[test]
    fn a_bar_rises_at_once_and_falls_at_its_pace_to_rest() {
        let mut levels = vec![0.0];
        let mut peaks = vec![0.0];
        let mut held = vec![0.0];
        let mut speed = vec![0.0];

        assert!(step(
            &[1.0],
            0.0,
            &mut levels,
            &mut peaks,
            &mut held,
            &mut speed
        ));
        assert_eq!(levels[0], 1.0);
        assert_eq!(peaks[0], 1.0);

        // A tenth of a second of silence: the bar falls at `FALL`, while the cap hangs.
        assert!(step(
            &[0.0],
            0.1,
            &mut levels,
            &mut peaks,
            &mut held,
            &mut speed
        ));
        assert!((levels[0] - (1.0 - FALL * 0.1)).abs() < 1e-6, "{levels:?}");
        assert_eq!(peaks[0], 1.0);
        assert!((held[0] - 0.1).abs() < 1e-6, "{held:?}");
        assert_eq!(speed[0], 0.0);

        // Reaching `PEAK_HOLD`: still holding on this step, then drops under `PEAK_GRAVITY`.
        assert!(step(
            &[0.0],
            PEAK_HOLD - 0.1,
            &mut levels,
            &mut peaks,
            &mut held,
            &mut speed
        ));
        assert_eq!(peaks[0], 1.0);

        let dt = 0.1;
        assert!(step(
            &[0.0],
            dt,
            &mut levels,
            &mut peaks,
            &mut held,
            &mut speed
        ));
        let drop1 = 1.0 - peaks[0];
        let expected_drop1 = PEAK_GRAVITY * dt * dt;
        assert!(
            (drop1 - expected_drop1).abs() < 1e-6,
            "drop1={drop1} expected={expected_drop1}"
        );

        let prev_peak = peaks[0];
        assert!(step(
            &[0.0],
            dt,
            &mut levels,
            &mut peaks,
            &mut held,
            &mut speed
        ));
        let drop2 = prev_peak - peaks[0];
        assert!(drop2 > drop1, "cap should accelerate: {drop1} -> {drop2}");

        // While the bar holds at a mid level, the falling cap stops at the bar, never below it.
        for _ in 0..30 {
            assert!(step(
                &[0.5],
                1.0 / 30.0,
                &mut levels,
                &mut peaks,
                &mut held,
                &mut speed
            ));
            assert!(
                peaks[0] >= levels[0],
                "cap fell below bar: peak={} level={}",
                peaks[0],
                levels[0]
            );
        }
        assert_eq!(levels[0], 0.5);
        assert_eq!(peaks[0], 0.5);

        // And both bar and cap come to rest at 0.0, so `showing` turns false.
        let mut showing = true;
        for _ in 0..60 {
            showing = step(
                &[0.0],
                1.0 / 30.0,
                &mut levels,
                &mut peaks,
                &mut held,
                &mut speed,
            );
            assert!(peaks[0] >= levels[0]);
        }
        assert!(!showing && levels[0] == 0.0 && peaks[0] == 0.0);
    }

    #[test]
    fn bass_reads_lowest_eighth_and_zero_when_empty_or_silent() {
        let mut scope = Scope::new();
        assert_eq!(scope.bass(), 0.0);
        assert!(scope.peaks().is_empty());

        // Silent spectrum leaves bass at 0.0.
        scope.levels = vec![0.0; 24];
        assert_eq!(scope.bass(), 0.0);

        // Lowest eighth of 24 bands is 3 bands; higher bands do not affect bass().
        scope.levels = vec![1.0; 24];
        scope.levels[0] = 0.6;
        scope.levels[1] = 0.9;
        scope.levels[2] = 0.3;
        assert!((scope.bass() - 0.6).abs() < 1e-6, "{}", scope.bass());

        // Fewer than 8 bands still averages at least 1 band.
        scope.levels = vec![0.4, 1.0, 1.0, 1.0];
        assert!((scope.bass() - 0.4).abs() < 1e-6, "{}", scope.bass());

        // Real bass tone lights bass() and peaks() through spectrum().
        set_scope(true);
        let mut live = Scope::new();
        let frames: Vec<f32> = (0..FFT)
            .flat_map(|i| {
                let s = 0.5 * (std::f32::consts::TAU * 60.0 * i as f32 / 48_000.0).sin();
                [s, s]
            })
            .collect();
        feed(&frames, 2, 1.0, 48_000);
        assert!(live.spectrum(24, 1.0 / 30.0));
        assert!(live.bass() > 0.3, "expected bass energy: {}", live.bass());
        assert_eq!(live.peaks().len(), 24);
        assert_eq!(live.peaks(), live.levels());
    }

    #[test]
    fn the_bass_bars_dont_repeat_a_bin() {
        let rate = 48_000.0;
        let mut bands = [0.0; 75];
        bands_from(&sine(60.0, rate, 0.5)[..FFT / 2], rate, &mut bands);
        assert!(
            bands[..10].windows(2).all(|w| w[0] != w[1]),
            "{:?}",
            &bands[..10]
        );
    }

    #[test]
    fn a_low_volume_is_taken_back_out() {
        // 2 % on the slider: a gain of 0.02 cubed. The tap sees the sound as at full volume.
        let gain = 0.02f32.powi(3);
        set_scope(true);
        let mut scope = Scope::new();
        let frames: Vec<f32> = (0..FFT)
            .flat_map(|i| {
                let s = 0.5 * (std::f32::consts::TAU * 1_000.0 * i as f32 / 48_000.0).sin();
                [s * gain, s * gain]
            })
            .collect();
        feed(&frames, 2, gain, 48_000);
        assert!(scope.read(FFT));
        let peak = scope.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.01, "{peak}");
    }

    #[test]
    fn a_tick_between_two_callbacks_reads_the_latest_sound_again() {
        set_scope(true);
        let mut scope = Scope::new();
        let t0 = Instant::now();
        feed(&[0.25; 2 * FFT], 2, 1.0, 48_000);
        assert!(scope.read_at(FFT, t0));
        // No callback since: within `STOPPED` the same samples, not silence.
        assert!(scope.read_at(FFT, t0 + Duration::from_millis(40)));
        assert!(scope.samples.iter().all(|&s| s == 0.25));
        // Nothing for longer: the output stopped.
        assert!(!scope.read_at(FFT, t0 + STOPPED + Duration::from_millis(1)));
        assert!(scope.samples.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn frames_from_before_the_tap_came_on_are_silence() {
        set_scope(true);
        feed(&[0.5; 2 * FFT], 2, 1.0, 48_000);
        set_scope(false);
        set_scope(true);
        let mut scope = Scope::new();
        // One short callback since it came back on: the rest of the window is the old play's.
        feed(&[0.25; 2 * 64], 2, 1.0, 48_000);
        assert!(scope.read_at(FFT, Instant::now()));
        assert!(scope.samples[..FFT - 64].iter().all(|&s| s == 0.0));
        assert!(scope.samples[FFT - 64..].iter().all(|&s| s == 0.25));
    }

    #[test]
    fn the_line_shows_a_quiet_song_and_rounds_off_a_loud_one() {
        set_scope(true);
        let mut scope = Scope::new();
        feed(&[0.1; 2 * FFT], 2, 1.0, 48_000);
        let (points, sounding) = scope.wave(16);
        assert!(sounding && points.iter().all(|&p| p > 0.25), "{points:?}");
        // Loud input settles smoothly toward < 1.0 without overflowing.
        for _ in 0..4 {
            feed(&[3.0; 2 * FFT], 2, 1.0, 48_000);
            let (points, _) = scope.wave(16);
            assert!(points.iter().all(|&p| p <= 1.0 && p > 0.5), "{points:?}");
        }
        assert!(scope.points.iter().all(|&p| p > 0.95 && p <= 1.0));
    }

    #[test]
    fn wave_trigger_locks_a_sine_to_a_rising_zero_crossing() {
        let rate = 48_000.0;
        let freq = 120.0;
        let samples: Vec<f32> = (0..FFT)
            .map(|i| 0.5 * (std::f32::consts::TAU * freq * i as f32 / rate + 1.7).sin())
            .collect();
        let start = trigger_start(&samples, 128 * SCOPE_STEP);
        let before = 0.5 * (samples[start - 2] + samples[start - 1]);
        let after = 0.5 * (samples[start] + samples[start + 1]);
        assert!(
            before <= 0.0 && after > 0.0,
            "start={start} {before}->{after}"
        );
    }

    #[test]
    fn silence_shows_nothing() {
        let mut bands = [1.0; 16];
        bands_from(&vec![Complex32::default(); FFT / 2], 44_100.0, &mut bands);
        assert!(bands.iter().all(|&b| b == 0.0));
    }

    #[test]
    fn wave_stays_lazy_on_fft_and_phase_locks_on_partial_read() {
        set_scope(true);
        let mut scope = Scope::new();
        assert!(scope.fft.is_none());

        let rate = 48_000.0;
        let freq = 120.0;
        let frames: Vec<f32> = (0..FFT)
            .flat_map(|i| {
                let s = 0.5 * (std::f32::consts::TAU * freq * i as f32 / rate + 1.7).sin();
                [s, s]
            })
            .collect();
        feed(&frames, 2, 1.0, 48_000);

        let points_n = 128;
        let (points, sounding) = scope.wave(points_n);
        assert!(sounding);
        assert_eq!(points.len(), points_n);
        // Phase-locked to a rising zero-crossing: starts rising cleanly into positive territory.
        assert!(
            points[0] < points[2] && points[2] > 0.0,
            "expected rising phase lock: {:?}",
            &points[..6]
        );
        // Line mode must never allocate the FFT state.
        assert!(scope.fft.is_none());

        // First spectrum() call initializes the FFT state lazily.
        assert!(scope.spectrum(24, 1.0 / 30.0));
        assert!(scope.fft.is_some());
    }

    #[test]
    fn trigger_start_handles_tight_headroom_and_short_buffers() {
        // need <= span returns 0 without panicking.
        assert_eq!(trigger_start(&[0.5; 100], 100), 0);
        assert_eq!(trigger_start(&[0.5; 64], 100), 0);

        // Full 600-sample headroom slice (as Scope::wave passes) still phase-locks cleanly.
        let span = 128 * SCOPE_STEP;
        let need = (span + 600).min(FFT);
        let samples: Vec<f32> = (0..need)
            .map(|i| 0.5 * (std::f32::consts::TAU * 120.0 * i as f32 / 48_000.0 + 2.3).sin())
            .collect();
        let start = trigger_start(&samples, span);
        assert!(start + span <= need);
        let before = 0.5 * (samples[start - 2] + samples[start - 1]);
        let after = 0.5 * (samples[start] + samples[start + 1]);
        assert!(
            before <= 0.0 && after > 0.0,
            "start={start} {before}->{after}"
        );
    }
}
