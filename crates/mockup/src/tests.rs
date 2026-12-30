use crate::math::*;
use crate::model::{Cutting, between};
use crate::*;

fn camera() -> View {
    View::Around(Camera::default())
}

fn red() -> Picture {
    Picture::new(8, 8, &[230, 20, 20, 255].repeat(64)).unwrap()
}

fn count(px: &[u8], f: impl Fn(&[u8]) -> bool) -> usize {
    px.as_chunks::<4>().0.iter().filter(|p| f(*p)).count()
}

#[test]
fn every_garment_drapes_whole() {
    for k in Kind::ALL {
        let g = drape::garment(k, Fit::default()).unwrap();
        // Bag straps carry everything on a few stitches, so they give most.
        // No stitch is torn: edges keep about the length they have on the panel.
        let mut off: Vec<f32> =
            g.tris.iter().map(|t| t.map(|i| g.verts[i as usize])).map(|v| len(sub(v[0].p, v[1].p)) / dist2(v[0].uv, v[1].uv).max(1e-3)).collect();
        off.sort_by(f32::total_cmp);
        let (mid, most) = (off[off.len() / 2], off[off.len() * 995 / 1000]);
        assert!((0.9..1.1).contains(&mid) && most < 2.2, "{k:?} {mid} {most}");
        assert!(!g.seams.is_empty() && g.find("Front").is_some(), "{k:?}");
        let tall = g.hi[1] - g.lo[1];
        assert!((40.0..120.0).contains(&tall), "{k:?} {tall}");
        for p in &g.panels {
            assert_eq!(p.loops.len(), 1, "{k:?} {}", p.name);
        }
    }
}

#[test]
fn the_same_cut_gives_the_same_folds_and_fit_changes_it() {
    let a = drape::garment(Kind::Tee, Fit::default()).unwrap();
    let b = drape::garment(Kind::Tee, Fit::default()).unwrap();
    assert_eq!(a.verts, b.verts);
    let long = drape::garment(Kind::Tee, Fit { length: 1.2, ..Default::default() }).unwrap();
    assert!(long.hi[1] - long.lo[1] > a.hi[1] - a.lo[1] + 8.0);
    assert!(drape::garment(Kind::Tee, Fit { length: f32::NAN, width: 1e9, sleeve: -4.0 }).is_some());
}

#[test]
fn artwork_shows_wraps_over_seams_and_stops_when_told() {
    let g = drape::garment(Kind::Tee, Fit::default()).unwrap();
    let pics = [red()];
    let is_red = |p: &[u8]| p[3] > 200 && p[0] > 90 && p[1] < 60 && p[2] < 60;
    let mut look = Look { art: vec![Art { width: 72.0, at: [0.0, -40.0], ..Default::default() }], ..Default::default() };
    let back = View::Around(Camera { yaw: 180.0, ..Default::default() });
    let seen = |look: &Look, v: &View| count(&render::draw(&g, look, &pics, v, 200, 200, 1), is_red);
    assert!(seen(&look, &camera()) > 4000);
    // Wider than the front: the rest is on the back.
    assert!(seen(&look, &back) > 100);
    look.art[0].over = false;
    assert_eq!(seen(&look, &back), 0);
    look.art[0].panel = "Nowhere".into();
    assert_eq!(seen(&look, &camera()), 0);
}

#[test]
fn print_kinds_differ() {
    let g = drape::garment(Kind::Tee, Fit::default()).unwrap();
    let pics = [red()];
    let v = View::Around(Camera { zoom: 5.0, pan: [0.0, 0.5], ..Default::default() });
    let shots: Vec<Vec<u8>> = Print::ALL
        .iter()
        .map(|p| render::draw(&g, &Look { art: vec![Art { print: *p, ..Default::default() }], ..Default::default() }, &pics, &v, 160, 160, 1))
        .collect();
    for (i, a) in shots.iter().enumerate() {
        for (j, b) in shots.iter().enumerate().skip(i + 1) {
            let d: f32 = a.iter().zip(b).map(|(a, b)| f32::from(a.abs_diff(*b))).sum::<f32>() / a.len() as f32;
            assert!(d > 1.0, "{:?} and {:?}: {d}", Print::ALL[i], Print::ALL[j]);
        }
    }
}

#[test]
fn a_picked_place_is_drawn_where_it_was_picked() {
    let g = drape::garment(Kind::Tee, Fit::default()).unwrap();
    let (panel, uv) = render::pick(&g, &camera(), 400, 400, [200.0, 200.0]).unwrap();
    assert_eq!(g.panels[panel].name, "Front");
    let p = render::place(&g, &camera(), 400, 400, panel, uv).unwrap();
    assert!(dist2(p, [200.0, 200.0]) < 6.0, "{p:?}");
    let flat = View::Flat { scale: 3.0, from: [10.0, 10.0] };
    let p = render::place(&g, &flat, 600, 400, panel, uv).unwrap();
    let (q, back) = render::pick(&g, &flat, 600, 400, p).unwrap();
    assert!(q == panel && dist2(back, uv) < 0.01);
    assert!(render::pick(&g, &camera(), 400, 400, [1.0, 1.0]).is_none());
}

/// A box as an OBJ, as tall as 2.
fn cube() -> String {
    let mut s = String::new();
    for i in 0..8 {
        s += &format!("v {} {} {}\n", i & 1, (i >> 1 & 1) * 2, i >> 2 & 1);
    }
    s + "f 1 3 4 2\nf 5 6 8 7\nf 1 2 6 5\nf 3 7 8 4\nf 1 5 7 3\nf 2 4 8 6\n"
}

#[test]
fn a_model_is_cut_at_its_folds_and_laid_flat() {
    let m = model::read("box.obj", cube().as_bytes()).unwrap();
    let mut cut = Cutting { height: 20.0, ..Default::default() };
    let g = m.garment("Box", &cut).unwrap();
    assert_eq!(g.panels.len(), 6);
    let f = &g.panels[g.find("Front").unwrap()];
    assert!((f.hi[1] - f.lo[1] - 20.0).abs() < 0.1 && (f.hi[0] - f.lo[0] - 10.0).abs() < 0.1, "{f:?}");
    // The front and its left side joined by hand lie flat side by side.
    cut.joins = between(&g, g.find("Front").unwrap(), g.find("Left").unwrap());
    let g = m.garment("Box", &cut).unwrap();
    assert_eq!(g.panels.len(), 5);
    let widest = g.panels.iter().map(|p| p.hi[0] - p.lo[0]).fold(0.0, f32::max);
    assert!((widest - 20.0).abs() < 0.3, "{widest}");
    // And cut apart again.
    cut.cuts = cut.joins.clone();
    assert_eq!(m.garment("Box", &cut).unwrap().panels.len(), 6);
}

#[test]
fn a_round_model_gets_a_front_and_a_back() {
    let n = 24;
    let mut s = String::from("solid ball\n");
    let at = |i: usize, j: usize| {
        let (a, b) = (i as f32 / n as f32 * 6.283_185_5, j as f32 / n as f32 * std::f32::consts::PI);
        if j == 0 || j == n {
            [0.0, b.cos().round(), 0.0]
        } else {
            [b.sin() * ((i % n) as f32 / n as f32 * 6.283_185_5).cos(), b.cos(), -b.sin() * ((i % n) as f32 / n as f32 * 6.283_185_5).sin() + a * 0.0]
        }
    };
    for i in 0..n {
        for j in 0..n {
            for t in [[at(i, j), at(i, j + 1), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i + 1, j)]] {
                s += "facet\n";
                t.iter().for_each(|p| s += &format!("vertex {} {} {}\n", p[0], p[1], p[2]));
            }
        }
    }
    let m = model::read("ball.stl", s.as_bytes()).unwrap();
    let g = m.garment("Ball", &Cutting::default()).unwrap();
    assert_eq!(g.panels.len(), 2);
    assert!(g.find("Front").is_some() && g.find("Back").is_some());
    assert!(!m.way(0, 40).is_empty());
}

#[test]
fn a_tapered_tube_is_opened_and_a_brim_stays_whole() {
    let mut s = String::new();
    for (r, y) in [(1.7f32, 0.0f32), (1.0, 0.3), (0.85, 1.3)] {
        for i in 0..36 {
            let a = i as f32 / 18.0 * std::f32::consts::PI;
            s += &format!("v {} {y} {}\n", r * a.cos(), -r * a.sin());
        }
    }
    for ring in 0..2 {
        for i in 0..36 {
            let (a, b) = (ring * 36 + i + 1, ring * 36 + (i + 1) % 36 + 1);
            s += &format!("f {a} {b} {} {}\n", b + 36, a + 36);
        }
    }
    let m = model::read("hat.obj", s.as_bytes()).unwrap();
    let mut cut = Cutting { height: 30.0, ..Default::default() };
    let g = m.garment("Hat", &cut).unwrap();
    let mut names: Vec<_> = g.panels.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Back", "Front", "Top"]);
    // The front is as wide as half the way round.
    let f = &g.panels[g.find("Front").unwrap()];
    let half = 0.925 * std::f32::consts::PI * 30.0 / 1.3;
    assert!((f.hi[0] - f.lo[0] - half).abs() < half * 0.12, "{} {half}", f.hi[0] - f.lo[0]);
    // Cut open by hand it is one long piece.
    let knot = |y: f32| g.verts.iter().filter(|v| (v.p[1] - y).abs() < 0.1).min_by(|a, b| a.p[2].total_cmp(&b.p[2])).unwrap().knot;
    cut.cuts = m.way(knot(15.0), knot(15.0 - 30.0 / 1.3));
    let g = m.garment("Hat", &cut).unwrap();
    assert_eq!(g.panels.len(), 2);
    let wide = g.panels.iter().find(|p| p.name != "Top").map(|p| (p.hi[0] - p.lo[0]).max(p.hi[1] - p.lo[1])).unwrap();
    assert!(wide > half * 1.5, "{wide} {half}");
}

#[test]
fn artwork_reaches_a_sleeve_once() {
    let g = drape::garment(Kind::Tee, Fit::default()).unwrap();
    let front = g.find("Front").unwrap();
    let f = &g.panels[front];
    // By the armpit, where the front, the back and the sleeve meet.
    let a = Art { at: [f.hi[0] - 6.0, (f.lo[1] + f.hi[1]) / 2.0 + 10.0], width: 30.0, ..Default::default() };
    let ways = g.slides(front, |uv| a.covers(1.0, uv));
    let sleeve = ways.iter().filter(|w| g.panels[w.0].name.contains("Sleeve")).count();
    assert_eq!(sleeve, 1);
    // Text on the front half of a sleeve goes on over the front, not on the back as well.
    let home = g.find("Left Sleeve").unwrap();
    let to_front = g.seams.iter().find(|s| s.from == home && s.to == front).unwrap();
    let a = Art { at: to_front.along[to_front.along.len() / 2].0, width: 14.0, ..Default::default() };
    let names: Vec<&str> = g.slides(home, |uv| a.covers(0.2, uv)).iter().map(|w| g.panels[w.0].name.as_str()).collect();
    assert_eq!(names, ["Left Sleeve", "Front"]);
}

#[test]
fn a_panel_lies_in_the_picture_where_it_is_drawn() {
    let g = drape::garment(Kind::Tee, Fit::default()).unwrap();
    let (panel, uv) = render::pick(&g, &camera(), 400, 400, [200.0, 200.0]).unwrap();
    let [at, right, up] = render::lie(&g, &camera(), 400, 400, panel, uv, 8.0).unwrap();
    assert!(dist2(at, [200.0, 200.0]) < 6.0, "{at:?}");
    assert!(right[0] > 1.0 && up[1] < -1.0, "{right:?} {up:?}");
    let back = View::Around(Camera { yaw: 180.0, ..Default::default() });
    assert!(render::lie(&g, &back, 400, 400, panel, uv, 8.0).is_none());
}

#[test]
fn broken_files_are_refused() {
    assert!(file::read(b"SGAR").is_none());
    assert!(file::read(b"SGAR\x03\0\0\0\xff\xff\xff\xff").is_none());
    assert!(model::read("a.obj", b"v 1 2\nf 1 2 3").is_none());
    assert!(model::read("a.obj", b"f 1 2 3").is_none());
    assert!(model::read("a.stl", &[0xff; 200]).is_none());
    assert!(Picture::new(3, 3, &[0; 4]).is_none());
}
