//! Where the shapes go, and which way "along" is there.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use photocraft_doc::pattern_fill::{ControlKind, PatternEdge, PatternFill, PatternLayout, PatternOrder};

use super::area::Area;
use super::{MAX_SHAPES, P, Rng, bounds, dist, pull, turn, unit_extent};

pub struct Spot {
    pub at: P,
    /// Degrees of the ring, spiral, row or flow here.
    pub turn: f64,
    /// Which of the pattern's shapes stands here.
    pub kind: usize,
}

/// Whose turn it is at a place: `row` and `along` count from the layout's start.
fn kind(s: &PatternFill, row: i64, along: i64) -> usize {
    let n = s.mix.len().max(1) as i64;
    let i = match s.order {
        PatternOrder::Alternate => row.wrapping_add(along),
        PatternOrder::Rows => row,
        PatternOrder::Columns => along,
        PatternOrder::Random => return Rng::new(s.seed ^ (row as u32).wrapping_mul(0x9e37_79b1) ^ (along as u32).wrapping_mul(0x85eb_ca77)).below(n as usize),
    };
    i.rem_euclid(n) as usize
}

/// How far a row is moved along, in spacings.
fn row_shift(s: &PatternFill, row: i64) -> f64 {
    let own = if s.layout == PatternLayout::Hex { 0.5 } else { 0.0 };
    s.row_shift.unwrap_or(own) * if s.row_step { row as f64 } else { row.rem_euclid(2) as f64 }
}

/// The layout's own frame: its middle, its turn, and the area's box seen from there.
pub struct Frame {
    pub middle: P,
    pub angle: f64,
    pub x: (f64, f64),
    pub y: (f64, f64),
}

impl Frame {
    pub fn new(s: &PatternFill, area: &Area, extra: f64) -> Frame {
        let m = area.middle();
        let (middle, angle) = ((m.0 + s.offset[0], m.1 + s.offset[1]), s.angle + extra);
        let (x0, y0, x1, y1) = area.bounds;
        let corners = area.outline.iter().flat_map(|l| l.knots.iter()).flat_map(|k| [k.anchor, k.in_ctrl, k.out_ctrl]).map(|p| (p.x, p.y));
        let b = bounds(corners.map(|p| turn((p.0 - middle.0, p.1 - middle.1), -angle))).unwrap_or((x0, y0, x1, y1));
        Frame { middle, angle, x: (b.0, b.2), y: (b.1, b.3) }
    }

    pub fn out(&self, p: P) -> P {
        let q = turn(p, self.angle);
        (q.0 + self.middle.0, q.1 + self.middle.1)
    }

    /// Distance from the middle to the farthest corner of the box.
    fn reach(&self) -> f64 {
        self.x.0.abs().max(self.x.1.abs()).hypot(self.y.0.abs().max(self.y.1.abs()))
    }
}

/// Lattice positions along one axis: as many shapes `w` wide as fit between the margins, centred,
/// plus enough more to cover the whole box.
fn stations((lo, hi): (f64, f64), step: f64, w: f64, margin: f64) -> impl Iterator<Item = (i64, f64)> + Clone {
    let mid = (lo + hi) / 2.0;
    let n = (((hi - lo) - 2.0 * margin - w) / step + 1e-6).floor().max(0.0) as i64;
    let extra = ((margin + w) / step).ceil().min(400.0) as i64 + 1;
    (-extra..=n + extra).map(move |i| (i + extra, mid + (i as f64 - n as f64 / 2.0) * step))
}

fn extent(s: &PatternFill) -> [f64; 2] {
    unit_extent(s).map_or([s.size; 2], |b| b.map(|v| v * s.size))
}

/// Stretches the spacing so the outer rows of a grid end on the margin line of an upright rectangle,
/// and the outer ring on that of a round area.
pub fn even_out(s: &mut PatternFill, area: &Area, shape: [f64; 2]) {
    match s.layout {
        // Turned 45°, only a square lattice stands upright.
        PatternLayout::Diamond if (0.77..1.3).contains(&(shape[0] / shape[1])) => s.spacing = [(s.spacing[0] * s.spacing[1]).sqrt(); 2],
        PatternLayout::Rings if s.offset == [0.0; 2] && area.size < 1.04 * PI * area.inradius.powi(2) => {
            let edge = area.inradius - s.margin;
            // The outer corners of the outer ring's shapes.
            let room = 0.998 * ((edge * edge - shape[0] * shape[0] / 4.0).max(0.0).sqrt() - shape[1] / 2.0);
            let n = (room / s.spacing[1]).round();
            if n >= 1.0 {
                s.spacing[1] = (room / n).max(shape[1] * 0.9);
            }
        }
        _ => {}
    }
    let (x0, y0, x1, y1) = area.bounds;
    let boxy = area.size > 0.985 * (x1 - x0) * (y1 - y0);
    if !boxy || !matches!(s.layout, PatternLayout::Grid | PatternLayout::Hex) || s.angle != 0.0 || s.offset != [0.0; 2] {
        return;
    }
    for (i, side) in [x1 - x0, y1 - y0].into_iter().enumerate() {
        let room = side - 2.0 * s.margin - shape[i];
        let n = (room / s.spacing[i]).round();
        if n >= 1.0 {
            s.spacing[i] = (room / n).max(shape[i] * 0.9);
        }
    }
}

pub fn spots(s: &PatternFill, area: &Area) -> Vec<Spot> {
    let [sx, sy] = s.spacing;
    let most = 16 * MAX_SHAPES;
    let f = Frame::new(s, area, if s.layout == PatternLayout::Diamond { 45.0 } else { 0.0 });
    let spot = |p: P, turn: f64, kind: usize| Spot { at: f.out(p), turn: turn + f.angle, kind };
    let from_middle = |deg: f64, r: f64| turn((r, 0.0), deg);
    match s.layout {
        PatternLayout::Grid | PatternLayout::Hex | PatternLayout::Diamond => {
            let [w, h] = extent(s);
            let xs = stations(f.x, sx, w, s.margin);
            stations(f.y, sy, h, s.margin)
                .flat_map(|(j, y)| {
                    let shift = row_shift(s, j);
                    // Whole spacings only change which shape stands where: the row keeps covering the area.
                    let whole = shift.floor();
                    xs.clone().map(move |(i, x)| {
                        let up = if i.rem_euclid(2) == 1 { s.column_shift * sy } else { 0.0 };
                        ((x + (shift - whole) * sx, y + up), kind(s, j, i - whole as i64))
                    })
                })
                .take(most)
                .map(|(p, k)| spot(p, 0.0, k))
                .collect()
        }
        PatternLayout::Rings => {
            let mut out = vec![spot((0.0, 0.0), 0.0, kind(s, 0, 0))];
            for j in 1..=(f.reach() / sy).ceil() as usize {
                let r = j as f64 * sy;
                // Whole turns of the mix, so that a ring closes on itself.
                let set = if matches!(s.order, PatternOrder::Alternate | PatternOrder::Columns) { s.mix.len().max(1) } else { 1 };
                let n = ((TAU * r / sx / set as f64).round().max(1.0) as usize) * set;
                let step = 360.0 / n as f64;
                let start = match s.row_shift {
                    Some(_) => row_shift(s, j as i64) * step,
                    None if j % 2 == 1 => 0.0,
                    None => step / 2.0,
                };
                out.extend((0..n).map(|i| {
                    let a = start + i as f64 * step - 90.0;
                    spot(from_middle(a, r), a + 90.0, kind(s, j as i64, i as i64))
                }));
                if out.len() > most {
                    break;
                }
            }
            out
        }
        PatternLayout::Spiral => {
            let grow = sy / TAU;
            let (mut a, reach, mut out) = (sx / sy.max(1e-9) * 0.5, f.reach(), Vec::new());
            while grow * a <= reach && out.len() < most {
                let r = grow * a;
                out.push(spot(from_middle(a.to_degrees(), r), a.to_degrees() + r.atan2(grow).to_degrees(), kind(s, (a / TAU) as i64, out.len() as i64)));
                a += sx / r.hypot(grow);
            }
            out
        }
        PatternLayout::Sunflower => {
            let (grow, reach) = ((sx * sy / PI).sqrt(), f.reach());
            (0..most)
                .map(|n| (n as f64 * 137.507_764_05, grow * (n as f64 + 0.5).sqrt()))
                .take_while(|(_, r)| *r <= reach)
                .enumerate()
                .map(|(i, (a, r))| spot(from_middle(a, r), a, kind(s, 0, i as i64)))
                .collect()
        }
        PatternLayout::Random => {
            let mut rng = Rng::new(s.seed);
            scatter(&f, s.spacing, &mut rng).into_iter().enumerate().map(|(i, p)| spot(p, 0.0, kind(s, 0, i as i64))).collect()
        }
        PatternLayout::Outline => {
            let across = extent(s)[1];
            let (mut out, mut row) = (Vec::new(), 0);
            let mut d = s.margin + across / 2.0;
            while d <= area.inradius && out.len() < most {
                for l in area.lines_at(d) {
                    along(&l, true, s, row, &mut out);
                    row += 1;
                }
                d += sy;
            }
            out
        }
        PatternLayout::Flow => flow(s, area),
        PatternLayout::Voronoi | PatternLayout::Tiling => Vec::new(),
    }
}

/// Points at least a little apart, never on a lattice (Bridson's Poisson-disc sampling), in the
/// frame's box. The spacing may differ between the axes: wide shapes get wide gaps.
pub fn scatter(f: &Frame, [sx, sy]: [f64; 2], rng: &mut Rng) -> Vec<P> {
    // Worked out in units of the spacing; 0.89 apart fills to one point per unit square.
    const APART: f64 = 0.89;
    const CELL: f64 = APART / std::f64::consts::SQRT_2;
    let (lo, hi) = ((f.x.0 / sx - 1.0, f.y.0 / sy - 1.0), (f.x.1 / sx + 1.0, f.y.1 / sy + 1.0));
    let cell = |p: P| (((p.0 - lo.0) / CELL).floor() as i64, ((p.1 - lo.1) / CELL).floor() as i64);
    let first = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    let mut taken = HashMap::from([(cell(first), first)]);
    let (mut pts, mut open) = (vec![first], vec![first]);
    while !open.is_empty() && pts.len() < 12 * MAX_SHAPES {
        let i = rng.below(open.len());
        let from = open[i];
        let found = (0..24).find_map(|_| {
            let (a, r) = (rng.unit() * TAU, APART * (1.0 + 0.05 * rng.unit()));
            let p = (from.0 + r * a.cos(), from.1 + r * a.sin());
            let c = cell(p);
            let free = p.0 >= lo.0 && p.0 <= hi.0 && p.1 >= lo.1 && p.1 <= hi.1;
            (free && (-2..=2).all(|dy| (-2..=2).all(|dx| taken.get(&(c.0 + dx, c.1 + dy)).is_none_or(|q| dist(*q, p) >= APART)))).then_some((c, p))
        });
        match found {
            Some((c, p)) => {
                taken.insert(c, p);
                pts.push(p);
                open.push(p);
            }
            None => {
                open.swap_remove(i);
            }
        }
    }
    pts.into_iter().map(|p| (p.0 * sx, p.1 * sy)).collect()
}

/// Spots every `step` (about) along a line.
fn along(l: &[P], closed: bool, s: &PatternFill, row: i64, out: &mut Vec<Spot>) {
    let step = s.spacing[0];
    let mut pts = l.to_vec();
    if closed {
        pts.extend(l.first());
    }
    let mut run = vec![0.0];
    for w in pts.windows(2) {
        run.push(run[run.len() - 1] + dist(w[0], w[1]));
    }
    let whole = run[run.len() - 1];
    let at = |d: f64| -> P {
        let d = if closed { d.rem_euclid(whole.max(1e-9)) } else { d.clamp(0.0, whole) };
        let i = run.partition_point(|r| *r <= d).clamp(1, pts.len() - 1);
        let t = (d - run[i - 1]) / (run[i] - run[i - 1]).max(1e-12);
        (pts[i - 1].0 + (pts[i].0 - pts[i - 1].0) * t, pts[i - 1].1 + (pts[i].1 - pts[i - 1].1) * t)
    };
    if pts.len() < 2 || whole < step * 0.5 {
        return;
    }
    let n = if closed { (whole / step).round() } else { (whole / step).floor() }.max(1.0);
    let step = if closed { whole / n } else { step };
    let start = if closed { 0.0 } else { (whole - (n - 1.0) * step) / 2.0 };
    for i in 0..n as usize {
        let d = start + i as f64 * step;
        let (a, b) = (at(d - step * 0.2), at(d + step * 0.2));
        out.push(Spot { at: at(d), turn: (b.1 - a.1).atan2(b.0 - a.0).to_degrees(), kind: kind(s, row, i as i64) });
    }
}

/// Unit direction of the flow at `p`: slow waves from the seed, bent along lines and around points.
fn heading(s: &PatternFill, waves: &[[f64; 4]], p: P) -> P {
    let deg = s.angle + waves.iter().map(|w| w[3] * (p.0 * w[0] + p.1 * w[1] + w[2]).sin()).sum::<f64>();
    let mut v = turn((1.0, 0.0), deg);
    for c in &s.controls {
        let w = pull(c, p);
        let (dx, dy) = match c.kind {
            ControlKind::Point => (-(p.1 - c.a[1]), p.0 - c.a[0]),
            ControlKind::Line => (c.b[0] - c.a[0], c.b[1] - c.a[1]),
        };
        let l = dx.hypot(dy);
        if l > 1e-9 {
            let sign = if v.0 * dx + v.1 * dy < 0.0 { -1.0 } else { 1.0 };
            v = (v.0 * (1.0 - w) + sign * dx / l * w, v.1 * (1.0 - w) + sign * dy / l * w);
        }
    }
    let l = v.0.hypot(v.1);
    if l > 1e-9 { (v.0 / l, v.1 / l) } else { (1.0, 0.0) }
}

/// Evenly spaced stream lines (after Jobard and Lefer): each new line starts one row away from a
/// line already drawn and runs both ways until it leaves the area or crowds another.
fn flow(s: &PatternFill, area: &Area) -> Vec<Spot> {
    let [sx, sy] = s.spacing;
    let mut rng = Rng::new(s.seed);
    let long = (area.bounds.2 - area.bounds.0).min(area.bounds.3 - area.bounds.1).max(1e-9);
    let waves: Vec<[f64; 4]> = [(0.55, 30.0), (0.9, 16.0)]
        .into_iter()
        .map(|(per, deg)| {
            let (a, k) = (rng.unit() * TAU, TAU * per / long);
            [k * a.cos(), k * a.sin(), rng.unit() * TAU, deg]
        })
        .collect();
    let w = extent(s);
    // Rows stop where their shapes would cross the margin, or run past it to be cut there.
    let need = if s.edge == PatternEdge::Cut { -sx } else { s.margin + w[1] / 2.0 };
    let step = (sy * 0.25).min(sx * 0.5);
    let mut near: HashMap<(i64, i64), Vec<P>> = HashMap::new();
    let key = |p: P| ((p.0 / sy).floor() as i64, (p.1 / sy).floor() as i64);
    let crowded = |near: &HashMap<(i64, i64), Vec<P>>, p: P, least: f64| {
        let k = key(p);
        (-1..=1).any(|dy| (-1..=1).any(|dx| near.get(&(k.0 + dx, k.1 + dy)).is_some_and(|v| v.iter().any(|q| dist(*q, p) < least))))
    };
    let mut seeds: std::collections::VecDeque<P> = std::collections::VecDeque::from([area.middle()]);
    // Parts of the area no row leads to get their own start.
    let across = ((area.bounds.2 - area.bounds.0) / sy).ceil().min(200.0) as usize;
    let down = ((area.bounds.3 - area.bounds.1) / sy).ceil().min(200.0) as usize;
    let mut rest = (0..across * down).map(|i| (area.bounds.0 + ((i % across) as f64 + 0.5) * sy, area.bounds.1 + ((i / across) as f64 + 0.5) * sy));
    let (mut out, mut steps, mut row) = (Vec::new(), 0usize, 0);
    while let Some(seed) = seeds.pop_front().or_else(|| rest.next()) {
        if out.len() >= 2 * MAX_SHAPES || steps > 400_000 {
            break;
        }
        if !area.at_least(seed, need) || crowded(&near, seed, sy * 0.95) {
            continue;
        }
        let mut line = std::collections::VecDeque::from([seed]);
        for back in [false, true] {
            let mut p = seed;
            let mut v = heading(s, &waves, p);
            if back {
                v = (-v.0, -v.1);
            }
            let mut own: Vec<P> = Vec::new();
            loop {
                steps += 1;
                let align = |d: P, v: P| if d.0 * v.0 + d.1 * v.1 < 0.0 { (-d.0, -d.1) } else { d };
                let half = align(heading(s, &waves, (p.0 + v.0 * step / 2.0, p.1 + v.1 * step / 2.0)), v);
                let q = (p.0 + half.0 * step, p.1 + half.1 * step);
                // Coming back round to its own start.
                let looped = own.len() as f64 * step > sy * 2.0 && dist(q, seed) < sy * 0.9;
                if looped || !area.at_least(q, need) || crowded(&near, q, sy * 0.72) || steps > 400_000 {
                    break;
                }
                own.push(q);
                if back {
                    line.push_front(q)
                } else {
                    line.push_back(q)
                }
                (p, v) = (q, half);
            }
        }
        let line: Vec<P> = line.into();
        // A row too short for one shape still counts as tried.
        for (i, p) in line.iter().enumerate() {
            near.entry(key(*p)).or_default().push(*p);
            if i % 3 == 0 {
                let v = heading(s, &waves, *p);
                seeds.push_back((p.0 - v.1 * sy, p.1 + v.0 * sy));
                seeds.push_back((p.0 + v.1 * sy, p.1 - v.0 * sy));
            }
        }
        along(&line, false, s, row, &mut out);
        row += 1;
    }
    out
}
