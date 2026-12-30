//! Draws a garment from any side, or its panels laid out flat: cloth, light, seams and prints.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::math::*;
use crate::mesh::{Garment, Slide};

/// How artwork is put on the cloth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Print {
    #[default]
    Screen,
    Puff,
    Embroidery,
    Transfer,
    /// Straight into the cloth.
    Direct,
}

impl Print {
    pub const ALL: [Print; 5] = [Print::Screen, Print::Puff, Print::Embroidery, Print::Transfer, Print::Direct];
    pub fn label(self) -> &'static str {
        match self {
            Print::Screen => "Screen Print",
            Print::Puff => "Puff Print",
            Print::Embroidery => "Embroidery",
            Print::Transfer => "Heat Transfer",
            Print::Direct => "Direct Print",
        }
    }
}

/// One picture on the garment. Places are cm on its panel, y up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Art {
    pub name: String,
    pub panel: String,
    /// Which of the pictures it shows.
    pub picture: usize,
    pub at: V2,
    pub width: f32,
    /// Degrees counterclockwise.
    pub turn: f32,
    pub flip: bool,
    /// Goes on over seams; otherwise it stops at the edge of its panel.
    pub over: bool,
    /// All of it in one ink.
    pub ink: Option<[u8; 3]>,
    /// White is see-through.
    pub clear: bool,
    pub print: Print,
    pub hidden: bool,
}

impl Default for Art {
    fn default() -> Self {
        Art {
            name: String::new(),
            panel: "Front".into(),
            picture: 0,
            at: [0.0, -28.0],
            width: 26.0,
            turn: 0.0,
            flip: false,
            over: true,
            ink: None,
            clear: false,
            print: Print::Screen,
            hidden: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fabric {
    pub shade: [u8; 3],
    /// The ribbing's own shade.
    pub rib: Option<[u8; 3]>,
    /// 0..1: light and dark fibers mixed in.
    pub heather: f32,
    /// Single panels in another shade, by name.
    pub panels: std::collections::BTreeMap<String, [u8; 3]>,
}

impl Default for Fabric {
    fn default() -> Self {
        Fabric { shade: [238, 237, 233], rib: None, heather: 0.0, panels: Default::default() }
    }
}

/// Everything about how the garment looks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub fabric: Fabric,
    /// From the lowest up.
    pub art: Vec<Art>,
}

/// A picture with its smaller copies, premultiplied.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    levels: Vec<(usize, usize, Vec<[u8; 4]>)>,
}

impl Picture {
    /// From straight RGBA. `None` when the size does not match.
    pub fn new(w: usize, h: usize, rgba: &[u8]) -> Option<Picture> {
        if w == 0 || h == 0 || rgba.len() != w.checked_mul(h)?.checked_mul(4)? {
            return None;
        }
        let first: Vec<[u8; 4]> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let m = |c: u8| ((u32::from(c) * u32::from(p[3]) + 127) / 255) as u8;
                [m(p[0]), m(p[1]), m(p[2]), p[3]]
            })
            .collect();
        let mut levels = vec![(w, h, first)];
        while let Some((w, h, px)) = levels.last().filter(|l| l.0 > 1 || l.1 > 1) {
            let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
            let mut out = Vec::with_capacity(nw * nh);
            for y in 0..nh {
                for x in 0..nw {
                    let at = |dx: usize, dy: usize| px[(y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)];
                    let q = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    out.push(std::array::from_fn(|k| (q.iter().map(|p| u32::from(p[k])).sum::<u32>().div_ceil(4)).min(255) as u8));
                }
            }
            levels.push((nw, nh, out));
        }
        Some(Picture { levels })
    }

    pub fn size(&self) -> (usize, usize) {
        self.levels.first().map_or((1, 1), |l| (l.0, l.1))
    }

    /// A copy in another size, straight RGBA.
    pub fn scaled(&self, w: usize, h: usize) -> Vec<u8> {
        let px = self.size().0 as f32 / w.max(1) as f32;
        let one = |i: usize| {
            let c = self.at((i % w) as f32 / w as f32 + 0.5 / w as f32, (i / w) as f32 / h as f32 + 0.5 / h as f32, px);
            let k = 255.0 / c[3].max(1e-6);
            [c[0] * k, c[1] * k, c[2] * k, c[3] * 255.0].map(|v| (v + 0.5).min(255.0) as u8)
        };
        (0..w * h).flat_map(one).collect()
    }

    /// Height over width.
    pub fn aspect(&self) -> f32 {
        let (w, h) = self.size();
        h as f32 / w as f32
    }

    /// At `u`, `v` (0..1 from the top left), averaged over `px` of its own pixels. Premultiplied 0..1.
    fn at(&self, u: f32, v: f32, px: f32) -> [f32; 4] {
        let one = |l: usize| -> [f32; 4] {
            let Some((w, h, d)) = self.levels.get(l) else { return [0.0; 4] };
            let (x, y) = (u * *w as f32 - 0.5, v * *h as f32 - 0.5);
            let (fx, fy) = (x - x.floor(), y - y.floor());
            let (x, y) = (x.floor() as i64, y.floor() as i64);
            let get = |x: i64, y: i64| if x < 0 || y < 0 || x >= *w as i64 || y >= *h as i64 { [0; 4] } else { d[y as usize * w + x as usize] };
            let (a, b, c, e) = (get(x, y), get(x + 1, y), get(x, y + 1), get(x + 1, y + 1));
            std::array::from_fn(|k| {
                let f = |p: [u8; 4]| f32::from(p[k]);
                lerp(lerp(f(a), f(b), fx), lerp(f(c), f(e), fx), fy) / 255.0
            })
        };
        let l = px.max(1.0).log2().min(self.levels.len() as f32 - 1.0).max(0.0);
        let (a, t) = (one(l as usize), l.fract());
        if t < 0.02 {
            return a;
        }
        let b = one(l as usize + 1);
        std::array::from_fn(|k| lerp(a[k], b[k], t))
    }
}

/// Where the garment is seen from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    /// Degrees around it; 0 is the front, 180 the back.
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    /// Moved by shares of the picture's height.
    pub pan: V2,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { yaw: 0.0, pitch: 4.0, zoom: 1.0, pan: [0.0; 2] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Around(Camera),
    /// The panels laid flat: pixels per cm, and where the place 0, 0 of [`lay_out`] is drawn.
    Flat {
        scale: f32,
        from: V2,
    },
}

/// A triangle's pixels (`x`, `y` of each corner in pixels): calls `f` with the pixel's index,
/// counted from the first of `rows`, and the shares of the three corners.
pub(crate) fn cover(q: &[V3; 3], width: usize, rows: Range<usize>, mut f: impl FnMut(usize, V3)) {
    let [a, b, c] = *q;
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 1e-9 || !area.is_finite() {
        return;
    }
    let (lo, hi) = (a[1].min(b[1]).min(c[1]), a[1].max(b[1]).max(c[1]));
    let (l, r) = (a[0].min(b[0]).min(c[0]), a[0].max(b[0]).max(c[0]));
    let y0 = ((lo - 0.5).ceil().max(0.0) as usize).max(rows.start);
    let y1 = ((hi + 0.5).floor().max(0.0) as usize).min(rows.end);
    let x0 = (l - 0.5).ceil().max(0.0) as usize;
    let x1 = ((r + 0.5).floor().max(0.0) as usize).min(width);
    let k = 1.0 / area;
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let u = ((c[0] - b[0]) * (py - b[1]) - (c[1] - b[1]) * (px - b[0])) * k;
            let v = ((a[0] - c[0]) * (py - c[1]) - (a[1] - c[1]) * (px - c[0])) * k;
            let w = 1.0 - u - v;
            if u >= -1e-5 && v >= -1e-5 && w >= -1e-5 {
                f((y - rows.start) * width + x, [u, v, w]);
            }
        }
    }
}

/// What is seen at a pixel: the triangle and the shares of its corners.
#[derive(Clone, Copy)]
struct Hit {
    z: f32,
    tri: u32,
    b: V2,
}

const NONE: Hit = Hit { z: f32::MIN, tri: u32::MAX, b: [0.0; 2] };

/// The nearest triangle at every pixel. Corners are x, y in pixels and the higher the nearer.
fn see(pts: &[V3], tris: &[[u32; 3]], w: usize, h: usize) -> Vec<Hit> {
    let mut out = vec![NONE; w * h];
    let band = h.div_ceil(24).max(1);
    crate::each_chunk(&mut out, w * band, |i, c| {
        let rows = i * band..i * band + c.len() / w;
        let (top, low) = (rows.start as f32, rows.end as f32);
        for (t, tri) in tris.iter().enumerate() {
            let q = tri.map(|i| pts[i as usize]);
            if q.iter().all(|p| p[1] < top) || q.iter().all(|p| p[1] > low) || q.iter().any(|p| p[2] == f32::MIN) {
                continue;
            }
            cover(&q, w, rows.clone(), |i, b| {
                let z = q[0][2] * b[0] + q[1][2] * b[1] + q[2][2] * b[2];
                if z > c[i].z {
                    c[i] = Hit { z, tri: t as u32, b: [b[0], b[1]] };
                }
            });
        }
    });
    out
}

/// The camera worked out for a picture size.
struct Lens {
    right: V3,
    up: V3,
    back: V3,
    mid: V3,
    far: f32,
    /// Pixels per cm at distance 1.
    k: f32,
    c: V2,
}

impl Lens {
    fn new(g: &Garment, cam: &Camera, w: usize, h: usize) -> Lens {
        let (y, p) = (cam.yaw.to_radians(), cam.pitch.clamp(-89.0, 89.0).to_radians());
        let back = [y.sin() * p.cos(), p.sin(), y.cos() * p.cos()];
        let right = [y.cos(), 0.0, -y.sin()];
        let up = cross(back, right);
        let size = sub(g.hi, g.lo);
        let aspect = w as f32 / h.max(1) as f32;
        let half = (size[1] * 0.5).max(size[0].hypot(size[2]) * 0.5 / aspect).max(1.0) * 1.07;
        let far = half / 0.17 + size[2] * 0.4;
        let zoom = cam.zoom.clamp(0.1, 40.0);
        Lens {
            right,
            up,
            back,
            mid: mul(add(g.lo, g.hi), 0.5),
            far,
            k: h as f32 * 0.5 / half * far * zoom,
            c: [w as f32 / 2.0 + cam.pan[0] * h as f32, h as f32 / 2.0 + cam.pan[1] * h as f32],
        }
    }
    /// Pixels, and one over the distance.
    fn project(&self, p: V3) -> V3 {
        let q = sub(p, self.mid);
        let d = self.far - dot(q, self.back);
        if d < self.far * 0.05 {
            return [0.0, 0.0, f32::MIN];
        }
        let i = 1.0 / d;
        [self.c[0] + dot(q, self.right) * self.k * i, self.c[1] - dot(q, self.up) * self.k * i, i]
    }
}

/// Where every panel lies when they are laid out flat (what to add to its places), and the size of
/// it all. Front and back first, the rest beside and between them; some 2.4 times as wide as high.
pub fn lay_out(g: &Garment) -> (Vec<V2>, V2) {
    let size = |i: usize| sub2(g.panels[i].hi, g.panels[i].lo);
    let mut order: Vec<usize> = (0..g.panels.len()).collect();
    let named = |i: usize, n: &str| !g.panels[i].name.eq_ignore_ascii_case(n);
    order.sort_by(|a, b| (named(*a, "front"), named(*a, "back")).cmp(&(named(*b, "front"), named(*b, "back"))).then(size(*b)[1].total_cmp(&size(*a)[1])));
    let widest = order.iter().map(|i| size(*i)[0]).fold(1.0, f32::max);
    let area: f32 = order.iter().map(|i| size(*i)[0] * size(*i)[1]).sum();
    let fits = |s: V2| (s[0] / 2.4).max(s[1]);
    let tries = (0..12).map(|k| packed(g, &order, widest.max((area * 2.4).sqrt() * (0.9 + 0.1 * k as f32))));
    tries.min_by(|a, b| fits(a.1).total_cmp(&fits(b.1))).unwrap_or_default()
}

/// Every panel as high up as it goes within a width, below the ones before it.
fn packed(g: &Garment, order: &[usize], wide: f32) -> (Vec<V2>, V2) {
    // Room for the names below them.
    const GAP: V2 = [5.0, 8.0];
    let mut at = vec![[0.0; 2]; g.panels.len()];
    let mut put: Vec<[f32; 4]> = Vec::new();
    let mut most = [0.0f32; 2];
    for &i in order {
        let s = sub2(g.panels[i].hi, g.panels[i].lo);
        let starts = std::iter::once(0.0).chain(put.iter().map(|p| p[2] + GAP[0])).filter(|x| *x == 0.0 || x + s[0] <= wide + 1e-3);
        let down = |x: f32| put.iter().filter(|p| p[0] < x + s[0] + GAP[0] && x < p[2] + GAP[0] - 1e-3).map(|p| p[3] + GAP[1]).fold(0.0, f32::max);
        let [x, y] = starts.map(|x| [x, down(x)]).min_by(|a, b| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0]))).unwrap_or_default();
        at[i] = [x - g.panels[i].lo[0], -y - g.panels[i].hi[1]];
        put.push([x, y, x + s[0], y + s[1]]);
        most = [most[0].max(x + s[0]), most[1].max(y + s[1])];
    }
    (at, most)
}

fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    lin(c)
}
fn lin(c: f32) -> f32 {
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn encode(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// What a print does at a place.
#[derive(Clone, Copy)]
struct Ink {
    rgb: V3,
    a: f32,
    /// How much of the cloth's own texture shows through.
    weave: f32,
    shine: f32,
    /// How tight the shine is.
    tight: f32,
    /// Change of height along the panel, cm per cm.
    slope: V2,
    shadow: f32,
}

struct Placed<'a> {
    art: &'a Art,
    pic: &'a Picture,
    slide: Slide,
}

impl Placed<'_> {
    fn half(&self) -> V2 {
        [self.art.width / 2.0, self.art.width / 2.0 * self.pic.aspect()]
    }
    /// From a place on the panel to one on the artwork, cm from its middle, y up.
    fn local(&self, uv: V2) -> V2 {
        let q = self.art.unturned(self.slide.apply(uv));
        [if self.art.flip { -q[0] } else { q[0] }, q[1]]
    }
    /// A slope on the artwork as one on the panel.
    fn back(&self, d: V2) -> V2 {
        let d = [if self.art.flip { -d[0] } else { d[0] }, d[1]];
        let (s, c) = self.art.turn.to_radians().sin_cos();
        let q = [c * d[0] - s * d[1], s * d[0] + c * d[1]];
        let (s, c) = (self.slide.s, self.slide.c);
        [c * q[0] + s * q[1], c * q[1] - s * q[0]]
    }
    /// Straight RGB and coverage, averaged over `wide` cm.
    fn sample(&self, p: V2, wide: f32) -> [f32; 4] {
        let h = self.half();
        let (u, v) = ((p[0] / h[0] + 1.0) / 2.0, (1.0 - p[1] / h[1]) / 2.0);
        let c = self.pic.at(u, v, wide / self.art.width * self.pic.size().0 as f32);
        if c[3] < 1e-3 {
            return [0.0; 4];
        }
        let mut c = [c[0] / c[3], c[1] / c[3], c[2] / c[3], c[3]];
        if self.art.clear {
            c[3] *= 1.0 - smooth(0.86, 0.97, c[0].min(c[1]).min(c[2]));
        }
        if let Some(i) = self.art.ink {
            // Darker parts take more of the one ink.
            let i = i.map(|v| f32::from(v) / 255.0);
            (c[0], c[1], c[2]) = (i[0], i[1], i[2]);
        }
        c
    }

    fn ink(&self, uv: V2, px: f32) -> Option<Ink> {
        let (p, h) = (self.local(uv), self.half());
        let edge = 0.5;
        if p[0].abs() > h[0] + edge || p[1].abs() > h[1] + edge {
            return None;
        }
        let kind = self.art.print;
        // Height of the print from how covered its surroundings are.
        let (thick, round): (f32, f32) = match kind {
            Print::Screen => (0.012, 0.05),
            Print::Puff => (0.34, 0.42),
            Print::Embroidery => (0.12, 0.16),
            Print::Transfer => (0.035, 0.05),
            Print::Direct => (0.0, 0.05),
        };
        let round = round.max(px);
        let rise = |p: V2| {
            let a = self.sample(p, round)[3];
            if kind == Print::Puff { smooth(0.3, 1.0, a) * 0.6 + 0.4 * self.sample(p, round * 2.2)[3] } else { smooth(0.25, 0.85, a) }
        };
        let mut slope = [0.0; 2];
        if thick > 0.0 && px < 0.5 {
            let e = (round * 0.35).max(px * 0.5);
            slope =
                [(rise([p[0] + e, p[1]]) - rise([p[0] - e, p[1]])) * thick / (2.0 * e), (rise([p[0], p[1] + e]) - rise([p[0], p[1] - e])) * thick / (2.0 * e)];
        }
        let c = self.sample(p, px);
        // Thick prints darken the cloth right beside them.
        let shadow = match kind {
            Print::Puff => self.sample([p[0] - 0.12, p[1] + 0.18], 0.5)[3] * 0.5,
            Print::Embroidery => self.sample([p[0] - 0.05, p[1] + 0.08], 0.2)[3] * 0.35,
            _ => 0.0,
        };
        let mut rgb = [lin(c[0]), lin(c[1]), lin(c[2])];
        let mut a = c[3];
        let near = |size: f32| (1.0 - px / size).clamp(0.0, 1.0);
        let (weave, shine, tight) = match kind {
            Print::Screen => {
                a = smooth(0.25, 0.75, a) * 0.985;
                (0.35, 0.10, 18.0)
            }
            Print::Puff => {
                a = smooth(0.3, 0.7, a);
                // Foam: fine grain.
                let g = near(0.09);
                slope[0] += (noise(p[0] * 26.0, p[1] * 26.0) - 0.5) * 0.35 * g;
                slope[1] += (noise(p[0] * 26.0 + 40.0, p[1] * 26.0) - 0.5) * 0.35 * g;
                (0.0, 0.07, 9.0)
            }
            Print::Embroidery => {
                a = smooth(0.35, 0.6, a);
                // Threads lie side by side; every shade gets its own direction.
                let tone = (c[0] * 2.4 + c[1] * 4.1 + c[2] * 1.7).round();
                let (s, k) = (0.5 + tone * 0.62f32).sin_cos();
                let (along, across) = (k * p[0] + s * p[1], k * p[1] - s * p[0]);
                const THREAD: f32 = 0.075;
                let row = (across / THREAD).floor();
                let t = across / THREAD - row - 0.5;
                // Where one stitch ends and the next begins.
                let st = (along / 0.42 + hash(row as i32, 7) + (row * 0.37).fract()).rem_euclid(1.0);
                let ends = 1.0 - 0.45 * (1.0 - smooth(0.0, 0.10, st.min(1.0 - st)));
                let g = near(0.09);
                let bulge = [-s * t * 1.7 * g, k * t * 1.7 * g];
                slope = [slope[0] - bulge[0], slope[1] - bulge[1]];
                let shade = lerp(1.0, (1.12 - 1.5 * t * t) * ends * (0.92 + 0.16 * hash(row as i32, 3)), 0.25 + 0.75 * g);
                rgb = mul(rgb, shade);
                (0.0, lerp(0.16, 0.42, g), 11.0)
            }
            Print::Transfer => {
                a = smooth(0.35, 0.65, a);
                (0.0, 0.55, 60.0)
            }
            Print::Direct => {
                a *= 0.93;
                (1.0, 0.0, 1.0)
            }
        };
        (a > 0.002 || shadow > 0.002).then(|| Ink { rgb, a, weave, shine, tight, slope: self.back(slope), shadow })
    }
}

/// Draws the garment on nothing. Straight RGBA, `w` × `h`; `fine` × `fine` samples a pixel.
pub fn draw<P: std::borrow::Borrow<Picture> + Sync>(g: &Garment, look: &Look, pics: &[P], view: &View, w: usize, h: usize, fine: usize) -> Vec<u8> {
    let fine = fine.clamp(1, 4);
    let (sw, sh) = (w * fine, h * fine);
    let mut out = vec![0u8; w * h * 4];
    if w == 0 || h == 0 || w > 16384 || h > 16384 || g.verts.is_empty() {
        return out;
    }
    let flat = matches!(view, View::Flat { .. });
    let lens = match view {
        View::Around(c) => Lens::new(g, c, sw, sh),
        View::Flat { .. } => Lens::new(g, &Camera::default(), sw, sh),
    };
    let pts: Vec<V3> = match view {
        View::Around(_) => g.verts.iter().map(|v| lens.project(v.p)).collect(),
        View::Flat { scale, from } => {
            let (at, _) = lay_out(g);
            let (k, f) = (scale * fine as f32, fine as f32);
            g.verts
                .iter()
                .map(|v| (v, at[v.panel as usize]))
                .map(|(v, a)| [(from[0]) * f + (v.uv[0] + a[0]) * k, from[1] * f - (v.uv[1] + a[1]) * k, 1.0])
                .collect()
        }
    };
    let hits = see(&pts, &g.tris, sw, sh);

    // The light stands over the viewer's left shoulder.
    let sun = unit(add(add(mul(lens.right, -0.62), mul([0.0, 1.0, 0.0], 0.78)), mul(lens.back, 0.72)));
    let shade = if flat { None } else { Some(Shadow::new(g, sun)) };

    let mut art: Vec<Vec<Placed>> = (0..g.panels.len()).map(|_| Vec::new()).collect();
    for a in look.art.iter().filter(|a| !a.hidden && a.width > 0.01 && a.width < 1e4) {
        let (Some(panel), Some(pic)) = (g.find(&a.panel), pics.get(a.picture).map(|p| p.borrow())) else { continue };
        let slides = if a.over { g.slides(panel, |uv| a.covers(pic.aspect(), uv)) } else { vec![(panel, Slide::STAY)] };
        for (p, slide) in slides {
            art[p].push(Placed { art: a, pic, slide });
        }
    }
    let cloth: Vec<V3> = g
        .panels
        .iter()
        .map(|p| look.fabric.panels.get(&p.name).copied().or(look.fabric.rib.filter(|_| p.rib)).unwrap_or(look.fabric.shade).map(linear))
        .collect();

    let scale = match view {
        View::Flat { scale, .. } => scale * fine as f32,
        View::Around(_) => 1.0,
    };
    let seen = Seen { g, lens: &lens, sun, shade, art, cloth, heather: look.fabric.heather.clamp(0.0, 1.0), flat, scale };
    let row = w * 4;
    crate::each_chunk(&mut out, row, |y, line| {
        for x in 0..w {
            let mut sum = [0.0f32; 4];
            for sy in 0..fine {
                for sx in 0..fine {
                    let (px, py) = (x * fine + sx, y * fine + sy);
                    let hit = hits[py * sw + px];
                    if hit.tri != u32::MAX {
                        let c = seen.shade(&hit);
                        (0..3).for_each(|k| sum[k] += c[k]);
                        sum[3] += 1.0;
                    }
                }
            }
            if sum[3] > 0.0 {
                for k in 0..3 {
                    // A little shoulder keeps white cloth from burning out.
                    let v = sum[k] / sum[3];
                    let v = if v > 0.75 { 0.75 + 0.25 * (1.0 - (-(v - 0.75) / 0.25).exp()) } else { v };
                    line[x * 4 + k] = (encode(v.max(0.0)) * 255.0 + 0.5).min(255.0) as u8;
                }
                line[x * 4 + 3] = (sum[3] / (fine * fine) as f32 * 255.0 + 0.5) as u8;
            }
        }
    });
    out
}

/// How near to the light everything is, to find what lies in shadow.
struct Shadow {
    u: V3,
    v: V3,
    d: V3,
    mid: V3,
    r: f32,
    hits: Vec<Hit>,
}

const SHADOW: usize = 900;

impl Shadow {
    fn new(g: &Garment, d: V3) -> Shadow {
        let u = unit(cross([0.0, 1.0, 0.0], d));
        let v = cross(d, u);
        let mid = mul(add(g.lo, g.hi), 0.5);
        let r = len(sub(g.hi, g.lo)) * 0.5 + 1.0;
        let mut s = Shadow { u, v, d, mid, r, hits: Vec::new() };
        let pts: Vec<V3> = g.verts.iter().map(|p| s.at(p.p)).collect();
        s.hits = see(&pts, &g.tris, SHADOW, SHADOW);
        s
    }
    fn at(&self, p: V3) -> V3 {
        let q = sub(p, self.mid);
        let k = SHADOW as f32 / (2.0 * self.r);
        [(dot(q, self.u) + self.r) * k, (dot(q, self.v) + self.r) * k, dot(q, self.d)]
    }
    /// 0 in shadow, 1 in the light, soft in between.
    fn lit(&self, p: V3) -> f32 {
        let q = self.at(p);
        let mut got = 0.0;
        for dy in -2i32..=2 {
            for dx in -2i32..=2 {
                let (x, y) = ((q[0] + dx as f32 * 1.6) as i32, (q[1] + dy as f32 * 1.6) as i32);
                let far = x < 0 || y < 0 || x >= SHADOW as i32 || y >= SHADOW as i32;
                // Nothing much closer to the light: folds shade themselves gently.
                got += if far { 1.0 } else { 1.0 - smooth(0.5, 1.6, self.hits[y as usize * SHADOW + x as usize].z - q[2]) };
            }
        }
        got / 25.0
    }
}

struct Seen<'a> {
    g: &'a Garment,
    lens: &'a Lens,
    sun: V3,
    shade: Option<Shadow>,
    art: Vec<Vec<Placed<'a>>>,
    cloth: Vec<V3>,
    heather: f32,
    flat: bool,
    scale: f32,
}

impl Seen<'_> {
    /// Light coming from a pixel, linear.
    fn shade(&self, h: &Hit) -> V3 {
        let t = self.g.tris[h.tri as usize].map(|i| self.g.verts[i as usize]);
        let mut b = [h.b[0], h.b[1], 1.0 - h.b[0] - h.b[1]];
        if !self.flat {
            // Shares on the picture to shares on the cloth.
            let w = t.map(|v| 1.0 / (self.lens.far - dot(sub(v.p, self.lens.mid), self.lens.back)));
            let q = [b[0] * w[0], b[1] * w[1], b[2] * w[2]];
            let s = q[0] + q[1] + q[2];
            b = [q[0] / s, q[1] / s, q[2] / s];
        }
        let mix = |f: &dyn Fn(usize) -> f32| b[0] * f(0) + b[1] * f(1) + b[2] * f(2);
        let uv: V2 = [0, 1].map(|k| mix(&|i| t[i].uv[k]));
        let panel = t[0].panel as usize;
        let rib = self.g.panels[panel].rib;
        let (seam, hem) = (mix(&|i| t[i].seam), mix(&|i| t[i].hem));

        let (p, mut n, along, up, eye, px, inner, open);
        if self.flat {
            (p, n, along, up, eye) = ([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
            (px, inner, open) = (1.0 / self.scale.max(1e-3), false, 1.0);
        } else {
            p = [0, 1, 2].map(|k| mix(&|i| t[i].p[k]));
            n = unit([0, 1, 2].map(|k| mix(&|i| t[i].n[k])));
            let cam = add(self.lens.mid, mul(self.lens.back, self.lens.far));
            let to = sub(cam, p);
            eye = unit(to);
            // Which way the panel's own directions run on the cloth.
            let (e1, e2, d1, d2) = (sub(t[1].p, t[0].p), sub(t[2].p, t[0].p), sub2(t[1].uv, t[0].uv), sub2(t[2].uv, t[0].uv));
            let k = 1.0 / (d1[0] * d2[1] - d1[1] * d2[0]).abs().max(1e-9);
            along = unit(mul(sub(mul(e1, d2[1]), mul(e2, d1[1])), k));
            up = unit(mul(sub(mul(e2, d1[0]), mul(e1, d2[0])), k));
            let face = cross(e1, e2);
            inner = dot(face, eye) < 0.0;
            let tilt = dot(unit(face), eye).abs().max(0.25);
            px = len(to) / self.lens.k / tilt.sqrt();
            open = mix(&|i| t[i].open[usize::from(inner)]);
        }

        // The cloth itself.
        let near = |size: f32| (1.0 - px / size).clamp(0.0, 1.0);
        let mut rgb = self.cloth[panel];
        let mut slope = [0.0f32; 2];
        let mut dark = 1.0;
        let k = near(0.06);
        if k > 0.0 && !rib {
            // Knit: little columns of v's.
            let (x, y) = (uv[0] / 0.09, uv[1] / 0.07);
            let c = (x - x.floor() - 0.5) * 2.0;
            let r = ((y + c.abs() * 0.55) * std::f32::consts::TAU).sin();
            dark *= 1.0 - k * (0.16 * c.abs().powi(3) + 0.06 * (r + 1.0));
            slope[0] -= c * 0.25 * k;
        }
        let k = near(0.35);
        if k > 0.0 {
            // Fibers: never perfectly even.
            slope[0] += (noise(uv[0] * 7.0, uv[1] * 7.0) - 0.5) * 0.16 * k;
            slope[1] += (noise(uv[0] * 7.0 + 90.0, uv[1] * 7.0) - 0.5) * 0.16 * k;
        }
        if rib {
            let across = if (self.g.panels[panel].hi[0] - self.g.panels[panel].lo[0]) > 0.0 { uv[0] } else { uv[1] };
            let (s, c) = (across / 0.26 * std::f32::consts::TAU).sin_cos();
            let k = near(0.3);
            slope[0] += c * 0.45 * k;
            dark *= 1.0 - 0.16 * k * (0.5 - 0.5 * s);
        }
        if self.heather > 0.0 {
            let f = noise(uv[0] * 4.0, uv[1] * 26.0) * 0.6 + noise(uv[0] * 17.0 + 5.0, uv[1] * 60.0) * 0.4;
            let m = (f - 0.5) * 1.7 * self.heather;
            rgb = if m > 0.0 { mix3(rgb, [0.75; 3], m * 0.7) } else { mix3(rgb, [0.03; 3], -m * 0.8) };
        }
        // Seams sink in, hems carry two rows of stitches.
        dark *= 1.0 - 0.42 * (-(seam / 0.16).powi(2)).exp() * near(0.8).max(0.3);
        if !rib {
            for at in [1.9, 2.4] {
                let d = (hem - at) / 0.055;
                if d.abs() < 6.0 {
                    let dash = ((uv[0] + uv[1]) / 0.3 * std::f32::consts::TAU).sin() * 0.25 + 0.75;
                    dark *= 1.0 - 0.32 * dash * (-(d * d) / (1.0 + (px / 0.05).powi(2))).exp() / (1.0 + px / 0.12);
                }
            }
        }
        rgb = mul(rgb, dark);
        let (mut shine, mut tight) = (0.0, 1.0);

        // Prints, from the lowest up.
        if !inner {
            for a in &self.art[panel] {
                let Some(i) = a.ink(uv, px) else { continue };
                rgb = mul(rgb, 1.0 - i.shadow * (1.0 - i.a));
                let ink = mul(i.rgb, lerp(1.0, dark, i.weave));
                rgb = mix3(rgb, ink, i.a);
                slope = [0, 1].map(|k| lerp(slope[k], slope[k] * i.weave, i.a) + i.slope[k]);
                (shine, tight) = (lerp(shine, i.shine, i.a), lerp(tight, i.tight, i.a));
            }
        }
        n = unit(sub(sub(n, mul(along, slope[0])), mul(up, slope[1])));
        if inner {
            n = mul(n, -1.0);
        }

        // Light: one lamp, the bright room around it, a little coming back from below.
        let sun = dot(n, self.sun);
        let lit = match &self.shade {
            Some(s) => s.lit(add(p, mul(n, 0.35))),
            None => 1.0,
        };
        let open = open * open * 0.55 + open * 0.45;
        let key = ((sun + 0.18) / 1.18).max(0.0) * lit;
        let sky = (0.62 + 0.38 * n[1]) * open;
        let front = dot(n, eye).max(0.0) * open;
        let total = if self.flat { 0.55 + 0.45 * ((sun + 0.18) / 1.18).max(0.0) / 0.62 } else { 0.70 * key + 0.40 * sky + 0.16 * front + 0.02 };
        let total = if inner { total * 0.72 } else { total };
        let mut out = mul(rgb, total);
        // The fuzz on the cloth catches light at the edges; that is what shapes dark cloth.
        let rim = (1.0 - dot(n, eye).max(0.0)).powi(3) * open * if self.flat { 0.0 } else { 0.08 } * (1.0 - shine);
        out = add(out, [rim + if self.flat { 0.0 } else { 0.014 * key * (1.0 - shine) }; 3]);
        if shine > 0.0 {
            let half = unit(add(self.sun, eye));
            let s = dot(n, half).max(0.0).powf(tight) * shine * lit;
            // A soft window above.
            let r = sub(mul(n, 2.0 * dot(n, eye)), eye);
            let w = smooth(0.35, 0.95, r[1] * 0.8 + r[2] * 0.2) * shine * 0.16 * open;
            out = add(out, [s * 0.55 + w; 3]);
        }
        out
    }
}

/// What lies under a pixel: the panel and the place on it. Inside faces count too.
pub fn pick(g: &Garment, view: &View, w: usize, h: usize, at: V2) -> Option<(usize, V2)> {
    if let View::Flat { scale, from } = view {
        let (lay, _) = lay_out(g);
        let p = [(at[0] - from[0]) / scale.max(1e-6), (from[1] - at[1]) / scale.max(1e-6)];
        return g.panels.iter().enumerate().find_map(|(i, panel)| {
            let uv = sub2(p, lay[i]);
            let l: Vec<V2> = panel.loops.first()?.iter().map(|q| q.0).collect();
            crate::drape::inside(&l, uv).then_some((i, uv))
        });
    }
    let View::Around(cam) = view else { return None };
    let lens = Lens::new(g, cam, w, h);
    let mut best: Option<(f32, usize, V2)> = None;
    for t in &g.tris {
        let v = t.map(|i| g.verts[i as usize]);
        let q = v.map(|v| lens.project(v.p));
        if q.iter().any(|p| p[2] == f32::MIN) {
            continue;
        }
        // The pixel moved to 0, 0 of a 1 × 1 picture.
        let r = q.map(|p| [p[0] - at[0] + 0.5, p[1] - at[1] + 0.5, p[2]]);
        cover(&r, 1, 0..1, |_, b| {
            let s = [b[0] * r[0][2], b[1] * r[1][2], b[2] * r[2][2]];
            let z = s[0] + s[1] + s[2];
            if best.is_none_or(|b| z > b.0) {
                let uv = [0, 1].map(|k| (s[0] * v[0].uv[k] + s[1] * v[1].uv[k] + s[2] * v[2].uv[k]) / z);
                best = Some((z, v[0].panel as usize, uv));
            }
        });
    }
    best.map(|b| (b.1, b.2))
}

/// Where a place on a panel is drawn, when it faces the viewer or not.
pub fn place(g: &Garment, view: &View, w: usize, h: usize, panel: usize, uv: V2) -> Option<V2> {
    if let View::Flat { scale, from } = view {
        let (lay, _) = lay_out(g);
        let a = lay.get(panel)?;
        return Some([from[0] + (uv[0] + a[0]) * scale, from[1] - (uv[1] + a[1]) * scale]);
    }
    let View::Around(cam) = view else { return None };
    let v = g.verts.iter().filter(|v| v.panel as usize == panel).min_by(|a, b| dist2(a.uv, uv).total_cmp(&dist2(b.uv, uv)))?;
    let p = Lens::new(g, cam, w, h).project(v.p);
    (p[2] != f32::MIN).then_some([p[0], p[1]])
}

/// How the cloth around a place on a panel lies in the picture: where that place is, and what 1 cm
/// to the right and 1 cm up on the panel are there. `None` when it faces away.
pub fn lie(g: &Garment, view: &View, w: usize, h: usize, panel: usize, uv: V2, reach: f32) -> Option<[V2; 3]> {
    if let View::Flat { scale, .. } = view {
        return Some([place(g, view, w, h, panel, uv)?, [*scale, 0.0], [0.0, -scale]]);
    }
    let View::Around(cam) = view else { return None };
    let lens = Lens::new(g, cam, w, h);
    let mut near: Vec<(f32, &crate::Vertex)> = g.verts.iter().filter(|v| v.panel as usize == panel).map(|v| (dist2(v.uv, uv), v)).collect();
    near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let n = near.partition_point(|v| v.0 < reach).max(12).min(near.len());
    // The straight map that fits the folds around it best.
    let pairs: Vec<(V2, V3)> = near[..n].iter().map(|(_, v)| (sub2(v.uv, uv), lens.project(v.p))).filter(|p| p.1[2] != f32::MIN).collect();
    let k = 1.0 / pairs.len().max(1) as f32;
    let (mut a, mut b) = ([0.0f32; 2], [0.0f32; 2]);
    for (q, p) in &pairs {
        (0..2).for_each(|i| (a[i], b[i]) = (a[i] + q[i] * k, b[i] + p[i] * k));
    }
    let (mut xx, mut xy, mut yy, mut to) = (0.0, 0.0, 0.0, [[0.0f32; 2]; 2]);
    for (q, p) in &pairs {
        let (q, p) = (sub2(*q, a), [p[0] - b[0], p[1] - b[1]]);
        (xx, xy, yy) = (xx + q[0] * q[0], xy + q[0] * q[1], yy + q[1] * q[1]);
        (0..2).for_each(|i| (0..2).for_each(|j| to[i][j] += q[i] * p[j]));
    }
    let det = xx * yy - xy * xy;
    if det <= 1e-6 {
        return None;
    }
    let right = [0, 1].map(|j| (to[0][j] * yy - to[1][j] * xy) / det);
    let up = [0, 1].map(|j| (to[1][j] * xx - to[0][j] * xy) / det);
    let at = [0, 1].map(|j| b[j] - a[0] * right[j] - a[1] * up[j]);
    // Seen from the front the picture's y runs down, so the turn from right to up is negative.
    let turn = right[0] * up[1] - right[1] * up[0];
    (turn < -0.1 * len2(right) * len2(up)).then_some([at, right, up])
}

/// The uppermost artwork at a place on a panel; `aspects` are the pictures' heights over widths.
pub fn art_at(g: &Garment, look: &Look, aspects: &[f32], panel: usize, uv: V2) -> Option<usize> {
    look.art.iter().enumerate().rev().filter(|(_, a)| !a.hidden).find_map(|(i, a)| {
        let home = g.find(&a.panel)?;
        let aspect = *aspects.get(a.picture)?;
        let slides = if a.over { g.slides(home, |uv| a.covers(aspect, uv)) } else { vec![(home, Slide::STAY)] };
        slides.iter().filter(|(p, _)| *p == panel).any(|(_, s)| a.covers(aspect, s.apply(uv))).then_some(i)
    })
}

impl Art {
    /// A place on the panel, measured from the artwork's middle along its own sides.
    pub fn unturned(&self, uv: V2) -> V2 {
        let (q, (s, c)) = (sub2(uv, self.at), self.turn.to_radians().sin_cos());
        [c * q[0] + s * q[1], c * q[1] - s * q[0]]
    }
    /// Whether it covers a place on its panel, also beyond the panel's edge.
    pub fn covers(&self, aspect: f32, uv: V2) -> bool {
        let q = self.unturned(uv);
        q[0].abs() <= self.width / 2.0 && q[1].abs() <= self.width / 2.0 * aspect
    }
    /// And back.
    pub fn turned(&self, p: V2) -> V2 {
        let (s, c) = self.turn.to_radians().sin_cos();
        [self.at[0] + c * p[0] - s * p[1], self.at[1] + s * p[0] + c * p[1]]
    }
}
