//! The built-in garments as flat panels, in cm, and how the panels stand around the body before
//! they are sewn. Panels run counterclockwise seen from the outside, so two edges sewn together
//! always run against each other.

use serde::{Deserialize, Serialize};

use crate::math::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    #[default]
    Tee,
    Oversize,
    LongSleeve,
    Sweatshirt,
    Hoodie,
    Tank,
    Tote,
}

impl Kind {
    pub const ALL: [Kind; 7] = [Kind::Tee, Kind::Oversize, Kind::LongSleeve, Kind::Sweatshirt, Kind::Hoodie, Kind::Tank, Kind::Tote];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Tee => "T-Shirt",
            Kind::Oversize => "Oversize Tee",
            Kind::LongSleeve => "Long Sleeve",
            Kind::Sweatshirt => "Sweatshirt",
            Kind::Hoodie => "Hoodie",
            Kind::Tank => "Tank Top",
            Kind::Tote => "Tote Bag",
        }
    }
}

/// How it is cut, as shares of the usual size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fit {
    pub length: f32,
    pub width: f32,
    pub sleeve: f32,
}

impl Default for Fit {
    fn default() -> Self {
        Fit { length: 1.0, width: 1.0, sleeve: 1.0 }
    }
}

impl Fit {
    pub fn sane(self) -> Fit {
        let s = |v: f32| if v.is_finite() { v.clamp(0.7, 1.4) } else { 1.0 };
        Fit { length: s(self.length), width: s(self.width), sleeve: s(self.sleeve) }
    }
}

/// One side of a panel; edges with the same seam name are sewn together.
pub(crate) struct Edge {
    pub pts: Vec<V2>,
    pub seam: Option<String>,
}

/// Where a panel stands around the body before it is sewn.
#[derive(Clone, Copy)]
pub(crate) enum Stand {
    Front(f32),
    Back(f32),
    /// Around an arm: the side, the panel's half width and how far down the arm its lower edge is.
    Arm(f32, f32, f32),
    /// Around the neck, starting at the back.
    Neck(f32),
    /// Around the hips, starting at the side: its length and height.
    Hips(f32, f32),
    Hood(f32),
    /// A bag's side and a strap, by its side and length.
    Bag(f32),
    Strap(f32, f32, f32),
    Pocket(f32),
}

pub(crate) struct Piece {
    pub name: String,
    pub rib: bool,
    pub edges: Vec<Edge>,
    pub stand: Stand,
}

/// Down the arm, for the wearer's left (+x).
pub(crate) const ARM: V2 = [0.62, -0.784_6];
pub(crate) const SHOULDER: V2 = [17.0, -7.5];

impl Stand {
    pub fn at(&self, p: V2) -> V3 {
        let (x, y) = (p[0], p[1]);
        let sheet = |half: f32, sign: f32| {
            let k = (1.0 - (x / (half * 1.02)).powi(2)).max(0.0).sqrt();
            let deep = 14.0 * smooth(4.0, -16.0, y) + 2.5;
            [sign * x * 0.9, y + 2.0, sign * deep * k]
        };
        match *self {
            Stand::Front(half) => sheet(half, 1.0),
            Stand::Back(half) => sheet(half, -1.0),
            Stand::Arm(side, half, down) => {
                let a = x / half * std::f32::consts::PI;
                let (r, along) = (half / std::f32::consts::PI, down - y);
                let c = [SHOULDER[0] + ARM[0] * along, SHOULDER[1] + ARM[1] * along];
                [side * (c[0] - ARM[1] * a.cos() * r), c[1] + ARM[0] * a.cos() * r, -side * a.sin() * r]
            }
            Stand::Neck(l) => {
                let a = x / l * std::f32::consts::TAU;
                [-a.sin() * 9.5, y + 1.5 - 3.5 * (1.0 - a.cos()), -a.cos() * 8.5 + 1.0]
            }
            Stand::Hips(l, low) => {
                let a = x / l * std::f32::consts::TAU;
                [-a.cos() * 21.0, low + y, a.sin() * 15.0]
            }
            Stand::Hood(side) => {
                // Forward on the panel is forward on the body; it leans over to lie on the back.
                let bow = (y / 32.0).clamp(0.0, 1.0);
                let (s, c) = (smooth(-2.0, 22.0, y) * 1.9).sin_cos();
                let z = side * -x + 7.0;
                [side * (9.5 - 4.0 * bow * bow), 2.0 + y * c + z * s * 0.6, z * c - y * s - 7.0]
            }
            Stand::Bag(sign) => [sign * x, y, sign * 1.5 * (1.0 - (x / 20.0).powi(2)).max(0.0) * smooth(0.0, -12.0, y)],
            Stand::Strap(sign, reach, l) => {
                // An upside-down U.
                let t = y / l;
                let (c, u) = ((t * std::f32::consts::PI).cos(), (t * std::f32::consts::PI).sin());
                [sign * (x - reach) * c, u * (l * 0.42 - x), sign * 0.4]
            }
            Stand::Pocket(half) => {
                let mut s = sheet(half, 1.0);
                s[2] += 1.2;
                s
            }
        }
    }
}

fn curve(a: V2, b: V2, c: V2, d: V2) -> Vec<V2> {
    (0..=40)
        .map(|i| {
            let t = i as f32 / 40.0;
            let u = 1.0 - t;
            let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            [0, 1].map(|k| a[k] * w[0] + b[k] * w[1] + c[k] * w[2] + d[k] * w[3])
        })
        .collect()
}
pub(crate) fn length(p: &[V2]) -> f32 {
    p.windows(2).map(|w| dist2(w[0], w[1])).sum()
}
fn edge(pts: Vec<V2>, seam: Option<String>) -> Edge {
    Edge { pts, seam }
}
fn mirrored(p: &[V2]) -> Vec<V2> {
    p.iter().rev().map(|q| [-q[0], q[1]]).collect()
}
fn side(s: f32) -> &'static str {
    if s > 0.0 { "left" } else { "right" }
}

/// Sizes of a top, cm.
struct Top {
    half: f32,
    length: f32,
    shoulder: f32,
    armhole: f32,
    neck: f32,
    drop: f32,
    /// How far the shoulder falls.
    fall: f32,
    /// Sleeve length and half its lower opening; no sleeve below 1.
    sleeve: f32,
    cuff: f32,
    cap: f32,
    ribs: bool,
    hood: bool,
}

pub(crate) fn pieces(kind: Kind, fit: Fit) -> Vec<Piece> {
    let fit = fit.sane();
    let tee = Top {
        half: 26.5,
        length: 71.0,
        shoulder: 23.0,
        armhole: 24.0,
        neck: 9.2,
        drop: 9.5,
        fall: 5.0,
        sleeve: 11.5,
        cuff: 17.5,
        cap: 10.5,
        ribs: false,
        hood: false,
    };
    let top = match kind {
        Kind::Tote => return tote(fit),
        Kind::Tee => tee,
        Kind::Oversize => {
            Top { half: 31.0, length: 74.0, shoulder: 28.5, armhole: 27.0, neck: 9.4, drop: 9.0, fall: 6.5, sleeve: 16.0, cuff: 21.0, cap: 5.5, ..tee }
        }
        Kind::LongSleeve => Top { sleeve: 48.0, cuff: 10.5, ..tee },
        Kind::Sweatshirt => {
            Top { half: 29.0, length: 63.0, shoulder: 25.0, armhole: 26.0, neck: 9.6, drop: 9.0, sleeve: 45.0, cuff: 13.0, cap: 9.0, ribs: true, ..tee }
        }
        Kind::Hoodie => Top {
            half: 30.0,
            length: 63.0,
            shoulder: 25.5,
            armhole: 26.5,
            neck: 10.0,
            drop: 9.5,
            sleeve: 45.0,
            cuff: 13.0,
            cap: 9.0,
            ribs: true,
            hood: true,
            ..tee
        },
        Kind::Tank => Top { half: 25.0, shoulder: 14.5, armhole: 26.0, neck: 10.0, drop: 14.0, fall: 2.6, sleeve: 0.0, ..tee },
    };
    shirt(Top { half: top.half * fit.width, length: top.length * fit.length, sleeve: top.sleeve * fit.sleeve, ..top })
}

fn shirt(t: Top) -> Vec<Piece> {
    let mut out = Vec::new();
    let tip = [t.shoulder, -t.fall];
    let under = [t.half, -t.armhole];
    let hem = t.half * if t.ribs { 0.97 } else { 1.0 };
    let arm = |front: bool| {
        // The front is cut a little deeper than the back.
        let deep = if front { 0.6 } else { 0.0 };
        let tank = if t.sleeve < 1.0 { 3.5 } else { 0.0 };
        curve(under, [t.half - 4.0 - (t.half - t.shoulder) * 0.4, -t.armhole], [t.shoulder - 1.6 - deep - tank, -t.armhole * 0.62], tip)
    };
    let neck = |drop: f32| {
        let right = curve([t.neck, 0.0], [t.neck * 0.93, -drop * 0.62], [t.neck * 0.55, -drop], [0.0, -drop]);
        let left = mirrored(&right);
        (right, left)
    };
    let mut around = Vec::new();
    for front in [true, false] {
        let s = if front { 1.0 } else { -1.0 };
        let which = if front { "front" } else { "back" };
        let ribbed = t.ribs.then(|| format!("hem {which}"));
        let sleeved = |s: f32| (t.sleeve >= 1.0).then(|| format!("arm {which} {}", side(s)));
        let a = arm(front);
        let (nr, nl) = neck(if front { t.drop } else { 2.4 });
        around.push((length(&nr), front));
        // The middle of the neck is where a hood's halves, or a band's ends, meet.
        let necked = |s: f32| (t.sleeve >= 1.0).then(|| format!("neck {which} {}", side(s)));
        out.push(Piece {
            name: if front { "Front" } else { "Back" }.into(),
            rib: false,
            stand: if front { Stand::Front(t.half) } else { Stand::Back(t.half) },
            edges: vec![
                edge(vec![[-hem, -t.length], [hem, -t.length]], ribbed),
                edge(vec![[hem, -t.length], under], Some(format!("side {}", side(s)))),
                edge(a.clone(), sleeved(s)),
                edge(vec![tip, [t.neck, 0.0]], Some(format!("shoulder {}", side(s)))),
                edge(nr, necked(s)),
                edge(nl, necked(-s)),
                edge(vec![[-t.neck, 0.0], [-tip[0], tip[1]]], Some(format!("shoulder {}", side(-s)))),
                edge(mirrored(&a), sleeved(-s)),
                edge(vec![[-under[0], under[1]], [-hem, -t.length]], Some(format!("side {}", side(-s)))),
            ],
        });
    }
    if t.sleeve >= 1.0 {
        // The sleeve is as wide as its cap needs to go around the armhole.
        let need = [length(&arm(true)), length(&arm(false))];
        let cap = |w: f32| curve([w, t.sleeve], [w * 0.62, t.sleeve], [w * 0.42, t.sleeve + t.cap], [0.0, t.sleeve + t.cap]);
        let (mut lo, mut hi) = (5.0, 60.0);
        for _ in 0..40 {
            let w = (lo + hi) / 2.0;
            if length(&cap(w)) * 2.0 < need[0] + need[1] { lo = w } else { hi = w }
        }
        let w = lo;
        let cuff = t.cuff.min(w);
        // A dropped shoulder sets the sleeve further down the arm.
        let out_by = (t.shoulder - 22.0).max(0.0);
        for s in [1.0, -1.0] {
            let half = |x: f32| format!("arm {} {}", if x * s > 0.0 { "back" } else { "front" }, side(s));
            let c = cap(w);
            out.push(Piece {
                name: if s > 0.0 { "Left Sleeve" } else { "Right Sleeve" }.into(),
                rib: false,
                stand: Stand::Arm(s, w, t.sleeve + t.cap - 3.0 + out_by),
                edges: vec![
                    edge(vec![[-cuff, 0.0], [cuff, 0.0]], t.ribs.then(|| format!("cuff {}", side(s)))),
                    edge(vec![[cuff, 0.0], [w, t.sleeve]], Some(format!("under {}", side(s)))),
                    edge(c.clone(), Some(half(1.0))),
                    edge(mirrored(&c), Some(half(-1.0))),
                    edge(vec![[-w, t.sleeve], [-cuff, 0.0]], Some(format!("under {}", side(s)))),
                ],
            });
            if t.ribs {
                let k = 8.6;
                out.push(band(
                    &format!("{} Cuff", if s > 0.0 { "Left" } else { "Right" }),
                    Stand::Arm(s, k, t.sleeve + t.cap + 3.5 + out_by),
                    -k,
                    k,
                    6.5,
                    vec![(1.0, format!("cuff {}", side(s)))],
                ));
            }
        }
        let (front, back) = (around.iter().filter(|a| a.1).map(|a| a.0).sum::<f32>(), around.iter().filter(|a| !a.1).map(|a| a.0).sum::<f32>());
        if t.hood {
            hood(&mut out, front, back, t.half);
        } else {
            // From the middle of the back around the wearer's right.
            let l = (front + back) * 2.0 * 0.86;
            let parts = [(back, "back right"), (front, "front right"), (front, "front left"), (back, "back left")];
            out.push(band("Neck Rib", Stand::Neck(l), 0.0, l, if t.ribs { 2.6 } else { 2.0 }, parts.map(|(w, n)| (w, format!("neck {n}"))).into()));
        }
    }
    if t.ribs {
        let l = t.half * 4.0 * 0.8;
        let parts = vec![(1.0, "hem back".into()), (1.0, "hem front".into())];
        out.push(band("Hem Rib", Stand::Hips(l, -t.length - 6.5), 0.0, l, 6.5, parts));
    }
    out
}

/// A strip of ribbing sewn along one long edge and to itself at the ends.
fn band(name: &str, stand: Stand, x0: f32, x1: f32, h: f32, along: Vec<(f32, String)>) -> Piece {
    let upper = matches!(stand, Stand::Arm(..) | Stand::Hips(..));
    let all: f32 = along.iter().map(|a| a.0).sum();
    let end = Some(format!("ends {name}"));
    let (from, to, y) = if upper { (x1, x0, h) } else { (x0, x1, 0.0) };
    let mut at = from;
    let sewn: Vec<Edge> = along
        .into_iter()
        .map(|(w, n)| {
            let next = at + (to - from) * w / all;
            let e = edge(vec![[at, y], [next, y]], Some(n));
            at = next;
            e
        })
        .collect();
    let (right, left) = (edge(vec![[x1, 0.0], [x1, h]], end.clone()), edge(vec![[x0, h], [x0, 0.0]], end));
    let edges = if upper {
        let mut v = vec![edge(vec![[x0, 0.0], [x1, 0.0]], None), right];
        v.extend(sewn);
        v.push(left);
        v
    } else {
        let mut v = sewn;
        v.extend([right, edge(vec![[x1, h], [x0, h]], None), left]);
        v
    };
    Piece { name: name.into(), rib: true, edges, stand }
}

/// Two halves meeting over the head, and a front pocket.
fn hood(out: &mut Vec<Piece>, front: f32, back: f32, half: f32) {
    for s in [1.0f32, -1.0] {
        // Seen from the wearer's left, forward is to the left.
        let f = -s;
        let n = (front + back) * 0.98;
        let cut = n * back / (front + back);
        // From the back of the neck forward, up the face, over the head and down the back.
        let base: Vec<V2> = (0..=20).map(|i| i as f32 / 20.0).map(|t| [f * (-9.0 + n * t), -5.5 * smooth(0.3, 1.0, t)]).collect();
        let split = base.iter().position(|p| (p[0] * f + 9.0) >= cut).unwrap_or(8).clamp(1, 19);
        let chin = base[20];
        let brow = [f * 13.0, 33.0];
        let face = curve(chin, [chin[0] * 0.98, 8.0], [f * 15.5, 22.0], brow);
        let crown = curve(brow, [f * 2.0, 36.5], [f * -14.5, 33.0], [f * -13.0, 17.0]);
        let nape = curve([f * -13.0, 17.0], [f * -12.3, 9.0], [f * -9.2, 5.0], base[0]);
        let over: Vec<V2> = crown.into_iter().chain(nape.into_iter().skip(1)).collect();
        let mut edges = vec![
            edge(base[..=split].to_vec(), Some(format!("neck back {}", side(s)))),
            edge(base[split..].to_vec(), Some(format!("neck front {}", side(s)))),
            edge(face, None),
            edge(over, Some("crown".into())),
        ];
        if f < 0.0 {
            // Forward is to the left: the same outline runs clockwise.
            edges.reverse();
            edges.iter_mut().for_each(|e| e.pts.reverse());
        }
        out.push(Piece { name: if s > 0.0 { "Hood Left" } else { "Hood Right" }.into(), rib: false, edges, stand: Stand::Hood(s) });
    }
    let (top, wide, low, high) = (11.0, 17.5, -60.0, -39.0);
    let mid = -48.0;
    let line = |a: V2, b: V2, n: &str| edge(vec![a, b], Some(n.into()));
    out.push(Piece {
        name: "Pocket".into(),
        rib: false,
        stand: Stand::Pocket(half),
        edges: vec![
            line([-wide, low], [wide, low], "on pocket low"),
            line([wide, low], [wide, mid], "on pocket right"),
            edge(vec![[wide, mid], [top, high]], None),
            line([top, high], [-top, high], "on pocket top"),
            edge(vec![[-top, high], [-wide, mid]], None),
            line([-wide, mid], [-wide, low], "on pocket left"),
        ],
    });
}

fn tote(fit: Fit) -> Vec<Piece> {
    let (w, h) = (19.0 * fit.width, 41.0 * fit.length);
    let (reach, strap, l) = (w * 0.48, 1.3, 62.0 * fit.sleeve);
    let mut out = Vec::new();
    for front in [true, false] {
        let s = if front { 1.0 } else { -1.0 };
        let which = if front { "front" } else { "back" };
        let top = [w, reach + strap, reach - strap, -reach + strap, -reach - strap, -w];
        let ends = [None, Some("right"), None, Some("left"), None];
        let mut edges = vec![edge(vec![[-w, -h], [w, -h]], Some("bottom".into())), edge(vec![[w, -h], [w, 0.0]], Some(format!("side {}", side(s))))];
        edges.extend(top.windows(2).zip(ends).map(|(x, n)| edge(vec![[x[0], 0.0], [x[1], 0.0]], n.map(|n| format!("strap {which} {n}")))));
        edges.push(edge(vec![[-w, 0.0], [-w, -h]], Some(format!("side {}", side(-s)))));
        out.push(Piece { name: if front { "Front" } else { "Back" }.into(), rib: false, edges, stand: Stand::Bag(s) });
        out.push(Piece {
            name: if front { "Front Strap" } else { "Back Strap" }.into(),
            rib: false,
            stand: Stand::Strap(s, reach, l),
            edges: vec![
                edge(vec![[-strap, 0.0], [strap, 0.0]], Some(format!("strap {which} left"))),
                edge(vec![[strap, 0.0], [strap, l]], None),
                edge(vec![[strap, l], [-strap, l]], Some(format!("strap {which} right"))),
                edge(vec![[-strap, l], [-strap, 0.0]], None),
            ],
        });
    }
    out
}
