//! The dither filter: the picture is prepared the way a Photoshop dither panel prepares it
//! (resolution, scale, hue / saturation / invert for grade, sharpen, denoise or grain, blur, levels),
//! cut into tonal bands or colour channels, dithered with one of the algorithms of
//! [`crate::dither_algos`] and painted back with the band colours, the channel bits or a palette.
//!
//! Everything here is PhotoCraft's own code, written from how the plug-in behaves. Nothing of the
//! plug-in's data is included: its threshold tables and palette presets are read from the installed
//! plug-in at run time ([`crate::plugin_data`]).
#![allow(clippy::chunks_exact_to_as_chunks)]

use std::collections::HashMap;

use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};

use crate::Ctx;
use crate::blur::gaussian_kernel;
use crate::dither_algos::{self, DitherAlgo, Opts};
use crate::fxutil::{gauss_blur_n, rgba, set_rgba};
use crate::image::Image;
use crate::noise::hash01;
use crate::other2::{hsl_to_rgb, rgb_to_hsl};
use crate::plugin_data;
use crate::quantize::{self, Forced, PaletteKind};

/// How colour is handled in grade mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Colorspace {
    /// One grey channel dithered to black and white.
    Gray,
    /// Red, green and blue dithered on their own.
    Rgb,
    /// A limited palette (extracted from the picture, a preset or given), painted with the dither.
    #[default]
    Indexed,
}

/// How the last step of an indexed render maps colours onto the palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum IndexDither {
    /// Nearest palette colour.
    #[default]
    None,
    Diffusion,
    Pattern,
    Noise,
}

/// Everything the dither takes (the panel's controls, plus a few older PhotoCraft parameters).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DitherSpec {
    pub algo: DitherAlgo,
    /// 1-25 (to 64): dot / cell size. Dithers at 1/scale of the resolution; the screens use it as their cell size.
    pub scale: u32,
    /// 75, 100, 200, 300, 450 or 600: the working resolution is `input_dpi / 300` of the picture.
    pub input_dpi: u32,
    /// Tonal render (bands in ink colours) or grade render (the picture's own colours).
    pub tonal: bool,
    pub colorspace: Colorspace,
    /// 1-3 tonal bands.
    pub tonal_colors: u8,
    /// Highlights (0-170), midtones (0-128) and shadows (0-78) sliders: how far each band reaches.
    pub highlights: f32,
    pub midtones: f32,
    pub shadows: f32,
    pub highlight_color: [f32; 3],
    pub midtone_color: [f32; 3],
    pub shadow_color: [f32; 3],
    /// Background of a tonal render: black (lit dots) or white (ink dots).
    pub bg_black: bool,
    /// Tonal: transparent where no band has a dot.
    pub knockout: bool,
    /// Levels: black, middle and white input handles (0-255).
    pub levels_low: f32,
    pub levels_mid: f32,
    pub levels_high: f32,
    /// Luma: black and white output ends (0-255).
    pub luma_black: f32,
    pub luma_white: f32,
    /// Unsharp mask amount (%, 0-200) and radius (px, 0-100).
    pub sharpen_strength: f32,
    pub sharpen_radius: f32,
    /// -25 (denoise, median) to 50 (grain).
    pub noise: f32,
    /// Gaussian blur radius (px, 0-50).
    pub blur: f32,
    /// Indexed: palette size (2-64) and an optional fixed palette (sRGB 0-1).
    pub indexed_colors: u32,
    pub palette: Vec<[f32; 3]>,
    /// Indexed: the name of a palette preset of the installed plug-in (empty = none; ignored when the
    /// plug-in is not installed or has no such preset).
    pub palette_preset: String,
    /// Indexed: the name of one of the plug-in's bias palettes (empty = none) and how hard the picture
    /// is pulled toward it (0-100). `bias_screen` boosts the saturation before the nearest colour is found.
    pub bias_palette: String,
    pub bias_strength: f32,
    pub bias_screen: bool,
    /// Grade: "fade line" (true) keeps up to 64 palette colours, quantises to quarters and mixes the
    /// original back by the spread; "fade dot" (false) is plain black / white per channel with at most 8 colours.
    pub fade: bool,
    /// How the final palette mapping of an indexed render spreads its error.
    pub index_dither: IndexDither,
    /// 0-100: grade error strength (diffusion) / modulation depth.
    pub spread: f32,
    /// Grade: hue shift (degrees), saturation (-100..100) and blend toward the negative (%).
    pub hue: f32,
    pub saturation: f32,
    pub invert: f32,
    /// Spot render: dilate every band's dots by `bleed` px, shift the second band by 10 x `offset` px (the
    /// third by twice that), round the dot edges.
    pub bleed: f32,
    pub offset: f32,
    pub rounding: bool,
    /// The document's pixels per inch (sets the beam modulations' smoothing radius, `max(1, round(ppi / 150))`).
    pub doc_dpi: f32,
    /// Bring a reduced render back to the picture's size with a smooth resample instead of nearest neighbour.
    pub smooth_resample: bool,
    /// Older PhotoCraft options: invert the tone before a tonal dither, extra gamma, output levels of a grade channel.
    pub tone_invert: bool,
    pub gamma: f32,
    pub out_levels: u32,
    /// 0-100: mix with the original.
    pub amount: f32,
}

impl Default for DitherSpec {
    fn default() -> Self {
        let sw = [[1.0; 3], [0.6; 3], [0.25; 3]];
        DitherSpec {
            algo: DitherAlgo::FloydSteinberg,
            scale: 4,
            input_dpi: 300,
            tonal: true,
            colorspace: Colorspace::Indexed,
            tonal_colors: 1,
            highlights: 85.0,
            midtones: 96.0,
            shadows: 78.0,
            highlight_color: sw[0],
            midtone_color: sw[1],
            shadow_color: sw[2],
            bg_black: true,
            knockout: false,
            levels_low: 0.0,
            levels_mid: 127.0,
            levels_high: 255.0,
            luma_black: 0.0,
            luma_white: 255.0,
            sharpen_strength: 1.0,
            sharpen_radius: 1.0,
            noise: 0.0,
            blur: 0.0,
            indexed_colors: 8,
            palette: Vec::new(),
            palette_preset: String::new(),
            bias_palette: String::new(),
            bias_strength: 0.0,
            bias_screen: true,
            fade: true,
            index_dither: IndexDither::None,
            spread: 100.0,
            hue: 0.0,
            saturation: 0.0,
            invert: 0.0,
            bleed: 0.0,
            offset: 0.0,
            rounding: false,
            doc_dpi: 300.0,
            smooth_resample: false,
            tone_invert: false,
            gamma: 1.0,
            out_levels: 2,
            amount: 100.0,
        }
    }
}

impl DitherSpec {
    /// The colorspace actually used: the mosaic and square screens only exist as an indexed grade render.
    fn colorspace_used(&self) -> Colorspace {
        if !self.tonal && matches!(self.algo, DitherAlgo::MosaicHalftone | DitherAlgo::SquareHalftone) { Colorspace::Indexed } else { self.colorspace }
    }

    /// The spread of a grade render: the panel pins it to 50 for the screens and 55 for the pattern
    /// dithers when the colours are indexed.
    fn spread_used(&self) -> f32 {
        let id = self.algo.dt_id();
        if !self.tonal && self.colorspace_used() == Colorspace::Indexed {
            if self.algo.is_screen() {
                return 50.0;
            }
            if (20..=28).contains(&id) || (32..=40).contains(&id) {
                return 55.0;
            }
        }
        self.spread
    }

    /// The noise slider: the xerox grain dither pins it to 50.
    fn noise_used(&self) -> f32 {
        if self.algo == DitherAlgo::XeroxGrain { 50.0 } else { self.noise }
    }
}

/// A working picture: interleaved RGB, 0-1.
struct Rgb {
    w: usize,
    h: usize,
    d: Vec<f32>,
}

/// Nearest-neighbour resize of an interleaved buffer.
fn resize_nearest(d: &[f32], sw: usize, sh: usize, ch: usize, dw: usize, dh: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; dw * dh * ch];
    let xs: Vec<usize> = (0..dw).map(|i| (((i as f64 + 0.5) * sw as f64 / dw as f64) as usize).min(sw - 1)).collect();
    for y in 0..dh {
        let sy = (((y as f64 + 0.5) * sh as f64 / dh as f64) as usize).min(sh - 1);
        for (x, sx) in xs.iter().enumerate() {
            let (s, t) = ((sy * sw + sx) * ch, (y * dw + x) * ch);
            out[t..t + ch].copy_from_slice(&d[s..s + ch]);
        }
    }
    out
}

/// Catmull-Rom resize (the "smooth" way back to the picture's size).
fn resize_cubic(d: &[f32], sw: usize, sh: usize, ch: usize, dw: usize, dh: usize) -> Vec<f32> {
    let w4 = |t: f32| -> [f32; 4] {
        let t2 = t * t;
        let t3 = t2 * t;
        [(-t3 + 2.0 * t2 - t) * 0.5, (3.0 * t3 - 5.0 * t2 + 2.0) * 0.5, (-3.0 * t3 + 4.0 * t2 + t) * 0.5, (t3 - t2) * 0.5]
    };
    let mut out = vec![0.0f32; dw * dh * ch];
    for y in 0..dh {
        let fy = (y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5;
        let (y0, ty) = (fy.floor(), fy - fy.floor());
        let wy = w4(ty);
        for x in 0..dw {
            let fx = (x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5;
            let (x0, tx) = (fx.floor(), fx - fx.floor());
            let wx = w4(tx);
            for c in 0..ch {
                let mut acc = 0.0;
                for (j, wyj) in wy.iter().enumerate() {
                    let sy = (y0 as isize + j as isize - 1).clamp(0, sh as isize - 1) as usize;
                    for (i, wxi) in wx.iter().enumerate() {
                        let sx = (x0 as isize + i as isize - 1).clamp(0, sw as isize - 1) as usize;
                        acc += d[(sy * sw + sx) * ch + c] * wyj * wxi;
                    }
                }
                out[(y * dw + x) * ch + c] = acc.clamp(0.0, 1.0);
            }
        }
    }
    out
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Exponent of the "Gray Gamma 2.2" profile: an ICC curve stores 2.2 as the 8.8 fixed number 0x0233.
const GRAY_GAMMA: f32 = 563.0 / 256.0;

/// The grey the plug-in dithers: Photoshop converts the sRGB layer to the "Gray Gamma 2.2" profile
/// (relative colorimetric): luminance Y with the D50-adapted sRGB colorants, encoded with that profile's curve.
fn gray22(lut: &[f32], r: f32, g: f32, b: f32) -> f32 {
    let q = |c: f32| lut[(c.clamp(0.0, 1.0) * 4095.0).round() as usize];
    (0.222_504_5 * q(r) + 0.716_878_6 * q(g) + 0.060_616_9 * q(b)).clamp(0.0, 1.0).powf(1.0 / GRAY_GAMMA)
}

fn linear_lut() -> Vec<f32> {
    (0..4096).map(|i| srgb_to_linear(i as f32 / 4095.0)).collect()
}

/// Rounds every value to the 8-bit grid: the plug-in's layers are 8 bits between its steps.
fn stage(d: &mut [f32]) {
    for v in d.iter_mut() {
        *v = (v.clamp(0.0, 1.0) * 255.0).round() / 255.0;
    }
}

/// Gaussian blur of an interleaved buffer: the exact kernel for small radii, three box passes beyond.
fn gauss(d: &mut [f32], w: usize, h: usize, ch: usize, sigma: f32) {
    if sigma < 0.05 || w == 0 || h == 0 {
        return;
    }
    if sigma > 4.0 {
        gauss_blur_n(d, w, h, ch, sigma);
        return;
    }
    let k = gaussian_kernel(sigma);
    let r = (k.len() / 2) as isize;
    let mut tmp = vec![0.0f32; d.len()];
    for y in 0..h {
        for x in 0..w {
            for c in 0..ch {
                let mut acc = 0.0;
                for (i, kv) in k.iter().enumerate() {
                    let sx = (x as isize + i as isize - r).clamp(0, w as isize - 1) as usize;
                    acc += d[(y * w + sx) * ch + c] * kv;
                }
                tmp[(y * w + x) * ch + c] = acc;
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            for c in 0..ch {
                let mut acc = 0.0;
                for (i, kv) in k.iter().enumerate() {
                    let sy = (y as isize + i as isize - r).clamp(0, h as isize - 1) as usize;
                    acc += tmp[(sy * w + x) * ch + c] * kv;
                }
                d[(y * w + x) * ch + c] = acc;
            }
        }
    }
}

/// Hue / saturation of the grade render (Hue/Saturation adjustment, master).
fn hue_sat(p: &mut Rgb, hue: f32, sat: f32) {
    if hue == 0.0 && sat == 0.0 {
        return;
    }
    for px in p.d.chunks_exact_mut(3) {
        let mut c = rgb_to_hsl([px[0], px[1], px[2]]);
        c[0] = (c[0] + hue / 360.0).rem_euclid(1.0);
        c[1] = (c[1] * (1.0 + sat / 100.0)).clamp(0.0, 1.0);
        let o = hsl_to_rgb(c);
        px.copy_from_slice(&o);
    }
    stage(&mut p.d);
}

/// Blend toward the negative: a copy set to Difference at `pct` % with its own inverse underneath.
fn invert_blend(p: &mut Rgb, pct: f32) {
    let k = (pct / 100.0).clamp(0.0, 1.0);
    for v in p.d.iter_mut() {
        *v = (1.0 - k) * *v + k * (2.0 * *v - 1.0).abs();
    }
    stage(&mut p.d);
}

fn soft_light(b: f32, n: f32) -> f32 {
    if n <= 0.5 {
        b - (1.0 - 2.0 * n) * b * (1.0 - b)
    } else {
        let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
        b + (2.0 * n - 1.0) * (d - b)
    }
}

fn overlay(base: f32, top: f32) -> f32 {
    if base <= 0.5 { 2.0 * base * top } else { 1.0 - 2.0 * (1.0 - base) * (1.0 - top) }
}

/// Grain: three soft-light passes of a mid-grey layer with Gaussian noise (blurred a little).
/// The noise itself is PhotoCraft's (Photoshop's Add Noise sequence cannot be reproduced).
fn add_grain(p: &mut Rgb, amount_pct: f32, blur: f32) {
    let sigma = 0.25 * amount_pct / 100.0;
    for pass in 0..3u32 {
        let mut layer = vec![0.0f32; p.w * p.h];
        for (i, v) in layer.iter_mut().enumerate() {
            let (x, y) = ((i % p.w) as i32, (i / p.w) as i32);
            let u1 = hash01(x, y, pass * 2 + 11, 101).max(1e-7);
            let u2 = hash01(x, y, pass * 2 + 12, 101);
            let g = (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos();
            *v = ((0.5 + sigma * g).clamp(0.0, 1.0) * 255.0).round() / 255.0;
        }
        gauss(&mut layer, p.w, p.h, 1, blur);
        stage(&mut layer);
        for (px, n) in p.d.chunks_exact_mut(3).zip(&layer) {
            for c in px.iter_mut() {
                *c = soft_light(c.clamp(0.0, 1.0), *n);
            }
        }
        stage(&mut p.d);
    }
}

/// Unsharp mask, threshold 0.
fn unsharp(p: &mut Rgb, amount_pct: f32, radius: f32) {
    if amount_pct <= 0.0 || radius <= 0.0 {
        return;
    }
    let mut low = p.d.clone();
    gauss(&mut low, p.w, p.h, 3, radius);
    let k = amount_pct / 100.0;
    for (v, l) in p.d.iter_mut().zip(&low) {
        *v += k * (*v - *l);
    }
    stage(&mut p.d);
}

/// The high-pass sharpen of the halftone grade renders: the picture plus its high-pass layer, overlay, at `pct` %.
fn high_pass_overlay(p: &mut Rgb, radius: f32, pct: f32) {
    if pct <= 0.0 || radius <= 0.0 {
        return;
    }
    let mut low = p.d.clone();
    gauss(&mut low, p.w, p.h, 3, radius);
    let k = (pct / 100.0).clamp(0.0, 1.0);
    for (v, l) in p.d.iter_mut().zip(&low) {
        let hp = (0.5 + (*v - *l)).clamp(0.0, 1.0);
        *v += (overlay(v.clamp(0.0, 1.0), hp) - *v) * k;
    }
    stage(&mut p.d);
}

/// Square median filter of radius `r` on each channel (8-bit histogram window).
fn median(p: &mut Rgb, r: usize) {
    if r == 0 || p.w == 0 || p.h == 0 {
        return;
    }
    let (w, h) = (p.w, p.h);
    let q: Vec<u8> = p.d.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    let mut out = vec![0u8; q.len()];
    for c in 0..3 {
        for y in 0..h {
            let (y0, y1) = (y.saturating_sub(r), (y + r).min(h - 1));
            let mut hist = [0u32; 256];
            let mut n = 0u32;
            let add = |hist: &mut [u32; 256], n: &mut u32, x: usize, sign: i32| {
                for yy in y0..=y1 {
                    let v = q[(yy * w + x) * 3 + c] as usize;
                    if sign > 0 {
                        hist[v] += 1;
                        *n += 1;
                    } else {
                        hist[v] -= 1;
                        *n -= 1;
                    }
                }
            };
            for x in 0..=r.min(w - 1) {
                add(&mut hist, &mut n, x, 1);
            }
            for x in 0..w {
                if x > 0 {
                    if x + r < w {
                        add(&mut hist, &mut n, x + r, 1);
                    }
                    if x > r {
                        add(&mut hist, &mut n, x - r - 1, -1);
                    }
                }
                let half = n.div_ceil(2);
                let (mut acc, mut m) = (0u32, 0usize);
                while m < 255 {
                    acc += hist[m];
                    if acc >= half {
                        break;
                    }
                    m += 1;
                }
                out[(y * w + x) * 3 + c] = m as u8;
            }
        }
    }
    for (v, o) in p.d.iter_mut().zip(&out) {
        *v = *o as f32 / 255.0;
    }
}

/// The levels of the panel: black / middle / white input handles and the luma output ends.
/// `pre_gamma` is the 1.5 gamma the plug-in applies first (not for the halftone grade renders).
fn levels(p: &mut Rgb, s: &DitherSpec, pre_gamma: bool) {
    let g0 = if pre_gamma { 1.0 / 1.5 } else { 1.0 };
    let (lo, hi) = (s.levels_low.clamp(0.0, 254.0), s.levels_high.clamp(1.0, 255.0).max(s.levels_low + 1.0));
    let x = ((hi - lo) / 2.0).round() - (hi - s.levels_mid);
    let gamma = if hi - x > 0.0 { 0.01f32.powf(x / (hi - x)) * s.gamma.max(0.01) } else { s.gamma.max(0.01) };
    let (ol, oh) = (s.luma_black / 255.0, s.luma_white / 255.0);
    if pre_gamma {
        for v in p.d.iter_mut() {
            *v = v.clamp(0.0, 1.0).powf(g0);
        }
        stage(&mut p.d);
    }
    for v in p.d.iter_mut() {
        let t = ((v.clamp(0.0, 1.0) * 255.0 - lo) / (hi - lo)).clamp(0.0, 1.0).powf(1.0 / gamma);
        *v = ol + t * (oh - ol);
    }
    stage(&mut p.d);
}

/// A grade channel dithered to `levels` steps (2 = black / white).
fn quantise_plane(plane: &mut [f32], w: usize, h: usize, algo: DitherAlgo, o: &Opts, levels: u32) {
    if levels <= 2 {
        dither_algos::run(algo, plane, w, h, o);
        return;
    }
    let top = (levels - 1) as f32;
    let base: Vec<f32> = plane.iter().map(|v| (v.clamp(0.0, 1.0) * top).floor().min(top - 1.0)).collect();
    for (v, b) in plane.iter_mut().zip(&base) {
        *v = v.clamp(0.0, 1.0) * top - b;
    }
    dither_algos::run(algo, plane, w, h, o);
    for (v, b) in plane.iter_mut().zip(&base) {
        *v = (b + *v) / top;
    }
}

fn to8(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn nearest8(pal: &[[u8; 3]], c: [u8; 3]) -> [u8; 3] {
    let mut best = (i32::MAX, c);
    for e in pal {
        let d: i32 = (0..3).map(|k| (i32::from(c[k]) - i32::from(e[k])).pow(2)).sum();
        if d < best.0 {
            best = (d, *e);
        }
    }
    best.1
}

/// Pulls a colour toward a bias palette: the nearest entry (of the colour, or of its saturation-boosted
/// copy in the screen style) is blended in by `strength`, harder the closer the entry is.
fn bias_colour(c: [u8; 3], pal: &[[u8; 3]], strength: f32, screen: bool) -> [u8; 3] {
    let mix = |near: [u8; 3], k: f32| -> [u8; 3] {
        [0, 1, 2].map(|i| (f32::from(c[i]) + (f32::from(near[i]) - f32::from(c[i])) * k).round().clamp(0.0, 255.0) as u8)
    };
    if !screen {
        return mix(nearest8(pal, c), strength);
    }
    let avg = (f32::from(c[0]) + f32::from(c[1]) + f32::from(c[2])) / 3.0;
    let boosted = [0, 1, 2].map(|i| (avg + 1.5 * (f32::from(c[i]) - avg)).round().clamp(0.0, 255.0) as u8);
    let near = nearest8(pal, boosted);
    let d: f32 = (0..3).map(|i| (f32::from(c[i]) - f32::from(near[i])).powi(2)).sum::<f32>().sqrt();
    let k = (strength + (1.0 - d / 441.0) * strength * 1.5).min(1.0);
    mix(near, k)
}

/// The bias palette of a spec, when one is asked for and the plug-in has it.
fn bias_of(s: &DitherSpec) -> Option<(Vec<[u8; 3]>, f32)> {
    if s.bias_strength <= 0.0 || s.bias_palette.is_empty() {
        return None;
    }
    let d = plugin_data::data();
    d.bias_palette(&s.bias_palette).map(|p| (p.to_vec(), (s.bias_strength / 100.0).clamp(0.0, 1.0)))
}

fn apply_bias(p: &mut Rgb, bias: &Option<(Vec<[u8; 3]>, f32)>, screen: bool) {
    let Some((pal, k)) = bias else { return };
    let mut cache: HashMap<u32, [u8; 3]> = HashMap::new();
    for px in p.d.chunks_exact_mut(3) {
        let c = [to8(px[0]), to8(px[1]), to8(px[2])];
        let key = (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]);
        let o = *cache.entry(key).or_insert_with(|| bias_colour(c, pal, *k, screen));
        for i in 0..3 {
            px[i] = f32::from(o[i]) / 255.0;
        }
    }
}

/// Colour screens of the indexed grade render: every pixel moves by its distance from the dot centre of a
/// rotated screen before it is mapped onto the palette (angles 0, 22.5 and 45 degrees).
fn halftone_modulate(p: &mut Rgb, algo: DitherAlgo, scale: u32, spread: f32, bias: &Option<(Vec<[u8; 3]>, f32)>, screen: bool) {
    let angle = match algo {
        DitherAlgo::Halftone => 0.0,
        DitherAlgo::Halftone225 => std::f32::consts::PI / 8.0,
        _ => std::f32::consts::PI / 4.0,
    };
    let (c, s) = (angle.cos(), angle.sin());
    let freq = dither_algos::screen_freq(scale);
    let amp = spread / 100.0 * 0.7;
    let w = p.w;
    let mut cache: HashMap<u32, [u8; 3]> = HashMap::new();
    for y in 0..p.h {
        let (mut xr, mut yr) = (y as f32 * s, y as f32 * c);
        for x in 0..w {
            let (u, v) = (xr * freq, yr * freq);
            let (fx, fy) = (u - u.floor() - 0.5, v - v.floor() - 0.5);
            let d2 = fx * fx + fy * fy;
            let b = (if d2 >= 0.25 { 0.5 } else { d2.sqrt() / 0.5 - 0.5 }) * amp * 255.0;
            let i = (y * w + x) * 3;
            let q = [to8(p.d[i]), to8(p.d[i + 1]), to8(p.d[i + 2])];
            let avg = (u32::from(q[0]) + u32::from(q[1]) + u32::from(q[2])) as f32 / 3.0;
            let m = if avg <= 8.0 || avg >= 247.0 { q } else { q.map(|c8| (f32::from(c8) + b).round().clamp(0.0, 255.0) as u8) };
            let m = match bias {
                Some((pal, k)) => {
                    let key = (u32::from(m[0]) << 16) | (u32::from(m[1]) << 8) | u32::from(m[2]);
                    *cache.entry(key).or_insert_with(|| bias_colour(m, pal, *k, screen))
                }
                None => m,
            };
            for (k, v) in m.iter().enumerate() {
                p.d[i + k] = f32::from(*v) / 255.0;
            }
            xr += c;
            yr -= s;
        }
    }
}

/// The palette an indexed render maps onto: the given one, a preset of the plug-in, or a perceptual one of `n` colours.
fn indexed_palette(p: &Rgb, s: &DitherSpec) -> Vec<[u8; 3]> {
    if !s.palette.is_empty() {
        return s.palette.iter().map(|c| c.map(to8)).collect();
    }
    if !s.palette_preset.is_empty() {
        let d = plugin_data::data();
        if let Some(pal) = d.palette_preset(&s.palette_preset) {
            return pal.to_vec();
        }
    }
    let n = if s.fade { s.indexed_colors.clamp(2, 64) } else { s.indexed_colors.clamp(2, 8) } as usize;
    let total = p.w * p.h;
    let step = (total / 1_000_000).max(1);
    let px: Vec<[f32; 4]> = (0..total).step_by(step).map(|i| [p.d[i * 3], p.d[i * 3 + 1], p.d[i * 3 + 2], 1.0]).collect();
    quantize::build_palette(&px, PaletteKind::Perceptual, n, Forced::None).unwrap_or_else(|_| vec![[0, 0, 0], [255, 255, 255]])
}

/// Maps the picture onto `pal` (nearest colour, or with the chosen dither).
fn map_to_palette(p: &mut Rgb, pal: &[[u8; 3]], dither: IndexDither) {
    if pal.is_empty() {
        return;
    }
    let mut px: Vec<[f32; 4]> = p.d.chunks_exact(3).map(|c| [c[0], c[1], c[2], 1.0]).collect();
    let mode = match dither {
        IndexDither::None => quantize::Dither::None,
        IndexDither::Diffusion => quantize::Dither::Diffusion,
        IndexDither::Pattern => quantize::Dither::Pattern,
        IndexDither::Noise => quantize::Dither::Noise,
    };
    quantize::quantize(&mut px, p.w, pal, mode, 0.75, None);
    for (o, c) in p.d.chunks_exact_mut(3).zip(&px) {
        o.copy_from_slice(&c[..3]);
    }
}

struct Band {
    colour: [f32; 3],
    lo: f32,
    hi: f32,
    alt: bool,
    /// 0 = highlights, 1 = midtones, 2 = shadows (which spot layer the band is).
    rank: usize,
}

/// The bands of a tonal render, top layer first.
fn bands(s: &DitherSpec) -> Vec<Band> {
    let (hs, ms, ss) = (s.highlights.clamp(0.0, 170.0), s.midtones.clamp(0.0, 128.0), s.shadows.clamp(0.0, 78.0));
    let n = s.tonal_colors.clamp(1, 3) as usize;
    let mut v = if s.bg_black {
        vec![
            Band { colour: s.highlight_color, lo: 170.0 - hs, hi: 255.0, alt: false, rank: 0 },
            Band { colour: s.midtone_color, lo: 128.0 - ms, hi: 170.0, alt: n == 3, rank: 1 },
            Band { colour: s.shadow_color, lo: 78.0 - ss, hi: 128.0, alt: false, rank: 2 },
        ]
    } else {
        // Ink dots on white paper: the darkest band's dots sit on top.
        vec![
            Band { colour: s.shadow_color, lo: 0.0, hi: 85.0 + hs, alt: false, rank: 2 },
            Band { colour: s.midtone_color, lo: 85.0, hi: 128.0 + ms, alt: n == 3, rank: 1 },
            Band { colour: s.highlight_color, lo: 128.0, hi: 177.0 + ss, alt: false, rank: 0 },
        ]
    };
    // 1 colour: highlights only; 2 colours: highlights and midtones.
    let keep: &[usize] = match (n, s.bg_black) {
        (1, _) => &[if s.bg_black { 0 } else { 2 }],
        (2, true) => &[0, 1],
        (2, false) => &[1, 2],
        _ => &[0, 1, 2],
    };
    let mut i = 0;
    v.retain(|_| {
        let k = keep.contains(&i);
        i += 1;
        k
    });
    for b in &mut v {
        b.hi = b.hi.max(b.lo + 1.0);
    }
    v
}

/// Dilates a dot mask by a disc of radius `r`.
fn dilate(m: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    if r == 0 || w == 0 || h == 0 {
        return m.to_vec();
    }
    let mut out = vec![false; m.len()];
    let mut pre = vec![0u32; w + 1];
    for dy in 0..=r {
        let half = ((r * r - dy * dy) as f32).sqrt().floor() as usize;
        for y in 0..h {
            for x in 0..w {
                pre[x + 1] = pre[x] + u32::from(m[y * w + x]);
            }
            for x in 0..w {
                let (lo, hi) = (x.saturating_sub(half), (x + half).min(w - 1));
                if pre[hi + 1] > pre[lo] {
                    if y + dy < h {
                        out[(y + dy) * w + x] = true;
                    }
                    if dy > 0 && y >= dy {
                        out[(y - dy) * w + x] = true;
                    }
                }
            }
        }
    }
    out
}

/// Majority filter of a dot mask over a square window of radius `r` (the median of a 0 / 1 picture).
fn smooth_mask(m: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    let mut sat = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        for x in 0..w {
            sat[(y + 1) * (w + 1) + x + 1] = u32::from(m[y * w + x]) + sat[y * (w + 1) + x + 1] + sat[(y + 1) * (w + 1) + x] - sat[y * (w + 1) + x];
        }
    }
    let mut out = vec![false; m.len()];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let on = sat[y1 * (w + 1) + x1] + sat[y0 * (w + 1) + x0] - sat[y0 * (w + 1) + x1] - sat[y1 * (w + 1) + x0];
            out[y * w + x] = on * 2 > n;
        }
    }
    out
}

/// Shifts a mask by `(d, d)` pixels, wrapping around the edges.
fn shift_wrap(m: &[bool], w: usize, h: usize, d: isize) -> Vec<bool> {
    let mut out = vec![false; m.len()];
    for y in 0..h {
        let sy = (y as isize - d).rem_euclid(h as isize) as usize;
        for x in 0..w {
            let sx = (x as isize - d).rem_euclid(w as isize) as usize;
            out[y * w + x] = m[sy * w + sx];
        }
    }
    out
}

/// The grade render of one picture: returns the new colours.
fn grade(p: &mut Rgb, s: &DitherSpec, scale: usize) {
    let (w, h) = (p.w, p.h);
    let cs = s.colorspace_used();
    let spread = s.spread_used().clamp(0.0, 100.0);
    let id = s.algo.dt_id();
    let screens = s.algo.is_screen();
    let bias = bias_of(s);
    let mixes = id >= 20 && s.fade && !(screens && cs == Colorspace::Indexed);
    let saved = if mixes { p.d.clone() } else { Vec::new() };
    let halftone = matches!(s.algo, DitherAlgo::Halftone | DitherAlgo::Halftone225 | DitherAlgo::Halftone45);
    let beam = ((s.doc_dpi / 150.0).round() as usize).max(1);
    let opts = Opts {
        scale: scale as u32,
        spread: spread / 100.0,
        alt: false,
        error_gain: spread / 100.0,
        beam_blur: beam,
        quant4: cs == Colorspace::Indexed && s.fade,
    };
    if cs == Colorspace::Indexed && halftone {
        // The screens modulate the colours; the palette mapping below does the rest.
        halftone_modulate(p, s.algo, scale as u32, spread, &bias, s.bias_screen);
    } else {
        let lv = s.out_levels.clamp(2, 256);
        match cs {
            Colorspace::Gray => {
                let mut plane: Vec<f32> = p.d.chunks_exact(3).map(|c| (c[0] + c[1] + c[2]) / 3.0).collect();
                quantise_plane(&mut plane, w, h, s.algo, &opts, lv);
                for (o, v) in p.d.chunks_exact_mut(3).zip(&plane) {
                    o.fill(*v);
                }
            }
            _ => {
                let lv = if cs == Colorspace::Indexed { 2 } else { lv };
                for c in 0..3 {
                    let mut plane: Vec<f32> = p.d.chunks_exact(3).map(|px| px[c]).collect();
                    quantise_plane(&mut plane, w, h, s.algo, &opts, lv);
                    for (o, v) in p.d.chunks_exact_mut(3).zip(&plane) {
                        o[c] = *v;
                    }
                }
            }
        }
        // Pattern dithers and screens mix the picture back: normal at 100 - spread % (overlay at the spread for the screens).
        if mixes {
            let o = (if screens { spread } else { 100.0 - spread }) / 100.0;
            if o > 0.0 {
                for (v, orig) in p.d.iter_mut().zip(&saved) {
                    *v = if screens { *v + (overlay(*v, *orig) - *v) * o } else { *v + (*orig - *v) * o };
                }
            }
        }
        if cs == Colorspace::Indexed {
            apply_bias(p, &bias, s.bias_screen);
        }
    }
    if cs == Colorspace::Indexed {
        let pal = indexed_palette(p, s);
        map_to_palette(p, &pal, s.index_dither);
    }
}

/// The whole render on an RGB picture; returns the new colours and, for a tonal render, which pixels carry a dot.
fn render(rgb: &[f32], aw: usize, ah: usize, s: &DitherSpec) -> (Vec<f32>, Vec<bool>) {
    let scale = s.scale.clamp(1, 64) as usize;
    let f = (s.input_dpi.clamp(25, 1200) as f32 / 300.0).min(((24_000_000.0) / (aw * ah).max(1) as f32).sqrt().max(0.05));
    let (w1, h1) = (((aw as f32 * f).round() as usize).max(1), ((ah as f32 * f).round() as usize).max(1));
    let cur = if (w1, h1) == (aw, ah) { rgb.to_vec() } else { resize_nearest(rgb, aw, ah, 3, w1, h1) };
    let shrink = if s.algo.is_screen() { 1 } else { scale };
    let (w, h) =
        if shrink > 1 { (((w1 as f32 / shrink as f32).round() as usize).max(1), ((h1 as f32 / shrink as f32).round() as usize).max(1)) } else { (w1, h1) };
    let cur = if (w, h) == (w1, h1) { cur } else { resize_nearest(&cur, w1, h1, 3, w, h) };
    let mut p = Rgb { w, h, d: cur };
    stage(&mut p.d);

    let cs = s.colorspace_used();
    if !s.tonal {
        hue_sat(&mut p, s.hue, s.saturation);
        if s.invert > 0.0 {
            invert_blend(&mut p, s.invert);
        }
    }
    // High-pass sharpen (instead of the unsharp mask) for the screen dithers of an indexed grade render.
    let screen_grade = !s.tonal && cs == Colorspace::Indexed && s.algo.is_screen();
    if screen_grade && s.sharpen_strength > 1.0 {
        high_pass_overlay(&mut p, s.sharpen_radius, s.sharpen_strength);
    }
    // Grain (positive noise), sharpen, denoise (negative noise), blur, then the levels.
    let t = (scale.saturating_sub(1)) as f32;
    let noise = s.noise_used();
    if noise > 0.0 {
        let amount = (2.0 * noise * f * (0.3 + 0.7 * t / 24.0)).round().min(100.0);
        let blur = ((0.03 * noise).max(0.5) * f * (0.297 * t.powf(0.7) + 0.1) * 10.0).round() / 10.0;
        if amount > 0.0 {
            add_grain(&mut p, amount, blur);
        }
    }
    if !screen_grade {
        unsharp(&mut p, s.sharpen_strength, s.sharpen_radius);
    }
    if noise < 0.0 {
        median(&mut p, (noise.abs() * f).round() as usize);
    }
    if s.blur > 0.0 {
        gauss(&mut p.d, w, h, 3, s.blur);
        stage(&mut p.d);
    }
    levels(&mut p, s, !screen_grade);

    let spread = s.spread.clamp(0.0, 100.0);
    let mut cover = vec![true; w * h];
    let mut out = vec![0.0f32; w * h * 3];
    if s.tonal {
        let beam = ((s.doc_dpi / 150.0).round() as usize).max(1);
        let opts = Opts { scale: scale as u32, spread: spread / 100.0, alt: false, error_gain: 1.0, beam_blur: beam, quant4: false };
        let lut = linear_lut();
        let bands = bands(s);
        let bg = if s.bg_black { [0.0; 3] } else { [1.0; 3] };
        let mut masks: Vec<Vec<bool>> = Vec::with_capacity(bands.len());
        for b in &bands {
            let span = b.hi - b.lo;
            let mut plane: Vec<f32> =
                p.d.chunks_exact(3)
                    .map(|c| {
                        let l = |v: f32| ((v * 255.0 - b.lo) / span).clamp(0.0, 1.0);
                        let g = gray22(&lut, l(c[0]), l(c[1]), l(c[2]));
                        if s.tone_invert { 1.0 - g } else { g }
                    })
                    .collect();
            dither_algos::run(s.algo, &mut plane, w, h, &Opts { alt: b.alt, ..opts });
            let mut on: Vec<bool> = plane.iter().map(|v| if s.bg_black { *v >= 0.5 } else { *v < 0.5 }).collect();
            if s.bleed >= 1.0 {
                on = dilate(&on, w, h, s.bleed.round().clamp(0.0, 32.0) as usize);
            }
            if s.offset != 0.0 && b.rank > 0 {
                on = shift_wrap(&on, w, h, (10.0 * s.offset * b.rank as f32).round() as isize);
            }
            masks.push(on);
        }
        if s.rounding {
            let r = (scale as f32 / 4.0).round().clamp(1.0, 6.0) as usize;
            for m in masks.iter_mut() {
                *m = smooth_mask(m, w, h, r);
            }
        }
        for i in 0..w * h {
            let mut c = bg;
            let mut hit = false;
            for (b, m) in bands.iter().zip(&masks) {
                if m[i] {
                    c = b.colour;
                    hit = true;
                    break;
                }
            }
            out[i * 3..i * 3 + 3].copy_from_slice(&c);
            cover[i] = hit;
        }
    } else {
        grade(&mut p, s, scale);
        out.copy_from_slice(&p.d);
    }

    // Back to the picture's own size.
    let up = |d: &[f32], sw: usize, sh: usize, ch: usize, dw: usize, dh: usize, smooth: bool| {
        if smooth { resize_cubic(d, sw, sh, ch, dw, dh) } else { resize_nearest(d, sw, sh, ch, dw, dh) }
    };
    let (out, cover) = if (w, h) == (w1, h1) {
        (out, cover)
    } else {
        let c: Vec<f32> = cover.iter().map(|b| if *b { 1.0 } else { 0.0 }).collect();
        (up(&out, w, h, 3, w1, h1, s.smooth_resample && !s.tonal), resize_nearest(&c, w, h, 1, w1, h1).into_iter().map(|v| v > 0.5).collect())
    };
    if (w1, h1) == (aw, ah) {
        return (out, cover);
    }
    let c: Vec<f32> = cover.iter().map(|b| if *b { 1.0 } else { 0.0 }).collect();
    (up(&out, w1, h1, 3, aw, ah, s.smooth_resample && !s.tonal), resize_nearest(&c, w1, h1, 1, aw, ah).into_iter().map(|v| v > 0.5).collect())
}

/// The filter: `src` holds the whole reference area (its halo is `Halo::Bounds`).
pub(crate) fn dither(src: &Image, out: Rect, ctx: &Ctx, s: &DitherSpec) -> Vec<f32> {
    let n = src.ch;
    let mut res = src.crop(out);
    let area = ctx.bounds.intersect(&src.rect);
    if n == 0 || area.is_empty() || out.is_empty() {
        return res;
    }
    let (aw, ah) = (area.width() as usize, area.height() as usize);
    let mut rgb = vec![0.0f32; aw * ah * 3];
    for y in 0..ah {
        for x in 0..aw {
            let c = rgba(ctx, src.px(area.x0 + x as i32, area.y0 + y as i32));
            let i = (y * aw + x) * 3;
            rgb[i] = c[0].clamp(0.0, 1.0);
            rgb[i + 1] = c[1].clamp(0.0, 1.0);
            rgb[i + 2] = c[2].clamp(0.0, 1.0);
        }
    }
    let (done, cover) = render(&rgb, aw, ah, s);
    let mix = (s.amount / 100.0).clamp(0.0, 1.0);
    let w = out.width() as usize;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
        if !area.contains(x, y) || (ctx.alpha && px[n - 1] <= 0.0) {
            continue;
        }
        let j = (y - area.y0) as usize * aw + (x - area.x0) as usize;
        let c0 = rgba(ctx, px);
        let c = [c0[0] + (done[j * 3] - c0[0]) * mix, c0[1] + (done[j * 3 + 1] - c0[1]) * mix, c0[2] + (done[j * 3 + 2] - c0[2]) * mix, c0[3]];
        set_rgba(ctx, px, c);
        if ctx.alpha && s.tonal && s.knockout && !cover[j] {
            px[n - 1] *= 1.0 - mix;
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::ColorMode;

    fn ctx(r: Rect) -> Ctx {
        Ctx { bounds: r, mode: ColorMode::Rgb, alpha: false }
    }

    fn ramp(r: Rect) -> Image {
        let mut img = Image::new(r, 3);
        for y in 0..r.height() as usize {
            for x in 0..r.width() as usize {
                let v = x as f32 / (r.width() as f32 - 1.0);
                let i = (y * r.width() as usize + x) * 3;
                img.data[i..i + 3].copy_from_slice(&[v, v * 0.8, v * 0.6]);
            }
        }
        img
    }

    fn flat(r: Rect, v: [f32; 3]) -> Image {
        let mut img = Image::new(r, 3);
        for px in img.data.as_chunks_mut::<3>().0 {
            *px = v;
        }
        img
    }

    fn spec(algo: DitherAlgo) -> DitherSpec {
        DitherSpec { algo, scale: 1, highlight_color: [1.0; 3], ..DitherSpec::default() }
    }

    fn mean(v: &[f32]) -> f32 {
        v.iter().sum::<f32>() / v.len() as f32
    }

    #[test]
    fn tonal_one_colour_is_ink_on_the_background_and_follows_the_picture() {
        let r = Rect::new(0, 0, 64, 16);
        let o = dither(&ramp(r), r, &ctx(r), &spec(DitherAlgo::FloydSteinberg));
        assert!(o.iter().all(|v| *v == 0.0 || *v == 1.0), "black and white only");
        let left = mean(&o[..].chunks_exact(64 * 3).flat_map(|row| row[..16 * 3].iter().copied()).collect::<Vec<_>>());
        let right = mean(&o[..].chunks_exact(64 * 3).flat_map(|row| row[48 * 3..].iter().copied()).collect::<Vec<_>>());
        assert!(left < 0.2 && right > 0.5, "{left} {right}");
    }

    #[test]
    fn white_background_flips_ink_to_the_dark_side() {
        let r = Rect::new(0, 0, 64, 16);
        let mut s = spec(DitherAlgo::FloydSteinberg);
        s.bg_black = false;
        s.highlight_color = [0.0; 3];
        let o = dither(&ramp(r), r, &ctx(r), &s);
        let left = mean(&o.chunks_exact(64 * 3).flat_map(|row| row[..16 * 3].iter().copied()).collect::<Vec<_>>());
        let right = mean(&o.chunks_exact(64 * 3).flat_map(|row| row[48 * 3..].iter().copied()).collect::<Vec<_>>());
        assert!(left < 0.1 && right > left + 0.4, "{left} {right}");
    }

    #[test]
    fn three_colours_use_all_three_band_colours() {
        let r = Rect::new(0, 0, 96, 16);
        let mut s = spec(DitherAlgo::Bayer4);
        s.tonal_colors = 3;
        s.highlight_color = [1.0, 0.0, 0.0];
        s.midtone_color = [0.0, 1.0, 0.0];
        s.shadow_color = [0.0, 0.0, 1.0];
        let o = dither(&ramp(r), r, &ctx(r), &s);
        let has = |c: [f32; 3]| o.as_chunks::<3>().0.contains(&c);
        assert!(has([1.0, 0.0, 0.0]) && has([0.0, 1.0, 0.0]) && has([0.0, 0.0, 1.0]));
    }

    #[test]
    fn two_colours_never_use_the_shadow_colour_and_one_only_the_highlight() {
        let r = Rect::new(0, 0, 96, 16);
        let mut s = spec(DitherAlgo::Bayer4);
        s.highlight_color = [1.0, 0.0, 0.0];
        s.midtone_color = [0.0, 1.0, 0.0];
        s.shadow_color = [0.0, 0.0, 1.0];
        let used = |s: &DitherSpec| -> Vec<[f32; 3]> {
            let mut u: Vec<[f32; 3]> = Vec::new();
            for p in dither(&ramp(r), r, &ctx(r), s).as_chunks::<3>().0 {
                if !u.contains(p) {
                    u.push(*p);
                }
            }
            u
        };
        s.tonal_colors = 2;
        assert!(!used(&s).contains(&[0.0, 0.0, 1.0]));
        s.tonal_colors = 1;
        assert!(used(&s).iter().all(|c| *c == [0.0; 3] || *c == [1.0, 0.0, 0.0]));
    }

    #[test]
    fn knockout_clears_the_background_dots_leave_alpha() {
        let r = Rect::new(0, 0, 32, 8);
        let mut img = Image::new(r, 4);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = if i % 4 == 3 { 1.0 } else { (i / 4 % 32) as f32 / 31.0 };
        }
        let c = Ctx { bounds: r, mode: ColorMode::Rgb, alpha: true };
        let mut s = spec(DitherAlgo::Bayer4);
        s.knockout = true;
        let o = dither(&img, r, &c, &s);
        let alphas: Vec<f32> = o.chunks_exact(4).map(|p| p[3]).collect();
        assert!(alphas.contains(&0.0) && alphas.contains(&1.0));
        assert!(alphas[0] == 0.0 && alphas[31] == 1.0);
    }

    #[test]
    fn scale_makes_cells_and_dpi_changes_the_working_resolution() {
        let r = Rect::new(0, 0, 48, 48);
        let mut s = spec(DitherAlgo::Bayer4);
        s.scale = 4;
        let o = dither(&flat(r, [0.5; 3]), r, &ctx(r), &s);
        // Every 4x4 cell of the output is one flat colour.
        for cy in 0..12usize {
            for cx in 0..12usize {
                let v = o[(cy * 4 * 48 + cx * 4) * 3];
                for dy in 0..4usize {
                    for dx in 0..4usize {
                        assert_eq!(o[((cy * 4 + dy) * 48 + cx * 4 + dx) * 3], v);
                    }
                }
            }
        }
        s.scale = 1;
        s.input_dpi = 75;
        let o = dither(&ramp(r), r, &ctx(r), &s);
        assert_eq!(o[0..3], o[3..6], "75 dpi works at a quarter of the resolution: blocks of 4");
    }

    #[test]
    fn levels_and_luma_move_the_dots() {
        let r = Rect::new(0, 0, 32, 32);
        let src = flat(r, [0.4; 3]);
        let base = mean(&dither(&src, r, &ctx(r), &spec(DitherAlgo::FloydSteinberg)));
        let mut s = spec(DitherAlgo::FloydSteinberg);
        s.levels_high = 100.0;
        let brighter = mean(&dither(&src, r, &ctx(r), &s));
        s.levels_high = 255.0;
        s.luma_white = 120.0;
        let darker = mean(&dither(&src, r, &ctx(r), &s));
        assert!(brighter > base + 0.2 && darker < base - 0.1, "{base} {brighter} {darker}");
    }

    #[test]
    fn sharpen_blur_noise_and_denoise_change_the_picture() {
        let r = Rect::new(0, 0, 40, 40);
        let mut src = ramp(r);
        for (i, v) in src.data.iter_mut().enumerate() {
            *v = (*v + (hash01((i / 3 % 40) as i32, (i / 120) as i32, 0, 5) - 0.5) * 0.4).clamp(0.0, 1.0);
        }
        let base = dither(&src, r, &ctx(r), &spec(DitherAlgo::Bayer4));
        for edit in [
            |s: &mut DitherSpec| s.sharpen_strength = 150.0,
            |s: &mut DitherSpec| s.blur = 6.0,
            |s: &mut DitherSpec| s.noise = 40.0,
            |s: &mut DitherSpec| s.noise = -6.0,
        ] {
            let mut s = spec(DitherAlgo::Bayer4);
            edit(&mut s);
            let o = dither(&src, r, &ctx(r), &s);
            assert_ne!(o, base);
            assert!(o.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn denoise_median_removes_a_lone_speck() {
        let mut p = Rgb { w: 9, h: 9, d: vec![0.2; 9 * 9 * 3] };
        for c in 0..3 {
            p.d[(4 * 9 + 4) * 3 + c] = 1.0;
        }
        median(&mut p, 1);
        assert!(p.d.iter().all(|v| (v - 0.2).abs() < 0.01));
    }

    #[test]
    fn grade_rgb_dithers_each_channel_and_gray_makes_black_and_white() {
        let r = Rect::new(0, 0, 40, 40);
        let src = flat(r, [0.8, 0.5, 0.2]);
        let mut s = spec(DitherAlgo::Bayer8);
        s.tonal = false;
        s.colorspace = Colorspace::Rgb;
        let o = dither(&src, r, &ctx(r), &s);
        assert!(o.iter().all(|v| *v == 0.0 || *v == 1.0));
        let m = [0, 1, 2].map(|c| mean(&o.chunks_exact(3).map(|p| p[c]).collect::<Vec<_>>()));
        assert!(m[0] > m[1] && m[1] > m[2], "{m:?}");
        s.colorspace = Colorspace::Gray;
        let g = dither(&src, r, &ctx(r), &s);
        assert!(g.as_chunks::<3>().0.iter().all(|p| p[0] == p[1] && p[1] == p[2]));
    }

    #[test]
    fn grade_indexed_uses_only_palette_colours_and_hue_sat_invert_apply() {
        let r = Rect::new(0, 0, 48, 24);
        let mut img = ramp(r);
        for (i, v) in img.data.iter_mut().enumerate() {
            if (i / 3) % 48 > 24 {
                *v = 1.0 - *v;
            }
        }
        let mut s = spec(DitherAlgo::FloydSteinberg);
        s.tonal = false;
        s.indexed_colors = 4;
        let o = dither(&img, r, &ctx(r), &s);
        let mut colours: Vec<[u32; 3]> = Vec::new();
        for p in o.as_chunks::<3>().0 {
            let q = p.map(|v| (v * 1000.0) as u32);
            if !colours.contains(&q) {
                colours.push(q);
            }
        }
        assert!(colours.len() <= 4 && colours.len() >= 2, "{colours:?}");
        s.palette = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
        let o = dither(&img, r, &ctx(r), &s);
        assert!(o.as_chunks::<3>().0.iter().all(|p| p[1] == 0.0 && p[2] == 0.0));
        s.palette.clear();
        let base = dither(&img, r, &ctx(r), &s);
        s.hue = 90.0;
        s.saturation = 50.0;
        s.invert = 60.0;
        assert_ne!(dither(&img, r, &ctx(r), &s), base);
    }

    #[test]
    fn old_names_still_parse_and_scale_cells_still_work() {
        assert_eq!(DitherAlgo::from_id("bayer4"), DitherAlgo::Bayer4);
        assert_eq!(DitherAlgo::from_id("halftone"), DitherAlgo::Halftone);
        let s: DitherSpec = serde_json::from_value(serde_json::json!({"algo": "atkinson", "scale": 3})).unwrap();
        assert_eq!(s.algo, DitherAlgo::Atkinson);
        assert_eq!(s.input_dpi, 300);
    }

    #[test]
    fn tiles_of_a_whole_area_filter_agree_with_one_pass() {
        let r = Rect::new(0, 0, 40, 40);
        let src = ramp(r);
        let s = spec(DitherAlgo::Atkinson);
        let full = dither(&src, r, &ctx(r), &s);
        let part = Rect::new(8, 8, 20, 20);
        let tile = dither(&src, part, &ctx(r), &s);
        for y in 8..20usize {
            for x in 8..20usize {
                assert_eq!(full[(y * 40 + x) * 3..(y * 40 + x) * 3 + 3], tile[((y - 8) * 12 + x - 8) * 3..((y - 8) * 12 + x - 8) * 3 + 3]);
            }
        }
    }

    fn grade_spec(algo: DitherAlgo) -> DitherSpec {
        DitherSpec { tonal: false, ..spec(algo) }
    }

    fn colour_ramp(r: Rect) -> Image {
        let mut img = Image::new(r, 3);
        for y in 0..r.height() as usize {
            for x in 0..r.width() as usize {
                let (u, v) = (x as f32 / (r.width() as f32 - 1.0), y as f32 / (r.height() as f32 - 1.0));
                let i = (y * r.width() as usize + x) * 3;
                img.data[i..i + 3].copy_from_slice(&[u, v, 1.0 - u * 0.7]);
            }
        }
        img
    }

    #[test]
    fn without_the_plugin_every_pattern_dither_still_runs_on_generated_tables() {
        use crate::plugin_data::PluginData;
        let r = Rect::new(0, 0, 64, 16);
        crate::plugin_data::with_data(PluginData::fallback(), || {
            for a in [
                DitherAlgo::Knit,
                DitherAlgo::CrossSquare,
                DitherAlgo::Serpentine,
                DitherAlgo::RektBlock,
                DitherAlgo::VariableHatch,
                DitherAlgo::Bayer4,
                DitherAlgo::Bayer8,
                DitherAlgo::Star,
                DitherAlgo::Grid,
                DitherAlgo::VerticalStitch,
                DitherAlgo::HorizontalStitch,
                DitherAlgo::Clock,
                DitherAlgo::Cyber,
                DitherAlgo::BiThread,
                DitherAlgo::Bytewav,
                DitherAlgo::Bitslash,
            ] {
                let o = dither(&ramp(r), r, &ctx(r), &spec(a));
                assert!(o.iter().all(|v| *v == 0.0 || *v == 1.0), "{}", a.name());
                let left = mean(&o.chunks_exact(64 * 3).flat_map(|row| row[..16 * 3].iter().copied()).collect::<Vec<_>>());
                let right = mean(&o.chunks_exact(64 * 3).flat_map(|row| row[48 * 3..].iter().copied()).collect::<Vec<_>>());
                assert!(left < right, "{}: {left} {right}", a.name());
            }
        });
    }

    #[test]
    fn a_table_read_from_the_plugin_replaces_the_generated_one() {
        use crate::plugin_data::PluginData;
        let r = Rect::new(0, 0, 16, 16);
        let one = |v: &str| {
            let js = format!("x={{'Rekt4x4':[[{v},{v},{v},{v}],[{v},{v},{v},{v}],[{v},{v},{v},{v}],[{v},{v},{v},{v}]]}}");
            crate::plugin_data::with_data(PluginData::parse_bundle(&js), || mean(&dither(&flat(r, [0.5; 3]), r, &ctx(r), &spec(DitherAlgo::RektBlock))))
        };
        // Grey of about 0.5 (after the panel's own levels) is above a 0.1 threshold and below a 0.99 one.
        assert!(one("0.1") > 0.9 && one("0.99") < 0.1, "{} {}", one("0.1"), one("0.99"));
    }

    #[test]
    fn bias_colours_follow_the_plugin_arithmetic() {
        let pal = [[0u8, 0, 0], [255, 255, 255]];
        assert_eq!(bias_colour([200, 200, 200], &pal, 0.5, false), [228, 228, 228]);
        assert_eq!(bias_colour([200, 200, 200], &pal, 0.0, false), [200, 200, 200]);
        assert_eq!(bias_colour([200, 200, 200], &pal, 1.0, false), [255, 255, 255]);
        // Screen style: grey 100 is nearest to black (distance 173); strength 0.5 -> 0.5 + 0.607 * 0.75 = 0.955.
        let c = bias_colour([100, 100, 100], &pal, 0.5, true);
        assert!((i32::from(c[0]) - 4).abs() <= 1 && c[0] == c[1] && c[1] == c[2], "{c:?}");
    }

    #[test]
    fn a_palette_preset_of_the_plugin_is_the_palette() {
        use crate::plugin_data::PluginData;
        let r = Rect::new(0, 0, 32, 32);
        let d = PluginData::parse_bundle("x={'colorPresets':{'none':[],'Duo':[{'red':255,'green':0,'blue':0},{'red':0,'green':0,'blue':255}]}}");
        let mut s = grade_spec(DitherAlgo::Bayer4);
        s.palette_preset = "Duo".into();
        crate::plugin_data::with_data(d, || {
            let o = dither(&colour_ramp(r), r, &ctx(r), &s);
            assert!(o.as_chunks::<3>().0.iter().all(|p| (p[0] == 1.0 && p[1] == 0.0 && p[2] == 0.0) || (p[0] == 0.0 && p[1] == 0.0 && p[2] == 1.0)));
        });
        // Not installed: the preset name is ignored and a palette of the picture's own is used.
        crate::plugin_data::with_data(PluginData::fallback(), || {
            let o = dither(&colour_ramp(r), r, &ctx(r), &s);
            assert!(o.as_chunks::<3>().0.iter().any(|p| p[1] > 0.0));
        });
    }

    #[test]
    fn a_bias_palette_pulls_the_colours_toward_it() {
        use crate::plugin_data::PluginData;
        let r = Rect::new(0, 0, 32, 32);
        let d = PluginData::parse_bundle("x={'_BIAS_PALETTES':{'mono':[[0,0,0],[255,255,255]]}}");
        let mut s = grade_spec(DitherAlgo::Bayer4);
        s.indexed_colors = 64;
        s.fade = true;
        let base = crate::plugin_data::with_data(d.clone(), || dither(&colour_ramp(r), r, &ctx(r), &s));
        s.bias_palette = "mono".into();
        s.bias_strength = 100.0;
        s.bias_screen = false;
        let pulled = crate::plugin_data::with_data(d, || dither(&colour_ramp(r), r, &ctx(r), &s));
        assert_ne!(base, pulled);
        let colours = |o: &[f32]| {
            let mut u: Vec<[u32; 3]> = Vec::new();
            for p in o.as_chunks::<3>().0 {
                let q = p.map(|v| (v * 1000.0) as u32);
                if !u.contains(&q) {
                    u.push(q);
                }
            }
            u.len()
        };
        assert!(colours(&pulled) <= 2, "{}", colours(&pulled));
    }

    #[test]
    fn the_screens_of_an_indexed_grade_render_modulate_and_use_the_high_pass_sharpen() {
        let r = Rect::new(0, 0, 48, 48);
        let mut s = grade_spec(DitherAlgo::Halftone45);
        s.indexed_colors = 8;
        let a = dither(&colour_ramp(r), r, &ctx(r), &s);
        s.sharpen_strength = 100.0;
        s.sharpen_radius = 3.0;
        let b = dither(&colour_ramp(r), r, &ctx(r), &s);
        assert_ne!(a, b, "the high-pass sharpen changes the render");
        assert!(a.iter().all(|v| v.is_finite()));
        // The panel pins the spread of these screens.
        assert_eq!(s.spread_used(), 50.0);
        assert_eq!(grade_spec(DitherAlgo::Bayer8).spread_used(), 55.0);
        assert_eq!(DitherSpec { colorspace: Colorspace::Rgb, ..grade_spec(DitherAlgo::Bayer8) }.spread_used(), 100.0);
    }

    #[test]
    fn mosaic_and_square_in_grade_are_always_indexed_and_xerox_pins_the_noise() {
        let r = Rect::new(0, 0, 40, 40);
        let a = dither(&colour_ramp(r), r, &ctx(r), &DitherSpec { colorspace: Colorspace::Rgb, ..grade_spec(DitherAlgo::MosaicHalftone) });
        let b = dither(&colour_ramp(r), r, &ctx(r), &DitherSpec { colorspace: Colorspace::Indexed, ..grade_spec(DitherAlgo::MosaicHalftone) });
        assert_eq!(a, b);
        assert_eq!(DitherSpec { noise: 0.0, ..spec(DitherAlgo::XeroxGrain) }.noise_used(), 50.0);
        assert_eq!(spec(DitherAlgo::Bayer4).noise_used(), 0.0);
    }

    #[test]
    fn bleed_grows_the_dots_offset_moves_the_second_band_and_rounding_smooths() {
        let r = Rect::new(0, 0, 48, 48);
        let src = flat(r, [0.3; 3]);
        let lit = |s: &DitherSpec| mean(&dither(&src, r, &ctx(r), s));
        let mut s = spec(DitherAlgo::Bayer8);
        s.scale = 1;
        let base = lit(&s);
        s.bleed = 2.0;
        assert!(lit(&s) > base + 0.1, "{} {}", lit(&s), base);
        let mut two = spec(DitherAlgo::Bayer8);
        two.scale = 1;
        two.tonal_colors = 2;
        two.midtone_color = [1.0, 0.0, 0.0];
        let plain = dither(&ramp(r), r, &ctx(r), &two);
        two.offset = 1.0;
        assert_ne!(dither(&ramp(r), r, &ctx(r), &two), plain);
        let mut rnd = spec(DitherAlgo::Bayer8);
        rnd.scale = 1;
        let rough = dither(&ramp(r), r, &ctx(r), &rnd);
        rnd.rounding = true;
        assert_ne!(dither(&ramp(r), r, &ctx(r), &rnd), rough);
        let m = smooth_mask(&[true, false, true, true, true, false, true, true, true], 3, 3, 1);
        assert!(m[4] && !smooth_mask(&[false; 9], 3, 3, 1)[4]);
        assert_eq!(dilate(&[false, false, true, false, false], 5, 1, 1), vec![false, true, true, true, false]);
    }

    #[test]
    fn the_beam_smoothing_follows_the_document_resolution_and_smooth_resample_blends() {
        let r = Rect::new(0, 0, 64, 64);
        let mut s = spec(DitherAlgo::HBeamModulation);
        s.scale = 1;
        s.doc_dpi = 72.0;
        let a = dither(&ramp(r), r, &ctx(r), &s);
        s.doc_dpi = 600.0;
        assert_ne!(a, dither(&ramp(r), r, &ctx(r), &s));
        let mut g = grade_spec(DitherAlgo::Bayer4);
        g.colorspace = Colorspace::Rgb;
        g.scale = 4;
        let hard = dither(&colour_ramp(r), r, &ctx(r), &g);
        assert!(hard.iter().all(|v| *v == 0.0 || *v == 1.0));
        g.smooth_resample = true;
        assert!(dither(&colour_ramp(r), r, &ctx(r), &g).iter().any(|v| *v > 0.0 && *v < 1.0));
    }

    #[test]
    fn the_grey_is_the_gray_gamma_profile_of_the_colour() {
        let lut = linear_lut();
        assert!((gray22(&lut, 1.0, 1.0, 1.0) - 1.0).abs() < 1e-4);
        assert!(gray22(&lut, 0.0, 0.0, 0.0).abs() < 1e-6);
        // Green carries most of the light, blue least.
        assert!(gray22(&lut, 0.0, 1.0, 0.0) > gray22(&lut, 1.0, 0.0, 0.0) && gray22(&lut, 1.0, 0.0, 0.0) > gray22(&lut, 0.0, 0.0, 1.0));
    }
}
