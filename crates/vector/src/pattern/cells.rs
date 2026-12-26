//! Layouts that make their own cells: tilings, and Voronoi cells around random points.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use photocraft_doc::Subpath;
use photocraft_doc::pattern_fill::{PatternFill, PatternLayout, Tiling};

use super::area::{Area, clip, convex, inset_convex};
use super::layouts::{Frame, scatter};
use super::{MAX_SHAPES, P, Rng, bounds, circle, dist, signed_area, soften};

pub enum Body {
    /// A closed polygon.
    Tile(Vec<P>),
    /// A trace with a ring at each end.
    Trace(Vec<P>),
}

pub struct Cell {
    pub centre: P,
    body: Body,
}

impl Cell {
    fn tile(pts: Vec<P>) -> Cell {
        let n = pts.len().max(1) as f64;
        let sum = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
        Cell { centre: (sum.0 / n, sum.1 / n), body: Body::Tile(pts) }
    }

    /// The cell with walls: `size` is what the wall leaves of the pitch.
    pub fn drawn(&self, s: &PatternFill, size: f64) -> Vec<Subpath> {
        let pitch = (s.spacing[0] * s.spacing[1]).sqrt();
        match &self.body {
            Body::Tile(pts) => {
                let d = (pitch - size) / 2.0;
                let mut l = if convex(pts) { inset_convex(pts, d) } else { inset_any(pts, d) };
                if l.len() < 3 || signed_area(&l).abs() < 1e-4 * pitch * pitch {
                    return Vec::new();
                }
                if signed_area(&l) < 0.0 {
                    l.reverse();
                }
                vec![soften(&l, s.corners, s.corner)]
            }
            Body::Trace(line) => {
                let (w, ring) = (size * 0.3, size * 0.3);
                let (Some(&a), Some(&b)) = (line.first(), line.last()) else { return Vec::new() };
                let mut out = ribbon(line, w, ring * 0.8);
                for p in [a, b] {
                    out.push(circle(p, ring));
                    let mut hole = circle(p, ring * 0.45);
                    hole.knots.reverse();
                    for k in &mut hole.knots {
                        std::mem::swap(&mut k.in_ctrl, &mut k.out_ctrl);
                    }
                    out.push(hole);
                }
                out
            }
        }
    }
}

/// A polygon with every side moved `d` inward (outward when negative). Empty when a side closes up.
fn inset_any(l: &[P], d: f64) -> Vec<P> {
    let n = l.len();
    let turn = signed_area(l).signum();
    let normal = |a: P, b: P| {
        let len = dist(a, b).max(1e-12);
        (-(b.1 - a.1) / len * turn, (b.0 - a.0) / len * turn)
    };
    let out: Vec<P> = (0..n)
        .map(|i| {
            let (a, v, b) = (l[(i + n - 1) % n], l[i], l[(i + 1) % n]);
            let (p, q) = (normal(a, v), normal(v, b));
            let k = d / (1.0 + p.0 * q.0 + p.1 * q.1).max(0.1);
            (v.0 + (p.0 + q.0) * k, v.1 + (p.1 + q.1) * k)
        })
        .collect();
    let flipped = (0..n).any(|i| {
        let (a, b, p, q) = (l[i], l[(i + 1) % n], out[i], out[(i + 1) % n]);
        (b.0 - a.0) * (q.0 - p.0) + (b.1 - a.1) * (q.1 - p.1) <= 0.0
    });
    if flipped { Vec::new() } else { out }
}

/// An open line drawn `w` wide, `back` short of both ends.
fn ribbon(line: &[P], w: f64, back: f64) -> Vec<Subpath> {
    let mut l = line.to_vec();
    let n = l.len();
    if n < 2 {
        return Vec::new();
    }
    for (end, next) in [(0, 1), (n - 1, n - 2)] {
        let len = dist(l[end], l[next]);
        let t = (back / len.max(1e-9)).min(0.95);
        l[end] = (l[end].0 + (l[next].0 - l[end].0) * t, l[end].1 + (l[next].1 - l[end].1) * t);
    }
    let side = |i: usize, j: usize| {
        let len = dist(l[i], l[j]).max(1e-12);
        (-(l[j].1 - l[i].1) / len, (l[j].0 - l[i].0) / len)
    };
    let edge = |k: f64| {
        let l = &l;
        (0..n).map(move |i| {
            let (p, q) = (side(i.saturating_sub(1), i.max(1)), side(i.min(n - 2), (i + 1).min(n - 1)));
            let m = k / (1.0 + p.0 * q.0 + p.1 * q.1).max(0.2);
            (l[i].0 + (p.0 + q.0) * m, l[i].1 + (p.1 + q.1) * m)
        })
    };
    let mut pts: Vec<P> = edge(w / 2.0).collect();
    pts.extend(edge(-w / 2.0).collect::<Vec<_>>().into_iter().rev());
    if signed_area(&pts) < 0.0 {
        pts.reverse();
    }
    vec![soften(&pts, Default::default(), 0.0)]
}

pub fn cells(s: &PatternFill, area: &Area) -> Vec<Cell> {
    let f = Frame::new(s, area, 0.0);
    let mut cells = if s.layout == PatternLayout::Voronoi { voronoi(&f, s) } else { tiles(&f, s) };
    // Only what touches the area is worth working on.
    let far = s.spacing[0].max(s.spacing[1]);
    cells.retain_mut(|c| {
        let pts = match &mut c.body {
            Body::Tile(p) | Body::Trace(p) => p,
        };
        for p in pts.iter_mut() {
            *p = f.out(*p);
        }
        c.centre = f.out(c.centre);
        let size = pts.iter().map(|p| dist(*p, c.centre)).fold(0.0, f64::max);
        size > 4.0 * far || area.at_least(c.centre, -size)
    });
    cells
}

fn voronoi(f: &Frame, s: &PatternFill) -> Vec<Cell> {
    let mut rng = Rng::new(s.seed);
    let pts = scatter(f, s.spacing, &mut rng);
    let [sx, sy] = s.spacing;
    let key = |p: P| ((p.0 / sx).floor() as i64, (p.1 / sy).floor() as i64);
    let mut near: HashMap<(i64, i64), Vec<P>> = HashMap::new();
    for p in &pts {
        near.entry(key(*p)).or_default().push(*p);
    }
    pts.iter()
        .map(|p| {
            let (w, h) = (1.6 * sx, 1.6 * sy);
            let mut cell = vec![(p.0 - w, p.1 - h), (p.0 + w, p.1 - h), (p.0 + w, p.1 + h), (p.0 - w, p.1 + h)];
            let k = key(*p);
            for dy in -3..=3 {
                for dx in -3..=3 {
                    for q in near.get(&(k.0 + dx, k.1 + dy)).into_iter().flatten().filter(|q| *q != p) {
                        let n = (p.0 - q.0, p.1 - q.1);
                        cell = clip(&cell, n, n.0 * (p.0 + q.0) / 2.0 + n.1 * (p.1 + q.1) / 2.0);
                    }
                }
            }
            cell.dedup_by(|a, b| dist(*a, *b) < 1e-3 * sx);
            Cell::tile(cell)
        })
        .collect()
}

/// A regular polygon of radius `r`, its first point at `start` degrees.
fn ring(c: P, n: usize, r: f64, start: f64) -> Vec<P> {
    (0..n)
        .map(|i| {
            let a = start.to_radians() + TAU * i as f64 / n as f64;
            (c.0 + r * a.cos(), c.1 + r * a.sin())
        })
        .collect()
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<P> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

fn tiles(f: &Frame, s: &PatternFill) -> Vec<Cell> {
    let r3 = 3f64.sqrt();
    // Mean cell area in the tiling's own units, so that every tiling has the same number of cells
    // for the same spacing.
    let each: f64 = match s.tiling {
        Tiling::Honeycomb => 1.5 * r3,
        Tiling::Triangles => r3 / 4.0,
        Tiling::Bricks | Tiling::Herringbone | Tiling::Basket => 2.0,
        Tiling::Cubes => r3 / 2.0,
        Tiling::Kagome => 2.0 / r3,
        Tiling::Octagons | Tiling::Chevrons => 0.5,
        Tiling::Crosses => 5.0,
        Tiling::Panels => 2.4,
        Tiling::Glitch => 2.2,
        Tiling::Hazard => 1.0,
        Tiling::Circuit => 2.2,
    };
    let (ux, uy) = (s.spacing[0] / each.sqrt(), s.spacing[1] / each.sqrt());
    let (x, y) = ((f.x.0 / ux, f.x.1 / ux), (f.y.0 / uy, f.y.1 / uy));
    // Rows (or columns) of `step` that cover a span, with one to spare.
    let span = |(lo, hi): (f64, f64), step: f64| ((lo / step).floor() as i64 - 1)..=((hi / step).ceil() as i64 + 1);
    let odd = |i: i64| i.rem_euclid(2) as f64;
    let mut rng = Rng::new(s.seed);
    let mut out: Vec<Vec<P>> = Vec::new();
    let most = 10 * MAX_SHAPES;
    match s.tiling {
        Tiling::Honeycomb => {
            for j in span(y, 1.5) {
                out.extend(span(x, r3).map(|i| ring((r3 * (i as f64 + odd(j) / 2.0), 1.5 * j as f64), 6, 1.0, 30.0)));
            }
        }
        Tiling::Triangles => {
            let h = r3 / 2.0;
            for j in span(y, h) {
                let y0 = j as f64 * h - h / 2.0;
                for i in span(x, 1.0) {
                    let x0 = i as f64 + odd(j) / 2.0;
                    out.push(vec![(x0, y0), (x0 + 1.0, y0), (x0 + 0.5, y0 + h)]);
                    out.push(vec![(x0 + 0.5, y0 + h), (x0 + 1.0, y0), (x0 + 1.5, y0 + h)]);
                }
            }
        }
        Tiling::Bricks => {
            for j in span(y, 1.0) {
                out.extend(span(x, 2.0).map(|i| rect(2.0 * i as f64 + odd(j) - 1.0, j as f64 - 0.5, 2.0, 1.0)));
            }
        }
        Tiling::Herringbone => {
            for j in span(y, 1.0) {
                for i in span(x, 1.0) {
                    match (i - j).rem_euclid(4) {
                        0 => out.push(rect(i as f64, j as f64, 2.0, 1.0)),
                        2 => out.push(rect(i as f64, j as f64 - 1.0, 1.0, 2.0)),
                        _ => {}
                    }
                }
            }
        }
        Tiling::Basket => {
            for j in span(y, 2.0) {
                for i in span(x, 2.0) {
                    let (x0, y0) = (2.0 * i as f64 - 1.0, 2.0 * j as f64 - 1.0);
                    if (i + j) % 2 == 0 {
                        out.extend([rect(x0, y0, 2.0, 1.0), rect(x0, y0 + 1.0, 2.0, 1.0)]);
                    } else {
                        out.extend([rect(x0, y0, 1.0, 2.0), rect(x0 + 1.0, y0, 1.0, 2.0)]);
                    }
                }
            }
        }
        Tiling::Cubes => {
            for j in span(y, 1.5) {
                for i in span(x, r3) {
                    let c = (r3 * (i as f64 + odd(j) / 2.0), 1.5 * j as f64);
                    let v = ring(c, 6, 1.0, 30.0);
                    out.extend([0, 2, 4].map(|k| vec![c, v[k], v[k + 1], v[(k + 2) % 6]]));
                }
            }
        }
        Tiling::Kagome => {
            for j in span(y, r3) {
                for i in span(x, 2.0) {
                    let c = (2.0 * i as f64 + odd(j), r3 * j as f64);
                    out.push(ring(c, 6, 1.0, 0.0));
                    for k in [1.0, -1.0] {
                        out.push(vec![(c.0 + 1.0, c.1), (c.0 + 1.5, c.1 + k * r3 / 2.0), (c.0 + 0.5, c.1 + k * r3 / 2.0)]);
                    }
                }
            }
        }
        Tiling::Octagons => {
            let r = 0.5 / (PI / 8.0).cos();
            for j in span(y, 1.0) {
                for i in span(x, 1.0) {
                    let c = (i as f64, j as f64);
                    out.push(ring(c, 8, r, 22.5));
                    out.push(ring((c.0 + 0.5, c.1 + 0.5), 4, 1.0 - 0.5f64.sqrt(), 0.0));
                }
            }
        }
        Tiling::Chevrons => {
            for j in span(y, 0.5) {
                for i in span(x, 1.0) {
                    let (x0, y0) = (i as f64 - 0.5, 0.5 * j as f64);
                    out.push(vec![(x0, y0), (x0 + 0.5, y0 + 0.4), (x0 + 1.0, y0), (x0 + 1.0, y0 + 0.5), (x0 + 0.5, y0 + 0.9), (x0, y0 + 0.5)]);
                }
            }
        }
        Tiling::Crosses => {
            // Lattice steps (2, 1) and (-1, 2) fill the plane with plus signs.
            let r = x.0.abs().max(x.1.abs()) + y.0.abs().max(y.1.abs());
            let n = (r / 2.0).ceil() as i64 + 2;
            for a in -n..=n {
                for b in -n..=n {
                    let (cx, cy) = ((2 * a - b) as f64, (a + 2 * b) as f64);
                    if cx < x.0 - 2.0 || cx > x.1 + 2.0 || cy < y.0 - 2.0 || cy > y.1 + 2.0 {
                        continue;
                    }
                    let c = [
                        (-0.5, -1.5),
                        (0.5, -1.5),
                        (0.5, -0.5),
                        (1.5, -0.5),
                        (1.5, 0.5),
                        (0.5, 0.5),
                        (0.5, 1.5),
                        (-0.5, 1.5),
                        (-0.5, 0.5),
                        (-1.5, 0.5),
                        (-1.5, -0.5),
                        (-0.5, -0.5),
                    ];
                    out.push(c.iter().map(|p| (p.0 + cx, p.1 + cy)).collect());
                }
            }
        }
        Tiling::Panels => {
            let (cols, rows) = (span(x, 1.0), span(y, 1.0));
            let mut taken: HashSet<(i64, i64)> = HashSet::new();
            for j in rows.clone() {
                for i in cols.clone() {
                    if taken.contains(&(i, j)) {
                        continue;
                    }
                    let sizes = [(3, 2), (2, 2), (1, 3), (3, 1), (2, 1), (1, 2), (1, 1)];
                    let first = rng.below(sizes.len());
                    let free = |w: i64, h: i64| {
                        (0..h).all(|b| (0..w).all(|a| !taken.contains(&(i + a, j + b)))) && i + w - 1 <= *cols.end() && j + h - 1 <= *rows.end()
                    };
                    let (w, h) = sizes[first..].iter().copied().find(|&(w, h)| free(w, h)).unwrap_or((1, 1));
                    taken.extend((0..h).flat_map(|b| (0..w).map(move |a| (i + a, j + b))));
                    let (x0, y0, x1, y1) = (i as f64, j as f64, (i + w) as f64, (j + h) as f64);
                    // One or two corners cut off, like the plates of a machine.
                    let c = if w * h > 1 { 0.45 } else { 0.3 };
                    out.push(match rng.below(4) {
                        0 => vec![(x0 + c, y0), (x1, y0), (x1, y1 - c), (x1 - c, y1), (x0, y1), (x0, y0 + c)],
                        1 => vec![(x0, y0), (x1 - c, y0), (x1, y0 + c), (x1, y1), (x0 + c, y1), (x0, y1 - c)],
                        2 => vec![(x0, y0), (x1, y0), (x1, y1 - c), (x1 - c, y1), (x0, y1)],
                        _ => rect(x0, y0, w as f64, h as f64),
                    });
                }
            }
        }
        Tiling::Glitch => {
            let mut y0 = y.0 - 1.0;
            while y0 < y.1 + 1.0 && out.len() < most {
                let h = [0.7, 0.9, 1.3][rng.below(3)];
                let mut x0 = x.0 - 6.0 * rng.unit();
                while x0 < x.1 {
                    let w = 0.8 + 5.0 * rng.unit() * rng.unit();
                    if rng.unit() > 0.18 {
                        out.push(rect(x0, y0, w, h));
                    }
                    x0 += w;
                }
                y0 += h;
            }
        }
        Tiling::Hazard => {
            let (lo, hi) = (y.0 - 1.0, y.1 + 1.0);
            let lean = hi - lo;
            // One unit across the stripe is √2 along the row.
            let step = std::f64::consts::SQRT_2;
            for i in span((x.0 - lean, x.1), step) {
                let x0 = i as f64 * step;
                out.push(vec![(x0 + lean, lo), (x0 + lean + step, lo), (x0 + step, hi), (x0, hi)]);
            }
        }
        Tiling::Circuit => {
            let scale = |l: Vec<P>| l.into_iter().map(|p| (p.0 * ux, p.1 * uy)).collect::<Vec<_>>();
            return circuit(x, y, &mut rng)
                .into_iter()
                .map(|l| {
                    let l = scale(l);
                    let b = bounds(l.iter().copied()).unwrap_or_default();
                    Cell { centre: ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0), body: Body::Trace(l) }
                })
                .collect();
        }
    }
    out.truncate(most);
    out.into_iter().map(|t| Cell::tile(t.into_iter().map(|p| (p.0 * ux, p.1 * uy)).collect())).collect()
}

/// Traces on a unit lattice that turn by 45° and never touch.
fn circuit(x: (f64, f64), y: (f64, f64), rng: &mut Rng) -> Vec<Vec<P>> {
    const WAYS: [(i64, i64); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
    let (x0, x1, y0, y1) = (x.0.floor() as i64, x.1.ceil() as i64, y.0.floor() as i64, y.1.ceil() as i64);
    let mut starts: Vec<(i64, i64)> = (y0..=y1).flat_map(|j| (x0..=x1).map(move |i| (i, j))).collect();
    for i in (1..starts.len()).rev() {
        starts.swap(i, rng.below(i + 1));
    }
    let mut taken: HashSet<(i64, i64)> = HashSet::new();
    // Middles of the diagonal steps taken, in half units: a second one there would cross.
    let mut crossed: HashSet<(i64, i64)> = HashSet::new();
    let mut out = Vec::new();
    for start in starts {
        if !taken.insert(start) {
            continue;
        }
        let mut line = vec![start];
        let mut way = rng.below(4) * 2;
        for _ in 0..3 + rng.below(9) {
            let here = line[line.len() - 1];
            // Mostly straight on; else a bend, back toward the lattice from a diagonal.
            let bend = if rng.unit() < 0.5 { [way + 1, way + 7] } else { [way + 7, way + 1] };
            let tries = if way % 2 == 1 || rng.unit() < 0.25 { [bend[0], way, bend[1]] } else { [way, bend[0], bend[1]] };
            let Some((w, to)) = tries.into_iter().map(|w| (w % 8, WAYS[w % 8])).map(|(w, d)| (w, (here.0 + d.0, here.1 + d.1))).find(|(w, to)| {
                let inside = to.0 >= x0 && to.0 <= x1 && to.1 >= y0 && to.1 <= y1;
                inside && !taken.contains(to) && (w % 2 == 0 || !crossed.contains(&(here.0 + to.0, here.1 + to.1)))
            }) else {
                break;
            };
            taken.insert(to);
            if w % 2 == 1 {
                crossed.insert((here.0 + to.0, here.1 + to.1));
            }
            line.push(to);
            way = w;
        }
        if line.len() < 2 {
            continue;
        }
        // Straight runs as one piece.
        let mut pts: Vec<P> = Vec::new();
        for (i, p) in line.iter().enumerate() {
            let bent = i == 0 || i + 1 == line.len() || (p.0 - line[i - 1].0, p.1 - line[i - 1].1) != (line[i + 1].0 - p.0, line[i + 1].1 - p.1);
            if bent {
                pts.push((p.0 as f64, p.1 as f64));
            }
        }
        out.push(pts);
    }
    out
}
