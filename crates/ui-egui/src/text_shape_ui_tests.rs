//! The Text Shape panel in the whole app, with real pointer input.

use egui::{Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

type App = Harness<'static, PhotocraftApp>;

fn harness() -> App {
    let mut h = Harness::builder().with_size(vec2(1440.0, 1300.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
        s.execute("type.create", json!({"x": 200, "y": 200, "text": "SUMMER", "size": 40})).unwrap();
        PhotocraftApp::new(s, crate::Services::default())
    });
    h.run_steps(8);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, cmds::SET, Value::Null).unwrap();
    h.run_steps(16);
    h
}

fn drag(h: &mut App, pts: &[Pos2]) {
    h.hover_at(pts[0]);
    h.run_steps(1);
    h.drag_at(pts[0]);
    h.run_steps(1);
    for p in &pts[1..] {
        h.hover_at(*p);
        h.run_steps(1);
    }
    h.drop_at(pts[pts.len() - 1]);
    h.run_steps(4);
}

fn press(h: &mut App, name: &str) {
    let inside = h.ctx.memory(|m| m.area_rect(egui::Id::new("text-shape"))).expect("panel is open");
    let at = h.query_all_by_label(name).map(|n| n.rect().center()).find(|p| inside.contains(*p)).unwrap_or_else(|| panic!("no {name}"));
    drag(h, &[at]);
}

fn text(h: &App) -> TextLayer {
    active(h.state()).unwrap().1.clone()
}

fn screen(h: &App, x: f64, y: f64) -> Pos2 {
    let app = h.state();
    let v = ViewXform::active(app).expect("a canvas");
    v.to_screen(x as f32, y as f32)
}

#[test]
fn looks_are_picked_by_picture() {
    let mut h = harness();
    press(&mut h, "Circle");
    assert_eq!(text(&h).form.unwrap().kind, FormKind::Circle);
    press(&mut h, "Bend");
    press(&mut h, "Flag");
    assert_eq!((text(&h).form, text(&h).warp.unwrap().style.as_str()), (None, "warpFlag"));
    press(&mut h, "Fill");
    press(&mut h, "Fill Heart");
    assert!(text(&h).warp.is_none() && text(&h).form.unwrap().kind == FormKind::FillHeart);
    assert_eq!(text(&h).text, "SUMMER");
    h.run_steps(12);
    assert!(h.state().text_shape.thumbs.len() >= 9);
}

#[test]
fn a_line_drawn_on_the_canvas_carries_the_text() {
    let mut h = harness();
    press(&mut h, "Draw a Line…");
    let pts: Vec<Pos2> = (0..=20).map(|i| screen(&h, 60.0 + f64::from(i) * 15.0, 300.0 - (f64::from(i) * 0.3).sin() * 60.0)).collect();
    drag(&mut h, &pts);
    let t = text(&h);
    let f = t.form.unwrap();
    assert!(f.kind == FormKind::MyLine && f.line.is_some() && h.state().text_shape.line.is_none());
    let r = t.cache.unwrap().content_bounds();
    assert!(r.y1 > 220 && r.x0 > 40 && r.x1 < 400, "{r:?}");
}

#[test]
fn spots_are_added_and_dragged() {
    let mut h = harness();
    press(&mut h, "Styles");
    press(&mut h, "Inflate a Spot");
    let (_, p) = placed(h.state()).unwrap();
    let c = p.at(&p.list[0]);
    let undo = h.state().session.active().unwrap().history.past_len();
    let (from, to) = (screen(&h, c[0], c[1]), screen(&h, c[0] - 50.0, c[1]));
    drag(&mut h, &[from, from + (to - from) * 0.5, to]);
    let (_, q) = placed(h.state()).unwrap();
    assert!((q.at(&q.list[0])[0] - c[0] + 50.0).abs() < 1.5, "{:?} from {c:?}", q.at(&q.list[0]));
    let c = q.at(&q.list[0]);
    let r = q.reach(&q.list[0]);
    let (from, to) = (screen(&h, c[0] + r, c[1]), screen(&h, c[0] + r * 1.5, c[1]));
    drag(&mut h, &[from, to]);
    assert!((placed(h.state()).unwrap().1.list[0].size - 1.5).abs() < 0.05);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), undo + 2);
    press(&mut h, "Remove");
    assert!(text(&h).form.is_none());
}

#[test]
fn typing_goes_on_where_the_letters_are() {
    let mut h = harness();
    press(&mut h, "Circle");
    // The caret goes to the letter that is clicked, on the circle.
    let id = active(h.state()).unwrap().0;
    let app = h.state_mut();
    let (l, aff, _) = crate::type_tool::layout(app, id).unwrap();
    let bend = crate::type_tool::bend(app, id).unwrap();
    for (i, c) in l.clusters.iter().enumerate() {
        let p = bend.apply(f64::from(c.x + c.advance * 0.25), -10.0);
        let q = aff.apply(photocraft_geom::Point::new(p.0, p.1));
        assert_eq!(crate::type_tool::hit_offset(app, id, q.x, q.y), i);
    }
}
