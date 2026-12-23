//! Photo-lab filters that stand in for Bryan's Photoshop plug-ins: the DitherTone-style dither
//! (see [`crate::dither_tone`] and [`crate::dither_algos`]) and a Portraiture-style skin smoother
//! (a detail pyramid smoothed band by band, see [`crate::skin_core`], limited to a skin-colour mask, with
//! the enhancement controls on top).

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};

use crate::Ctx;
pub use crate::dither_algos::DitherAlgo;
pub(crate) use crate::dither_tone::dither;
pub use crate::dither_tone::{Colorspace, DitherSpec, IndexDither};
use crate::fxutil::{rgba, set_rgba};
use crate::image::Image;
use crate::other2::{hsl_to_rgb, rgb_to_hsl};
use crate::skin_core;
use rayon::prelude::*;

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
    /// Fine, medium and large detail smoothing, -20..20 (negative brings the detail of that band back up).
    pub fine: f32,
    pub medium: f32,
    pub large: f32,
    /// Smoothing threshold 0-40: how strong an edge must be to stay sharp.
    pub threshold: f32,
    /// Overall smoothing 0-100.
    pub smoothing: f32,
    pub portrait_size: PortraitSize,
    /// Limit the work to skin colours.
    pub mask: bool,
    /// The mask's centre colour: hue 0-200 (100 is about 17 degrees; the slider spans about -25..59 degrees),
    /// saturation and luminance 0-100, latitude 0-100, then the hue width ("fuzziness") and the luminance
    /// width ("tonality"), 0-100 (see [`skin_mask`] for how each one shapes the mask).
    pub mask_hue: f32,
    pub mask_sat: f32,
    pub mask_lum: f32,
    pub mask_latitude: f32,
    pub mask_fuzz: f32,
    pub mask_tone: f32,
    /// Enhancements: on / off, and whether they follow the skin mask.
    pub enhance: bool,
    pub use_mask: bool,
    /// Sharpness and softness 0-40; warmth, tint, brightness and contrast -20..20.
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
            mask_fuzz: 100.0,
            mask_tone: 50.0,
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

/// Portraiture's automatic "portrait size" (10-100) from the longer side of the picture in pixels:
/// the bigger the picture, the bigger the face is assumed to be.
pub fn auto_portrait_size(longer_side: u32) -> f32 {
    ((longer_side as f32 - 1500.0) * 65.0 / 2500.0 + 10.0).clamp(10.0, 100.0)
}

impl SkinSpec {
    /// Blur radii of the fine, medium and large detail bands for a picture of this size.
    pub fn radii(&self, bounds: Rect) -> [i32; 3] {
        if let Some(r) = self.radius {
            let m = r.clamp(1.0, 40.0);
            return [(m / 3.0).round().max(1.0) as i32, m.round() as i32, (m * 2.5).round().min(60.0) as i32];
        }
        let face = match self.portrait_size {
            PortraitSize::Small => 0.6,
            PortraitSize::Medium | PortraitSize::Auto => 1.0,
            PortraitSize::Large => 1.6,
        };
        // Portraiture's size value starts at 10 for a 1500 px picture; below that the face shrinks with the picture.
        let longer = bounds.width().max(bounds.height()).max(1);
        let k = if longer < 1500 { (longer as f32 / 1500.0).max(0.5) } else { (auto_portrait_size(longer) / 10.0).min(8.0) } * face;
        [(k).round().max(1.0) as i32, (3.0 * k).round().max(2.0) as i32, (8.0 * k).round().max(4.0) as i32]
    }
}

/// A raised-cosine bump: 1 at `centre`, falling to 0 at `half_width` away (all in the same units).
fn bump(dist: f32, half_width: f32) -> f32 {
    if half_width <= 0.0 {
        return 0.0;
    }
    let u = (dist.abs() / half_width).min(1.0);
    0.5 * (1.0 + (std::f32::consts::PI * u).cos())
}

/// How skin-like an RGB colour (0-1) is, 0-1: the minimum of three raised-cosine bumps, one over hue, one over
/// saturation and one over luminance (HSL), as the plug-in's colour-range mask builds. The bump centres are the mask
/// controls (hue: slider 0-200 scaled by 76.8 sixty-five-thousandths of a turn, less 4608 of them, so 100 is about
/// 17 degrees; saturation and luminance: percent of the full range). The half-widths follow the latitude (a share of
/// the full range): hue by latitude/50..latitude/5 as "fuzziness" goes 0..100, saturation twice the latitude,
/// luminance the latitude times 1 + tonality. Those formulas and the bump shape were read back out of the
/// plug-in's table builder; the slider-to-range scale of the saturation / luminance / latitude controls (percent of
/// the full range) is inferred.
pub(crate) fn skin_mask(rgb: [f32; 3], s: &SkinSpec) -> f32 {
    let [h, sat, l] = rgb_to_hsl([rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0)]);
    let full = 65535.0f32;
    let lat = (s.mask_latitude.clamp(0.0, 100.0) / 100.0) * full;
    let fuzz = s.mask_fuzz.clamp(0.0, 100.0) * 1.28;
    let tone = s.mask_tone.clamp(0.0, 100.0) * 1.28;
    let centre_hue = (s.mask_hue * 76.8 - 4608.0).rem_euclid(full);
    let dh = {
        let d = (h * full - centre_hue).rem_euclid(full);
        d.min(full - d)
    };
    let hue_half = (lat / 50.0 * (128.0 - fuzz) + lat / 5.0 * fuzz) / 128.0 * 1.08;
    let hue = bump(dh, hue_half);
    let sat_m = bump(sat * full - s.mask_sat.clamp(0.0, 100.0) / 100.0 * full, 2.06 * lat);
    let lum_m = bump(l * full - s.mask_lum.clamp(0.0, 100.0) / 100.0 * full, lat * (1.0 + tone / 128.0));
    hue.min(sat_m).min(lum_m)
}

/// Removal share of a detail band for a slider value (-20..20): gentle at the low end. A negative value
/// has a negative share (the detail of that band comes back up).
fn band_removal(v: f32) -> f32 {
    let t = (v / 20.0).clamp(-1.0, 1.0);
    t.abs().powf(0.75).copysign(t)
}

/// The colour of a pixel as RGB 0-1 whatever the document's mode (`p` holds the colour channels first).
fn rgb_of(ctx: &Ctx, p: &[f32], n: usize) -> [f32; 3] {
    if ctx.mode == ColorMode::Rgb && p.len() >= 3 {
        return [p[0], p[1], p[2]];
    }
    let mut tmp = [0.0f32; 8];
    let m = n.min(8);
    for (t, v) in tmp.iter_mut().zip(p).take(m) {
        *t = *v;
    }
    if ctx.alpha && m > 0 {
        tmp[m - 1] = 1.0;
    }
    let c = rgba(ctx, &tmp[..m]);
    [c[0], c[1], c[2]]
}

/// Skin smoothing: the picture's detail bands (fine / medium / large, by a pyramid with edge-aware smoothing
/// of each level's detail, see [`crate::skin_core`]) calmed through the skin mask; then the enhancements.
pub(crate) fn skin_smooth(src: &Image, out: Rect, ctx: &Ctx, s: &SkinSpec) -> Vec<f32> {
    let n = src.ch;
    let cc = if ctx.alpha { n.saturating_sub(1) } else { n };
    let mut res = src.crop(out);
    if n == 0 || out.is_empty() || cc == 0 {
        return res;
    }
    let [_, r2, _] = s.radii(ctx.bounds);
    let k = (r2 as f32 / 3.0).max(0.5);
    let strength = (s.smoothing / 100.0).clamp(0.0, 1.0);
    let rem = [band_removal(s.fine), band_removal(s.medium), band_removal(s.large)];
    let smoothing_on = strength > 0.0 && s.threshold > 0.0 && rem.iter().any(|r| *r != 0.0);
    let enhancing = s.enhance && (s.sharpness != 0.0 || s.softness != 0.0 || s.warmth != 0.0 || s.tint != 0.0 || s.brightness != 0.0 || s.contrast != 0.0);
    let soft_blur = s.enhance && (s.sharpness != 0.0 || s.softness != 0.0);
    let masking = s.mask || (enhancing && s.use_mask);
    let core = if smoothing_on || soft_blur || masking {
        Some(skin_core::Core::run(src, cc, rem, s.threshold, if smoothing_on { strength } else { 0.0 }, k))
    } else {
        None
    };
    let Some(core) = core else {
        return res;
    };
    let keep = (s.texture / 100.0).clamp(0.0, 1.0);
    let w = out.width() as usize;
    let cm = cc.min(skin_core::MAXC);
    res.par_chunks_mut(w * n).enumerate().for_each(|(row, line)| {
        let y = (out.y0 - src.rect.y0) as usize + row;
        for (col, px) in line.chunks_exact_mut(n).enumerate() {
            if ctx.alpha && px[n - 1] <= 0.0 {
                continue;
            }
            let x = (out.x0 - src.rect.x0) as usize + col;
            let orig: [f32; skin_core::MAXC] = std::array::from_fn(|c| if c < cm { px[c] } else { 0.0 });
            let mut soft1 = [0.0f32; skin_core::MAXC];
            core.blurred(1, x, y, &mut soft1);
            let (mut mask, mut enh_w) = (1.0f32, 1.0f32);
            if masking {
                let m = skin_mask(rgb_of(ctx, &soft1[..cm], n), s);
                if s.mask {
                    mask = m;
                }
                if s.use_mask {
                    enh_w = m;
                }
            }
            if smoothing_on {
                let sm = core.smoothed(x, y);
                for c in 0..cm {
                    let smooth = sm[c] + keep * (orig[c] - sm[c]);
                    px[c] = orig[c] + (smooth - orig[c]) * mask;
                }
            }
            if enhancing && enh_w > 0.0 {
                let mut soft2 = [0.0f32; skin_core::MAXC];
                if soft_blur {
                    core.blurred(2, x, y, &mut soft2);
                }
                enhance(px, ctx, s, enh_w, Some(&soft1[..cm]), Some(&soft2[..cm]), &orig[..cm]);
            }
        }
    });
    res
}

/// Brightness hump per unit of Portraiture's real brightness (slider x 4), in 65535ths, sampled at 17 luminances
/// from 0 to the middle (1/32 steps). Symmetric about the middle.
const BRIGHT_CURVE: [f32; 17] = [0.0, 17.8, 35.8, 54.0, 72.0, 89.9, 107.6, 125.1, 142.2, 158.8, 174.5, 189.0, 201.8, 212.4, 220.6, 225.7, 227.6];
/// Contrast curve per unit of real contrast (slider x 12, negatives halved), same sampling (first half; the
/// upper half is its mirror with the sign flipped): shadows go down and highlights up for a positive value.
const CONTRAST_CURVE: [f32; 17] = [0.0, -7.0, -14.8, -23.0, -31.0, -38.4, -44.5, -49.0, -51.2, -50.7, -48.0, -43.0, -36.5, -28.6, -19.6, -10.0, 0.0];
/// Hue shift per unit of real tint (slider x 2) at 16 hues around the wheel (red first), in 65535ths of a turn:
/// positive and negative sides. Zero through cyan and blue.
const TINT_POS: [f32; 16] = [34.3, 38.8, 62.0, 48.0, 37.1, 31.6, 31.8, 23.4, 5.9, 0.0, 0.0, 0.0, 0.0, 7.4, 25.4, 31.7];
const TINT_NEG: [f32; 16] = [-39.1, -38.8, -62.0, -48.0, -38.7, -37.9, -32.3, -27.4, -10.6, 0.0, 0.0, 0.0, 0.0, -12.8, -28.6, -32.7];
/// Saturation gain per unit of real warmth (slider x 2) at the same 16 hues, in 8192nds: saturation is
/// multiplied by 1 + gain. Zero through cyan and blue; the negative side is about half the positive.
const WARM_POS: [f32; 16] = [247.4, 268.1, 256.5, 367.3, 394.3, 294.4, 208.7, 162.8, 53.0, 0.0, 0.0, 0.0, 0.0, 64.7, 172.8, 206.4];
const WARM_NEG: [f32; 16] = [-128.4, -134.0, -128.2, -183.6, -197.1, -147.2, -104.3, -81.4, -26.5, 0.0, 0.0, 0.0, 0.0, -32.3, -86.4, -104.2];

/// Linear lookup into `t`, a table sampled evenly over `0..1` (`closed`: the last sample wraps to the first).
fn sample(t: &[f32], x: f32, closed: bool) -> f32 {
    let n = if closed { t.len() } else { t.len() - 1 };
    let f = x.clamp(0.0, 1.0) * n as f32;
    let i = (f.floor() as usize).min(n - 1);
    let (a, b) = (t[i], t[(i + 1) % t.len()]);
    a + (b - a) * (f - i as f32)
}

/// Portraiture's tone / colour step on one RGB colour: in HSL, hue shifted by tint (per hue), saturation scaled by
/// warmth (per hue), luminance moved by the brightness and contrast curves. Sliders are the UI values (-20..20).
fn tone_colour(c: [f32; 3], warmth: f32, tint: f32, brightness: f32, contrast: f32) -> [f32; 3] {
    let [h, sat, l] = rgb_to_hsl([c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)]);
    let (real_t, real_w) = (tint * 2.0, warmth * 2.0);
    let (real_b, real_c) = (brightness * 4.0, if contrast < 0.0 { contrast * 6.0 } else { contrast * 12.0 });
    let tint_shape = if real_t >= 0.0 { &TINT_POS } else { &TINT_NEG };
    let warm_shape = if real_w >= 0.0 { &WARM_POS } else { &WARM_NEG };
    let h2 = (h + real_t.abs() * sample(tint_shape, h, true) / 65535.0).rem_euclid(1.0);
    let s2 = (sat * (1.0 + real_w.abs() * sample(warm_shape, h, true) / 8192.0)).clamp(0.0, 1.0);
    // Both luminance curves are sampled over the lower half of the range; the upper half mirrors it (contrast flips sign).
    let half = 2.0 * l.min(1.0 - l);
    let tone = real_b * sample(&BRIGHT_CURVE, half, false) + real_c * sample(&CONTRAST_CURVE, half, false) * if l <= 0.5 { 1.0 } else { -1.0 };
    let l2 = (l + tone / 65535.0).clamp(0.0, 1.0);
    hsl_to_rgb([h2, s2, l2])
}

/// Sharpness, softness, warmth, tint, brightness and contrast on one pixel, weighted by `wt`.
fn enhance(px: &mut [f32], ctx: &Ctx, s: &SkinSpec, wt: f32, blur1: Option<&[f32]>, blur2: Option<&[f32]>, orig: &[f32]) {
    let mut c = rgba(ctx, px);
    let before = [c[0], c[1], c[2]];
    let cc = orig.len().min(3);
    // Sharpness adds back the fine detail; softness pulls toward the medium blur (approximate: the plug-in's
    // blur widths are not recovered).
    if let (Some(p1), true) = (blur1, s.sharpness != 0.0) {
        let k = s.sharpness / 40.0 * 1.5;
        for (v, (o, b)) in c.iter_mut().zip(orig.iter().zip(p1)).take(cc) {
            *v += k * (o - b);
        }
    }
    if let (Some(p2), true) = (blur2, s.softness != 0.0) {
        let k = (s.softness / 40.0 * 0.6).clamp(0.0, 1.0);
        for (v, b) in c.iter_mut().zip(p2).take(cc) {
            *v += (b - *v) * k;
        }
    }
    if s.warmth != 0.0 || s.tint != 0.0 || s.brightness != 0.0 || s.contrast != 0.0 {
        let t = tone_colour([c[0], c[1], c[2]], s.warmth, s.tint, s.brightness, s.contrast);
        c[..3].copy_from_slice(&t);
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

    /// A 192 x 96 picture: skin on the left, blue on the right, pixel noise plus a slow wave.
    fn skin_big() -> (Rect, Image) {
        let r = Rect::new(0, 0, 192, 96);
        let mut img = Image::new(r, 3);
        for y in 0..96 {
            for x in 0..192 {
                let wave = 0.03 * ((x as f32 / 6.0).sin() * (y as f32 / 6.0).sin());
                let noise = (hash01(x, y, 0, 3) - 0.5) * 0.06 + wave;
                let base = if x < 96 { [0.85, 0.62, 0.52] } else { [0.1, 0.3, 0.8] };
                let i = (y as usize * 192 + x as usize) * 3;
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
        SkinSpec { fine: 20.0, medium: 20.0, large: 20.0, radius: Some(4.0), ..SkinSpec::default() }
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
        assert!(v(&only_fine) < var(&img.data, 6, 18), "fine band");
        // The large band needs a bigger picture (more pyramid levels) and some large-scale texture.
        let (br, big) = skin_big();
        let region = |d: &[f32]| {
            let v: Vec<f32> = (20..70usize).flat_map(|y| (20..90usize).map(move |x| (y * 192 + x) * 3)).map(|i| d[i]).collect();
            let m = v.iter().sum::<f32>() / v.len() as f32;
            v.iter().map(|a| (a - m) * (a - m)).sum::<f32>() / v.len() as f32
        };
        let base_big = SkinSpec { fine: 0.0, medium: 0.0, large: 0.0, radius: Some(2.0), ..SkinSpec::default() };
        let only_large = SkinSpec { large: 20.0, ..base_big.clone() };
        let big_out = skin_smooth(&big, br, &ctx(br), &only_large);
        assert!(region(&big_out) < region(&big.data) * 0.97, "large band: {} vs {}", region(&big_out), region(&big.data));
        let fine_only_big = skin_smooth(&big, br, &ctx(br), &SkinSpec { fine: 20.0, ..base_big });
        assert!(region(&fine_only_big) < region(&big.data), "fine band on the big picture");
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
            let o = skin_smooth(&img, r, &ctx(r), &SkinSpec { threshold: t / 2.5, ..strong() });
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
        let narrow = SkinSpec { mask_latitude: 5.0, mask_hue: 0.0, ..SkinSpec::default() };
        assert!(skin_mask(skin, &narrow) < 0.1, "a mask centred on red-pink with little latitude drops skin");
        // Slider 100 is about 17 degrees: a colour at that hue sits at the top of the hue bump.
        let at_17 = hsl_to_rgb([16.9 / 360.0, 0.5, 0.5]);
        assert!(skin_mask(at_17, &SkinSpec { mask_fuzz: 0.0, mask_latitude: 40.0, ..SkinSpec::default() }) > 0.6);
        // Fuzziness 0 makes the hue window much narrower than fuzziness 100.
        let off_hue = hsl_to_rgb([36.0 / 360.0, 0.5, 0.5]);
        let (tight, loose) = (SkinSpec { mask_fuzz: 0.0, ..SkinSpec::default() }, SkinSpec::default());
        assert!(skin_mask(off_hue, &tight) < skin_mask(off_hue, &loose));
        assert!(skin_mask(off_hue, &tight) < 0.05, "{}", skin_mask(off_hue, &tight));
        assert_eq!(skin_mask(skin, &SkinSpec { mask_latitude: 0.0, ..SkinSpec::default() }), 0.0, "latitude 0 selects nothing");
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
        let sat = |d: &[f32], x: usize| rgb_to_hsl([at(d, x, 0), at(d, x, 1), at(d, x, 2)])[1];
        let warm = skin_smooth(&img, r, &ctx(r), &SkinSpec { warmth: 20.0, ..base.clone() });
        assert!(sat(&warm, 10) > sat(&img.data, 10) + 0.05, "warmth raises the saturation of skin hues");
        assert!((sat(&warm, 40) - sat(&img.data, 40)).abs() < 1e-4, "cyan-blue hues are untouched by warmth");
        let cool = skin_smooth(&img, r, &ctx(r), &SkinSpec { warmth: -20.0, ..base.clone() });
        assert!(sat(&cool, 10) < sat(&img.data, 10), "negative warmth lowers it");
        let bright = skin_smooth(&img, r, &ctx(r), &SkinSpec { brightness: 20.0, ..base.clone() });
        assert!(at(&bright, 10, 1) > at(&img.data, 10, 1));
        let dark = skin_smooth(&img, r, &ctx(r), &SkinSpec { brightness: -20.0, ..base.clone() });
        assert!(at(&dark, 10, 1) < at(&img.data, 10, 1));
        let tint = skin_smooth(&img, r, &ctx(r), &SkinSpec { tint: 20.0, ..base.clone() });
        let hue = |d: &[f32], x: usize| rgb_to_hsl([at(d, x, 0), at(d, x, 1), at(d, x, 2)])[0];
        assert!(hue(&tint, 10) > hue(&img.data, 10) + 0.01, "tint turns the skin hue");
        let contrast = skin_smooth(&img, r, &ctx(r), &SkinSpec { contrast: 20.0, ..base.clone() });
        assert!(at(&contrast, 10, 0) > at(&img.data, 10, 0), "bright pixels get brighter");
        let sharp = skin_smooth(&img, r, &ctx(r), &SkinSpec { sharpness: 40.0, ..base.clone() });
        assert!(var(&sharp, 6, 18) > var(&img.data, 6, 18));
        let soft = skin_smooth(&img, r, &ctx(r), &SkinSpec { softness: 40.0, ..base.clone() });
        assert!(var(&soft, 6, 18) < var(&img.data, 6, 18));
        let off = skin_smooth(&img, r, &ctx(r), &SkinSpec { warmth: 20.0, enhance: false, ..base.clone() });
        assert_eq!(off, img.data, "enhancements off");
        let masked = skin_smooth(&img, r, &ctx(r), &SkinSpec { warmth: 20.0, tint: 20.0, use_mask: true, ..base });
        assert!(sat(&masked, 10) > sat(&img.data, 10), "skin warmed");
        assert!((at(&masked, 40, 0) - at(&img.data, 40, 0)).abs() < 1e-6, "blue untouched with the skin mask");
    }

    #[test]
    fn flat_areas_are_unchanged_and_the_result_is_repeatable() {
        let r = Rect::new(0, 0, 64, 40);
        let mut flat = Image::new(r, 3);
        for px in flat.data.chunks_mut(3) {
            px.copy_from_slice(&[0.85, 0.62, 0.52]);
        }
        let o = skin_smooth(&flat, r, &ctx(r), &strong());
        assert!(o.iter().zip(&flat.data).all(|(a, b)| (a - b).abs() < 1e-5), "a flat picture does not move");
        let (r2, img) = skin_and_blue();
        let a = skin_smooth(&img, r2, &ctx(r2), &SkinSpec::default());
        assert_eq!(a, skin_smooth(&img, r2, &ctx(r2), &SkinSpec::default()), "same input, same output");
    }

    #[test]
    fn negative_band_values_bring_detail_back() {
        let (r, img) = skin_and_blue();
        let up = skin_smooth(&img, r, &ctx(r), &SkinSpec { fine: -20.0, medium: -20.0, large: -20.0, radius: Some(4.0), ..SkinSpec::default() });
        assert!(var(&up, 6, 18) > var(&img.data, 6, 18) * 1.1, "negative bands raise the detail");
    }

    #[test]
    fn a_large_picture_runs_in_seconds() {
        const SIDE: i32 = 6000;
        // 36 MP.
        let r = Rect::new(0, 0, SIDE, SIDE);
        let mut img = Image::new(r, 3);
        for (i, px) in img.data.chunks_mut(3).enumerate() {
            let (x, y) = ((i % SIDE as usize) as i32, (i / SIDE as usize) as i32);
            let n = (hash01(x, y, 0, 3) - 0.5) * 0.06;
            px.copy_from_slice(&[0.85 + n, 0.62 + n, 0.52 + n]);
        }
        let t = std::time::Instant::now();
        let o = skin_smooth(&img, r, &ctx(r), &SkinSpec::default());
        let secs = t.elapsed().as_secs_f32();
        assert_eq!(o.len(), img.data.len());
        eprintln!("36 MP took {secs} s");
        assert!(secs < 20.0, "36 MP took {secs} s");
    }

    #[test]
    fn tone_curves_are_symmetric_and_zero_at_rest() {
        let c = [0.5, 0.4, 0.3];
        let same = tone_colour(c, 0.0, 0.0, 0.0, 0.0);
        assert!(same.iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-4), "no sliders, no change: {same:?}");
        // Black and white stay put under brightness; contrast pushes the shadows down and the highlights up.
        let black = tone_colour([0.0; 3], 0.0, 0.0, 20.0, 0.0);
        assert!(black[0].abs() < 1e-4);
        let (lo, hi) = (tone_colour([0.25; 3], 0.0, 0.0, 0.0, 20.0)[0], tone_colour([0.75; 3], 0.0, 0.0, 0.0, 20.0)[0]);
        assert!(lo < 0.25 && hi > 0.75, "{lo} {hi}");
        assert!(((0.25 - lo) - (hi - 0.75)).abs() < 1e-4, "contrast is anti-symmetric");
    }

    #[test]
    fn auto_portrait_size_follows_the_picture() {
        assert_eq!(auto_portrait_size(800), 10.0);
        assert!((auto_portrait_size(4000) - 75.0).abs() < 1e-3);
        assert_eq!(auto_portrait_size(9000), 100.0);
    }
}
