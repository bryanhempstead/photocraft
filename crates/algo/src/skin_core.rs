//! The detail-band core of the Portraiture-style skin smoother.
//!
//! The picture is split into a pyramid of 2x averaged copies. Each level's detail (the level minus the
//! next coarser level, enlarged) is smoothed in an edge-aware way and the levels are added back from the
//! coarsest up, so a band of detail sizes (fine, medium, large) can be calmed without touching the rest.
//! The smoothing of one level's detail follows the plug-in's recovered structure: a five-tap average along
//! the local edge direction plus a small isotropic average, where a neighbour only counts as far as its
//! difference stays under a tolerance (and is pulled toward the centre value in proportion to how close it
//! is to that tolerance). The per-level tolerances and the mapping of the three band sliders onto levels
//! are approximations (see `strength_at` and `tolerance_at`).

use crate::image::Image;
use crate::photo_util::par_rows;

/// Most channels the core smooths (any more are copied through).
pub(crate) const MAXC: usize = 5;

/// One pyramid level: `n` interleaved channels, `w` x `h` pixels.
pub(crate) struct Level {
    w: usize,
    h: usize,
    n: usize,
    data: Vec<f32>,
}

impl Level {
    /// Pixel `(x, y)` with the position clamped into the level.
    #[inline]
    fn at(&self, x: i64, y: i64) -> &[f32] {
        let (cx, cy) = (x.clamp(0, self.w as i64 - 1) as usize, y.clamp(0, self.h as i64 - 1) as usize);
        let i = (cy * self.w + cx) * self.n;
        &self.data[i..i + self.n]
    }

    /// Bilinear read at a position given in this level's pixel units (a pixel's centre is its integer index).
    fn bilerp(&self, fx: f32, fy: f32, out: &mut [f32; MAXC]) {
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let (a, b, c, d) = (self.at(x0, y0), self.at(x0 + 1, y0), self.at(x0, y0 + 1), self.at(x0 + 1, y0 + 1));
        for k in 0..self.n.min(MAXC) {
            let top = a[k] + (b[k] - a[k]) * tx;
            let bot = c[k] + (d[k] - c[k]) * tx;
            out[k] = top + (bot - top) * ty;
        }
    }

    fn halve(&self) -> Level {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let mut data = vec![0.0f32; w * h * self.n];
        par_rows(&mut data, w, self.n, |y, row| {
            for x in 0..w {
                let (sx, sy) = (2 * x as i64, 2 * y as i64);
                let (a, b, c, d) = (self.at(sx, sy), self.at(sx + 1, sy), self.at(sx, sy + 1), self.at(sx + 1, sy + 1));
                for k in 0..self.n {
                    row[x * self.n + k] = (a[k] + b[k] + c[k] + d[k]) * 0.25;
                }
            }
        });
        Level { w, h, n: self.n, data }
    }
}

/// The smoothed picture and the pyramid it came from.
pub(crate) struct Core {
    levels: Vec<Level>,
    smooth: Level,
}

/// Linear interpolation of the three band values over the level position `x` (in octaves relative to the
/// fine band): fine at 0, medium at log2(3), large at 3; flat beyond both ends.
fn strength_at(bands: [f32; 3], x: f32) -> f32 {
    const MID: f32 = 1.585;
    if x <= 0.0 {
        bands[0]
    } else if x < MID {
        bands[0] + (bands[1] - bands[0]) * (x / MID)
    } else if x < 3.0 {
        bands[1] + (bands[2] - bands[1]) * ((x - MID) / (3.0 - MID))
    } else {
        bands[2]
    }
}

/// Tolerance of the smoothing on one level, from the threshold slider (0-40, scaled by 1.6 to a 0-255 scale):
/// coarser levels carry smaller detail, so they get a smaller tolerance.
fn tolerance_at(threshold: f32, level: usize) -> f32 {
    threshold.clamp(0.0, 40.0) * 1.6 / 255.0 * 0.8f32.powi(level as i32)
}

impl Core {
    /// Runs the core over `src` (its first `cc` channels). `bands` are the fine / medium / large removal
    /// shares (-1..1, negative brings detail back), `threshold` the slider (0-40), `strength` the overall
    /// smoothing (0-1) and `k` the size in pixels of the finest detail band.
    pub(crate) fn run(src: &Image, cc: usize, bands: [f32; 3], threshold: f32, strength: f32, k: f32) -> Core {
        let n = cc.clamp(1, MAXC);
        let (w, h) = (src.rect.width() as usize, src.rect.height() as usize);
        let mut data = vec![0.0f32; w * h * n];
        par_rows(&mut data, w, n, |y, row| {
            let from = &src.data[y * w * src.ch..];
            row.chunks_exact_mut(n).zip(from.chunks_exact(src.ch)).for_each(|(d, s)| d.copy_from_slice(&s[..n]));
        });
        let mut levels = vec![Level { w, h, n, data }];
        while let Some(last) = levels.last() {
            if last.w.min(last.h) < 8 || levels.len() >= 12 {
                break;
            }
            let next = last.halve();
            levels.push(next);
        }
        let octave0 = k.max(0.25).log2();
        let top = levels.len() - 1;
        // Coarsest level stays as it is; every finer level adds its (smoothed) detail to the enlarged result.
        let mut result = Level { w: levels[top].w, h: levels[top].h, n, data: levels[top].data.clone() };
        for l in (0..top).rev() {
            let (g, gc) = (&levels[l], &levels[l + 1]);
            let s = strength_at(bands, l as f32 - octave0) * strength;
            let tol = tolerance_at(threshold, l);
            result = build_level(g, gc, &result, s, tol);
        }
        Core { levels, smooth: result }
    }

    /// The smoothed colour at pixel `(x, y)` (relative to the source image's top-left).
    pub(crate) fn smoothed(&self, x: usize, y: usize) -> &[f32] {
        self.smooth.at(x as i64, y as i64)
    }

    /// The picture averaged down `level` times and read back at pixel `(x, y)`: a soft copy for the
    /// mask and the sharpness / softness controls.
    pub(crate) fn blurred(&self, level: usize, x: usize, y: usize, out: &mut [f32; MAXC]) {
        let l = level.min(self.levels.len() - 1);
        let scale = (1usize << l) as f32;
        self.levels[l].bilerp((x as f32 + 0.5) / scale - 0.5, (y as f32 + 0.5) / scale - 0.5, out);
    }
}

/// Edge direction at pixel `(x, y)` of level `g`, as the step `(dx, dy)` along the edge (perpendicular to
/// the brightness gradient), one of four directions.
fn edge_step(g: &Level, x: i64, y: i64) -> (i64, i64) {
    let luma = |px: i64, py: i64| g.at(px, py).iter().sum::<f32>();
    let gx = luma(x + 1, y) - luma(x - 1, y);
    let gy = luma(x, y + 1) - luma(x, y - 1);
    let (ax, ay) = (gx.abs(), gy.abs());
    if ax.max(ay) < 1e-4 || ay > 2.414 * ax {
        (1, 0)
    } else if ax > 2.414 * ay {
        (0, 1)
    } else if gx * gy > 0.0 {
        (1, -1)
    } else {
        (1, 1)
    }
}

/// Adds the neighbour `nb` into `acc`, pulled toward the centre `c` the closer its largest channel
/// difference is to the tolerance (beyond it, the neighbour counts as the centre itself).
#[inline]
fn tap(acc: &mut [f32; MAXC], c: &[f32], nb: &[f32], tol: f32) {
    let diff = c.iter().zip(nb).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    let keep = if diff < tol { 1.0 - diff / tol } else { 0.0 };
    for k in 0..c.len().min(MAXC) {
        acc[k] += c[k] + (nb[k] - c[k]) * keep;
    }
}

/// The smoothed value of pixel `(xi, yi)` of `detail`: the five-tap average along the edge direction (taken from
/// the level `g` the detail belongs to) and the 3 x 3 average, each under the tolerance `tol`, averaged together
/// and blended in by `s` (0-1).
fn filter_px(g: &Level, detail: &Level, xi: i64, yi: i64, tol: f32, s: f32, out: &mut [f32; MAXC]) {
    let n = detail.n;
    let c = detail.at(xi, yi);
    let (dx, dy) = edge_step(g, xi, yi);
    let mut along = [0.0f32; MAXC];
    along[..n].copy_from_slice(&c[..n]);
    for t in [-2i64, -1, 1, 2] {
        tap(&mut along, c, detail.at(xi + t * dx, yi + t * dy), tol);
    }
    let mut around = [0.0f32; MAXC];
    around[..n].copy_from_slice(&c[..n]);
    for (ox, oy) in [(-1i64, -1i64), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
        tap(&mut around, c, detail.at(xi + ox, yi + oy), tol);
    }
    for k in 0..n {
        let sm = 0.5 * (along[k] / 5.0 + around[k] / 9.0);
        out[k] = c[k] + (sm - c[k]) * s;
    }
}

/// One level of the reconstruction: the enlarged result so far plus this level's detail, smoothed (two passes).
fn build_level(g: &Level, gc: &Level, coarse: &Level, s: f32, tol: f32) -> Level {
    let n = g.n;
    let mut out = Level { w: g.w, h: g.h, n, data: vec![0.0f32; g.w * g.h * n] };
    let smoothing = s > 0.0 && tol > 1e-6;
    let s1 = s.min(1.0);
    // Detail = this level minus the enlarged next coarser level; one smoothing pass over it.
    let mut first = Level { w: g.w, h: g.h, n, data: vec![0.0f32; if smoothing { g.w * g.h * n } else { 0 }] };
    if smoothing {
        let mut detail = Level { w: g.w, h: g.h, n, data: vec![0.0f32; g.w * g.h * n] };
        par_rows(&mut detail.data, g.w, n, |y, row| {
            let mut up = [0.0f32; MAXC];
            for x in 0..g.w {
                gc.bilerp((x as f32 + 0.5) / 2.0 - 0.5, (y as f32 + 0.5) / 2.0 - 0.5, &mut up);
                let px = g.at(x as i64, y as i64);
                for k in 0..n {
                    row[x * n + k] = px[k] - up[k];
                }
            }
        });
        par_rows(&mut first.data, g.w, n, |y, row| {
            let mut sm = [0.0f32; MAXC];
            for x in 0..g.w {
                filter_px(g, &detail, x as i64, y as i64, tol, s1, &mut sm);
                row[x * n..x * n + n].copy_from_slice(&sm[..n]);
            }
        });
    }
    let boost = if s < 0.0 { 1.0 - 0.5 * s.max(-1.0) } else { 1.0 };
    par_rows(&mut out.data, g.w, n, |y, row| {
        let (mut up_c, mut up_r, mut sm) = ([0.0f32; MAXC], [0.0f32; MAXC], [0.0f32; MAXC]);
        for x in 0..g.w {
            let (fx, fy) = ((x as f32 + 0.5) / 2.0 - 0.5, (y as f32 + 0.5) / 2.0 - 0.5);
            coarse.bilerp(fx, fy, &mut up_r);
            let o = &mut row[x * n..x * n + n];
            if smoothing {
                // Second pass over the first pass's output.
                filter_px(g, &first, x as i64, y as i64, tol, s1, &mut sm);
                for k in 0..n {
                    o[k] = up_r[k] + sm[k];
                }
            } else {
                // No smoothing: detail passes through (scaled up when the band is negative).
                gc.bilerp(fx, fy, &mut up_c);
                let px = g.at(x as i64, y as i64);
                for k in 0..n {
                    o[k] = up_r[k] + (px[k] - up_c[k]) * boost;
                }
            }
        }
    });
    out
}
