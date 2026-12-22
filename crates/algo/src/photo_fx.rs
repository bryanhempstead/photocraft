//! Photo-lab filters that replace Bryan's Photoshop plug-ins: a DitherTone-style dither (diffusion,
//! ordered, halftone and noise screens; tonal duotone or per-channel grade) and a
//! Portraiture-style skin smoother (edge-preserving blur limited to skin tones, texture kept).

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};

use crate::image::Image;
use crate::noise::hash01;
use crate::{Ctx, blur};

/// Dither algorithm (DitherTone's diffusion, pattern, halftone and modulation groups).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DitherAlgo {
    #[default]
    FloydSteinberg,
    Atkinson,
    Sierra,
    Stucki,
    Burkes,
    Bayer2,
    Bayer4,
    Bayer8,
    Halftone,
    Noise,
}

impl DitherAlgo {
    /// Parses a command parameter; unknown names fall back to Floyd-Steinberg.
    pub fn from_id(s: &str) -> Self {
        match s {
            "atkinson" => Self::Atkinson,
            "sierra" => Self::Sierra,
            "stucki" => Self::Stucki,
            "burkes" => Self::Burkes,
            "bayer2" => Self::Bayer2,
            "bayer4" => Self::Bayer4,
            "bayer8" => Self::Bayer8,
            "halftone" => Self::Halftone,
            "noise" => Self::Noise,
            _ => Self::FloydSteinberg,
        }
    }

    /// Error-diffusion algorithms walk the whole image in order; the rest decide per pixel.
    pub fn diffuses(self) -> bool {
        matches!(self, Self::FloydSteinberg | Self::Atkinson | Self::Sierra | Self::Stucki | Self::Burkes)
    }

    /// `(dx, dy, weight)` taps and the divisor.
    fn taps(self) -> (&'static [(i32, i32, f32)], f32) {
        match self {
            Self::Atkinson => (&[(1, 0, 1.0), (2, 0, 1.0), (-1, 1, 1.0), (0, 1, 1.0), (1, 1, 1.0), (0, 2, 1.0)], 8.0),
            Self::Sierra => {
                (&[(1, 0, 5.0), (2, 0, 3.0), (-2, 1, 2.0), (-1, 1, 4.0), (0, 1, 5.0), (1, 1, 4.0), (2, 1, 2.0), (-1, 2, 2.0), (0, 2, 3.0), (1, 2, 2.0)], 32.0)
            }
            Self::Stucki => (
                &[
                    (1, 0, 8.0),
                    (2, 0, 4.0),
                    (-2, 1, 2.0),
                    (-1, 1, 4.0),
                    (0, 1, 8.0),
                    (1, 1, 4.0),
                    (2, 1, 2.0),
                    (-2, 2, 1.0),
                    (-1, 2, 2.0),
                    (0, 2, 4.0),
                    (1, 2, 2.0),
                    (2, 2, 1.0),
                ],
                42.0,
            ),
            Self::Burkes => (&[(1, 0, 8.0), (2, 0, 4.0), (-2, 1, 2.0), (-1, 1, 4.0), (0, 1, 8.0), (1, 1, 4.0), (2, 1, 2.0)], 32.0),
            _ => (&[(1, 0, 7.0), (-1, 1, 3.0), (0, 1, 5.0), (1, 1, 1.0)], 16.0),
        }
    }
}

/// Everything the dither needs (the dialog's values, already clamped).
#[derive(Clone, Copy, Debug)]
pub(crate) struct DitherSpec {
    pub algo: DitherAlgo,
    /// Dither cell size in pixels.
    pub scale: i32,
    /// Output levels per channel (tonal: levels of the luminance ramp).
    pub levels: u32,
    /// Tonal: luminance → dark..light ramp. Grade: every channel dithered on its own.
    pub tonal: bool,
    pub black: f32,
    pub white: f32,
    pub mid: f32,
    pub invert: bool,
    pub dark: [f32; 4],
    pub light: [f32; 4],
    /// 0–1 mix with the original.
    pub amount: f32,
}

const MAX_CH: usize = 8;

fn tone(v: f32, s: &DitherSpec) -> f32 {
    let span = (s.white - s.black).max(1e-3);
    ((v - s.black) / span).clamp(0.0, 1.0).powf(1.0 / s.mid.max(0.01))
}

/// Prepared working values of one pixel; returns how many.
fn work(px: &[f32], cc: usize, luma: bool, s: &DitherSpec, w: &mut [f32; MAX_CH]) -> usize {
    if luma {
        let y = 0.2126 * px.first().copied().unwrap_or(0.0) + 0.7152 * px.get(1).copied().unwrap_or(0.0) + 0.0722 * px.get(2).copied().unwrap_or(0.0);
        let t = tone(y, s);
        w[0] = if s.invert { 1.0 - t } else { t };
        1
    } else {
        let k = cc.min(MAX_CH);
        for (c, slot) in w.iter_mut().enumerate().take(k) {
            *slot = tone(px.get(c).copied().unwrap_or(0.0), s);
        }
        k
    }
}

/// Writes the quantised working values `q` (0–1) into `dst` (colour channels only).
fn emit(q: &[f32], luma: bool, s: &DitherSpec, dst: &mut [f32], cc: usize) {
    if luma {
        let t = q.first().copied().unwrap_or(0.0);
        for (c, d) in dst.iter_mut().enumerate().take(cc) {
            let (a, b) = (s.dark.get(c).copied().unwrap_or(0.0), s.light.get(c).copied().unwrap_or(1.0));
            *d = a + (b - a) * t;
        }
    } else {
        for (d, v) in dst.iter_mut().zip(q).take(cc) {
            *d = *v;
        }
    }
}

fn bayer(n: u32, x: i32, y: i32) -> f32 {
    let (x, y) = (x.rem_euclid(n as i32) as u32, y.rem_euclid(n as i32) as u32);
    let mut v = 0u32;
    for i in 0..n.trailing_zeros() {
        let (xb, yb) = ((x >> i) & 1, (y >> i) & 1);
        v = (v << 2) | (((xb ^ yb) << 1) | yb);
    }
    (v as f32 + 0.5) / (n * n) as f32
}

fn threshold(algo: DitherAlgo, x: i32, y: i32, cx: i32, cy: i32, scale: i32) -> f32 {
    match algo {
        DitherAlgo::Bayer2 => bayer(2, cx, cy),
        DitherAlgo::Bayer4 => bayer(4, cx, cy),
        DitherAlgo::Bayer8 => bayer(8, cx, cy),
        DitherAlgo::Halftone => {
            // 45° dot screen; the dot pitch is four dither cells.
            let p = (scale.max(1) * 4) as f32;
            let (u, v) = ((x as f32 + y as f32) * std::f32::consts::FRAC_1_SQRT_2 / p, (x as f32 - y as f32) * std::f32::consts::FRAC_1_SQRT_2 / p);
            0.5 + 0.25 * ((std::f32::consts::TAU * u).cos() + (std::f32::consts::TAU * v).cos())
        }
        _ => hash01(cx, cy, 0, 7),
    }
}

fn quantise(v: f32, levels: u32, thr: f32) -> f32 {
    let top = (levels.max(2) - 1) as f32;
    let f = v.clamp(0.0, 1.0) * top;
    let lo = f.floor();
    ((lo + if f - lo > thr { 1.0 } else { 0.0 }).min(top)) / top
}

/// The dither itself. Error diffusion needs the whole reference area in `src`
/// (its halo is `Halo::Bounds`); the other algorithms only read one cell.
pub(crate) fn dither(src: &Image, out: Rect, ctx: &Ctx, s: &DitherSpec) -> Vec<f32> {
    let n = src.ch;
    if n == 0 || n > MAX_CH {
        return src.crop(out);
    }
    let cc = if ctx.alpha { n - 1 } else { n };
    let luma = s.tonal && ctx.mode == ColorMode::Rgb && cc >= 3;
    let sc = s.scale.max(1);
    let levels = s.levels.clamp(2, 256);
    let mut res = src.crop(out);
    let w = out.width() as usize;
    let mix = |px: &mut [f32], q: &[f32]| {
        let mut d = [0.0f32; MAX_CH];
        emit(q, luma, s, &mut d, cc);
        for (p, v) in px.iter_mut().zip(d).take(cc) {
            *p += (v - *p) * s.amount;
        }
    };
    if !s.algo.diffuses() {
        for (i, px) in res.chunks_exact_mut(n).enumerate() {
            if ctx.alpha && px[n - 1] <= 0.0 {
                continue;
            }
            let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
            let (cx, cy) = (x.div_euclid(sc), y.div_euclid(sc));
            let halftone = s.algo == DitherAlgo::Halftone;
            let (sx, sy) = if halftone || sc == 1 { (x, y) } else { (cx * sc + sc / 2, cy * sc + sc / 2) };
            let (sx, sy) = (sx.clamp(src.rect.x0, src.rect.x1 - 1), sy.clamp(src.rect.y0, src.rect.y1 - 1));
            let mut v = [0.0f32; MAX_CH];
            let wn = work(src.px(sx, sy), cc, luma, s, &mut v);
            let thr = threshold(s.algo, x, y, cx, cy, sc);
            let mut q = [0.0f32; MAX_CH];
            for (slot, val) in q.iter_mut().zip(v).take(wn) {
                *slot = quantise(val, levels, thr);
            }
            mix(px, &q[..wn]);
        }
        return res;
    }

    let area = ctx.bounds.intersect(&src.rect);
    if area.is_empty() {
        return res;
    }
    let (gw, gh) = ((area.width() as usize).div_ceil(sc as usize), (area.height() as usize).div_ceil(sc as usize));
    let wn = if luma { 1 } else { cc.min(MAX_CH) };
    let top = (levels - 1) as f32;
    let (taps, div) = s.algo.taps();
    let mut idx = vec![0u8; gw.saturating_mul(gh).saturating_mul(wn)];
    let stride = (gw + 4) * wn;
    let mut err = vec![vec![0.0f32; stride]; 3];
    for gy in 0..gh {
        for gx in 0..gw {
            // Cell average, so a coarse dither follows the picture instead of one sample of it.
            let (x0, y0) = (area.x0 + (gx as i32) * sc, area.y0 + (gy as i32) * sc);
            let (x1, y1) = ((x0 + sc).min(area.x1), (y0 + sc).min(area.y1));
            let mut acc = [0.0f32; MAX_CH];
            let mut cnt = 0.0f32;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let mut v = [0.0f32; MAX_CH];
                    work(src.px(xx, yy), cc, luma, s, &mut v);
                    for (a, x) in acc.iter_mut().zip(v).take(wn) {
                        *a += x;
                    }
                    cnt += 1.0;
                }
            }
            for (c, total) in acc.iter().enumerate().take(wn) {
                let want = total / cnt.max(1.0) + err.get(gy % 3).and_then(|r| r.get((gx + 2) * wn + c)).copied().unwrap_or(0.0);
                let q = (want.clamp(0.0, 1.0) * top).round();
                if let Some(slot) = idx.get_mut((gy * gw + gx) * wn + c) {
                    *slot = q as u8;
                }
                let e = (want - q / top).clamp(-1.0, 1.0);
                for &(dx, dy, wt) in taps {
                    if let Some(cell) = err.get_mut((gy + dy as usize) % 3).and_then(|r| r.get_mut(((gx as i32 + dx + 2) as usize) * wn + c)) {
                        *cell += e * wt / div;
                    }
                }
            }
        }
        if let Some(r) = err.get_mut(gy % 3) {
            r.fill(0.0);
        }
    }
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
        if !area.contains(x, y) || (ctx.alpha && px[n - 1] <= 0.0) {
            continue;
        }
        let (gx, gy) = (((x - area.x0) / sc) as usize, ((y - area.y0) / sc) as usize);
        let mut q = [0.0f32; MAX_CH];
        for (c, slot) in q.iter_mut().enumerate().take(wn) {
            *slot = idx.get((gy * gw + gx) * wn + c).copied().unwrap_or(0) as f32 / top;
        }
        mix(px, &q[..wn]);
    }
    res
}

/// How skin-like an RGB colour (0–1) is, 0–1. `tolerance` 0–100 widens the soft edge.
pub(crate) fn skin_mask(r: f32, g: f32, b: f32, tolerance: f32) -> f32 {
    let (r, g, b) = (r * 255.0, g * 255.0, b * 255.0);
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let cb = 128.0 - 0.168_736 * r - 0.331_264 * g + 0.5 * b;
    let cr = 128.0 + 0.5 * r - 0.418_688 * g - 0.081_312 * b;
    let d = (77.0 - cb).max(cb - 127.0).max(133.0 - cr).max(cr - 173.0).max(0.0);
    let feather = 2.0 + tolerance.clamp(0.0, 100.0) * 0.3;
    let t = (d / feather).clamp(0.0, 1.0);
    let edge = 1.0 - t * t * (3.0 - 2.0 * t);
    let l = ((y - 20.0) / 30.0).clamp(0.0, 1.0);
    edge * l * l * (3.0 - 2.0 * l)
}

/// Skin smoothing: an edge-preserving blur blended in by a soft skin-tone mask. `texture`
/// (0–100) keeps that share of the fine detail, `amount` (0–100) is how far the smoothing goes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn skin_smooth(
    src: &Image,
    out: Rect,
    ctx: &Ctx,
    radius: f32,
    threshold: f32,
    amount: f32,
    texture: f32,
    tolerance: f32,
    skin_only: bool,
) -> Vec<f32> {
    let n = src.ch;
    let cc = if ctx.alpha { n.saturating_sub(1) } else { n };
    let low = blur::surface(src, out, ctx, radius, threshold);
    let (a, keep) = ((amount / 100.0).clamp(0.0, 1.0), (texture / 100.0).clamp(0.0, 1.0));
    let rgb = ctx.mode == ColorMode::Rgb && cc >= 3;
    let mut res = src.crop(out);
    if n == 0 || low.len() != res.len() {
        return res;
    }
    for (px, lw) in res.chunks_exact_mut(n).zip(low.chunks_exact(n)) {
        if ctx.alpha && px[n - 1] <= 0.0 {
            continue;
        }
        let m = if skin_only && rgb { skin_mask(lw[0], lw[1], lw[2], tolerance) } else { 1.0 } * a;
        if m <= 0.0 {
            continue;
        }
        for c in 0..cc {
            let (o, l) = (px[c], lw[c]);
            px[c] = o + (l + (o - l) * keep - o) * m;
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(r: Rect) -> Ctx {
        Ctx { bounds: r, mode: ColorMode::Rgb, alpha: false }
    }

    fn flat(r: Rect, v: [f32; 3]) -> Image {
        let mut img = Image::new(r, 3);
        for px in img.data.as_chunks_mut::<3>().0 {
            *px = v;
        }
        img
    }

    fn spec(algo: DitherAlgo, tonal: bool) -> DitherSpec {
        DitherSpec {
            algo,
            scale: 1,
            levels: 2,
            tonal,
            black: 0.0,
            white: 1.0,
            mid: 1.0,
            invert: false,
            dark: [0.0, 0.0, 0.0, 1.0],
            light: [1.0, 1.0, 1.0, 1.0],
            amount: 1.0,
        }
    }

    #[test]
    fn every_algorithm_keeps_the_mean_and_uses_only_two_values() {
        let r = Rect::new(0, 0, 64, 64);
        let src = flat(r, [0.3, 0.3, 0.3]);
        for algo in [
            DitherAlgo::FloydSteinberg,
            DitherAlgo::Atkinson,
            DitherAlgo::Sierra,
            DitherAlgo::Stucki,
            DitherAlgo::Burkes,
            DitherAlgo::Bayer2,
            DitherAlgo::Bayer4,
            DitherAlgo::Bayer8,
            DitherAlgo::Noise,
        ] {
            let o = dither(&src, r, &ctx(r), &spec(algo, true));
            assert!(o.iter().all(|v| *v == 0.0 || *v == 1.0), "{algo:?}");
            let mean = o.iter().sum::<f32>() / o.len() as f32;
            // Atkinson drops a quarter of the error on purpose, so it lands lighter or darker.
            // A 2×2 screen only has five grey steps.
            let tol = if matches!(algo, DitherAlgo::Atkinson | DitherAlgo::Bayer2) { 0.12 } else { 0.05 };
            assert!((mean - 0.3).abs() < tol, "{algo:?} mean {mean}");
        }
    }

    #[test]
    fn grade_mode_and_coarse_cells_and_tiles_agree() {
        let r = Rect::new(0, 0, 40, 40);
        let src = flat(r, [0.2, 0.5, 0.8]);
        let mut s = spec(DitherAlgo::Burkes, false);
        s.levels = 4;
        s.scale = 4;
        let whole = dither(&src, r, &ctx(r), &s);
        assert!(whole.as_chunks::<3>().0.iter().all(|p| p.iter().all(|v| (v * 3.0 - (v * 3.0).round()).abs() < 1e-4)));
        let mut o = spec(DitherAlgo::Bayer4, false);
        o.levels = 4;
        let part = Rect::new(8, 8, 20, 20);
        let full = dither(&src, r, &ctx(r), &o);
        let tile = dither(&src, part, &ctx(r), &o);
        for y in 8..20usize {
            for x in 8..20usize {
                let a = &full[(y * 40 + x) * 3..(y * 40 + x) * 3 + 3];
                let b = &tile[((y - 8) * 12 + (x - 8)) * 3..((y - 8) * 12 + (x - 8)) * 3 + 3];
                assert_eq!(a, b);
            }
        }
    }

    #[test]
    fn skin_smoothing_calms_skin_and_leaves_other_colours() {
        let r = Rect::new(0, 0, 48, 24);
        let mut img = Image::new(r, 3);
        for y in 0..24 {
            for x in 0..48 {
                let noise = (hash01(x, y, 0, 3) - 0.5) * 0.08;
                let base = if x < 24 { [0.85, 0.62, 0.52] } else { [0.1, 0.3, 0.8] };
                let i = (y as usize * 48 + x as usize) * 3;
                for (c, b) in base.iter().enumerate() {
                    img.data[i + c] = b + noise;
                }
            }
        }
        let var = |d: &[f32], x0: usize, x1: usize| {
            let v: Vec<f32> = (6..18usize).flat_map(|y| (x0..x1).map(move |x| (y * 48 + x) * 3)).map(|i| d[i]).collect();
            let m = v.iter().sum::<f32>() / v.len() as f32;
            v.iter().map(|a| (a - m) * (a - m)).sum::<f32>() / v.len() as f32
        };
        let o = skin_smooth(&img, r, &ctx(r), 4.0, 20.0, 100.0, 0.0, 30.0, true);
        assert!(var(&o, 6, 18) < var(&img.data, 6, 18) * 0.5, "skin not smoothed");
        assert!((var(&o, 30, 42) - var(&img.data, 30, 42)).abs() < 1e-6, "blue patch changed");
    }
}
