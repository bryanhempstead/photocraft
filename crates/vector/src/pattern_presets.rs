//! Ready-made pattern fills, and how any preset (built in or saved) is brought to a new area.

use photocraft_doc::pattern_fill::{
    ControlKind, CornerKind, PatternControl, PatternEdge, PatternFill, PatternLayout as L, PatternOrder as O, PatternPiece, PatternPreset, PatternShape as S,
    Tiling as T,
};
use photocraft_doc::{Knot, Path, Subpath};

use crate::pattern::{Area, auto_pitch, fit};

/// The groups of the presets menu.
pub const GROUPS: [&str; 4] = ["Basic", "Mixed", "Tilings", "Cyberpunk"];

fn cells(layout: L, tiling: T) -> PatternFill {
    PatternFill { layout, tiling, edge: PatternEdge::Cut, ..PatternFill::default() }
}

/// A handle in the middle of the area, reaching `range` pitches.
fn centre(range: f64, size: f64, rotate: f64) -> Vec<PatternControl> {
    vec![PatternControl { a: [0.5, 0.5], b: [0.5, 0.5], range, size, rotate, ..Default::default() }]
}

/// The built-in presets: lengths in pitches, handles in shares of the area's box.
pub fn builtin() -> Vec<PatternPreset> {
    let d = PatternFill::default;
    let tile = |t| cells(L::Tiling, t);
    let bevel = |f: PatternFill, corner| PatternFill { corners: CornerKind::Bevel, corner, ..f };
    let round = |f: PatternFill, corner| PatternFill { corners: CornerKind::Round, corner, ..f };
    let bottom = PatternControl { kind: ControlKind::Line, a: [0.0, 1.0], b: [1.0, 1.0], range: 8.0, size: 0.15, ..Default::default() };
    let basic = vec![
        ("Dots", d()),
        ("Grid Dots", PatternFill { layout: L::Grid, coverage: 0.3, ..d() }),
        ("Squares", round(PatternFill { layout: L::Grid, shape: S::Rectangle, stretch: 1.0, ..d() }, 0.25)),
        ("Diamonds", PatternFill { layout: L::Diamond, shape: S::Rectangle, stretch: 1.0, ..d() }),
        ("Slots", PatternFill { shape: S::Slot, ..d() }),
        ("Louvers", PatternFill { layout: L::Grid, shape: S::Slot, stretch: 9.0, ..d() }),
        ("Rings", PatternFill { layout: L::Rings, shape: S::Slot, stretch: 2.5, ..d() }),
        ("Spiral", PatternFill { layout: L::Spiral, ..d() }),
        ("Sunflower", PatternFill { layout: L::Sunflower, ..d() }),
        ("Contour", PatternFill { layout: L::Outline, shape: S::Slot, ..d() }),
        ("Flow", PatternFill { layout: L::Flow, shape: S::Slot, stretch: 4.0, ..d() }),
        ("Confetti", PatternFill { layout: L::Random, shape: S::Slot, stretch: 2.0, coverage: 0.3, spin: 30.0, ..d() }),
        ("Stars", PatternFill { shape: S::Star, sides: 5, inner: 0.45, coverage: 0.3, ..d() }),
        ("Fade", PatternFill { controls: vec![bottom], ..d() }),
    ];
    let one = |shape, size| PatternPiece { shape, size, ..Default::default() };
    let long = |shape, size, stretch, spin| PatternPiece { shape, size, stretch, spin, ..Default::default() };
    let star = |sides, inner, size| PatternPiece { shape: S::Star, sides, inner, size, ..Default::default() };
    let ngon = |sides, size, spin| PatternPiece { shape: S::Polygon, sides, size, spin, ..Default::default() };
    let mix = |layout, order, mix| PatternFill { layout, order, mix, ..d() };
    let mixed = vec![
        ("Dots & Stars", mix(L::Hex, O::Rows, vec![one(S::Circle, 0.6), star(5, 0.45, 1.0)])),
        ("Big & Small", mix(L::Grid, O::Alternate, vec![one(S::Circle, 1.0), one(S::Circle, 0.4)])),
        ("Plus & Dot", mix(L::Grid, O::Alternate, vec![star(4, 0.3, 1.0), one(S::Circle, 0.35)])),
        ("Dash & Dot", mix(L::Hex, O::Alternate, vec![long(S::Slot, 0.4, 3.0, 0.0), one(S::Circle, 0.5)])),
        ("Weave", mix(L::Grid, O::Alternate, vec![long(S::Slot, 0.3, 3.0, 0.0), long(S::Slot, 0.3, 3.0, 90.0)])),
        (
            "Steps",
            PatternFill {
                row_shift: Some(0.25),
                row_step: true,
                ..mix(L::Grid, O::Columns, vec![long(S::Rectangle, 0.5, 2.0, 0.0), long(S::Rectangle, 0.5, 1.0, 0.0)])
            },
        ),
        ("Shapes", mix(L::Hex, O::Alternate, vec![one(S::Circle, 0.9), ngon(3, 1.0, 0.0), long(S::Rectangle, 0.75, 1.0, 0.0), star(5, 0.45, 1.0)])),
        ("Checker", PatternFill { coverage: 0.6, ..mix(L::Grid, O::Alternate, vec![long(S::Rectangle, 1.0, 1.0, 0.0), long(S::Rectangle, 0.35, 1.0, 45.0)]) }),
        (
            "Party",
            PatternFill {
                spin: 15.0,
                ..mix(L::Random, O::Random, vec![one(S::Circle, 0.6), star(5, 0.45, 1.0), ngon(3, 0.9, 0.0), long(S::Slot, 0.35, 2.5, 30.0)])
            },
        ),
        ("Petals", mix(L::Rings, O::Alternate, vec![long(S::Slot, 0.45, 2.2, 90.0), one(S::Circle, 0.4)])),
        ("Studs", mix(L::Diamond, O::Alternate, vec![ngon(6, 1.0, 0.0), one(S::Circle, 0.35)])),
        ("Gaps", mix(L::Grid, O::Columns, vec![one(S::Circle, 1.0), one(S::Circle, 1.0), one(S::Circle, 0.0)])),
    ];
    let tilings = vec![
        ("Honeycomb", tile(T::Honeycomb)),
        ("Triangles", tile(T::Triangles)),
        ("Bricks", tile(T::Bricks)),
        ("Herringbone", PatternFill { angle: 45.0, ..tile(T::Herringbone) }),
        ("Basket Weave", tile(T::Basket)),
        ("Cubes", tile(T::Cubes)),
        ("Star Weave", tile(T::Kagome)),
        ("Octagons", tile(T::Octagons)),
        ("Chevrons", tile(T::Chevrons)),
        ("Crosses", tile(T::Crosses)),
        ("Voronoi", round(cells(L::Voronoi, T::Honeycomb), 0.5)),
    ];
    let cyber = vec![
        ("Circuit", PatternFill { coverage: 0.3, ..tile(T::Circuit) }),
        ("Armor", PatternFill { coverage: 0.6, ..tile(T::Panels) }),
        ("Glitch", tile(T::Glitch)),
        ("Hazard", PatternFill { coverage: 0.5, margin: 0.0, ..tile(T::Hazard) }),
        ("Hex Core", PatternFill { controls: centre(6.0, 0.35, 0.0), ..tile(T::Honeycomb) }),
        ("Wire Mesh", PatternFill { cutout: true, coverage: 0.7, ..tile(T::Triangles) }),
        (
            "Data Rain",
            bevel(PatternFill { layout: L::Random, shape: S::Rectangle, stretch: 5.0, spin: 90.0, coverage: 0.3, edge: PatternEdge::Cut, ..d() }, 0.5),
        ),
        ("Scanlines", PatternFill { layout: L::Grid, shape: S::Rectangle, stretch: 14.0, ..d() }),
        (
            "Reactor",
            bevel(PatternFill { layout: L::Rings, shape: S::Rectangle, stretch: 2.5, controls: centre(5.0, 0.4, 45.0), edge: PatternEdge::Shrink, ..d() }, 0.6),
        ),
        ("Signal", bevel(PatternFill { layout: L::Flow, shape: S::Rectangle, stretch: 5.0, ..d() }, 0.8)),
        ("Shards", PatternFill { coverage: 0.5, ..cells(L::Voronoi, T::Honeycomb) }),
        ("Bolts", bevel(PatternFill { layout: L::Diamond, shape: S::Polygon, sides: 6, spin: -45.0, ..d() }, 0.2)),
    ];
    let group = |g: &str, v: Vec<(&str, PatternFill)>| -> Vec<PatternPreset> {
        v.into_iter().map(|(name, fill)| PatternPreset { name: name.into(), group: g.into(), pitch: 1.0, fill }).collect()
    };
    [group(GROUPS[0], basic), group(GROUPS[1], mixed), group(GROUPS[2], tilings), group(GROUPS[3], cyber)].concat()
}

/// `spec` as a preset that suits any area. The picture stays with the document.
pub fn save(name: &str, group: &str, spec: &PatternFill) -> Option<PatternPreset> {
    let area = Area::new(&spec.area)?;
    let (x0, y0, x1, y1) = area.bounds;
    let mut fill = PatternFill { area: Path::default(), map: None, ..spec.clone() };
    for c in &mut fill.controls {
        for p in [&mut c.a, &mut c.b] {
            *p = [(p[0] - x0) / (x1 - x0), (p[1] - y0) / (y1 - y0)];
        }
    }
    Some(PatternPreset { name: name.into(), group: group.into(), pitch: auto_pitch(&area, false), fill })
}

/// Gives `spec` the look of a preset, scaled to its own area. Its area and picture stay.
pub fn apply(preset: &PatternPreset, spec: &mut PatternFill) {
    let Some(area) = Area::new(&spec.area) else { return };
    let (x0, y0, x1, y1) = area.bounds;
    let mut fill = preset.fill.clone();
    let k = auto_pitch(&area, false) / if preset.pitch.is_finite() && preset.pitch > 0.0 { preset.pitch } else { 1.0 };
    fill.scale_lengths(k);
    fill.offset = fill.offset.map(|v| v * k);
    for c in &mut fill.controls {
        for p in [&mut c.a, &mut c.b] {
            *p = [x0 + p[0] * (x1 - x0), y0 + p[1] * (y1 - y0)];
        }
    }
    (fill.area, fill.map) = (std::mem::take(&mut spec.area), spec.map.take());
    *spec = fill;
    if spec.auto {
        fit(spec);
    }
}

/// A preset drawn on a square 100 units wide, for its thumbnail.
pub fn sample(preset: &PatternPreset) -> Path {
    const SIDE: f64 = 100.0;
    let square =
        Subpath { closed: true, knots: [(0.0, 0.0), (SIDE, 0.0), (SIDE, SIDE), (0.0, SIDE)].map(|(x, y)| Knot::corner(x, y)).to_vec(), ..Default::default() };
    let mut spec = PatternFill { area: Path::new(vec![square]), ..Default::default() };
    apply(preset, &mut spec);
    crate::pattern::path(&spec)
}
