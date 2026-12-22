//! Photo-lab filters that stand in for Bryan's Photoshop plug-ins: the DitherTone-style dither
//! (see [`crate::dither_tone`] and [`crate::dither_algos`]) and a Portraiture-style skin smoother
//! (three detail bands smoothed by an edge-preserving blur, limited to a skin-colour mask, with
//! the enhancement controls on top).

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};

pub use crate::dither_algos::DitherAlgo;
pub(crate) use crate::dither_tone::dither;
pub use crate::dither_tone::{Colorspace, DitherSpec, IndexDither};
use crate::fxutil::{rgba, set_rgba, smoothstep};
use crate::image::Image;
use crate::other2::rgb_to_hsl;
use crate::{Ctx, blur};

/// Names of the palette presets of the installed DitherTone (empty when it is not installed).
pub fn dither_palette_presets() -> Vec<String> {
    crate::plugin_data::data().palette_names().iter().map(|s| s.to_string()).collect()
}

/// Names of the installed DitherTone's bias palettes (empty when it is not installed).
pub fn dither_bias_palettes() -> Vec<String> {
    crate::plugin_data::data().bias_names().iter().map(|s| s.to_string()).collect()
}

/// Portraiture's "Portrait Size": how big the face is in the picture (scales the three detail bands).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PortraitSize {
    #[default]
    Auto,
    Small,
    Medium,
    Large,
}

impl PortraitSize {
    /// Parses a command parameter; unknown names mean auto.
    pub fn from_id(s: &str) -> Self {
        match s {
            "small" => Self::Small,
            "medium" => Self::Medium,
            "large" => Self::Large,
            _ => Self::Auto,
        }
    }
}

/// The skin smoother's controls. The defaults are the values Bryan's Portraiture 4 last used
/// (fine 0, medium 6, large 10, threshold 20, smoothing 100, skin colour mask on, enhancements on and all at 0).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkinSpec {
    /// Fine, medium and large detail smoothing, 0-100.
    pub fine: f32,
    pub medium: f32,
    pub large: f32,
    /// Smoothing threshold 0-100: how strong an edge must be to stay sharp.
    pub threshold: f32,
    /// Overall smoothing 0-100.
    pub smoothing: f32,
    pub portrait_size: PortraitSize,
    /// Limit the work to skin colours.
    pub mask: bool,
    /// The mask's centre colour (0-100 each: hue around the wheel, saturation, luminance) and latitude (0-100).
    pub mask_hue: f32,
    pub mask_sat: f32,
    pub mask_lum: f32,
    pub mask_latitude: f32,
    /// Enhancements: on / off, and whether they follow the skin mask.
    pub enhance: bool,
    pub use_mask: bool,
    /// Sharpness and softness 0-100; warmth, tint, brightness and contrast -100..100.
    pub sharpness: f32,
    pub softness: f32,
    pub warmth: f32,
    pub tint: f32,
    pub brightness: f32,
    pub contrast: f32,
    /// Older PhotoCraft option: share (0-100) of the original detail kept inside the mask.
    pub texture: f32,
    /// Older PhotoCraft option: medium-band blur radius in pixels (replaces the picture-size based radii).
    pub radius: Option<f32>,
}

impl Default for SkinSpec {
    fn default() -> Self {
        SkinSpec {
            fine: 0.0,
            medium: 6.0,
            large: 10.0,
            threshold: 20.0,
            smoothing: 100.0,
            portrait_size: PortraitSize::Auto,
            mask: true,
            mask_hue: 98.0,
            mask_sat: 26.0,
            mask_lum: 50.0,
            mask_latitude: 86.0,
            enhance: true,
            use_mask: false,
            sharpness: 0.0,
            softness: 0.0,
            warmth: 0.0,
            tint: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            texture: 0.0,
            radius: None,
        }
    }
}

impl SkinSpec {
    /// Blur radii of the fine, medium and large detail bands for a picture of this size.
    pub fn radii(&self, bounds: Rect) -> [i32; 3] {
        if let Some(r) = self.radius {
            let m = r.clamp(1.0, 40.0);
            return [(m / 3.0).round().max(1.0) as i32, m.round() as i32, (m * 2.5).round().min(60.0) as i32];
        }
        let size = ((bounds.width().max(1) as f32) * (bounds.height().max(1) as f32)).sqrt();
        let face = match self.portrait_size {
            PortraitSize::Small => 0.6,
            PortraitSize::Medium | PortraitSize::Auto => 1.0,
            PortraitSize::Large => 1.6,
        };
        let k = (size / 1500.0).clamp(0.5, 6.0) * face;
        [(k).round().max(1.0) as i32, (3.0 * k).round().max(2.0) as i32, (8.0 * k).round().max(4.0) as i32]
    }
}

/// How skin-like an RGB colour (0-1) is, 0-1, for the mask of a spec: an HSL box around the mask's
/// centre colour, wide with a high latitude, with a soft edge.
pub(crate) fn skin_mask(rgb: [f32; 3], s: &SkinSpec) -> f32 {
    let [h, sat, l] = rgb_to_hsl([rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0)]);
    let lat = (s.mask_latitude / 100.0).clamp(0.0, 1.0);
    let dh = {
        let d = (h - s.mask_hue / 100.0).rem_euclid(1.0);
        d.min(1.0 - d)
    };
    // A near-grey pixel has no hue to speak of: it passes the hue test.
    let hue_term = if sat < 0.03 { 0.0 } else { dh / ((20.0 + 100.0 * lat) / 360.0) };
    let sat_term = (sat - s.mask_sat / 100.0).abs() / (0.15 + 0.6 * lat);
    let lum_term = (l - s.mask_lum / 100.0).abs() / (0.2 + 0.6 * lat);
    let d = hue_term.max(sat_term).max(lum_term);
    (1.0 - smoothstep(0.7, 1.0, d)) * smoothstep(0.04, 0.12, l)
}

/// Removal share of a detail band for a slider value (0-100): gentle at the low end.
fn band_removal(v: f32) -> f32 {
    (v / 100.0).clamp(0.0, 1.0).powf(0.75)
}

/// An edge-preserving blur of a whole picture over `rect` (needs `img` to cover `rect` grown by `r`).
/// A wide radius is run on a copy shrunk by whole blocks (so the window stays about 7 px across) and
/// read back bilinearly: the blur is smooth anyway, and the cost stays flat as the picture grows.
fn stage(img: &Image, rect: Rect, ctx: &Ctx, r: i32, thr: f32) -> Image {
    const DIRECT: i32 = 3;
    if r <= DIRECT {
        return Image { rect, ch: img.ch, data: blur::surface(img, rect, ctx, r as f32, thr) };
    }
    let f = (r + DIRECT - 1) / DIRECT;
    let (n, fw, fh) = (img.ch, img.rect.width() as usize, img.rect.height() as usize);
    let (sw, sh) = (fw.div_ceil(f as usize), fh.div_ceil(f as usize));
    let mut small = Image::new(Rect { x0: 0, y0: 0, x1: sw as i32, y1: sh as i32 }, n);
    for sy in 0..sh {
        for sx in 0..sw {
            let (x0, y0) = (sx * f as usize, sy * f as usize);
            let (x1, y1) = ((x0 + f as usize).min(fw), (y0 + f as usize).min(fh));
            let cnt = ((x1 - x0) * (y1 - y0)) as f32;
            for c in 0..n {
                let mut acc = 0.0;
                for y in y0..y1 {
                    for x in x0..x1 {
                        acc += img.data[(y * fw + x) * n + c];
                    }
                }
                small.data[(sy * sw + sx) * n + c] = acc / cnt;
            }
        }
    }
    let blurred = blur::surface(&small, small.rect, ctx, (r as f32 / f as f32).round(), thr);
    // Joint bilateral read-back: each of the four nearest samples counts by how close its unblurred
    // colour is to this pixel's own, so strong edges stay sharp in the wide bands.
    let cc = if ctx.alpha { n.saturating_sub(1) } else { n };
    let tt = (thr.max(1.0) / 255.0) * 2.5;
    let idx = |x: i32, y: i32| ((y.clamp(0, sh as i32 - 1) as usize) * sw + x.clamp(0, sw as i32 - 1) as usize) * n;
    let mut out = Image::new(rect, n);
    let ow = rect.width() as usize;
    for y in rect.y0..rect.y1 {
        let gy = (y - img.rect.y0) as f32 / f as f32 - 0.5 + 0.5 / f as f32;
        let (iy, ty) = (gy.floor() as i32, gy - gy.floor());
        for x in rect.x0..rect.x1 {
            let gx = (x - img.rect.x0) as f32 / f as f32 - 0.5 + 0.5 / f as f32;
            let (ix, tx) = (gx.floor() as i32, gx - gx.floor());
            let o = ((y - rect.y0) as usize * ow + (x - rect.x0) as usize) * n;
            let own = img.px(x, y);
            let (mut acc, mut wsum) = ([0.0f32; 5], 0.0f32);
            for (dx, dy, bw) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
                let i = idx(ix + dx, iy + dy);
                let diff = (0..cc).map(|c| (own[c] - small.data[i + c]).abs()).fold(0.0f32, f32::max);
                let w = bw * (1.0 - diff / tt).max(0.0) + bw * 1e-4;
                for (c, a) in acc.iter_mut().enumerate().take(n) {
                    *a += blurred[i + c] * w;
                }
                wsum += w;
            }
            for (c, a) in acc.iter().enumerate().take(n) {
                out.data[o + c] = a / wsum.max(1e-9);
            }
        }
    }
    out
}

/// Skin smoothing: three frequency bands (fine / medium / large detail, by repeated
/// edge-preserving blurs) each kept in part, blended in through the skin mask; then the enhancements.
pub(crate) fn skin_smooth(src: &Image, out: Rect, ctx: &Ctx, s: &SkinSpec) -> Vec<f32> {
    let n = src.ch;
    let cc = if ctx.alpha { n.saturating_sub(1) } else { n };
    let mut res = src.crop(out);
    if n == 0 || out.is_empty() {
        return res;
    }
    let [r1, r2, r3] = s.radii(ctx.bounds);
    let thr = 2.0 + s.threshold.clamp(0.0, 100.0) * 0.6;
    let strength = (s.smoothing / 100.0).clamp(0.0, 1.0);
    let rem = [band_removal(s.fine), band_removal(s.medium), band_removal(s.large)];
    let smoothing_on = strength > 0.0 && rem.iter().any(|r| *r > 0.0);
    // Beyond the reference area there is nothing to read.
    let rect1 = out.inflate(r2 + r3).intersect(&src.rect);
    let rect2 = out.inflate(r3).intersect(&rect1);
    // b1 = src blurred r1 (over rect1), b2 = b1 blurred r2 (over rect2), b3 = b2 blurred r3 (over out).
    let (b1, b2, b3) = if smoothing_on || s.enhance {
        let b1 = stage(src, rect1, ctx, r1, thr);
        let b2 = stage(&b1, rect2, ctx, r2, thr);
        let b3 = stage(&b2, out, ctx, r3, thr);
        (Some(b1), Some(b2), Some(b3))
    } else {
        (None, None, None)
    };
    let rgb = ctx.mode == ColorMode::Rgb && cc >= 3;
    let keep = (s.texture / 100.0).clamp(0.0, 1.0);
    let w = out.width() as usize;
    let enhancing = s.enhance && (s.sharpness != 0.0 || s.softness != 0.0 || s.warmth != 0.0 || s.tint != 0.0 || s.brightness != 0.0 || s.contrast != 0.0);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        if ctx.alpha && px[n - 1] <= 0.0 {
            continue;
        }
        let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
        let orig: Vec<f32> = px[..cc].to_vec();
        let (mut mask, mut enh_w) = (1.0f32, 1.0f32);
        if s.mask || (enhancing && s.use_mask) {
            let c = if let Some(b) = &b1 {
                let p = b.px(x, y);
                if rgb {
                    [p[0], p[1], p[2]]
                } else {
                    let c = rgba(ctx, p);
                    [c[0], c[1], c[2]]
                }
            } else {
                let c = rgba(ctx, px);
                [c[0], c[1], c[2]]
            };
            let m = skin_mask(c, s);
            if s.mask {
                mask = m;
            }
            if s.use_mask {
                enh_w = m;
            }
        }
        if smoothing_on && let (Some(b1), Some(b2), Some(b3)) = (&b1, &b2, &b3) {
            let (p1, p2, p3) = (b1.px(x, y), b2.px(x, y), b3.px(x, y));
            let m = mask * strength;
            for c in 0..cc {
                let (d1, d2, d3) = (orig[c] - p1[c], p1[c] - p2[c], p2[c] - p3[c]);
                let smooth = p3[c] + (1.0 - rem[0]) * d1 + (1.0 - rem[1]) * d2 + (1.0 - rem[2]) * d3;
                let smooth = smooth + keep * (orig[c] - smooth);
                px[c] = orig[c] + (smooth - orig[c]) * m;
            }
        }
        if enhancing && enh_w > 0.0 {
            enhance(px, ctx, s, enh_w, b1.as_ref().map(|b| b.px(x, y)), b2.as_ref().map(|b| b.px(x, y)), &orig);
        }
    }
    res
}

/// Sharpness, softness, warmth, tint, brightness and contrast on one pixel, weighted by `wt`.
fn enhance(px: &mut [f32], ctx: &Ctx, s: &SkinSpec, wt: f32, blur1: Option<&[f32]>, blur2: Option<&[f32]>, orig: &[f32]) {
    let mut c = rgba(ctx, px);
    let before = [c[0], c[1], c[2]];
    let cc = orig.len().min(3);
    // Sharpness adds back the fine detail; softness pulls toward the medium blur.
    if let (Some(p1), true) = (blur1, s.sharpness != 0.0) {
        let k = s.sharpness / 100.0 * 1.5;
        for (v, (o, b)) in c.iter_mut().zip(orig.iter().zip(p1)).take(cc) {
            *v += k * (o - b);
        }
    }
    if let (Some(p2), true) = (blur2, s.softness != 0.0) {
        let k = (s.softness / 100.0 * 0.6).clamp(0.0, 1.0);
        for (v, b) in c.iter_mut().zip(p2).take(cc) {
            *v += (b - *v) * k;
        }
    }
    let warm = s.warmth / 100.0 * 0.12;
    c[0] *= 1.0 + warm;
    c[2] *= 1.0 - warm;
    c[1] *= 1.0 - s.tint / 100.0 * 0.08;
    for v in c.iter_mut().take(3) {
        let b = s.brightness / 100.0 * 0.25 * 4.0 * v.clamp(0.0, 1.0) * (1.0 - v.clamp(0.0, 1.0));
        *v = (*v + b - 0.5) * (1.0 + s.contrast / 100.0 * 0.6) + 0.5;
        *v = v.clamp(0.0, 1.0);
    }
    for k in 0..3 {
        c[k] = before[k] + (c[k] - before[k]) * wt;
    }
    set_rgba(ctx, px, c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise::hash01;

    fn ctx(r: Rect) -> Ctx {
        Ctx { bounds: r, mode: ColorMode::Rgb, alpha: false }
    }

    fn skin_and_blue() -> (Rect, Image) {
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
        (r, img)
    }

    fn var(d: &[f32], x0: usize, x1: usize) -> f32 {
        let v: Vec<f32> = (6..18usize).flat_map(|y| (x0..x1).map(move |x| (y * 48 + x) * 3)).map(|i| d[i]).collect();
        let m = v.iter().sum::<f32>() / v.len() as f32;
        v.iter().map(|a| (a - m) * (a - m)).sum::<f32>() / v.len() as f32
    }

    fn strong() -> SkinSpec {
        SkinSpec { fine: 100.0, medium: 100.0, large: 100.0, radius: Some(4.0), ..SkinSpec::default() }
    }

    #[test]
    fn defaults_are_the_last_used_portraiture_values() {
        let s = SkinSpec::default();
        assert_eq!((s.fine, s.medium, s.large, s.threshold, s.smoothing), (0.0, 6.0, 10.0, 20.0, 100.0));
        assert_eq!((s.mask_hue, s.mask_sat, s.mask_lum, s.mask_latitude), (98.0, 26.0, 50.0, 86.0));
        assert!(s.mask && s.enhance && !s.use_mask);
    }

    #[test]
    fn skin_smoothing_calms_skin_and_leaves_other_colours() {
        let (r, img) = skin_and_blue();
        let o = skin_smooth(&img, r, &ctx(r), &strong());
        assert!(var(&o, 6, 18) < var(&img.data, 6, 18) * 0.5, "skin not smoothed");
        assert!((var(&o, 30, 42) - var(&img.data, 30, 42)).abs() < 1e-6, "blue patch changed");
    }

    #[test]
    fn each_band_slider_and_the_smoothing_strength_matter() {
        let (r, img) = skin_and_blue();
        let none = SkinSpec { fine: 0.0, medium: 0.0, large: 0.0, ..strong() };
        assert_eq!(skin_smooth(&img, r, &ctx(r), &none), img.data, "all bands at 0 do nothing");
        let v = |s: &SkinSpec| var(&skin_smooth(&img, r, &ctx(r), s), 6, 18);
        let only_fine = SkinSpec { medium: 0.0, large: 0.0, ..strong() };
        let only_large = SkinSpec { fine: 0.0, medium: 0.0, ..strong() };
        assert!(v(&only_fine) < var(&img.data, 6, 18), "fine band");
        assert!(v(&only_large) < var(&img.data, 6, 18), "large band");
        let half = SkinSpec { smoothing: 50.0, ..strong() };
        assert!(v(&half) > v(&strong()) && v(&half) < var(&img.data, 6, 18), "smoothing strength");
        let keep = SkinSpec { texture: 100.0, ..strong() };
        assert!((v(&keep) - var(&img.data, 6, 18)).abs() < 1e-5, "texture 100 keeps everything");
    }

    #[test]
    fn threshold_keeps_strong_edges() {
        let r = Rect::new(0, 0, 40, 20);
        let mut img = Image::new(r, 3);
        for y in 0..20usize {
            for x in 0..40usize {
                let v = if x < 20 { [0.85, 0.62, 0.52] } else { [0.5, 0.35, 0.28] };
                img.data[(y * 40 + x) * 3..(y * 40 + x) * 3 + 3].copy_from_slice(&v);
            }
        }
        let edge = |t: f32| {
            let o = skin_smooth(&img, r, &ctx(r), &SkinSpec { threshold: t, ..strong() });
            (o[(10 * 40 + 19) * 3] - o[(10 * 40 + 20) * 3]).abs()
        };
        assert!(edge(0.0) > edge(100.0) - 1e-6, "a low threshold keeps the edge at least as hard: {} {}", edge(0.0), edge(100.0));
        assert!(edge(0.0) > 0.2);
    }

    #[test]
    fn mask_controls_move_the_mask() {
        let skin = [0.85, 0.62, 0.52];
        let s = SkinSpec::default();
        assert!(skin_mask(skin, &s) > 0.9);
        assert!(skin_mask([0.1, 0.3, 0.8], &s) < 0.05);
        let narrow = SkinSpec { mask_latitude: 5.0, mask_hue: 50.0, ..SkinSpec::default() };
        assert!(skin_mask(skin, &narrow) < 0.1, "a mask centred on cyan with little latitude drops skin");
        let (r, img) = skin_and_blue();
        let off = SkinSpec { mask: false, ..strong() };
        let o = skin_smooth(&img, r, &ctx(r), &off);
        assert!(var(&o, 30, 42) < var(&img.data, 30, 42) * 0.7, "without the mask the blue is smoothed too");
    }

    #[test]
    fn enhancements_warmth_brightness_contrast_sharpness_softness() {
        let (r, img) = skin_and_blue();
        let base = SkinSpec { fine: 0.0, medium: 0.0, large: 0.0, ..SkinSpec::default() };
        let at = |d: &[f32], x: usize, c: usize| d[(12 * 48 + x) * 3 + c];
        let warm = skin_smooth(&img, r, &ctx(r), &SkinSpec { warmth: 100.0, ..base.clone() });
        assert!(at(&warm, 10, 0) > at(&img.data, 10, 0) && at(&warm, 10, 2) < at(&img.data, 10, 2));
        let bright = skin_smooth(&img, r, &ctx(r), &SkinSpec { brightness: 100.0, ..base.clone() });
        assert!(at(&bright, 10, 1) > at(&img.data, 10, 1));
        let tint = skin_smooth(&img, r, &ctx(r), &SkinSpec { tint: 100.0, ..base.clone() });
        assert!(at(&tint, 10, 1) < at(&img.data, 10, 1));
        let contrast = skin_smooth(&img, r, &ctx(r), &SkinSpec { contrast: 100.0, ..base.clone() });
        assert!(at(&contrast, 10, 0) > at(&img.data, 10, 0), "bright channels get brighter");
        let sharp = skin_smooth(&img, r, &ctx(r), &SkinSpec { sharpness: 100.0, ..base.clone() });
        assert!(var(&sharp, 6, 18) > var(&img.data, 6, 18));
        let soft = skin_smooth(&img, r, &ctx(r), &SkinSpec { softness: 100.0, ..base.clone() });
        assert!(var(&soft, 6, 18) < var(&img.data, 6, 18));
        let off = skin_smooth(&img, r, &ctx(r), &SkinSpec { warmth: 100.0, enhance: false, ..base.clone() });
        assert_eq!(off, img.data, "enhancements off");
        let masked = skin_smooth(&img, r, &ctx(r), &SkinSpec { warmth: 100.0, use_mask: true, ..base });
        assert!(at(&masked, 10, 0) > at(&img.data, 10, 0), "skin warmed");
        assert!((at(&masked, 40, 0) - at(&img.data, 40, 0)).abs() < 1e-6, "blue untouched with the skin mask");
    }
}
