//! Pattern fills: turns a [`PatternFill`] into a path. A layout places spots (or whole cells) over
//! the area, each gets its shape, size and turn from the settings, the canvas handles and the size
//! map, and the area's margin decides what happens at the edge.
//!
//! [`fit`] sizes everything to the area, so the same settings look the same on a badge and on a
//! poster: the pitch comes from the area ([`auto_pitch`]) and the shape size from measuring the
//! drawn coverage.

use std::f64::consts::{PI, TAU};

use photocraft_doc::pattern_fill::{ControlKind, CornerKind, PatternControl, PatternEdge, PatternFill, PatternLayout, PatternShape, SizeMap};
use photocraft_doc::{Affine, FillRule, Knot, Path, PathOp, Subpath};
use photocraft_geom::{Point, Rect};

use crate::flatten::flatten_subpath;

mod area;
mod cells;
mod layouts;

pub use area::Area;

pub(crate) type P = (f64, f64);

/// Most shapes in one pattern; a finer pattern is drawn larger to stay under it.
pub const MAX_SHAPES: usize = 10_000;
/// Bézier handle length of a quarter circle.
const QUARTER: f64 = 0.552_284_749_830_793_4;

/// A drawn pattern.
#[derive(Clone, Debug, Default)]
pub struct Built {
    pub path: Path,
    pub count: usize,
    /// The settings asked for more than [`MAX_SHAPES`]: drawn larger.
    pub capped: bool,
}

/// The path of a pattern fill.
pub fn path(spec: &PatternFill) -> Path {
    build(spec).path
}

/// Draws the pattern.
pub fn build(spec: &PatternFill) -> Built {
    Area::new(&spec.area).map(|a| build_in(&sane(spec), &a)).unwrap_or_default()
}

fn finite(v: f64, lo: f64, hi: f64, or: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { or }
}

/// Settings from a file or a script, brought into the range the generator handles.
pub fn sane(spec: &PatternFill) -> PatternFill {
    const FAR: f64 = 1e6;
    let mut s = spec.clone();
    s.size = finite(s.size, 0.0, FAR, 10.0);
    s.stretch = finite(s.stretch, 1.0, 40.0, 3.0);
    s.sides = s.sides.clamp(3, 24);
    s.inner = finite(s.inner, 0.05, 1.0, 0.5);
    s.corner = finite(s.corner, 0.0, 1.0, 0.0);
    s.spacing = s.spacing.map(|v| finite(v, 0.01, FAR, 16.0));
    s.margin = finite(s.margin, 0.0, FAR, 0.0);
    s.angle = finite(s.angle, -1e5, 1e5, 0.0);
    s.spin = finite(s.spin, -1e5, 1e5, 0.0);
    s.offset = s.offset.map(|v| finite(v, -FAR, FAR, 0.0));
    s.coverage = finite(s.coverage, 0.02, 0.95, 0.4);
    s.row_shift = s.row_shift.map(|v| finite(v, -1.0, 1.0, 0.0));
    s.column_shift = finite(s.column_shift, -1.0, 1.0, 0.0);
    s.mix.truncate(photocraft_doc::pattern_fill::MAX_PIECES);
    for p in &mut s.mix {
        p.size = finite(p.size, 0.0, 4.0, 1.0);
        p.stretch = finite(p.stretch, 1.0, 40.0, 3.0);
        p.sides = p.sides.clamp(3, 24);
        p.inner = finite(p.inner, 0.05, 1.0, 0.5);
        p.spin = finite(p.spin, -1e5, 1e5, 0.0);
    }
    s.controls.truncate(32);
    for c in &mut s.controls {
        c.a = c.a.map(|v| finite(v, -FAR, FAR, 0.0));
        c.b = c.b.map(|v| finite(v, -FAR, FAR, 0.0));
        c.range = finite(c.range, 0.01, FAR, 100.0);
        c.size = finite(c.size, 0.0, 10.0, 1.0);
        c.rotate = finite(c.rotate, -1e5, 1e5, 0.0);
        c.morph = finite(c.morph, 0.0, 1.0, 0.0);
    }
    s
}

pub(crate) fn turn((x, y): P, deg: f64) -> P {
    let (s, c) = deg.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}

pub(crate) fn dist(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

pub(crate) fn signed_area(p: &[P]) -> f64 {
    p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - a.1 * b.0).sum::<f64>() * 0.5
}

pub(crate) fn bounds(p: impl IntoIterator<Item = P>) -> Option<(f64, f64, f64, f64)> {
    p.into_iter().fold(None, |b, q| Some(b.map_or((q.0, q.1, q.0, q.1), |b: (f64, f64, f64, f64)| (b.0.min(q.0), b.1.min(q.1), b.2.max(q.0), b.3.max(q.1)))))
}

/// Seeded random numbers (SplitMix64): the same seed always draws the same pattern.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u32) -> Self {
        Rng(u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d)
    }
    /// `0..1`.
    pub(crate) fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub(crate) fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f64) as usize).min(n.saturating_sub(1))
    }
}

// ---- One shape ----

/// The corner points of a shape one unit across, or `None` for the round and drawn ones.
fn unit_corners(shape: PatternShape, s: &PatternFill) -> Option<Vec<P>> {
    let ring = |n: u32, r: &dyn Fn(u32) -> f64| -> Vec<P> {
        (0..n)
            .map(|i| {
                let a = TAU * f64::from(i) / f64::from(n) - PI / 2.0;
                (r(i) * a.cos(), r(i) * a.sin())
            })
            .collect()
    };
    Some(match shape {
        PatternShape::Slot | PatternShape::Rectangle => {
            let (w, h) = (s.stretch / 2.0, 0.5);
            vec![(-w, -h), (w, -h), (w, h), (-w, h)]
        }
        PatternShape::Polygon => ring(s.sides, &|_| 0.5),
        PatternShape::Star => ring(s.sides * 2, &|i| if i % 2 == 0 { 0.5 } else { 0.5 * s.inner }),
        PatternShape::Circle | PatternShape::Custom => return None,
    })
}

/// A closed polygon with its corners rounded or beveled by `amount` of the most that fits.
pub(crate) fn soften(pts: &[P], kind: CornerKind, amount: f64) -> Subpath {
    soften_path(&Subpath { closed: true, knots: pts.iter().map(|p| Knot::corner(p.0, p.1)).collect(), op: PathOp::Combine }, kind, amount)
}

/// The same for a drawn outline: corners between two straight sides change, curves stay.
fn soften_path(path: &Subpath, kind: CornerKind, amount: f64) -> Subpath {
    let n = path.knots.len();
    let mut s = Subpath { knots: Vec::with_capacity(n * 2), ..path.clone() };
    let same = |p: Point, q: Point| (p.x - q.x).hypot(p.y - q.y) < 1e-6;
    for (i, k) in path.knots.iter().enumerate() {
        let (before, after) = (&path.knots[(i + n - 1) % n], &path.knots[(i + 1) % n]);
        let straight = same(k.in_ctrl, k.anchor) && same(k.out_ctrl, k.anchor) && same(before.out_ctrl, before.anchor) && same(after.in_ctrl, after.anchor);
        if !straight {
            s.knots.push(*k);
            continue;
        }
        let [a, v, b] = [before, k, after].map(|k| (k.anchor.x, k.anchor.y));
        let (la, lb) = (dist(a, v), dist(b, v));
        let cut = amount * la.min(lb) * 0.5;
        if kind == CornerKind::Sharp || cut <= 1e-6 {
            s.knots.push(Knot::corner(v.0, v.1));
            continue;
        }
        let (da, db) = (((a.0 - v.0) / la, (a.1 - v.1) / la), ((b.0 - v.0) / lb, (b.1 - v.1) / lb));
        let (p, q) = (Point::new(v.0 + da.0 * cut, v.1 + da.1 * cut), Point::new(v.0 + db.0 * cut, v.1 + db.1 * cut));
        // Half the inner angle gives the radius of the arc that meets both sides at `cut`.
        let half = (da.0 * db.0 + da.1 * db.1).clamp(-1.0, 1.0).acos() / 2.0;
        let k = if kind == CornerKind::Round { 4.0 / 3.0 * ((PI - 2.0 * half) / 4.0).tan() * cut * half.tan() } else { 0.0 };
        if !k.is_finite() {
            s.knots.push(Knot::corner(v.0, v.1));
            continue;
        }
        s.knots.push(Knot { anchor: p, in_ctrl: p, out_ctrl: Point::new(p.x - da.0 * k, p.y - da.1 * k), smooth: false });
        s.knots.push(Knot { anchor: q, in_ctrl: Point::new(q.x - db.0 * k, q.y - db.1 * k), out_ctrl: q, smooth: false });
    }
    s
}

pub(crate) fn circle(c: P, r: f64) -> Subpath {
    let k = r * QUARTER;
    let at = |x: f64, y: f64| Point::new(c.0 + x, c.1 + y);
    let knots = [(r, 0.0), (0.0, r), (-r, 0.0), (0.0, -r)]
        .map(|(x, y)| {
            let (tx, ty) = (-y / r.max(1e-12) * k, x / r.max(1e-12) * k);
            Knot::smooth(at(x, y), at(x - tx, y - ty), at(x + tx, y + ty))
        })
        .to_vec();
    Subpath { closed: true, knots, op: PathOp::Combine }
}

/// Corners as set; a slot is a rectangle with full round ends unless they are beveled.
fn corner_style(shape: PatternShape, s: &PatternFill) -> (CornerKind, f64) {
    if shape == PatternShape::Slot && s.corners != CornerKind::Bevel { (CornerKind::Round, 1.0) } else { (s.corners, s.corner) }
}

/// A shape one unit across about 0,0.
fn unit_shape(shape: PatternShape, s: &PatternFill) -> Vec<Subpath> {
    match (unit_corners(shape, s), &s.custom) {
        (Some(pts), _) => {
            let (kind, amount) = corner_style(shape, s);
            vec![soften(&pts, kind, amount)]
        }
        (None, Some(c)) if shape == PatternShape::Custom && !c.is_empty() => c.subpaths.iter().map(|p| soften_path(p, s.corners, s.corner)).collect(),
        _ => vec![circle((0.0, 0.0), 0.5)],
    }
}

/// Every shape of the pattern: settings that draw it, its size (times the pattern's) and its outline
/// one unit across.
fn kinds(s: &PatternFill) -> Vec<(PatternFill, f64, Vec<Subpath>)> {
    let light = PatternFill { area: Path::default(), map: None, controls: Vec::new(), mix: Vec::new(), ..s.clone() };
    s.pieces()
        .iter()
        .map(|p| {
            // A turn of the whole pattern comes on top of each piece's own.
            let spin = if s.mix.is_empty() { s.spin } else { s.spin + p.spin };
            let one = PatternFill { spin, ..light.with_shape(p) };
            let unit = unit_shape(one.shape, &one);
            (one, p.size, unit)
        })
        .collect()
}

/// Width and height the largest shape takes, for a pattern of size 1.
pub(crate) fn unit_extent(s: &PatternFill) -> Option<[f64; 2]> {
    let mixed = !s.mix.is_empty();
    kinds(s)
        .iter()
        .filter_map(|(one, k, unit)| {
            let b = bounds(points(unit, 0.002).into_iter().map(|p| turn(p, one.spin)))?;
            // Next to other shapes, one that leans to a side needs that room on both.
            let (w, h) = if mixed { (2.0 * b.2.max(-b.0), 2.0 * b.3.max(-b.1)) } else { (b.2 - b.0, b.3 - b.1) };
            Some([w * k, h * k])
        })
        .reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])])
}

fn points(subs: &[Subpath], tol: f64) -> Vec<P> {
    subs.iter().flat_map(|s| flatten_subpath(s, tol).pts).collect()
}

/// Distance from the middle to the outline in each of `n` directions.
fn radii(shape: &[Subpath], n: usize) -> Vec<f64> {
    let pts = shape.first().map(|s| flatten_subpath(s, 0.002).pts).unwrap_or_default();
    (0..n)
        .map(|i| {
            let (s, c) = (TAU * i as f64 / n as f64).sin_cos();
            pts.iter()
                .zip(pts.iter().cycle().skip(1))
                .filter_map(|(a, b)| {
                    let (ex, ey) = (b.0 - a.0, b.1 - a.1);
                    let den = c * ey - s * ex;
                    let (t, u) = ((a.0 * ey - a.1 * ex) / den, (a.0 * s - a.1 * c) / den);
                    (den.abs() > 1e-12 && t > 0.0 && (-1e-9..=1.0 + 1e-9).contains(&u)).then_some(t)
                })
                .fold(0.0, f64::max)
        })
        .collect()
}

/// The outline `t` of the way from one shape to another. Drawn shapes don't blend.
fn morphed(from: PatternShape, to: PatternShape, t: f64, s: &PatternFill) -> Vec<Subpath> {
    if from == to || t <= 0.0 || from == PatternShape::Custom || to == PatternShape::Custom {
        return unit_shape(from, s);
    }
    if t >= 1.0 {
        return unit_shape(to, s);
    }
    const N: usize = 72;
    let (a, b) = (radii(&unit_shape(from, s), N), radii(&unit_shape(to, s), N));
    let pts: Vec<P> = a
        .iter()
        .zip(&b)
        .enumerate()
        .map(|(i, (a, b))| {
            let (s, c) = (TAU * i as f64 / N as f64).sin_cos();
            let r = a + (b - a) * t;
            (r * c, r * s)
        })
        .collect();
    vec![soften(&pts, CornerKind::Sharp, 0.0)]
}

fn placed(subs: &[Subpath], at: P, size: f64, deg: f64) -> Vec<Subpath> {
    let (s, c) = deg.to_radians().sin_cos();
    let a = Affine { m: [size * c, size * s, -size * s, size * c, at.0, at.1] };
    subs.iter().map(|sp| Subpath { knots: sp.knots.iter().map(|k| k.transform(&a)).collect(), ..sp.clone() }).collect()
}

// ---- What the handles and the map do ----

/// Changes at one place: size factor, added degrees, and the shape to blend toward.
struct Change {
    size: f64,
    rotate: f64,
    morph: Option<(PatternShape, f64)>,
}

/// How strongly a handle acts at `p`: 1 on it, 0 from its range outward.
pub(crate) fn pull(c: &PatternControl, p: P) -> f64 {
    let a = (c.a[0], c.a[1]);
    let d = match c.kind {
        ControlKind::Point => dist(a, p),
        ControlKind::Line => area::segment_distance(p, a, (c.b[0], c.b[1])),
    };
    let t = (1.0 - d / c.range).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn map_tone(m: &SizeMap, p: P) -> f64 {
    let [a, b, c, d, x, y] = m.place;
    let det = a * d - b * c;
    let (w, h) = (m.width as usize, m.height as usize);
    if det.abs() < 1e-12 || w == 0 || h == 0 || m.gray.len() < w * h {
        return 1.0;
    }
    let (px, py) = (p.0 - x, p.1 - y);
    let (u, v) = ((d * px - c * py) / det, (a * py - b * px) / det);
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return 0.0;
    }
    let (fx, fy) = ((u * w as f64 - 0.5).clamp(0.0, (w - 1) as f64), (v * h as f64 - 0.5).clamp(0.0, (h - 1) as f64));
    let (x0, y0) = (fx as usize, fy as usize);
    let g = |x: usize, y: usize| f64::from(m.gray[y.min(h - 1) * w + x.min(w - 1)]) / 255.0;
    let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
    let gray = (g(x0, y0) * (1.0 - tx) + g(x0 + 1, y0) * tx) * (1.0 - ty) + (g(x0, y0 + 1) * (1.0 - tx) + g(x0 + 1, y0 + 1) * tx) * ty;
    let gray = ((gray - 0.5) * finite(m.contrast, 0.0, 20.0, 1.0) + 0.5).clamp(0.0, 1.0);
    if m.invert { gray } else { 1.0 - gray }
}

fn change_at(s: &PatternFill, p: P) -> Change {
    let mut c = Change { size: 1.0, rotate: 0.0, morph: None };
    for h in &s.controls {
        let w = pull(h, p);
        c.size *= 1.0 + (h.size - 1.0) * w;
        c.rotate += h.rotate * w;
        let m = h.morph * w;
        if m > c.morph.map_or(0.0, |x| x.1) {
            c.morph = Some((h.shape, m));
        }
    }
    if let Some(m) = &s.map {
        // A shape's ink grows with the square of its size.
        c.size *= map_tone(m, p).sqrt();
    }
    c
}

// ---- Putting it together ----

/// Shapes smaller than this share of the normal size are left out.
const VANISH: f64 = 0.08;

struct Item {
    subs: Vec<Subpath>,
    centre: P,
}

/// Keeps, trims or shrinks an item at the margin line. The flag says it has to be cut there.
fn at_edge(item: Item, s: &PatternFill, area: &Area) -> Option<(Vec<Subpath>, bool)> {
    let tol = (s.size * 0.01).max(0.02);
    // Long sides can cross a corner of the area between their ends.
    let step = s.spacing[0].min(s.spacing[1]) * 0.5;
    let mut pts = Vec::new();
    for sp in &item.subs {
        let f = flatten_subpath(sp, tol).pts;
        for (a, b) in f.iter().zip(f.iter().cycle().skip(1)) {
            let n = (dist(*a, *b) / step).ceil().clamp(1.0, 400.0);
            pts.extend((0..n as usize).map(|i| (a.0 + (b.0 - a.0) * i as f64 / n, a.1 + (b.1 - a.1) * i as f64 / n)));
        }
    }
    let need = s.margin - (s.size * 1e-3).max(1e-6);
    let clear = |k: f64| pts.iter().all(|p| area.at_least((item.centre.0 + (p.0 - item.centre.0) * k, item.centre.1 + (p.1 - item.centre.1) * k), need));
    if clear(1.0) {
        return Some((item.subs, false));
    }
    match s.edge {
        PatternEdge::Skip => None,
        PatternEdge::Cut => (area.at_least(item.centre, need) || pts.iter().any(|p| area.at_least(*p, need))).then_some((item.subs, true)),
        PatternEdge::Shrink => {
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..12 {
                let mid = (lo + hi) / 2.0;
                if clear(mid) { lo = mid } else { hi = mid }
            }
            let c = Point::new(item.centre.0, item.centre.1);
            let a = Affine { m: [lo, 0.0, 0.0, lo, c.x * (1.0 - lo), c.y * (1.0 - lo)] };
            (lo > 0.25)
                .then(|| (item.subs.iter().map(|sp| Subpath { knots: sp.knots.iter().map(|k| k.transform(&a)).collect(), ..sp.clone() }).collect(), false))
        }
    }
}

/// How much larger the pattern is drawn than asked for, so as not to give too many shapes (1 = as is).
fn widened(s: &PatternFill, area: &Area) -> f64 {
    let (x0, y0, x1, y1) = area.bounds;
    let each = (s.spacing[0] * s.spacing[1]).max(1e-9);
    // The second term bounds the work on an area that fills little of its box.
    let over = (area.size / each / MAX_SHAPES as f64).max((x1 - x0) * (y1 - y0) / each / (8 * MAX_SHAPES) as f64);
    over.max(1.0).sqrt()
}

fn build_in(s: &PatternFill, area: &Area) -> Built {
    if s.margin > area.inradius * 1.05 {
        return Built { path: assemble(Vec::new(), false, s, area), ..Default::default() };
    }
    let widen = widened(s, area);
    let capped = widen > 1.0;
    let spacing = s.spacing.map(|v| v * widen);
    // Shapes many times larger than their spacing are one solid area, and slow to draw.
    let size = (s.size * widen).min(8.0 * (spacing[0] * spacing[1]).sqrt());
    let s = &PatternFill { spacing, size, ..s.clone() };
    let items: Vec<Item> = if s.is_cells() {
        cells::cells(s, area)
            .into_iter()
            .filter_map(|c| {
                let k = change_at(s, c.centre).size;
                let subs = if k < VANISH { Vec::new() } else { c.drawn(s, s.size * k) };
                (!subs.is_empty()).then_some(Item { subs, centre: c.centre })
            })
            .collect()
    } else {
        let kinds = kinds(s);
        layouts::spots(s, area)
            .into_iter()
            .filter_map(|spot| {
                let (one, k, base) = kinds.get(spot.kind)?;
                let mut c = change_at(s, spot.at);
                // Vanishing is about what the handles took away, not about a piece that is small.
                if c.size < VANISH || s.size * k <= 0.0 {
                    return None;
                }
                c.size *= k;
                let deg = one.spin + c.rotate + if s.follow { spot.turn } else { 0.0 };
                let subs = match c.morph {
                    Some((to, t)) => placed(&morphed(one.shape, to, t, one), spot.at, s.size * c.size, deg),
                    None => placed(base, spot.at, s.size * c.size, deg),
                };
                Some(Item { subs, centre: spot.at })
            })
            .collect()
    };
    let (mut subpaths, mut cut, mut count) = (Vec::new(), false, 0);
    for item in items {
        if count >= MAX_SHAPES {
            break;
        }
        if let Some((subs, crosses)) = at_edge(item, s, area) {
            subpaths.extend(subs);
            cut |= crosses;
            count += 1;
        }
    }
    Built { path: assemble(subpaths, cut, s, area), count, capped }
}

/// All shapes as one component, trimmed at the margin line, then turned into holes if asked.
fn assemble(mut subs: Vec<Subpath>, cut: bool, s: &PatternFill, area: &Area) -> Path {
    let component = |subs: &mut [Subpath], op: PathOp| {
        for (i, sp) in subs.iter_mut().enumerate() {
            sp.op = if i == 0 { op } else { PathOp::Join };
        }
    };
    component(&mut subs, PathOp::Combine);
    if cut {
        let mut inner = if s.margin > 0.0 { area.inset(s.margin) } else { area.outline.clone() };
        if inner.is_empty() {
            subs.clear();
        }
        component(&mut inner, PathOp::Intersect);
        subs.append(&mut inner);
    }
    if s.cutout {
        // What is left inside the area is part of it, so excluding equals subtracting.
        let mut whole = area.outline.clone();
        component(&mut whole, PathOp::Exclude);
        subs.append(&mut whole);
    }
    Path { subpaths: subs, fill_rule: FillRule::NonZero, inverted: false }
}

// ---- Smart sizing ----

/// Middle-to-middle distance that suits an area: about nine shapes across its narrow part, a few
/// hundred in all (many more when a picture has to be readable in them).
pub fn auto_pitch(area: &Area, picture: bool) -> f64 {
    let (across, most) = if picture { (44.0, 7000.0) } else { (9.0, 600.0) };
    (2.0 * area.inradius / across).max((area.size / most).sqrt()).max(0.02)
}

/// Share of the area that is covered by the shapes (the holes, for a cut-out).
pub fn coverage(spec: &PatternFill) -> f64 {
    Area::new(&spec.area).map_or(0.0, |a| coverage_of(&PatternFill { cutout: false, ..sane(spec) }, &a))
}

fn coverage_of(s: &PatternFill, area: &Area) -> f64 {
    const SIDE: f64 = 240.0;
    let (x0, y0, x1, y1) = area.bounds;
    let k = SIDE / (x1 - x0).max(y1 - y0).max(1e-9);
    let p = build_in(s, area).path.transform(&Affine { m: [k, 0.0, 0.0, k, -x0 * k, -y0 * k] });
    let r = Rect::new(-1, -1, ((x1 - x0) * k).ceil() as i32 + 1, ((y1 - y0) * k).ceil() as i32 + 1);
    let sum: f64 = crate::fill_rasterizer(&p, 0.02).render(r).iter().map(|v| f64::from(*v)).sum();
    sum / (area.size * k * k).max(1e-9)
}

/// Sets size, spacing and margin to suit the area, so the shapes cover `coverage` of it, and turns
/// the automatic sizing on.
pub fn fit(spec: &mut PatternFill) {
    spec.auto = true;
    let Some(area) = Area::new(&spec.area) else { return };
    // The handles and the picture only take away from the pattern: size it without them.
    let mut s = PatternFill { controls: Vec::new(), map: None, cutout: false, ..sane(spec) };
    let pitch = auto_pitch(&area, spec.map.is_some());
    s.margin = 0.3 * pitch;
    let (bx, by) = unit_extent(&s).map_or((1.0, 1.0), |b| (b[0].max(0.05), b[1].max(0.05)));
    let mut size = pitch * s.coverage.sqrt() / if s.is_cells() { 1.0 } else { (bx * by * 0.8).sqrt() };
    let mut best: Option<(f64, PatternFill)> = None;
    // Cells: the wall that gives the coverage lies between these.
    let (mut lo, mut hi) = (0.05 * pitch, 0.97 * pitch);
    for _ in 0..8 {
        s.size = size;
        if s.is_cells() {
            s.size = size.clamp(lo, hi);
            s.spacing = [pitch; 2];
        } else {
            // The same gap all round, whatever the shape's proportions: (w + gap)(h + gap) = pitch².
            let (w, h) = (size * bx, size * by);
            let gap = ((w - h).powi(2) + 4.0 * pitch * pitch).sqrt() / 2.0 - (w + h) / 2.0;
            let least = 0.07 * pitch;
            if gap < least {
                // As large as fits between its neighbours.
                let k = (((bx - by) * least).powi(2) + 4.0 * bx * by * pitch * pitch).sqrt() - (bx + by) * least;
                s.size = k / (2.0 * bx * by);
            }
            let gap = gap.max(least);
            s.spacing = [s.size * bx + gap, s.size * by + gap];
            if s.layout == PatternLayout::Hex {
                s.spacing = [s.spacing[0] * 1.0746, s.spacing[1] * 0.9306];
            }
            let shape = [s.size * bx, s.size * by];
            layouts::even_out(&mut s, &area, shape);
        }
        let got = coverage_of(&s, &area);
        let off = (got - s.coverage).abs();
        if best.as_ref().is_none_or(|b| off < b.0) {
            best = Some((off, s.clone()));
        }
        if off < 0.01 {
            break;
        }
        if s.is_cells() {
            if got < s.coverage {
                lo = s.size
            } else {
                hi = s.size
            }
            size = (lo + hi) / 2.0;
            continue;
        }
        size = s.size * (s.coverage / got.max(0.01)).sqrt().clamp(0.5, 1.6);
    }
    if let Some((_, b)) = best {
        (spec.size, spec.spacing, spec.margin) = (b.size, b.spacing, b.margin);
    }
}

/// A drawn path as [`PatternFill::custom`]: about its middle, its longer side 1. `None` when it has
/// no area to repeat.
pub fn unit_path(p: &Path) -> Option<Path> {
    /// Points in a repeated path; thousands of copies of more would crawl.
    const MOST: usize = 400;
    let area = Area::new(p)?;
    let (x0, y0, x1, y1) = area.bounds;
    let k = 1.0 / (x1 - x0).max(y1 - y0);
    let a = Affine { m: [k, 0.0, 0.0, k, -(x0 + x1) / 2.0 * k, -(y0 + y1) / 2.0 * k] };
    let subpaths = area.outline.iter().map(|s| Subpath { knots: s.knots.iter().map(|q| q.transform(&a)).collect(), ..s.clone() }).collect::<Vec<_>>();
    (subpaths.iter().map(|s: &Subpath| s.knots.len()).sum::<usize>() <= MOST).then(|| Path::new(subpaths))
}

#[cfg(test)]
mod tests;
