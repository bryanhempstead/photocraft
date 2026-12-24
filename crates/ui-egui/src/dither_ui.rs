//! Filter › Pixelate › Dither…: a dark panel laid out like the DitherTone plug-in, whose pickers show
//! every option as a small rendering of the user's own layer with the current settings.
//! The fields are the parameters of `filter.pixelate.dither`; keys starting `__` are the panel's own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{self, Color32, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, LayerId, Size};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::theme::mono;

pub const COMMAND: &str = "filter.pixelate.dither";

pub const WIDTH: f32 = 368.0;
const ROW: f32 = 30.0;
const LABEL: f32 = 104.0;
/// Thumbnails are rendered at twice this size.
const THUMB: egui::Vec2 = vec2(84.0, 60.0);

const BLACK: Color32 = Color32::BLACK;
const BOX: Color32 = Color32::from_gray(20);
const LABEL_FILL: Color32 = Color32::from_gray(38);
const PICK_FILL: Color32 = Color32::from_gray(48);
const LINE: Color32 = Color32::from_gray(58);
const EDGE: Color32 = Color32::from_gray(98);
const DIM: Color32 = Color32::from_gray(158);
const LIGHT: Color32 = Color32::from_gray(238);

type Stroked = &'static [&'static [(f32, f32)]];
type Fields = Map<String, Value>;
type Group = (&'static str, Vec<(String, String)>);

/// The plug-in's algorithm menu: `(group, [(parameter value, name)])`.
const ALGORITHMS: &[(&str, &[(&str, &str)])] = &[
    (
        "DIFFUSION",
        &[
            ("floydSteinberg", "Floyd Steinberg"),
            ("jarvisJudiceNinke", "Jarvis-Judice-Ninke"),
            ("stucki", "Stucki"),
            ("burkes", "Burkes"),
            ("atkinson", "Atkinson"),
        ],
    ),
    (
        "MODULATION",
        &[
            ("rowModulation", "Row"),
            ("columnModulation", "Column"),
            ("dispersedModulation", "Dispersed"),
            ("mediumModulation", "Medium"),
            ("heavyModulation", "Heavy"),
            ("circuitModulation", "Circuit"),
            ("tiltModulation", "Tilt"),
            ("gridModulation", "Grid Modulation"),
            ("hBeamModulation", "H Beam"),
            ("vBeamModulation", "V Beam"),
            ("zModulation", "Z-Modulation"),
        ],
    ),
    ("SIERRA", &[("sierra", "Sierra"), ("sierraTwoRow", "Sierra Two-Row"), ("sierraLite", "Sierra Lite")]),
    ("HALFTONE", &[("halftone", "Halftone"), ("halftone225", "Halftone 22.5°"), ("halftone45", "Halftone 45°"), ("xeroxGrain", "Xerox Grain")]),
    ("MOSAIC", &[("mosaicHalftone", "Mosaic Halftone"), ("squareHalftone", "Square Halftone"), ("diamondHalftone", "Diamond Halftone")]),
    (
        "PATTERN",
        &[
            ("matrix", "Matrix"),
            ("knit", "Knit"),
            ("crossSquare", "Cross Square"),
            ("serpentine", "Serpentine"),
            ("rektBlock", "Rekt Block"),
            ("variableHatch", "Variable Hatch"),
        ],
    ),
    ("BAYER", &[("bayer2", "2x2 Bayer"), ("bayer4", "4x4 Bayer"), ("bayer8", "8x8 Bayer")]),
    (
        "OTHER",
        &[
            ("star", "Star"),
            ("grid", "Grid"),
            ("verticalStitch", "Vertical Stitch"),
            ("horizontalStitch", "Horizontal Stitch"),
            ("clock", "Clock"),
            ("cyber", "Cyber"),
            ("biThread", "Bi-thread"),
            ("bytewav", "Bytewav"),
            ("bitslash", "Bitslash"),
            ("noise", "Noise"),
        ],
    ),
    ("SKIP NEIGHBOURS", &[("skipNeighbours", "Skip Neighbours"), ("skip1Neighbours", "Skip 1"), ("skip2Neighbours", "Skip 2")]),
];

pub fn owns(f: &Fields) -> bool {
    f.get("__command").and_then(Value::as_str) == Some(COMMAND)
}

/// Fields the generic opener leaves out, then the settings kept from last time.
pub fn prepare(app: &PhotocraftApp, f: &mut Fields) {
    for (k, v) in [("highlightColor", "#ffffff"), ("midtoneColor", "#999999"), ("shadowColor", "#404040")] {
        f.insert(k.into(), json!(v));
    }
    let saved = app.session.prefs().dialogs.get(COMMAND).and_then(Value::as_object);
    f.insert("__keep".into(), json!(saved.is_none_or(|s| !s.is_empty())));
    for (k, v) in saved.into_iter().flatten() {
        // A damaged entry keeps its default.
        if let Some(cur) = f.get_mut(k)
            && std::mem::discriminant(cur) == std::mem::discriminant(v)
        {
            *cur = v.clone();
        }
    }
}

/// Remember the settings (or that they aren't to be remembered), then dither: the active layer, or every
/// visible pixel layer in a batch.
pub fn confirm(app: &mut PhotocraftApp, f: &Fields) -> Result<Value, String> {
    app.filter_preview = None;
    let params = crate::filter_dialog::params_of(f);
    if f.contains_key("__smartFilter") {
        let (cmd, params) = crate::smart_ui::confirm_command(f, COMMAND.into(), params);
        return app.run(&cmd, params);
    }
    let mut kept = params.as_object().cloned().unwrap_or_default();
    kept.remove("target");
    if !on(f, "__keep") {
        kept.clear();
    }
    app.session.prefs.edit(|p| p.dialogs.insert(COMMAND.into(), Value::Object(kept)));
    if !on(f, "__batch") {
        return app.run(COMMAND, params);
    }
    let st = app.session.active().ok_or("no document")?;
    let (back, ids) = (st.active_layer, pixel_layers(&st.doc));
    if ids.is_empty() {
        return Err("There are no visible pixel layers to dither".into());
    }
    let n = ids.len();
    for id in ids {
        app.session.select_layer(id).map_err(|e| e.to_string())?;
        app.run(COMMAND, params.clone())?;
    }
    if let Some(id) = back {
        app.session.select_layer(id).map_err(|e| e.to_string())?;
    }
    Ok(json!({"layers": n}))
}

fn pixel_layers(doc: &Document) -> Vec<LayerId> {
    doc.walk().iter().filter(|(_, _, l)| l.visible && matches!(l.content, photocraft_doc::LayerContent::Raster(_))).map(|(_, _, l)| l.id).collect()
}

fn on(f: &Fields, k: &str) -> bool {
    f.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn num(f: &Fields, k: &str) -> f32 {
    f.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32
}

fn text(f: &Fields, k: &str) -> String {
    f.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn put(f: &mut Fields, k: &str, v: f32) {
    f.insert(k.into(), json!((v * 10.0).round() / 10.0));
}

// ---- Thumbnails ----

/// The small copy of the layer and the options rendered from it. Lives in egui's memory while the app runs.
#[derive(Default)]
struct Thumbs {
    source: Option<(u64, Arc<Document>)>,
    /// By `field=value`: the settings it was rendered with, and the picture.
    done: HashMap<String, (u64, egui::TextureHandle)>,
}

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// The middle of the active layer (of the whole picture when it has no pixels of its own) as a
/// one-layer document of at most twice [`THUMB`].
fn small_copy(doc: &Document, active: Option<LayerId>) -> Document {
    let max = (THUMB.x as u32 * 2, THUMB.y as u32 * 2);
    let canvas = doc.bounds();
    let bounds = active.and_then(|id| doc.layer(id)).and_then(|l| l.surface()).map(|s| s.content_bounds().intersect(&canvas)).filter(|r| !r.is_empty());
    let r = bounds.unwrap_or(canvas);
    // Big enough to fill a thumbnail; what hangs over is cut off below.
    let k = (r.width() / max.0).min(r.height() / max.1).max(1);
    let p = crate::proxy::proxy_document(doc, k);
    let layer = active.filter(|_| bounds.is_some()).and_then(|id| p.layer(id));
    let area = layer.and_then(|l| l.surface()).map(|s| s.content_bounds().intersect(&p.bounds())).filter(|r| !r.is_empty());
    let buf = match (layer, area) {
        (Some(l), Some(a)) => {
            // As the filter sees it: the layer's pixels without its opacity or being hidden.
            let mut l = l.clone();
            (l.visible, l.opacity, l.clipped) = (true, 1.0, false);
            photocraft_compose::render_layer(&l, a)
        }
        _ => photocraft_compose::flatten(&p),
    };
    let (w, h) = (buf.rect.width() as usize, buf.rect.height() as usize);
    let size = Size::new((w as u32).clamp(1, max.0), (h as u32).clamp(1, max.1));
    let mut out = Document::with_background("dither", size, ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let (cw, ch) = (size.width as usize, size.height as usize);
    let (x0, y0) = (w.saturating_sub(cw) / 2, h.saturating_sub(ch) / 2);
    let data: Vec<f32> = buf.px.chunks_exact(w.max(1)).skip(y0).take(ch).flat_map(|line| line.iter().skip(x0).take(cw)).flatten().copied().collect();
    if data.len() == size.width as usize * size.height as usize * 4
        && let Some(s) = out.layers.first_mut().and_then(|l| l.surface_mut())
    {
        let mut px = photocraft_raster::Surface::new(PixelFormat::RGBA8);
        px.write_region(photocraft_geom::Rect::from_size(size), &data);
        *s = px;
    }
    out
}

/// What the pickers need to render an option.
struct Shop {
    thumbs: Arc<Mutex<Thumbs>>,
    source: Option<Arc<Document>>,
    /// The panel's settings, as command parameters.
    params: Map<String, Value>,
    /// Stop starting new renderings at this time (ms), so the panel stays quick.
    until: f64,
}

impl Shop {
    fn new(app: &PhotocraftApp, ctx: &egui::Context, f: &Fields) -> Self {
        let thumbs: Arc<Mutex<Thumbs>> = ctx.data_mut(|d| d.get_temp_mut_or_default::<Arc<Mutex<Thumbs>>>(egui::Id::new("dither-thumbs")).clone());
        let source = app.session.active().map(|st| {
            let key = hash(&format!("{:?} {} {:?}", st.doc.id, st.revision, st.active_layer));
            let mut t = thumbs.lock().unwrap_or_else(|e| e.into_inner());
            match &t.source {
                Some((k, d)) if *k == key => d.clone(),
                _ => {
                    let d = Arc::new(small_copy(&st.doc, st.active_layer));
                    t.source = Some((key, d.clone()));
                    d
                }
            }
        });
        let mut params = crate::filter_dialog::params_of(f).as_object().cloned().unwrap_or_default();
        params.remove("target");
        // Dots of a size that reads on a thumbnail, whatever the picture's scale.
        params.insert("scale".into(), json!(num(f, "scale").clamp(1.0, 2.0)));
        params.insert("inputDpi".into(), json!(300));
        Shop { thumbs, source, params, until: crate::gpu_canvas::now_ms() + 12.0 }
    }

    /// The rendering of `with`, cached as `key`. An outdated one stays up until its turn comes.
    fn get(&self, ctx: &egui::Context, key: &str, with: &[(&str, Value)]) -> Option<egui::TextureId> {
        let source = self.source.as_ref()?;
        let mut p = self.params.clone();
        p.extend(with.iter().map(|(k, v)| (k.to_string(), v.clone())));
        let p = Value::Object(p);
        let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
        let want = hash(&format!("{:?}{p}", t.source.as_ref().map(|s| s.0)));
        let old = t.done.get(key).map(|(h, tex)| (*h, tex.id()));
        if let Some((h, id)) = old
            && h == want
        {
            return Some(id);
        }
        if crate::gpu_canvas::now_ms() > self.until {
            ctx.request_repaint();
            return old.map(|o| o.1);
        }
        let r = crate::filter_dialog::preview_document(source, source.layers.first().map(|l| l.id), COMMAND, &p, 1)?;
        let buf = photocraft_compose::flatten(&r);
        let px: Vec<u8> = buf.px.iter().flatten().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        let img = egui::ColorImage::from_rgba_unmultiplied([buf.rect.width() as usize, buf.rect.height() as usize], &px);
        let tex = ctx.load_texture(format!("dither-{key}"), img, egui::TextureOptions::NEAREST);
        let id = tex.id();
        t.done.insert(key.into(), (want, tex));
        Some(id)
    }
}

// ---- Controls ----

fn say(ui: &Ui, at: Pos2, align: egui::Align2, s: &str, size: f32, c: Color32) {
    ui.painter().text(at, align, s, mono(size), c);
}

/// One line of the panel: its name in a box, then the control. Returns the name's response (its hover
/// text explains the control, ⌥-click resets it).
fn row(ui: &mut Ui, name: &str, tip: &str, add: impl FnOnce(&mut Ui)) -> Response {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    ui.painter().rect(r, 6.0, BOX, Stroke::new(1.0, LINE), StrokeKind::Inside);
    let l = Rect::from_min_size(r.min + vec2(3.0, 3.0), vec2(LABEL, ROW - 6.0));
    let resp = ui.interact(l, ui.id().with(("dither-label", name)), Sense::click()).on_hover_text(tl!(tip));
    ui.painter().rect(l, 4.0, LABEL_FILL, Stroke::new(1.0, LINE), StrokeKind::Inside);
    say(ui, l.center(), egui::Align2::CENTER_CENTER, tl!(name), 10.5, DIM);
    let rest = Rect::from_min_max(pos2(l.right() + 3.0, l.top()), r.max - vec2(3.0, 3.0));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("dither-row", name)).max_rect(rest).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing = vec2(3.0, 0.0);
    add(&mut child);
    resp
}

fn ring(ui: &Ui, c: Pos2, bright: bool) {
    ui.painter().circle(c, 7.0, BLACK, Stroke::new(1.8, if bright { Color32::from_gray(205) } else { Color32::from_gray(105) }));
}

/// A thin line with a ring on it, filled up to the ring. `live` false: the setting has no effect now.
fn slider(ui: &mut Ui, v: &mut f32, lo: f32, hi: f32, live: bool) -> Response {
    let (r, mut resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW - 6.0), Sense::click_and_drag());
    let track = r.shrink2(vec2(11.0, 0.0));
    if let Some(p) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.clicked())
    {
        let nv = lo + ((p.x - track.left()) / track.width()).clamp(0.0, 1.0) * (hi - lo);
        if nv != *v {
            *v = nv;
            resp.mark_changed();
        }
    }
    let x = track.left() + ((*v - lo) / (hi - lo)).clamp(0.0, 1.0) * track.width();
    let (y, bright) = (r.center().y, Color32::from_gray(if live { 200 } else { 90 }));
    if x - 11.0 > r.left() + 3.0 {
        ui.painter().hline(r.left() + 3.0..=x - 11.0, y, Stroke::new(1.8, bright));
    }
    if x + 11.0 < r.right() - 3.0 {
        ui.painter().hline(x + 11.0..=r.right() - 3.0, y, Stroke::new(1.8, Color32::from_gray(88)));
    }
    ring(ui, pos2(x, y), live);
    resp
}

/// Name, number and slider for a numeric field.
fn number(ui: &mut Ui, f: &mut Fields, name: &str, key: &str, (lo, hi, default): (f32, f32, f32), step: f32, tip: &str) {
    let mut v = num(f, key);
    let before = v;
    let resp = row(ui, name, tip, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(50.0, ROW - 6.0), Sense::hover());
        ui.painter().rect(r, 4.0, PICK_FILL, Stroke::new(1.0, EDGE), StrokeKind::Inside);
        let mut field = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(6.0, 3.0)).translate(vec2(0.0, -2.0))));
        let vis = &mut field.style_mut().visuals;
        vis.override_text_color = Some(LIGHT);
        vis.extreme_bg_color = PICK_FILL;
        for w in [&mut vis.widgets.inactive, &mut vis.widgets.hovered, &mut vis.widgets.active] {
            (w.bg_fill, w.weak_bg_fill, w.bg_stroke) = (Color32::TRANSPARENT, Color32::TRANSPARENT, Stroke::NONE);
        }
        field.style_mut().override_font_id = Some(mono(11.5));
        field.add_sized(field.available_size(), egui::DragValue::new(&mut v).range(lo..=hi).speed(step));
        let mut s = v;
        if slider(ui, &mut s, lo, hi, true).changed() {
            v = (s / step).round() * step;
        }
    });
    if resp.clicked() && ui.input(|i| i.modifiers.alt) {
        v = default;
    }
    if v != before {
        put(f, key, v.clamp(lo, hi));
    }
}

fn chevron(ui: &Ui, c: Pos2) {
    ui.painter().line(vec![c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)], Stroke::new(1.8, LIGHT));
}

/// A drop-down whose list shows every option as a thumbnail. `with` gives the settings that show one.
#[allow(clippy::too_many_arguments)]
fn picker(ui: &mut Ui, shop: &Shop, f: &mut Fields, name: &str, key: &str, groups: &[Group], tip: &str, with: &dyn Fn(&str) -> Vec<(&'static str, Value)>) {
    let cur = match f.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    let mut chosen = None;
    row(ui, name, tip, |ui| {
        let (r, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        ui.painter().rect(r, 4.0, if resp.hovered() { Color32::from_gray(58) } else { PICK_FILL }, Stroke::new(1.0, EDGE), StrokeKind::Inside);
        let label = groups.iter().flat_map(|g| &g.1).find(|(v, _)| *v == cur).map_or(cur.as_str(), |(_, l)| l.as_str());
        ui.painter().text(pos2(r.left() + 10.0, r.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.5), LIGHT);
        chevron(ui, pos2(r.right() - 15.0, r.center().y));
        let frame = egui::Frame::new().fill(Color32::from_gray(12)).stroke(Stroke::new(1.0, EDGE)).corner_radius(6.0).inner_margin(10.0);
        // Scripts open a list by naming its field in `__popup`.
        if f.get("__popup").and_then(Value::as_str) == Some(key) {
            f.remove("__popup");
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
        }
        egui::Popup::from_toggle_button_response(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).frame(frame).show(|ui| {
            const ACROSS: usize = 4;
            let gap = 8.0;
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            let n: usize = groups.iter().map(|g| g.1.len()).sum();
            let across = ACROSS.min(n.max(1));
            ui.set_width(across as f32 * (THUMB.x + gap) + 8.0);
            let tall = (ui.ctx().content_rect().height() * 0.6).max(160.0);
            egui::ScrollArea::vertical().max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
                for (title, options) in groups {
                    if !title.is_empty() {
                        ui.label(egui::RichText::new(tl!(title)).font(mono(10.5)).color(DIM));
                    }
                    for line in options.chunks(ACROSS) {
                        ui.horizontal(|ui| {
                            for (value, label) in line {
                                if cell(ui, shop, key, value, label, *value == cur, with) {
                                    chosen = Some(value.clone());
                                }
                            }
                        });
                    }
                }
            });
            if chosen.is_some() {
                ui.close();
            }
        });
    });
    if let Some(v) = chosen {
        let v = if f.get(key).is_some_and(|c| !c.is_string()) { serde_json::from_str(&v).unwrap_or(Value::String(v)) } else { Value::String(v) };
        f.insert(key.into(), v);
    }
}

fn cell(ui: &mut Ui, shop: &Shop, key: &str, value: &str, label: &str, picked: bool, with: &dyn Fn(&str) -> Vec<(&'static str, Value)>) -> bool {
    let (r, resp) = ui.allocate_exact_size(THUMB + vec2(0.0, 18.0), Sense::click());
    if !ui.is_rect_visible(r) {
        return false;
    }
    let pic = Rect::from_min_size(r.min, THUMB);
    ui.painter().rect_filled(pic, 3.0, Color32::from_gray(26));
    if let Some(id) = shop.get(ui.ctx(), &format!("{key}={value}"), &with(value)) {
        // The whole picture, centred, in its own proportions.
        let size = shop.source.as_ref().map_or(THUMB, |d| vec2(d.size.width as f32, d.size.height as f32));
        let s = (THUMB.x / size.x).min(THUMB.y / size.y);
        ui.painter().image(id, Rect::from_center_size(pic.center(), size * s), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    }
    let edge = if picked { Stroke::new(2.0, LIGHT) } else { Stroke::new(1.0, if resp.hovered() { DIM } else { LINE }) };
    ui.painter().rect_stroke(pic, 3.0, edge, StrokeKind::Inside);
    let mut job = egui::text::LayoutJob::simple_singleline(label.into(), egui::FontId::proportional(10.0), if picked { LIGHT } else { DIM });
    job.wrap = egui::text::TextWrapping::truncate_at_width(THUMB.x);
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, pic.bottom() + 4.0), g, DIM);
    resp.on_hover_text(label).clicked()
}

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// A tone band: its ink swatch and where it starts.
fn tone(ui: &mut Ui, f: &mut Fields, name: &str, (key, ink): (&str, &str), (lo, hi, default): (f32, f32, f32), live: bool, tip: &str) {
    let mut v = num(f, key);
    let resp = row(ui, name, tip, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(50.0, ROW - 6.0), Sense::click());
        let mut c = Color32::from_hex(&text(f, ink)).unwrap_or(Color32::WHITE);
        // A band the mapping doesn't use shows no ink, as in the plug-in; it still opens.
        ui.painter().rect(r, 4.0, if live { c } else { PICK_FILL }, Stroke::new(1.0, EDGE), StrokeKind::Inside);
        crate::widgets::swatch_popup(&resp).show(|ui| {
            if egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque) {
                f.insert(ink.into(), json!(hex(c)));
            }
        });
        slider(ui, &mut v, lo, hi, live);
    });
    if resp.clicked() && ui.input(|i| i.modifiers.alt) {
        v = default;
    }
    if v != num(f, key) {
        put(f, key, v.round());
    }
}

/// Input black, middle and white on the ramp, and the output black and white under its ends.
fn levels(ui: &mut Ui, f: &mut Fields) {
    const KEYS: [(&str, f32); 5] = [("levelsLow", 0.0), ("levelsMid", 127.0), ("levelsHigh", 255.0), ("lumaBlack", 0.0), ("lumaWhite", 255.0)];
    let resp =
        row(ui, "LEVELS", "Rings set the black, middle and white points before dithering; the small handles below limit the darkest and lightest tone", |ui| {
            let (r, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
            let track = Rect::from_min_max(pos2(r.left() + 13.0, r.center().y - 4.0), pos2(r.right() - 11.0, r.center().y));
            let mut mesh = egui::Mesh::default();
            for (p, c) in [(track.left_top(), BLACK), (track.right_top(), Color32::WHITE), (track.right_bottom(), Color32::WHITE), (track.left_bottom(), BLACK)]
            {
                mesh.colored_vertex(p, c);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            ui.painter().add(mesh);
            let at =
                |f: &Fields, i: usize| pos2(track.left() + num(f, KEYS[i].0) / 255.0 * track.width(), if i < 3 { track.center().y } else { r.bottom() - 3.0 });
            let id = resp.id.with("held");
            if let Some(p) = resp.interact_pointer_pos() {
                if resp.drag_started() || resp.clicked() {
                    let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
                    let near = (0..5).min_by(|a, b| at(f, *a).distance_sq(from).total_cmp(&at(f, *b).distance_sq(from))).unwrap_or(1);
                    ui.data_mut(|d| d.insert_temp(id, near));
                }
                let i: usize = ui.data(|d| d.get_temp(id)).unwrap_or(1).min(4);
                let v = ((p.x - track.left()) / track.width() * 255.0).round().clamp(0.0, 255.0);
                // The points stay in order.
                let (lo, mid, hi) = (num(f, "levelsLow"), num(f, "levelsMid"), num(f, "levelsHigh"));
                let v = match i {
                    0 => v.min(mid - 1.0),
                    1 => v.max(lo + 1.0).min(hi - 1.0),
                    2 => v.max(mid + 1.0),
                    3 => v.min(num(f, "lumaWhite")),
                    _ => v.max(num(f, "lumaBlack")),
                };
                put(f, KEYS[i].0, v.clamp(0.0, 255.0));
            }
            for i in 0..3 {
                ring(ui, at(f, i), true);
            }
            for i in 3..5 {
                ui.painter().rect_filled(Rect::from_center_size(at(f, i), vec2(14.0, 5.0)), 2.5, Color32::from_gray(150));
            }
        });
    if resp.clicked() && ui.input(|i| i.modifiers.alt) {
        for (k, d) in KEYS {
            put(f, k, d);
        }
    }
}

/// A section's name between two bent lines. A click folds the section; returns whether it is open.
fn heading(ui: &mut Ui, f: &mut Fields, name: &str) -> bool {
    ui.add_space(10.0);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    let key = format!("__fold {name}");
    if resp.clicked() {
        f.insert(key.clone(), json!(!on(f, &key)));
    }
    let open = !on(f, &key);
    let ink = if resp.hovered() { LIGHT } else { DIM };
    let _ = resp.on_hover_text(if open { tl!("Click to collapse") } else { tl!("Click to open") });
    let g = ui.painter().layout_no_wrap(format!("{} {}", tl!(name), if open { "-" } else { "+" }), mono(12.5), ink);
    let (half, y, s) = (g.size().x / 2.0 + 10.0, r.center().y, Stroke::new(1.0, EDGE));
    ui.painter().galley(r.center() - g.size() / 2.0, g, ink);
    for side in [-1.0, 1.0] {
        let x = |d: f32| r.center().x + side * d;
        let end = r.width() / 2.0 - 18.0;
        ui.painter().line(vec![pos2(x(half), y), pos2(x(end - 5.0), y), pos2(x(end - 1.5), y + 1.5), pos2(x(end), y + 5.0), pos2(x(end), r.bottom() + 2.0)], s);
    }
    open
}

fn button(ui: &mut Ui, name: &str, width: f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    ui.painter().rect(r, 5.0, Color32::from_gray(if resp.hovered() { 40 } else { 20 }), Stroke::new(1.0, EDGE), StrokeKind::Inside);
    say(ui, r.center(), egui::Align2::CENTER_CENTER, tl!(name), 12.5, LIGHT);
    resp.clicked()
}

/// A square button drawn with simple shapes; lit while its setting is on.
fn icon(ui: &mut Ui, which: &str, lit: bool, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ROW, ROW), Sense::click());
    let (fg, bg) = if lit { (Color32::from_gray(20), Color32::from_gray(215)) } else { (Color32::from_gray(165), BOX) };
    ui.painter().rect(r, 5.0, bg, Stroke::new(1.0, if resp.hovered() { LIGHT } else { LINE }), StrokeKind::Inside);
    let (p, c, s) = (ui.painter(), r.center(), Stroke::new(1.6, fg));
    match which {
        "mask" => {
            p.circle_filled(c, 9.0, fg);
            p.text(c, egui::Align2::CENTER_CENTER, "M", mono(12.0), bg);
        }
        "keep" => {
            p.rect_filled(Rect::from_center_size(c, vec2(17.0, 17.0)), 2.0, fg);
            p.rect_filled(Rect::from_min_size(c + vec2(-3.5, -8.5), vec2(8.0, 6.0)), 0.0, bg);
            p.rect_filled(Rect::from_min_size(c + vec2(-5.5, 1.0), vec2(11.0, 7.5)), 0.0, bg);
        }
        "batch" => {
            p.hline(c.x - 6.0..=c.x + 6.0, c.y - 8.0, s);
            p.hline(c.x - 7.5..=c.x + 7.5, c.y - 5.0, s);
            p.rect_filled(Rect::from_min_max(c + vec2(-9.0, -2.5), c + vec2(9.0, 9.0)), 1.5, fg);
            p.add(egui::Shape::convex_polygon(vec![c + vec2(-2.5, 0.0), c + vec2(4.0, 3.2), c + vec2(-2.5, 6.5)], bg, Stroke::NONE));
        }
        "more" => {
            for k in 0..8 {
                let d = egui::Vec2::angled(k as f32 * std::f32::consts::FRAC_PI_4);
                p.line_segment([c + d * 6.0, c + d * 9.5], Stroke::new(3.0, fg));
            }
            p.circle_stroke(c, 5.5, Stroke::new(2.4, fg));
        }
        "knockout" => {
            p.rect_filled(Rect::from_min_max(c + vec2(-9.0, -9.0), c + vec2(3.0, 3.0)), 1.0, fg);
            for (a, b) in [
                ((5.5, -2.0), (9.0, -2.0)),
                ((9.0, 0.5), (9.0, 4.0)),
                ((9.0, 6.5), (9.0, 9.0)),
                ((6.0, 9.0), (2.5, 9.0)),
                ((0.0, 9.0), (-2.0, 9.0)),
                ((-2.0, 7.5), (-2.0, 5.0)),
            ] {
                p.line_segment([c + vec2(a.0, a.1), c + vec2(b.0, b.1)], s);
            }
        }
        _ => {
            p.rect_filled(Rect::from_center_size(c, vec2(17.0, 17.0)), 2.0, fg);
            p.text(c, egui::Align2::CENTER_CENTER, "?", mono(13.0), bg);
        }
    }
    resp.on_hover_text(tl!(tip)).clicked()
}

/// `dither▦tone` in thin lines with cut corners. Dragging it moves the panel.
fn wordmark(ui: &mut Ui) -> egui::Vec2 {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::drag());
    let u = 3.4;
    const O: &[(f32, f32)] = &[(1.0, 3.0), (3.0, 3.0), (4.0, 4.0), (4.0, 8.0), (3.0, 9.0), (1.0, 9.0), (0.0, 8.0), (0.0, 4.0), (1.0, 3.0)];
    const N: &[(f32, f32)] = &[(0.0, 9.0), (0.0, 3.0), (3.0, 3.0), (4.0, 4.0), (4.0, 9.0)];
    const E: &[(f32, f32)] = &[(0.0, 6.0), (4.0, 6.0), (4.0, 4.0), (3.0, 3.0), (1.0, 3.0), (0.0, 4.0), (0.0, 8.0), (1.0, 9.0), (4.0, 9.0)];
    const T: Stroked = &[&[(0.8, 1.0), (0.8, 8.0), (1.8, 9.0), (3.0, 9.0)], &[(0.0, 3.0), (3.0, 3.0)]];
    let letters: [(f32, Stroked); 10] = [
        (4.0, &[&[(4.0, 0.0), (4.0, 9.0), (1.0, 9.0), (0.0, 8.0), (0.0, 4.0), (1.0, 3.0), (4.0, 3.0)]]),
        (0.0, &[&[(0.0, 3.0), (0.0, 9.0)], &[(0.0, 0.2), (0.0, 1.2)]]),
        (3.0, T),
        (4.0, &[&[(0.0, 0.0), (0.0, 9.0)], N]),
        (4.0, &[E]),
        (3.0, &[&[(0.0, 9.0), (0.0, 4.0), (1.0, 3.0), (3.0, 3.0)]]),
        (3.0, T),
        (4.0, &[O]),
        (4.0, &[N]),
        (4.0, &[E]),
    ];
    let (gap, tile) = (1.7, 10.0);
    let total = letters.iter().map(|l| l.0 + gap).sum::<f32>() + tile;
    let mut x = r.center().x - total * u / 2.0;
    let y = r.top() + 8.0;
    let grey = Color32::from_gray(165);
    for (i, (w, lines)) in letters.iter().enumerate() {
        if i == 6 {
            // The tile between the words: a small dither of its own.
            let side = 9.5 * u;
            let b = Rect::from_min_size(pos2(x, y - 1.0), vec2(side, side));
            ui.painter().rect_filled(b, 0.0, grey);
            let c = side / 5.0;
            for (cx, cy) in [(1, 0), (3, 0), (0, 1), (2, 1), (4, 1), (1, 2), (3, 2), (0, 3), (2, 3), (4, 3), (1, 4), (3, 4)] {
                ui.painter().rect_filled(Rect::from_min_size(b.min + vec2(cx as f32 * c, cy as f32 * c), vec2(c, c)), 0.0, BLACK);
            }
            x += (tile + gap * 0.6) * u;
        }
        for line in *lines {
            ui.painter().line(line.iter().map(|(a, b)| pos2(x + a * u, y + b * u)).collect(), Stroke::new(2.6, grey));
        }
        x += (w + gap) * u;
    }
    resp.drag_delta()
}

fn one(options: &[(&str, &str)]) -> Vec<Group> {
    vec![("", options.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect())]
}

/// The option names read from the installed plug-in ("none" alone when it is absent).
fn listed(key: &str) -> Vec<Group> {
    let title = |s: &str| {
        s.split('-').map(|w| w.chars().take(1).flat_map(char::to_uppercase).chain(w.chars().skip(1)).collect::<String>()).collect::<Vec<_>>().join(" ")
    };
    vec![("", crate::filter_dialog::runtime_choices(COMMAND, key).unwrap_or_default().into_iter().map(|v| (v.clone(), title(&v))).collect())]
}

/// The panel. Returns how far it was dragged and, once a button is pressed, whether to apply.
pub fn body(app: &mut PhotocraftApp, ui: &mut Ui, f: &mut Fields) -> (egui::Vec2, Option<bool>) {
    let mut done = None;
    ui.set_width(WIDTH);
    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
    let drag = wordmark(ui);
    ui.horizontal(|ui| {
        let w = (WIDTH - 6.0) / 2.0;
        if button(ui, "CANCEL", w) {
            done = Some(false);
        }
        if button(ui, "SAVE", w) {
            done = Some(true);
        }
    });
    // Folded to its name and buttons, the panel leaves the picture free.
    let folded = on(f, "__folded");
    let (r, resp) = ui.allocate_exact_size(vec2(WIDTH, 18.0), Sense::click());
    if resp.clicked() {
        f.insert("__folded".into(), json!(!folded));
    }
    say(
        ui,
        r.center(),
        egui::Align2::CENTER_CENTER,
        if folded { tl!("+ SHOW CONTROLS") } else { tl!("- HIDE CONTROLS") },
        10.0,
        if resp.hovered() { LIGHT } else { DIM },
    );
    if folded {
        return (drag, done);
    }
    let shop = Shop::new(app, ui.ctx(), f);
    let room = (ui.ctx().content_rect().height() - 176.0).max(200.0);
    // A popup offers only its last height: ask for the room there is.
    egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| settings(app, ui, f, &shop));
    (drag, done)
}

fn settings(app: &PhotocraftApp, ui: &mut Ui, f: &mut Fields, shop: &Shop) {
    if heading(ui, f, "DITHER SETTINGS") {
        dither_settings(app, ui, f, shop);
    }
    if heading(ui, f, "EFFECT CONTROLS") {
        levels(ui, f);
        number(ui, f, "SHARPEN-STRENGTH", "sharpenStrength", (0.0, 200.0, 1.0), 1.0, "Crisper edges before dithering");
        number(ui, f, "SHARPEN-RADIUS", "sharpenRadius", (0.0, 100.0, 1.0), 1.0, "How wide the edges it sharpens are");
        number(ui, f, "DENOISE|NOISE", "noise", (-25.0, 50.0, 0.0), 1.0, "Left smooths the picture, right adds grain");
        number(ui, f, "BLUR", "blur", (0.0, 50.0, 0.0), 0.1, "Softens the picture before dithering");
    }
    if text(f, "mode") != "grade" {
        if heading(ui, f, "TONAL CONTROLS") {
            tonal(ui, f, shop);
        }
    } else if heading(ui, f, "COLOR CONTROLS") {
        color(ui, f, shop);
    }
}

fn dither_settings(app: &PhotocraftApp, ui: &mut Ui, f: &mut Fields, shop: &Shop) {
    let dpi = num(f, "inputDpi");
    row(ui, "DPI QUALITY", "Working resolution: higher gives finer, rounder dots", |ui| {
        let w = (ui.available_width() - 5.0 * 3.0) / 6.0;
        for d in [75, 100, 200, 300, 450, 600] {
            let (r, resp) = ui.allocate_exact_size(vec2(w, ROW - 6.0), Sense::click());
            let sel = dpi.round() as i32 == d;
            ui.painter().rect(r, 4.0, if sel || resp.hovered() { PICK_FILL } else { BOX }, Stroke::new(1.0, LINE), StrokeKind::Inside);
            say(ui, r.center(), egui::Align2::CENTER_CENTER, &d.to_string(), 10.5, if sel { LIGHT } else { DIM });
            if resp.clicked() {
                f.insert("inputDpi".into(), json!(d));
            }
        }
    });
    number(ui, f, "SCALE", "scale", (1.0, 25.0, 4.0), 1.0, "Size of the dots, lines or pattern. Option-click a name to reset it");
    let algorithms: Vec<Group> = ALGORITHMS.iter().map(|(g, o)| (*g, o.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect())).collect();
    picker(ui, shop, f, "ALGORITHM", "algorithm", &algorithms, "How the tones become dots", &|v| vec![("algorithm", json!(v))]);
    let modes = one(&[("tonal", "Tonal"), ("grade", "Color Grade")]);
    picker(ui, shop, f, "RENDER MODE", "mode", &modes, "Tonal prints tone bands in chosen inks; Color Grade dithers the picture's own colors", &|v| {
        vec![("mode", json!(v))]
    });

    let has_mask = app.session.active().and_then(|s| s.doc.layer(s.active_layer?)).is_some_and(|l| l.mask.is_some());
    ui.horizontal(|ui| {
        ui.add_space((WIDTH - 5.0 * ROW - 4.0 * 6.0) / 2.0 - 6.0);
        let masked = f.get("target").and_then(Value::as_str) == Some("mask");
        if icon(ui, "mask", masked, if has_mask { "Dither the layer mask instead of the picture" } else { "Dither the layer mask (this layer has none yet)" }) {
            if masked || !has_mask {
                f.remove("target");
            } else {
                f.insert("target".into(), json!("mask"));
            }
        }
        for (key, tip) in [
            ("keep", "Remember these settings for next time"),
            ("batch", "Dither every visible pixel layer, one after another"),
            ("more", "More settings"),
            ("help", "What the buttons do"),
        ] {
            let k = format!("__{key}");
            let lit = on(f, &k);
            if icon(ui, key, lit, tip) {
                f.insert(k, json!(!lit));
            }
        }
    });
    if on(f, "__help") {
        for line in [
            "M: dither the layer mask instead of the picture.",
            "Disk: remember these settings for next time.",
            "Stack: dither every visible pixel layer.",
            "Gear: more settings.",
            "Option-click a name to reset its slider.",
        ] {
            ui.label(egui::RichText::new(tl!(line)).size(11.5).color(DIM));
        }
    }
    if on(f, "__more") {
        more(ui, f, shop);
    }
}

fn tonal(ui: &mut Ui, f: &mut Fields, shop: &Shop) {
    let maps = one(&[("1", "1 Color"), ("2", "2 Color"), ("3", "3 Color")]);
    // The registry's range field holds a whole number as a float.
    let n = num(f, "tonalMapping").round() as i64;
    f.insert("tonalMapping".into(), json!(n));
    picker(ui, shop, f, "TONAL MAPPING", "tonalMapping", &maps, "How many inks: highlights; highlights and shadows; all three", &|v| {
        vec![("tonalMapping", serde_json::from_str(v).unwrap_or(json!(1)))]
    });
    tone(ui, f, "HIGHLIGHTS", ("highlights", "highlightColor"), (0.0, 170.0, 85.0), true, "Ink of the light tones, and where they start");
    tone(ui, f, "MIDTONES", ("midtones", "midtoneColor"), (0.0, 128.0, 96.0), n == 3, "Ink of the middle tones, and how far they reach");
    tone(ui, f, "SHADOWS", ("shadows", "shadowColor"), (0.0, 78.0, 78.0), n >= 2, "Ink of the dark tones, and where they end");
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(LABEL + 59.0, ROW), Sense::hover());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        row(&mut child, "BACKGROUND", "Click the swatch to switch between black and white paper", |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(50.0, ROW - 6.0), Sense::click());
            let black = text(f, "background") != "white";
            ui.painter().rect(r, 4.0, if black { BLACK } else { Color32::WHITE }, Stroke::new(1.0, EDGE), StrokeKind::Inside);
            if resp.clicked() {
                f.insert("background".into(), json!(if black { "white" } else { "black" }));
            }
        });
        let ko = on(f, "knockout");
        if icon(ui, "knockout", ko, "Leave the background see-through") {
            f.insert("knockout".into(), json!(!ko));
        }
    });
}

fn color(ui: &mut Ui, f: &mut Fields, shop: &Shop) {
    picker(ui, shop, f, "PALETTE", "palettePreset", &listed("palettePreset"), "A ready-made palette, or the picture's own colors", &|v| {
        vec![("palettePreset", json!(v)), ("colorspace", json!("indexed"))]
    });
    let spaces = one(&[("gray", "Gray"), ("rgb", "RGB"), ("indexed", "Indexed")]);
    picker(ui, shop, f, "COLORSPACE", "colorspace", &spaces, "Gray, each channel on its own, or a small palette", &|v| vec![("colorspace", json!(v))]);
    number(ui, f, "INDEX COLOR", "indexedColors", (2.0, 64.0, 8.0), 1.0, "How many colors the palette has");
    let fades = one(&[("false", "Grain"), ("true", "Fade")]);
    picker(ui, shop, f, "GRAIN|FADE", "fade", &fades, "Grain is stippled; Fade is fuller and more posterized", &|v| vec![("fade", json!(v == "true"))]);
    number(ui, f, "SPREAD", "spread", (0.0, 100.0, 100.0), 1.0, "How strongly the pattern breaks the colors up");
    let strength = num(f, "biasStrength");
    picker(ui, shop, f, "GRADE SOURCE", "biasPalette", &listed("biasPalette"), "A look the colors lean towards; Grade Bias sets how much", &|v| {
        // At 0 every look would be the same picture.
        vec![("biasPalette", json!(v)), ("biasStrength", json!(if strength > 0.0 { strength } else { 50.0 }))]
    });
    number(ui, f, "GRADE BIAS", "biasStrength", (0.0, 100.0, 0.0), 1.0, "How much of the chosen look is mixed in");
    number(ui, f, "HUE", "hue", (-180.0, 180.0, 0.0), 1.0, "Turns every color around the wheel");
    number(ui, f, "SATURATION", "saturation", (-100.0, 100.0, 0.0), 1.0, "Duller or stronger colors");
    number(ui, f, "INVERT", "invert", (0.0, 100.0, 0.0), 1.0, "Mixes in the picture's negative");
}

/// Settings the plug-in keeps behind its gear, and PhotoCraft's own.
fn more(ui: &mut Ui, f: &mut Fields, shop: &Shop) {
    if let Some(p) = f.get("__preview").and_then(Value::as_bool) {
        row(ui, "PREVIEW", "Show the result on the picture", |ui| {
            if toggle(ui, p) {
                f.insert("__preview".into(), json!(!p));
            }
        });
    }
    number(ui, f, "AMOUNT", "amount", (0.0, 100.0, 100.0), 1.0, "Mixes the dither with the picture");
    number(ui, f, "BLEED", "bleed", (0.0, 32.0, 0.0), 1.0, "Grows the inks, as on soft paper");
    number(ui, f, "OFFSET", "offset", (-20.0, 20.0, 0.0), 1.0, "Shifts the inks against each other");
    let round = on(f, "rounding");
    row(ui, "ROUNDING", "Rounds the corners of the dots", |ui| {
        if toggle(ui, round) {
            f.insert("rounding".into(), json!(!round));
        }
    });
    let sizing = one(&[("nearest", "Nearest"), ("smooth", "Smooth")]);
    picker(ui, shop, f, "RESAMPLING", "resample", &sizing, "Hard or smooth edges when the dots are scaled back up", &|v| vec![("resample", json!(v))]);
    let index = one(&[("none", "None"), ("diffusion", "Diffusion"), ("pattern", "Pattern"), ("noise", "Noise")]);
    picker(ui, shop, f, "INDEX DITHER", "indexDither", &index, "How colors between two palette entries are mixed", &|v| {
        vec![("indexDither", json!(v)), ("mode", json!("grade")), ("colorspace", json!("indexed"))]
    });
    let styles = one(&[("screen", "Screen"), ("plain", "Plain")]);
    picker(ui, shop, f, "BIAS STYLE", "biasStyle", &styles, "How the grade look is mixed in", &|v| vec![("biasStyle", json!(v)), ("mode", json!("grade"))]);
}

/// On / off as two segments.
fn toggle(ui: &mut Ui, now: bool) -> bool {
    let mut hit = false;
    let w = (ui.available_width() - 3.0) / 2.0;
    for (v, name) in [(true, "ON"), (false, "OFF")] {
        let (r, resp) = ui.allocate_exact_size(vec2(w, ROW - 6.0), Sense::click());
        let sel = v == now;
        ui.painter().rect(r, 4.0, if sel || resp.hovered() { PICK_FILL } else { BOX }, Stroke::new(1.0, LINE), StrokeKind::Inside);
        say(ui, r.center(), egui::Align2::CENTER_CENTER, tl!(name), 10.5, if sel { LIGHT } else { DIM });
        hit |= resp.clicked() && !sel;
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;

    fn app() -> PhotocraftApp {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
        s.execute("paint.gradient", json!({"from": [0, 0], "to": [300, 0], "colors": ["#000000", "#ffffff"]})).unwrap();
        PhotocraftApp::new(s, crate::Services::default())
    }

    #[test]
    fn every_algorithm_is_offered_once() {
        let mut listed: Vec<&str> = ALGORITHMS.iter().flat_map(|g| g.1).map(|o| o.0).collect();
        let mut all: Vec<&str> = photocraft_algo::DitherAlgo::names().collect();
        listed.sort_unstable();
        all.sort_unstable();
        assert_eq!(listed, all);
    }

    /// The panel draws in both modes with every section open, writes only what the command takes, applies
    /// in one step and comes back with the same settings.
    #[test]
    fn panel_draws_applies_and_remembers() {
        let mut h = Harness::builder().with_size(egui::vec2(1200.0, 1000.0)).build_ui_state(|ui, app| crate::dialogs::show(app, ui.ctx()), app());
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        let id = crate::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
        for mode in ["tonal", "grade"] {
            let f = &mut h.state_mut().ui.dialog_mut(id).unwrap().fields;
            f.extend([("mode".to_string(), json!(mode)), ("__more".into(), json!(true)), ("__help".into(), json!(true)), ("scale".into(), json!(7))]);
            h.run_steps(3);
        }
        let steps = h.state().session.active().unwrap().history.past_len();
        crate::dialogs::confirm(h.state_mut(), id).unwrap();
        assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1);
        let id = crate::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
        let f = &h.state_mut().ui.dialog_mut(id).unwrap().fields;
        assert_eq!((num(f, "scale"), text(f, "mode").as_str(), on(f, "__keep")), (7.0, "grade", true));
    }

    /// Different options give different thumbnails of the layer itself.
    #[test]
    fn thumbnails_show_the_layer_with_each_option() {
        let app = app();
        let st = app.session.active().unwrap();
        let small = small_copy(&st.doc, st.active_layer);
        assert!(small.size.width <= 168 && small.size.height <= 120 && small.size.width > 80, "{:?}", small.size);
        let render = |algo: &str| {
            let d = crate::filter_dialog::preview_document(&small, Some(small.layers[0].id), COMMAND, &json!({"algorithm": algo, "scale": 2}), 1).unwrap();
            photocraft_compose::flatten(&d).px
        };
        let (a, b) = (render("floydSteinberg"), render("halftone45"));
        assert_ne!(a, b);
        assert_ne!(a, photocraft_compose::flatten(&small).px);
    }
}
