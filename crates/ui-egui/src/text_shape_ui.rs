//! The Text Shape panel (Type › Text Shape…, or Properties › Text Shape on a type layer): looks to
//! pick by their picture, a few sliders each, a line drawn right on the canvas, and spots that puff
//! up or pinch in parts of the text. Every change is a `type.textShape`; the text stays editable.

use std::collections::HashMap;

use egui::{Color32, RichText, Stroke, StrokeKind, TextureHandle, Ui, vec2};
use photocraft_doc::text_form::{FormKind, FormSpot, MAX_SPOTS};
use photocraft_doc::{Affine, Knot, LayerId, Path, Subpath, TextLayer};
use photocraft_engine::type_form_cmds as cmds;
use photocraft_text::form::{self, Style};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, ViewXform};
use crate::pattern_fill_ui::{GAP, GRAB, ROW, THUMB, button, check, number, own_paths, panel, run, tile, wrap};
use crate::theme::{self, Tokens};
use crate::widgets;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Middle,
    Rim,
}

/// The panel's own state (not saved).
#[derive(Default)]
pub struct TextShapePanel {
    pub open: bool,
    group: Option<usize>,
    /// The spot last touched.
    spot: usize,
    drag: Option<(usize, Part, [f64; 2], FormSpot)>,
    drags: u64,
    /// The line being drawn: empty until the pointer goes down.
    line: Option<Vec<[f64; 2]>>,
    /// Pictures by look, for one font and word.
    thumbs: HashMap<String, TextureHandle>,
    thumbs_for: String,
}

fn active(app: &PhotocraftApp) -> Option<(LayerId, &TextLayer)> {
    cmds::active(&app.session)
}

/// Type › Text Shape… without settings opens the panel.
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != cmds::SET || params.as_object().is_some_and(|o| o.keys().any(|k| k != "layer")) {
        return None;
    }
    if active(app).is_none() {
        return Some(Err("the active layer is not a type layer".into()));
    }
    app.text_shape.open = true;
    Some(Ok(json!({"open": true})))
}

fn set(app: &mut PhotocraftApp, id: LayerId, mut p: Value) {
    p["layer"] = json!(id.0);
    run(app, cmds::SET, p);
}

/// Something to show for My Line and My Shape before there is one.
fn sample_line(shape: bool) -> Path {
    let pts: &[(f64, f64)] =
        if shape { &[(0.0, 0.0), (200.0, -40.0), (200.0, 100.0), (0.0, 60.0)] } else { &[(0.0, 60.0), (60.0, 0.0), (130.0, 70.0), (200.0, 0.0)] };
    let n = pts.len();
    let at = |i: isize| pts[i.clamp(0, n as isize - 1) as usize];
    let knots = (0..n as isize)
        .map(|i| {
            let (a, p, b) = (at(i - 1), at(i), at(i + 1));
            let d = if shape { (0.0, 0.0) } else { ((b.0 - a.0) / 6.0, (b.1 - a.1) / 6.0) };
            let pt = photocraft_geom::Point::new;
            Knot { anchor: pt(p.0, p.1), in_ctrl: pt(p.0 - d.0, p.1 - d.1), out_ctrl: pt(p.0 + d.0, p.1 + d.1), smooth: !shape }
        })
        .collect();
    Path::new(vec![Subpath { closed: shape, knots, ..Default::default() }])
}

/// The user's font and first word in a look, white on nothing.
fn picture(t: &TextLayer, style: &Style) -> Option<egui::ColorImage> {
    let run = t.char_runs().into_iter().next()?;
    let word: String = t.text.split_whitespace().next().unwrap_or("Text").chars().take(7).collect();
    let mut st = run.style;
    st.size_pt = 40.0;
    let mut l = TextLayer { runs: vec![photocraft_doc::text::TextRun { len: word.len(), style: st }], text: word, size_pt: 40.0, ..Default::default() };
    cmds::apply(style, &mut l);
    if let Some(f) = l.form.as_mut().filter(|f| f.kind.is_own()) {
        f.line = Some(sample_line(f.kind == FormKind::MyShape));
    }
    let mut eng = photocraft_text::shared().lock().ok()?;
    let layout = eng.layout(&l, 72.0);
    let warp = photocraft_text::render::layout_form(&layout, &l);
    let [x0, y0, x1, y1] = photocraft_text::render::text_bounds(&layout, warp.as_ref())?;
    let side = THUMB as f64;
    let k = (side / (x1 - x0).max(y1 - y0).max(1e-6)).min(6.0);
    let to = Affine { m: [k, 0.0, 0.0, k, (side - (x0 + x1) * k) / 2.0, (side - (y0 + y1) * k) / 2.0] };
    let s = photocraft_text::render::rasterize_warped(&layout, &to, photocraft_color::PixelFormat::RGBA8, l.antialias, warp.as_ref()).surface;
    let r = photocraft_geom::Rect::new(0, 0, THUMB as i32, THUMB as i32);
    let px = s.read_region(r);
    Some(egui::ColorImage::new([THUMB; 2], px.as_chunks::<4>().0.iter().map(|p| Color32::from_white_alpha((p[3] * 255.0).round() as u8)).collect()))
}

/// The look the text has now.
fn now(t: &TextLayer, all: &[Style]) -> Option<usize> {
    let f = t.form.clone().unwrap_or_default();
    let warp = t.warp.as_ref().map(|w| w.style.as_str()).filter(|w| *w != "warpNone");
    let fits = |s: &Style| {
        let same = s.form.kind == f.kind && s.form.upright == f.upright && s.form.inside == f.inside;
        same && s.warp.and_then(|w| photocraft_text::warp::psd_style(w.0)) == warp
    };
    // Arch and Smile are one kind bent either way.
    all.iter().position(|s| fits(s) && (f.kind != FormKind::Arch || (s.form.bend < 0.0) == (f.bend < 0.0)))
}

pub fn window(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.text_shape.open && app.session.active().is_some() {
        app.text_shape.open = panel(ctx, app.last_canvas_rect, "text-shape", "Text Shape", |ui| body(app, ui));
    }
}

fn hint(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    ui.label(RichText::new(tl!(text)).size(12.0).color(t.text_dim));
}

fn body(app: &mut PhotocraftApp, ui: &mut Ui) {
    let Some((id, t)) = active(app).map(|(id, t)| (id, TextLayer { cache: None, psd_raw: None, ..t.clone() })) else {
        hint(ui, "Pick a type layer to give its text a shape.");
        return;
    };
    let mut out = Vec::new();
    if crate::folds::header(ui, "textShape.styles", "Styles") {
        styles(app, ui, &t, &mut out);
    }
    if crate::folds::header(ui, "textShape.adjust", "Adjust") {
        adjust(app, ui, &t, &mut out);
    }
    if crate::folds::header(ui, "textShape.spots", "Inflate and Pinch") {
        spots(app, ui, &t, &mut out);
    }
    for p in out {
        set(app, id, p);
    }
}

fn styles(app: &mut PhotocraftApp, ui: &mut Ui, t: &TextLayer, out: &mut Vec<Value>) {
    let all = form::styles();
    let current = now(t, &all);
    let open = app.text_shape.group.unwrap_or_else(|| {
        let g = current.map_or(form::GROUPS[0], |i| all[i].group);
        form::GROUPS.iter().position(|x| *x == g).unwrap_or(0)
    });
    ui.horizontal(|ui| {
        for (i, g) in form::GROUPS.iter().enumerate() {
            let tab = widgets::pill_tab(ui, tl!(g), open == i);
            tab.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, open == i, tl!(g)));
            if tab.clicked() {
                app.text_shape.group = Some(i);
            }
        }
    });
    let font =
        t.char_runs().first().map(|r| format!("{} {} {} {}", r.style.font_family, r.style.font_style, r.style.weight, r.style.italic)).unwrap_or_default();
    let look = format!("{font}/{}", t.text.split_whitespace().next().unwrap_or(""));
    if look != app.text_shape.thumbs_for {
        app.text_shape.thumbs.clear();
        app.text_shape.thumbs_for = look;
    }
    let shown: Vec<usize> = (0..all.len()).filter(|i| all[*i].group == form::GROUPS[open]).collect();
    let mut left = 3;
    wrap(ui, shown.len(), |ui, i| {
        let s = &all[shown[i]];
        let panel = &mut app.text_shape;
        if !panel.thumbs.contains_key(s.name) {
            ui.ctx().request_repaint();
            if left > 0 {
                left -= 1;
                let img = picture(t, s).unwrap_or_else(|| egui::ColorImage::filled([1, 1], Color32::TRANSPARENT));
                panel.thumbs.insert(s.name.into(), ui.ctx().load_texture(format!("text-shape-{}", s.name), img, egui::TextureOptions::LINEAR));
            }
        }
        let tex = panel.thumbs.get(s.name).map(|t| t.id());
        if tile(ui, s.name, current == Some(shown[i]), tex).clicked() {
            app.text_shape.group = Some(open);
            // Its own line is asked for first.
            if s.form.kind.is_own() && t.form.as_ref().is_none_or(|f| f.line.is_none()) {
                let from = app.session.active().map(|d| own_paths(&d.doc)).unwrap_or_default().into_iter().next();
                match (s.form.kind, from) {
                    (FormKind::MyShape, Some((v, _))) => out.push(json!({"style": "Straight", "kind": "myShape", "bend": 1.0, "line": v})),
                    _ => start_line(app),
                }
            } else {
                out.push(json!({"style": s.name}));
            }
        }
    });
}

fn start_line(app: &mut PhotocraftApp) {
    app.text_shape.line = Some(Vec::new());
    app.ui.status = tl!("Draw the line for the text on the canvas").into();
    app.ui.status_error = false;
}

fn ask(out: &mut Vec<Value>, key: &str, v: impl Into<Value>) {
    out.push(json!({key: v.into(), "coalesce": format!("text-shape-{key}")}));
}

fn adjust(app: &mut PhotocraftApp, ui: &mut Ui, t: &TextLayer, out: &mut Vec<Value>) {
    let f = t.form.clone().unwrap_or_default();
    if let Some(w) = t.warp.as_ref().filter(|w| w.style != "warpNone") {
        for (key, name, v, tip) in [
            ("bend", "Bend", w.value, "How strongly the text bends"),
            ("across", "Lean Sideways", w.horizontal_distortion, "Makes one end larger than the other"),
            ("down", "Lean Down", w.vertical_distortion, "Makes the top or the bottom wider"),
        ] {
            if let Some(v) = number(ui, name, f64::from(v), (-100.0, 100.0), "%", tip) {
                out.push(json!({"warp": {key: v}, "coalesce": format!("text-shape-warp-{key}")}));
            }
        }
    } else if f.kind == FormKind::Straight {
        hint(ui, "Pick a style above to bend the text.");
    }
    use FormKind::*;
    if matches!(f.kind, Arch | Wave | SCurve | Slope)
        && let Some(v) = number(ui, "Bend", f.bend * 100.0, (-100.0, 100.0), "%", "How strongly the line bends")
    {
        ask(out, "bend", v / 100.0);
    }
    if f.kind.is_fill()
        && let Some(v) = number(ui, "Amount", f.bend.abs() * 100.0, (0.0, 100.0), "%", "How far the text goes into the shape")
    {
        ask(out, "bend", v / 100.0);
    }
    if f.kind == Wave
        && let Some(v) = number(ui, "Waves", f.waves, (0.5, 6.0), "", "How many along the text")
    {
        ask(out, "waves", v);
    }
    if f.kind.is_round() {
        let (name, most) = if f.kind == Spiral { ("Turns", 1440.0) } else { ("Around", 360.0) };
        if let Some(v) = number(ui, name, f.round, (30.0, most), "°", "How far round the text goes; less makes the line larger") {
            ask(out, "round", v);
        }
    }
    if f.kind.is_path() {
        if let Some(v) = number(ui, "Move Along", f.start, (-180.0, 180.0), "°", "Slides the text along its line") {
            ask(out, "start", v);
        }
        if let Some(v) = number(ui, "Off the Line", f.lift * 100.0, (-200.0, 200.0), "%", "How far the letters stand off the line") {
            ask(out, "lift", v / 100.0);
        }
        ui.horizontal(|ui| {
            if check(ui, f.bend_letters, "Bend Letters", "Letters bend with the line instead of only turning") {
                out.push(json!({"bendLetters": !f.bend_letters}));
            }
            if (f.kind.is_round() && f.kind != Spiral || f.kind == MyLine)
                && check(ui, f.inside, "Other Side", "Letters stand on the inside, to read along the bottom")
            {
                out.push(json!({"inside": !f.inside}));
            }
            if f.kind == Slope && check(ui, f.upright, "Upright Letters", "Like stairs") {
                out.push(json!({"upright": !f.upright}));
            }
        });
    }
    ui.horizontal(|ui| {
        let drawing = app.text_shape.line.is_some();
        if button(ui, if drawing { "Cancel Drawing" } else { "Draw a Line…" }, "Drag on the canvas: the text follows the line you draw") {
            if drawing {
                app.text_shape.line = None;
            } else {
                start_line(app);
            }
        }
    });
    let paths = app.session.active().map(|d| own_paths(&d.doc)).unwrap_or_default();
    if !paths.is_empty() {
        let options: Vec<_> = std::iter::once((usize::MAX, "Choose…")).chain(paths.iter().enumerate().map(|(i, p)| (i, p.1.as_str()))).collect();
        for (name, kind, tip) in [("Along", MyLine, "Text runs along this path or shape"), ("Fill", MyShape, "Text is stretched into this path or shape")] {
            let picked = crate::pattern_fill_ui::choice(ui, name, &format!("text-shape-{name}"), usize::MAX, &options, tip);
            if let Some((from, _)) = picked.and_then(|i| paths.get(i)) {
                // A look's own bend would come on top.
                out.push(json!({"style": "Straight", "kind": kind.key(), "bend": 1.0, "line": from}));
            }
        }
    }
}

fn spots_json(s: &[FormSpot]) -> Value {
    serde_json::to_value(s).unwrap_or(Value::Null)
}

fn spots(app: &mut PhotocraftApp, ui: &mut Ui, t: &TextLayer, out: &mut Vec<Value>) {
    let mut list = t.form.as_ref().map(|f| f.spots.clone()).unwrap_or_default();
    let before = list.clone();
    let mut key = None;
    if list.len() < MAX_SPOTS {
        ui.horizontal(|ui| {
            for (name, power, tip) in [
                ("Inflate a Spot", 0.7, "Puffs up part of the text; drag the circle on the canvas"),
                ("Pinch a Spot", -0.7, "Pinches part of the text; drag the circle on the canvas"),
            ] {
                if button(ui, name, tip) {
                    // Next to the last one, not on top of it.
                    let at = [((list.len() as f64 * 0.62 + 1.0) % 2.0) - 1.0, 0.0];
                    list.push(FormSpot { at: if list.is_empty() { [0.0; 2] } else { at }, power, ..Default::default() });
                    app.text_shape.spot = list.len() - 1;
                }
            }
        });
    }
    let c = Tokens::get(ui.ctx());
    let mut remove = None;
    for (i, s) in list.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            widgets::hairline(ui);
            ui.horizontal(|ui| {
                ui.set_min_height(ROW);
                ui.label(
                    RichText::new(format!("{} {}", tl!(if s.power < 0.0 { "Pinch" } else { "Inflate" }), i + 1)).font(theme::semibold(12.0)).color(c.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let bin = crate::icons::button(ui, "trash", 20.0, false, tl!("Remove"));
                    bin.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tl!("Remove")));
                    if bin.clicked() {
                        remove = Some(i);
                    }
                });
            });
            if let Some(v) = number(ui, "Strength", s.power * 100.0, (-100.0, 100.0), "%", "Above 0 puffs up, below 0 pinches") {
                (s.power, key) = (v / 100.0, Some(format!("power-{i}")));
            }
            if let Some(v) = number(ui, "Size", s.size * 100.0, (10.0, 400.0), "%", "How far it reaches, in line heights") {
                (s.size, key) = (v.max(5.0) / 100.0, Some(format!("size-{i}")));
            }
        });
    }
    if let Some(i) = remove {
        list.remove(i);
    }
    if list != before {
        let mut p = json!({"spots": spots_json(&list)});
        if let Some(k) = key {
            p["coalesce"] = json!(format!("text-shape-spot-{k}"));
        }
        out.push(p);
    }
}

/// The button in Properties of a type layer.
pub fn properties(app: &mut PhotocraftApp, ui: &mut Ui) {
    if crate::props_layout::section(ui, "textShape", tl!("Text Shape")) && widgets::secondary_button(ui, tl!("Edit Text Shape…"), 140.0).clicked() {
        app.text_shape.open = true;
    }
}

// ---- On the canvas ----

struct Placed {
    list: Vec<FormSpot>,
    frame: [f64; 4],
    to: Affine,
    high: f64,
}

impl Placed {
    fn at(&self, s: &FormSpot) -> [f64; 2] {
        let [x0, y0, x1, y1] = self.frame;
        let p = photocraft_geom::Point::new(x0 + (s.at[0] + 1.0) / 2.0 * (x1 - x0), y0 + (s.at[1] + 1.0) / 2.0 * (y1 - y0));
        let q = self.to.apply(p);
        [q.x, q.y]
    }
    fn scale(&self) -> f64 {
        let m = self.to.m;
        (m[0] * m[3] - m[1] * m[2]).abs().sqrt().max(1e-9)
    }
    fn reach(&self, s: &FormSpot) -> f64 {
        s.size * self.high * self.scale()
    }
    fn local(&self, p: [f64; 2]) -> Option<[f64; 2]> {
        let q = self.to.inverse()?.apply(photocraft_geom::Point::new(p[0], p[1]));
        let [x0, y0, x1, y1] = self.frame;
        Some([(q.x - x0) / (x1 - x0) * 2.0 - 1.0, (q.y - y0) / (y1 - y0) * 2.0 - 1.0])
    }
}

fn placed(app: &PhotocraftApp) -> Option<(LayerId, Placed)> {
    if !app.text_shape.open || app.ui.transform.is_some() {
        return None;
    }
    let (id, t) = active(app)?;
    let list = t.form.as_ref().map(|f| f.spots.clone()).filter(|s| !s.is_empty())?;
    let (frame, to, high) = cmds::frame(&app.session, id)?;
    Some((id, Placed { list, frame, to, high }))
}

/// Drawing the line, and dragging spots. Returns true when consumed.
pub fn pointer(app: &mut PhotocraftApp, ev: ToolEvent) -> bool {
    if !app.text_shape.open {
        return false;
    }
    if app.text_shape.line.is_some() {
        return draw_line(app, ev);
    }
    match ev {
        ToolEvent::Down { x, y, .. } => {
            let tol = f64::from(GRAB / app.current_zoom().max(0.01));
            let Some((_, p)) = placed(app) else { return false };
            let far = |a: [f64; 2]| (a[0] - x).hypot(a[1] - y);
            let hit = p.list.iter().enumerate().rev().find_map(|(i, s)| {
                let c = p.at(s);
                let part = if far([c[0] + p.reach(s), c[1]]) <= tol {
                    Part::Rim
                } else if far(c) <= tol * 1.5 {
                    Part::Middle
                } else {
                    return None;
                };
                Some((i, part, [x, y], *s))
            });
            app.text_shape.drags += u64::from(hit.is_some());
            app.text_shape.spot = hit.map_or(app.text_shape.spot, |h| h.0);
            app.text_shape.drag = hit;
            hit.is_some()
        }
        ToolEvent::Move { x, y, .. } => app.text_shape.drag.is_some() && drag_to(app, [x, y]),
        ToolEvent::Up { x, y } => {
            let held = app.text_shape.drag.is_some() && drag_to(app, [x, y]);
            app.text_shape.drag = None;
            held
        }
    }
}

fn drag_to(app: &mut PhotocraftApp, p: [f64; 2]) -> bool {
    let (Some((i, part, down, from)), Some((id, now))) = (app.text_shape.drag, placed(app)) else { return true };
    let c = now.at(&from);
    let mut s = from;
    match part {
        Part::Middle => s.at = now.local([c[0] + p[0] - down[0], c[1] + p[1] - down[1]]).unwrap_or(s.at),
        Part::Rim => s.size = ((p[0] - c[0]).hypot(p[1] - c[1]) / (now.high * now.scale())).max(0.05),
    }
    let mut list = now.list;
    if list.get(i).is_none_or(|q| *q == s) {
        return true;
    }
    list[i] = s;
    let key = format!("text-shape-drag-{}", app.text_shape.drags);
    set(app, id, json!({"spots": spots_json(&list), "coalesce": key}));
    true
}

fn draw_line(app: &mut PhotocraftApp, ev: ToolEvent) -> bool {
    let step = f64::from(6.0 / app.current_zoom().max(0.01));
    let Some(line) = app.text_shape.line.as_mut() else { return false };
    match ev {
        ToolEvent::Down { x, y, .. } => *line = vec![[x, y]],
        ToolEvent::Move { x, y, .. } => {
            if line.last().is_some_and(|l| (l[0] - x).hypot(l[1] - y) >= step) {
                line.push([x, y]);
            }
        }
        ToolEvent::Up { x, y } => {
            if line.last().is_some_and(|l| (l[0] - x).hypot(l[1] - y) > step * 0.2) {
                line.push([x, y]);
            }
            // A click is not a line yet: keep waiting for one.
            if line.len() < 3 {
                line.clear();
                return true;
            }
            let mut line = app.text_shape.line.take().unwrap_or_default();
            let long: f64 = line.windows(2).map(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1])).sum();
            // Ending where it began makes a loop.
            let gap = line.first().zip(line.last()).map_or(f64::MAX, |(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]));
            let closed = gap < long * 0.06;
            // A hand shakes: take the middle of each three points, ends stay.
            for _ in 0..3 {
                let old = line.clone();
                for i in 1..line.len() - 1 {
                    line[i] = [0, 1].map(|k| (old[i - 1][k] + 2.0 * old[i][k] + old[i + 1][k]) / 4.0);
                }
            }
            if let Some((id, _)) = active(app) {
                app.ui.status.clear();
                set(app, id, json!({"style": "Straight", "kind": "myLine", "line": line, "closed": closed}));
            }
        }
    }
    true
}

pub fn draw_overlay(app: &PhotocraftApp, painter: &egui::Painter, xf: &ViewXform) {
    if !app.text_shape.open {
        return;
    }
    let accent = Tokens::get(painter.ctx()).accent;
    let at = |p: [f64; 2]| xf.to_screen(p[0] as f32, p[1] as f32);
    let dark = Stroke::new(3.0, Color32::from_black_alpha(110));
    if let Some(line) = &app.text_shape.line {
        let pts: Vec<_> = line.iter().map(|p| at(*p)).collect();
        painter.add(egui::Shape::line(pts.clone(), Stroke::new(4.0, Color32::from_black_alpha(110))));
        painter.add(egui::Shape::line(pts, Stroke::new(2.0, accent)));
        return;
    }
    let Some((_, p)) = placed(app) else { return };
    for (i, s) in p.list.iter().enumerate() {
        let (c, r) = (p.at(s), p.reach(s));
        painter.circle_stroke(at(c), r as f32 * xf.zoom, dark);
        painter.circle_stroke(at(c), r as f32 * xf.zoom, Stroke::new(1.0, Color32::from_white_alpha(200)));
        let fill = if app.text_shape.spot == i { accent } else { Color32::from_gray(90) };
        painter.circle(at(c), 6.0, fill, Stroke::new(2.0, Color32::WHITE));
        let sign = Stroke::new(1.5, Color32::WHITE);
        painter.line_segment([at(c) - vec2(3.0, 0.0), at(c) + vec2(3.0, 0.0)], sign);
        if s.power >= 0.0 {
            painter.line_segment([at(c) - vec2(0.0, 3.0), at(c) + vec2(0.0, 3.0)], sign);
        }
        let b = egui::Rect::from_center_size(at([c[0] + r, c[1]]), vec2(GAP + 1.0, GAP + 1.0));
        painter.rect(b, 2.0, accent, Stroke::new(1.5, Color32::WHITE), StrokeKind::Outside);
    }
}

#[cfg(test)]
#[path = "text_shape_ui_tests.rs"]
mod tests;
