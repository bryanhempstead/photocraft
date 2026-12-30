//! Sewing and draping: the flat panels become triangles, the seams join them, and the cloth falls
//! over a body that is never drawn.

use std::collections::HashMap;

use crate::cut::{ARM, Fit, Kind, Piece, SHOULDER, length, pieces};
use crate::math::*;
use crate::mesh::{Garment, Panel, Vertex};

/// Size of a triangle, cm: the drape is worked out at this, and drawn twice as fine.
const STEP: f32 = 1.45;

/// A garment, sewn and draped. The same cut always gives the same folds.
pub fn garment(kind: Kind, fit: Fit) -> Option<Garment> {
    let pieces = pieces(kind, fit);
    let mut sewn = sew(kind.label(), &pieces)?;
    fall(&mut sewn, kind);
    let mut g = sewn.finer();
    patches(&mut g);
    if kind == Kind::Tote {
        let top = g.verts.iter().map(|v| v.p[1]).fold(f32::MIN, f32::max);
        g.verts.iter_mut().for_each(|v| v.p[1] -= top);
    }
    g.finish()
}

/// Pockets lie on top of the front they are sewn to, never in it.
fn patches(g: &mut Garment) {
    let Some(k) = g.find("Pocket") else { return };
    g.normals();
    let front: Vec<Vertex> = g.verts.iter().filter(|v| v.panel == 0).copied().collect();
    let sewn: std::collections::HashSet<u32> = front.iter().map(|v| v.knot).collect();
    for v in g.verts.iter_mut().filter(|v| v.panel as usize == k) {
        if let Some(f) = front.iter().min_by(|a, b| dist2(a.uv, v.uv).total_cmp(&dist2(b.uv, v.uv))) {
            let least = if sewn.contains(&v.knot) { 0.12 } else { 0.45 };
            let d = dot(sub(v.p, f.p), f.n);
            v.p = add(v.p, mul(f.n, (least - d).max(0.0)));
        }
    }
}

/// `n + 1` places evenly along a line.
fn spread(p: &[V2], n: usize) -> Vec<V2> {
    let all = length(p);
    let (mut out, mut i, mut gone) = (Vec::with_capacity(n + 1), 0, 0.0);
    for k in 0..=n {
        let want = all * k as f32 / n as f32;
        while i + 2 < p.len() && gone + dist2(p[i], p[i + 1]) < want {
            gone += dist2(p[i], p[i + 1]);
            i += 1;
        }
        let l = dist2(p[i], p[i + 1]).max(1e-6);
        let t = ((want - gone) / l).clamp(0.0, 1.0);
        out.push([lerp(p[i][0], p[i + 1][0], t), lerp(p[i][1], p[i + 1][1], t)]);
    }
    out
}

struct Knots(Vec<u32>);
impl Knots {
    fn top(&mut self, mut a: u32) -> u32 {
        while self.0[a as usize] != a {
            self.0[a as usize] = self.0[self.0[a as usize] as usize];
            a = self.0[a as usize];
        }
        a
    }
    fn tie(&mut self, a: u32, b: u32) {
        let (a, b) = (self.top(a), self.top(b));
        self.0[a.max(b) as usize] = a.min(b);
    }
}

fn sew(name: &str, pieces: &[Piece]) -> Option<Garment> {
    // Both sides of a seam get the same number of stitches.
    let mut count: HashMap<&str, usize> = HashMap::new();
    let stitches = |l: f32| ((l / STEP).round() as usize).max(1);
    for e in pieces.iter().flat_map(|p| &p.edges) {
        if let Some(s) = &e.seam {
            let c = count.entry(s).or_default();
            *c = (*c).max(stitches(length(&e.pts)));
        }
    }
    let mut g = Garment { name: name.into(), ..Default::default() };
    let mut ends: HashMap<&str, Vec<Vec<u32>>> = HashMap::new();
    let mut on: Vec<(V2, u32)> = Vec::new();
    // Patches sewn onto the first panel come last in the list but shape its triangles.
    let patch: Vec<V2> = pieces
        .iter()
        .flat_map(|p| &p.edges)
        .filter(|e| e.seam.as_deref().is_some_and(|s| s.starts_with("on ")))
        .flat_map(|e| spread(&e.pts, stitches(length(&e.pts))))
        .collect();
    for (k, piece) in pieces.iter().enumerate() {
        let first = g.verts.len() as u32;
        let (mut outline, mut runs): (Vec<V2>, Vec<(usize, usize)>) = (Vec::new(), Vec::new());
        for e in &piece.edges {
            let n = e.seam.as_deref().and_then(|s| count.get(s).copied()).unwrap_or_else(|| stitches(length(&e.pts)));
            runs.push((outline.len(), n));
            outline.extend(&spread(&e.pts, n)[..n]);
        }
        let total = outline.len();
        for (e, (from, n)) in piece.edges.iter().zip(&runs) {
            if let Some(s) = &e.seam {
                let ids: Vec<u32> = (0..=*n).map(|i| first + ((from + i) % total) as u32).collect();
                if s.starts_with("on ") {
                    on.extend(ids.iter().map(|i| (outline[(*i - first) as usize], *i)));
                } else {
                    ends.entry(s).or_default().push(ids);
                }
            }
        }
        let (pts, tris) = triangles(&outline, if k == 0 { &patch } else { &[] });
        g.verts.extend(pts.iter().map(|uv| Vertex { p: piece.stand.at(*uv), uv: *uv, panel: k as u32, ..Default::default() }));
        g.tris.extend(tris.iter().map(|t| t.map(|i| i + first)));
        g.panels.push(Panel { name: piece.name.clone(), rib: piece.rib, ..Default::default() });
    }
    let mut knots = Knots((0..g.verts.len() as u32).collect());
    for v in ends.values() {
        if let [a, b] = v.as_slice() {
            a.iter().zip(b.iter().rev()).for_each(|(a, b)| knots.tie(*a, *b));
        }
    }
    for (uv, i) in on {
        if let Some(j) = g.verts.iter().position(|v| v.panel == 0 && dist2(v.uv, uv) < 1e-3) {
            knots.tie(i, j as u32);
        }
    }
    for i in 0..g.verts.len() {
        g.verts[i].knot = knots.top(i as u32);
    }
    Some(g)
}

/// Even triangles inside an outline that runs counterclockwise; `fixed` places get a corner too.
fn triangles(outline: &[V2], fixed: &[V2]) -> (Vec<V2>, Vec<[u32; 3]>) {
    let mut pts = outline.to_vec();
    for f in fixed {
        if !pts.iter().any(|p| dist2(*p, *f) < 1e-3) {
            pts.push(*f);
        }
    }
    let held = pts.len();
    let (lo, hi) = pts.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(l, h), p| ([l[0].min(p[0]), l[1].min(p[1])], [h[0].max(p[0]), h[1].max(p[1])]));
    let row = STEP * 0.866;
    let (nx, ny) = (((hi[0] - lo[0]) / STEP) as i32 + 1, ((hi[1] - lo[1]) / row) as i32 + 1);
    let mid = (lo[0] + hi[0]) / 2.0;
    for j in 0..=ny {
        for i in -nx..=nx {
            // A little unevenness keeps folds from following the grid.
            let j2 = |k: i32| (hash(i * 2 + k, j) - 0.5) * STEP * 0.3;
            let p = [mid + (i as f32 + (j % 2) as f32 * 0.5) * STEP + j2(0), lo[1] + j as f32 * row + j2(1)];
            let edge = outline.iter().zip(outline.iter().cycle().skip(1)).map(|(a, b)| segment(p, *a, *b)).fold(f32::MAX, f32::min);
            if edge > STEP * 0.6 && inside(outline, p) && !pts[outline.len()..held].iter().any(|q| dist2(*q, p) < STEP * 0.6) {
                pts.push(p);
            }
        }
    }
    let tris = delaunay(&pts).into_iter().filter(|t| {
        let [a, b, c] = t.map(|i| pts[i as usize]);
        area2(a, b, c) > 1e-4 && inside(outline, [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0])
    });
    (pts.clone(), tris.collect())
}

pub(crate) fn inside(l: &[V2], p: V2) -> bool {
    let mut odd = false;
    for (a, b) in l.iter().zip(l.iter().cycle().skip(1)) {
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
    }
    odd
}

/// Delaunay triangles, by adding one point after another.
fn delaunay(pts: &[V2]) -> Vec<[u32; 3]> {
    type T = ([u32; 3], [f64; 3]);
    let n = pts.len();
    let at = |i: u32| -> [f64; 2] {
        match i as usize {
            i if i < n => pts[i].map(f64::from),
            i if i == n => [-1e5, -1e5],
            i if i == n + 1 => [1e5, -1e5],
            _ => [0.0, 1e5],
        }
    };
    // With the circle through its corners: middle and squared radius.
    let made = |t: [u32; 3]| -> T {
        let [a, b, c] = t.map(at);
        let (b, c) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
        let d = 2.0 * (b[0] * c[1] - b[1] * c[0]);
        if d.abs() < 1e-12 {
            return (t, [0.0, 0.0, f64::MAX]);
        }
        let (l, m) = (b[0] * b[0] + b[1] * b[1], c[0] * c[0] + c[1] * c[1]);
        let (x, y) = ((c[1] * l - b[1] * m) / d, (b[0] * m - c[0] * l) / d);
        (t, [a[0] + x, a[1] + y, x * x + y * y])
    };
    let mut tris: Vec<T> = vec![made([n as u32, n as u32 + 1, n as u32 + 2])];
    let mut rim: Vec<(u32, u32)> = Vec::new();
    for i in 0..n as u32 {
        let p = at(i);
        rim.clear();
        tris.retain(|(t, c)| {
            let hit = (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) < c[2] - 1e-9;
            if hit {
                rim.extend([(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]);
            }
            !hit
        });
        // Edges between two removed triangles come twice, once each way.
        let edges: Vec<(u32, u32)> = rim.iter().copied().filter(|e| !rim.contains(&(e.1, e.0))).collect();
        tris.extend(edges.into_iter().map(|(a, b)| made([a, b, i])));
    }
    tris.into_iter().map(|t| t.0).filter(|t| t.iter().all(|i| (*i as usize) < n)).collect()
}

/// How far outside the body a place is, in cells that are looked up quickly.
struct Body {
    lo: V3,
    n: [usize; 3],
    d: Vec<f32>,
}

const CELL: f32 = 1.5;

fn soft_min(a: f32, b: f32, k: f32) -> f32 {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    lerp(b, a, h) - k * h * (1.0 - h)
}

fn bone(p: V3, a: V3, b: V3, ra: f32, rb: f32) -> f32 {
    let (d, q) = (sub(b, a), sub(p, a));
    let t = (dot(q, d) / dot(d, d)).clamp(0.0, 1.0);
    len(sub(q, mul(d, t))) - lerp(ra, rb, t)
}

fn body(p: V3) -> f32 {
    // Height, half width and half depth; 0 is where the shoulder meets the neck.
    const ROWS: [[f32; 4]; 8] = [
        [-6.0, 14.5, 9.0, -0.5],
        [-16.0, 17.0, 11.6, 0.0],
        [-24.0, 17.2, 12.2, 0.4],
        [-42.0, 15.4, 10.6, 0.0],
        [-58.0, 17.2, 12.0, -0.6],
        [-68.0, 17.8, 12.6, -0.8],
        [-90.0, 16.5, 11.0, 0.0],
        [-140.0, 15.0, 10.0, 0.0],
    ];
    let y = p[1].clamp(-140.0, -6.0);
    let i = ROWS.iter().rposition(|r| r[0] >= y).unwrap_or(0).min(ROWS.len() - 2);
    let t = smooth(ROWS[i][0], ROWS[i + 1][0], y);
    let [_, a, b, z] = std::array::from_fn(|k| lerp(ROWS[i][k], ROWS[i + 1][k], t));
    let r = (p[0] / a).hypot((p[2] - z) / b);
    let torso = ((r - 1.0) * a.min(b)).max(p[1] + 5.0);
    let x = p[0].abs();
    let q = [x, p[1], p[2]];
    let neck = bone(q, [0.0, -4.0, -1.0], [0.0, 16.0, 1.5], 6.4, 5.6);
    let shoulder = bone(q, [4.0, -5.0, -1.5], [16.0, -7.8, -1.0], 5.6, 5.4);
    let hand = |l: f32, z: f32| [SHOULDER[0] + ARM[0] * l, SHOULDER[1] + ARM[1] * l, z];
    let arm = bone(q, hand(0.0, -1.0), hand(29.0, -1.5), 5.6, 4.3).min(bone(q, hand(29.0, -1.5), hand(62.0, 2.5), 4.3, 2.9));
    soft_min(soft_min(torso, shoulder, 5.0), soft_min(neck, arm, 1.0), 3.0)
}

impl Body {
    fn new(f: impl Fn(V3) -> f32) -> Body {
        let lo = [-75.0, -130.0, -30.0];
        let n = [101, 108, 41];
        let mut d = Vec::with_capacity(n[0] * n[1] * n[2]);
        for z in 0..n[2] {
            for y in 0..n[1] {
                for x in 0..n[0] {
                    d.push(f([lo[0] + x as f32 * CELL, lo[1] + y as f32 * CELL, lo[2] + z as f32 * CELL]));
                }
            }
        }
        Body { lo, n, d }
    }
    /// The distance and which way is out.
    fn near(&self, p: V3) -> (f32, V3) {
        let g = [0, 1, 2].map(|k| ((p[k] - self.lo[k]) / CELL).clamp(0.0, self.n[k] as f32 - 1.001));
        let i = g.map(|v| v as usize);
        let f = [0, 1, 2].map(|k| g[k] - i[k] as f32);
        let at = |x: usize, y: usize, z: usize| self.d[((i[2] + z) * self.n[1] + i[1] + y) * self.n[0] + i[0] + x];
        let c = |y: usize, z: usize| (lerp(at(0, y, z), at(1, y, z), f[0]), at(1, y, z) - at(0, y, z));
        let (a, b, d, e) = (c(0, 0), c(1, 0), c(0, 1), c(1, 1));
        let (lo, hi) = (lerp(a.0, b.0, f[1]), lerp(d.0, e.0, f[1]));
        let dx = lerp(lerp(a.1, b.1, f[1]), lerp(d.1, e.1, f[1]), f[2]);
        let dy = lerp(b.0 - a.0, e.0 - d.0, f[2]);
        (lerp(lo, hi, f[2]), unit([dx, dy, hi - lo]))
    }
}

struct Tie {
    a: u32,
    b: u32,
    rest: f32,
    /// How easily it gives.
    soft: f32,
}

/// Lets the sewn cloth fall and come to rest.
fn fall(g: &mut Garment, kind: Kind) {
    const FRAMES: usize = 150;
    const STEPS: usize = 12;
    let n = g.verts.len();
    // One point per knot.
    let (mut p, mut c) = (vec![[0.0f32; 3]; n], vec![0u32; n]);
    for v in &g.verts {
        let k = v.knot as usize;
        p[k] = add(p[k], v.p);
        c[k] += 1;
    }
    for (p, c) in p.iter_mut().zip(&c) {
        *p = mul(*p, 1.0 / (*c).max(1) as f32);
    }
    let live: Vec<usize> = (0..n).filter(|i| c[*i] > 0).collect();
    let ties = ties(g);
    let bag = kind == Kind::Tote;
    // A bag hangs from the middle of its straps and is a little full.
    let pins: Vec<usize> = if bag {
        let l = g.panels.iter().zip(0u32..).filter(|(p, _)| p.name.ends_with("Strap")).map(|(_, i)| i).collect::<Vec<_>>();
        let top = g.verts.iter().filter(|v| l.contains(&v.panel)).map(|v| v.uv[1]).fold(0.0, f32::max);
        g.verts.iter().filter(|v| l.contains(&v.panel) && (v.uv[1] - top / 2.0).abs() < STEP * 0.8).map(|v| v.knot as usize).collect()
    } else {
        Vec::new()
    };
    let full = |p: V3| {
        let k = smooth(-3.0, -22.0, p[1]) * smooth(-90.0, -30.0, p[1]).max(0.3);
        ((p[0] / 15.0).hypot(p[2] / (0.4 + 4.6 * k)) - 1.0) * (0.4 + 4.6 * k)
    };
    let body = if bag { Body::new(full) } else { Body::new(body) };
    let dt = 1.0 / 60.0 / STEPS as f32;
    let (mut was, mut v) = (p.clone(), vec![[0.0f32; 3]; n]);
    let start = p.clone();
    // Neighbours on the mesh may touch; everything else keeps its distance.
    let mut kin: Vec<Vec<u32>> = vec![Vec::new(); n];
    for t in &ties {
        kin[t.a as usize].push(t.b);
        kin[t.b as usize].push(t.a);
    }
    let thick = STEP * 0.62;
    let mut close: Vec<(u32, u32)> = Vec::new();
    for frame in 0..FRAMES {
        // The seams pull together first, then the cloth gets its weight, then it calms down.
        let pull = -981.0 * smooth(0.0, 25.0, frame as f32);
        let keep = if frame < 25 {
            0.9
        } else if frame > FRAMES - 30 {
            0.96
        } else {
            0.996f32
        };
        if frame >= 12 && frame % 2 == 0 {
            close = pairs(&p, &live, thick * 1.6, &kin);
        }
        for _ in 0..STEPS {
            for &i in &live {
                was[i] = p[i];
                v[i][1] += pull * dt;
                let s = len(v[i]);
                let slow = keep * if s > 400.0 { 400.0 / s } else { 1.0 };
                v[i] = mul(v[i], slow);
                p[i] = add(p[i], mul(v[i], dt));
            }
            for &i in &pins {
                p[i] = start[i];
            }
            for t in &ties {
                let (a, b) = (t.a as usize, t.b as usize);
                let d = sub(p[b], p[a]);
                let l = len(d).max(1e-5);
                let k = mul(d, 0.5 * (l - t.rest) / l / (1.0 + t.soft));
                p[a] = add(p[a], k);
                p[b] = sub(p[b], k);
            }
            for &(a, b) in &close {
                let (a, b) = (a as usize, b as usize);
                let d = sub(p[b], p[a]);
                let l = len(d);
                if l < thick && l > 1e-5 {
                    let k = mul(d, 0.25 * (l - thick) / l);
                    p[a] = add(p[a], k);
                    p[b] = sub(p[b], k);
                }
            }
            for &i in &live {
                let (d, out) = body.near(p[i]);
                if d < 0.4 {
                    p[i] = add(p[i], mul(out, 0.4 - d));
                    // It drags along the skin.
                    let m = sub(p[i], was[i]);
                    let along = sub(m, mul(out, dot(m, out)));
                    p[i] = sub(p[i], mul(along, 0.35));
                }
                v[i] = mul(sub(p[i], was[i]), 1.0 / dt);
            }
        }
    }
    for v in &mut g.verts {
        v.p = p[v.knot as usize];
    }
}

/// Points nearer than `r` that are not neighbours on the cloth.
fn pairs(p: &[V3], live: &[usize], r: f32, kin: &[Vec<u32>]) -> Vec<(u32, u32)> {
    let cell = |q: V3| q.map(|v| (v / r).floor() as i32);
    let mut cells: HashMap<[i32; 3], Vec<u32>> = HashMap::with_capacity(live.len());
    for &i in live {
        cells.entry(cell(p[i])).or_default().push(i as u32);
    }
    let mut out = Vec::new();
    for &i in live {
        let c = cell(p[i]);
        for k in 0..27 {
            let at = [c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1];
            for &j in cells.get(&at).into_iter().flatten() {
                if (j as usize) > i && len(sub(p[i], p[j as usize])) < r && !kin[i].contains(&j) {
                    out.push((i as u32, j));
                }
            }
        }
    }
    out
}

/// What holds the cloth in shape: every edge keeps its length, and the two triangles at an edge
/// want to lie flat.
/// The two ends of an edge as seen from a triangle beside it, and that triangle's third corner.
type Hinge = (u32, u32, u32);

fn ties(g: &Garment) -> Vec<Tie> {
    let knot = |i: u32| g.verts[i as usize].knot;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut hinge: HashMap<(u32, u32), Vec<Hinge>> = HashMap::new();
    for t in &g.tris {
        for i in 0..3 {
            let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
            if seen.insert((a.min(b), a.max(b))) {
                let rib = g.panels[g.verts[a as usize].panel as usize].rib;
                let rest = dist2(g.verts[a as usize].uv, g.verts[b as usize].uv);
                out.push(Tie { a: knot(a), b: knot(b), rest, soft: if rib { 0.5 } else { 0.12 } });
            }
            let (ka, kb) = (knot(a), knot(b));
            if ka < kb { hinge.entry((ka, kb)).or_default().push((a, b, c)) } else { hinge.entry((kb, ka)).or_default().push((b, a, c)) }
        }
    }
    let mut hinges: Vec<_> = hinge.into_iter().collect();
    hinges.sort_unstable_by_key(|h| h.0);
    for (_, h) in hinges {
        for w in h.windows(2) {
            // Both far corners measured from the shared edge, one on each side of it.
            let far = |(a, b, c): (u32, u32, u32)| {
                let [a, b, c] = [a, b, c].map(|i| g.verts[i as usize].uv);
                let (e, q) = (sub2(b, a), sub2(c, a));
                let l = len2(e).max(1e-6);
                [(q[0] * e[0] + q[1] * e[1]) / l, (area2(a, b, c) / l).abs()]
            };
            let (x, y) = (far(w[0]), far(w[1]));
            let (c, d) = (knot(w[0].2), knot(w[1].2));
            if c != d {
                out.push(Tie { a: c, b: d, rest: (x[0] - y[0]).hypot(x[1] + y[1]), soft: 14.0 });
            }
        }
    }
    out
}
