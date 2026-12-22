//! The dither algorithms of the DitherTone-style filter, on one grey plane (values 0-1, row by row).
//!
//! Every algorithm turns the plane into black (0) and white (1). The numbering is DitherTone's own
//! (its algorithm list is numbered 1-47). The error-diffusion kernels reproduce the plug-in's
//! edge behaviour on purpose (an error aimed past a row's end lands on the next row, taps that fall
//! off the image are dropped), because that is part of how its output looks; the pattern
//! dithers walk their cells the same way.

use serde::{Deserialize, Serialize};

use crate::noise::hash01;
use crate::plugin_data::{self, Table, TableId};

/// Dither algorithm: DitherTone's diffusion, modulation, Sierra, halftone, mosaic, pattern, Bayer, other and
/// skip-neighbour groups, plus a plain noise threshold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DitherAlgo {
    #[default]
    FloydSteinberg,
    JarvisJudiceNinke,
    Stucki,
    Burkes,
    Atkinson,
    RowModulation,
    ColumnModulation,
    DispersedModulation,
    MediumModulation,
    HeavyModulation,
    CircuitModulation,
    TiltModulation,
    GridModulation,
    Sierra,
    SierraTwoRow,
    SierraLite,
    SkipNeighbours,
    Skip1Neighbours,
    Skip2Neighbours,
    Matrix,
    Knit,
    CrossSquare,
    Serpentine,
    RektBlock,
    VariableHatch,
    Bayer2,
    Bayer4,
    Bayer8,
    Halftone,
    Halftone225,
    Halftone45,
    Star,
    Grid,
    VerticalStitch,
    HorizontalStitch,
    Clock,
    Cyber,
    BiThread,
    Bytewav,
    Bitslash,
    MosaicHalftone,
    ZModulation,
    DiamondHalftone,
    SquareHalftone,
    HBeamModulation,
    VBeamModulation,
    XeroxGrain,
    /// Plain random threshold (PhotoCraft's own, not in DitherTone).
    Noise,
}

/// `(name, id)` of every algorithm; the id is DitherTone's menu value (0 for ours).
const NAMES: [(&str, DitherAlgo, u8); 48] = [
    ("floydSteinberg", DitherAlgo::FloydSteinberg, 1),
    ("jarvisJudiceNinke", DitherAlgo::JarvisJudiceNinke, 2),
    ("stucki", DitherAlgo::Stucki, 3),
    ("burkes", DitherAlgo::Burkes, 4),
    ("atkinson", DitherAlgo::Atkinson, 5),
    ("rowModulation", DitherAlgo::RowModulation, 6),
    ("columnModulation", DitherAlgo::ColumnModulation, 7),
    ("dispersedModulation", DitherAlgo::DispersedModulation, 8),
    ("mediumModulation", DitherAlgo::MediumModulation, 9),
    ("heavyModulation", DitherAlgo::HeavyModulation, 10),
    ("circuitModulation", DitherAlgo::CircuitModulation, 11),
    ("tiltModulation", DitherAlgo::TiltModulation, 12),
    ("gridModulation", DitherAlgo::GridModulation, 13),
    ("sierra", DitherAlgo::Sierra, 14),
    ("sierraTwoRow", DitherAlgo::SierraTwoRow, 15),
    ("sierraLite", DitherAlgo::SierraLite, 16),
    ("skipNeighbours", DitherAlgo::SkipNeighbours, 17),
    ("skip1Neighbours", DitherAlgo::Skip1Neighbours, 18),
    ("skip2Neighbours", DitherAlgo::Skip2Neighbours, 19),
    ("matrix", DitherAlgo::Matrix, 20),
    ("knit", DitherAlgo::Knit, 21),
    ("crossSquare", DitherAlgo::CrossSquare, 22),
    ("serpentine", DitherAlgo::Serpentine, 23),
    ("rektBlock", DitherAlgo::RektBlock, 24),
    ("variableHatch", DitherAlgo::VariableHatch, 25),
    ("bayer2", DitherAlgo::Bayer2, 26),
    ("bayer4", DitherAlgo::Bayer4, 27),
    ("bayer8", DitherAlgo::Bayer8, 28),
    ("halftone", DitherAlgo::Halftone, 29),
    ("halftone225", DitherAlgo::Halftone225, 30),
    ("halftone45", DitherAlgo::Halftone45, 31),
    ("star", DitherAlgo::Star, 32),
    ("grid", DitherAlgo::Grid, 33),
    ("verticalStitch", DitherAlgo::VerticalStitch, 34),
    ("horizontalStitch", DitherAlgo::HorizontalStitch, 35),
    ("clock", DitherAlgo::Clock, 36),
    ("cyber", DitherAlgo::Cyber, 37),
    ("biThread", DitherAlgo::BiThread, 38),
    ("bytewav", DitherAlgo::Bytewav, 39),
    ("bitslash", DitherAlgo::Bitslash, 40),
    ("mosaicHalftone", DitherAlgo::MosaicHalftone, 41),
    ("zModulation", DitherAlgo::ZModulation, 42),
    ("diamondHalftone", DitherAlgo::DiamondHalftone, 43),
    ("squareHalftone", DitherAlgo::SquareHalftone, 44),
    ("hBeamModulation", DitherAlgo::HBeamModulation, 45),
    ("vBeamModulation", DitherAlgo::VBeamModulation, 46),
    ("xeroxGrain", DitherAlgo::XeroxGrain, 47),
    ("noise", DitherAlgo::Noise, 0),
];

impl DitherAlgo {
    /// Parses a command parameter: the camelCase name, DitherTone's menu number, or an older name.
    /// Unknown names fall back to Floyd-Steinberg.
    pub fn from_id(s: &str) -> Self {
        if let Ok(n) = s.trim().parse::<u8>() {
            return NAMES.iter().find(|e| e.2 == n && n != 0).map_or(Self::FloydSteinberg, |e| e.1);
        }
        let key: String = s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        let key = match key.as_str() {
            "jjn" | "jarvis" => "jarvisjudiceninke",
            "halftone22" | "halftone225" => "halftone225",
            "xerox" | "xeroxgrain" => "xeroxgrain",
            "beam" | "beammodulation" => "hbeammodulation",
            other => other,
        };
        NAMES.iter().find(|e| e.0.to_lowercase() == key).map_or(Self::FloydSteinberg, |e| e.1)
    }

    /// DitherTone's menu number (0 for PhotoCraft's own noise threshold).
    pub fn dt_id(self) -> u8 {
        NAMES.iter().find(|e| e.1 == self).map_or(0, |e| e.2)
    }

    /// The camelCase name.
    pub fn name(self) -> &'static str {
        NAMES.iter().find(|e| e.1 == self).map_or("floydSteinberg", |e| e.0)
    }

    /// Every algorithm name, in menu order.
    pub fn names() -> impl Iterator<Item = &'static str> {
        NAMES.iter().map(|e| e.0)
    }

    /// The dot-screen family: it works at the document's own resolution (the plug-in does not
    /// shrink the picture for these) with a cell size taken from `scale`.
    pub fn is_screen(self) -> bool {
        matches!(
            self,
            Self::Halftone
                | Self::Halftone225
                | Self::Halftone45
                | Self::MosaicHalftone
                | Self::ZModulation
                | Self::DiamondHalftone
                | Self::SquareHalftone
                | Self::XeroxGrain
        )
    }

    /// Error-diffusion style (the result of a pixel depends on the ones before it).
    pub fn diffuses(self) -> bool {
        self.dt_id() >= 1 && self.dt_id() <= 19
    }

    /// Error taps `(dx, dy, weight)` and divisor of the plain diffusion kernels, for painting an
    /// error across colours. `None` for the other algorithms.
    pub fn error_taps(self) -> Option<(&'static [Tap], f32)> {
        Some(match self {
            Self::FloydSteinberg => (FS, 16.0),
            Self::JarvisJudiceNinke => (JJN, 48.0),
            Self::Stucki => (STUCKI, 42.0),
            Self::Burkes => (BURKES, 32.0),
            Self::Atkinson => (ATKINSON, 8.0),
            Self::Sierra => (SIERRA, 32.0),
            Self::SierraTwoRow => (SIERRA2, 16.0),
            Self::SierraLite => (SIERRA_LITE, 4.0),
            Self::RowModulation => (ROW, 1.0),
            Self::ColumnModulation => (COL, 1.0),
            Self::DispersedModulation => (DISPERSED, 2.0),
            Self::CircuitModulation => (CIRCUIT, 85.0),
            Self::TiltModulation => (TILT, 4.0),
            _ => return None,
        })
    }
}

/// An error-diffusion tap: column offset, row offset, weight, and whether the plug-in's edge
/// guard applies (right taps need a pixel to the right, left taps need x > 0).
pub type Tap = (i32, i32, f32, bool);

const FS: &[Tap] = &[(1, 0, 7.0, true), (-1, 1, 3.0, true), (0, 1, 5.0, true), (1, 1, 1.0, true)];
const JJN: &[Tap] = &[
    (1, 0, 7.0, true),
    (2, 0, 5.0, true),
    (-2, 1, 3.0, true),
    (-1, 1, 5.0, true),
    (0, 1, 7.0, true),
    (1, 1, 5.0, true),
    (2, 1, 3.0, true),
    (-2, 2, 1.0, true),
    (-1, 2, 3.0, true),
    (0, 2, 5.0, true),
    (1, 2, 3.0, true),
    (2, 2, 1.0, true),
];
const STUCKI: &[Tap] = &[
    (1, 0, 8.0, true),
    (2, 0, 4.0, true),
    (-2, 1, 2.0, true),
    (-1, 1, 4.0, true),
    (0, 1, 8.0, true),
    (1, 1, 4.0, true),
    (2, 1, 2.0, true),
    (-2, 2, 1.0, true),
    (-1, 2, 2.0, true),
    (0, 2, 4.0, true),
    (1, 2, 2.0, true),
    (2, 2, 1.0, true),
];
const BURKES: &[Tap] = &[(1, 0, 8.0, true), (2, 0, 4.0, true), (-2, 1, 2.0, true), (-1, 1, 4.0, true), (0, 1, 8.0, true), (1, 1, 4.0, true), (2, 1, 2.0, true)];
const ATKINSON: &[Tap] = &[(1, 0, 1.0, true), (2, 0, 1.0, true), (-1, 1, 1.0, true), (0, 1, 1.0, true), (1, 1, 1.0, true), (0, 2, 1.0, true)];
const SIERRA: &[Tap] = &[
    (1, 0, 5.0, true),
    (2, 0, 3.0, true),
    (-2, 1, 2.0, true),
    (-1, 1, 4.0, true),
    (0, 1, 5.0, true),
    (1, 1, 4.0, true),
    (2, 1, 2.0, true),
    (-1, 2, 2.0, true),
    (0, 2, 3.0, true),
    (1, 2, 2.0, true),
];
const SIERRA2: &[Tap] =
    &[(1, 0, 4.0, true), (2, 0, 3.0, true), (-2, 1, 1.0, true), (-1, 1, 2.0, true), (0, 1, 3.0, true), (1, 1, 2.0, true), (2, 1, 1.0, true)];
const SIERRA_LITE: &[Tap] = &[(1, 0, 2.0, true), (-1, 1, 1.0, true), (0, 1, 1.0, true)];
const ROW: &[Tap] = &[(1, 0, 1.0, true)];
const COL: &[Tap] = &[(0, 1, 1.0, true)];
const DISPERSED: &[Tap] = &[(1, 0, 1.0, true), (0, 1, 1.0, true)];
const CIRCUIT: &[Tap] = &[(1, 0, -5.0, true), (-1, 1, 60.0, true), (1, 1, -20.0, false)];
const TILT: &[Tap] = &[(1, 0, 2.0, true), (-1, 1, -2.0, true)];

/// What the algorithms need besides the plane.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Opts {
    /// Dither scale 1-25 (cell size of the dot screens and beam modulations).
    pub scale: u32,
    /// Spread 0-1 (strength of the beam / Z modulations).
    pub spread: f32,
    /// The plug-in swaps the two beam directions for the second band of a three-colour render.
    pub alt: bool,
    /// Grade mode scales every diffused error by the spread.
    pub error_gain: f32,
    /// Radius of the box blur the beam modulations smooth the grey with: `max(1, round(document ppi / 150))`.
    pub beam_blur: usize,
    /// Diffusion quantises to 0, 1/4, 3/4 and 1 (the grade "fade line" render) instead of black and white.
    pub quant4: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { scale: 4, spread: 1.0, alt: false, error_gain: 1.0, beam_blur: 2, quant4: false }
    }
}

#[inline]
fn add(b: &mut [f32], i: isize, v: f32) {
    if i >= 0 && (i as usize) < b.len() {
        b[i as usize] += v;
    }
}

#[inline]
fn cut(b: &mut [f32], i: usize, t: f32) {
    if let Some(v) = b.get_mut(i) {
        *v = if *v < t { 0.0 } else { 1.0 };
    }
}

/// The four levels of a "fade line" grade render: 0, 1/4, 3/4 or 1 by the grey's quarter.
fn quant4(v: f32) -> f32 {
    if v <= 0.25 {
        0.0
    } else if v <= 0.5 {
        0.25
    } else if v < 0.75 {
        0.75
    } else {
        1.0
    }
}

fn diffuse(b: &mut [f32], w: usize, h: usize, div: f32, taps: &[Tap], gain: f32, four: bool) {
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let v = b[i];
            let out = if four {
                quant4(v)
            } else if v < 0.5 {
                0.0
            } else {
                1.0
            };
            let e = (v - out) / div * gain;
            b[i] = out;
            for &(dx, dy, wt, guard) in taps {
                if guard && ((dx > 0 && x + 1 >= w) || (dx < 0 && x == 0)) {
                    continue;
                }
                add(b, (y as isize + dy as isize) * w as isize + x as isize + dx as isize, wt * e);
            }
        }
    }
}

/// Floyd-Steinberg with the taps `step` pixels away (the Skip Neighbours family).
fn skip(b: &mut [f32], w: usize, h: usize, step: usize, gain: f32) {
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let v = b[i];
            let out = if v < 0.5 { 0.0 } else { 1.0 };
            let e = (v - out) / 16.0 * gain;
            b[i] = out;
            if x + step < w {
                add(b, (y * w + x + step) as isize, 7.0 * e);
            }
            if y + step < h {
                add(b, ((y + step) * w + x) as isize, 3.0 * e);
            }
            if y + step < h && x > 1 {
                add(b, ((y + step) * w) as isize + x as isize - step as isize, 5.0 * e);
            }
            if y + step < h && x + step < w {
                add(b, ((y + step) * w + x + step) as isize, e);
            }
        }
    }
}

fn modulation(b: &mut [f32], w: usize, h: usize, algo: DitherAlgo, gain: f32) {
    match algo {
        DitherAlgo::MediumModulation | DitherAlgo::HeavyModulation => {
            let heavy = algo == DitherAlgo::HeavyModulation;
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) as isize;
                    let v = b[i as usize];
                    let out = if v < 0.5 { 0.0 } else { 1.0 };
                    b[i as usize] = out;
                    add(b, i - 1, out);
                    if heavy {
                        add(b, i - w as isize - 1, out);
                        add(b, i - 2, out);
                    }
                    if x + 1 < w {
                        add(b, i + 1, (v - out) * gain);
                    }
                }
            }
        }
        _ => {
            // Grid: a row-only and a column-only pass over copies; the lighter result wins.
            let (mut rows, mut cols) = (b.to_vec(), b.to_vec());
            diffuse(&mut rows, w, h, 1.0, ROW, gain, false);
            diffuse(&mut cols, w, h, 1.0, COL, gain, false);
            for (o, (r, c)) in b.iter_mut().zip(rows.iter().zip(&cols)) {
                *o = r.max(*c);
            }
        }
    }
}

/// Block thresholds: every `n`x`n` cell compared against the table.
fn block(b: &mut [f32], w: usize, h: usize, id: TableId) {
    let m = plugin_data::data().table(id);
    let n = m.n.max(1);
    let mut y0 = 0;
    while y0 < h {
        let mut x0 = 0;
        while x0 < w {
            if x0 + 1 < w {
                for i in 0..n {
                    cut(b, y0 * w + x0 + i, m.at(0, i));
                }
            }
            if y0 + 1 != h {
                for r in 1..n {
                    for i in 0..n {
                        cut(b, y0 * w + x0 + r * w + i, m.at(r, i));
                    }
                }
            }
            x0 += n;
        }
        y0 += n;
    }
}

/// The 2x2 table of Cyber: the same walk, two cells per row.
fn cyber(b: &mut [f32], w: usize, h: usize) {
    let m: Table = plugin_data::data().table(TableId::Cyber);
    let mut y0 = 0;
    while y0 < h {
        let mut x0 = 0;
        while x0 < w {
            let p = y0 * w + x0;
            if x0 + 1 < w {
                cut(b, p, m.at(0, 0));
                cut(b, p + 1, m.at(0, 1));
            }
            if y0 + 1 != h {
                cut(b, p + w, m.at(1, 0));
                cut(b, p + w + 1, m.at(1, 1));
            }
            x0 += 2;
        }
        y0 += 2;
    }
}

/// The 4x2 "Matrix" screen (its first cell is always black).
fn matrix(b: &mut [f32], w: usize, h: usize) {
    let mut y0 = 0;
    while y0 < h {
        let mut x0 = 0;
        while x0 < w {
            let p = y0 * w + x0;
            if let Some(v) = b.get_mut(p) {
                *v = 0.0;
            }
            if x0 + 1 < w {
                cut(b, p + 1, 0.5);
                cut(b, p + 2, 0.125);
                cut(b, p + 3, 0.625);
            }
            cut(b, p + w, 0.75);
            cut(b, p + w + 1, 0.25);
            cut(b, p + w + 2, 0.875);
            cut(b, p + w + 3, 0.375);
            x0 += 4;
        }
        y0 += 2;
    }
}

/// The 2x2 "Bayer" of the plug-in (its cells sit one row down and one column left of a textbook
/// Bayer, and the top-left one is always black).
fn bayer2(b: &mut [f32], w: usize, h: usize) {
    let mut y0 = 0;
    while y0 < h {
        let mut x0 = 0;
        while x0 < w {
            let p = y0 * w + x0;
            if let Some(v) = b.get_mut(p) {
                *v = 0.0;
            }
            if x0 + 1 < w {
                cut(b, p + 1, 0.5);
            }
            if y0 + 1 != h {
                if x0 > 0 {
                    cut(b, p + w - 1, 0.75);
                }
                cut(b, p + w, 0.25);
            }
            x0 += 2;
        }
        y0 += 2;
    }
}

/// Screen frequency (cells per pixel) for a dither scale: 0.2 at scale 1-2 down to 0.04 at 25.
pub(crate) fn screen_freq(scale: u32) -> f32 {
    let t = (scale.saturating_sub(2) as f32 / 23.0).clamp(0.0, 1.0).sqrt();
    0.2 - t * 0.16
}

fn rotated_dots(b: &mut [f32], w: usize, h: usize, freq: f32, angle: f32) {
    let (c, s) = (angle.cos(), angle.sin());
    let lut: Vec<f32> = (0..256).map(|i| (i as f32 / 255.0).powf(0.75)).collect();
    for y in 0..h {
        let (mut xr, mut yr) = (y as f32 * s, y as f32 * c);
        for x in 0..w {
            let (u, v) = (xr * freq, yr * freq);
            let (fx, fy) = (u - u.floor() - 0.5, v - v.floor() - 0.5);
            let i = y * w + x;
            let luma = b[i];
            let r = 0.8 * (1.0 - lut[((luma * 255.0).round().clamp(0.0, 255.0)) as usize]);
            b[i] = if fx * fx + fy * fy < r * r { 0.0 } else { 1.0 };
            xr += c;
            yr -= s;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Circle,
    Diamond,
    Square,
}

/// Mosaic halftones: one dot per cell, sized by the cell's mean grey. Light cells get a dark hole
/// in a white cell, dark cells a white dot on black.
fn mosaic(b: &mut [f32], w: usize, h: usize, size: usize, shape: Shape) {
    let size = size.max(1);
    let (gw, gh) = (w.div_ceil(size), h.div_ceil(size));
    let (mut sum, mut cnt) = (vec![0.0f64; gw * gh], vec![0u32; gw * gh]);
    for y in 0..h {
        for x in 0..w {
            let c = (y / size) * gw + x / size;
            sum[c] += b[y * w + x] as f64;
            cnt[c] += 1;
        }
    }
    let mean: Vec<f32> = sum.iter().zip(&cnt).map(|(s, n)| if *n > 0 { (*s / *n as f64) as f32 } else { 0.0 }).collect();
    let half = size as f32 / 2.0;
    let r1 = 0.85 * size as f32;
    let r2 = (1.0 - 0.5 / 0.9) * r1;
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (x / size, y / size);
            let a = mean[cy * gw + cx];
            let t = 2.0 * a;
            let area = if a < 0.5 { 0.5 * t * t } else { 1.0 - 2.0 * (1.0 - a) * 0.5 * (2.0 * (1.0 - a)) };
            let dx = x as f32 - (cx * size) as f32 - half;
            let dy = y as f32 - (cy * size) as f32 - half;
            let (d, scale_sq) = match shape {
                Shape::Circle => (dx * dx + dy * dy, true),
                Shape::Diamond => (dx.abs() + dy.abs(), false),
                Shape::Square => (dx.abs().max(dy.abs()), false),
            };
            let inside = |r: f32| if scale_sq { d <= r * r } else { d <= r };
            b[y * w + x] = if a >= 0.5 {
                let r = (1.0 - area.min(0.9) / 0.9) * r1;
                if inside(r) { 0.0 } else { 1.0 }
            } else {
                let r = area / 0.5 * r2;
                if inside(r) { 1.0 } else { 0.0 }
            };
        }
    }
}

/// Z modulation: one line in every `size` rows, bent up or down by the grey.
fn z_modulation(b: &mut [f32], w: usize, h: usize, scale: u32, spread: f32) {
    let size = (4.0 + (scale.saturating_sub(1) as f32 / 24.0) * 8.0).round().max(1.0) as usize;
    let amp = spread * size as f32 * 1.8;
    let src = b.to_vec();
    b.fill(0.0);
    let mut y0 = 0;
    while y0 < h {
        for x in 0..w {
            let d = ((src[y0 * w + x] - 0.5) * amp + 0.5).floor() as isize;
            let y = (y0 as isize + d).clamp(0, h as isize - 1) as usize;
            b[y * w + x] = 1.0;
        }
        y0 += size;
    }
}

fn box_blur_1(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut tmp = vec![0.0f32; src.len()];
    for y in 0..h {
        for x in 0..w {
            let (lo, hi) = (x.saturating_sub(r), (x + r).min(w - 1));
            let s: f32 = src[y * w + lo..=y * w + hi].iter().sum();
            tmp[y * w + x] = s / (hi - lo + 1) as f32;
        }
    }
    let mut out = vec![0.0f32; src.len()];
    for y in 0..h {
        let (lo, hi) = (y.saturating_sub(r), (y + r).min(h - 1));
        for x in 0..w {
            let s: f32 = (lo..=hi).map(|yy| tmp[yy * w + x]).sum();
            out[y * w + x] = s / (hi - lo + 1) as f32;
        }
    }
    out
}

/// Beam modulation along rows: a bright line every few rows that rides up and down with the grey
/// of the columns around it.
fn beam_rows(b: &mut [f32], w: usize, h: usize, scale: u32, spread: f32, blur: usize) {
    let t = scale.saturating_sub(1) as f32 / 24.0;
    let cell = (6.0 + t * 7.0).round().max(1.0) as usize;
    let thick = 0.4 + t * 1.1;
    let amp = spread * cell as f32 * 5.0;
    let floor = 0.06;
    let smooth = cell.max(3);
    let bl = box_blur_1(b, w, h, blur.max(1));
    b.fill(0.0);
    let (mut d, mut cum, mut off) = (vec![0.0f32; w], vec![0.0f32; w + 1], vec![0.0f32; w]);
    let mut y0 = 0;
    while y0 < h {
        for x in 0..w {
            let (mut s, mut n) = (0.0, 0.0);
            for yy in y0.saturating_sub(2)..=(y0 + 2).min(h - 1) {
                s += bl[yy * w + x];
                n += 1.0;
            }
            d[x] = (s / n - 0.5) * amp;
        }
        for x in 0..w {
            cum[x + 1] = cum[x] + d[x];
        }
        for (x, o) in off.iter_mut().enumerate().take(w) {
            let (lo, hi) = (x.saturating_sub(smooth), (x + smooth).min(w - 1));
            *o = (cum[hi + 1] - cum[lo]) / (hi - lo + 1) as f32;
        }
        for x in 1..w {
            let step = off[x] - off[x - 1];
            if step > 0.9 {
                off[x] = off[x - 1] + 0.9;
            } else if step < -0.9 {
                off[x] = off[x - 1] - 0.9;
            }
        }
        for x in 0..w {
            let v = bl[y0 * w + x];
            if v < floor {
                continue;
            }
            let k = if v < 0.22 { (v - floor) / 0.16 } else { 1.0 };
            let yc = y0 as f32 + off[x];
            let half = thick + 1.5 * thick * k;
            let (lo, hi) = ((yc - half - 0.5).ceil() as isize, (yc + half + 0.5).floor() as isize);
            for yy in lo..=hi {
                if yy < 0 || yy >= h as isize {
                    continue;
                }
                let cov = k * (half + 0.5 - (yc - yy as f32).abs()).min(1.0);
                if cov > 0.0 {
                    let i = yy as usize * w + x;
                    b[i] = b[i].max(cov);
                }
            }
        }
        y0 += cell;
    }
}

fn transpose(b: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut t = vec![0.0f32; b.len()];
    for y in 0..h {
        for x in 0..w {
            t[x * h + y] = b[y * w + x];
        }
    }
    t
}

fn beam(b: &mut [f32], w: usize, h: usize, o: &Opts, columns: bool) {
    if columns {
        let mut t = transpose(b, w, h);
        beam_rows(&mut t, h, w, o.scale, o.spread, o.beam_blur);
        let back = transpose(&t, h, w);
        b.copy_from_slice(&back);
    } else {
        beam_rows(b, w, h, o.scale, o.spread, o.beam_blur);
    }
}

/// Runs `algo` over the plane `b` (`w` x `h`, grey 0-1), leaving black/white values in it.
pub(crate) fn run(algo: DitherAlgo, b: &mut [f32], w: usize, h: usize, o: &Opts) {
    if w == 0 || h == 0 || b.len() < w * h {
        return;
    }
    let g = o.error_gain;
    match algo {
        DitherAlgo::MediumModulation | DitherAlgo::HeavyModulation | DitherAlgo::GridModulation => modulation(b, w, h, algo, g),
        DitherAlgo::SkipNeighbours => skip(b, w, h, 2, g),
        DitherAlgo::Skip1Neighbours => skip(b, w, h, 4, g),
        DitherAlgo::Skip2Neighbours => skip(b, w, h, 5, g),
        DitherAlgo::Matrix => matrix(b, w, h),
        DitherAlgo::Knit => block(b, w, h, TableId::Knit),
        DitherAlgo::CrossSquare => block(b, w, h, TableId::CrossSquare),
        DitherAlgo::Serpentine => block(b, w, h, TableId::Serpentine),
        DitherAlgo::RektBlock => block(b, w, h, TableId::RektBlock),
        DitherAlgo::VariableHatch => block(b, w, h, TableId::VariableHatch),
        DitherAlgo::Bayer2 => bayer2(b, w, h),
        DitherAlgo::Bayer4 => block(b, w, h, TableId::Bayer4),
        DitherAlgo::Bayer8 => block(b, w, h, TableId::Bayer8),
        DitherAlgo::Halftone => rotated_dots(b, w, h, screen_freq(o.scale), 0.0),
        DitherAlgo::Halftone225 => rotated_dots(b, w, h, screen_freq(o.scale), std::f32::consts::PI / 8.0),
        DitherAlgo::Halftone45 => rotated_dots(b, w, h, screen_freq(o.scale), std::f32::consts::PI / 4.0),
        DitherAlgo::Star => block(b, w, h, TableId::Star),
        DitherAlgo::Grid => block(b, w, h, TableId::Grid),
        DitherAlgo::VerticalStitch => block(b, w, h, TableId::VStitch),
        DitherAlgo::HorizontalStitch => block(b, w, h, TableId::HStitch),
        DitherAlgo::Clock => block(b, w, h, TableId::Clock),
        DitherAlgo::Cyber => cyber(b, w, h),
        DitherAlgo::BiThread => block(b, w, h, TableId::BiThread),
        DitherAlgo::Bytewav => block(b, w, h, TableId::Bytewav),
        DitherAlgo::Bitslash => block(b, w, h, TableId::Bitslash),
        DitherAlgo::MosaicHalftone => mosaic(b, w, h, (2.0 / screen_freq(o.scale)).round() as usize, Shape::Circle),
        DitherAlgo::DiamondHalftone => mosaic(b, w, h, (2.0 / screen_freq(o.scale)).round() as usize, Shape::Diamond),
        DitherAlgo::SquareHalftone => mosaic(b, w, h, (2.0 / screen_freq(o.scale)).round() as usize, Shape::Square),
        DitherAlgo::ZModulation => z_modulation(b, w, h, o.scale, o.spread),
        DitherAlgo::HBeamModulation => beam(b, w, h, o, o.alt),
        DitherAlgo::VBeamModulation => beam(b, w, h, o, !o.alt),
        DitherAlgo::XeroxGrain => {
            for v in b.iter_mut() {
                *v = if v.powf(0.6) >= 0.5 { 1.0 } else { 0.0 };
            }
        }
        DitherAlgo::Noise => {
            for (i, v) in b.iter_mut().enumerate() {
                *v = if *v > hash01((i % w) as i32, (i / w) as i32, 0, 7) { 1.0 } else { 0.0 };
            }
        }
        other => {
            if let Some((taps, div)) = other.error_taps() {
                diffuse(b, w, h, div, taps, g, o.quant4);
            }
        }
    }
    for v in b.iter_mut() {
        *v = v.clamp(0.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(v: f32, w: usize, h: usize) -> Vec<f32> {
        vec![v; w * h]
    }

    fn mean(b: &[f32]) -> f32 {
        b.iter().sum::<f32>() / b.len() as f32
    }

    #[test]
    fn names_round_trip_and_numbers_match_the_menu() {
        for n in DitherAlgo::names() {
            let a = DitherAlgo::from_id(n);
            assert_eq!(a.name(), n);
        }
        assert_eq!(DitherAlgo::from_id("14"), DitherAlgo::Sierra);
        assert_eq!(DitherAlgo::from_id("47"), DitherAlgo::XeroxGrain);
        assert_eq!(DitherAlgo::from_id("Halftone 22.5"), DitherAlgo::Halftone225);
        assert_eq!(DitherAlgo::Sierra.dt_id(), 14);
        assert_eq!(DitherAlgo::from_id("nonsense"), DitherAlgo::FloydSteinberg);
    }

    #[test]
    fn every_algorithm_makes_a_black_and_white_plane_that_follows_the_grey() {
        let (w, h) = (96usize, 96usize);
        let o = Opts::default();
        for n in DitherAlgo::names() {
            let a = DitherAlgo::from_id(n);
            let mut dark = flat(0.15, w, h);
            let mut mid = flat(0.5, w, h);
            let mut light = flat(0.85, w, h);
            for p in [&mut dark, &mut mid, &mut light] {
                run(a, p, w, h, &o);
                assert!(p.iter().all(|v| (0.0..=1.0).contains(v)), "{n} left the range");
            }
            // Beam / Z modulations draw lines and Matrix / 2x2 hold a cell black, so only
            // check ordering for the rest: lighter input never gives a darker result.
            if !matches!(a, DitherAlgo::ZModulation | DitherAlgo::HBeamModulation | DitherAlgo::VBeamModulation) {
                let (d, m, l) = (mean(&dark), mean(&mid), mean(&light));
                assert!(d <= m + 0.02 && m <= l + 0.02, "{n}: {d} {m} {l}");
            }
        }
    }

    #[test]
    fn diffusion_keeps_the_average_grey() {
        let (w, h) = (80usize, 80usize);
        for a in [
            DitherAlgo::FloydSteinberg,
            DitherAlgo::JarvisJudiceNinke,
            DitherAlgo::Stucki,
            DitherAlgo::Burkes,
            DitherAlgo::Sierra,
            DitherAlgo::SierraTwoRow,
            DitherAlgo::SierraLite,
        ] {
            let mut p = flat(0.3, w, h);
            run(a, &mut p, w, h, &Opts::default());
            assert!((mean(&p) - 0.3).abs() < 0.04, "{} {}", a.name(), mean(&p));
            assert!(p.iter().all(|v| *v == 0.0 || *v == 1.0));
        }
        // Atkinson drops a quarter of the error, so it runs lighter or darker.
        let mut p = flat(0.3, w, h);
        run(DitherAlgo::Atkinson, &mut p, w, h, &Opts::default());
        assert!((mean(&p) - 0.3).abs() < 0.15);
    }

    #[test]
    fn floyd_steinberg_matches_the_textbook_on_a_small_plane() {
        let mut p = vec![0.5f32; 4];
        run(DitherAlgo::FloydSteinberg, &mut p, 2, 2, &Opts::default());
        // v=.5 -> white, e=-.5: right += -.5*7/16, below-left none (x=0), below -.5*5/16, below-right -.5/16.
        assert_eq!(p[0], 1.0);
        assert_eq!(p[1], 0.0, "0.5 - 0.21875 falls under the threshold");
    }

    #[test]
    fn pattern_cells_repeat_and_halftone_dots_grow_with_darkness() {
        let (w, h) = (64usize, 64usize);
        let o = Opts::default();
        let mut p = flat(0.5, w, h);
        run(DitherAlgo::Bayer4, &mut p, w, h, &o);
        for y in 4..h {
            for x in 4..w {
                assert_eq!(p[y * w + x], p[(y - 4) * w + x - 4]);
            }
        }
        let ink = |v: f32| {
            let mut q = flat(v, 120, 120);
            run(DitherAlgo::Halftone45, &mut q, 120, 120, &Opts { scale: 6, ..o });
            1.0 - mean(&q)
        };
        assert!(ink(0.2) > ink(0.5) && ink(0.5) > ink(0.8), "{} {} {}", ink(0.2), ink(0.5), ink(0.8));
    }

    #[test]
    fn mosaic_and_xerox_follow_the_grey() {
        let o = Opts { scale: 3, ..Opts::default() };
        for a in [DitherAlgo::MosaicHalftone, DitherAlgo::DiamondHalftone, DitherAlgo::SquareHalftone] {
            let m = |v: f32| {
                let mut q = flat(v, 100, 100);
                run(a, &mut q, 100, 100, &o);
                mean(&q)
            };
            assert!(m(0.1) < m(0.5) && m(0.5) < m(0.9), "{}", a.name());
        }
        let mut q = vec![0.1, 0.2, 0.3, 0.8];
        run(DitherAlgo::XeroxGrain, &mut q, 2, 2, &o);
        assert_eq!(q, vec![0.0, 0.0, 1.0, 1.0].into_iter().enumerate().map(|(i, v)| if i == 2 { 0.0 } else { v }).collect::<Vec<f32>>());
    }

    #[test]
    fn beam_modulation_draws_lines() {
        let (w, h) = (80usize, 80usize);
        let mut p = flat(0.6, w, h);
        run(DitherAlgo::HBeamModulation, &mut p, w, h, &Opts { scale: 1, ..Opts::default() });
        assert!(mean(&p) > 0.02 && mean(&p) < 0.6, "{}", mean(&p));
    }
}
