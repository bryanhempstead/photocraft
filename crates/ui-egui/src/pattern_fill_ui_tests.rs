//! The Shape Pattern panel in the whole app, with real pointer and key input.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::*;

type App = Harness<'static, PhotocraftApp>;

fn harness() -> App {
    let mut h = Harness::builder().with_size(vec2(1440.0, 1300.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
        PhotocraftApp::new(s, crate::Services::default())
    });
    h.run_steps(8);
    h.state_mut().pattern_panel.open = true;
    h.run_steps(12);
    h
}

fn click(h: &mut App, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(4);
}

/// Clicks the first (`last` = false) or last widget of that name inside the panel.
fn press(h: &mut App, name: &str) {
    let inside = h.ctx.memory(|m| m.area_rect(egui::Id::new("shape-pattern"))).expect("panel is open");
    let at = h.query_all_by_label(name).map(|n| n.rect().center()).find(|p| inside.contains(*p)).unwrap_or_else(|| panic!("no {name}"));
    click(h, at);
}

fn drag(h: &mut App, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    for i in 1..=5 {
        h.hover_at(from + (to - from) * (i as f32 / 5.0));
        h.run_steps(1);
    }
    h.drop_at(to);
    h.run_steps(3);
}

fn spec(h: &App) -> PatternFill {
    active(h.state()).expect("a pattern is active").1.clone()
}

fn steps(h: &App) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn presets_create_and_restyle_a_pattern() {
    let mut h = harness();
    press(&mut h, "Slots");
    assert_eq!(spec(&h).shape, PatternShape::Slot);
    let layers = h.state().session.active().unwrap().doc.walk().len();
    // The next one restyles the same layer.
    press(&mut h, "Cyberpunk");
    press(&mut h, "Circuit");
    assert_eq!((spec(&h).layout, spec(&h).tiling), (PatternLayout::Tiling, Tiling::Circuit));
    assert_eq!(h.state().session.active().unwrap().doc.walk().len(), layers);
    // Pictures get drawn.
    assert!(h.state().pattern_panel.thumbs.len() > presets::GROUPS.len());
}

#[test]
fn a_slider_drag_is_one_step_and_fit_goes_back() {
    let mut h = harness();
    press(&mut h, "Dots");
    // Room for the size rows without scrolling.
    press(&mut h, "Presets");
    press(&mut h, "Layout");
    press(&mut h, "Shapes");
    let auto = spec(&h);
    assert!(auto.auto);
    let before = steps(&h);
    let row = h.get_by_label("Fit").rect();
    // Coverage, then Size: two rows under the Fit button.
    let y = row.center().y + 2.0 * (ROW + ROWS);
    let left = h.ctx.memory(|m| m.area_rect(egui::Id::new("shape-pattern"))).unwrap().left() + ROWS + LABEL + GAP;
    drag(&mut h, pos2(left + 60.0, y), pos2(left + 110.0, y));
    let mine = spec(&h);
    assert!(!mine.auto && mine.size != auto.size, "{} {}", mine.size, auto.size);
    assert_eq!(mine.spacing, auto.spacing);
    assert_eq!(steps(&h), before + 1);
    press(&mut h, "Fit");
    let back = spec(&h);
    assert!(back.auto && (back.size - auto.size).abs() < 1e-6);
}

#[test]
fn handles_are_added_dragged_on_the_canvas_and_removed() {
    let mut h = harness();
    press(&mut h, "Dots");
    for s in ["Presets", "Layout", "Shapes", "Size", "Corners"] {
        press(&mut h, s);
    }
    press(&mut h, "Add Point");
    press(&mut h, "Add Line");
    let f = spec(&h);
    assert_eq!(f.controls.iter().map(|c| c.kind).collect::<Vec<_>>(), [ControlKind::Point, ControlKind::Line]);
    let before = steps(&h);
    let app = h.state_mut();
    let end = f.controls[1].b;
    let go = |x: f64, y: f64| ToolEvent::Move { x, y, pressure: 1.0 };
    assert!(pointer(app, ToolEvent::Down { x: end[0], y: end[1], pressure: 1.0 }));
    assert!(pointer(app, go(end[0] - 20.0, end[1] + 10.0)));
    assert!(pointer(app, ToolEvent::Up { x: end[0] - 30.0, y: end[1] + 40.0 }));
    assert_eq!(spec(&h).controls[1].b, [end[0] - 30.0, end[1] + 40.0]);
    assert_eq!(steps(&h), before + 1);
    // Reach of the point, then empty canvas, which is left to the tool.
    let app = h.state_mut();
    let r = reach_at(&f.controls[0]);
    assert!(pointer(app, ToolEvent::Down { x: r[0], y: r[1], pressure: 1.0 }));
    assert!(pointer(app, ToolEvent::Up { x: r[0] + 15.0, y: r[1] }));
    assert!(!pointer(app, ToolEvent::Down { x: 2.0, y: 2.0, pressure: 1.0 }));
    assert!((spec(&h).controls[0].range - f.controls[0].range - 15.0).abs() < 1e-6);
    h.run_steps(3);
    press(&mut h, "Remove");
    assert_eq!(spec(&h).controls.len(), 1);
}

#[test]
fn a_preset_is_saved_under_a_name_and_listed() {
    let mut h = harness();
    press(&mut h, "Stars");
    press(&mut h, "Save Preset…");
    h.event(egui::Event::Text("Night Sky".into()));
    h.run_steps(2);
    press(&mut h, "Save");
    assert_eq!(h.state().pattern_panel.group, presets::GROUPS.len());
    h.run_steps(4);
    assert!(h.query_all_by_label("Night Sky").next().is_some());
    press(&mut h, "Basic");
    press(&mut h, "Dots");
    assert_eq!(spec(&h).shape, PatternShape::Circle);
    press(&mut h, "My Presets");
    press(&mut h, "Night Sky");
    assert_eq!(spec(&h).shape, PatternShape::Star);
}

/// Every section, layout, tiling and shape: rows keep to the panel and nothing overflows sideways.
#[test]
fn everything_stays_inside_the_panel() {
    let mut h = harness();
    press(&mut h, "Dots");
    let fills = PatternLayout::ALL
        .iter()
        .map(|l| json!({"layout": l.key()}))
        .chain(PatternShape::ALL.iter().filter(|s| **s != PatternShape::Custom).map(|s| json!({"layout": "hex", "shape": s.key()})));
    for p in fills {
        h.state_mut().run(cmds::SET, p.clone()).unwrap();
        h.run_steps(3);
        let r = h.ctx.memory(|m| m.area_rect(egui::Id::new("shape-pattern"))).unwrap();
        assert!((r.width() - WIDTH - 2.0 * ROWS).abs() < 4.0, "{p}: {r:?}");
    }
}

#[test]
fn the_menu_command_makes_one_and_opens_the_panel() {
    let mut h = harness();
    h.state_mut().pattern_panel.open = false;
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, cmds::CREATE, Value::Null).unwrap();
    assert!(h.state().pattern_panel.open && active(h.state()).is_some());
    let closed = crate::menus::invoke(h.state_mut(), &ctx, OPEN, json!({"open": false}));
    assert!(closed.is_ok() && !h.state().pattern_panel.open);
}

#[test]
fn a_photo_sizes_the_shapes_and_can_be_turned_around() {
    let mut h = harness();
    // Black on the left, white on the right.
    let mut pgm = b"P5 20 15 255\n".to_vec();
    pgm.extend((0..15).flat_map(|_| (0..20).map(|x| x * 13)));
    h.state_mut().services.pick_open = Some(Box::new(move || Some(("/photos/me.pgm".into(), Ok(pgm.clone())))));
    press(&mut h, "Dots");
    for s in ["Presets", "Layout", "Shapes", "Size", "Corners"] {
        press(&mut h, s);
    }
    press(&mut h, "Open a Photo…");
    let m = spec(&h).map.expect("the photo is the size map");
    assert_eq!((m.name.as_str(), m.width, m.invert), ("me.pgm", 20, false));
    press(&mut h, "Light Parts Large");
    assert!(spec(&h).map.unwrap().invert);
}

#[test]
fn my_path_repeats_a_drawn_shape() {
    let mut h = harness();
    press(&mut h, "Dots");
    // Nothing drawn yet: it says what to do.
    press(&mut h, "Presets");
    press(&mut h, "My Path");
    assert!(h.state().ui.status.contains("Pen tool") && spec(&h).shape == PatternShape::Circle);
    let id = active(h.state()).unwrap().0;
    let app = h.state_mut();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[2, 2], [40, 2], [20, 30]]}]}})).unwrap();
    assert_eq!(active(app).unwrap().0, id);
    h.run_steps(3);
    press(&mut h, "My Path");
    let f = spec(&h);
    assert!(f.shape == PatternShape::Custom && f.custom.is_some());
}

#[test]
fn double_clicking_the_layer_thumbnail_reopens_it() {
    let mut h = harness();
    press(&mut h, "Dots");
    h.state_mut().pattern_panel.open = false;
    h.run_steps(30);
    // The layer's row: the eye, then the thumbnail.
    let row = h.query_all_by_label_contains("Shape Pattern 1").map(|n| n.rect()).max_by(|a, b| a.top().total_cmp(&b.top())).expect("layer row");
    let at = pos2(row.left() + 45.0, row.center().y);
    for _ in 0..2 {
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        h.run_steps(1);
    }
    h.run_steps(2);
    assert!(h.state().pattern_panel.open, "{row:?}");
}

#[test]
fn shapes_are_added_dragged_into_order_and_removed() {
    let mut h = harness();
    press(&mut h, "Dots");
    press(&mut h, "Presets");
    press(&mut h, "Layout");
    press(&mut h, "Add Shape");
    press(&mut h, "Add Shape");
    let kinds = |h: &App| spec(h).pieces().iter().map(|p| p.shape).collect::<Vec<_>>();
    assert_eq!(kinds(&h), [PatternShape::Circle, PatternShape::Star, PatternShape::Rectangle]);
    let before = steps(&h);
    let (from, to) = (h.get_by_label("3 Rectangle").rect().center(), h.get_by_label("1 Circle").rect().center());
    drag(&mut h, from, to);
    assert_eq!(kinds(&h), [PatternShape::Rectangle, PatternShape::Circle, PatternShape::Star]);
    assert_eq!(steps(&h), before + 1);
    // The one that was dragged is the one being changed.
    press(&mut h, "Polygon");
    press(&mut h, "Make It a Gap");
    assert_eq!((spec(&h).mix[0].shape, spec(&h).mix[0].size), (PatternShape::Polygon, 0.0));
    press(&mut h, "Row by Row");
    assert_eq!(spec(&h).order, PatternOrder::Rows);
    press(&mut h, "Remove Shape");
    press(&mut h, "Remove Shape");
    assert_eq!((kinds(&h), spec(&h).mix.len()), (vec![PatternShape::Star], 0));
}
