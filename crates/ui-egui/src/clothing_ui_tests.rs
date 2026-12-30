//! The Clothing Mock-Up window in the whole app, with real pointer input.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

type App = Harness<'static, PhotocraftApp>;

fn harness() -> App {
    let mut h = Harness::builder().with_size(vec2(1440.0, 1000.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 600, "height": 600})).unwrap();
        s.execute("shape.create", json!({"kind": "ellipse", "rect": [100, 100, 300, 200]})).unwrap();
        PhotocraftApp::new(s, crate::Services::default())
    });
    h.run_steps(8);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, cmds::NEW, Value::Null).unwrap();
    sewn(&mut h);
    h
}

fn studio(h: &App) -> &Studio {
    h.state().clothing.as_ref().expect("the window is open")
}

/// Steps until the garment asked for is there.
fn sewn(h: &mut App) {
    for _ in 0..600 {
        h.run_steps(2);
        let s = studio(h);
        if s.making.is_none() && s.garment.as_ref().is_some_and(|g| g.0 == s.m.garment) {
            return h.run_steps(4);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("no garment: {:?}", studio(h).trouble);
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
    let inside = h.ctx.memory(|m| m.area_rect(egui::Id::new("clothing"))).expect("window is open");
    let at = h.query_all_by_label(name).map(|n| n.rect().center()).find(|p| inside.contains(*p)).unwrap_or_else(|| panic!("no {name}"));
    drag(h, &[at]);
}

fn dot() -> Vec<u8> {
    let px: Vec<u8> = (0..64 * 32).flat_map(|i| if i % 64 < 32 { [220, 40, 40, 255] } else { [40, 60, 220, 255] }).collect();
    let i = photocraft_codecs::Image::from_u8(64, 32, photocraft_codecs::ChannelLayout::Rgba, px).unwrap();
    photocraft_codecs::encode(&i, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

fn with_art() -> App {
    let mut h = harness();
    h.state_mut().clothing.as_mut().unwrap().put("dot", dot(), None).unwrap();
    h.run_steps(4);
    h
}

#[test]
fn artwork_is_dragged_sized_and_undone() {
    let mut h = with_art();
    let a = studio(&h).m.look.art[0].clone();
    let panel = studio(&h).garment.as_ref().unwrap().1.find(&a.panel).unwrap();
    // On the flat panel.
    let from = studio(&h).screen(1, panel, a.at).unwrap();
    drag(&mut h, &[from, from + vec2(4.0, 6.0), from + vec2(10.0, 18.0)]);
    let b = studio(&h).m.look.art[0].clone();
    assert!(b.at[0] > a.at[0] + 1.0 && b.at[1] < a.at[1] - 2.0 && b.panel == a.panel, "{a:?} {b:?}");
    // By a corner.
    let c = studio(&h).frame(1).unwrap()[2];
    drag(&mut h, &[c, c + vec2(6.0, 4.0), c + vec2(16.0, 9.0)]);
    assert!(studio(&h).m.look.art[0].width > b.width + 2.0);
    // On the garment itself.
    let at = studio(&h).screen(0, panel, studio(&h).m.look.art[0].at).unwrap();
    let before = studio(&h).m.look.art[0].at;
    drag(&mut h, &[at, at + vec2(0.0, 20.0), at + vec2(0.0, 50.0)]);
    assert!(studio(&h).m.look.art[0].at[1] < before[1] - 3.0);
    assert_eq!(studio(&h).m.camera, Camera::default());
    press(&mut h, "Undo");
    assert_eq!(studio(&h).m.look.art[0].at, before);
    // Its corners and its handle are on the garment too.
    let c = studio(&h).frame(0).unwrap();
    drag(&mut h, &[c[2], c[2] + vec2(6.0, 4.0), c[2] + vec2(16.0, 9.0)]);
    let b = studio(&h).m.look.art[0].clone();
    let c = studio(&h).frame(0).unwrap();
    drag(&mut h, &[c[4], c[4] + vec2(6.0, 4.0), c[1]]);
    let a = studio(&h).m.look.art[0].clone();
    assert!(a.turn < -30.0 && a.width == b.width && a.at == before, "{a:?}");
    press(&mut h, "Undo");
    assert_eq!(studio(&h).m.look.art[0], b);
    press(&mut h, "Undo");
    assert!(b.width > studio(&h).m.look.art[0].width + 1.0);
    // Beside the artwork the garment turns.
    let edge = studio(&h).views[0].left_top() + vec2(30.0, 30.0);
    drag(&mut h, &[edge, edge + vec2(40.0, 0.0), edge + vec2(80.0, 0.0)]);
    assert!(studio(&h).m.camera.yaw != 0.0);
}

#[test]
fn done_draws_the_layer_once_and_cancel_takes_a_new_one_away() {
    let count = |h: &App| h.state().session.active().unwrap().doc.walk().len();
    let mut h = with_art();
    let n = count(&h);
    press(&mut h, "Embroidery");
    press(&mut h, "Done");
    assert!(h.state().clothing.is_none());
    let (id, m) = cmds::active(&h.state().session).unwrap();
    assert_eq!((m.look.art.len(), m.look.art[0].print), (1, Print::Embroidery));
    // Opened again from Edit Contents, and left alone.
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "layer.smartObjects.editContents", Value::Null).unwrap();
    sewn(&mut h);
    assert_eq!(studio(&h).layer, id);
    press(&mut h, "Cancel");
    assert_eq!(count(&h), n);
    let mut h = harness();
    press(&mut h, "Cancel");
    assert_eq!(count(&h), n - 1);
}

#[test]
fn another_garment_keeps_the_artwork_in_place() {
    let mut h = with_art();
    press(&mut h, "Hoodie");
    sewn(&mut h);
    let s = studio(&h);
    let g = &s.garment.as_ref().unwrap().1;
    let a = &s.m.look.art[0];
    let p = &g.panels[g.find(&a.panel).unwrap()];
    assert!(p.name == "Front" && a.at[0] > p.lo[0] && a.at[0] < p.hi[0] && a.at[1] > p.lo[1] && a.at[1] < p.hi[1], "{a:?} {:?} {:?}", p.lo, p.hi);
}

#[test]
fn files_and_layers_go_on() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="#e02020"/></svg>"##;
    take(h.state_mut(), &ctx, "/a/sign.svg", svg.to_vec(), None);
    for _ in 0..40 {
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(studio(&h).m.look.art.len(), 1, "{}", h.state().ui.status);
    assert_eq!(studio(&h).m.look.art[0].name, "sign");
    // A cube as an own model: six panels.
    let obj = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nf 4 3 2 1\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";
    take(h.state_mut(), &ctx, "/a/box.obj", obj.into(), None);
    sewn(&mut h);
    assert_eq!(studio(&h).garment.as_ref().unwrap().1.panels.len(), 6);
    let bad = b"nothing".to_vec();
    take(h.state_mut(), &ctx, "/a/bad.png", bad, None);
    assert!(h.state().ui.status_error);
}

/// A bucket hat: a brim, a side that narrows a little, a lid.
fn hat() -> Vec<u8> {
    let mut s = String::new();
    for (r, y) in [(1.7f32, 0.0f32), (1.0, 0.45), (0.86, 1.35)] {
        for i in 0..36 {
            let a = i as f32 / 18.0 * std::f32::consts::PI;
            s += &format!("v {} {y} {}\n", r * a.cos(), -r * a.sin());
        }
    }
    s += "v 0 1.42 0\n";
    for i in 0..36 {
        let n = (i + 1) % 36;
        for r in [0, 36] {
            s += &format!("f {} {} {} {}\n", r + i + 1, r + n + 1, r + n + 37, r + i + 37);
        }
        s += &format!("f {} {} 109\n", i + 73, n + 73);
    }
    s.into_bytes()
}

#[test]
fn a_model_is_cut_by_clicks_and_its_panels_joined() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    take(h.state_mut(), &ctx, "hat.obj", hat(), None);
    sewn(&mut h);
    let cuts = |h: &App| match &studio(h).m.garment {
        Source::Model { cutting, .. } => (cutting.cuts.len(), cutting.joins.len()),
        _ => panic!("no model"),
    };
    let n = studio(&h).garment.as_ref().unwrap().1.panels.len();
    assert_eq!(n, 4);
    press(&mut h, "Cut by Hand");
    // Down the front, from the lid to the brim.
    let r = studio(&h).views[0];
    let knot = |h: &App, name: &str, high: bool| {
        let g = &studio(h).garment.as_ref().unwrap().1;
        let p = g.find(name).unwrap();
        let v = g
            .verts
            .iter()
            .filter(|v| v.panel as usize == p && v.p[0].abs() < 1.0)
            .max_by(|a, b| (a.p[1] * if high { 1.0 } else { -1.0 }).total_cmp(&(b.p[1] * if high { 1.0 } else { -1.0 })))
            .unwrap();
        studio(h).screen(0, p, v.uv).unwrap()
    };
    let (a, b) = (knot(&h, "Front", true), knot(&h, "Front", false));
    assert!(r.contains(a) && r.contains(b));
    drag(&mut h, &[a]);
    drag(&mut h, &[b]);
    assert!(cuts(&h).0 > 0, "{:?}", studio(&h).tool);
    sewn(&mut h);
    press(&mut h, "Done Cutting");
    press(&mut h, "Undo");
    sewn(&mut h);
    assert_eq!(cuts(&h).0, 0);
    // The two halves of the side become one again.
    let wide = {
        let g = &studio(&h).garment.as_ref().unwrap().1;
        let f = &g.panels[g.find("Front").unwrap()];
        f.hi[0] - f.lo[0]
    };
    press(&mut h, "Join Panels");
    let spot = |h: &App, name: &str| {
        let g = &studio(h).garment.as_ref().unwrap().1;
        studio(h).screen(1, g.find(name).unwrap(), [0.0, 0.0]).unwrap()
    };
    let (a, b) = (spot(&h, "Front"), spot(&h, "Back"));
    drag(&mut h, &[a]);
    drag(&mut h, &[b]);
    sewn(&mut h);
    assert!(cuts(&h).1 > 0);
    let g = &studio(&h).garment.as_ref().unwrap().1;
    assert_eq!(g.panels.len(), n - 1);
    // One long piece, not a flattened tube: the other side stays open.
    assert!(cuts(&h).0 > 0);
    let long = g.panels.iter().map(|p| p.hi[0] - p.lo[0]).fold(0.0, f32::max);
    assert!(long > wide * 1.5, "{long} {wide}");
}
