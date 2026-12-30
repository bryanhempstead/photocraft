//! The Shape Pattern panel (Layer › New Fill Layer › Shape Pattern…, a pattern layer's thumbnail, or
//! Window › Shape Pattern) and its handles on the canvas. Everything it shows is read from the active
//! layer's own settings, and every change is a `pattern.fill.set`, so it can be reopened at any time
//! and undone like any other edit; a drag is one undo step.

use std::collections::HashMap;

use egui::{Color32, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2};
use photocraft_doc::pattern_fill::{
    ControlKind, CornerKind, MAX_PIECES, PatternControl, PatternFill, PatternLayout, PatternOrder, PatternPiece, PatternPreset, PatternShape, Tiling,
};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_engine::pattern_fill_cmds as cmds;
use photocraft_vector::pattern_presets as presets;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, ViewXform};
use crate::theme::{self, Tokens};
use crate::widgets;

pub const OPEN: &str = "window.shapePattern";

const WIDTH: f32 = 320.0;
/// Between controls in a row, and between rows.
pub(crate) const GAP: f32 = 8.0;
pub(crate) const ROWS: f32 = 12.0;
pub(crate) const ROW: f32 = 24.0;
const LABEL: f32 = 76.0;
const FIELD: f32 = 74.0;
/// Inside the scroll bar; a button is half of it.
pub(crate) const INNER: f32 = WIDTH - 12.0;
pub(crate) const HALF: f32 = (INNER - GAP) / 2.0;
const ACROSS: usize = 4;
pub(crate) const THUMB: usize = 112;
/// Points within which a handle is grabbed.
pub(crate) const GRAB: f32 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    /// The point, or one end of the line.
    A,
    B,
    Whole,
    Range,
}

/// The panel's own state (not saved).
#[derive(Default)]
pub struct PatternPanel {
    pub open: bool,
    group: usize,
    /// The name being typed for a new preset.
    naming: Option<String>,
    drag: Option<(usize, Part, [f64; 2], PatternControl)>,
    /// Counts drags, so that each is its own undo step.
    drags: u64,
    thumbs: HashMap<String, TextureHandle>,
    /// The shape of the mix being changed.
    piece: usize,
}

/// The active layer's pattern settings.
fn active(app: &PhotocraftApp) -> Option<(LayerId, &PatternFill)> {
    let st = app.session.active()?;
    let l = st.doc.layer(st.active_layer?)?;
    Some((l.id, cmds::of(l)?))
}

/// Menu commands: a new pattern opens the panel on it.
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        OPEN => {
            app.pattern_panel.open = params.get("open").and_then(Value::as_bool).unwrap_or(true);
            Some(Ok(json!({"open": app.pattern_panel.open})))
        }
        cmds::CREATE => {
            let r = app.run(id, params.clone());
            app.pattern_panel.open |= r.is_ok();
            Some(r)
        }
        _ => None,
    }
}

pub(crate) fn run(app: &mut PhotocraftApp, cmd: &str, p: Value) {
    if let Err(e) = app.run(cmd, p) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

// ---- Thumbnails ----

/// Pictures of presets, layouts and shapes, a few drawn per frame.
struct Shop {
    /// How many may still be drawn this frame.
    left: std::cell::Cell<u32>,
}

impl Shop {
    fn picture(&self, panel: &mut PatternPanel, ctx: &egui::Context, key: &str, preset: &dyn Fn() -> PatternPreset) -> Option<egui::TextureId> {
        if let Some(t) = panel.thumbs.get(key) {
            return Some(t.id());
        }
        // The next frame draws more.
        ctx.request_repaint();
        self.left.set(self.left.get().checked_sub(1)?);
        let k = THUMB as f64 / 100.0;
        let p = presets::sample(&preset()).transform(&photocraft_geom::Affine { m: [k, 0.0, 0.0, k, 0.0, 0.0] });
        let side = THUMB as i32;
        let cover = photocraft_vector::path_coverage(&p, photocraft_geom::Rect::new(0, 0, side, side));
        let px = cover.iter().map(|v| Color32::from_white_alpha((v * 255.0).round() as u8)).collect();
        let t = ctx.load_texture(format!("shape-pattern-{key}"), egui::ColorImage::new([THUMB; 2], px), egui::TextureOptions::LINEAR);
        let id = t.id();
        panel.thumbs.insert(key.into(), t);
        Some(id)
    }

    fn tile(&self, panel: &mut PatternPanel, ui: &mut Ui, key: &str, name: &str, picked: bool, preset: &dyn Fn() -> PatternPreset) -> Response {
        let tex = self.picture(panel, ui.ctx(), key, preset);
        tile(ui, name, picked, tex)
    }
}

/// A picture (a dot while it is not drawn yet) with its name under it, to click.
pub(crate) fn tile(ui: &mut Ui, name: &str, picked: bool, tex: Option<egui::TextureId>) -> Response {
    let t = Tokens::get(ui.ctx());
    let w = (ui.max_rect().width() - GAP * (ACROSS as f32 - 1.0)) / ACROSS as f32;
    let (r, resp) = ui.allocate_exact_size(vec2(w, w + 18.0), Sense::click());
    let pic = Rect::from_min_size(r.min, vec2(w, w));
    let edge = if picked { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, if resp.hovered() { t.text_dim } else { t.field_border }) };
    ui.painter().rect(pic, t.radius_sm, t.field, edge, StrokeKind::Inside);
    if let Some(tex) = tex {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(tex, pic.shrink(5.0), uv, if picked { t.text } else { t.text_dim });
    } else {
        ui.painter().text(pic.center(), egui::Align2::CENTER_CENTER, "…", egui::FontId::proportional(14.0), t.text_dim);
    }
    let font = egui::FontId::proportional(10.5);
    let ink = if picked { t.text } else { t.text_dim };
    let mut job = egui::text::LayoutJob::simple_singleline(tl!(name).to_string(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w);
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, pic.bottom() + 4.0), g, ink);
    let label = name.to_string();
    resp.widget_info(move || egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, picked, &label));
    resp.on_hover_text(tl!(name))
}

pub(crate) fn wrap(ui: &mut Ui, n: usize, mut each: impl FnMut(&mut Ui, usize)) {
    for row in (0..n).step_by(ACROSS) {
        ui.horizontal(|ui| {
            for i in row..(row + ACROSS).min(n) {
                each(ui, i);
            }
        });
    }
}

// ---- Rows ----

/// One line: a name, then controls of the same height.
pub(crate) fn row(ui: &mut Ui, name: &str, tip: &str, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::get(ui.ctx());
    ui.allocate_ui_with_layout(vec2(ui.available_width(), ROW), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_height(ROW);
        let (r, resp) = ui.allocate_exact_size(vec2(LABEL, ROW), Sense::hover());
        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, tl!(name), egui::FontId::proportional(12.0), t.text_dim);
        resp.on_hover_text(tl!(tip));
        add(ui);
    });
}

/// Name, slider and number. Returns the new value.
pub(crate) fn number(ui: &mut Ui, name: &str, v: f64, (lo, hi): (f64, f64), unit: &str, tip: &str) -> Option<f64> {
    let mut x = v as f32;
    let before = x;
    row(ui, name, tip, |ui| {
        let w = ui.available_width() - FIELD - GAP;
        ui.allocate_ui(vec2(w, ROW), |ui| {
            ui.set_width(w);
            // The slider's own range stays put while a typed number may go past it.
            let mut s = x.clamp(lo as f32, hi as f32);
            if widgets::slider(ui, &mut s, lo as f32..=hi as f32, None).changed() {
                x = s;
            }
        });
        // A range of its own per unit keeps small lengths editable to the hundredth.
        widgets::value_field(ui, &mut x, lo.min(0.0) as f32..=(hi * if unit == "px" { 20.0 } else { 1.0 }) as f32, unit, FIELD);
    });
    (x != before).then_some(f64::from(x))
}

pub(crate) fn choice<T: PartialEq + Clone>(ui: &mut Ui, name: &str, id: &str, now: T, options: &[(T, &str)], tip: &str) -> Option<T> {
    let mut v = now;
    let mut changed = false;
    row(ui, name, tip, |ui| changed = widgets::dropdown(ui, id, &mut v, options, ui.available_width()));
    changed.then_some(v)
}

pub(crate) fn check(ui: &mut Ui, on: bool, name: &str, tip: &str) -> bool {
    let mut v = on;
    widgets::checkbox(ui, &mut v, name).on_hover_text(tl!(tip));
    v != on
}

pub(crate) fn button(ui: &mut Ui, name: &str, tip: &str) -> bool {
    ui.add_sized(vec2(HALF, ROW), egui::Button::new(RichText::new(tl!(name)).size(12.0))).on_hover_text(tl!(tip)).clicked()
}

/// Asks for a change; numbers dragged one after another share an undo step per setting.
fn ask(out: &mut Vec<Value>, key: &str, v: impl Into<Value>) {
    out.push(json!({key: v.into(), "coalesce": format!("shape-pattern-{key}")}));
}

// ---- The panel ----

pub fn window(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.pattern_panel.open && app.session.active().is_some() {
        app.pattern_panel.open = panel(ctx, app.last_canvas_rect, "shape-pattern", "Shape Pattern", |ui| body(app, ui));
    }
}

/// A floating panel at the canvas' right edge that scrolls. False once closed.
pub(crate) fn panel(ctx: &egui::Context, canvas: Rect, id: &str, title: &str, add: impl FnOnce(&mut Ui)) -> bool {
    let t = Tokens::get(ctx);
    let frame = egui::Frame::NONE
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .corner_radius(egui::CornerRadius::same(t.radius_lg as u8))
        .shadow(egui::Shadow { offset: [0, 10], blur: 30, spread: 0, color: t.shadow })
        .inner_margin(egui::Margin::same(ROWS as i8));
    let mut open = true;
    egui::Window::new(tl!(title))
        .id(egui::Id::new(id))
        .title_bar(false)
        .resizable(false)
        .frame(frame)
        .default_pos(pos2((canvas.right() - WIDTH - 2.0 * ROWS - 14.0).max(canvas.left() + 8.0), canvas.top() + 14.0))
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing = vec2(GAP, ROWS);
            ui.horizontal(|ui| {
                ui.label(RichText::new(tl!(title)).font(theme::semibold(13.0)).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    open = !crate::icons::button(ui, "x", 20.0, false, tl!("Close")).clicked();
                });
            });
            widgets::hairline(ui);
            let tall = (canvas.height() - 110.0).max(200.0);
            egui::ScrollArea::vertical().max_height(tall).min_scrolled_height(tall).auto_shrink([false, true]).show(ui, |ui| {
                // Clear of the scroll bar.
                ui.set_width(INNER);
                add(ui);
            });
        });
    open
}

fn body(app: &mut PhotocraftApp, ui: &mut Ui) {
    let shop = Shop { left: std::cell::Cell::new(3) };
    let now = active(app).map(|(id, f)| (id, f.clone()));
    if crate::folds::header(ui, "shapePattern.presets", "Presets") {
        preset_grid(app, ui, &shop, now.is_some());
    }
    let Some((id, f)) = now else {
        let t = Tokens::get(ui.ctx());
        ui.label(RichText::new(tl!("Pick a preset to fill the selection, the active shape or the canvas.")).size(12.0).color(t.text_dim));
        return;
    };
    let mut out = Vec::new();
    if crate::folds::header(ui, "shapePattern.layout", "Layout") {
        layout(&mut app.pattern_panel, ui, &shop, &f, &mut out);
    }
    if !f.is_cells() && crate::folds::header(ui, "shapePattern.shape", "Shapes") {
        shape(app, ui, &shop, id, &f, &mut out);
    }
    if crate::folds::header(ui, "shapePattern.size", "Size") {
        size(ui, &f, &mut out);
    }
    if crate::folds::header(ui, "shapePattern.corners", "Corners") {
        corners(app, ui, &f, &mut out);
    }
    if crate::folds::header(ui, "shapePattern.handles", "Handles") {
        handles(ui, &f, &mut out);
    }
    if crate::folds::header(ui, "shapePattern.picture", "Size From a Picture") {
        picture(app, ui, id, &f, &mut out);
    }
    for mut p in out {
        p["layer"] = json!(id.0);
        run(app, cmds::SET, p);
    }
}

fn preset_grid(app: &mut PhotocraftApp, ui: &mut Ui, shop: &Shop, has_pattern: bool) {
    let groups: Vec<&str> = presets::GROUPS.into_iter().chain([cmds::MINE]).collect();
    ui.horizontal_wrapped(|ui| {
        for (i, g) in groups.iter().enumerate() {
            let on = app.pattern_panel.group == i;
            let tab = widgets::pill_tab(ui, tl!(g), on);
            tab.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, tl!(g)));
            if tab.clicked() {
                app.pattern_panel.group = i;
            }
        }
    });
    let mine = app.pattern_panel.group >= presets::GROUPS.len();
    let group = groups.get(app.pattern_panel.group).copied().unwrap_or(cmds::MINE);
    let list: Vec<PatternPreset> = cmds::all_presets(&app.session).into_iter().filter(|p| p.group == group).collect();
    let (mut pick, mut delete) = (None, None);
    let t = Tokens::get(ui.ctx());
    if mine && list.is_empty() {
        ui.label(RichText::new(tl!("Nothing saved yet. Save Preset keeps the current pattern.")).size(12.0).color(t.text_dim));
    }
    wrap(ui, list.len(), |ui, i| {
        let p = &list[i];
        // A preset saved again under its name gets a new picture.
        let key = if mine { format!("{}-{:?}", p.name, p.fill) } else { format!("preset-{}", p.name) };
        let r = shop.tile(&mut app.pattern_panel, ui, &key, &p.name, false, &|| p.clone());
        if r.clicked() {
            pick = Some(p.name.clone());
        }
        if mine {
            r.context_menu(|ui| {
                if ui.button(tl!("Delete Preset")).clicked() {
                    delete = Some(p.name.clone());
                    ui.close();
                }
            });
        }
    });
    if let Some(name) = pick {
        run(app, if has_pattern { cmds::SET } else { cmds::CREATE }, json!({"preset": name}));
    }
    if let Some(name) = delete {
        run(app, "pattern.fill.deletePreset", json!({"name": name}));
    }
    if !has_pattern {
        return;
    }
    match app.pattern_panel.naming.take() {
        None => {
            if button(ui, "Save Preset…", "Keep this pattern to use on any area; it is scaled to fit") {
                app.pattern_panel.naming = Some(String::new());
            }
        }
        Some(mut name) => {
            let mut done = None;
            ui.horizontal(|ui| {
                let w = ui.available_width() - 2.0 * (64.0 + GAP);
                let edit = ui.add_sized(vec2(w, ROW), egui::TextEdit::singleline(&mut name).hint_text(tl!("Preset name")).char_limit(60));
                if !edit.lost_focus() && !edit.has_focus() {
                    edit.request_focus();
                }
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.add_sized(vec2(64.0, ROW), egui::Button::new(tl!("Save"))).clicked() || enter {
                    done = Some(true);
                }
                if ui.add_sized(vec2(64.0, ROW), egui::Button::new(tl!("Cancel"))).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    done = Some(false);
                }
            });
            match done {
                Some(true) => match app.run("pattern.fill.savePreset", json!({"name": name})) {
                    Ok(_) => app.pattern_panel.group = presets::GROUPS.len(),
                    Err(e) => {
                        (app.ui.status, app.ui.status_error) = (e, true);
                        app.pattern_panel.naming = Some(name);
                    }
                },
                Some(false) => {}
                None => app.pattern_panel.naming = Some(name),
            }
        }
    }
}

fn plain(fill: PatternFill) -> PatternPreset {
    PatternPreset { pitch: 1.0, fill, ..Default::default() }
}

fn layout(panel: &mut PatternPanel, ui: &mut Ui, shop: &Shop, f: &PatternFill, out: &mut Vec<Value>) {
    let cut = photocraft_doc::pattern_fill::PatternEdge::Cut;
    wrap(ui, PatternLayout::ALL.len(), |ui, i| {
        let l = PatternLayout::ALL[i];
        let (shape, edge) = (
            if l == PatternLayout::Flow { PatternShape::Slot } else { PatternShape::Circle },
            if l == PatternLayout::Voronoi || l == PatternLayout::Tiling { cut } else { Default::default() },
        );
        if shop
            .tile(panel, ui, &format!("layout-{}", l.key()), l.label(), l == f.layout, &|| plain(PatternFill { layout: l, shape, edge, ..Default::default() }))
            .clicked()
        {
            ask(out, "layout", l.key());
        }
    });
    if f.layout == PatternLayout::Tiling {
        widgets::hairline(ui);
        wrap(ui, Tiling::ALL.len(), |ui, i| {
            let t = Tiling::ALL[i];
            let made = || plain(PatternFill { layout: PatternLayout::Tiling, tiling: t, edge: cut, ..Default::default() });
            if shop.tile(panel, ui, &format!("tiling-{}", t.key()), t.label(), t == f.tiling, &made).clicked() {
                ask(out, "tiling", t.key());
            }
        });
    }
    if f.layout != PatternLayout::Outline
        && let Some(v) = number(ui, "Angle", f.angle, (-180.0, 180.0), "°", "Turns the whole layout")
    {
        ask(out, "angle", v);
    }
    let lattice = matches!(f.layout, PatternLayout::Grid | PatternLayout::Hex | PatternLayout::Diamond);
    if lattice || f.layout == PatternLayout::Rings {
        let own = if f.layout == PatternLayout::Hex { 0.5 } else { 0.0 };
        if let Some(v) = number(ui, "Row Offset", f.row_shift.unwrap_or(own) * 100.0, (0.0, 100.0), "%", "Moves rows along by this much of the spacing") {
            ask(out, "rowShift", v / 100.0);
        }
        if lattice
            && let Some(v) =
                number(ui, "Column Offset", f.column_shift * 100.0, (0.0, 100.0), "%", "Moves every other column down by this much of the row spacing")
        {
            ask(out, "columnShift", v / 100.0);
        }
        if check(ui, f.row_step, "Each Row Further", "Every row moves on from the last, like stairs, instead of every other row") {
            out.push(json!({"rowStep": !f.row_step}));
        }
    }
    ui.horizontal(|ui| {
        if check(ui, f.cutout, "Cut Out", "Fills the area and leaves the shapes open") {
            out.push(json!({"cutout": !f.cutout}));
        }
        let random = matches!(f.layout, PatternLayout::Random | PatternLayout::Voronoi | PatternLayout::Flow)
            || (f.layout == PatternLayout::Tiling && matches!(f.tiling, Tiling::Panels | Tiling::Circuit | Tiling::Glitch));
        if random {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, "Shuffle", "Another random arrangement") {
                    out.push(json!({"seed": f.seed.wrapping_add(1)}));
                }
            });
        }
    });
}

/// Paths that can be repeated: `customFrom` value and name.
pub(crate) fn own_paths(doc: &Document) -> Vec<(Value, String)> {
    let mut v = Vec::new();
    if doc.work_path.as_ref().is_some_and(|p| !p.is_empty()) {
        v.push((json!("work"), tl!("Work Path").to_string()));
    }
    v.extend(doc.paths.iter().map(|p| (json!(p.name), p.name.clone())));
    let shapes = doc.walk().into_iter().map(|(_, _, l)| l).filter(|l| matches!(l.content, LayerContent::Shape(_)) && cmds::of(l).is_none());
    v.extend(shapes.map(|l| (json!(l.id.0), l.name.clone())));
    v
}

/// A shape by itself in the middle of a tile.
fn portrait(p: &PatternPiece) -> PatternPreset {
    // One large shape instead of a field of small ones.
    let long = if matches!(p.shape, PatternShape::Slot | PatternShape::Rectangle) { p.stretch.max(1.0) } else { 1.0 };
    let f = PatternFill {
        layout: PatternLayout::Grid,
        auto: false,
        size: 6.6 / long * p.size.clamp(0.0, 1.0),
        spacing: [20.0; 2],
        margin: 0.0,
        ..Default::default()
    };
    plain(f.with_shape(p))
}

fn order_picture(order: PatternOrder) -> PatternPreset {
    let piece = |shape, size| PatternPiece { shape, size, sides: 5, inner: 0.45, ..Default::default() };
    let mix = vec![piece(PatternShape::Circle, 0.5), piece(PatternShape::Star, 1.0)];
    plain(PatternFill { layout: PatternLayout::Grid, order, mix, auto: false, size: 1.9, spacing: [2.6; 2], margin: 0.0, seed: 4, ..Default::default() })
}

/// The shapes of the pattern in their order: click one to change it, drag it to another place.
fn piece_strip(panel: &mut PatternPanel, ui: &mut Ui, shop: &Shop, pieces: &mut Vec<PatternPiece>) -> bool {
    const IN_ROW: usize = 6;
    let t = Tokens::get(ui.ctx());
    let side = ((INNER - GAP * (IN_ROW as f32 - 1.0)) / IN_ROW as f32).floor();
    let full = pieces.len() >= MAX_PIECES;
    let n = pieces.len() + usize::from(!full);
    let rows = n.div_ceil(IN_ROW);
    let (all, _) = ui.allocate_exact_size(vec2(INNER, rows as f32 * (side + GAP) - GAP), Sense::hover());
    let place = |i: usize| Rect::from_min_size(all.min + vec2((i % IN_ROW) as f32, (i / IN_ROW) as f32) * (side + GAP), vec2(side, side));
    let mut moved = None;
    for (i, p) in pieces.iter().enumerate() {
        let mut r = place(i);
        let resp = ui.interact(r, ui.id().with(("piece", i)), Sense::click_and_drag());
        let name = if p.size > 0.0 { format!("{} {}", i + 1, tl!(p.shape.label())) } else { format!("{} {}", i + 1, tl!("Gap")) };
        let picked = panel.piece == i;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, picked, &name));
        if resp.clicked() || resp.drag_started() {
            panel.piece = i;
        }
        let to = resp
            .interact_pointer_pos()
            .and_then(|q| (0..pieces.len()).min_by(|a, b| place(*a).center().distance(q).total_cmp(&place(*b).center().distance(q))));
        let mut painter = ui.painter().clone();
        if resp.dragged() {
            r = r.translate(resp.total_drag_delta().unwrap_or_default());
            painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.id()));
            if let Some(to) = to.filter(|to| *to != i) {
                ui.painter().rect_stroke(place(to), t.radius_sm, Stroke::new(2.0, t.accent), StrokeKind::Outside);
            }
        }
        if resp.drag_stopped() {
            moved = to.filter(|to| *to != i).map(|to| (i, to));
        }
        let edge = if picked { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, if resp.hovered() { t.text_dim } else { t.field_border }) };
        painter.rect(r, t.radius_sm, t.field, edge, StrokeKind::Inside);
        if p.size > 0.0 {
            if let Some(tex) = shop.picture(panel, ui.ctx(), &format!("piece-{p:?}"), &|| portrait(p)) {
                painter.image(tex, r.shrink(4.0), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), t.text);
            }
        } else {
            painter.text(r.center(), egui::Align2::CENTER_CENTER, tl!("Gap"), egui::FontId::proportional(10.5), t.text_dim);
        }
        resp.on_hover_text(format!("{name}\n{}", tl!("Drag to change the order")));
    }
    let mut changed = false;
    if !full {
        let r = place(pieces.len());
        let resp = ui.interact(r, ui.id().with("piece-add"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tl!("Add Shape")));
        ui.painter().rect(r, t.radius_sm, t.field, Stroke::new(1.0, if resp.hovered() { t.accent } else { t.field_border }), StrokeKind::Inside);
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(20.0), t.text);
        if resp.clicked() {
            // Something that shows next to what is there.
            let shape = [PatternShape::Star, PatternShape::Circle, PatternShape::Rectangle, PatternShape::Polygon, PatternShape::Slot]
                .into_iter()
                .find(|s| pieces.iter().all(|p| p.shape != *s))
                .unwrap_or_default();
            let sides = if shape == PatternShape::Star { 5 } else { 6 };
            let stretch = if shape == PatternShape::Rectangle { 1.0 } else { 3.0 };
            pieces.push(PatternPiece { shape, sides, stretch, size: 0.6, ..Default::default() });
            panel.piece = pieces.len() - 1;
            changed = true;
        }
        resp.on_hover_text(tl!("Add another shape to the pattern"));
    }
    if let Some((from, to)) = moved {
        let p = pieces.remove(from);
        pieces.insert(to, p);
        panel.piece = to;
        changed = true;
    }
    changed
}

fn shape(app: &mut PhotocraftApp, ui: &mut Ui, shop: &Shop, _id: LayerId, f: &PatternFill, out: &mut Vec<Value>) {
    let paths = app.session.active().map(|d| own_paths(&d.doc)).unwrap_or_default();
    let mut pieces = f.pieces();
    let mixed = pieces.len() > 1;
    // What changed: names the undo step of a drag.
    let mut key = piece_strip(&mut app.pattern_panel, ui, shop, &mut pieces).then_some("");
    let at = app.pattern_panel.piece.min(pieces.len() - 1);
    app.pattern_panel.piece = at;
    if mixed {
        let mut remove = false;
        ui.horizontal(|ui| {
            if button(ui, "Remove Shape", "Takes the picked shape out of the pattern") {
                remove = true;
            }
            let gap = pieces[at].size <= 0.0;
            if button(ui, if gap { "Fill the Gap" } else { "Make It a Gap" }, "Leaves this place in the order empty") {
                pieces[at].size = if gap { 1.0 } else { 0.0 };
                key = Some("");
            }
        });
        if remove {
            pieces.remove(at);
            key = Some("");
        }
        wrap(ui, PatternOrder::ALL.len(), |ui, i| {
            let o = PatternOrder::ALL[i];
            if shop.tile(&mut app.pattern_panel, ui, &format!("order-{}", o.key()), o.label(), o == f.order, &|| order_picture(o)).clicked() {
                ask(out, "order", o.key());
            }
        });
        if f.order == PatternOrder::Random && button(ui, "Shuffle Shapes", "Another random order") {
            out.push(json!({"seed": f.seed.wrapping_add(1)}));
        }
        widgets::hairline(ui);
    }
    let at = at.min(pieces.len() - 1);
    let p = &mut pieces[at];
    wrap(ui, PatternShape::ALL.len(), |ui, i| {
        let s = PatternShape::ALL[i];
        let mine = s == PatternShape::Custom;
        // The user's own shape as it is; a leaf until there is one.
        let custom = p.custom.clone().filter(|_| mine);
        let id = custom.as_ref().map_or_else(|| format!("shape-{}", s.key()), |c| format!("shape-own-{c:?}"));
        let made = || portrait(&PatternPiece { shape: s, custom: custom.clone().or_else(|| mine.then(leaf)), ..Default::default() });
        if shop.tile(&mut app.pattern_panel, ui, &id, s.label(), s == p.shape, &made).clicked() {
            match (mine && p.custom.is_none(), paths.first()) {
                (false, _) => {
                    p.shape = s;
                    key = Some("");
                }
                (true, Some((from, _))) => out.push(json!({"customFrom": from, "piece": at})),
                (true, None) => {
                    app.ui.status = tl!("Draw a path with the Pen tool, or a shape, to repeat it here").into();
                    app.ui.status_error = true;
                }
            }
        }
    });
    if p.shape == PatternShape::Custom && !paths.is_empty() {
        let options: Vec<_> = std::iter::once((usize::MAX, "Choose…")).chain(paths.iter().enumerate().map(|(i, p)| (i, p.1.as_str()))).collect();
        if let Some((from, _)) = choice(ui, "Path", "shape-pattern-path", usize::MAX, &options, "The path or shape to repeat").and_then(|i| paths.get(i)) {
            out.push(json!({"customFrom": from, "piece": at}));
        }
    }
    if mixed
        && p.size > 0.0
        && let Some(v) = number(ui, "Shape Size", p.size * 100.0, (5.0, 200.0), "%", "This shape next to the others")
    {
        p.size = v.max(5.0) / 100.0;
        key = Some("size");
    }
    if matches!(p.shape, PatternShape::Slot | PatternShape::Rectangle)
        && let Some(v) = number(ui, "Length", p.stretch, (1.0, 20.0), "×", "How long, in widths")
    {
        p.stretch = v;
        key = Some("stretch");
    }
    if matches!(p.shape, PatternShape::Polygon | PatternShape::Star) {
        let name = if p.shape == PatternShape::Star { "Points" } else { "Sides" };
        if let Some(v) = number(ui, name, f64::from(p.sides), (3.0, 24.0), "", "How many")
            && v.round() as u32 != p.sides
        {
            p.sides = v.round() as u32;
            key = Some("sides");
        }
    }
    if p.shape == PatternShape::Star
        && let Some(v) = number(ui, "Waist", p.inner * 100.0, (5.0, 100.0), "%", "How deep the notches between the points go")
    {
        p.inner = v / 100.0;
        key = Some("inner");
    }
    if p.shape != PatternShape::Circle
        && let Some(v) = number(ui, "Rotate", p.spin, (-180.0, 180.0), "°", "Turns each shape about its own middle")
    {
        p.spin = v;
        key = Some("spin");
    }
    let round = pieces.iter().all(|p| p.shape == PatternShape::Circle);
    let turning = matches!(f.layout, PatternLayout::Rings | PatternLayout::Spiral | PatternLayout::Sunflower | PatternLayout::Outline | PatternLayout::Flow);
    if !round && turning && check(ui, f.follow, "Follow the Layout", "Shapes turn with the ring, spiral, outline or flow") {
        out.push(json!({"follow": !f.follow}));
    }
    if let Some(key) = key {
        let mut p = if pieces.len() > 1 { json!({"mix": pieces}) } else { single(&pieces[0], mixed) };
        if !key.is_empty() {
            p["coalesce"] = json!(format!("shape-pattern-{key}-{at}"));
        }
        out.push(p);
    }
}

/// The change that makes `p` the only shape. A mix hands its last shape over with its own path.
fn single(p: &PatternPiece, from_mix: bool) -> Value {
    if from_mix {
        return json!({"mix": [PatternPiece { size: 1.0, ..p.clone() }]});
    }
    json!({"shape": p.shape, "stretch": p.stretch, "sides": p.sides, "inner": p.inner, "spin": p.spin})
}

/// What "My Path" shows before there is one.
fn leaf() -> photocraft_doc::Path {
    use photocraft_doc::{Knot, Subpath};
    use photocraft_geom::Point;
    let tip = |y: f64| Knot { anchor: Point::new(0.0, y), in_ctrl: Point::new(-y * 0.9, y * 0.4), out_ctrl: Point::new(y * 0.9, y * 0.4), smooth: false };
    photocraft_doc::Path::new(vec![Subpath { closed: true, knots: vec![tip(-0.5), tip(0.5)], ..Default::default() }])
}

fn size(ui: &mut Ui, f: &PatternFill, out: &mut Vec<Value>) {
    let t = Tokens::get(ui.ctx());
    ui.horizontal(|ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(HALF, ROW), Sense::hover());
        let (word, tip) = if f.auto {
            ("Fitted to the area", "Size, spacing and margin follow the area")
        } else {
            ("Set by hand", "Your numbers are kept; Fit sizes them to the area again")
        };
        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, tl!(word), egui::FontId::proportional(12.0), if f.auto { t.text_dim } else { t.text });
        resp.on_hover_text(tl!(tip));
        if button(ui, "Fit", "Size the pattern to its area again") {
            out.push(json!({"fit": true}));
        }
    });
    if let Some(v) = number(ui, "Coverage", f.coverage * 100.0, (5.0, 90.0), "%", "How much of the area the shapes cover while they are fitted") {
        // Asking for a coverage is asking for the fit.
        out.push(json!({"coverage": v / 100.0, "fit": true, "coalesce": "shape-pattern-coverage"}));
    }
    // About a ninth of the area's short side: the scale the automatic sizes are on.
    let unit = f.area.control_bounds().map_or(20.0, |b| (b.2 - b.0).min(b.3 - b.1) / if f.map.is_some() { 30.0 } else { 9.0 }).max(1.0);
    for (key, name, v, most, tip) in [
        ("size", if f.is_cells() { "Cell" } else { "Size" }, f.size, 2.0, "How wide each shape is"),
        ("margin", "Margin", f.margin, 2.0, "Kept clear along the edge"),
    ] {
        if let Some(v) = number(ui, name, v, (0.0, most * unit), "px", tip) {
            ask(out, key, v.max(if key == "size" { 0.1 } else { 0.0 }));
        }
    }
    for (i, name, tip) in [(0, "Spacing", "Middle to middle along a row"), (1, "Rows", "Middle to middle between rows")] {
        if let Some(v) = number(ui, name, f.spacing[i], (0.1 * unit, 5.0 * unit), "px", tip) {
            let mut s = f.spacing;
            s[i] = v.max(0.5);
            out.push(json!({"spacing": s, "coalesce": format!("shape-pattern-spacing-{i}")}));
        }
    }
    let edges: Vec<_> = photocraft_doc::pattern_fill::PatternEdge::ALL.iter().map(|e| (*e, e.label())).collect();
    if let Some(e) = choice(ui, "At the Edge", "shape-pattern-edge", f.edge, &edges, "Shapes that would cross the margin") {
        ask(out, "edge", e.key());
    }
}

fn corners(app: &mut PhotocraftApp, ui: &mut Ui, f: &PatternFill, out: &mut Vec<Value>) {
    let kinds: Vec<_> = CornerKind::ALL.iter().map(|c| (*c, c.label())).collect();
    if let Some(c) = choice(ui, "Corners", "shape-pattern-corners", f.corners, &kinds, "Rounded or beveled corners on every shape") {
        ask(out, "corners", c.key());
    }
    // A slot's round ends are full already.
    let full = f.corners == CornerKind::Round && f.shape == PatternShape::Slot && !f.is_cells();
    if f.corners != CornerKind::Sharp
        && !full
        && let Some(v) = number(ui, "Amount", f.corner * 100.0, (0.0, 100.0), "%", "100% is the largest corner that fits")
    {
        ask(out, "corner", v / 100.0);
    }
    if button(ui, "Raised Edges…", "Bevel & Emboss: light and shadow along every edge") {
        let ctx = ui.ctx().clone();
        if let Err(e) = crate::menus::invoke(app, &ctx, "layer.layerStyle.bevelEmboss", Value::Null) {
            (app.ui.status, app.ui.status_error) = (e, true);
        }
    }
}

fn controls_json(c: &[PatternControl]) -> Value {
    serde_json::to_value(c).unwrap_or(Value::Null)
}

fn handles(ui: &mut Ui, f: &PatternFill, out: &mut Vec<Value>) {
    let t = Tokens::get(ui.ctx());
    let mut list = f.controls.clone();
    let (mut key, mut remove) = (String::from("add"), None);
    ui.horizontal(|ui| {
        let (x0, y0, x1, y1) = f.area.control_bounds().unwrap_or((0.0, 0.0, 100.0, 100.0));
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let range = (x1 - x0).min(y1 - y0) * 0.4;
        if button(ui, "Add Point", "Shapes near it change; drag it on the canvas") {
            list.push(PatternControl { a: [cx, cy], b: [cx, cy], range, ..Default::default() });
        }
        if button(ui, "Add Line", "Shapes along it change; drag its ends on the canvas") {
            let d = (x1 - x0) * 0.35;
            list.push(PatternControl { kind: ControlKind::Line, a: [cx - d, cy], b: [cx + d, cy], range, ..Default::default() });
        }
    });
    for (i, c) in list.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            widgets::hairline(ui);
            ui.horizontal(|ui| {
                ui.set_min_height(ROW);
                ui.label(RichText::new(format!("{} {}", tl!(c.kind.label()), i + 1)).font(theme::semibold(12.0)).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let bin = crate::icons::button(ui, "trash", 20.0, false, tl!("Remove"));
                    bin.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tl!("Remove")));
                    if bin.clicked() {
                        remove = Some(i);
                    }
                });
            });
            let mut set = |k: &str| key = format!("{k}-{i}");
            if let Some(v) = number(ui, "Size", c.size * 100.0, (0.0, 300.0), "%", "Shape size at the handle") {
                c.size = v / 100.0;
                set("size");
            }
            if let Some(v) = number(ui, "Turn", c.rotate, (-180.0, 180.0), "°", "Shapes turn by this much at the handle") {
                c.rotate = v;
                set("rotate");
            }
            if !f.is_cells() && f.shape != PatternShape::Custom {
                let shapes = PatternShape::ALL.iter().filter(|s| **s != PatternShape::Custom).map(|s| (Some(*s), s.label()));
                let options: Vec<_> = std::iter::once((None, "Same Shape")).chain(shapes).collect();
                if let Some(v) = choice(ui, "Becomes", "becomes", (c.morph > 0.0).then_some(c.shape), &options, "Shapes turn into this at the handle") {
                    c.shape = v.unwrap_or(c.shape);
                    c.morph = if v.is_none() { 0.0 } else { 1.0 };
                    set("shape");
                }
                if c.morph > 0.0
                    && let Some(v) = number(ui, "Blend", c.morph * 100.0, (1.0, 100.0), "%", "How far shapes go toward it")
                {
                    c.morph = v.max(1.0) / 100.0;
                    set("morph");
                }
            }
            let b = f.area.control_bounds().unwrap_or((0.0, 0.0, 100.0, 100.0));
            if let Some(v) = number(ui, "Reach", c.range, (1.0, (b.2 - b.0).max(b.3 - b.1)), "px", "How far the handle acts") {
                c.range = v;
                set("range");
            }
        });
    }
    if let Some(i) = remove {
        list.remove(i);
        key = "remove".into();
    }
    if list != f.controls {
        let mut p = json!({"controls": controls_json(&list)});
        if key != "add" && key != "remove" {
            p["coalesce"] = json!(format!("shape-pattern-{key}"));
        }
        out.push(p);
    }
}

fn picture(app: &mut PhotocraftApp, ui: &mut Ui, id: LayerId, f: &PatternFill, out: &mut Vec<Value>) {
    let layers: Vec<(u64, String)> = app
        .session
        .active()
        .map(|d| {
            d.doc
                .walk()
                .into_iter()
                .rev()
                .filter(|(_, _, l)| l.id != id && !matches!(l.content, LayerContent::Adjustment(_)))
                .map(|(_, _, l)| (l.id.0, l.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    // A photo is not one of the layers.
    let now = f.map.as_ref().map(|m| layers.iter().find(|l| l.1 == m.name).map_or(u64::MAX, |l| l.0));
    let mut options = vec![(None, "None")];
    options.extend(f.map.as_ref().filter(|_| now == Some(u64::MAX)).map(|m| (now, m.name.as_str())));
    options.extend(layers.iter().map(|l| (Some(l.0), l.1.as_str())));
    match choice(ui, "Picture", "shape-pattern-map", now, &options, "Dark parts give large shapes, light parts small ones") {
        Some(Some(u64::MAX)) | None => {}
        Some(Some(layer)) => out.push(json!({"map": {"layer": layer}})),
        Some(None) => out.push(json!({"map": null})),
    }
    if button(ui, "Open a Photo…", "Use a picture file as the size map") {
        match app.pick_file_bytes() {
            Some(Ok((name, bytes))) => {
                let name = crate::file_open::display_name(&name).to_string();
                match cmds::picture_param(&name, &bytes) {
                    Ok(map) => out.push(json!({"map": map})),
                    Err(e) => (app.ui.status, app.ui.status_error) = (format!("{name}: {e}"), true),
                }
            }
            Some(Err(e)) => (app.ui.status, app.ui.status_error) = (e, true),
            None => {}
        }
    }
    let Some(m) = &f.map else { return };
    if check(ui, m.invert, "Light Parts Large", "Turns the picture around") {
        out.push(json!({"map": {"invert": !m.invert}}));
    }
    if let Some(v) = number(ui, "Contrast", m.contrast * 100.0, (0.0, 400.0), "%", "Pulls the sizes further apart") {
        out.push(json!({"map": {"contrast": v / 100.0}, "coalesce": "shape-pattern-contrast"}));
    }
}

/// Properties panel of a pattern layer.
pub fn properties(app: &mut PhotocraftApp, ui: &mut Ui) {
    if !crate::props_layout::section(ui, "shapePattern", tl!("Shape Pattern")) {
        return;
    }
    if widgets::secondary_button(ui, tl!("Edit Pattern…"), 120.0).clicked() {
        app.pattern_panel.open = true;
    }
}

// ---- Handles on the canvas ----

fn shown(app: &PhotocraftApp) -> Option<(LayerId, &PatternFill)> {
    active(app).filter(|_| app.pattern_panel.open && app.ui.transform.is_none())
}

/// Where the reach is grabbed: straight off the handle's middle.
fn reach_at(c: &PatternControl) -> [f64; 2] {
    match c.kind {
        ControlKind::Point => [c.a[0] + c.range, c.a[1]],
        ControlKind::Line => {
            let (m, n) = (middle(c), normal(c));
            [m[0] + n[0] * c.range, m[1] + n[1] * c.range]
        }
    }
}

fn middle(c: &PatternControl) -> [f64; 2] {
    [(c.a[0] + c.b[0]) / 2.0, (c.a[1] + c.b[1]) / 2.0]
}

fn normal(c: &PatternControl) -> [f64; 2] {
    let (dx, dy) = (c.b[0] - c.a[0], c.b[1] - c.a[1]);
    let l = dx.hypot(dy);
    if l < 1e-9 { [0.0, 1.0] } else { [-dy / l, dx / l] }
}

fn hit(f: &PatternFill, p: [f64; 2], tol: f64) -> Option<(usize, Part)> {
    let near = |q: [f64; 2]| (q[0] - p[0]).hypot(q[1] - p[1]) <= tol;
    f.controls.iter().enumerate().rev().find_map(|(i, c)| {
        let part = match c.kind {
            _ if near(reach_at(c)) => Part::Range,
            _ if near(c.a) => Part::A,
            ControlKind::Line if near(c.b) => Part::B,
            ControlKind::Line if near(middle(c)) => Part::Whole,
            _ => return None,
        };
        Some((i, part))
    })
}

/// Pointer input on the handles, with any tool. Returns true when consumed.
pub fn pointer(app: &mut PhotocraftApp, ev: ToolEvent) -> bool {
    let tol = f64::from(GRAB / app.current_zoom().max(0.01));
    match ev {
        ToolEvent::Down { x, y, .. } => {
            app.pattern_panel.drag = shown(app).and_then(|(_, f)| hit(f, [x, y], tol).and_then(|(i, part)| Some((i, part, [x, y], *f.controls.get(i)?))));
            app.pattern_panel.drags += u64::from(app.pattern_panel.drag.is_some());
            app.pattern_panel.drag.is_some()
        }
        ToolEvent::Move { x, y, .. } => app.pattern_panel.drag.is_some() && drag_to(app, [x, y]),
        ToolEvent::Up { x, y } => {
            let held = app.pattern_panel.drag.is_some() && drag_to(app, [x, y]);
            app.pattern_panel.drag = None;
            held
        }
    }
}

fn drag_to(app: &mut PhotocraftApp, p: [f64; 2]) -> bool {
    let Some((i, part, down, from)) = app.pattern_panel.drag else { return false };
    let d = [p[0] - down[0], p[1] - down[1]];
    let to = |q: [f64; 2]| [q[0] + d[0], q[1] + d[1]];
    let mut c = from;
    match part {
        Part::A if c.kind == ControlKind::Point => (c.a, c.b) = (to(from.a), to(from.a)),
        Part::A => c.a = to(from.a),
        Part::B => c.b = to(from.b),
        Part::Whole => (c.a, c.b) = (to(from.a), to(from.b)),
        Part::Range => {
            c.range = match c.kind {
                ControlKind::Point => (p[0] - c.a[0]).hypot(p[1] - c.a[1]),
                ControlKind::Line => {
                    let (m, n) = (middle(&c), normal(&c));
                    ((p[0] - m[0]) * n[0] + (p[1] - m[1]) * n[1]).abs()
                }
            }
            .max(1.0);
        }
    }
    let Some((id, f)) = active(app) else { return true };
    let mut list = f.controls.clone();
    if list.get(i).is_none_or(|now| *now == c) {
        return true;
    }
    list[i] = c;
    let key = format!("shape-pattern-handle-{}", app.pattern_panel.drags);
    run(app, cmds::SET, json!({"layer": id.0, "controls": controls_json(&list), "coalesce": key}));
    true
}

pub fn draw_overlay(app: &PhotocraftApp, painter: &egui::Painter, xf: &ViewXform) {
    let Some((_, f)) = shown(app) else { return };
    let accent = Tokens::get(painter.ctx()).accent;
    let at = |p: [f64; 2]| xf.to_screen(p[0] as f32, p[1] as f32);
    let (dark, light) = (Stroke::new(3.0, Color32::from_black_alpha(110)), Stroke::new(1.5, Color32::WHITE));
    let line = |a: Pos2, b: Pos2| {
        painter.line_segment([a, b], dark);
        painter.line_segment([a, b], light);
    };
    let held = app.pattern_panel.drag.as_ref().map(|d| (d.0, d.1));
    for (i, c) in f.controls.iter().enumerate() {
        let r = c.range as f32 * xf.zoom;
        let faint = Stroke::new(1.0, Color32::from_white_alpha(170));
        let knob = |p: [f64; 2], part: Part| {
            let fill = if held == Some((i, part)) { Color32::WHITE } else { accent };
            match part {
                Part::Range => {
                    let b = Rect::from_center_size(at(p), vec2(9.0, 9.0));
                    painter.rect(b, 2.0, fill, Stroke::new(1.5, Color32::WHITE), StrokeKind::Outside);
                }
                Part::Whole => {
                    painter.circle(at(p), 3.5, Color32::WHITE, Stroke::new(1.5, Color32::from_black_alpha(140)));
                }
                _ => {
                    painter.circle(at(p), 6.0, fill, Stroke::new(2.0, Color32::WHITE));
                }
            }
        };
        match c.kind {
            ControlKind::Point => {
                painter.circle_stroke(at(c.a), r, dark);
                painter.circle_stroke(at(c.a), r, faint);
            }
            ControlKind::Line => {
                let n = normal(c);
                for k in [-1.0, 1.0] {
                    let side = |p: [f64; 2]| at([p[0] + n[0] * c.range * k, p[1] + n[1] * c.range * k]);
                    painter.line_segment([side(c.a), side(c.b)], dark);
                    painter.line_segment([side(c.a), side(c.b)], faint);
                }
                line(at(c.a), at(c.b));
                knob(c.b, Part::B);
                knob(middle(c), Part::Whole);
            }
        }
        knob(c.a, Part::A);
        knob(reach_at(c), Part::Range);
    }
}

#[cfg(test)]
#[path = "pattern_fill_ui_tests.rs"]
mod tests;
