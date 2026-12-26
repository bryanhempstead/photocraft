//! The filled area: its outline, and how far any point is from the edge.

use photocraft_doc::pattern_fill::CornerKind;
use photocraft_doc::{Path, PathOp, Subpath};
use photocraft_geom::Rect;

use super::{P, bounds, dist, signed_area, soften};
use crate::flatten::flatten_subpath;
use crate::trace::contours;

/// An area with sampled distances to its edge.
pub struct Area {
    /// Closed subpaths, outer ones clockwise on screen and holes the other way, so they fill
    /// together with the non-zero rule.
    pub outline: Vec<Subpath>,
    loops: Vec<Vec<P>>,
    /// `(x0, y0, x1, y1)`.
    pub bounds: (f64, f64, f64, f64),
    /// Square pixels, holes left out.
    pub size: f64,
    /// Distance from the edge to the point farthest inside.
    pub inradius: f64,
    grid: Vec<f64>,
    cols: usize,
    rows: usize,
    cell: f64,
}

pub fn segment_distance(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    dist(p, (a.0 + dx * t, a.1 + dy * t))
}

fn within(l: &[P], p: P) -> bool {
    l.iter().zip(l.iter().cycle().skip(1)).filter(|(a, b)| (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0).count() % 2 == 1
}

/// Leaves out points closer than `tol` to the line between their neighbours (Douglas-Peucker).
fn thin(pts: &[P], tol: f64) -> Vec<P> {
    if pts.len() < 8 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    let far = (0..pts.len()).max_by(|a, b| dist(pts[0], pts[*a]).total_cmp(&dist(pts[0], pts[*b]))).unwrap_or(0);
    let mut stack = vec![(0, far), (far, pts.len())];
    (keep[0], keep[far]) = (true, true);
    while let Some((a, b)) = stack.pop() {
        let end = pts[b % pts.len()];
        if let Some((i, d)) = (a + 1..b).map(|i| (i, segment_distance(pts[i], pts[a], end))).max_by(|x, y| x.1.total_cmp(&y.1))
            && d > tol
        {
            keep[i] = true;
            stack.extend([(a, i), (i, b)]);
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

fn reversed(s: &Subpath) -> Subpath {
    let mut s = s.clone();
    s.knots.reverse();
    for k in &mut s.knots {
        std::mem::swap(&mut k.in_ctrl, &mut k.out_ctrl);
    }
    s
}

impl Area {
    /// `None` for a path without area.
    pub fn new(path: &Path) -> Option<Area> {
        let all = path.subpaths.iter().filter(|s| s.knots.len() >= 2).flat_map(|s| s.knots.iter()).map(|k| (k.anchor.x, k.anchor.y));
        let (x0, y0, x1, y1) = bounds(all)?;
        let diag = (x1 - x0).hypot(y1 - y0);
        if !diag.is_finite() || diag <= 1e-9 {
            return None;
        }
        let tol = (diag / 6000.0).min(1.0);
        let (mut outline, mut loops) = (Vec::new(), Vec::new());
        for s in path.subpaths.iter().filter(|s| s.knots.len() >= 2) {
            let s = Subpath { closed: true, op: PathOp::Combine, ..s.clone() };
            let l = thin(&flatten_subpath(&s, tol).pts, tol);
            if l.len() >= 3 && signed_area(&l).abs() > 1e-9 {
                outline.push(s);
                loops.push(l);
            }
        }
        // Outer loops turn one way, holes the other.
        for i in 0..loops.len() {
            let depth = (0..loops.len()).filter(|&j| j != i && within(&loops[j], loops[i][0])).count();
            if (signed_area(&loops[i]) > 0.0) != (depth % 2 == 0) {
                loops[i].reverse();
                outline[i] = reversed(&outline[i]);
            }
        }
        let size: f64 = loops.iter().map(|l| signed_area(l)).sum();
        let bounds = bounds(loops.iter().flatten().copied())?;
        if size <= 1e-9 {
            return None;
        }
        let edges: usize = loops.iter().map(Vec::len).sum();
        let side = if edges > 400 { 96.0 } else { 200.0 };
        let cell = (bounds.2 - bounds.0).max(bounds.3 - bounds.1) / side;
        let (cols, rows) = (((bounds.2 - bounds.0) / cell).ceil() as usize + 1, ((bounds.3 - bounds.1) / cell).ceil() as usize + 1);
        let mut a = Area { outline, loops, bounds, size, inradius: 0.0, grid: Vec::new(), cols, rows, cell };
        let node = |i: usize| a.distance((bounds.0 + (i % cols) as f64 * cell, bounds.1 + (i / cols) as f64 * cell));
        #[cfg(not(target_arch = "wasm32"))]
        let grid = {
            use rayon::prelude::*;
            (0..cols * rows).into_par_iter().map(node).collect()
        };
        #[cfg(target_arch = "wasm32")]
        let grid = (0..cols * rows).map(node).collect();
        a.grid = grid;
        a.inradius = a.grid.iter().copied().fold(0.0, f64::max);
        Some(a)
    }

    /// To the nearest edge; negative outside.
    pub fn distance(&self, p: P) -> f64 {
        let d = self.loops.iter().flat_map(|l| l.iter().zip(l.iter().cycle().skip(1))).map(|(a, b)| segment_distance(p, *a, *b)).fold(f64::INFINITY, f64::min);
        if self.loops.iter().filter(|l| within(l, p)).count() % 2 == 1 { d } else { -d }
    }

    /// `distance(p) >= need`, mostly answered by the nearest sample.
    pub fn at_least(&self, p: P, need: f64) -> bool {
        let (gx, gy) = (((p.0 - self.bounds.0) / self.cell).round(), ((p.1 - self.bounds.1) / self.cell).round());
        let (cx, cy) = ((gx.max(0.0) as usize).min(self.cols - 1), (gy.max(0.0) as usize).min(self.rows - 1));
        let away = dist(p, (self.bounds.0 + cx as f64 * self.cell, self.bounds.1 + cy as f64 * self.cell));
        match self.grid.get(cy * self.cols + cx) {
            Some(d) if d - away >= need => true,
            Some(d) if d + away < need => false,
            _ => self.distance(p) >= need,
        }
    }

    /// The middle of the area's box.
    pub fn middle(&self) -> P {
        ((self.bounds.0 + self.bounds.2) / 2.0, (self.bounds.1 + self.bounds.3) / 2.0)
    }

    /// The closed lines `d` inside the edge.
    pub fn lines_at(&self, d: f64) -> Vec<Vec<P>> {
        if let [l] = &self.loops[..]
            && convex(l)
        {
            return Some(inset_convex(l, d)).filter(|l| l.len() >= 3).into_iter().collect();
        }
        let v: Vec<f32> = self.grid.iter().map(|g| ((g - d) / self.cell + 0.5) as f32).collect();
        let r = Rect::new(0, 0, self.cols as i32, self.rows as i32);
        contours(&v, r, -1.0)
            .into_iter()
            .map(|l| l.into_iter().map(|p| (self.bounds.0 + (p.0 - 0.5) * self.cell, self.bounds.1 + (p.1 - 0.5) * self.cell)).collect::<Vec<_>>())
            .filter(|l| l.len() >= 3)
            .collect()
    }

    /// The area less a band `d` wide along its edge, oriented like [`Area::outline`].
    pub fn inset(&self, d: f64) -> Vec<Subpath> {
        let lines = self.lines_at(d);
        (0..lines.len())
            .map(|i| {
                let depth = (0..lines.len()).filter(|&j| j != i && within(&lines[j], lines[i][0])).count();
                let mut l = thin(&lines[i], self.cell * 0.05);
                if (signed_area(&l) > 0.0) != (depth % 2 == 0) {
                    l.reverse();
                }
                soften(&l, CornerKind::Sharp, 0.0)
            })
            .collect()
    }
}

pub fn convex(l: &[P]) -> bool {
    let n = l.len();
    let turns = (0..n).map(|i| {
        let (a, b, c) = (l[i], l[(i + 1) % n], l[(i + 2) % n]);
        (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)
    });
    let slack = 1e-9 * signed_area(l).abs();
    turns.clone().all(|t| t >= -slack) || turns.clone().all(|t| t <= slack)
}

/// Keeps the part of a convex polygon where `n · p >= k`.
pub fn clip(poly: &[P], n: P, k: f64) -> Vec<P> {
    let side = |p: &P| p.0 * n.0 + p.1 * n.1 - k;
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (a, b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        let (sa, sb) = (side(a), side(b));
        if sa >= 0.0 {
            out.push(*a);
        }
        if (sa > 0.0 && sb < 0.0) || (sa < 0.0 && sb > 0.0) {
            let t = sa / (sa - sb);
            out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    out
}

/// A convex polygon with every side moved `d` inward; empty when nothing is left.
pub fn inset_convex(l: &[P], d: f64) -> Vec<P> {
    let turn = signed_area(l).signum();
    let mut out = l.to_vec();
    for (a, b) in l.iter().zip(l.iter().cycle().skip(1)) {
        let len = dist(*a, *b);
        if len < 1e-9 {
            continue;
        }
        let n = (-(b.1 - a.1) / len * turn, (b.0 - a.0) / len * turn);
        out = clip(&out, n, a.0 * n.0 + a.1 * n.1 + d);
        if out.len() < 3 {
            return Vec::new();
        }
    }
    out.dedup_by(|a, b| dist(*a, *b) < 1e-7);
    if out.len() >= 3 { out } else { Vec::new() }
}
