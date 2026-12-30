use photocraft_doc::pattern_fill::{ControlKind, PatternPiece, PatternPreset, Tiling};

use super::*;
use crate::pattern_presets as presets;

fn rect_area(x: f64, y: f64, w: f64, h: f64) -> Path {
    Path::new(vec![Subpath::polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])])
}

fn on(area: Path, layout: PatternLayout) -> PatternFill {
    let shape = if layout == PatternLayout::Flow { PatternShape::Slot } else { PatternShape::Circle };
    let edge = if matches!(layout, PatternLayout::Voronoi | PatternLayout::Tiling) { PatternEdge::Cut } else { PatternEdge::Skip };
    let mut s = PatternFill { area, layout, shape, edge, ..Default::default() };
    fit(&mut s);
    s
}

/// The largest share of a pixel painted closer than the margin to the edge.
fn spill(s: &PatternFill) -> f32 {
    let p = path(s);
    let a = Area::new(&s.area).unwrap();
    let r = Rect::new(a.bounds.0 as i32 - 4, a.bounds.1 as i32 - 4, a.bounds.2 as i32 + 4, a.bounds.3 as i32 + 4);
    let v = crate::path_coverage(&p, r);
    let w = r.width() as usize;
    v.iter()
        .enumerate()
        .filter(|(i, _)| !a.at_least((f64::from(r.x0) + (i % w) as f64 + 0.5, f64::from(r.y0) + (i / w) as f64 + 0.5), s.margin - 1.5))
        .map(|(_, v)| *v)
        .fold(0.0, f32::max)
}

#[test]
fn every_layout_and_tiling_covers_about_forty_percent_at_any_size() {
    let mut off = Vec::new();
    for (w, h) in [(60.0, 60.0), (800.0, 500.0), (6000.0, 4000.0), (300.0, 2400.0)] {
        for layout in PatternLayout::ALL {
            for tiling in if *layout == PatternLayout::Tiling { Tiling::ALL } else { &Tiling::ALL[..1] } {
                let mut s = on(rect_area(20.0, 30.0, w, h), *layout);
                s.tiling = *tiling;
                fit(&mut s);
                let (c, b) = (coverage(&s), build(&s));
                if !(0.33..0.47).contains(&c) || b.count < if *tiling == Tiling::Hazard { 5 } else { 12 } || b.count > 1500 || b.capped {
                    off.push(format!("{w}x{h} {layout:?} {tiling:?}: {c:.2} with {}", b.count));
                }
            }
        }
    }
    assert!(off.is_empty(), "{off:#?}");
}

#[test]
fn every_shape_stays_near_the_coverage() {
    for shape in PatternShape::ALL {
        for (stretch, spin) in [(1.0, 0.0), (3.0, 0.0), (8.0, 0.0), (3.0, 45.0)] {
            let custom = Some(Path::new(vec![Subpath::polygon(&[(-0.5, 0.4), (0.5, 0.4), (0.0, -0.4)])]));
            let mut s = PatternFill { area: rect_area(0.0, 0.0, 900.0, 700.0), shape: *shape, stretch, spin, custom, ..Default::default() };
            fit(&mut s);
            let c = coverage(&s);
            // Thin points and slanted bars run out of room before 40%.
            let least = if *shape == PatternShape::Star || *shape == PatternShape::Custom || spin != 0.0 { 0.2 } else { 0.34 };
            assert!((least..0.47).contains(&c), "{shape:?} {stretch} {spin}: {c:.2}");
        }
    }
}

#[test]
fn the_same_look_at_every_size() {
    let small = on(rect_area(0.0, 0.0, 90.0, 60.0), PatternLayout::Hex);
    let large = on(rect_area(0.0, 0.0, 9000.0, 6000.0), PatternLayout::Hex);
    assert_eq!(build(&small).count, build(&large).count);
    assert!((large.size / small.size - 100.0).abs() < 1.0 && (large.margin / small.margin - 100.0).abs() < 1.0);
}

#[test]
fn nothing_crosses_the_margin() {
    let ring = Path::new(vec![circle((300.0, 300.0), 280.0), circle((300.0, 300.0), 110.0)]);
    let ell = Path::new(vec![Subpath::polygon(&[(10.0, 10.0), (200.0, 10.0), (200.0, 300.0), (500.0, 300.0), (500.0, 480.0), (10.0, 480.0)])]);
    for area in [rect_area(5.0, 5.0, 500.0, 300.0), ring, ell] {
        for layout in PatternLayout::ALL {
            for edge in PatternEdge::ALL {
                let mut s = on(area.clone(), *layout);
                s.edge = *edge;
                assert!(build(&s).count > 8, "{layout:?} {edge:?}");
                assert!(spill(&s) < 0.35, "{layout:?} {edge:?}: {}", spill(&s));
            }
        }
    }
}

#[test]
fn cutout_is_the_area_without_the_shapes() {
    let mut s = on(rect_area(0.0, 0.0, 200.0, 200.0), PatternLayout::Hex);
    let r = Rect::new(0, 0, 200, 200);
    let sum = |s: &PatternFill| crate::path_coverage(&path(s), r).iter().sum::<f32>();
    for edge in [PatternEdge::Skip, PatternEdge::Cut] {
        s.edge = edge;
        s.cutout = false;
        let shapes = sum(&s);
        s.cutout = true;
        assert!((shapes + sum(&s) - 40_000.0).abs() < 40.0, "{edge:?}");
    }
}

#[test]
fn handles_change_size_turn_and_shape_nearby() {
    let mut s = on(rect_area(0.0, 0.0, 600.0, 600.0), PatternLayout::Grid);
    (s.shape, s.stretch) = (PatternShape::Slot, 2.0);
    fit(&mut s);
    let around = |s: &PatternFill, p: P| -> (f64, f64) {
        let sub = path(s).subpaths.into_iter().min_by(|a, b| {
            let d = |s: &Subpath| dist((s.knots[0].anchor.x, s.knots[0].anchor.y), p);
            d(a).total_cmp(&d(b))
        });
        let b = bounds(points(&[sub.unwrap()], 0.05)).unwrap();
        (b.2 - b.0, b.3 - b.1)
    };
    let (mid, far) = ((300.0, 300.0), (20.0, 20.0));
    let (before, corner) = (around(&s, mid), around(&s, far));
    s.controls = vec![PatternControl { a: [300.0, 300.0], range: 200.0, size: 0.5, ..Default::default() }];
    assert!(around(&s, mid).0 < before.0 * 0.75);
    assert_eq!(around(&s, far), corner);
    s.controls =
        vec![PatternControl { kind: ControlKind::Line, a: [300.0, 0.0], b: [300.0, 600.0], range: 200.0, size: 1.0, rotate: 90.0, ..Default::default() }];
    let turned = around(&s, mid);
    assert!(turned.1 > turned.0, "{turned:?}");
    s.controls = vec![PatternControl { a: [300.0, 300.0], range: 300.0, size: 1.0, shape: PatternShape::Circle, morph: 1.0, ..Default::default() }];
    let round = around(&s, mid);
    assert!((round.0 - round.1).abs() < before.0 * 0.35 && (before.0 - before.1).abs() > before.0 * 0.4, "{round:?} {before:?}");
}

#[test]
fn a_map_sets_the_sizes() {
    let mut s = on(rect_area(0.0, 0.0, 400.0, 400.0), PatternLayout::Hex);
    s.map = Some(SizeMap { width: 2, height: 1, gray: vec![0, 255], place: [400.0, 0.0, 0.0, 400.0, 0.0, 0.0], contrast: 1.0, ..Default::default() });
    let half = |s: &PatternFill, x: i32| crate::path_coverage(&path(s), Rect::new(x, 0, x + 100, 400)).iter().sum::<f32>();
    assert!(half(&s, 0) > 3.0 * half(&s, 300));
    if let Some(m) = &mut s.map {
        m.invert = true;
    }
    assert!(half(&s, 300) > 3.0 * half(&s, 0));
    let plain = s.spacing[0];
    fit(&mut s);
    assert!(s.spacing[0] < plain / 2.0, "a picture gets a finer pattern");
}

#[test]
fn corners_round_and_bevel() {
    let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let area = |s: &Subpath| signed_area(&flatten_subpath(s, 0.001).pts);
    assert_eq!(area(&soften(&square, CornerKind::Sharp, 0.5)), 100.0);
    assert!((area(&soften(&square, CornerKind::Bevel, 0.4)) - (100.0 - 8.0)).abs() < 1e-6);
    // Fully rounded, a square is its inscribed circle.
    assert!((area(&soften(&square, CornerKind::Round, 1.0)) - 25.0 * PI).abs() < 0.05);
}

#[test]
fn presets_rescale_to_the_area() {
    let all = presets::builtin();
    assert!(presets::GROUPS.iter().all(|g| all.iter().filter(|p| p.group == *g).count() >= 10));
    for p in &all {
        let mut counts = Vec::new();
        for k in [1.0, 40.0] {
            let mut s = PatternFill { area: rect_area(0.0, 0.0, 120.0 * k, 90.0 * k), ..Default::default() };
            presets::apply(p, &mut s);
            let c = coverage(&s);
            assert!((c - s.coverage).abs() < 0.13 || !s.controls.is_empty() || p.group == "Mixed", "{}: {c:.2} for {}", p.name, s.coverage);
            counts.push(build(&s).count);
        }
        assert!(counts[0] >= 8 && counts[0].abs_diff(counts[1]) <= counts[0] / 20 + 1, "{}: {counts:?}", p.name);
    }
}

#[test]
fn a_saved_preset_keeps_manual_sizes_in_proportion() {
    let mut s = on(rect_area(100.0, 100.0, 300.0, 300.0), PatternLayout::Grid);
    (s.auto, s.size) = (false, s.size * 0.5);
    s.controls = vec![PatternControl { a: [250.0, 100.0], range: 60.0, ..Default::default() }];
    let saved: PatternPreset = presets::save("Mine", "My Presets", &s).unwrap();
    let mut big = PatternFill { area: rect_area(0.0, 0.0, 3000.0, 3000.0), ..Default::default() };
    presets::apply(&saved, &mut big);
    assert!(!big.auto && (big.size / s.size - 10.0).abs() < 0.1 && (big.spacing[0] / s.spacing[0] - 10.0).abs() < 0.1);
    assert_eq!(big.controls[0].a, [1500.0, 0.0]);
    assert!((big.controls[0].range - 600.0).abs() < 6.0);
    assert_eq!(build(&s).count, build(&big).count);
}

#[test]
#[ignore = "prints timings"]
fn timings() {
    for spacing in [16.0, 0.01] {
        for layout in PatternLayout::ALL {
            for tiling in if *layout == PatternLayout::Tiling { Tiling::ALL } else { &Tiling::ALL[..1] } {
                let s = PatternFill {
                    area: rect_area(0.0, 0.0, 500.0, 400.0),
                    layout: *layout,
                    tiling: *tiling,
                    edge: PatternEdge::Cut,
                    size: 0.8 * spacing,
                    spacing: [spacing; 2],
                    ..Default::default()
                };
                let t = std::time::Instant::now();
                let n = build(&s).count;
                eprintln!("{spacing} {layout:?} {tiling:?} {n}: {:?}", t.elapsed());
            }
        }
    }
}

#[test]
fn hostile_settings_do_not_panic_or_run_away() {
    let area = rect_area(0.0, 0.0, 500.0, 400.0);
    for layout in PatternLayout::ALL {
        for tiling in Tiling::ALL {
            for (size, spacing, margin) in [(1e9, 1e-9, 0.0), (f64::NAN, f64::INFINITY, f64::NAN), (0.0, 0.0, 1e9), (-5.0, 0.7, -3.0)] {
                let s = PatternFill {
                    area: area.clone(),
                    layout: *layout,
                    tiling: *tiling,
                    edge: PatternEdge::Cut,
                    size,
                    spacing: [spacing; 2],
                    margin,
                    angle: f64::NAN,
                    controls: vec![PatternControl { range: 0.0, size: f64::NAN, ..Default::default() }],
                    map: Some(SizeMap { width: 9, height: 9, ..Default::default() }),
                    ..Default::default()
                };
                let t = std::time::Instant::now();
                assert!(build(&s).count <= MAX_SHAPES);
                assert!(t.elapsed().as_secs_f64() < 5.0, "{layout:?} {tiling:?} {size} {spacing} {margin}: {:?}", t.elapsed());
                if *layout != PatternLayout::Tiling {
                    break;
                }
            }
        }
    }
    for area in [Path::default(), Path::new(vec![Subpath::polygon(&[(1.0, 1.0)])]), rect_area(0.0, 0.0, 0.0, 0.0), rect_area(0.0, 0.0, f64::NAN, 5.0)] {
        let mut s = PatternFill { area, ..Default::default() };
        fit(&mut s);
        assert_eq!(build(&s).count, 0);
    }
}

/// Rounding works on a drawn path's straight corners and leaves its curves alone.
#[test]
fn a_drawn_path_gets_its_corners_rounded() {
    let mut l = soften(&[(0.0, 0.0), (1.0, 0.0), (1.0, 0.3), (0.3, 0.3), (0.3, 1.0), (0.0, 1.0)], CornerKind::Sharp, 0.0);
    assert_eq!(soften_path(&l, CornerKind::Round, 0.8).knots.len(), 12);
    // A curved side: neither of its ends is a plain corner any more.
    l.knots[0].out_ctrl = Point::new(0.5, -0.3);
    assert_eq!(soften_path(&l, CornerKind::Bevel, 0.8).knots.len(), 10);
    let spec = PatternFill { shape: PatternShape::Custom, custom: Some(Path::new(vec![l])), ..Default::default() };
    let knots = |c| unit_shape(PatternShape::Custom, &PatternFill { corners: c, ..spec.clone() })[0].knots.len();
    assert!(knots(CornerKind::Round) > knots(CornerKind::Sharp));
}

fn piece(shape: PatternShape, size: f64) -> PatternPiece {
    PatternPiece { shape, size, ..Default::default() }
}

/// How many shapes of each knot count were drawn: circles have 4, triangles 3.
fn drawn(s: &PatternFill) -> std::collections::BTreeMap<usize, usize> {
    let mut m = std::collections::BTreeMap::new();
    for p in path(s).subpaths {
        *m.entry(p.knots.len()).or_default() += 1;
    }
    m
}

#[test]
fn a_mix_takes_turns_in_its_order() {
    let mut s = on(rect_area(0.0, 0.0, 900.0, 600.0), PatternLayout::Grid);
    let tri = PatternPiece { sides: 3, ..piece(PatternShape::Polygon, 0.5) };
    s.set_pieces(vec![piece(PatternShape::Circle, 1.0), tri]);
    fit(&mut s);
    for order in photocraft_doc::pattern_fill::PatternOrder::ALL {
        s.order = *order;
        let d = drawn(&s);
        let (a, b) = (d[&4] as f64, d[&3] as f64);
        assert!((0.6..1.7).contains(&(a / b)), "{order:?}: {a} and {b}");
    }
    // Row by row: every shape at one height is the same kind.
    s.order = photocraft_doc::pattern_fill::PatternOrder::Rows;
    let mut rows = std::collections::HashMap::new();
    for p in path(&s).subpaths {
        let b = crate::pattern::bounds(p.knots.iter().map(|k| (k.anchor.x, k.anchor.y))).unwrap();
        let row = (b.3 / s.spacing[1]).round() as i64;
        assert_eq!(*rows.entry(row).or_insert(p.knots.len()), p.knots.len());
    }
    // A gap draws nothing in its place.
    let all = build(&s).count;
    s.mix[1].size = 0.0;
    assert!(build(&s).count < all * 2 / 3 && drawn(&s).len() == 1);
    s.mix[0].size = 0.0;
    fit(&mut s);
    assert_eq!(build(&s).count, 0);
}

#[test]
fn rows_and_columns_move_and_still_cover_the_area() {
    let mut s = on(rect_area(0.0, 0.0, 900.0, 600.0), PatternLayout::Grid);
    s.edge = PatternEdge::Cut;
    let plain = path(&s);
    s.row_shift = Some(0.0);
    assert_eq!(path(&s), plain, "no offset is the grid's own");
    let full = coverage(&s);
    for (shift, step, column) in [(0.5, false, 0.0), (0.25, true, 0.0), (1.0, false, 0.0), (-0.4, true, 0.5), (0.0, false, 1.0)] {
        (s.row_shift, s.row_step, s.column_shift) = (Some(shift), step, column);
        assert!((coverage(&s) - full).abs() < 0.04, "{shift} {step} {column}: {:.2} for {full:.2}", coverage(&s));
    }
    // A hex layout is a grid with every other row half a step along.
    let mut hex = PatternFill { layout: PatternLayout::Hex, row_shift: None, row_step: false, column_shift: 0.0, ..s.clone() };
    let a = path(&hex);
    (hex.layout, hex.row_shift) = (PatternLayout::Grid, Some(0.5));
    assert_eq!(path(&hex), a);
}

#[test]
fn mixes_never_overlap_and_stay_inside() {
    for p in presets::builtin().iter().filter(|p| p.group == "Mixed") {
        for (w, h) in [(300.0, 300.0), (1200.0, 500.0)] {
            let mut s = PatternFill { area: rect_area(0.0, 0.0, w, h), ..Default::default() };
            presets::apply(p, &mut s);
            let (b, c) = (build(&s), coverage(&s));
            assert!(b.count > 12 && (0.1..0.65).contains(&c), "{} {w}: {} covering {c:.2}", p.name, b.count);
            assert!(spill(&s) < 0.05, "{} crosses the margin", p.name);
        }
    }
}
