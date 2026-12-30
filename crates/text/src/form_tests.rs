use photocraft_doc::{Knot, Subpath, TextLayer};
use photocraft_geom::Rect;

use super::*;
use crate::TextEngine;

fn layer(text: &str, form: TextForm) -> TextLayer {
    TextLayer { text: text.into(), size_pt: 40.0, form: Some(form), ..Default::default() }
}

fn drawn(t: &TextLayer) -> Rect {
    let mut e = TextEngine::new();
    let r = e.render(t, 72.0, photocraft_color::PixelFormat::RGBA8).1;
    r.surface.content_bounds()
}

fn of(kind: FormKind) -> TextForm {
    TextForm { kind, ..Default::default() }
}

#[test]
fn every_style_draws_and_a_plain_one_changes_nothing() {
    let plain = drawn(&TextLayer { text: "PHOTO".into(), size_pt: 40.0, ..Default::default() });
    assert_eq!(drawn(&layer("PHOTO", TextForm::default())), plain);
    for s in styles().into_iter().filter(|s| !s.form.kind.is_own() && s.warp.is_none() && s.name != "Straight") {
        for text in ["PHOTO", "A", "Two\nlines", ""] {
            let r = drawn(&layer(text, s.form.clone()));
            assert_eq!(r.is_empty(), text.is_empty(), "{}", s.name);
            assert!(text.is_empty() || (r != plain && r.width() < 2000 && r.height() < 2000), "{} {r:?}", s.name);
        }
    }
}

#[test]
fn a_circle_closes_and_its_letters_stand_outside() {
    let mut e = TextEngine::new();
    let t = layer("ROUND AND ROUND ", TextForm { round: 360.0, ..of(FormKind::Circle) });
    let l = e.layout(&t, 72.0);
    let f = Form::new(&l, None, t.form.as_ref().unwrap()).unwrap();
    let b = l.bounds().unwrap().map(f64::from);
    let (a, z) = (f.apply(None, b[0], 0.0), f.apply(None, b[2], 0.0));
    assert!(dist(a, z) < 0.5, "{a:?} {z:?}");
    // Its radius is that of a circle as long as the text, its middle right under the first spot.
    let r = (b[2] - b[0]) / TAU;
    let c = ((b[0] + b[2]) / 2.0, r);
    for i in 0..8 {
        let x = lerp(b[0], b[2], f64::from(i) / 8.0);
        assert!((dist(f.apply(None, x, 0.0), c) - r).abs() < 0.05);
        assert!((dist(f.apply(None, x, -20.0), c) - r - 20.0).abs() < 0.1);
    }
    // Inside, along the bottom: letters point at the middle and still read left to right.
    let low = Form::new(&l, None, &TextForm { round: 180.0, start: 180.0, inside: true, ..of(FormKind::Circle) }).unwrap();
    let (left, right, up) = (low.apply(None, b[0] + 10.0, 0.0), low.apply(None, b[2] - 10.0, 0.0), low.apply(None, c.0, -20.0));
    assert!(left.0 < right.0 && up.1 < low.apply(None, c.0, 0.0).1, "{left:?} {right:?} {up:?}");
}

#[test]
fn letters_turn_as_a_whole_unless_asked_to_bend() {
    let mut e = TextEngine::new();
    let t = layer("HAH", TextForm { bend: 0.6, ..of(FormKind::Arch) });
    let l = e.layout(&t, 72.0);
    let f = Form::new(&l, None, t.form.as_ref().unwrap()).unwrap();
    for g in &l.glyphs {
        let m = f.letter(&l, g);
        assert!(m.is_some());
        let x = f64::from(g.x);
        let (a, b, c) = (f.apply(m, x, 0.0), f.apply(m, x + 10.0, 0.0), f.apply(m, x, -10.0));
        assert!((dist(a, b) - 10.0).abs() < 1e-6 && (dist(a, c) - 10.0).abs() < 1e-6);
        assert!(((b.0 - a.0) * (c.0 - a.0) + (b.1 - a.1) * (c.1 - a.1)).abs() < 1e-6, "still square");
    }
    let bent = Form::new(&l, None, &TextForm { bend_letters: true, ..t.form.clone().unwrap() }).unwrap();
    assert!(l.glyphs.iter().all(|g| bent.letter(&l, g).is_none()));
}

#[test]
fn fills_reach_the_outline_and_stay_in_it() {
    // A tall own box: the text takes its exact place.
    let own = Path::new(vec![Subpath::polygon(&[(100.0, 50.0), (400.0, 50.0), (400.0, 650.0), (100.0, 650.0)])]);
    let r = drawn(&layer("BIG", TextForm { bend: 1.0, line: Some(own), ..of(FormKind::MyShape) }));
    assert!(r.x0 >= 100 && r.x1 <= 401 && (50..=52).contains(&r.y0) && (648..=651).contains(&r.y1), "{r:?}");
    let mut e = TextEngine::new();
    let t = layer("CIRCLE", TextForm { bend: 1.0, ..of(FormKind::FillCircle) });
    let l = e.layout(&t, 72.0);
    let f = Form::new(&l, None, t.form.as_ref().unwrap()).unwrap();
    let b = crate::render::text_bounds(&l, None).unwrap();
    let (c, rad) = (((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0), (b[2] - b[0]) / 2.0);
    for i in 0..=20 {
        for y in [b[1], b[3]] {
            assert!((dist(f.apply(None, lerp(b[0], b[2], f64::from(i) / 20.0), y), c) - rad).abs() < rad * 0.02);
        }
    }
}

#[test]
fn own_lines_carry_the_text_open_or_closed() {
    let open = Path::new(vec![Subpath { closed: false, knots: vec![Knot::corner(0.0, 300.0), Knot::corner(300.0, 0.0)], ..Default::default() }]);
    let mut e = TextEngine::new();
    let t = layer("UP", TextForm { line: Some(open), ..of(FormKind::MyLine) });
    let l = e.layout(&t, 72.0);
    let f = Form::new(&l, None, t.form.as_ref().unwrap()).unwrap();
    let mid = f64::from(l.bounds().unwrap()[2]) / 2.0;
    let p = f.apply(None, mid, 0.0);
    assert!((p.0 - 150.0).abs() < 0.01 && (p.1 - 150.0).abs() < 0.01, "in the middle of the line: {p:?}");
    let q = f.apply(None, mid + 10.0, 0.0);
    assert!(q.0 > p.0 && q.1 < p.1, "uphill");
    // Whichever way a closed one was drawn, letters stand outside it.
    for pts in [[(0.0, 0.0), (200.0, 0.0), (200.0, 200.0), (0.0, 200.0)], [(0.0, 0.0), (0.0, 200.0), (200.0, 200.0), (200.0, 0.0)]] {
        let f = Form::new(&l, None, &TextForm { line: Some(Path::new(vec![Subpath::polygon(&pts)])), start: 45.0, ..of(FormKind::MyLine) }).unwrap();
        assert!(f.apply(None, mid, -30.0).1 < -29.0);
    }
    // Without a line there is nothing to follow.
    assert!(Form::new(&l, None, &of(FormKind::MyLine)).is_none());
}

#[test]
fn spots_puff_and_pinch_without_folding() {
    let mut e = TextEngine::new();
    let t = layer("SPOT", TextForm { spots: vec![FormSpot { power: 1.0, size: 1.0, ..Default::default() }], ..Default::default() });
    let l = e.layout(&t, 72.0);
    for power in [-1.0, -0.4, 0.3, 1.0] {
        let f = Form::new(&l, None, &TextForm { spots: vec![FormSpot { power, ..Default::default() }], ..Default::default() }).unwrap();
        let [x0, y0, x1, y1] = f.frame;
        let c = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let mut last = c.0;
        for i in 1..=60 {
            let p = f.apply(None, c.0 + f64::from(i), c.1);
            assert!(p.0 > last, "{power}: folds at {i}");
            last = p.0;
        }
        assert_eq!(f.apply(None, c.0 + 90.0, c.1), (c.0 + 90.0, c.1), "outside its reach");
        assert_eq!(f.apply(None, c.0 + 5.0, c.1).0 > c.0 + 5.0, power > 0.0);
    }
}

#[test]
fn wild_settings_never_break() {
    let nan = f64::NAN;
    for kind in FormKind::ALL {
        for v in [nan, f64::INFINITY, -1e300, 0.0, 1e300] {
            let f = TextForm {
                kind: *kind,
                bend: v,
                round: v,
                start: v,
                waves: v,
                lift: v,
                line: Some(Path::new(vec![Subpath::polygon(&[(v, 0.0), (0.0, v), (1.0, 1.0)]), Subpath::default()])),
                spots: vec![FormSpot { at: [v; 2], size: v, power: v }; 50],
                ..Default::default()
            };
            drawn(&layer("Hi yo", f));
        }
    }
}
