use serde_json::{Value, json};

use super::*;

fn session(w: u32, h: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "background": "white"})).unwrap();
    s
}

fn fill(s: &Session) -> PatternFill {
    let d = s.active().unwrap();
    of(d.doc.layer(d.active_layer.unwrap()).unwrap()).unwrap().clone()
}

fn ink(s: &Session, r: Rect) -> f32 {
    let d = s.active().unwrap();
    let px = photocraft_compose::render_layer(d.doc.layer(d.active_layer.unwrap()).unwrap(), r).px;
    px.iter().map(|p| p[3]).sum::<f32>() / px.len() as f32
}

#[test]
fn fills_the_canvas_a_selection_or_a_shape() {
    let mut s = session(600, 400);
    s.execute(CREATE, json!({})).unwrap();
    assert!((0.33..0.47).contains(&ink(&s, Rect::new(0, 0, 600, 400))));
    s.undo();
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
    s.execute(CREATE, json!({})).unwrap();
    assert_eq!(fill(&s).area.control_bounds(), Some((100.0, 100.0, 300.0, 250.0)));
    assert!(ink(&s, Rect::new(100, 100, 300, 250)) > 0.33 && ink(&s, Rect::new(0, 0, 100, 400)) == 0.0);
    assert!(s.active().unwrap().doc.selection.is_none());
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [300, 50, 250, 250], "fill": "#000000"})).unwrap();
    s.execute(CREATE, json!({"layout": "sunflower"})).unwrap();
    assert_eq!(ink(&s, Rect::new(300, 50, 330, 80)), 0.0, "outside the ellipse");
    assert!(ink(&s, Rect::new(380, 130, 470, 220)) > 0.3);
    let d = s.active().unwrap();
    let LayerContent::Shape(sh) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!() };
    assert_eq!(sh.fill, Some(Fill::Solid(Color::WHITE)), "black on black would not show");
}

#[test]
fn a_selection_with_a_hole_keeps_the_hole() {
    let mut s = session(400, 400);
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 360, "height": 360, "ellipse": true})).unwrap();
    s.execute("select.rect", json!({"x": 140, "y": 140, "width": 120, "height": 120, "mode": "subtract"})).unwrap();
    s.execute(CREATE, json!({"layout": "tiling", "tiling": "bricks"})).unwrap();
    assert_eq!(ink(&s, Rect::new(142, 142, 258, 258)), 0.0);
    assert!(ink(&s, Rect::new(40, 150, 130, 250)) > 0.25);
}

#[test]
fn sizes_set_by_hand_are_kept_until_fit() {
    let mut s = session(800, 600);
    s.execute(CREATE, json!({})).unwrap();
    let auto = fill(&s);
    s.execute(SET, json!({"size": 9.0})).unwrap();
    assert!(!fill(&s).auto && fill(&s).spacing == auto.spacing);
    for p in [json!({"layout": "rings"}), json!({"shape": "star"}), json!({"coverage": 0.7}), json!({"angle": 20}), json!({"corners": "round"})] {
        s.execute(SET, p).unwrap();
        let f = fill(&s);
        assert_eq!((f.size, f.spacing, f.margin, f.auto), (9.0, auto.spacing, auto.margin, false));
    }
    s.execute(SET, json!({"fit": true, "coverage": 0.4, "layout": "hex", "shape": "circle", "angle": 0})).unwrap();
    assert!(fill(&s).auto && (fill(&s).size - auto.size).abs() < 1e-6);
    // While automatic, a change of shape is sized again.
    s.execute(SET, json!({"shape": "slot"})).unwrap();
    assert!(fill(&s).auto && fill(&s).size < auto.size);
}

#[test]
fn a_drag_is_one_undo_step_and_undo_brings_the_settings_back() {
    let mut s = session(300, 300);
    s.execute(CREATE, json!({})).unwrap();
    let first = fill(&s);
    for v in [5.0, 6.0, 7.0] {
        s.execute(SET, json!({"size": v, "coalesce": "size"})).unwrap();
    }
    s.undo();
    assert_eq!(fill(&s), first);
    s.redo();
    assert_eq!(fill(&s).size, 7.0);
}

#[test]
fn moving_and_scaling_the_layer_carries_the_pattern() {
    let mut s = session(900, 900);
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    s.execute(CREATE, json!({"controls": [{"a": [200, 200], "range": 80}]})).unwrap();
    let f = fill(&s);
    s.execute("shape.edit", json!({"move": [50, 20]})).unwrap();
    let g = fill(&s);
    assert_eq!((g.size, g.controls[0].a, g.area.control_bounds()), (f.size, [250.0, 220.0], Some((150.0, 120.0, 350.0, 320.0))));
    s.execute("shape.edit", json!({"transform": [2, 0, 0, 2, 0, 0]})).unwrap();
    assert!((fill(&s).size - 2.0 * f.size).abs() < 1e-9);
    // Stretched, the shapes stay in proportion and there are more of them.
    let before = s.execute("pattern.fill.info", json!({})).unwrap()["count"].as_u64().unwrap();
    s.execute("shape.edit", json!({"transform": [0.5, 0, 0, 2, 0, 0]})).unwrap();
    let i = s.execute("pattern.fill.info", json!({})).unwrap();
    assert!(i["count"].as_u64().unwrap() > before, "{i}");
    let d = s.active().unwrap();
    let LayerContent::Shape(sh) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!() };
    assert_eq!(sh.path, pattern::path(&fill(&s)), "the path is what the settings draw");
}

#[test]
fn own_path_and_layer_map() {
    let mut s = session(400, 400);
    let tri = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [60, 10], [35, 90]]}]});
    s.execute("path.set", json!({"path": tri})).unwrap();
    s.execute(CREATE, json!({"customFrom": "work"})).unwrap();
    let f = fill(&s);
    assert_eq!(f.shape, PatternShape::Custom);
    assert_eq!(f.custom.unwrap().control_bounds(), Some((-0.3125, -0.5, 0.3125, 0.5)));
    // The left half black: large shapes there, none on the right.
    s.execute("layer.new.layer", json!({})).unwrap();
    let photo = s.active().unwrap().active_layer.unwrap().0;
    for (x, c) in [(0, "#000000"), (200, "#ffffff")] {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 200, "height": 400})).unwrap();
        s.execute("edit.fill", json!({"color": c})).unwrap();
    }
    s.execute("select.deselect", json!({})).unwrap();
    s.execute(CREATE, json!({"map": {"layer": photo}})).unwrap();
    assert!(ink(&s, Rect::new(0, 0, 190, 400)) > 0.3 && ink(&s, Rect::new(210, 0, 400, 400)) < 0.01);
    s.execute(SET, json!({"map": {"invert": true}})).unwrap();
    assert!(ink(&s, Rect::new(0, 0, 190, 400)) < 0.01 && ink(&s, Rect::new(210, 0, 400, 400)) > 0.3);
    s.execute(SET, json!({"map": null})).unwrap();
    assert!(fill(&s).map.is_none());
}

#[test]
fn a_picture_file_is_a_map_too() {
    let px: Vec<u8> = (0..8 * 4).flat_map(|i| if i % 8 < 4 { [0, 0, 0, 255] } else { [255, 255, 255, 255] }).collect();
    let mut img = photocraft_codecs::Image::new(8, 4, photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8).unwrap();
    img.data_mut().copy_from_slice(&px);
    let png = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let map = picture_param("half.png", &png).unwrap();
    let mut s = session(400, 200);
    s.execute(CREATE, json!({"map": map})).unwrap();
    assert!(ink(&s, Rect::new(0, 0, 190, 200)) > 0.3 && ink(&s, Rect::new(210, 0, 400, 200)) < 0.01);
    assert!(picture_param("x", b"no picture").is_err());
}

#[test]
fn saved_presets_rescale_and_can_be_deleted() {
    let mut s = session(200, 200);
    s.execute(CREATE, json!({"preset": "Circuit"})).unwrap();
    s.execute(SET, json!({"size": 12.0, "margin": 3.0})).unwrap();
    let small = fill(&s);
    s.execute("pattern.fill.savePreset", json!({"name": "Mine"})).unwrap();
    assert!(s.execute("pattern.fill.savePreset", json!({"name": "dots"})).is_err(), "built-in name");
    assert!(s.execute("pattern.fill.savePreset", json!({"name": "  "})).is_err());
    let prefs = s.prefs().dialogs.clone();
    let mut s = session(2000, 2000);
    s.edit_prefs(|p| p.dialogs = prefs);
    s.execute(CREATE, json!({"preset": "Mine"})).unwrap();
    let big = fill(&s);
    assert!((big.size / small.size - 10.0).abs() < 0.05 && (big.margin / small.margin - 10.0).abs() < 0.05 && !big.auto);
    s.execute("pattern.fill.deletePreset", json!({"name": "Mine"})).unwrap();
    assert!(s.execute(SET, json!({"preset": "Mine"})).is_err());
}

#[test]
fn flow_starts_with_slots_and_cells_are_cut_at_the_edge() {
    let mut s = session(300, 300);
    s.execute(CREATE, json!({})).unwrap();
    s.execute(SET, json!({"layout": "flow"})).unwrap();
    assert_eq!(fill(&s).shape, PatternShape::Slot);
    s.execute(SET, json!({"shape": "circle"})).unwrap();
    s.execute(SET, json!({"angle": 5})).unwrap();
    assert_eq!(fill(&s).shape, PatternShape::Circle, "changing it afterwards sticks");
    s.execute(SET, json!({"layout": "voronoi"})).unwrap();
    assert_eq!(fill(&s).edge, PatternEdge::Cut);
}

#[test]
fn bad_input_is_an_error() {
    let mut s = Session::new();
    assert!(s.execute(CREATE, json!({})).is_err());
    let mut s = session(100, 100);
    assert!(s.execute(SET, json!({"size": 3})).is_err(), "no pattern layer");
    assert!(s.execute(CREATE, json!({"area": "selection"})).is_err());
    s.execute(CREATE, json!({})).unwrap();
    let before = fill(&s);
    for p in [
        json!({"layout": "nope"}),
        json!({"size": "big"}),
        json!({"spacing": 4}),
        json!({"controls": [{"kind": 7}]}),
        json!({"map": 3}),
        json!({"map": {"invert": true}}),
        json!({"map": {"layer": 999}}),
        json!({"map": {"gray": "00", "width": 900, "height": 900}}),
        json!({"customFrom": "none"}),
        json!({"preset": "none"}),
        json!({"layer": 999}),
    ] {
        assert!(s.execute(SET, p.clone()).is_err(), "{p}");
    }
    assert_eq!(fill(&s), before);
    for p in [json!({"size": -4}), json!({"size": 1e300, "spacing": [0, 0]}), json!({"margin": 1e9}), json!({"sides": 4000000})] {
        s.execute(SET, p).unwrap();
    }
    let _: Value = s.execute("pattern.fill.info", json!({})).unwrap();
}

/// Layers without pixels of their own (a gradient fill) work as the size map too.
#[test]
fn a_fill_layer_is_a_size_map() {
    let mut s = session(300, 300);
    s.execute("layer.newFillLayer.gradient", json!({"from": "#000000", "to": "#ffffff", "style": "radial"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute(CREATE, json!({"layout": "grid", "map": {"layer": id}})).unwrap();
    let f = fill(&s);
    let gray = &f.map.as_ref().unwrap().gray;
    assert!(gray.iter().any(|v| *v < 40) && gray.iter().any(|v| *v > 200), "{id} {gray:?}");
    assert!(!photocraft_vector::pattern::path(&f).is_empty());
    // The white background has no light and dark parts.
    let blank = s.active().unwrap().doc.layers[0].id.0;
    assert!(s.execute(SET, json!({"map": {"layer": blank}})).unwrap_err().to_string().contains("one tone"));
}

/// The settings are in the saved file: reopened, it can be changed as before.
#[test]
fn a_saved_file_keeps_the_settings() {
    let mut s = session(300, 200);
    s.execute(CREATE, json!({"preset": "Reactor"})).unwrap();
    let before = fill(&s);
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    let doc = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert_eq!(doc.walk().iter().find_map(|(_, _, l)| of(l)), Some(&before));
}

#[test]
fn several_shapes_with_an_order_and_offsets() {
    let mut s = session(600, 400);
    s.execute(CREATE, json!({"layout": "grid", "mix": [{"shape": "circle"}, {"shape": "star", "sides": 5, "size": 0.5}], "order": "rows", "rowShift": 0.5}))
        .unwrap();
    let f = fill(&s);
    assert_eq!((f.mix.len(), f.mix[1].shape, f.mix[1].size, f.row_shift), (2, PatternShape::Star, 0.5, Some(0.5)));
    assert!(f.auto && ink(&s, Rect::new(0, 0, 600, 400)) > 0.15);
    // The pattern's own shape is the first of the mix.
    s.execute(SET, json!({"shape": "polygon", "sides": 3})).unwrap();
    assert_eq!((fill(&s).mix[0].shape, fill(&s).mix[0].sides, fill(&s).mix.len()), (PatternShape::Polygon, 3, 2));
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [0, 0, 50, 50]})).unwrap();
    let (own, pattern) = {
        let d = s.active().unwrap();
        let p = d.doc.walk().into_iter().find(|(_, _, l)| of(l).is_some()).unwrap().2.id;
        (d.active_layer.unwrap().0, p.0)
    };
    s.execute("layer.select", json!({"layer": pattern})).unwrap();
    s.execute(SET, json!({"customFrom": own, "piece": 1})).unwrap();
    assert!(fill(&s).mix[1].custom.is_some() && fill(&s).mix[0].custom.is_none());
    assert!(s.execute(SET, json!({"customFrom": own, "piece": 9})).is_err());
    for bad in [json!({"mix": 3}), json!({"mix": [{"shape": "blob"}]}), json!({"order": "none"}), json!({"rowShift": "x"})] {
        assert!(s.execute(SET, bad).is_err());
    }
    s.execute(SET, json!({"mix": [], "rowShift": null})).unwrap();
    assert!(fill(&s).mix.is_empty() && fill(&s).row_shift.is_none());
    s.undo();
    assert_eq!(fill(&s).mix.len(), 2);
}
