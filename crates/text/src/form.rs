//! Text shapes: takes laid-out text off its straight line. A path form sets every letter on a line
//! (turned with it, or bent along it), a fill form stretches the text between the top and bottom of
//! an outline, and spots puff up or pinch in what is under them. Works on text-space points (x along
//! the baseline, y down); the text and its layout stay as they are.

use std::f64::consts::{PI, TAU};

use photocraft_doc::Path;
use photocraft_doc::text::TextWarp;
use photocraft_doc::text_form::{FormKind, FormSpot, MAX_SPOTS, TextForm};

use crate::layout::{PlacedGlyph, TextLayout};

type P = (f64, f64);

/// Points in a sampled line.
const FINE: usize = 720;
/// Columns of an outline to fill.
const COLUMNS: usize = 512;

fn dist(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn finite(v: f64, lo: f64, hi: f64, or: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { or }
}

/// Settings from a file or a script, brought into the range the math handles.
pub fn sane(f: &TextForm) -> TextForm {
    let mut f = f.clone();
    f.bend = finite(f.bend, -1.0, 1.0, 0.5);
    f.round = finite(f.round, 10.0, 1440.0, 300.0);
    f.start = finite(f.start, -3600.0, 3600.0, 0.0);
    f.waves = finite(f.waves, 0.25, 12.0, 1.0);
    f.lift = finite(f.lift, -10.0, 10.0, 0.0);
    f.spots.truncate(MAX_SPOTS);
    for s in &mut f.spots {
        s.at = s.at.map(|v| finite(v, -3.0, 3.0, 0.0));
        s.size = finite(s.size, 0.05, 50.0, 1.0);
        s.power = finite(s.power, -1.0, 1.0, 0.0);
    }
    f
}

/// A line walked by its length.
#[derive(Clone, Debug)]
struct Line {
    pts: Vec<P>,
    /// Length up to each point.
    run: Vec<f64>,
    closed: bool,
    /// Where the middle of the text stands.
    middle: f64,
}

impl Line {
    fn new(mut pts: Vec<P>, closed: bool) -> Option<Line> {
        pts.retain(|p| p.0.is_finite() && p.1.is_finite());
        pts.dedup_by(|a, b| dist(*a, *b) < 1e-9);
        if closed && pts.len() > 2 {
            pts.push(pts[0]);
        }
        let mut run = vec![0.0];
        for w in pts.windows(2) {
            run.push(run[run.len() - 1] + dist(w[0], w[1]));
        }
        (pts.len() > 1 && run[run.len() - 1] > 1e-6).then_some(Line { pts, run, closed, middle: 0.0 })
    }

    fn length(&self) -> f64 {
        self.run.last().copied().unwrap_or(0.0)
    }

    /// Point and direction `s` along. Past the ends of an open line it goes on straight.
    fn at(&self, s: f64) -> (P, P) {
        let whole = self.length();
        let s = if self.closed { s.rem_euclid(whole) } else { s };
        let last = self.pts.len() - 1;
        let i = self.run.partition_point(|r| *r <= s).clamp(1, last);
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let seg = (self.run[i] - self.run[i - 1]).max(1e-12);
        let t = (s - self.run[i - 1]) / seg;
        let dir = |i: usize| -> P {
            let (a, b) = (self.pts[i - 1], self.pts[i]);
            let l = dist(a, b).max(1e-12);
            ((b.0 - a.0) / l, (b.1 - a.1) / l)
        };
        let here = dir(i);
        // Directions blend into the neighbours', so a sampled curve turns letters smoothly; at a
        // real corner they don't.
        let toward = |j: Option<usize>, w: f64| -> P {
            let Some(d) = j.map(dir).filter(|d| d.0 * here.0 + d.1 * here.1 > 0.9) else { return here };
            (lerp(here.0, d.0, w), lerp(here.1, d.1, w))
        };
        let next = if i < last { Some(i + 1) } else { self.closed.then_some(1) };
        let prev = if i > 1 { Some(i - 1) } else { self.closed.then_some(last) };
        let c = t.clamp(0.0, 1.0);
        let d = if c > 0.5 { toward(next, c - 0.5) } else { toward(prev, 0.5 - c) };
        let l = d.0.hypot(d.1).max(1e-12);
        ((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), (d.0 / l, d.1 / l))
    }

    fn reversed(mut self) -> Line {
        let whole = self.length();
        self.pts.reverse();
        self.run = self.run.iter().rev().map(|r| whole - r).collect();
        self.middle = whole - self.middle;
        self
    }
}

#[derive(Clone, Debug)]
enum Way {
    Straight,
    Along {
        line: Line,
        mid: f64,
        base: f64,
        lift: f64,
        bend_letters: bool,
        upright: bool,
    },
    /// Top and bottom of the outline in columns from `x0` to `x1`; `from` is the text's own box.
    Into {
        from: [f64; 4],
        x0: f64,
        x1: f64,
        columns: Vec<(f64, f64)>,
        amount: f64,
    },
}

/// A form made ready for one layout.
#[derive(Clone, Debug)]
pub struct Form {
    way: Way,
    /// Middle, radius and power of each spot, in text space.
    spots: Vec<(P, f64, f64)>,
    segment: f64,
    /// The box of the text without its spots.
    pub frame: [f64; 4],
}

impl Form {
    /// Prepares `form` for `layout`; `warp` is applied before it. `None` when it changes nothing.
    /// Vertical type keeps its columns.
    pub fn new(layout: &TextLayout, warp: Option<&TextWarp>, form: &TextForm) -> Option<Form> {
        if form.is_plain() || layout.vertical {
            return None;
        }
        let f = sane(form);
        let b = layout.bounds()?.map(f64::from);
        let first = layout.lines.first()?;
        let high = f64::from(first.ascent + first.descent).max(1e-3);
        let bent = crate::render::layout_warp(layout, warp);
        let ink =
            |w: Option<&crate::warp::Warp>| crate::render::text_bounds(layout, w).filter(|b| b.iter().all(|v| v.is_finite()) && b[2] > b[0] && b[3] > b[1]);
        let way = if f.kind.is_path() {
            let (wide, mid, base) = ((b[2] - b[0]).max(high * 0.25), (b[0] + b[2]) / 2.0, f64::from(first.baseline));
            let line = line(&f, wide, high, (mid, base))?;
            Way::Along { line, mid, base, lift: f.lift * high, bend_letters: f.bend_letters, upright: f.upright }
        } else if f.kind.is_fill() {
            fill(&f, ink(bent.as_ref())?)?
        } else {
            Way::Straight
        };
        let mut form = Form { way, spots: Vec::new(), segment: high / 24.0, frame: b };
        if !f.spots.is_empty() {
            let whole = crate::warp::Warp::with_form(bent.clone(), form.clone());
            form.frame = ink(Some(&whole))?;
            let [x0, y0, x1, y1] = form.frame;
            let place = |s: &FormSpot| ((lerp(x0, x1, s.at[0] / 2.0 + 0.5), lerp(y0, y1, s.at[1] / 2.0 + 0.5)), s.size * high, s.power);
            form.spots = f.spots.iter().map(place).collect();
        }
        Some(form)
    }

    pub fn max_segment(&self) -> f64 {
        self.segment
    }

    /// The middle of a glyph's letter along the baseline, when letters turn as a whole.
    pub fn letter(&self, layout: &TextLayout, g: &PlacedGlyph) -> Option<f64> {
        if !matches!(self.way, Way::Along { bend_letters: false, .. }) {
            return None;
        }
        let line = (0..layout.lines.len()).min_by(|a, b| {
            let d = |i: &usize| (layout.lines[*i].baseline - g.y).abs();
            d(a).total_cmp(&d(b))
        })?;
        // Clusters can come in any order in mixed directions: the one holding the pen, else the nearest.
        let off = |c: &crate::layout::ClusterInfo| {
            let (a, b) = (c.x.min(c.x + c.advance), c.x.max(c.x + c.advance));
            (a - g.x).max(g.x - b + 0.01).max(0.0)
        };
        let c = layout.clusters.iter().filter(|c| c.line == line).min_by(|a, b| off(a).total_cmp(&off(b)))?;
        Some(f64::from(c.x + c.advance / 2.0))
    }

    /// Maps a point; `letter` is its letter's middle from [`Form::letter`].
    pub fn apply(&self, letter: Option<f64>, x: f64, y: f64) -> P {
        let mut p = match &self.way {
            Way::Straight => (x, y),
            Way::Along { line, mid, base, lift, upright, .. } => {
                let u = letter.unwrap_or(x);
                let (at, mut t) = line.at(line.middle + u - mid);
                if *upright {
                    t = (1.0, 0.0);
                }
                let (along, down) = (x - u, y - base - lift);
                (at.0 + t.0 * along - t.1 * down, at.1 + t.1 * along + t.0 * down)
            }
            Way::Into { from: [x0, y0, x1, y1], x0: to0, x1: to1, columns, amount } => {
                let (fx, fy) = ((x - x0) / (x1 - x0), (y - y0) / (y1 - y0));
                let c = fx.clamp(0.0, 1.0) * (columns.len() - 1) as f64;
                let i = (c as usize).min(columns.len() - 2);
                let t = c - i as f64;
                let (top, bottom) = (lerp(columns[i].0, columns[i + 1].0, t), lerp(columns[i].1, columns[i + 1].1, t));
                let to = (lerp(*to0, *to1, fx), lerp(top, bottom, fy));
                (lerp(x, to.0, *amount), lerp(y, to.1, *amount))
            }
        };
        for &(c, r, power) in &self.spots {
            let d = dist(p, c);
            if d < r && d > 1e-9 {
                let t = d / r;
                // Stays put at the rim, never folds over: the slope is positive for any power.
                let k = if power > 0.0 { 2.2 * power } else { 0.85 * power };
                let out = 1.0 + k * (1.0 - t).powi(2);
                p = (c.0 + (p.0 - c.0) * out, c.1 + (p.1 - c.1) * out);
            }
        }
        p
    }
}

fn heart(n: usize) -> Vec<P> {
    // Starts in the notch and goes clockwise as seen.
    (0..n)
        .map(|i| {
            let t = TAU * i as f64 / n as f64;
            (t.sin().powi(3) / 2.0, -(13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos()) / 32.0)
        })
        .collect()
}

/// A square of side 1 with round corners, clockwise from the middle of its top.
fn soft_square(n: usize) -> Vec<P> {
    const R: f64 = 0.16;
    let mut v = vec![(0.0, -0.5)];
    for (cx, cy, from) in [(0.5 - R, R - 0.5, -90.0), (0.5 - R, 0.5 - R, 0.0), (R - 0.5, 0.5 - R, 90.0), (R - 0.5, R - 0.5, 180.0f64)] {
        for i in 0..=n / 4 {
            let a = (from + 90.0 * i as f64 / (n / 4) as f64).to_radians();
            v.push((cx + R * a.cos(), cy + R * a.sin()));
        }
    }
    v
}

/// The outline of a fill about 0,0, one unit wide, y down.
fn outline(kind: FormKind) -> Vec<P> {
    let round = |h: f64| (0..360).map(|i| (f64::from(i).to_radians().sin() / 2.0, -f64::from(i).to_radians().cos() / 2.0 * h)).collect::<Vec<P>>();
    match kind {
        FormKind::FillOval => round(0.6),
        FormKind::FillHeart => heart(360),
        FormKind::FillDiamond => vec![(0.0, -0.4), (0.5, 0.0), (0.0, 0.4), (-0.5, 0.0)],
        FormKind::FillHexagon => vec![(-0.28, -0.36), (0.28, -0.36), (0.5, 0.0), (0.28, 0.36), (-0.28, 0.36), (-0.5, 0.0)],
        FormKind::FillShield => {
            let mut v = vec![(-0.5, -0.5), (0.0, -0.56), (0.5, -0.5), (0.5, -0.05)];
            let side = |t: f64| (0.5 * (1.0 - t * t), -0.05 + 0.7 * t);
            v.extend((1..=24).map(|i| side(f64::from(i) / 24.0)));
            v.extend((0..24).rev().map(|i| side(f64::from(i) / 24.0)).map(|p| (-p.0, p.1)));
            v
        }
        FormKind::FillBanner => {
            let curve = |x: f64| 0.12 * (4.0 * x * x - 1.0) + 0.06;
            let xs: Vec<f64> = (0..=48).map(|i| f64::from(i) / 48.0 - 0.5).collect();
            xs.iter().map(|x| (*x, curve(*x) - 0.13)).chain(xs.iter().rev().map(|x| (*x, curve(*x) + 0.13))).collect()
        }
        FormKind::FillStar => (0..10)
            .map(|i| {
                let (a, r) = (PI * f64::from(i) / 5.0, if i % 2 == 0 { 0.5 } else { 0.27 });
                (r * a.sin(), -r * a.cos())
            })
            .collect(),
        _ => round(1.0),
    }
}

/// The subpath with the largest box of a drawn path, as points.
fn own(p: &Path) -> Option<(Vec<P>, bool)> {
    let flat = |s: &photocraft_doc::Subpath| {
        let n = s.knots.len();
        let mut v: Vec<P> = Vec::new();
        for i in 0..if s.closed { n } else { n.saturating_sub(1) } {
            let (a, b) = (&s.knots[i], &s.knots[(i + 1) % n]);
            let [p0, p1, p2, p3] = [a.anchor, a.out_ctrl, b.in_ctrl, b.anchor];
            for j in 0..24 {
                let (t, u) = (f64::from(j) / 24.0, 1.0 - f64::from(j) / 24.0);
                let (c0, c1, c2, c3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                v.push((c0 * p0.x + c1 * p1.x + c2 * p2.x + c3 * p3.x, c0 * p0.y + c1 * p1.y + c2 * p2.y + c3 * p3.y));
            }
        }
        if !s.closed {
            v.extend(s.knots.last().map(|k| (k.anchor.x, k.anchor.y)));
        }
        v
    };
    let size = |v: &[P]| box_of(v).map_or(0.0, |b| (b[2] - b[0]).hypot(b[3] - b[1]));
    p.subpaths.iter().filter(|s| s.knots.len() > 1).map(|s| (flat(s), s.closed)).max_by(|a, b| size(&a.0).total_cmp(&size(&b.0)))
}

fn box_of(v: &[P]) -> Option<[f64; 4]> {
    v.iter().fold(None, |b: Option<[f64; 4]>, p| Some(b.map_or([p.0, p.1, p.0, p.1], |b| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])))
}

/// The line text `wide` long and `high` high follows. Built-in ones have their top at `top`, so the
/// text stays about where it was typed.
fn line(f: &TextForm, wide: f64, high: f64, top: P) -> Option<Line> {
    let moved = |v: Vec<P>| -> Vec<P> { v.into_iter().map(|p| (p.0 + top.0, p.1 + top.1)).collect() };
    // Open lines run on past the text, so that its ends keep turning when it is moved along.
    let spread = |g: &dyn Fn(f64) -> f64| -> Vec<P> {
        (0..=FINE)
            .map(|i| {
                let x = (i as f64 / FINE as f64 * 3.0 - 1.5) * wide;
                (x, g(x))
            })
            .collect()
    };
    let centred = |v: Vec<P>| {
        let mut l = Line::new(moved(v), false)?;
        l.middle = l.length() / 2.0 + f.start / 360.0 * wide;
        Some(l)
    };
    let around = |v: Vec<P>| {
        let l = Line::new(v.clone(), true)?;
        let k = wide * 360.0 / f.round.min(360.0) / l.length();
        let y = v.first().map_or(0.0, |p| p.1);
        let mut l = Line::new(moved(v.into_iter().map(|p| (p.0 * k, (p.1 - y) * k)).collect()), true)?;
        l.middle = f.start / 360.0 * l.length();
        Some(if f.inside { l.reversed() } else { l })
    };
    match f.kind {
        FormKind::Arch => {
            let turn = f.bend.abs() * 330.0f64.to_radians();
            if turn < 0.01 {
                return centred(spread(&|_| 0.0));
            }
            let (r, sign) = (wide / turn, f.bend.signum());
            let a = |i: usize| (i as f64 / FINE as f64 - 0.5) * TAU;
            let mut l = Line::new(moved((0..=FINE).map(|i| (r * a(i).sin(), sign * r * (1.0 - a(i).cos()))).collect()), false)?;
            l.middle = l.length() / 2.0 + f.start.to_radians() * r;
            Some(l)
        }
        FormKind::Circle => around((0..FINE).map(|i| i as f64 / FINE as f64 * TAU).map(|a| (a.sin() / 2.0, -a.cos() / 2.0)).collect()),
        FormKind::HeartLine => around(heart(FINE)),
        FormKind::SquareLine => around(soft_square(FINE)),
        FormKind::Wave => {
            let (k, up) = (TAU * f.waves / wide, f.bend * 0.3 * wide / f.waves.max(1.0));
            centred(spread(&|x| -up * (k * x).sin()))
        }
        FormKind::SCurve => centred(spread(&|x| -f.bend * 0.4 * wide * (PI * (x / wide).clamp(-0.5, 0.5)).sin())),
        FormKind::Slope => {
            let t = (f.bend * 60.0).to_radians().tan();
            centred(spread(&|x| -t * x))
        }
        FormKind::Spiral => {
            // Turns stay a line's height apart; the outer end is where the text starts.
            let turns = (f.round / 360.0).max(0.75) * TAU;
            let grow = high * 1.15 / TAU;
            let inner = ((wide - grow * turns * turns / 2.0) / turns).max(high * 0.5);
            let at = |a: f64| {
                let r = inner + grow * (turns - a);
                let a = a + f.start.to_radians();
                (r * a.sin(), -r * a.cos())
            };
            let n = FINE * 2;
            let v: Vec<P> = (0..=n).map(|i| at(turns * i as f64 / n as f64)).collect();
            let v: Vec<P> = v.into_iter().map(|p| (p.0, p.1 + inner + grow * turns)).collect();
            let mut l = Line::new(moved(v), false)?;
            // Text shorter than the spiral starts at its outer end.
            l.middle = (wide / 2.0).min(l.length() / 2.0);
            Some(l)
        }
        FormKind::MyLine => {
            let (v, closed) = own(f.line.as_ref()?)?;
            let area: f64 = v.iter().zip(v.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - a.1 * b.0).sum();
            let mut l = Line::new(v, closed)?;
            if closed {
                // Clockwise as seen: letters stand outside.
                if area < 0.0 {
                    l = l.reversed();
                }
                let high = (0..l.pts.len()).min_by(|a, b| l.pts[*a].1.total_cmp(&l.pts[*b].1))?;
                l.middle = l.run[high] + f.start / 360.0 * l.length();
            } else {
                l.middle = l.length() / 2.0 + f.start / 360.0 * l.length();
            }
            Some(if f.inside { l.reversed() } else { l })
        }
        _ => None,
    }
}

/// Stretches text with the box `from` into the outline.
fn fill(f: &TextForm, from: [f64; 4]) -> Option<Way> {
    let (pts, b) = if f.kind == FormKind::MyShape {
        let (v, _) = own(f.line.as_ref()?)?;
        let b = box_of(&v)?;
        (v, b)
    } else {
        // As wide as the text, about its middle.
        let (w, c) = (from[2] - from[0], ((from[0] + from[2]) / 2.0, (from[1] + from[3]) / 2.0));
        let v: Vec<P> = outline(f.kind).into_iter().map(|p| (c.0 + p.0 * w, c.1 + p.1 * w)).collect();
        let b = box_of(&v)?;
        (v, b)
    };
    let wide = b[2] - b[0];
    if !(wide > 1e-6 && b[3] - b[1] > 1e-6) {
        return None;
    }
    // A little in from the ends, where a point would leave the outer letters no height.
    let (x0, x1) = (b[0] + wide * 0.035, b[2] - wide * 0.035);
    let columns = (0..=COLUMNS)
        .map(|i| {
            let x = lerp(x0, x1, i as f64 / COLUMNS as f64);
            let cut =
                pts.iter().zip(pts.iter().cycle().skip(1)).filter(|(a, b)| (a.0 <= x) != (b.0 <= x)).map(|(a, b)| lerp(a.1, b.1, (x - a.0) / (b.0 - a.0)));
            cut.fold(None, |r: Option<(f64, f64)>, y| Some(r.map_or((y, y), |r| (r.0.min(y), r.1.max(y)))))
                .unwrap_or(((b[1] + b[3]) / 2.0, (b[1] + b[3]) / 2.0))
        })
        .collect();
    Some(Way::Into { from, x0, x1, columns, amount: f.bend.abs() })
}

/// A ready-made look: a warp, a form, or neither.
pub struct Style {
    pub name: &'static str,
    pub group: &'static str,
    /// Warp style and bend.
    pub warp: Option<(&'static str, f32)>,
    pub form: TextForm,
}

pub const GROUPS: [&str; 3] = ["Path", "Bend", "Fill"];

/// The looks offered, by group. My Line and My Shape need the user's own path.
pub fn styles() -> Vec<Style> {
    let form = |kind| TextForm { kind, ..Default::default() };
    let path = |name, form| Style { name, group: GROUPS[0], warp: None, form };
    let bend = |name, style, value| Style { name, group: GROUPS[1], warp: Some((style, value)), form: TextForm::default() };
    let fill = |name, kind| Style { name, group: GROUPS[2], warp: None, form: TextForm { bend: 1.0, ..form(kind) } };
    vec![
        path("Straight", form(FormKind::Straight)),
        path("Arch", TextForm { bend: 0.4, ..form(FormKind::Arch) }),
        path("Smile", TextForm { bend: -0.4, ..form(FormKind::Arch) }),
        path("Circle", form(FormKind::Circle)),
        path("Badge Bottom", TextForm { round: 150.0, start: 180.0, inside: true, ..form(FormKind::Circle) }),
        path("Wave", form(FormKind::Wave)),
        path("S-Curve", form(FormKind::SCurve)),
        path("Spiral", TextForm { round: 600.0, ..form(FormKind::Spiral) }),
        path("Slope", TextForm { bend: 0.35, ..form(FormKind::Slope) }),
        path("Stairs", TextForm { bend: 0.5, upright: true, ..form(FormKind::Slope) }),
        path("Heart Line", form(FormKind::HeartLine)),
        path("Square Line", form(FormKind::SquareLine)),
        path("My Line", form(FormKind::MyLine)),
        bend("Arc", "arc", 50.0),
        bend("Arc Top", "arcUpper", 60.0),
        bend("Arc Bottom", "arcLower", 60.0),
        bend("Bridge", "arch", 60.0),
        bend("Bulge", "bulge", 70.0),
        bend("Inflate", "inflate", 80.0),
        bend("Pinch", "squeeze", 60.0),
        bend("Fisheye", "fisheye", 80.0),
        bend("Flag", "flag", 60.0),
        bend("Wavy", "wave", 60.0),
        bend("Fish", "fish", 60.0),
        bend("Rise", "rise", 60.0),
        bend("Shell Top", "shellUpper", 60.0),
        bend("Shell Bottom", "shellLower", 60.0),
        bend("Twist", "twist", 60.0),
        fill("Fill Circle", FormKind::FillCircle),
        fill("Fill Oval", FormKind::FillOval),
        fill("Fill Heart", FormKind::FillHeart),
        fill("Fill Diamond", FormKind::FillDiamond),
        fill("Fill Shield", FormKind::FillShield),
        fill("Fill Hexagon", FormKind::FillHexagon),
        fill("Fill Banner", FormKind::FillBanner),
        fill("Fill Star", FormKind::FillStar),
        fill("My Shape", FormKind::MyShape),
    ]
}

#[cfg(test)]
#[path = "form_tests.rs"]
mod tests;
