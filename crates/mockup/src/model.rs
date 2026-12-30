//! A person's own 3D model as a garment: read (OBJ, STL), cut into panels along its sharp folds
//! or its own texture map, and every panel laid flat. Cuts and joins can be made by hand.

use std::collections::{BinaryHeap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::math::*;
use crate::mesh::{Garment, MAX_VERTS, Panel, Vertex};

/// A model as read: places joined into one where they meet.
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub p: Vec<V3>,
    pub tris: Vec<[u32; 3]>,
    /// The model's own flat map, per triangle corner.
    map: Vec<[V2; 3]>,
    pub names: Vec<String>,
    /// Which name each triangle belongs to.
    group: Vec<u32>,
}

/// How the model is cut up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Cutting {
    /// How tall it is, cm.
    pub height: f32,
    /// The model stands on its z axis.
    pub z_up: bool,
    /// Half turns around its height, degrees.
    pub turn: f32,
    /// Folds sharper than this many degrees are cut.
    pub fold: f32,
    /// Uses the model's own flat map when it has one.
    pub map: bool,
    /// Edges cut and joined by hand.
    pub cuts: Vec<[u32; 2]>,
    pub joins: Vec<[u32; 2]>,
}

impl Default for Cutting {
    fn default() -> Self {
        Cutting { height: 70.0, z_up: false, turn: 0.0, fold: 45.0, map: true, cuts: Vec::new(), joins: Vec::new() }
    }
}

fn key(a: u32, b: u32) -> [u32; 2] {
    [a.min(b), a.max(b)]
}

/// Places in one spot become one.
#[derive(Default)]
struct Weld {
    at: HashMap<[u32; 3], u32>,
    p: Vec<V3>,
}

impl Weld {
    fn add(&mut self, p: V3) -> u32 {
        let n = self.p.len() as u32;
        // 0.0 and -0.0 are the same place.
        let i = *self.at.entry(p.map(|v| (v + 0.0).to_bits())).or_insert(n);
        if i == n {
            self.p.push(p);
        }
        i
    }
}

pub fn read(name: &str, bytes: &[u8]) -> Option<Model> {
    let m = if name.to_lowercase().ends_with(".stl") { stl(bytes) } else { obj(&String::from_utf8_lossy(bytes)) }?;
    let fine = !m.tris.is_empty() && m.tris.len() <= MAX_VERTS / 2 && m.p.iter().flatten().all(|v| v.is_finite() && v.abs() < 1e9);
    fine.then_some(m)
}

fn stl(b: &[u8]) -> Option<Model> {
    let mut w = Weld::default();
    let mut tris = Vec::new();
    let count = b.get(80..84).and_then(|n| n.try_into().ok()).map_or(0, |n| u32::from_le_bytes(n) as usize);
    if count > 0 && count.checked_mul(50).is_some_and(|n| b.len() >= 84 + n) {
        for f in b[84..].as_chunks::<50>().0.iter().take(count) {
            let n = |i: usize| f32::from_le_bytes([f[i], f[i + 1], f[i + 2], f[i + 3]]);
            tris.push([0, 1, 2].map(|c| w.add([0, 1, 2].map(|k| n(12 + c * 12 + k * 4)))));
        }
    } else {
        let text = String::from_utf8_lossy(b);
        let mut c = Vec::new();
        for l in text.lines() {
            if let Some(r) = l.trim().strip_prefix("vertex") {
                let v: Vec<f32> = r.split_whitespace().filter_map(|v| v.parse().ok()).collect();
                c.push(w.add([*v.first()?, *v.get(1)?, *v.get(2)?]));
                if c.len() == 3 {
                    tris.push([c[0], c[1], c[2]]);
                    c.clear();
                }
            }
        }
    }
    tris.retain(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
    let group = vec![0; tris.len()];
    Some(Model { p: w.p, tris, group, names: vec![String::new()], ..Default::default() })
}

fn obj(text: &str) -> Option<Model> {
    let (mut w, mut ids, mut vt) = (Weld::default(), Vec::new(), Vec::new());
    let mut m = Model { names: vec![String::new()], ..Default::default() };
    let mut now = 0;
    for l in text.lines() {
        let mut it = l.split_whitespace();
        let word = it.next().unwrap_or("");
        match word {
            "v" => {
                let v: Vec<f32> = it.take(3).filter_map(|v| v.parse().ok()).collect();
                ids.push(w.add([*v.first()?, *v.get(1)?, *v.get(2)?]));
            }
            "vt" => {
                let v: Vec<f32> = it.take(2).filter_map(|v| v.parse().ok()).collect();
                vt.push([*v.first()?, v.get(1).copied().unwrap_or(0.0)]);
            }
            "o" | "g" => {
                let n = it.collect::<Vec<_>>().join(" ");
                now = m.names.iter().position(|q| *q == n).unwrap_or_else(|| {
                    m.names.push(n);
                    m.names.len() - 1
                }) as u32;
            }
            "f" => {
                // Counted from 1, or back from the last with a minus.
                let at = |s: Option<&str>, n: usize| -> Option<usize> {
                    let i: i64 = s?.parse().ok()?;
                    let i = if i < 0 { n as i64 + i } else { i - 1 };
                    (i >= 0 && (i as usize) < n).then_some(i as usize)
                };
                let c: Vec<(u32, Option<V2>)> = it
                    .filter_map(|c| {
                        let mut p = c.split('/');
                        Some((ids[at(p.next(), ids.len())?], at(p.next(), vt.len()).map(|i| vt[i])))
                    })
                    .collect();
                for i in 1..c.len().saturating_sub(1) {
                    let t = [c[0], c[i], c[i + 1]];
                    if t[0].0 != t[1].0 && t[1].0 != t[2].0 && t[0].0 != t[2].0 {
                        m.tris.push(t.map(|c| c.0));
                        m.group.push(now);
                        if let [Some(a), Some(b), Some(d)] = t.map(|c| c.1) {
                            m.map.push([a, b, d]);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    m.p = w.p;
    if m.map.len() != m.tris.len() {
        m.map.clear();
    }
    Some(m)
}

/// Things joined into groups.
struct Union(Vec<u32>);
impl Union {
    fn new(n: usize) -> Union {
        Union((0..n as u32).collect())
    }
    fn top(&mut self, mut a: usize) -> usize {
        while self.0[a] as usize != a {
            self.0[a] = self.0[self.0[a] as usize];
            a = self.0[a] as usize;
        }
        a
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.top(a), self.top(b));
        self.0[a.max(b)] = a.min(b) as u32;
    }
}

impl Model {
    pub fn has_map(&self) -> bool {
        !self.map.is_empty()
    }

    /// Which triangles, and which of their sides, meet at every edge.
    fn edges(&self) -> HashMap<[u32; 2], Vec<(u32, u8)>> {
        let mut e: HashMap<[u32; 2], Vec<(u32, u8)>> = HashMap::with_capacity(self.tris.len() * 3 / 2);
        for (i, t) in self.tris.iter().enumerate() {
            for k in 0..3 {
                e.entry(key(t[k], t[(k + 1) % 3])).or_default().push((i as u32, k as u8));
            }
        }
        e
    }

    /// The shortest way along the model's edges.
    pub fn way(&self, from: u32, to: u32) -> Vec<[u32; 2]> {
        let mut next: Vec<Vec<u32>> = vec![Vec::new(); self.p.len()];
        for t in &self.tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                next[a as usize].push(b);
                next[b as usize].push(a);
            }
        }
        if from as usize >= next.len() || to as usize >= next.len() {
            return Vec::new();
        }
        let mut far = vec![f32::MAX; next.len()];
        let mut back = vec![u32::MAX; next.len()];
        let mut open = BinaryHeap::from([(std::cmp::Reverse(0u64), from)]);
        far[from as usize] = 0.0;
        let one = len(sub(self.p[to as usize], self.p[from as usize])).max(1e-9);
        while let Some((_, a)) = open.pop() {
            if a == to {
                break;
            }
            for &b in &next[a as usize] {
                let d = far[a as usize] + len(sub(self.p[b as usize], self.p[a as usize]));
                if d < far[b as usize] {
                    far[b as usize] = d;
                    back[b as usize] = a;
                    open.push((std::cmp::Reverse((f64::from(d / one) * 1e9) as u64), b));
                }
            }
        }
        let (mut out, mut at) = (Vec::new(), to);
        while at != from && back[at as usize] != u32::MAX {
            out.push(key(at, back[at as usize]));
            at = back[at as usize];
        }
        out
    }

    /// Cut into panels and laid flat.
    pub fn garment(&self, name: &str, cut: &Cutting) -> Option<Garment> {
        let mut m = self.clone();
        m.stand(cut);
        let edges = m.edges();
        let mut order: Vec<[u32; 2]> = edges.keys().copied().collect();
        order.sort_unstable();
        let own = cut.map && m.has_map();
        let normal: Vec<V3> = m.tris.iter().map(|t| cross(sub(m.p[t[1] as usize], m.p[t[0] as usize]), sub(m.p[t[2] as usize], m.p[t[0] as usize]))).collect();
        let area: Vec<f32> = normal.iter().map(|n| len(*n) / 2.0).collect();
        let cuts: HashSet<[u32; 2]> = cut.cuts.iter().map(|e| key(e[0], e[1])).collect();
        let sharp = cut.fold.clamp(5.0, 180.0).to_radians().cos();
        let faces = m.tris.len();
        // Triangles stay together over edges that are not cut.
        let kept: Vec<Joined> = order
            .iter()
            .filter(|e| !cuts.contains(*e))
            .filter_map(|e| match edges[e].as_slice() {
                [a, b] if m.group[a.0 as usize] == m.group[b.0 as usize] => Some((*e, *a, *b)),
                _ => None,
            })
            .collect();
        let whole = |a: &(u32, u8), b: &(u32, u8)| {
            if own {
                // On the map the edge lies in the same place from both sides.
                let at = |x: &(u32, u8), far: usize| m.map[x.0 as usize][(x.1 as usize + far) % 3];
                return dist2(at(a, 0), at(b, 1)) < 1e-5 && dist2(at(a, 1), at(b, 0)) < 1e-5;
            }
            dot(unit(normal[a.0 as usize]), unit(normal[b.0 as usize])) > sharp
        };
        let mut u = Union::new(faces);
        for (_, a, b) in kept.iter().filter(|(_, a, b)| whole(a, b)) {
            u.join(a.0 as usize, b.0 as usize);
        }
        // Panels that bend too far round to lie flat become a front and a back.
        let mut label: Vec<u32> = (0..faces).map(|i| u.top(i) as u32 * 2).collect();
        if !own {
            let mut mean: HashMap<u32, V3> = HashMap::new();
            for (l, n) in label.iter().zip(&normal) {
                let s = mean.entry(*l).or_default();
                *s = add(*s, *n);
            }
            // A panel that closes in a ring only lies flat when it is a wide one, like a hat's brim:
            // corners less edges plus faces is 1 for a plain piece, 0 for a ring. One opened by hand
            // is left as it was cut.
            let mut c = Union::new(faces * 3);
            let mut rings: HashMap<u32, i64> = HashMap::new();
            for (_, a, b) in kept.iter().filter(|(_, a, b)| label[a.0 as usize] == label[b.0 as usize]) {
                meet(&mut c, &m.tris, a, b);
                *rings.entry(label[a.0 as usize]).or_default() += 1;
            }
            for (i, l) in label.iter().enumerate() {
                let own = (0..3).filter(|k| c.top(i * 3 + k) == i * 3 + k).count() as i64;
                *rings.entry(*l).or_default() += own - 2;
            }
            let by_hand: HashSet<u32> = cuts
                .iter()
                .filter_map(|e| match edges.get(e)?.as_slice() {
                    [a, b] if label[a.0 as usize] == label[b.0 as usize] => Some(label[a.0 as usize]),
                    _ => None,
                })
                .filter(|l| rings[l] == 1)
                .collect();
            let mut away: HashMap<u32, (f32, f32)> = HashMap::new();
            for (i, l) in label.iter().enumerate() {
                let s = away.entry(*l).or_default();
                s.1 += area[i];
                let least = if rings[l] < 1 { 0.6 } else { 0.1 };
                if dot(unit(normal[i]), unit(mean[l])) < least || len(mean[l]) < 1e-9 {
                    s.0 += area[i];
                }
            }
            for i in 0..faces {
                let s = away[&label[i]];
                if s.0 > s.1 * 0.04 && normal[i][2] < 0.0 && !by_hand.contains(&label[i]) {
                    label[i] += 1;
                }
            }
        }
        // Put together again as connected panels, then crumbs go to their biggest neighbor.
        let mut u = Union::new(faces);
        for (_, a, b) in kept.iter().filter(|(_, a, b)| label[a.0 as usize] == label[b.0 as usize] && (!own || whole(a, b))) {
            u.join(a.0 as usize, b.0 as usize);
        }
        let all: f32 = area.iter().sum();
        if !own {
            for _ in 0..4 {
                let mut size: HashMap<usize, f32> = HashMap::new();
                (0..faces).for_each(|i| *size.entry(u.top(i)).or_default() += area[i]);
                let mut border: HashMap<(usize, usize), f32> = HashMap::new();
                for (e, a, b) in &kept {
                    let (x, y) = (u.top(a.0 as usize), u.top(b.0 as usize));
                    if x != y {
                        let l = len(sub(m.p[e[0] as usize], m.p[e[1] as usize]));
                        *border.entry((x, y)).or_default() += l;
                        *border.entry((y, x)).or_default() += l;
                    }
                }
                let mut best: HashMap<usize, (f32, usize)> = HashMap::new();
                for ((x, y), l) in border {
                    if size[&x] < all * 0.004 && size[&y] >= size[&x] {
                        let b = best.entry(x).or_insert((0.0, y));
                        if (l, y) > *b {
                            *b = (l, y);
                        }
                    }
                }
                if best.is_empty() {
                    break;
                }
                let mut best: Vec<_> = best.into_iter().collect();
                best.sort_unstable_by_key(|b| b.0);
                best.into_iter().for_each(|(x, (_, y))| u.join(x, y));
            }
        }
        let joins: HashSet<[u32; 2]> = cut.joins.iter().map(|e| key(e[0], e[1])).collect();
        for (_, a, b) in kept.iter().filter(|k| joins.contains(&k.0)) {
            u.join(a.0 as usize, b.0 as usize);
        }
        let by: Vec<usize> = (0..faces).map(|i| u.top(i)).collect();
        let mut size: HashMap<usize, f32> = HashMap::new();
        by.iter().zip(&area).for_each(|(p, a)| *size.entry(*p).or_default() += a);
        let mut panels: Vec<usize> = size.keys().copied().collect();
        panels.sort_unstable_by(|a, b| size[b].total_cmp(&size[a]).then(a.cmp(b)));
        // A garment has few panels; the smallest crumbs of a rough model are left out.
        panels.truncate(120);
        let index: HashMap<usize, u32> = panels.iter().zip(0u32..).map(|(p, i)| (*p, i)).collect();

        // Corners of triangles are one corner where their panel goes on.
        let mut c = Union::new(faces * 3);
        for (_, a, b) in kept.iter().filter(|(_, a, b)| by[a.0 as usize] == by[b.0 as usize] && (!own || whole(a, b))) {
            meet(&mut c, &m.tris, a, b);
        }
        let mut g = Garment { name: name.into(), ..Default::default() };
        let mut ids: HashMap<usize, u32> = HashMap::new();
        for (i, t) in m.tris.iter().enumerate() {
            let Some(&panel) = index.get(&by[i]) else { continue };
            g.tris.push([0, 1, 2].map(|k| {
                *ids.entry(c.top(i * 3 + k)).or_insert_with(|| {
                    let uv = if own { m.map[i][k] } else { [0.0; 2] };
                    g.verts.push(Vertex { p: m.p[t[k] as usize], uv, panel, knot: t[k], ..Default::default() });
                    (g.verts.len() - 1) as u32
                })
            }));
        }
        lay_flat(&mut g, panels.len(), own);
        let label = |i: usize| {
            let n = &m.names[m.group[panels[i]] as usize];
            if n.is_empty() || n == "default" { None } else { Some(n.clone()) }
        };
        name_panels(&mut g, panels.len(), label);
        g.finish()
    }

    /// Upright, in cm, facing the viewer, right side out.
    fn stand(&mut self, cut: &Cutting) {
        let (s, c) = cut.turn.to_radians().sin_cos();
        for p in &mut self.p {
            if cut.z_up {
                *p = [p[0], p[2], -p[1]];
            }
            *p = [c * p[0] + s * p[2], p[1], c * p[2] - s * p[0]];
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &self.p {
            for k in 0..3 {
                (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
            }
        }
        let k = cut.height.clamp(1.0, 1000.0) / (hi[1] - lo[1]).max(1e-6);
        let mid = mul(add(lo, hi), 0.5);
        self.p.iter_mut().for_each(|p| *p = mul(sub(*p, mid), k));
        // A model whose sides all look inward is turned inside out.
        let inside: f64 = self.tris.iter().map(|t| f64::from(dot(self.p[t[0] as usize], cross(self.p[t[1] as usize], self.p[t[2] as usize])))).sum();
        if inside < 0.0 {
            self.tris.iter_mut().for_each(|t| t.swap(1, 2));
            self.map.iter_mut().for_each(|t| t.swap(1, 2));
        }
    }
}

fn name_panels(g: &mut Garment, n: usize, given: impl Fn(usize) -> Option<String>) {
    let mut look = vec![[0.0f32; 3]; n];
    let mut size = vec![0.0f32; n];
    for t in &g.tris {
        let v = t.map(|i| g.verts[i as usize]);
        let f = cross(sub(v[1].p, v[0].p), sub(v[2].p, v[0].p));
        let p = v[0].panel as usize;
        look[p] = add(look[p], f);
        size[p] += len(f);
    }
    for (i, l) in look.iter().enumerate() {
        let u = mul(*l, 1.0 / size[i].max(1e-9));
        let side = if u[2] > 0.45 {
            "Front"
        } else if u[2] < -0.45 {
            "Back"
        } else if u[0] > 0.45 {
            "Left"
        } else if u[0] < -0.45 {
            "Right"
        } else if u[1] > 0.45 {
            "Top"
        } else if u[1] < -0.45 {
            "Bottom"
        } else {
            "Panel"
        };
        let base = given(i).unwrap_or_else(|| side.into());
        let mut name = base.clone();
        let mut k = 2;
        while g.panels.iter().any(|p: &Panel| p.name == name) {
            name = format!("{base} {k}");
            k += 1;
        }
        g.panels.push(Panel { name, ..Default::default() });
    }
}

/// Makes the corners at both ends of an edge one corner for the two triangles that meet there.
fn meet(c: &mut Union, tris: &[[u32; 3]], a: &(u32, u8), b: &(u32, u8)) {
    let at = |x: &(u32, u8), far: usize| x.0 as usize * 3 + (x.1 as usize + far) % 3;
    // The neighbor runs along the edge the other way, unless it was modeled inside out.
    let same = tris[a.0 as usize][a.1 as usize] == tris[b.0 as usize][b.1 as usize];
    c.join(at(a, 0), at(b, usize::from(!same)));
    c.join(at(a, 1), at(b, usize::from(same)));
}

/// An edge and the two triangle sides that meet there.
type Joined = ([u32; 2], (u32, u8), (u32, u8));
/// A panel's triangles, and its corners with their places.
type Flat = (Vec<[u32; 3]>, Vec<(u32, V2)>);

/// Gives every corner its place on a flat panel, in cm, upright and seen from the outside.
fn lay_flat(g: &mut Garment, panels: usize, own: bool) {
    let mut of: Vec<Flat> = vec![Default::default(); panels];
    for t in &g.tris {
        of[g.verts[t[0] as usize].panel as usize].0.push(*t);
    }
    let verts = &g.verts;
    crate::each_chunk(&mut of, 1, |_, c| {
        for (tris, out) in c {
            *out = flat(verts, tris, own);
        }
    });
    for (i, uv) in of.into_iter().flat_map(|o| o.1) {
        g.verts[i as usize].uv = uv;
    }
}

fn flat(verts: &[Vertex], tris: &[[u32; 3]], own: bool) -> Vec<(u32, V2)> {
    let mut ids: Vec<u32> = tris.iter().flatten().copied().collect();
    ids.sort_unstable();
    ids.dedup();
    let at: HashMap<u32, usize> = ids.iter().enumerate().map(|(i, v)| (*v, i)).collect();
    let tri: Vec<[usize; 3]> = tris.iter().map(|t| t.map(|i| at[&i])).collect();
    let p: Vec<V3> = ids.iter().map(|i| verts[*i as usize].p).collect();
    let uv = if own { ids.iter().map(|i| verts[*i as usize].uv).collect() } else { unroll(&p, &tri) };
    // Seen from the outside, in cm.
    let flat: f32 = tri.iter().map(|t| area2(uv[t[0]], uv[t[1]], uv[t[2]])).sum();
    let real: f32 = tri.iter().map(|t| len(cross(sub(p[t[1]], p[t[0]]), sub(p[t[2]], p[t[0]])))).sum();
    let k = (real / flat.abs().max(1e-12)).sqrt();
    let uv: Vec<V2> = uv.iter().map(|q| [q[0] * k * flat.signum(), q[1] * k]).collect();
    // Up on the body is up on the panel.
    let n = uv.len() as f32;
    let mid = [0, 1].map(|k| uv.iter().map(|q| q[k]).sum::<f32>() / n);
    let y = p.iter().map(|q| q[1]).sum::<f32>() / n;
    let mut up = [0.0f32; 2];
    for (q, p) in uv.iter().zip(&p) {
        (0..2).for_each(|k| up[k] += (q[k] - mid[k]) * (p[1] - y));
    }
    let l = len2(up);
    let (c, s) = if l > 1e-3 { (up[1] / l, up[0] / l) } else { (1.0, 0.0) };
    ids.into_iter().zip(uv).map(|(i, q)| (i, sub2(q, mid))).map(|(i, q)| (i, [c * q[0] - s * q[1], s * q[0] + c * q[1]])).collect()
}

/// Angles kept as well as they can be (least squares conformal map), two far corners held.
fn unroll(p: &[V3], tri: &[[usize; 3]]) -> Vec<V2> {
    // Starts from the panel seen straight on, which is already close for a panel that bends little.
    let mut n = [0.0; 3];
    for t in tri {
        n = add(n, cross(sub(p[t[1]], p[t[0]]), sub(p[t[2]], p[t[0]])));
    }
    let n = unit(n);
    let right = unit(cross(if n[1].abs() > 0.9 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] }, n));
    let up = cross(n, right);
    let mut x: Vec<V2> = p.iter().map(|q| [dot(*q, right), dot(*q, up)]).collect();
    let far = |a: usize| (0..p.len()).max_by(|i, j| len(sub(p[*i], p[a])).total_cmp(&len(sub(p[*j], p[a])))).unwrap_or(0);
    let a = far(0);
    let b = far(a);
    if a == b {
        return x;
    }
    // Held at their distance along the surface's chord, in the direction they have now.
    let (d, l) = (sub2(x[b], x[a]), len(sub(p[b], p[a])));
    let e = if len2(d) > 1e-6 { [d[0] / len2(d) * l, d[1] / len2(d) * l] } else { [l, 0.0] };
    x[b] = [x[a][0] + e[0], x[a][1] + e[1]];
    // Per triangle: the sum of each corner times its opposite side is nothing when angles are kept.
    let w: Vec<[V2; 3]> = tri
        .iter()
        .map(|t| {
            let (e1, e2) = (sub(p[t[1]], p[t[0]]), sub(p[t[2]], p[t[0]]));
            let u = unit(e1);
            let (x1, x2) = (len(e1), dot(e2, u));
            let y2 = len(sub(e2, mul(u, x2)));
            let k = 1.0 / (x1 * y2).max(1e-9).sqrt();
            [[(x2 - x1) * k, y2 * k], [-x2 * k, -y2 * k], [x1 * k, 0.0]]
        })
        .collect();
    let times = |x: &[V2]| -> Vec<V2> {
        tri.iter()
            .zip(&w)
            .map(|(t, w)| {
                let mut r = [0.0; 2];
                for k in 0..3 {
                    let (c, q) = (w[k], x[t[k]]);
                    r[0] += c[0] * q[0] - c[1] * q[1];
                    r[1] += c[0] * q[1] + c[1] * q[0];
                }
                r
            })
            .collect()
    };
    let back = |r: &[V2]| -> Vec<V2> {
        let mut g = vec![[0.0f32; 2]; p.len()];
        for ((t, w), r) in tri.iter().zip(&w).zip(r) {
            for k in 0..3 {
                let (c, i) = (w[k], t[k]);
                g[i][0] += c[0] * r[0] + c[1] * r[1];
                g[i][1] += c[0] * r[1] - c[1] * r[0];
            }
        }
        g[a] = [0.0; 2];
        g[b] = [0.0; 2];
        g
    };
    let sum = |v: &[V2]| v.iter().map(|q| f64::from(q[0]).powi(2) + f64::from(q[1]).powi(2)).sum::<f64>();
    let mut r: Vec<V2> = times(&x).iter().map(|q| [-q[0], -q[1]]).collect();
    let mut s = back(&r);
    let mut d = s.clone();
    let (first, mut now) = (sum(&s), sum(&s));
    for _ in 0..(p.len() * 2).clamp(50, 3000) {
        if now <= first * 1e-10 || now < 1e-12 {
            break;
        }
        let q = times(&d);
        let step = (now / sum(&q).max(1e-30)) as f32;
        x.iter_mut().zip(&d).for_each(|(x, d)| *x = [x[0] + step * d[0], x[1] + step * d[1]]);
        r.iter_mut().zip(&q).for_each(|(r, q)| *r = [r[0] - step * q[0], r[1] - step * q[1]]);
        s = back(&r);
        let next = sum(&s);
        let k = (next / now) as f32;
        d.iter_mut().zip(&s).for_each(|(d, s)| *d = [s[0] + k * d[0], s[1] + k * d[1]]);
        now = next;
    }
    x
}

/// Edges in a row, first the row that comes nearest to `spot`, then all others: a front and a back
/// that meet on both sides are joined on one, or they would close to a tube that can't lie flat.
pub fn rows(g: &Garment, edges: Vec<[u32; 2]>, spot: V3) -> (Vec<[u32; 2]>, Vec<[u32; 2]>) {
    let place: HashMap<u32, V3> = g.verts.iter().map(|v| (v.knot, v.p)).collect();
    let mut at: HashMap<u32, usize> = HashMap::new();
    let mut u = Union::new(edges.len());
    for (i, e) in edges.iter().enumerate() {
        for k in e {
            let first = *at.entry(*k).or_insert(i);
            u.join(first, i);
        }
    }
    let far = |e: &[u32; 2]| e.iter().filter_map(|k| place.get(k)).map(|p| len(sub(*p, spot))).fold(f32::MAX, f32::min);
    let near = (0..edges.len()).min_by(|a, b| far(&edges[*a]).total_cmp(&far(&edges[*b]))).map(|i| u.top(i));
    let mut out = (Vec::new(), Vec::new());
    for (i, e) in edges.into_iter().enumerate() {
        if Some(u.top(i)) == near { out.0.push(e) } else { out.1.push(e) }
    }
    out
}

/// The edges between two panels, to join them.
pub fn between(g: &Garment, a: usize, b: usize) -> Vec<[u32; 2]> {
    let mut on: HashMap<[u32; 2], [bool; 2]> = HashMap::new();
    for t in &g.tris {
        let p = g.verts[t[0] as usize].panel as usize;
        if p == a || p == b {
            for k in 0..3 {
                let e = key(g.verts[t[k] as usize].knot, g.verts[t[(k + 1) % 3] as usize].knot);
                on.entry(e).or_default()[usize::from(p == b)] = true;
            }
        }
    }
    let mut v: Vec<[u32; 2]> = on.into_iter().filter(|e| e.1 == [true, true]).map(|e| e.0).collect();
    v.sort_unstable();
    v
}
