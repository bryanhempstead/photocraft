//! A garment's mesh and everything worked out from it: which corners are sewn together, how far
//! each is from a seam or a hem, how much light reaches it, and how artwork goes over a seam.

use std::collections::{HashMap, HashSet};

use crate::math::*;

/// Most corners in one garment.
pub const MAX_VERTS: usize = 1_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub p: V3,
    pub n: V3,
    /// Its place on the panel, cm, y up, seen from the outside.
    pub uv: V2,
    pub panel: u32,
    /// Corners with the same number are sewn together.
    pub knot: u32,
    /// Distance along the cloth to the nearest seam and the nearest open edge, cm (at most [`FAR`]).
    pub seam: f32,
    pub hem: f32,
    /// How much light gets to its outside and its inside, 0..1.
    pub open: [f32; 2],
}

pub const FAR: f32 = 6.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    pub name: String,
    /// Knit ribbing: neck, cuffs, hem.
    pub rib: bool,
    /// Its edge, as closed loops (the first is the outer one), and whether each piece is sewn.
    pub loops: Vec<Vec<(V2, bool)>>,
    pub lo: V2,
    pub hi: V2,
}

/// Turn, then move: a spot on one panel as a spot on another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub c: f32,
    pub s: f32,
    pub by: V2,
}

impl Slide {
    pub const STAY: Slide = Slide { c: 1.0, s: 0.0, by: [0.0; 2] };
    pub fn apply(&self, p: V2) -> V2 {
        [self.c * p[0] - self.s * p[1] + self.by[0], self.s * p[0] + self.c * p[1] + self.by[1]]
    }
    /// First `self`, then `next`.
    pub fn then(&self, next: &Slide) -> Slide {
        Slide { c: next.c * self.c - next.s * self.s, s: next.s * self.c + next.c * self.s, by: next.apply(self.by) }
    }
    /// The turn and move that lays `from` on `to` best.
    fn fit(pairs: &[(V2, V2)]) -> Option<Slide> {
        let n = pairs.len() as f32;
        let mid = |k: usize, w: fn(&(V2, V2)) -> V2| pairs.iter().map(|p| w(p)[k]).sum::<f32>() / n;
        let (a, b) = ([mid(0, |p| p.0), mid(1, |p| p.0)], [mid(0, |p| p.1), mid(1, |p| p.1)]);
        let (mut c, mut s) = (0.0, 0.0);
        for (p, q) in pairs {
            let (p, q) = (sub2(*p, a), sub2(*q, b));
            c += p[0] * q[0] + p[1] * q[1];
            s += p[0] * q[1] - p[1] * q[0];
        }
        let l = c.hypot(s);
        if pairs.len() < 2 || l < 1e-6 {
            return None;
        }
        let (c, s) = (c / l, s / l);
        Some(Slide { c, s, by: [b[0] - c * a[0] + s * a[1], b[1] - s * a[0] - c * a[1]] })
    }
}

/// A run of cloth sewn to another: corresponding places on both sides.
#[derive(Clone, Debug)]
pub struct Seam {
    pub from: usize,
    pub to: usize,
    pub along: Vec<(V2, V2)>,
}

#[derive(Clone, Debug, Default)]
pub struct Garment {
    pub name: String,
    pub panels: Vec<Panel>,
    pub verts: Vec<Vertex>,
    pub tris: Vec<[u32; 3]>,
    /// Every seam from both of its sides.
    pub seams: Vec<Seam>,
    pub lo: V3,
    pub hi: V3,
}

impl Garment {
    /// Works out everything but positions, places and knots. Triangles with corners that do not
    /// exist, or on two panels at once, are dropped. `None` when nothing is left.
    pub fn finish(mut self) -> Option<Garment> {
        let n = self.verts.len();
        if n > MAX_VERTS || self.verts.iter().any(|v| v.p.iter().chain(&v.uv).any(|c| !c.is_finite() || c.abs() > 1e6)) {
            return None;
        }
        let (panels, verts) = (self.panels.len(), &self.verts);
        self.tris.retain(|t| {
            let v = |i: usize| verts.get(t[i] as usize).map(|v| v.panel);
            t[0] != t[1] && t[1] != t[2] && t[0] != t[2] && v(0).is_some_and(|p| (p as usize) < panels && v(1) == Some(p) && v(2) == Some(p))
        });
        if self.tris.is_empty() {
            return None;
        }
        self.normals();
        self.edges();
        self.light();
        let used = |k: usize, f: fn(f32, f32) -> f32, s: f32| self.tris.iter().flatten().map(|i| self.verts[*i as usize].p[k]).fold(s, f);
        self.lo = [0, 1, 2].map(|k| used(k, f32::min, f32::MAX));
        self.hi = [0, 1, 2].map(|k| used(k, f32::max, f32::MIN));
        Some(self)
    }

    /// Smooth normals, over seams too.
    pub(crate) fn normals(&mut self) {
        let mut sum: HashMap<u32, V3> = HashMap::with_capacity(self.verts.len());
        for t in &self.tris {
            let v = t.map(|i| self.verts[i as usize]);
            let f = cross(sub(v[1].p, v[0].p), sub(v[2].p, v[0].p));
            for (i, c) in v.iter().enumerate() {
                // By the angle at the corner, so long thin triangles don't pull.
                let (a, b) = (unit(sub(v[(i + 1) % 3].p, c.p)), unit(sub(v[(i + 2) % 3].p, c.p)));
                let w = dot(a, b).clamp(-1.0, 1.0).acos();
                let s = sum.entry(c.knot).or_default();
                *s = add(*s, mul(unit(f), w));
            }
        }
        for v in &mut self.verts {
            v.n = sum.get(&v.knot).map_or([0.0, 0.0, 1.0], |n| unit(*n));
        }
    }

    /// Outlines, seams and the distances to them.
    fn edges(&mut self) {
        // An edge of cloth is used by one triangle of its panel; it is sewn when other triangles
        // share its knots.
        let mut own: HashMap<(u32, u32), u32> = HashMap::new();
        let mut all: HashMap<(u32, u32), u32> = HashMap::new();
        let key = |a: u32, b: u32| (a.min(b), a.max(b));
        for t in &self.tris {
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                *own.entry(key(a, b)).or_default() += 1;
                *all.entry(key(self.verts[a as usize].knot, self.verts[b as usize].knot)).or_default() += 1;
            }
        }
        let mut next: Vec<HashMap<u32, (u32, bool)>> = vec![HashMap::new(); self.panels.len()];
        let mut pieces: Vec<Vec<(V2, V2, bool)>> = vec![Vec::new(); self.panels.len()];
        for t in &self.tris {
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                if own.get(&key(a, b)) != Some(&1) {
                    continue;
                }
                let (va, vb) = (self.verts[a as usize], self.verts[b as usize]);
                let sewn = all.get(&key(va.knot, vb.knot)).is_some_and(|n| *n > 1);
                let p = va.panel as usize;
                next[p].insert(a, (b, sewn));
                pieces[p].push((va.uv, vb.uv, sewn));
            }
        }
        for (p, panel) in self.panels.iter_mut().enumerate() {
            let mut left = next[p].clone();
            let mut starts: Vec<u32> = left.keys().copied().collect();
            starts.sort_unstable();
            panel.loops.clear();
            for s in starts {
                let (mut at, mut l) = (s, Vec::new());
                while let Some((to, sewn)) = left.remove(&at) {
                    l.push((self.verts[at as usize].uv, sewn));
                    at = to;
                }
                if l.len() > 2 {
                    panel.loops.push(l);
                }
            }
            let size = |l: &[(V2, bool)]| l.iter().zip(l.iter().cycle().skip(1)).map(|(a, b)| a.0[0] * b.0[1] - a.0[1] * b.0[0]).sum::<f32>().abs();
            panel.loops.sort_by(|a, b| size(b).total_cmp(&size(a)));
            let pts = || panel.loops.iter().flatten().map(|q| q.0);
            panel.lo = [0, 1].map(|k| pts().map(|q| q[k]).fold(f32::MAX, f32::min));
            panel.hi = [0, 1].map(|k| pts().map(|q| q[k]).fold(f32::MIN, f32::max));
            if panel.loops.is_empty() {
                (panel.lo, panel.hi) = ([0.0; 2], [0.0; 2]);
            }
        }
        let grids: Vec<Grid> = pieces.iter().map(|p| Grid::new(p)).collect();
        crate::each_chunk(&mut self.verts, 1024, |_, c| {
            for v in c {
                (v.seam, v.hem) = grids.get(v.panel as usize).map_or((FAR, FAR), |g| g.near(v.uv));
            }
        });
        self.seams = seams(&self.verts, &next);
    }

    /// Light from all around that reaches each corner, by looking at the garment from many sides.
    fn light(&mut self) {
        const SIDE: usize = 224;
        const LOOKS: usize = 40;
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in &self.verts {
            for k in 0..3 {
                (lo[k], hi[k]) = (lo[k].min(v.p[k]), hi[k].max(v.p[k]));
            }
        }
        let mid = mul(add(lo, hi), 0.5);
        let r = (len(sub(hi, lo)) * 0.5).max(1e-3);
        let mut maps: Vec<(V3, V3, V3, Vec<f32>)> = (0..LOOKS)
            .map(|i| {
                // Evenly over the sphere.
                let y = 1.0 - 2.0 * (i as f32 + 0.5) / LOOKS as f32;
                let (s, a) = ((1.0 - y * y).sqrt(), i as f32 * 2.399_963);
                let d = [s * a.cos(), y, s * a.sin()];
                let u = unit(cross(d, if y.abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
                (d, u, cross(d, u), Vec::new())
            })
            .collect();
        let (verts, tris) = (&self.verts, &self.tris);
        let k = SIDE as f32 / (2.0 * r);
        crate::each_chunk(&mut maps, 1, |_, m| {
            for (d, u, w, z) in m {
                *z = vec![f32::MIN; SIDE * SIDE];
                for t in tris {
                    let q = t.map(|i| {
                        let p = sub(verts[i as usize].p, mid);
                        [(dot(p, *u) + r) * k, (dot(p, *w) + r) * k, dot(p, *d)]
                    });
                    crate::render::cover(&q, SIDE, 0..SIDE, |i, b| {
                        let h = q[0][2] * b[0] + q[1][2] * b[1] + q[2][2] * b[2];
                        z[i] = z[i].max(h);
                    });
                }
            }
        });
        let gap = 1.6 / k;
        let light = |p: V3, n: V3| {
            let p = add(p, mul(n, gap));
            let (mut got, mut most) = (0.0, 0.0);
            for (d, u, w, z) in &maps {
                // More comes from above than from the floor.
                let c = dot(n, *d).max(0.0) * (0.65 + 0.35 * d[1]);
                if c <= 0.0 {
                    continue;
                }
                let q = sub(p, mid);
                let (x, y) = (((dot(q, *u) + r) * k) as i32, ((dot(q, *w) + r) * k) as i32);
                let i = y.clamp(0, SIDE as i32 - 1) as usize * SIDE + x.clamp(0, SIDE as i32 - 1) as usize;
                most += c;
                if z[i] <= dot(q, *d) + gap {
                    got += c;
                }
            }
            if most > 0.0 { got / most } else { 1.0 }
        };
        let mut open = vec![[0.0f32; 2]; verts.len()];
        crate::each_chunk(&mut open, 512, |c, out| {
            for (i, o) in out.iter_mut().enumerate() {
                let v = &verts[c * 512 + i];
                *o = [light(v.p, v.n), light(v.p, mul(v.n, -1.0))];
            }
        });
        // Corners sewn together agree, and neighbours a little: single looks leave speckles.
        for _ in 0..2 {
            let mut sum: HashMap<u32, ([f32; 2], f32)> = HashMap::with_capacity(verts.len());
            for t in tris {
                let m = [0, 1].map(|k| t.iter().map(|i| open[*i as usize][k]).sum::<f32>() / 3.0);
                for i in t {
                    let s = sum.entry(verts[*i as usize].knot).or_default();
                    s.0 = [s.0[0] + m[0], s.0[1] + m[1]];
                    s.1 += 1.0;
                }
            }
            for (o, v) in open.iter_mut().zip(verts) {
                if let Some((s, n)) = sum.get(&v.knot) {
                    *o = [s[0] / n, s[1] / n];
                }
            }
        }
        for (v, o) in self.verts.iter_mut().zip(open) {
            v.open = o;
        }
    }

    pub fn find(&self, panel: &str) -> Option<usize> {
        self.panels.iter().position(|p| p.name.eq_ignore_ascii_case(panel))
    }

    /// Where artwork shows that covers the places on `panel` for which `on` holds: its own panel, and
    /// every panel it gets to over seams, up to two seams away. The shortest way wins: a sleeve
    /// reached from the front does not get the artwork again by way of the back.
    pub fn slides(&self, panel: usize, on: impl Fn(V2) -> bool) -> Vec<(usize, Slide)> {
        let mut out = vec![(panel, Slide::STAY)];
        let mut step = 0..1;
        for round in 0..2 {
            let reached = step.end;
            for i in step.clone() {
                let (p, here) = out[i];
                for s in self.seams.iter().filter(|s| s.from == p) {
                    // Only a seam the artwork really crosses, looked at between its stitches too.
                    let crossed: Vec<V2> = s
                        .along
                        .windows(2)
                        .flat_map(|w| [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| [0, 1].map(|k| w[0].0[k] + (w[1].0[k] - w[0].0[k]) * t)))
                        .filter(|a| on(here.apply(*a)))
                        .collect();
                    if crossed.is_empty() {
                        continue;
                    }
                    let n = crossed.len() as f32;
                    let mid = [0, 1].map(|k| crossed.iter().map(|q| q[k]).sum::<f32>() / n);
                    let far = crossed.iter().map(|q| dist2(*q, mid)).fold(0.0, f32::max) + 3.0;
                    // Laid together where the artwork crosses: a curved seam opens up further away.
                    let near: Vec<(V2, V2)> = s.along.iter().filter(|(a, _)| dist2(*a, mid) < far).map(|(a, b)| (*b, *a)).collect();
                    let near = if near.len() < 2 { s.along.iter().map(|(a, b)| (*b, *a)).collect() } else { near };
                    let Some(slide) = Slide::fit(&near).map(|s| s.then(&here)) else { continue };
                    let known = |(q, t): &(usize, Slide)| *q == s.to && dist2(t.apply(self.panels[s.to].lo), slide.apply(self.panels[s.to].lo)) < 3.0;
                    let detour = round > 0 && out[..reached].iter().any(|(q, _)| *q == s.to);
                    if out.len() < 24 && !detour && !out.iter().any(known) {
                        out.push((s.to, slide));
                    }
                }
            }
            step = step.end..out.len();
        }
        out
    }

    /// Splits every triangle in four, rounding the faces a little: the drape is worked out coarser
    /// than it is drawn.
    pub fn finer(mut self) -> Garment {
        self.normals();
        let mut made: HashMap<(u32, u32), u32> = HashMap::new();
        let mut knots: HashMap<(u32, u32), u32> = HashMap::new();
        let mut free = self.verts.iter().map(|v| v.knot).max().unwrap_or(0) + 1;
        let mut tris = Vec::with_capacity(self.tris.len() * 4);
        for t in &self.tris {
            let mut m = [0u32; 3];
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                m[i] = *made.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let (va, vb) = (self.verts[a as usize], self.verts[b as usize]);
                    let mid = mix3(va.p, vb.p, 0.5);
                    // Where the middle lies on the planes the cloth has at both ends.
                    let on = |v: &Vertex| sub(mid, mul(v.n, dot(sub(mid, v.p), v.n)));
                    let p = mix3(mid, mix3(on(&va), on(&vb), 0.5), 0.75);
                    let k = (va.knot.min(vb.knot), va.knot.max(vb.knot));
                    let knot = *knots.entry(k).or_insert_with(|| {
                        free += 1;
                        free - 1
                    });
                    self.verts.push(Vertex { p, uv: [(va.uv[0] + vb.uv[0]) / 2.0, (va.uv[1] + vb.uv[1]) / 2.0], panel: va.panel, knot, ..Default::default() });
                    (self.verts.len() - 1) as u32
                });
            }
            tris.extend([[t[0], m[0], m[2]], [m[0], t[1], m[1]], [m[2], m[1], t[2]], [m[0], m[1], m[2]]]);
        }
        self.tris = tris;
        self
    }
}

type Cells = HashMap<(i32, i32), Vec<(V2, V2, bool)>>;

/// Edge pieces of a panel in cells, to find the nearest quickly.
struct Grid {
    cells: Cells,
}

impl Grid {
    fn new(pieces: &[(V2, V2, bool)]) -> Grid {
        let mut cells: Cells = HashMap::new();
        for p in pieces {
            let c = |k: usize, f: fn(f32, f32) -> f32| (f(p.0[k], p.1[k]) / FAR).floor() as i32;
            // A model's huge triangle would touch millions of cells.
            for y in c(1, f32::min)..=c(1, f32::max).min(c(1, f32::min).saturating_add(64)) {
                for x in c(0, f32::min)..=c(0, f32::max).min(c(0, f32::min).saturating_add(64)) {
                    cells.entry((x, y)).or_default().push(*p);
                }
            }
        }
        Grid { cells }
    }

    /// Distance to a seam and to an open edge.
    fn near(&self, p: V2) -> (f32, f32) {
        let (x, y) = ((p[0] / FAR).floor() as i32, (p[1] / FAR).floor() as i32);
        let (mut seam, mut hem) = (FAR, FAR);
        for dy in -1..=1 {
            for dx in -1..=1 {
                for (a, b, sewn) in self.cells.get(&(x.wrapping_add(dx), y.wrapping_add(dy))).into_iter().flatten() {
                    let d = segment(p, *a, *b);
                    if *sewn { seam = seam.min(d) } else { hem = hem.min(d) }
                }
            }
        }
        (seam, hem)
    }
}

/// Runs of sewn edge pieces, each with the panel on its other side.
fn seams(verts: &[Vertex], next: &[HashMap<u32, (u32, bool)>]) -> Vec<Seam> {
    // The edge pieces lying at each pair of knots.
    let mut at: HashMap<(u32, u32), Vec<(u32, u32)>> = HashMap::new();
    let key = |a: u32, b: u32| {
        let (a, b) = (verts[a as usize].knot, verts[b as usize].knot);
        (a.min(b), a.max(b))
    };
    for m in next {
        for (a, (b, sewn)) in m {
            if *sewn {
                at.entry(key(*a, *b)).or_default().push((*a, *b));
            }
        }
    }
    let other = |a: u32, b: u32| -> Option<(u32, u32)> {
        // The far side runs the other way, so its corners are swapped to match.
        at.get(&key(a, b))?
            .iter()
            .copied()
            .filter(|e| *e != (a, b))
            .min()
            .map(|(c, d)| if verts[c as usize].knot == verts[a as usize].knot { (c, d) } else { (d, c) })
    };
    let mut out = Vec::new();
    for (p, m) in next.iter().enumerate() {
        let before: HashMap<u32, u32> = m.iter().map(|(a, (b, _))| (*b, *a)).collect();
        let mut done: HashSet<u32> = HashSet::new();
        let mut starts: Vec<u32> = m.keys().copied().collect();
        starts.sort_unstable();
        // A piece goes on from the one before when both sides do.
        let far = |a: u32| m.get(&a).filter(|n| n.1).and_then(|n| other(a, n.0));
        let goes_on = |a: u32, b: u32| {
            let straight = |a: u32, b: u32, c: Option<&(u32, bool)>| {
                let at = |i: u32| verts[i as usize].uv;
                let (p, q) = (sub2(at(b), at(a)), sub2(at(c.map_or(b, |c| c.0)), at(b)));
                p[0] * q[0] + p[1] * q[1] > 0.7 * len2(p) * len2(q)
            };
            matches!((far(a), far(b)), (Some(x), Some(y)) if x.1 == y.0) && straight(a, b, m.get(&b))
        };
        for s in starts {
            if done.contains(&s) || far(s).is_none() {
                continue;
            }
            let mut first = s;
            while let Some(b) = before.get(&first).copied().filter(|b| goes_on(*b, first) && *b != s) {
                first = b;
            }
            let (mut a, mut along, mut to) = (first, Vec::new(), p);
            while let (Some((b, _)), Some((c, d))) = (m.get(&a).copied(), far(a)) {
                if !done.insert(a) {
                    break;
                }
                to = verts[c as usize].panel as usize;
                along.push((verts[a as usize].uv, verts[c as usize].uv));
                if !goes_on(a, b) {
                    along.push((verts[b as usize].uv, verts[d as usize].uv));
                    break;
                }
                a = b;
            }
            if along.len() > 1 {
                out.push(Seam { from: p, to, along });
            }
        }
    }
    out
}
