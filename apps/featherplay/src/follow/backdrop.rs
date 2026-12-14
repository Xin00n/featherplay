//! Now playing's ground, the maths: one calm field of the song's cover per theme (`Field`),
//! and from it everything the page sits on.
//!
//! The field is the cover at `SMALL` pixels a side, blurred wide (a box blur run three times,
//! about a Gaussian of 15 % of the cover, so no shape survives), each part keeping its own hue
//! but toned into a narrow band of lightness with its chroma capped: dark (`tone`), or near
//! white. Made once per cover with its colour (`follow`), from the same small decode, off the
//! UI thread. From it:
//! - `Field::stops`: three colours down the page, drawn as solid bands until the picture's
//!   own (`bands`, for the page's size) are known, while there's no picture yet;
//! - `Field::ink`: the lyrics' three levels, each keeping its floor (`colour::LYRIC_*`) against
//!   the field's worst pixel, the bands' and the picture's alike, so nothing changes colour
//!   when the picture comes in;
//! - the picture (`bake`), under the whole page in both views: the field taken to a `GRID`
//!   grid (bilinear, then smoothed) and scaled to the page, the cover kept square (its middle
//!   `KEEP` across the page's longer side). It's made as a bank of rows (`Layout`): one row
//!   for every few down the page, at the page's full width, dithered against banding, and the
//!   renderer copies each of the page's rows from its block's row, shifted a few pixels so no
//!   two rows show the same dither. A blurred field has nothing to lose between rows, so the
//!   bank is a few MB at 4K where the whole picture was 32, and a copy is all a frame costs
//!   (Skia's scaled draws ran 10-45 ms over a 4K page). With it, the two strips the lines
//!   fade into at the top and bottom of the lyrics, cut from the rows as the page shows them.
//!   Made once per song (and again for a new theme or a new size) on tokio's blocking pool
//!   (`pages::now_playing::backdrop`).
//!
//! Pure.

use std::ops::{Deref, Range};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};

use image::imageops::FilterType;
use image::{ImageBuffer, Rgba};

use super::colour::{self, Lch, LyricInk, Rgb};

/// The cover is shrunk to this many pixels a side, and blurred and toned there.
pub const SMALL: usize = 24;
/// The box blur's radius in the small picture, run three times: about a Gaussian of
/// sigma √(r² + r) ≈ 3.5 px, 15 % of the cover.
const RADIUS: usize = 3;
/// The picture's grid: the small picture taken up 4× and smoothed, so the scaling up
/// to the page shows no cells (24 across a 4K page are 160 px each, and bilinear's kinks show
/// as stripes on a field this smooth).
const GRID: usize = 96;
/// The share of the cover across the page's longer side: its middle, larger, never stretched.
const KEEP: f32 = 0.8;
/// The contrast an ink keeps above its floor, as a factor: the scaling up mixes neighbouring
/// pixels, and the dither and the rounding to 8 bits move each by up to a level.
const HEADROOM: f32 = 1.04;

/// One theme's field of a cover, and what the page takes from it (all 8 bits a channel but
/// `small` and `grid`).
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The cover, `SMALL` × `SMALL`, blurred and toned: the picture's source.
    pub small: Vec<Rgb>,
    /// `small` taken up to `GRID` × `GRID` (bilinear, then smoothed), made once off the UI thread.
    pub grid: Arc<[Rgb]>,
    /// The bands' colours at the page's top, 55 % down and bottom.
    pub stops: [Rgb; 3],
    /// The lyrics' levels; `ground` is the field's mean colour (the side tab's panel, and
    /// toned, the Up next card's fill on Now playing, `Theme.float-card`).
    pub ink: LyricInk,
}

/// The cover's field for the dark theme and the light one. `None` for an empty cover.
pub fn fields<C: Deref<Target = [u8]>>(cover: &ImageBuffer<Rgba<u8>, C>) -> Option<[Field; 2]> {
    if cover.width() == 0 || cover.height() == 0 {
        return None;
    }
    let n = SMALL as u32;
    let mut small: Vec<Rgb> = image::imageops::resize(cover, n, n, FilterType::Triangle)
        .pixels()
        .map(|p| [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0))
        .collect();
    blur(&mut small, SMALL, RADIUS, 3);
    Some(toned(&small))
}

/// The fields of a plain mid grey: a song with no cover, or whose cover failed.
pub fn plain() -> [Field; 2] {
    toned(&[[0.5; 3]; SMALL * SMALL])
}

fn toned(small: &[Rgb]) -> [Field; 2] {
    [field(small, true), field(small, false)]
}

/// The calm tone: the pixel's own hue, its lightness in a narrow band (dark, or near white),
/// its chroma capped.
fn tone(p: Rgb, dark: bool) -> Rgb {
    let c = colour::to_lch(p);
    let l = c.l.clamp(0.0, 1.0);
    colour::to_srgb(if dark {
        Lch {
            l: 0.17 + 0.19 * l,
            c: c.c.min(0.10),
            h: c.h,
        }
    } else {
        Lch {
            l: 0.87 + 0.08 * l,
            c: (c.c * 0.6).min(0.055),
            h: c.h,
        }
    })
}

/// One theme's field from the blurred small picture. Not inlined: it's made for both themes.
#[inline(never)]
fn field(blurred: &[Rgb], dark: bool) -> Field {
    let small: Vec<Rgb> = blurred.iter().map(|&p| tone(p, dark)).collect();
    let ground = colour::quantise(mean(&small, 4..20));
    let m = colour::to_lch(ground);
    let stops = stops(&small, dark);
    // What the lines can sit on: the picture as the page shows it, the bands (the renderer
    // mixes their stops in 8 bits), the side tab's panel.
    let bands = (0..=16).flat_map(|k| {
        let t = k as f32 / 16.0;
        [mix(stops[0], stops[1], t), mix(stops[1], stops[2], t)]
    });
    let grid: Arc<[Rgb]> = cache_grid(&small, Arc::from(grid(&small)));
    // Lighter text on dark: the lightest pixel is the worst; darker on light, the darkest.
    let sign = if dark { 1.0 } else { -1.0 };
    let (worst, _) =
        shown(&grid)
            .chain(bands)
            .fold((ground, sign * colour::luminance(ground)), |(w, wl), p| {
                let pl = sign * colour::luminance(p);
                if pl > wl { (p, pl) } else { (w, wl) }
            });
    let ink = inks(worst, ground, m, dark);
    Field {
        small,
        grid,
        stops,
        ink,
    }
}

/// The lyrics' levels on a field whose worst pixel is `worst` (its lightest on dark, its
/// darkest on light), tinted from its mean `hue`, as `colour::lyric_panel` and
/// `colour::light_tint` make them on the panel: in the dark theme the sung lines the dimmest
/// tint that keeps `LYRIC_PAST`, the lines to come `LYRIC_STEP_PAST` lighter and white playing;
/// in the light one near-black playing, and each level on a hovered or pressed line too.
fn inks(worst: Rgb, ground: Rgb, hue: Lch, dark: bool) -> LyricInk {
    let black = colour::hex(0x000000);
    let under = if dark {
        [worst; 3]
    } else {
        [
            worst,
            colour::over(black, colour::TINT_HOVER, worst),
            colour::over(black, colour::TINT_PRESSED, worst),
        ]
    };
    // Light text moves lighter until it keeps its floor, dark text darker.
    let step = if dark { 0.01 } else { -0.01 };
    let ink = |l: f32, c: f32, min: f32| {
        let at = Lch { l, c, h: hue.h };
        colour::quantise(colour::clamp(at, step, &under, min * HEADROOM))
    };
    let c = if dark {
        (hue.c * 0.35).min(0.05)
    } else {
        (hue.c * 0.9).min(0.06)
    };
    let past_l = if dark {
        colour::to_lch(worst).l + 0.05
    } else {
        0.58
    };
    let past = ink(past_l, c, colour::LYRIC_PAST);
    // A hair over each step, so rounding to 8 bits never lands under it.
    let past_l = colour::to_lch(past).l;
    let next_l = if dark {
        past_l + colour::LYRIC_STEP_PAST + 0.005
    } else {
        (past_l - colour::LYRIC_STEP_NEXT - 0.005).min(0.45)
    };
    LyricInk {
        ground,
        current: if dark {
            colour::hex(0xFFFFFF)
        } else {
            ink(0.16, (hue.c * 0.6).min(0.035), colour::LYRIC_CURRENT)
        },
        next: ink(next_l, c, colour::LYRIC_NEXT),
        past,
    }
}

/// The mean of `rows` of the small picture, its two columns at each side left out (the page
/// shows the cover's middle).
fn mean(small: &[Rgb], rows: Range<usize>) -> Rgb {
    let mut sum = [0f32; 3];
    let mut n = 0.0;
    for y in rows {
        for p in &small[y * SMALL + 2..(y + 1) * SMALL - 2] {
            for k in 0..3 {
                sum[k] += p[k];
            }
            n += 1.0;
        }
    }
    sum.map(|v| v / n)
}

/// The bands' stops: the means of the top, middle and lower thirds of what the page shows,
/// the lowest a step deeper (dark) or lighter (light) and greyer, so the page settles under
/// the bar.
fn stops(small: &[Rgb], dark: bool) -> [Rgb; 3] {
    let mut low = colour::to_lch(mean(small, 16..20));
    if dark {
        low.l = (low.l - 0.05).max(0.13);
        low.c = low.c.min(0.04);
    } else {
        low.l = (low.l + 0.03).min(0.97);
        low.c = low.c.min(0.02);
    }
    [
        mean(small, 4..10),
        mean(small, 10..16),
        colour::to_srgb(low),
    ]
    .map(colour::quantise)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

/// A box blur of radius `r` across and down a picture `n` pixels a side, `passes` times; the
/// edges repeat their last pixel. Each line is copied out with its ends repeated first, so
/// each sum reads its `2r + 1` pixels in a row (in the same order, so to the same bits).
fn blur(px: &mut [Rgb], n: usize, r: usize, passes: usize) {
    let mut line = vec![[0f32; 3]; n + 2 * r];
    let taps = (2 * r + 1) as f32;
    for _ in 0..passes {
        for along_rows in [true, false] {
            for k in 0..n {
                let at = |i: usize| if along_rows { k * n + i } else { i * n + k };
                for (i, p) in line.iter_mut().enumerate() {
                    *p = px[at(i.saturating_sub(r).min(n - 1))];
                }
                for (i, w) in line.windows(2 * r + 1).enumerate() {
                    let mut sum = [0f32; 3];
                    for p in w {
                        for c in 0..3 {
                            sum[c] += p[c];
                        }
                    }
                    px[at(i)] = sum.map(|s| s / taps);
                }
            }
        }
    }
}

/// The field at `GRID` pixels a side: bilinear across then down, blurred so no cell's kink
/// shows.
fn grid(small: &[Rgb]) -> Vec<Rgb> {
    const UP: f32 = (GRID / SMALL) as f32;
    // Each grid pixel's two neighbours in the small picture, and where it falls between them.
    let taps: Vec<(usize, usize, f32)> = (0..GRID)
        .map(|o| {
            let u = ((o as f32 + 0.5) / UP - 0.5).clamp(0.0, (SMALL - 1) as f32);
            let i = u.floor() as usize;
            (i, (i + 1).min(SMALL - 1), u - i as f32)
        })
        .collect();
    let mut out = vec![[0f32; 3]; GRID * GRID];
    for (y, &(y0, y1, fy)) in taps.iter().enumerate() {
        for (x, &(x0, x1, fx)) in taps.iter().enumerate() {
            let at = |r: usize| mix(small[r * SMALL + x0], small[r * SMALL + x1], fx);
            out[y * GRID + x] = mix(at(y0), at(y1), fy);
        }
    }
    blur(&mut out, GRID, 2, 3);
    out
}

struct GridCacheEntry {
    hash: u64,
    small: Vec<Rgb>,
    grid: Weak<[Rgb]>,
}

static GRID_CACHE: Mutex<Vec<GridCacheEntry>> = Mutex::new(Vec::new());

fn small_hash(small: &[Rgb]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in small {
        for &c in p {
            h ^= u64::from(c.to_bits());
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

fn same_small(a: &[Rgb], b: &[Rgb]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.map(f32::to_bits) == y.map(f32::to_bits))
}

fn cache_grid(small: &[Rgb], g: Arc<[Rgb]>) -> Arc<[Rgb]> {
    let hash = small_hash(small);
    let mut cache = GRID_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    cache.retain(|e| e.grid.strong_count() > 0);
    if let Some(entry) = cache
        .iter_mut()
        .find(|e| e.hash == hash && same_small(&e.small, small))
    {
        if let Some(existing) = entry.grid.upgrade() {
            return existing;
        }
        entry.grid = Arc::downgrade(&g);
        return g;
    }
    cache.push(GridCacheEntry {
        hash,
        small: small.to_vec(),
        grid: Arc::downgrade(&g),
    });
    g
}

/// Returns the cached `GRID` × `GRID` grid for `small` if a live `Field` or holder already
/// built it, otherwise builds it once and keeps a weak reference to share across callers.
pub fn grid_for(small: &[Rgb]) -> Option<Arc<[Rgb]>> {
    if small.len() != SMALL * SMALL {
        return None;
    }
    let hash = small_hash(small);
    {
        let mut cache = GRID_CACHE.lock().unwrap_or_else(|p| p.into_inner());
        cache.retain(|e| e.grid.strong_count() > 0);
        if let Some(found) = cache.iter().find_map(|e| {
            (e.hash == hash && same_small(&e.small, small))
                .then(|| e.grid.upgrade())
                .flatten()
        }) {
            return Some(found);
        }
    }
    let g: Arc<[Rgb]> = Arc::from(grid(small));
    Some(cache_grid(small, g))
}

/// The grid's pixels any page shows (its middle `KEEP` square, and the next one out, which the
/// scaling mixes in): a page shows less than that square down or across, never more.
fn shown(grid: &[Rgb]) -> impl Iterator<Item = Rgb> + '_ {
    let n = GRID as f32;
    let from = (((1.0 - KEEP) / 2.0 * n - 0.5).floor().max(0.0)) as usize;
    let to = ((((1.0 + KEEP) / 2.0) * n - 0.5).ceil() as usize).min(GRID - 1);
    (from..=to).flat_map(move |y| (from..=to).map(move |x| grid[y * GRID + x]))
}

/// The cover's region a page of `w` × `h` shows (0-1, left, top, right, bottom): `KEEP` of it
/// across the longer side, as much less across the other as the page is narrower.
fn fit(w: u32, h: u32) -> [f32; 4] {
    let a = w as f32 / h as f32;
    let (fw, fh) = if a >= 1.0 {
        (KEEP, KEEP / a)
    } else {
        (KEEP * a, KEEP)
    };
    [
        0.5 - fw / 2.0,
        0.5 - fh / 2.0,
        0.5 + fw / 2.0,
        0.5 + fh / 2.0,
    ]
}

/// How a page of `width` × `height` physical pixels is drawn from its bank of rows: one row
/// for every `block` rows down, each `pad` pixels wider than the page. The page's row `y` is
/// its block's row from column `y * 7 % pad` on (`source`), so the rows of a block each show
/// the dither shifted; the bank's columns are centred on the page's, so the shift moves the
/// field by at most half the pad, a fraction of a level. The renderer reads it the same way
/// (the vendored `i-slint-renderer-skia`, change 24).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub block: u32,
    pub pad: u32,
}

impl Layout {
    /// The bank for a page: blocks of about a 480th of its longer side, so the field moves by
    /// about a third of a level from one block to the next on any page, and a pad of two
    /// blocks.
    pub fn for_page(width: u32, height: u32) -> Layout {
        let block = (width.max(height) as f32 / 480.0).round().max(1.0) as u32;
        Layout {
            width,
            height,
            block,
            pad: 2 * block,
        }
    }

    /// How many rows the bank has.
    pub fn rows(&self) -> u32 {
        self.height.div_ceil(self.block)
    }

    /// How wide each of them is.
    pub fn row_width(&self) -> u32 {
        self.width + self.pad
    }

    /// Where the page's row `y` comes from: the bank's row, and its column at the page's left
    /// edge.
    pub fn source(&self, y: u32) -> (u32, u32) {
        (y / self.block, y * 7 % self.pad)
    }
}

/// The box the lines sit in, in the page's physical pixels, and the height of the fade at its
/// top and bottom: the strips are cut from there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub edge: u32,
}

/// The threads a bank made in a frame is made on (Now playing shown without one for its
/// theme): the frame waits for it.
pub const IN_FRAME: usize = 4;

/// What to make: a field's small picture (`Field::small`) for a page.
pub struct Request<'a> {
    pub small: &'a [Rgb],
    pub layout: Layout,
    /// How many threads make it: 1 off the UI thread, more for the one made in a frame.
    pub threads: usize,
}

/// A strip the lines fade into: the page's picture where it lies, its alpha going from opaque
/// at the lyrics' edge to clear `Lines::edge` pixels in, premultiplied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strip {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The page's pixel at `x`, `y` as the renderer draws it from `bank` (BGRA): red, green, blue.
pub fn at(layout: &Layout, bank: &[u8], x: u32, y: u32) -> [u8; 3] {
    let (row, from) = layout.source(y.min(layout.height.saturating_sub(1)));
    let column = (x + from).min(layout.row_width() - 1);
    let i = ((row * layout.row_width() + column) * 4) as usize;
    [bank[i + 2], bank[i + 1], bank[i]]
}

/// Makes the bank of rows into `out`: opaque, in BGRA (the order the window is drawn in, so
/// the renderer copies each row as it is), `row_width` × `rows`. `None` for an empty page or field,
/// or an `out` of another size.
pub fn bake_into(r: &Request, out: &mut [u8]) -> Option<()> {
    let l = r.layout;
    if l.width == 0
        || l.height == 0
        || r.small.len() != SMALL * SMALL
        || out.len() != l.row_width() as usize * l.rows() as usize * 4
    {
        return None;
    }
    let g = grid_for(r.small)?;
    bake_into_from_grid(&g, l, r.threads, out)
}

/// As `bake_into`, using an already-built `GRID` × `GRID` grid (`Field::grid` / `grid_for`).
pub fn bake_into_from_grid(
    grid: &[Rgb],
    layout: Layout,
    threads: usize,
    out: &mut [u8],
) -> Option<()> {
    if layout.width == 0
        || layout.height == 0
        || grid.len() != GRID * GRID
        || out.len() != layout.row_width() as usize * layout.rows() as usize * 4
    {
        return None;
    }
    rows(
        grid,
        fit(layout.width, layout.height),
        &layout,
        out,
        threads,
    );
    Some(())
}

/// Two banks of one layout, `t` of the way from `from` to `to` (0 to 1), into `out`: each
/// byte mixed as the renderer mixes one picture laid over another, 8 bits a channel, sRGB as
/// stored. Single-threaded (SSE2 on x86-64, scalar fallback elsewhere). `None` if the three
/// differ in size.
pub fn blend_into(from: &[u8], to: &[u8], t: f32, out: &mut [u8]) -> Option<()> {
    if from.len() != to.len() || out.len() != from.len() {
        return None;
    }
    // In 256ths, so a byte's mix is two multiplies and a shift: 255 × 256 + 128 fits a u16.
    let w = (t.clamp(0.0, 1.0) * 256.0).round() as u16;
    if w == 0 {
        out.copy_from_slice(from);
        return Some(());
    }
    if w == 256 {
        out.copy_from_slice(to);
        return Some(());
    }
    blend_bytes(from, to, w, out);
    Some(())
}

fn blend_scalar(from: &[u8], to: &[u8], w: u16, out: &mut [u8]) {
    let inv = 256 - w;
    for ((o, &a), &b) in out.iter_mut().zip(from).zip(to) {
        *o = ((u16::from(a) * inv + u16::from(b) * w + 128) >> 8) as u8;
    }
}

#[cfg(target_arch = "x86_64")]
fn blend_bytes(from: &[u8], to: &[u8], w: u16, out: &mut [u8]) {
    use std::arch::x86_64::{
        _mm_add_epi16, _mm_loadu_si128, _mm_mullo_epi16, _mm_packus_epi16, _mm_set1_epi16,
        _mm_setzero_si128, _mm_srli_epi16, _mm_storeu_si128, _mm_unpackhi_epi8, _mm_unpacklo_epi8,
    };

    let inv = 256 - w;
    let (from_chunks, from_rem) = from.as_chunks::<16>();
    let (to_chunks, to_rem) = to.as_chunks::<16>();
    let (out_chunks, out_rem) = out.as_chunks_mut::<16>();

    // SAFETY: SSE2 is guaranteed on baseline x86_64 targets; each `[u8; 16]` chunk is
    // 16 bytes long, so unaligned 128-bit loads and stores stay within bounds.
    unsafe {
        let zero = _mm_setzero_si128();
        let vw = _mm_set1_epi16(w as i16);
        let vinv = _mm_set1_epi16(inv as i16);
        let round = _mm_set1_epi16(128);

        for ((o, a), b) in out_chunks.iter_mut().zip(from_chunks).zip(to_chunks) {
            let va = _mm_loadu_si128(a.as_ptr().cast());
            let vb = _mm_loadu_si128(b.as_ptr().cast());

            let a_lo = _mm_unpacklo_epi8(va, zero);
            let b_lo = _mm_unpacklo_epi8(vb, zero);
            let lo = _mm_srli_epi16::<8>(_mm_add_epi16(
                _mm_add_epi16(_mm_mullo_epi16(a_lo, vinv), _mm_mullo_epi16(b_lo, vw)),
                round,
            ));

            let a_hi = _mm_unpackhi_epi8(va, zero);
            let b_hi = _mm_unpackhi_epi8(vb, zero);
            let hi = _mm_srli_epi16::<8>(_mm_add_epi16(
                _mm_add_epi16(_mm_mullo_epi16(a_hi, vinv), _mm_mullo_epi16(b_hi, vw)),
                round,
            ));

            let packed = _mm_packus_epi16(lo, hi);
            _mm_storeu_si128(o.as_mut_ptr().cast(), packed);
        }
    }

    blend_scalar(from_rem, to_rem, w, out_rem);
}

#[cfg(not(target_arch = "x86_64"))]
fn blend_bytes(from: &[u8], to: &[u8], w: u16, out: &mut [u8]) {
    blend_scalar(from, to, w, out);
}

/// A noise from 0 to 1 that changes from pixel to pixel without a pattern the eye picks up
/// (Jimenez's interleaved gradient noise): the dither. Uses inline non-negative truncation
/// instead of `floor`/`fract` to avoid `floorf`/`truncf` libm calls on baseline x86-64.
fn noise(x: u32, y: u32) -> f32 {
    let f = 0.067_110_56 * x as f32 + 0.005_837_15 * y as f32;
    let frac = f - (f as u32) as f32;
    let t = 52.982_918 * frac;
    t - (t as u32) as f32
}

/// `v` as a level, as `v.round().clamp(0.0, 255.0) as u8` gives it (halves up): the float
/// just under a half added, then truncated, as LLVM inlines `round` where the CPU has the
/// instruction for it. On the baseline x86-64 the exe is built for, `round` is a call into
/// the C runtime, three for each of the bank's pixels (a third of a 4K bank's time). Exact
/// from 0 to 2^22.
fn level(v: f32) -> u8 {
    (v.clamp(0.0, 255.0) + 0.5f32.next_down()) as u8
}

/// Where a pixel's centre `at` falls in the grid, along a side of `len` pixels whose region
/// of the cover runs from `a` to `b`: its two neighbours and how far between them.
fn place(at: f32, len: u32, a: f32, b: f32) -> (usize, usize, f32) {
    let n = GRID as f32;
    let u = a + (at + 0.5) / len as f32 * (b - a);
    let g = (u * n - 0.5).clamp(0.0, n - 1.0);
    let i0 = g.floor() as usize;
    (i0, (i0 + 1).min(GRID - 1), g - i0 as f32)
}

/// The bands' three colours for a page of `width` × `height`: its top row, the row 55 % down
/// and its bottom row as the bank draws them, each the mean across the page. So the bands the
/// page shows while it has no picture are the picture's own colours down it (they can't be
/// its colours across). `None` for an empty page or field.
pub fn bands(small: &[Rgb], width: u32, height: u32) -> Option<[Rgb; 3]> {
    if width == 0 || height == 0 || small.len() != SMALL * SMALL {
        return None;
    }
    let g = grid_for(small)?;
    bands_from_grid(&g, width, height)
}

/// As `bands`, using an already-built `GRID` × `GRID` grid (`Field::grid` / `grid_for`).
pub fn bands_from_grid(grid: &[Rgb], width: u32, height: u32) -> Option<[Rgb; 3]> {
    if width == 0 || height == 0 || grid.len() != GRID * GRID {
        return None;
    }
    let [u0, v0, u1, v1] = fit(width, height);
    let columns: Vec<(usize, usize, f32)> = (0..64)
        .map(|i| place((i as f32 + 0.5) * width as f32 / 64.0 - 0.5, width, u0, u1))
        .collect();
    Some([0.0, 0.55, 1.0].map(|at| {
        let (y0, y1, fy) = place(at * (height - 1) as f32, height, v0, v1);
        let mut sum = [0f32; 3];
        for &(x0, x1, fx) in &columns {
            let down = |x: usize| mix(grid[y0 * GRID + x], grid[y1 * GRID + x], fy);
            let p = mix(down(x0), down(x1), fx);
            for k in 0..3 {
                sum[k] += p[k];
            }
        }
        colour::quantise(sum.map(|v| v / columns.len() as f32))
    }))
}

fn write_row_scalar(
    row: &[[f32; 4]; GRID],
    columns: &[(usize, usize, f32)],
    x_start: u32,
    k: u32,
    px: &mut [[u8; 4]],
) {
    for ((offset, &(x0, x1, fx)), p) in columns.iter().enumerate().zip(px) {
        let (a, b) = (row[x0], row[x1]);
        let d = noise(x_start + offset as u32, k) - 0.5;
        for c in 0..3 {
            p[c] = level(a[c] + (b[c] - a[c]) * fx + d);
        }
        p[3] = 255;
    }
}

#[cfg(target_arch = "x86_64")]
fn write_row_sse2(
    row: &[[f32; 4]; GRID],
    columns: &[(usize, usize, f32)],
    k: u32,
    px: &mut [[u8; 4]],
) {
    use std::arch::x86_64::{
        _mm_add_ps, _mm_cvtepi32_ps, _mm_cvtsi128_si32, _mm_cvttps_epi32, _mm_loadu_ps, _mm_max_ps,
        _mm_min_ps, _mm_mul_ps, _mm_packs_epi32, _mm_packus_epi16, _mm_set1_ps, _mm_setr_ps,
        _mm_setzero_ps, _mm_setzero_si128, _mm_shuffle_ps, _mm_sub_ps,
    };

    let (col_chunks, col_rem) = columns.as_chunks::<4>();
    let (px_chunks, px_rem) = px.as_chunks_mut::<4>();

    // SAFETY: SSE2 is guaranteed on baseline x86_64 targets; every `row[x0]` / `row[x1]` is a
    // valid `[f32; 4]` (bounds-checked by Rust indexing) and all other operations are on registers.
    unsafe {
        let zero_f = _mm_setzero_ps();
        let zero_i = _mm_setzero_si128();
        let v255 = _mm_set1_ps(255.0);
        let half = _mm_set1_ps(0.5);
        let half_down = _mm_set1_ps(0.5f32.next_down());
        let kx = _mm_set1_ps(0.067_110_56);
        let ky = _mm_set1_ps(0.005_837_15 * k as f32);
        let scale = _mm_set1_ps(52.982_918);
        let step_x = _mm_set1_ps(4.0);
        let mut vx = _mm_setr_ps(0.0, 1.0, 2.0, 3.0);

        for (cols, out) in col_chunks.iter().zip(px_chunks.iter_mut()) {
            let vf = _mm_add_ps(_mm_mul_ps(kx, vx), ky);
            let vfrac = _mm_sub_ps(vf, _mm_cvtepi32_ps(_mm_cvttps_epi32(vf)));
            let vt = _mm_mul_ps(scale, vfrac);
            let vd = _mm_sub_ps(_mm_sub_ps(vt, _mm_cvtepi32_ps(_mm_cvttps_epi32(vt))), half);
            vx = _mm_add_ps(vx, step_x);

            let d0 = _mm_shuffle_ps::<0x00>(vd, vd);
            let d1 = _mm_shuffle_ps::<0x55>(vd, vd);
            let d2 = _mm_shuffle_ps::<0xAA>(vd, vd);
            let d3 = _mm_shuffle_ps::<0xFF>(vd, vd);

            for ((&(x0, x1, fx), d_vec), dst) in
                cols.iter().zip([d0, d1, d2, d3]).zip(out.iter_mut())
            {
                let va = _mm_loadu_ps(row[x0].as_ptr());
                let vb = _mm_loadu_ps(row[x1].as_ptr());
                let v = _mm_add_ps(
                    _mm_add_ps(va, _mm_mul_ps(_mm_sub_ps(vb, va), _mm_set1_ps(fx))),
                    d_vec,
                );
                let clamped = _mm_min_ps(_mm_max_ps(v, zero_f), v255);
                let rounded = _mm_cvttps_epi32(_mm_add_ps(clamped, half_down));
                let packed = _mm_packus_epi16(_mm_packs_epi32(rounded, rounded), zero_i);
                let four = (_mm_cvtsi128_si32(packed) as u32) | 0xFF00_0000;
                *dst = four.to_le_bytes();
            }
        }
    }

    let rem_x = (col_chunks.len() * 4) as u32;
    write_row_scalar(row, col_rem, rem_x, k, px_rem);
}

#[cfg(target_arch = "x86_64")]
fn write_row(row: &[[f32; 4]; GRID], columns: &[(usize, usize, f32)], k: u32, px: &mut [[u8; 4]]) {
    write_row_sse2(row, columns, k, px);
}

#[cfg(not(target_arch = "x86_64"))]
fn write_row(row: &[[f32; 4]; GRID], columns: &[(usize, usize, f32)], k: u32, px: &mut [[u8; 4]]) {
    write_row_scalar(row, columns, 0, k, px);
}

/// Persistent worker pool backing multi-threaded `rows` bakes (`IN_FRAME` concurrency: main
/// thread runs slice 0, `BAKE_WORKERS` persistent workers run slices 1..`IN_FRAME` in parallel).
/// Workers stay parked on a condvar with zero idle CPU between calls, eliminating per-track-switch
/// OS thread spawn/join latency.
const BAKE_WORKERS: usize = IN_FRAME - 1;

#[derive(Clone, Copy)]
struct BakeJob {
    grid_ptr: *const Rgb,
    grid_len: usize,
    columns_ptr: *const (usize, usize, f32),
    columns_len: usize,
    v0: f32,
    v1: f32,
    layout: Layout,
    line: usize,
}

#[derive(Clone, Copy)]
struct BakeSlice {
    first: usize,
    out_ptr: *mut u8,
    out_len: usize,
}

// SAFETY: `BakeJob` only holds pointers into caller-owned immutable slices (`grid` and `columns`)
// whose lifetimes strictly outlive every worker execution because `rows` holds `caller_lock` and
// blocks in `WaitGuard::drop` until `remaining == 0` on both normal return and unwind.
unsafe impl Send for BakeJob {}

// SAFETY: `BakeSlice` holds a pointer to a disjoint mutable subslice of the caller's `out` buffer
// that strictly outlives the worker execution via `WaitGuard::drop` under `caller_lock`.
unsafe impl Send for BakeSlice {}

struct BakeState {
    generation: u64,
    remaining: usize,
    panicked: bool,
    job: Option<BakeJob>,
    slices: [Option<BakeSlice>; BAKE_WORKERS],
}

struct BakeShared {
    state: Mutex<BakeState>,
    work_cv: Condvar,
    done_cv: Condvar,
}

struct BakePool {
    caller_lock: Mutex<()>,
    shared: Arc<BakeShared>,
    active_workers: usize,
}

impl BakePool {
    fn global() -> &'static BakePool {
        static POOL: OnceLock<BakePool> = OnceLock::new();
        POOL.get_or_init(BakePool::new)
    }

    fn new() -> BakePool {
        let shared = Arc::new(BakeShared {
            state: Mutex::new(BakeState {
                generation: 0,
                remaining: 0,
                panicked: false,
                job: None,
                slices: [None; BAKE_WORKERS],
            }),
            work_cv: Condvar::new(),
            done_cv: Condvar::new(),
        });
        let mut active_workers = 0;
        for i in 0..BAKE_WORKERS {
            let slot = active_workers;
            let shared_w = shared.clone();
            let name = format!("featherplay-bake-{}", i + 1);
            let spawned = std::thread::Builder::new().name(name).spawn(move || {
                let mut seen_gen = 0u64;
                loop {
                    let work = {
                        let mut guard = shared_w.state.lock().unwrap_or_else(|p| p.into_inner());
                        while guard.generation == seen_gen {
                            guard = shared_w
                                .work_cv
                                .wait(guard)
                                .unwrap_or_else(|p| p.into_inner());
                        }
                        seen_gen = guard.generation;
                        let slice = guard.slices[slot].take();
                        slice.and_then(|s| guard.job.map(|j| (j, s)))
                    };
                    let Some((job, slice)) = work else {
                        continue;
                    };
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        // SAFETY: caller holds `caller_lock` and blocks in `WaitGuard::drop`
                        // until `remaining == 0`; `grid` is an immutable slice valid for this job.
                        let grid =
                            unsafe { std::slice::from_raw_parts(job.grid_ptr, job.grid_len) };
                        // SAFETY: `columns` is an immutable slice on the caller's stack valid
                        // until `WaitGuard::drop` observes `remaining == 0`.
                        let columns =
                            unsafe { std::slice::from_raw_parts(job.columns_ptr, job.columns_len) };
                        // SAFETY: `out` is a disjoint mutable subslice of the caller's output
                        // buffer (from `chunks_mut`) valid until `WaitGuard::drop` finishes.
                        let out =
                            unsafe { std::slice::from_raw_parts_mut(slice.out_ptr, slice.out_len) };
                        bake_slice(
                            grid,
                            columns,
                            job.v0,
                            job.v1,
                            &job.layout,
                            job.line,
                            slice.first,
                            out,
                        );
                    }));
                    let mut guard = shared_w.state.lock().unwrap_or_else(|p| p.into_inner());
                    if res.is_err() {
                        guard.panicked = true;
                    }
                    guard.remaining -= 1;
                    if guard.remaining == 0 {
                        shared_w.done_cv.notify_one();
                    }
                }
            });
            if spawned.is_ok() {
                active_workers += 1;
            }
        }
        BakePool {
            caller_lock: Mutex::new(()),
            shared,
            active_workers,
        }
    }
}

/// Ensures every dispatched worker has finished touching borrowed buffers before `rows` returns
/// or unwinds.
struct WaitGuard<'a> {
    shared: &'a BakeShared,
    panicked: &'a mut bool,
}

impl Drop for WaitGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        while guard.remaining > 0 {
            guard = self
                .shared
                .done_cv
                .wait(guard)
                .unwrap_or_else(|p| p.into_inner());
        }
        guard.job = None;
        guard.slices = [None; BAKE_WORKERS];
        *self.panicked = guard.panicked;
        guard.panicked = false;
    }
}

#[allow(clippy::too_many_arguments)]
fn bake_slice(
    grid: &[Rgb],
    columns: &[(usize, usize, f32)],
    v0: f32,
    v1: f32,
    l: &Layout,
    line: usize,
    first: usize,
    out: &mut [u8],
) {
    // Pre-scaled by 255.0 in BGRA lane order once per row.
    let mut row = [[0f32; 4]; GRID];
    for (k, bytes) in (first as u32..).zip(out.chunks_exact_mut(line)) {
        let middle = ((k * l.block) as f32 + (l.block - 1) as f32 / 2.0).min((l.height - 1) as f32);
        let (y0, y1, fy) = place(middle, l.height, v0, v1);
        for (i, c) in row.iter_mut().enumerate() {
            let m = mix(grid[y0 * GRID + i], grid[y1 * GRID + i], fy);
            *c = [m[2] * 255.0, m[1] * 255.0, m[0] * 255.0, 255.0];
        }
        let px = bytes.as_chunks_mut::<4>().0;
        write_row(&row, columns, k, px);
    }
}

/// The grid's `region` scaled to the page, bilinear, at each block's middle row, the columns
/// centred on the page's; dithered and rounded to opaque BGRA in `out`. On `threads` threads,
/// each a run of rows (the same bytes on any number).
fn rows(grid: &[Rgb], region: [f32; 4], l: &Layout, out: &mut [u8], threads: usize) {
    let [u0, v0, u1, v1] = region;
    let half = (l.pad / 2) as f32;
    let columns: Vec<(usize, usize, f32)> = (0..l.row_width())
        .map(|x| place(x as f32 - half, l.width, u0, u1))
        .collect();
    let line = l.row_width() as usize * 4;
    if threads <= 1 || l.rows() <= 1 {
        bake_slice(grid, &columns, v0, v1, l, line, 0, out);
        return;
    }
    let pool = BakePool::global();
    let max_threads = (pool.active_workers + 1).min(threads).min(IN_FRAME);
    if max_threads <= 1 {
        bake_slice(grid, &columns, v0, v1, l, line, 0, out);
        return;
    }
    let run = (l.rows() as usize).div_ceil(max_threads).max(1);
    let mut runs = out.chunks_mut(run * line);
    let Some(own) = runs.next() else { return };

    let mut slices = [None; BAKE_WORKERS];
    let mut dispatched = 0usize;
    for (i, rest) in runs.enumerate() {
        slices[i] = Some(BakeSlice {
            first: (i + 1) * run,
            out_ptr: rest.as_mut_ptr(),
            out_len: rest.len(),
        });
        dispatched += 1;
    }
    if dispatched == 0 {
        bake_slice(grid, &columns, v0, v1, l, line, 0, own);
        return;
    }

    let _caller = pool.caller_lock.lock().unwrap_or_else(|p| p.into_inner());
    let mut worker_panicked = false;
    {
        let mut guard = pool.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        guard.job = Some(BakeJob {
            grid_ptr: grid.as_ptr(),
            grid_len: grid.len(),
            columns_ptr: columns.as_ptr(),
            columns_len: columns.len(),
            v0,
            v1,
            layout: *l,
            line,
        });
        guard.slices = slices;
        guard.remaining = dispatched;
        guard.panicked = false;
        guard.generation = guard.generation.wrapping_add(1);
        drop(guard);
        let _wait = WaitGuard {
            shared: &pool.shared,
            panicked: &mut worker_panicked,
        };
        pool.shared.work_cv.notify_all();
        bake_slice(grid, &columns, v0, v1, l, line, 0, own);
    }
    drop(_caller);
    if worker_panicked {
        panic!("backdrop bake worker panicked");
    }
}

/// Cuts the two strips at the lines' top and bottom edges from the page as the bank draws it,
/// directly into caller-provided RGBA buffers via `build(width, height, fill)`. Each `fill`
/// writes `width * height * 4` premultiplied RGBA bytes when both dimensions are non-zero.
pub fn strips_with<T>(
    layout: &Layout,
    bank: &[u8],
    l: Lines,
    mut build: impl FnMut(u32, u32, &mut dyn FnMut(&mut [u8])) -> T,
) -> (T, T) {
    let (width, height) = (layout.width, layout.height);
    let x0 = l.x.min(width);
    let w = l.w.min(width - x0);
    let e = l.edge.min(l.h / 2);
    let mut cut = |y0: u32, top: bool| {
        let y0 = y0.min(height);
        let h = e.min(height - y0);
        let strip_w = if h > 0 { w } else { 0 };
        let mut fill = |out: &mut [u8]| {
            if strip_w == 0 || h == 0 {
                return;
            }
            let (row_w, n) = (layout.row_width() as usize, strip_w as usize);
            let rows = bank.as_chunks::<4>().0;
            for (r, line) in (0..h).zip(out.as_chunks_mut::<4>().0.chunks_exact_mut(n)) {
                // Opaque at the lyrics' edge, clear `e` pixels in.
                let t = (r as f32 + 0.5) / e as f32;
                let alpha = if top { 1.0 - t } else { t };
                // Each level premultiplied once a row, not for each pixel. `w` stops short of the
                // page's right edge, so the row's pixels are the bank's from its column on, as
                // `at` reads them.
                let times: [u8; 256] = std::array::from_fn(|v| level(v as f32 * alpha));
                let a = level(alpha * 255.0);
                let (row, from) = layout.source((y0 + r).min(height.saturating_sub(1)));
                let start = row as usize * row_w + (x0 + from) as usize;
                for (p, &[b, g, red, _]) in line.iter_mut().zip(&rows[start..start + n]) {
                    *p = [times[red as usize], times[g as usize], times[b as usize], a];
                }
            }
        };
        build(strip_w, h, &mut fill)
    };
    (cut(l.y, true), cut((l.y + l.h).saturating_sub(e), false))
}

/// The two strips at the lines' top and bottom edges, cut from the page as the bank draws it,
/// in RGBA. Empty ones for lines outside the page.
pub fn strips(layout: &Layout, bank: &[u8], l: Lines) -> (Strip, Strip) {
    strips_with(layout, bank, l, |width, height, fill| {
        let mut pixels = vec![0; width as usize * height as usize * 4];
        fill(&mut pixels);
        Strip {
            width,
            height,
            pixels,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use colour::{contrast, hex, to_lch};
    use image::RgbaImage;
    use proptest::prelude::*;

    const FLOORS: [f32; 3] = [
        colour::LYRIC_CURRENT,
        colour::LYRIC_NEXT,
        colour::LYRIC_PAST,
    ];

    /// A made-up cover of `n` pixels a side, from a colour at each point (0-1 across and down).
    fn paint(n: u32, f: impl Fn(f32, f32) -> Rgb) -> RgbaImage {
        RgbaImage::from_fn(n, n, |x, y| {
            let c = f((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            let [r, g, b] = c.map(|v| (v * 255.0).round() as u8);
            Rgba([r, g, b, 255])
        })
    }

    fn inside(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> bool {
        ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0
    }

    /// The five kinds of cover the field was designed on: a dark, near-monochrome portrait
    /// with pale parts and a red type line; a flat, very saturated lime with black type;
    /// a colourful one; a light one; a near-black one.
    fn kinds() -> [(&'static str, RgbaImage); 5] {
        [
            (
                "mono",
                paint(48, |x, y| {
                    if y > 0.86 {
                        if (x * 10.0).fract() < 0.7 {
                            hex(0xCF1F2B)
                        } else {
                            hex(0x0A0A0A)
                        }
                    } else if inside(x, y, 0.34, 0.12, 0.36, 0.2) {
                        hex(0xE9E3D7)
                    } else if inside(x, y, 0.52, 0.62, 0.22, 0.27) {
                        hex(0xE2CEC6)
                    } else if inside(x, y, 0.07, 0.56, 0.15, 0.12) {
                        hex(0xF2F4F6)
                    } else {
                        hex(0x0C0C0E)
                    }
                }),
            ),
            (
                "lime",
                paint(48, |x, y| {
                    if x > 0.4 && (y * 6.5).fract() < 0.75 && (x * 17.0).fract() < 0.7 {
                        hex(0x050505)
                    } else {
                        hex(0x8ACE00)
                    }
                }),
            ),
            (
                "colour",
                paint(48, |x, y| {
                    if inside(x, y, 0.28, 0.72, 0.22, 0.22) {
                        hex(0x10A0A6)
                    } else if inside(x, y, 0.86, 0.14, 0.4, 0.17) {
                        hex(0x23277F)
                    } else {
                        mix(hex(0xD81B7A), hex(0xFF9A1F), (x + y) / 2.0)
                    }
                }),
            ),
            (
                "light",
                paint(48, |x, y| {
                    if inside(x, y, 0.62, 0.4, 0.22, 0.22) {
                        hex(0xF0C4AE)
                    } else if (0.76..0.79).contains(&y) && (0.1..0.46).contains(&x) {
                        hex(0x2B2B2B)
                    } else {
                        hex(0xF4F1EA)
                    }
                }),
            ),
            (
                "black",
                paint(48, |x, y| {
                    if inside(x, y, 0.68, 0.3, 0.34, 0.22) {
                        hex(0x151C35)
                    } else {
                        hex(0x060607)
                    }
                }),
            ),
        ]
    }

    /// A page's bank of rows.
    struct Baked {
        layout: Layout,
        pixels: Vec<u8>,
        width: u32,
        height: u32,
    }

    fn bake_with(f: &Field, layout: Layout) -> Option<Baked> {
        let mut pixels = vec![0; layout.row_width() as usize * layout.rows() as usize * 4];
        bake_into(
            &Request {
                small: &f.small,
                layout,
                threads: 1,
            },
            &mut pixels,
        )?;
        Some(Baked {
            layout,
            pixels,
            width: layout.width,
            height: layout.height,
        })
    }

    fn bake(f: &Field, (w, h): (u32, u32)) -> Option<Baked> {
        bake_with(f, Layout::for_page(w, h))
    }

    /// The page's pixel as the renderer draws it.
    fn px(b: &Baked, x: u32, y: u32) -> Rgb {
        at(&b.layout, &b.pixels, x, y).map(|v| f32::from(v) / 255.0)
    }

    /// The lowest contrast each ink (playing, to come, sung) has against `under`.
    fn worst(ink: &LyricInk, under: impl Iterator<Item = Rgb>) -> [f32; 3] {
        let mut w = [f32::MAX; 3];
        for p in under {
            for (k, c) in [ink.current, ink.next, ink.past].into_iter().enumerate() {
                w[k] = w[k].min(contrast(c, p));
            }
        }
        w
    }

    /// Every pixel of the page drawn from a bank.
    fn pixels(b: &Baked) -> impl Iterator<Item = Rgb> + '_ {
        (0..b.height).flat_map(move |y| (0..b.width).map(move |x| px(b, x, y)))
    }

    /// The bands as the page draws them: 128, each its stops' mix at its middle, in 8 bits.
    fn bands(f: &Field) -> impl Iterator<Item = Rgb> + '_ {
        drawn(f.stops)
    }

    /// 128 bands from three stops, as the page draws them.
    fn drawn(stops: [Rgb; 3]) -> impl Iterator<Item = Rgb> {
        (0..128).map(move |i| {
            let at = (i as f32 + 0.5) / 128.0;
            colour::quantise(if at < 0.55 {
                mix(stops[0], stops[1], at / 0.55)
            } else {
                mix(stops[1], stops[2], (at - 0.55) / 0.45)
            })
        })
    }

    /// The bands a page of `size` shows without its picture (`super::bands`).
    fn page_bands(f: &Field, size: (u32, u32)) -> impl Iterator<Item = Rgb> {
        drawn(super::bands(&f.small, size.0, size.1).expect("bands"))
    }

    /// The floors on the picture at a wide page (in blocks of two rows) and a narrow one, on
    /// the bands and on the side
    /// tab's panel, for a cover's fields; each ink's worst contrast, picture then bands.
    fn assert_floors(what: &str, fields: &[Field; 2]) -> [[f32; 3]; 4] {
        let mut seen = [[0.0; 3]; 4];
        for (t, f) in fields.iter().enumerate() {
            let mut on_picture = [f32::MAX; 3];
            for size in [(720, 405), (90, 120)] {
                let b = bake(f, size).expect("baked");
                let w = worst(&f.ink, pixels(&b));
                for k in 0..3 {
                    on_picture[k] = on_picture[k].min(w[k]);
                }
            }
            let on_bands = worst(
                &f.ink,
                bands(f)
                    .chain(page_bands(f, (720, 405)))
                    .chain(page_bands(f, (90, 120)))
                    .chain([f.ink.ground]),
            );
            for (w, on) in [(on_picture, "picture"), (on_bands, "bands")] {
                for k in 0..3 {
                    assert!(
                        w[k] >= FLOORS[k],
                        "{what} dark={} {on} ink {k}: {}",
                        t == 0,
                        w[k]
                    );
                }
            }
            seen[2 * t] = on_picture;
            seen[2 * t + 1] = on_bands;
        }
        seen
    }

    #[test]
    fn the_blur_keeps_a_flat_colour_and_spreads_an_edge() {
        let mut flat = vec![[0.3, 0.5, 0.7]; SMALL * SMALL];
        blur(&mut flat, SMALL, RADIUS, 3);
        assert!(flat.iter().all(|p| (p[1] - 0.5).abs() < 1e-5));
        // Black on the left half, white on the right: a ramp across most of the picture,
        // the far sides keeping their colour.
        let mut step: Vec<Rgb> = (0..SMALL * SMALL)
            .map(|i| [if i % SMALL < SMALL / 2 { 0.0 } else { 1.0 }; 3])
            .collect();
        blur(&mut step, SMALL, RADIUS, 3);
        let at = |x: usize| step[10 * SMALL + x][0];
        assert!(at(0) < 0.01 && at(SMALL - 1) > 0.99);
        let ramp = (0..SMALL)
            .filter(|&x| (0.02..0.98).contains(&at(x)))
            .count();
        assert!((10..=18).contains(&ramp), "a ramp of {ramp} pixels");
    }

    /// Each part keeps its hue, darker and calmer on dark, near white on light.
    #[test]
    fn the_tone_keeps_each_hue_in_a_narrow_band() {
        for rgb in [0xFF0000, 0x8ACE00, 0x10A0A6, 0xF4F1EA, 0x060607, 0xFFFFFF] {
            let p = hex(rgb);
            let (d, l) = (to_lch(tone(p, true)), to_lch(tone(p, false)));
            assert!(
                (0.165..=0.365).contains(&d.l) && d.c <= 0.101,
                "{rgb:06X} dark {d:?}"
            );
            assert!(
                (0.865..=0.955).contains(&l.l) && l.c <= 0.056,
                "{rgb:06X} light {l:?}"
            );
            let src = to_lch(p);
            if src.c > 0.08 {
                let turn = (d.h - src.h).sin().abs().max((l.h - src.h).sin().abs());
                assert!(turn < 0.1, "{rgb:06X} turned {turn}");
            }
        }
    }

    /// On each kind of cover, in either theme, every line keeps its floor on every pixel of
    /// the picture (a wide page and a tall one), of the bands and of the side tab's panel.
    /// With `--no-capture` it prints each worst contrast (playing, to come, sung).
    #[test]
    #[allow(
        clippy::print_stdout,
        reason = "prints each cover's worst contrast when run with --no-capture"
    )]
    fn the_five_kinds_of_cover_keep_the_lyrics_floors() {
        for (name, cover) in kinds() {
            let seen = assert_floors(name, &fields(&cover).expect("fields"));
            println!(
                "{name}: dark picture {:.2?}, bands {:.2?}; light picture {:.2?}, bands {:.2?}",
                seen[0], seen[1], seen[2], seen[3]
            );
        }
        assert_floors("plain", &plain());
    }

    /// The field is calm: no pixel of the picture past the tone's band, the bands within
    /// it (the lowest a step deeper or lighter).
    #[test]
    fn the_field_stays_in_its_band() {
        for (name, cover) in kinds() {
            let [dark, light] = fields(&cover).expect("fields");
            for (f, (lo, hi)) in [(&dark, (0.125, 0.37)), (&light, (0.86, 0.975))] {
                let b = bake(f, (120, 80)).expect("baked");
                for p in pixels(&b).chain(f.stops) {
                    let l = to_lch(p).l;
                    assert!((lo..=hi).contains(&l), "{name}: {l}");
                }
            }
        }
    }

    /// The cover's shapes stay round: a disc in the middle of the cover is as wide as it is
    /// tall on a wide page, not stretched to its shape.
    #[test]
    fn the_cover_keeps_its_shape() {
        let disc = paint(48, |x, y| {
            if inside(x, y, 0.5, 0.5, 0.25, 0.25) {
                [1.0; 3]
            } else {
                [0.0; 3]
            }
        });
        let [dark, _] = fields(&disc).expect("fields");
        let b = bake(&dark, (320, 160)).expect("baked");
        let lum = |x: u32, y: u32| colour::luminance(px(&b, x, y));
        let (peak, low) = (lum(160, 80), lum(0, 80).min(lum(160, 0)));
        let half = (peak + low) / 2.0;
        let across = (0..320).filter(|&x| lum(x, 80) > half).count() as f32;
        let down = (0..160).filter(|&y| lum(160, y) > half).count() as f32;
        // Down is cut by the page; across is the disc's width.
        let tall = (0..160).all(|y| lum(160, y) > half);
        assert!(
            tall || (across / down - 1.0).abs() < 0.15,
            "{across} x {down}"
        );
        assert!(across < 0.7 * 320.0, "stretched across: {across}");
    }

    /// `level` rounds as `round` does, at and on either side of every half and whole level.
    #[test]
    fn a_level_is_the_rounded_value() {
        for n in -2..=257 {
            for mid in [n as f32, n as f32 + 0.5] {
                let (mut down, mut up) = (mid, mid);
                for _ in 0..8 {
                    for v in [down, up] {
                        assert_eq!(level(v), v.round().clamp(0.0, 255.0) as u8, "{v}");
                    }
                    (down, up) = (down.next_down(), up.next_up());
                }
            }
        }
        assert_eq!(level(f32::NAN), 0);
    }

    #[test]
    fn noise_matches_libm_across_screen_coords() {
        let old = |x: u32, y: u32| {
            let f = 0.067_110_56 * x as f32 + 0.005_837_15 * y as f32;
            (52.982_918 * (f - f.floor())).fract()
        };
        for y in (0..=256).chain([540, 1080, 2160, 4319, 4320, 8192]) {
            for x in (0..=512).chain([1919, 1920, 3839, 3840, 3856, 7680, 8191, 8192]) {
                assert_eq!(
                    noise(x, y).to_bits(),
                    old(x, y).to_bits(),
                    "noise mismatch at ({x}, {y})"
                );
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn rows_sse2_matches_scalar_bit_for_bit() {
        let [dark, light] = fields(&kinds()[2].1).expect("fields");
        for f in [&dark, &light] {
            for (w, h) in [(1, 1), (3, 2), (7, 5), (13, 9), (1200, 750), (3840, 2160)] {
                let l = Layout::for_page(w, h);
                let [u0, v0, u1, v1] = fit(l.width, l.height);
                let half = (l.pad / 2) as f32;
                let columns: Vec<(usize, usize, f32)> = (0..l.row_width())
                    .map(|x| place(x as f32 - half, l.width, u0, u1))
                    .collect();
                let mut row = [[0f32; 4]; GRID];
                let mut sse = vec![[0u8; 4]; columns.len()];
                let mut scalar = vec![[0u8; 4]; columns.len()];
                for k in [0, 1, l.rows() / 2, l.rows().saturating_sub(1)] {
                    let middle = ((k * l.block) as f32 + (l.block - 1) as f32 / 2.0)
                        .min((l.height - 1) as f32);
                    let (y0, y1, fy) = place(middle, l.height, v0, v1);
                    for (i, c) in row.iter_mut().enumerate() {
                        let m = mix(f.grid[y0 * GRID + i], f.grid[y1 * GRID + i], fy);
                        *c = [m[2] * 255.0, m[1] * 255.0, m[0] * 255.0, 255.0];
                    }
                    write_row_sse2(&row, &columns, k, &mut sse);
                    write_row_scalar(&row, &columns, 0, k, &mut scalar);
                    assert_eq!(sse, scalar, "{w}x{h} row {k}");
                }
            }
        }
    }

    #[test]
    fn field_retains_cached_grid_for_bands_and_bake() {
        let [dark, light] = fields(&kinds()[2].1).expect("fields");
        for f in [&dark, &light] {
            let cached = grid_for(&f.small).expect("cached grid");
            assert!(
                Arc::ptr_eq(&cached, &f.grid),
                "grid_for must reuse Field::grid"
            );
            assert_eq!(
                bands_from_grid(&f.grid, 1600, 1000),
                super::bands(&f.small, 1600, 1000)
            );
            let layout = Layout::for_page(320, 180);
            let size = layout.row_width() as usize * layout.rows() as usize * 4;
            let (mut a, mut b) = (vec![0u8; size], vec![0u8; size]);
            bake_into_from_grid(&f.grid, layout, 1, &mut a).expect("from grid");
            bake_into(
                &Request {
                    small: &f.small,
                    layout,
                    threads: 1,
                },
                &mut b,
            )
            .expect("from request");
            assert_eq!(a, b);
        }
    }

    /// The bank is opaque, a row for every block down the page and the pad wider, the same
    /// made on several threads; the cover's colours stay where they were on the page.
    #[test]
    fn the_bank_is_opaque_a_row_a_block() {
        let [dark, light] = fields(&kinds()[2].1).expect("fields");
        for f in [&dark, &light] {
            let b = bake(f, (1200, 750)).expect("baked");
            let l = b.layout;
            assert_eq!((l.block, l.pad, l.rows(), l.row_width()), (3, 6, 250, 1206));
            assert_eq!(b.pixels.len(), 1206 * 250 * 4);
            assert!(b.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
            let mut many = vec![0; b.pixels.len()];
            let request = Request {
                small: &f.small,
                layout: l,
                threads: 3,
            };
            bake_into(&request, &mut many).expect("baked");
            assert!(many == b.pixels, "made on 3 threads, the bank is another");
            let (a, z) = (to_lch(px(&b, 100, 700)), to_lch(px(&b, 1100, 50)));
            assert!((a.h - z.h).sin().abs() > 0.2, "{a:?} {z:?}");
        }
        assert!(bake(&dark, (0, 10)).is_none());
        assert_eq!(Layout::for_page(3840, 2160).block, 8);
        assert_eq!(Layout::for_page(200, 120).block, 1);
    }

    #[test]
    fn persistent_bake_pool_matches_single_thread_across_repeated_and_concurrent_calls() {
        let [dark, light] = fields(&kinds()[2].1).expect("fields");
        let l = Layout::for_page(1200, 750);
        let len = l.row_width() as usize * l.rows() as usize * 4;
        let mut expected_dark = vec![0u8; len];
        let mut expected_light = vec![0u8; len];
        bake_into_from_grid(&dark.grid, l, 1, &mut expected_dark).expect("dark 1t");
        bake_into_from_grid(&light.grid, l, 1, &mut expected_light).expect("light 1t");

        // Repeated calls with varying thread counts reuse the same persistent worker pool.
        for threads in [2, 3, IN_FRAME, IN_FRAME + 4, 2, IN_FRAME] {
            let mut got = vec![0u8; len];
            bake_into_from_grid(&dark.grid, l, threads, &mut got).expect("dark mt");
            assert_eq!(got, expected_dark, "threads={threads}");
        }

        // Concurrent callers serialize cleanly through the pool and match single-threaded output.
        std::thread::scope(|s| {
            let h1 = s.spawn(|| {
                let mut got = vec![0u8; len];
                for _ in 0..4 {
                    bake_into_from_grid(&dark.grid, l, IN_FRAME, &mut got).expect("h1");
                    assert_eq!(got, expected_dark);
                }
            });
            let h2 = s.spawn(|| {
                let mut got = vec![0u8; len];
                for _ in 0..4 {
                    bake_into_from_grid(&light.grid, l, IN_FRAME, &mut got).expect("h2");
                    assert_eq!(got, expected_light);
                }
            });
            h1.join().expect("h1");
            h2.join().expect("h2");
        });
    }

    /// Drawn from its rows, the page is the field within a level or two of a picture made
    /// row by row (the dither, the step from block to block, the shift), with no rows of a
    /// block showing the same dither.
    #[test]
    fn the_rows_draw_the_field() {
        let [dark, light] = fields(&kinds()[2].1).expect("fields");
        for f in [&dark, &light] {
            let (w, h) = (1920, 1080);
            let rows = bake(f, (w, h)).expect("baked");
            assert_eq!(rows.layout.block, 4);
            let full = bake_with(
                f,
                Layout {
                    width: w,
                    height: h,
                    block: 1,
                    pad: 2,
                },
            )
            .expect("baked");
            let mut far = 0u8;
            for y in (0..h).step_by(7) {
                for x in (0..w).step_by(13) {
                    let (a, b) = (
                        at(&rows.layout, &rows.pixels, x, y),
                        at(&full.layout, &full.pixels, x, y),
                    );
                    far = far.max((0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0));
                }
            }
            assert!(far <= 2, "{far} levels apart");
            let froms: Vec<u32> = (0..4).map(|y| rows.layout.source(400 + y).1).collect();
            for (i, a) in froms.iter().enumerate() {
                assert!(!froms[i + 1..].contains(a), "{froms:?}");
            }
        }
    }

    #[test]
    fn blend_into_matches_the_scalar_rounding_for_every_weight() {
        let from: Vec<u8> = (0..79)
            .map(|i| [0, 1, 2, 127, 128, 254, 255, (i * 37) as u8][i % 8])
            .collect();
        let to: Vec<u8> = (0..79)
            .map(|i| [255, 254, 128, 127, 2, 1, 0, (i * 83 + 19) as u8][i % 8])
            .collect();
        let mut got = vec![0u8; from.len()];
        let mut want = vec![0u8; from.len()];
        for w in 0..=256u16 {
            let t = f32::from(w) / 256.0;
            blend_into(&from, &to, t, &mut got).expect("same length");
            blend_scalar(&from, &to, w, &mut want);
            assert_eq!(got, want, "weight {w}");
        }
        assert!(blend_into(&from, &to[..10], 0.5, &mut got).is_none());
        assert!(blend_into(&[], &[], 0.5, &mut []).is_some());
    }

    #[test]
    fn the_strips_are_the_picture_where_the_lines_end_fading_inward() {
        let [dark, _] = fields(&kinds()[2].1).expect("fields");
        let lines = Lines {
            x: 40,
            y: 20,
            w: 100,
            h: 90,
            edge: 12,
        };
        let b = bake(&dark, (200, 120)).expect("baked");
        let (top, bottom) = strips(&b.layout, &b.pixels, lines);
        for (s, y0, top) in [(&top, 20, true), (&bottom, 98, false)] {
            assert_eq!((s.width, s.height), (100, 12));
            let alpha = |row: u32| s.pixels[(row * s.width * 4 + 3) as usize];
            let (edge, inner) = if top { (0, 11) } else { (11, 0) };
            assert!(alpha(edge) > 240 && alpha(inner) < 15, "top={top}");
            // Unpremultiplied, the strip's pixel is the picture's under it.
            let i = (edge * s.width * 4 + 5 * 4) as usize;
            let a = f32::from(s.pixels[i + 3]) / 255.0;
            let p = px(&b, 45, y0 + edge);
            for k in 0..3 {
                let got = f32::from(s.pixels[i + k]) / 255.0 / a;
                assert!((got - p[k]).abs() < 0.03, "top={top}: {got} vs {}", p[k]);
            }
        }
    }

    /// What the field costs: the fields (the bands and the inks, both themes, from
    /// the cover's small decode), the bank and its strips once per song, at the 1568 x 900
    /// window's page at 100 % and the 4K page at 150 %; and drawing it there, the whole page
    /// and the lyrics' box (a glide's repaint), as the renderer does (a 1-row image per row,
    /// change 24), beside a 1:1 copy of a whole picture (what "Cover behind the lyrics"
    /// drew), Skia scaling a picture an eighth the size, and the 128 bands. A measurement
    /// (ignored): run it optimised, with `--run-ignored only --no-capture`.
    #[test]
    #[ignore = "a measurement; run with --run-ignored only --no-capture"]
    #[allow(
        clippy::print_stdout,
        reason = "measurement test prints timing results"
    )]
    fn what_the_field_costs() {
        use i_slint_renderer_skia::skia_safe as sk;
        fn best(n: usize, f: &mut dyn FnMut()) -> f64 {
            (0..n)
                .map(|_| {
                    let t = std::time::Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .fold(f64::MAX, f64::min)
        }
        fn image(w: u32, h: u32, pixels: &[u8]) -> sk::Image {
            let info = sk::ImageInfo::new(
                (w as i32, h as i32),
                sk::ColorType::BGRA8888,
                sk::AlphaType::Opaque,
                None,
            );
            sk::images::raster_from_data(&info, sk::Data::new_copy(pixels), w as usize * 4)
                .expect("an image")
        }
        // As `follow` decodes it, at 48 px.
        let cover = image::imageops::resize(&kinds()[0].1, 48, 48, FilterType::Triangle);
        let made = best(7, &mut || {
            std::hint::black_box(fields(&cover));
        });
        println!("fields, both themes: {made:.2} ms best of 7");
        let [dark, _] = fields(&cover).expect("fields");
        let g = best(7, &mut || {
            std::hint::black_box(grid(&dark.small));
        });
        println!("the grid, before each bank: {g:.2} ms best of 7");
        for (name, size, lines) in [
            (
                "1568 x 900 page",
                (1568, 900),
                Lines {
                    x: 360,
                    y: 72,
                    w: 736,
                    h: 728,
                    edge: 24,
                },
            ),
            (
                "4K page at 150 %",
                (3840, 2160),
                Lines {
                    x: 870,
                    y: 108,
                    w: 1128,
                    h: 1806,
                    edge: 36,
                },
            ),
        ] {
            let layout = Layout::for_page(size.0, size.1);
            let mut bank = vec![0; layout.row_width() as usize * layout.rows() as usize * 4];
            let [t, spot] = [1, IN_FRAME].map(|threads| {
                let request = Request {
                    small: &dark.small,
                    layout,
                    threads,
                };
                best(7, &mut || {
                    bake_into(&request, &mut bank).expect("baked");
                })
            });
            let s = best(7, &mut || {
                std::hint::black_box(strips(&layout, &bank, lines));
            });
            println!(
                "{name}: bank {}x{} ({:.2} MB) {t:.2} ms ({spot:.2} on {IN_FRAME} threads), strips {s:.2} ms, best of 7",
                layout.row_width(),
                layout.rows(),
                bank.len() as f64 / 1e6
            );
            let info = sk::ImageInfo::new_n32_premul((size.0 as i32, size.1 as i32), None);
            let mut surface = sk::surfaces::raster(&info, None, None).expect("a surface");
            let page = sk::Rect::from_wh(size.0 as f32, size.1 as f32);
            let rows: Vec<sk::Image> = bank
                .chunks(layout.row_width() as usize * 4)
                .map(|r| image(layout.row_width(), 1, r))
                .collect();
            let whole = image(
                size.0,
                size.1,
                &vec![40; size.0 as usize * size.1 as usize * 4],
            );
            let eighth = image(
                size.0 / 8,
                size.1 / 8,
                &vec![40; (size.0 * size.1 / 16) as usize],
            );
            let lines_box = sk::Rect::from_xywh(
                lines.x as f32,
                lines.y as f32,
                lines.w as f32,
                lines.h as f32,
            );
            for (part, clip) in [("page", page), ("lyrics' box", lines_box)] {
                let mut draw = |what: &str, f: &dyn Fn(&sk::Canvas)| {
                    let t = best(40, &mut || {
                        let c = surface.canvas();
                        c.save();
                        c.clip_rect(clip, None, None);
                        f(c);
                        c.restore();
                        // Skia raster draws as it's called; reading a pixel makes sure.
                        let mut p = [0u8; 4];
                        let one = sk::ImageInfo::new_n32_premul((1, 1), None);
                        std::hint::black_box(c.read_pixels(&one, &mut p, 4, (0, 0)));
                    });
                    println!("  {part}: {what} {t:.2} ms best of 40");
                };
                draw("the field's rows", &|c| {
                    let b = c.local_clip_bounds().unwrap_or(page);
                    for y in (b.top.max(0.0) as u32)..(b.bottom.min(page.bottom) as u32) {
                        let (row, from) = layout.source(y);
                        c.draw_image(&rows[row as usize], (-(from as f32), y as f32), None);
                    }
                });
                draw("a whole picture 1:1", &|c| {
                    c.draw_image(&whole, (0, 0), None);
                });
                draw("an eighth, scaled (linear)", &|c| {
                    c.draw_image_rect_with_sampling_options(
                        &eighth,
                        None,
                        page,
                        sk::SamplingOptions::from(sk::FilterMode::Linear),
                        &sk::Paint::default(),
                    );
                });
                draw("128 bands", &|c| {
                    let mut p = sk::Paint::default();
                    for i in 0..128u32 {
                        p.set_color(sk::Color::from_rgb(i as u8, 40, 60));
                        let y0 = (size.1 * i / 128) as f32;
                        let y1 = (size.1 * (i + 1) / 128) as f32;
                        c.draw_rect(sk::Rect::from_xywh(0.0, y0, size.0 as f32, y1 - y0), &p);
                    }
                });
            }
        }
    }

    /// How far the bands a page shows without its picture are from the picture it then gets,
    /// on the five kinds of cover at the 1568 x 900 page, both themes: the mean and the largest
    /// difference of a channel over every pixel, in levels, for the bands made from the
    /// picture's rows (`super::bands`) and for the field's own stops. A measurement (ignored):
    /// `--run-ignored only --no-capture`.
    #[test]
    #[ignore = "a measurement; run with --run-ignored only --no-capture"]
    #[allow(
        clippy::print_stdout,
        reason = "measurement test prints band-to-field deltas"
    )]
    fn how_far_the_bands_are_from_the_field() {
        let (w, h) = (1568, 900);
        for (name, cover) in kinds() {
            for (t, f) in fields(&cover).expect("fields").iter().enumerate() {
                let b = bake(f, (w, h)).expect("baked");
                let rows = |stops: [Rgb; 3]| -> (f64, u8) {
                    let bands: Vec<Rgb> = drawn(stops).collect();
                    let (mut sum, mut most) = (0u64, 0u8);
                    for y in 0..h {
                        let band = bands[(y * 128 / h) as usize].map(|v| (v * 255.0).round() as u8);
                        for x in 0..w {
                            let p = at(&b.layout, &b.pixels, x, y);
                            for k in 0..3 {
                                let d = p[k].abs_diff(band[k]);
                                sum += u64::from(d);
                                most = most.max(d);
                            }
                        }
                    }
                    (sum as f64 / (w * h * 3) as f64, most)
                };
                let page = rows(super::bands(&f.small, w, h).expect("bands"));
                let own = rows(f.stops);
                println!(
                    "{name} dark={}: bands from the picture's rows {:.1} mean / {} most, from the field's stops {:.1} / {}",
                    t == 0,
                    page.0,
                    page.1,
                    own.0,
                    own.1
                );
            }
        }
    }

    /// `p` as the bar shows the field (`Theme.on-field-tone`): toned 30 %
    /// toward black on dark, 50 % toward white on light (an alpha of `#4D`, `#7F` at least).
    fn toned(p: Rgb, dark: bool) -> Rgb {
        let (tone, alpha) = if dark {
            (0x000000, 0x4D)
        } else {
            (0xFFFFFF, 0x7F)
        };
        colour::over(hex(tone), alpha as f32 / 255.0, p)
    }

    /// A cover of up to sixteen colours in tiles, any of them.
    fn cover() -> impl Strategy<Value = RgbaImage> {
        prop::collection::vec(prop::array::uniform3(0u8..=255), 1..=16).prop_map(|v| {
            let n = (v.len() as f32).sqrt().ceil() as u32;
            RgbaImage::from_fn(n * 12, n * 12, |x, y| {
                let i = ((y / 12) * n + x / 12) as usize;
                let [r, g, b] = v.get(i).copied().unwrap_or([0; 3]);
                Rgba([r, g, b, 255])
            })
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        /// Whatever the cover, in either theme, every surface that sits on its field keeps its
        /// contrast floors:
        /// - Lyrics: each line keeps its floor against every pixel of the picture as drawn, of
        ///   the bands and of the side tab's panel.
        /// - Home's band (`ui/pages/home/hero.slint`, `BandField`): dimmed 20 % toward black in
        ///   the dark theme (`#00000033`), keeping 4.5 for primary text, second lines, and a
        ///   hovered Up next row's second line (`Theme.panel-hover`).
        /// - The player bar (`ui/bottom_bar.slint`, `BarField`): toned as `Theme.on-field-tone`
        ///   (30 % toward black on dark, 50 % toward white on light), keeping 4.5 for title/time
        ///   at rest and hovered and 3.0 for pressed icons, seek rail and cover accent.
        /// - Now playing's Up next card (`Theme.float-card`): the field's mean toned the same
        ///   way, keeping 4.5 for text and second lines at rest, hovered, current, playing
        ///   hovered, and on the selected tab pill.
        #[test]
        fn every_cover_keeps_all_field_contrast_floors(cover in cover()) {
            let [dark, light] = fields(&cover).expect("fields");
            let (pd, pl) = colour::palettes_for(colour::dominant(&cover));
            for (f, accent, is_dark) in [(&dark, pd.accent, true), (&light, pl.accent, false)] {
                let b = bake(f, (96, 60)).expect("baked");

                // 1. Lyrics floors on picture, bands, and panel ground.
                for (w, on) in [
                    (worst(&f.ink, pixels(&b)), "picture"),
                    (
                        worst(
                            &f.ink,
                            bands(f)
                                .chain(page_bands(f, (96, 60)))
                                .chain([f.ink.ground]),
                        ),
                        "bands",
                    ),
                ] {
                    for k in 0..3 {
                        prop_assert!(
                            w[k] >= FLOORS[k],
                            "lyrics dark={} {} ink {} at {}",
                            is_dark,
                            on,
                            k,
                            w[k]
                        );
                    }
                }

                // 2. Home's band on the field.
                let (band_text, band_over, band_hover) = if is_dark {
                    (hex(0xFFFFFF), hex(0xFFFFFF), 0x1F as f32 / 255.0)
                } else {
                    (f.ink.current, hex(0x000000), 0x12 as f32 / 255.0)
                };
                let dim = if is_dark { 0x33 as f32 / 255.0 } else { 0.0 };
                for p in pixels(&b).map(|p| colour::over(hex(0x000000), dim, p)) {
                    let hovered = colour::over(band_over, band_hover, p);
                    for (what, ink, under) in [
                        ("text", band_text, p),
                        ("second line", f.ink.next, p),
                        ("hovered row's second line", f.ink.next, hovered),
                    ] {
                        let c = contrast(ink, under);
                        prop_assert!(c >= 4.5, "home band dark={} {}: {}", is_dark, what, c);
                    }
                }

                // 3. The player bar on the field.
                let (title, bar_over, bar_hover, bar_press) = if is_dark {
                    (hex(0xFFFFFF), hex(0xFFFFFF), 0x17, 0x33)
                } else {
                    (f.ink.current, hex(0x000000), 0x12, 0x2B)
                };
                for p in pixels(&b).map(|p| toned(p, is_dark)) {
                    let hovered = colour::over(bar_over, bar_hover as f32 / 255.0, p);
                    let pressed = colour::over(bar_over, bar_press as f32 / 255.0, p);
                    for (what, ink, under, floor) in [
                        ("title", title, p, 4.5),
                        ("hovered title", title, hovered, 4.5),
                        ("time", f.ink.next, p, 4.5),
                        ("hovered artist", f.ink.next, hovered, 4.5),
                        ("pressed icon", f.ink.next, pressed, 3.0),
                        ("pressed lit icon", title, pressed, 3.0),
                        ("rail", f.ink.past, p, 3.0),
                        ("accent", accent, p, 3.0),
                    ] {
                        let c = contrast(ink, under);
                        prop_assert!(c >= floor, "bar dark={} {}: {}", is_dark, what, c);
                    }
                }

                // 4. Now playing's Up next card.
                let (card_text, card_over, [hover, selected, playing, pill]) = if is_dark {
                    (hex(0xFFFFFF), hex(0xFFFFFF), [0x17, 0x21, 0x0F, 0x1F])
                } else {
                    (hex(0x0F0F0F), hex(0x000000), [0x12, 0x1A, 0x0A, 0x12])
                };
                let veil = |a: u32, p| colour::over(card_over, a as f32 / 255.0, p);
                let card = toned(f.ink.ground, is_dark);
                for (what, under) in [
                    ("at rest", card),
                    ("hovered", veil(hover, card)),
                    ("current", veil(selected, card)),
                    ("playing, hovered", veil(hover, veil(playing, card))),
                    ("on the tab", veil(pill, card)),
                ] {
                    for (level, ink) in [("text", card_text), ("second line", f.ink.next)] {
                        let c = contrast(ink, under);
                        prop_assert!(
                            c >= 4.5,
                            "up next card dark={} {} {}: {}",
                            is_dark,
                            level,
                            what,
                            c
                        );
                    }
                }
            }
        }
    }
}
