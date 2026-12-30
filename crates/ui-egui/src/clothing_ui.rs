//! The Clothing Mock-Up window (Layer › Clothing Mock-Up…, or a double-click on a mock-up's
//! thumbnail): the garment in 3D above, its flat panels below, everything to change on the right.
//! It works on a copy; Done draws the mock-up into its layer as one undo step.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2};
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::clothing_cmds::{self as cmds, Mockup, Source};
use photocraft_mockup::render::{self, art_at};
use photocraft_mockup::{Art, Camera, Fabric, Garment, Kind, Look, Picture, Print, View, math, model};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::folds::header;
use crate::pattern_fill_ui::{GAP, HALF, INNER, ROW, ROWS, button, check, number, row, wrap};
use crate::theme::{self, Tokens};
use crate::widgets;

/// Pixels of a tile's picture.
const THUMB: usize = 144;
/// The gray under artwork in its tile.
const ART: u8 = 140;
/// Files that go on the cloth, and files that are garments.
const PICTURES: &[&str] = &["png", "jpg", "jpeg", "svg", "psd", "psb", "pcraft", "webp", "tif", "tiff", "gif", "bmp", "heic", "jxl"];
const MODELS: &[&str] = &["obj", "stl"];
/// Shades cloth usually comes in.
const SHADES: [[u8; 3]; 14] = [
    [238, 237, 233],
    [28, 29, 33],
    [138, 141, 146],
    [30, 42, 76],
    [165, 32, 44],
    [38, 72, 52],
    [214, 196, 164],
    [112, 78, 56],
    [236, 188, 60],
    [226, 122, 60],
    [120, 168, 206],
    [232, 172, 184],
    [120, 100, 156],
    [96, 108, 78],
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// Turning the garment, or moving it within its view (Shift, or another button).
    Orbit,
    Pan,
    Flat,
    /// The picked artwork, held this far from its middle (cm).
    Art([f32; 2]),
    Size(Lie),
    Turn(Lie),
}

/// A flat stand-in for the cloth around a place: where it is on the screen, and 1 cm to the right
/// and 1 cm up on the panel there. Kept through a pull, so the folds do not make it jump.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lie {
    at: Pos2,
    right: egui::Vec2,
    up: egui::Vec2,
}

impl Lie {
    /// How far a spot on the screen is from the place, in cm on the panel.
    fn off(&self, p: Pos2) -> [f32; 2] {
        let (d, r, u) = (p - self.at, self.right, self.up);
        let det = r.x * u.y - r.y * u.x;
        if det.abs() < 1e-9 {
            return [0.0; 2];
        }
        [(d.x * u.y - d.y * u.x) / det, (r.x * d.y - r.y * d.x) / det]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tool {
    #[default]
    Move,
    /// Cutting a model: the last point.
    Cut(Option<u32>),
    /// Joining two of its panels: the first.
    Join(Option<usize>),
}

/// One of the two pictures of the garment.
#[derive(Default)]
struct Shot {
    /// What it shows now.
    of: Option<(Look, View, usize, usize, usize, usize)>,
    tex: Option<TextureHandle>,
}

type Made = (Source, Result<Arc<Garment>, String>);

pub struct Studio {
    layer: LayerId,
    /// The document's shades as this screen shows them, like the canvas.
    screen: Option<photocraft_cms::Lut3d>,
    /// Made by opening the window: Cancel takes it away again.
    fresh: bool,
    m: Mockup,
    /// As it was opened, and as it was after the last finished change.
    first: Mockup,
    settled: Mockup,
    past: Vec<Mockup>,
    future: Vec<Mockup>,
    picked: Option<usize>,
    tool: Tool,
    grab: Option<Grab>,
    garment: Option<(Source, Arc<Garment>)>,
    making: Option<Receiver<Made>>,
    /// Why the garment last asked for could not be made.
    trouble: Option<(Source, String)>,
    around: Shot,
    flat: Shot,
    /// Pixels per cm and where 0, 0 lies, in points; none = everything in view.
    flat_view: Option<(f32, [f32; 2])>,
    views: [Rect; 2],
    thumbs: HashMap<String, TextureHandle>,
    pending: Option<Receiver<(String, egui::ColorImage)>>,
    files: Vec<(String, String)>,
    folder: Option<String>,
    /// SVG files being read: name, address, where they go.
    svgs: Vec<(String, String, Option<Pos2>)>,
    /// A layer's tile being dragged onto the garment.
    layer_drag: Option<LayerId>,
}

/// Opens the window on the active mock-up, or makes one first.
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let on = cmds::active(&app.session);
    match id {
        cmds::NEW if params.as_object().is_none_or(|o| o.is_empty()) => {}
        "layer.smartObjects.editContents" if on.is_some() && params.get("layer").is_none() => {}
        _ => return None,
    }
    let fresh = on.is_none();
    let on = match on {
        Some(on) => Ok(on),
        None => app.run(cmds::NEW, json!({})).and_then(|_| cmds::active(&app.session).ok_or_else(|| "the mock-up could not be made".into())),
    };
    Some(on.map(|(layer, m)| {
        let folder = app.session.prefs().dialogs.get(cmds::NEW).and_then(|d| d.get("folder")).and_then(Value::as_str).map(String::from);
        let screen = app.session.active().and_then(|d| app.session.color.display_lut(&d.doc, 17).ok());
        app.clothing = Some(Box::new(Studio {
            layer,
            screen,
            fresh,
            first: m.clone(),
            settled: m.clone(),
            m,
            past: Vec::new(),
            future: Vec::new(),
            picked: None,
            tool: Tool::Move,
            grab: None,
            garment: None,
            making: None,
            trouble: None,
            around: Shot::default(),
            flat: Shot::default(),
            flat_view: None,
            views: [Rect::NOTHING; 2],
            thumbs: HashMap::new(),
            pending: None,
            files: folder.as_deref().map(|f| cmds::in_folder(std::path::Path::new(f))).unwrap_or_default(),
            folder,
            svgs: Vec::new(),
            layer_drag: None,
        }));
        json!({"open": true, "layer": layer.0})
    }))
}

/// Runs work off the window's own thread; on the web there is only one.
fn aside(work: impl FnOnce() + Send + 'static) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(work);
    #[cfg(target_arch = "wasm32")]
    work();
}

/// A garment's picture for its tile, by its key.
fn garment_picture(source: Source) -> Option<egui::ColorImage> {
    let m =
        Mockup { garment: source, look: Look { fabric: Fabric { shade: [214, 214, 212], ..Default::default() }, ..Default::default() }, ..Default::default() };
    let px = m.draw(&View::Around(Camera { yaw: 18.0, ..Default::default() }), THUMB, THUMB, 2).ok()?;
    Some(egui::ColorImage::from_rgba_unmultiplied([THUMB; 2], &px))
}

/// The same sign in every kind of print, close up.
fn print_picture(print: Print) -> Option<egui::ColorImage> {
    let n = 256usize;
    // A thick ring around a dot.
    let px: Vec<u8> = (0..n * n)
        .flat_map(|i| {
            let r = ((i % n) as f32 / n as f32 - 0.5).hypot((i / n) as f32 / n as f32 - 0.5);
            let on = |a: f32, b: f32| math::smooth(a - 0.006, a + 0.006, r) * (1.0 - math::smooth(b - 0.006, b + 0.006, r));
            let (dot, ring) = (1.0 - math::smooth(0.16, 0.172, r), on(0.27, 0.47));
            let c = if dot > 0.0 { [226, 62, 48] } else { [46, 104, 196] };
            [c[0], c[1], c[2], ((dot + ring).min(1.0) * 255.0) as u8]
        })
        .collect();
    let g = Garment {
        panels: vec![photocraft_mockup::Panel { name: "Front".into(), ..Default::default() }],
        verts: [[-4.0, -4.0], [4.0, -4.0], [4.0, 4.0], [-4.0, 4.0]]
            .iter()
            .zip(0u32..)
            .map(|(uv, knot)| photocraft_mockup::Vertex { p: [uv[0], uv[1], 0.0], uv: *uv, knot, ..Default::default() })
            .collect(),
        tris: vec![[0, 1, 2], [0, 2, 3]],
        ..Default::default()
    }
    .finish()?;
    let look =
        Look { fabric: Fabric { shade: [176, 178, 182], ..Default::default() }, art: vec![Art { at: [0.0; 2], width: 4.4, print, ..Default::default() }] };
    // Panel at the top left; 3 cm of it, from the dot to the ring's edge, fill the tile.
    let k = THUMB as f32 / 3.0;
    let px = render::draw(&g, &look, &[Picture::new(n, n, &px)?], &View::Flat { scale: k, from: [-3.5 * k, -2.5 * k] }, THUMB, THUMB, 3);
    Some(egui::ColorImage::from_rgba_unmultiplied([THUMB; 2], &px))
}

/// A square picture to pick, in its own shades. Artwork lies on a gray both black and white show on.
fn tile(ui: &mut Ui, name: &str, tip: &str, picked: bool, tex: Option<&TextureHandle>, back: Option<u8>, sense: Sense) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let w = (INNER - GAP * 3.0) / 4.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, w + 18.0), sense);
    let pic = Rect::from_min_size(r.min, vec2(w, w));
    let edge = if picked { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, if resp.hovered() { t.text_dim } else { t.field_border }) };
    ui.painter().rect(pic, t.radius_sm, back.map_or(t.field, Color32::from_gray), edge, StrokeKind::Inside);
    match tex {
        Some(tex) => {
            let s = tex.size_vec2();
            let fit = s * ((w - 8.0) / s.max_elem().max(1.0));
            ui.painter().image(tex.id(), Rect::from_center_size(pic.center(), fit), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            ui.painter().text(pic.center(), egui::Align2::CENTER_CENTER, "…", egui::FontId::proportional(14.0), t.text_dim);
        }
    }
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), egui::FontId::proportional(11.0), if picked { t.text } else { t.text_dim });
    job.wrap = egui::text::TextWrapping::truncate_at_width(w);
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(pic.center().x - g.size().x / 2.0, pic.bottom() + 4.0), g, t.text_dim);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, picked, name));
    resp.on_hover_text(if tip.is_empty() { name } else { tip })
}

/// A shade to click and change in place.
fn shade(ui: &mut Ui, c: &mut [u8; 3], name: &str) {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(44.0, ROW), Sense::click());
    ui.painter().rect(
        r,
        t.radius_sm,
        Color32::from_rgb(c[0], c[1], c[2]),
        Stroke::new(1.0, if resp.hovered() { t.text } else { t.field_border }),
        StrokeKind::Inside,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    widgets::swatch_popup(&resp).show(|ui| {
        let mut v = egui::ecolor::Hsva::from_srgb(*c);
        if egui::color_picker::color_picker_hsva_2d(ui, &mut v, egui::color_picker::Alpha::Opaque) {
            *c = v.to_srgb();
        }
    });
}

impl Studio {
    /// Files or layers go here: a point on one of the views, or the chest.
    fn put(&mut self, name: &str, bytes: Vec<u8>, at: Option<Pos2>) -> Result<(), String> {
        let hit = at.and_then(|p| self.under(p));
        let g = self.garment.as_ref().map(|g| g.1.clone());
        let panel = hit.and_then(|h| g.as_ref()?.panels.get(h.0).map(|p| p.name.clone()));
        let i = self.m.add(name, bytes, panel.as_deref(), hit.map(|h| h.1)).map_err(|e| e.to_string())?;
        self.picked = Some(i);
        Ok(())
    }

    fn view(&self, which: usize) -> View {
        if which == 0 {
            return View::Around(self.m.camera);
        }
        let r = self.views[1];
        let (scale, from) = self.flat_view.unwrap_or_else(|| {
            let size = self.garment.as_ref().map_or([100.0, 60.0], |g| render::lay_out(&g.1).1);
            let k = ((r.width() - 24.0) / size[0].max(1.0)).min((r.height() - 36.0) / size[1].max(1.0)).max(0.05);
            (k, [(r.width() - size[0] * k) / 2.0, (r.height() - 12.0 - size[1] * k) / 2.0])
        });
        View::Flat { scale, from }
    }

    /// The panel and place on it under the pointer, in either view.
    fn under(&self, p: Pos2) -> Option<(usize, [f32; 2])> {
        let w = self.views.iter().position(|r| r.contains(p))?;
        let (r, g) = (self.views[w], &self.garment.as_ref()?.1);
        render::pick(g, &self.view(w), r.width() as usize, r.height() as usize, [p.x - r.left(), p.y - r.top()])
    }

    /// Where a place on a panel is on the screen.
    fn screen(&self, which: usize, panel: usize, uv: [f32; 2]) -> Option<Pos2> {
        let r = self.views[which];
        let p = render::place(&self.garment.as_ref()?.1, &self.view(which), r.width() as usize, r.height() as usize, panel, uv)?;
        Some(r.min + vec2(p[0], p[1]))
    }

    /// Asks for the garment when it changed; it shows as soon as it is made.
    fn fetch(&mut self, ctx: &egui::Context) {
        if let Some((source, made)) = self.making.as_ref().and_then(|r| r.try_recv().ok()) {
            self.making = None;
            match made {
                Ok(g) => {
                    if let Some((_, old)) = &self.garment {
                        rehome(&mut self.m.look.art, old, &g);
                    }
                    self.garment = Some((source, g));
                    self.trouble = None;
                    (self.around.of, self.flat.of) = (None, None);
                }
                Err(e) => {
                    self.trouble = Some((source, e));
                    if let Some((s, _)) = &self.garment {
                        self.m.garment = s.clone();
                    }
                }
            }
        }
        let have = self.garment.as_ref().is_some_and(|g| g.0 == self.m.garment);
        if !have && self.making.is_none() && self.trouble.as_ref().is_none_or(|t| t.0 != self.m.garment) {
            let (tx, rx) = channel();
            let m = Mockup { garment: self.m.garment.clone(), model: self.m.model.clone(), ..Default::default() };
            let ctx = ctx.clone();
            self.making = Some(rx);
            aside(move || {
                let _ = tx.send((m.garment.clone(), m.garment().map_err(|e| e.to_string())));
                ctx.request_repaint();
            });
        }
    }

    /// Tiles' pictures, drawn one after another aside.
    fn draw_thumbs(&mut self, ctx: &egui::Context) {
        while let Some((k, i)) = self.pending.as_ref().and_then(|r| r.try_recv().ok()) {
            let t = ctx.load_texture(format!("clothing-{k}"), i, egui::TextureOptions::LINEAR);
            self.thumbs.insert(k, t);
        }
        if self.pending.is_none() {
            let (tx, rx) = channel();
            let files: Vec<Source> = self.files.iter().map(|(_, p)| Source::File { path: p.clone() }).collect();
            let ctx = ctx.clone();
            self.pending = Some(rx);
            aside(move || {
                let kinds = Print::ALL.into_iter().map(|p| (format!("{p:?}"), print_picture(p)));
                // Folder garments are read in a moment, the own ones take a second each to drape.
                let own = Kind::ALL.into_iter().map(|kind| Source::Cut { kind, fit: Default::default() });
                let all = kinds.chain(files.into_iter().chain(own).map(|s| (tile_key(&s), garment_picture(s))));
                for (k, i) in all {
                    if let Some(i) = i {
                        if tx.send((k, i)).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
            });
        }
    }

    /// Changes become undo steps once the pointer is up.
    fn settle(&mut self, busy: bool) {
        if !busy && self.m != self.settled {
            self.past.push(std::mem::replace(&mut self.settled, self.m.clone()));
            self.future.clear();
            let over = self.past.len().saturating_sub(100);
            self.past.drain(..over);
        }
    }

    fn step(&mut self, back: bool) {
        self.settle(false);
        let (from, to) = if back { (&mut self.past, &mut self.future) } else { (&mut self.future, &mut self.past) };
        if let Some(m) = from.pop() {
            to.push(std::mem::replace(&mut self.settled, m));
            self.m = self.settled.clone();
            self.picked = self.picked.filter(|p| *p < self.m.look.art.len());
            // The garment is made again without moving the artwork.
            if self.garment.as_ref().is_some_and(|g| g.0 != self.m.garment) {
                self.garment = None;
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let hit = |m: egui::Modifiers, k: egui::Key| ctx.input_mut(|i| i.consume_key(m, k));
        use egui::{Key, Modifiers};
        if hit(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) {
            self.step(false);
        }
        if hit(Modifiers::COMMAND, Key::Z) {
            self.step(true);
        }
        if hit(Modifiers::NONE, Key::Escape) {
            self.tool = Tool::Move;
            self.picked = None;
        }
        let Some(i) = self.picked.filter(|i| *i < self.m.look.art.len()) else { return };
        if hit(Modifiers::NONE, Key::Delete) || hit(Modifiers::NONE, Key::Backspace) {
            self.m.look.art.remove(i);
            self.picked = None;
            return;
        }
        for (k, d) in [(Key::ArrowLeft, [-1.0, 0.0]), (Key::ArrowRight, [1.0, 0.0]), (Key::ArrowUp, [0.0, 1.0]), (Key::ArrowDown, [0.0, -1.0])] {
            for (m, by) in [(Modifiers::SHIFT, 2.0), (Modifiers::NONE, 0.2)] {
                if hit(m, k) {
                    let at = &mut self.m.look.art[i].at;
                    *at = [at[0] + d[0] * by, at[1] + d[1] * by];
                }
            }
        }
    }

    // ---- The two views ----

    fn show(&mut self, ui: &mut Ui, which: usize, rect: Rect) {
        let t = Tokens::get(ui.ctx());
        self.views[which] = rect;
        ui.painter().rect_filled(rect, t.radius_sm, t.field);
        let resp = ui.interact(rect, ui.id().with(("clothing-view", which)), Sense::click_and_drag());
        self.drag(ui, which, &resp);
        let p = ui.painter().with_clip_rect(rect);
        if let Some(g) = self.garment.as_ref().map(|g| g.1.clone()) {
            self.picture(ui, which, rect, &g);
            self.marks(&p, which, &g, &t);
        }
        if self.making.is_some() {
            p.text(rect.center_bottom() - vec2(0.0, 18.0), egui::Align2::CENTER_CENTER, tl!("Sewing…"), egui::FontId::proportional(13.0), t.text);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        }
        ui.painter().rect_stroke(rect, t.radius_sm, Stroke::new(1.0, t.field_border), StrokeKind::Inside);
    }

    fn picture(&mut self, ui: &Ui, which: usize, rect: Rect, g: &Garment) {
        // Quick while something moves, sharp when it rests.
        let busy = ui.input(|i| i.pointer.any_down() || i.smooth_scroll_delta().y != 0.0);
        let ppp = ui.ctx().pixels_per_point();
        let k = if busy { ppp.min(1.0) } else { ppp.min(2.0) };
        let (w, h) = ((rect.width() * k) as usize, (rect.height() * k) as usize);
        if w < 8 || h < 8 {
            return;
        }
        let view = match self.view(which) {
            View::Flat { scale, from } => View::Flat { scale: scale * k, from: [from[0] * k, from[1] * k] },
            v => v,
        };
        let now = (self.m.look.clone(), view, w, h, if busy { 1 } else { 2 }, self.m.pictures.len());
        let shot = if which == 0 { &mut self.around } else { &mut self.flat };
        if shot.of.as_ref() != Some(&now) {
            let mut px = render::draw(g, &self.m.look, &self.m.art(), &view, w, h, now.4);
            if let Some(l) = &self.screen {
                for p in px.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] > 0) {
                    let c = l.sample([p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0));
                    [p[0], p[1], p[2]] = c.map(|v| (v * 255.0 + 0.5) as u8);
                }
            }
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &px);
            match &mut shot.tex {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => shot.tex = Some(ui.ctx().load_texture(format!("clothing-view-{which}"), img, egui::TextureOptions::LINEAR)),
            }
            shot.of = Some(now);
        }
        if let Some(t) = &shot.tex {
            ui.painter().image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
    }

    fn aspect(&self, a: &Art) -> f32 {
        self.m.art().get(a.picture).map_or(1.0, |p| p.aspect())
    }

    /// How the cloth lies on the screen around the picked artwork's middle.
    fn lie(&self, which: usize) -> Option<Lie> {
        let a = self.m.look.art.get(self.picked?)?;
        let g = &self.garment.as_ref()?.1;
        let r = self.views[which];
        let reach = a.width / 2.0 * 1f32.hypot(self.aspect(a));
        let [at, right, up] = render::lie(g, &self.view(which), r.width() as usize, r.height() as usize, g.find(&a.panel)?, a.at, reach)?;
        Some(Lie { at: r.min + egui::Vec2::from(at), right: right.into(), up: up.into() })
    }

    /// Corners of the picked artwork, then the handle to turn it.
    fn frame(&self, which: usize) -> Option<[Pos2; 5]> {
        let (a, lie) = (self.m.look.art.get(self.picked?)?, self.lie(which)?);
        let (w, h) = (a.width / 2.0, a.width / 2.0 * self.aspect(a));
        let c = [[-w, h], [w, h], [w, -h], [-w, -h], [0.0, h + 22.0 / lie.up.length().max(0.01)]];
        Some(c.map(|p| a.turned(p)).map(|p| lie.at + lie.right * (p[0] - a.at[0]) + lie.up * (p[1] - a.at[1])))
    }

    /// Names, the picked artwork's frame, cuts by hand.
    fn marks(&self, p: &egui::Painter, which: usize, g: &Garment, t: &Tokens) {
        if which == 1 {
            let View::Flat { scale, .. } = self.view(1) else { return };
            for (i, panel) in g.panels.iter().enumerate() {
                let wide = (panel.hi[0] - panel.lo[0]) * scale;
                let at = self.screen(1, i, [(panel.lo[0] + panel.hi[0]) / 2.0, panel.lo[1]]);
                let text = p.layout_no_wrap(panel.name.clone(), egui::FontId::proportional(11.0), t.text_dim);
                if let Some(at) = at.filter(|_| wide > text.size().x) {
                    p.galley(at + vec2(-text.size().x / 2.0, 3.0), text, t.text_dim);
                }
            }
        }
        if let (Some([a, b, c, d, turn]), Tool::Move) = (self.frame(which), self.tool) {
            let line = Stroke::new(1.5, t.accent);
            p.add(egui::Shape::closed_line(vec![a, b, c, d], line));
            p.line_segment([a + (b - a) / 2.0, turn], line);
            p.circle(turn, 5.0, t.accent, Stroke::new(1.0, Color32::WHITE));
            for q in [a, b, c, d] {
                p.rect(Rect::from_center_size(q, vec2(8.0, 8.0)), 1.0, t.accent, Stroke::new(1.0, Color32::WHITE), StrokeKind::Middle);
            }
        }
        if let (0, Source::Model { cutting, .. }) = (which, &self.m.garment) {
            // Places of the corners a cut can go through.
            let mut at: HashMap<u32, Pos2> = HashMap::new();
            let first = if let Tool::Cut(Some(k)) = self.tool { Some(k) } else { None };
            for k in cutting.cuts.iter().flatten().copied().chain(first) {
                at.entry(k).or_insert_with(|| {
                    let v = g.verts.iter().find(|v| v.knot == k);
                    v.and_then(|v| self.screen(0, v.panel as usize, v.uv)).unwrap_or(Pos2::ZERO)
                });
            }
            for [a, b] in &cutting.cuts {
                if let (Some(a), Some(b)) = (at.get(a), at.get(b)) {
                    p.line_segment([*a, *b], Stroke::new(1.5, t.accent));
                }
            }
            if let Some(q) = first.and_then(|k| at.get(&k)) {
                p.circle(*q, 5.0, t.accent, Stroke::new(1.0, Color32::WHITE));
            }
        }
    }

    fn drag(&mut self, ui: &Ui, which: usize, resp: &egui::Response) {
        let Some(g) = self.garment.as_ref().map(|g| g.1.clone()) else { return };
        let r = self.views[which];
        // Zoom at the pointer.
        if let Some(p) = resp.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let k = pinch * (scroll * 0.004).exp();
            if (k - 1.0).abs() > 1e-4 {
                let q = [p.x - r.left(), p.y - r.top()];
                if let View::Flat { scale, from } = self.view(which) {
                    let to = (scale * k).clamp(0.2, 400.0);
                    let k = to / scale;
                    self.flat_view = Some((to, [q[0] + (from[0] - q[0]) * k, q[1] + (from[1] - q[1]) * k]));
                } else {
                    let c = &mut self.m.camera;
                    let to = (c.zoom * k).clamp(0.3, 30.0);
                    let k = to / c.zoom;
                    c.zoom = to;
                    // The spot under the pointer stays there.
                    let mid = [(q[0] - r.width() / 2.0) / r.height(), (q[1] - r.height() / 2.0) / r.height()];
                    c.pan = [mid[0] + (c.pan[0] - mid[0]) * k, mid[1] + (c.pan[1] - mid[1]) * k];
                }
            }
        }
        let at = resp.interact_pointer_pos();
        let aspects: Vec<f32> = self.m.art().iter().map(|p| p.aspect()).collect();
        let art_under = |s: &Studio, p: Pos2| s.under(p).and_then(|(panel, uv)| art_at(&g, &s.m.look, &aspects, panel, uv));
        let press = ui.input(|i| i.pointer.press_origin()).or(at);
        if resp.drag_started()
            && let Some(p) = press
        {
            let pan = ui.input(|i| i.modifiers.shift || i.pointer.secondary_down() || i.pointer.middle_down());
            self.grab = Some(match (pan, which) {
                (true, 0) => Grab::Pan,
                (true, _) => Grab::Flat,
                _ => self.grabbed(which, p, &g, art_under(self, p)),
            });
        } else if resp.clicked()
            && let Some(p) = at
        {
            match self.tool {
                Tool::Move => self.picked = art_under(self, p),
                Tool::Cut(from) => self.cut(p, from, &g),
                Tool::Join(first) => self.join(p, first, &g),
            }
        }
        if resp.double_clicked() && self.tool == Tool::Move && at.is_some_and(|p| self.under(p).is_none()) {
            // Everything in view again.
            if which == 1 {
                self.flat_view = None;
            } else {
                (self.m.camera.zoom, self.m.camera.pan) = (1.0, [0.0; 2]);
            }
        }
        // The last frame counts too: a quick pull starts and ends in it.
        if (resp.dragged() || resp.drag_stopped())
            && let (Some(grab), Some(p)) = (self.grab, at)
        {
            self.pull(grab, p, resp.drag_delta(), &g);
        }
        if resp.drag_stopped() {
            self.grab = None;
        }
        if let Some(p) = resp.hover_pos() {
            let icon = match self.tool {
                Tool::Move if self.near_handle(which, p).is_some() => egui::CursorIcon::ResizeNwSe,
                Tool::Move if art_under(self, p).is_some() => egui::CursorIcon::Move,
                Tool::Move => egui::CursorIcon::Grab,
                _ => egui::CursorIcon::Crosshair,
            };
            ui.ctx().set_cursor_icon(icon);
        }
    }

    fn near_handle(&self, which: usize, p: Pos2) -> Option<Grab> {
        let i = self.frame(which).filter(|_| self.tool == Tool::Move)?.iter().position(|q| q.distance(p) < 10.0)?;
        let lie = self.lie(which)?;
        Some(if i == 4 { Grab::Turn(lie) } else { Grab::Size(lie) })
    }

    fn grabbed(&mut self, which: usize, p: Pos2, g: &Garment, art: Option<usize>) -> Grab {
        if let Some(h) = self.near_handle(which, p) {
            return h;
        }
        if let (Some(i), Tool::Move) = (art, self.tool) {
            self.picked = Some(i);
            let a = &self.m.look.art[i];
            // Held where it was touched, when that is on its own panel.
            let off = self.under(p).filter(|u| g.find(&a.panel) == Some(u.0)).map_or([0.0; 2], |u| [a.at[0] - u.1[0], a.at[1] - u.1[1]]);
            return Grab::Art(off);
        }
        if which == 1 { Grab::Flat } else { Grab::Orbit }
    }

    fn pull(&mut self, grab: Grab, p: Pos2, by: egui::Vec2, g: &Garment) {
        // On the flat panel even beyond its edge.
        let free = |s: &Studio, panel: usize| {
            let zero = s.screen(1, panel, [0.0, 0.0])?;
            let View::Flat { scale, .. } = s.view(1) else { return None };
            Some([(p.x - zero.x) / scale, (zero.y - p.y) / scale])
        };
        let picked = self.picked.filter(|i| *i < self.m.look.art.len());
        match grab {
            Grab::Orbit | Grab::Pan => {
                let c = &mut self.m.camera;
                if grab == Grab::Pan {
                    c.pan = [c.pan[0] + by.x / self.views[0].height(), c.pan[1] + by.y / self.views[0].height()];
                } else {
                    c.yaw = (c.yaw - by.x * 0.45 + 180.0).rem_euclid(360.0) - 180.0;
                    c.pitch = (c.pitch + by.y * 0.35).clamp(-85.0, 85.0);
                }
            }
            Grab::Flat => {
                if let View::Flat { scale, from } = self.view(1) {
                    self.flat_view = Some((scale, [from[0] + by.x, from[1] + by.y]));
                }
            }
            Grab::Art(off) => {
                let Some(i) = picked else { return };
                let home = g.find(&self.m.look.art[i].panel);
                let to = self.under(p).or_else(|| if self.views[1].contains(p) { home.and_then(|h| Some((h, free(self, h)?))) } else { None });
                if let Some((panel, uv)) = to {
                    let a = &mut self.m.look.art[i];
                    a.panel.clone_from(&g.panels[panel].name);
                    a.at = [uv[0] + off[0], uv[1] + off[1]];
                }
            }
            Grab::Size(lie) | Grab::Turn(lie) => {
                let Some(i) = picked else { return };
                let aspect = self.aspect(&self.m.look.art[i]);
                let a = &mut self.m.look.art[i];
                let d = lie.off(p);
                if matches!(grab, Grab::Size(_)) {
                    a.width = (math::len2(d) * 2.0 / 1f32.hypot(aspect)).clamp(0.5, 300.0);
                } else {
                    let deg = (-d[0]).atan2(d[1]).to_degrees();
                    // Straight and slanted halves catch.
                    let near = (deg / 45.0).round() * 45.0;
                    a.turn = if (deg - near).abs() < 3.0 { near } else { deg };
                }
            }
        }
    }

    /// The model's corner nearest to the pointer.
    fn corner(&self, p: Pos2, g: &Garment) -> Option<u32> {
        let (panel, uv) = self.under(p)?;
        g.verts.iter().filter(|v| v.panel as usize == panel).min_by(|a, b| math::dist2(a.uv, uv).total_cmp(&math::dist2(b.uv, uv))).map(|v| v.knot)
    }

    fn cut(&mut self, p: Pos2, from: Option<u32>, g: &Garment) {
        let Some(k) = self.corner(p, g) else { return };
        if let (Some(from), Some(bytes)) = (from, self.m.model.clone())
            && let Source::Model { name, cutting } = &mut self.m.garment
            && let Ok(m) = cmds::parsed(name, &bytes)
        {
            for e in m.way(from, k) {
                cutting.joins.retain(|j| *j != e);
                if !cutting.cuts.contains(&e) {
                    cutting.cuts.push(e);
                }
            }
        }
        self.tool = Tool::Cut(Some(k));
    }

    fn join(&mut self, p: Pos2, first: Option<usize>, g: &Garment) {
        let Some((panel, _)) = self.under(p) else { return };
        let Some(first) = first.filter(|f| *f != panel) else {
            self.tool = Tool::Join(Some(panel));
            return;
        };
        let spot = self.corner(p, g).and_then(|k| g.verts.iter().find(|v| v.knot == k)).map_or([0.0; 3], |v| v.p);
        let (join, apart) = model::rows(g, model::between(g, first, panel), spot);
        if let Source::Model { cutting, .. } = &mut self.m.garment {
            for list in [&mut cutting.cuts, &mut cutting.joins] {
                list.retain(|e| !join.contains(e) && !apart.contains(e));
            }
            cutting.joins.extend(join);
            cutting.cuts.extend(apart);
        }
        self.tool = Tool::Join(None);
    }

    // ---- Settings ----

    fn garments(&mut self, ui: &mut Ui) {
        let mut all: Vec<(String, Source)> =
            Kind::ALL.iter().map(|k| (tl!(k.label()).to_string(), Source::Cut { kind: *k, fit: Default::default() })).collect();
        all.extend(self.files.iter().map(|(n, p)| (n.clone(), Source::File { path: p.clone() })));
        let now = tile_key(&self.m.garment);
        let mut to = None;
        wrap(ui, all.len(), |ui, i| {
            let key = tile_key(&all[i].1);
            if tile(ui, &all[i].0, "", key == now, self.thumbs.get(&key), None, Sense::click()).clicked() && key != now {
                to = Some(all[i].1.clone());
            }
        });
        if let Some(mut to) = to {
            if let (Source::Cut { fit, .. }, Source::Cut { fit: was, .. }) = (&mut to, &self.m.garment) {
                *fit = *was;
            }
            self.m.garment = to;
            self.trouble = None;
        }
    }

    fn fit(&mut self, ui: &mut Ui) {
        // Sewn again when the slider is let go. Only a value being pulled is kept aside: a click
        // elsewhere (a cut, Undo) must not get the old one back.
        let held = ui.input(|i| i.pointer.any_down());
        let id = egui::Id::new("clothing-fit");
        match &mut self.m.garment {
            Source::Cut { fit, kind } => {
                let mut f = ui.data(|d| d.get_temp(id)).unwrap_or(*fit);
                let handles = *kind == Kind::Tote;
                let rows = [("Length", &mut f.length), ("Width", &mut f.width), (if handles { "Handles" } else { "Sleeves" }, &mut f.sleeve)];
                for (name, v) in rows.into_iter().filter(|r| *kind != Kind::Tank || r.0 != "Sleeves") {
                    if let Some(n) = number(ui, name, f64::from(*v) * 100.0, (70.0, 140.0), "%", "How it is cut, against the usual size") {
                        *v = (n / 100.0) as f32;
                    }
                }
                if held && f != *fit {
                    ui.data_mut(|d| d.insert_temp(id, f));
                } else {
                    ui.data_mut(|d| d.remove::<photocraft_mockup::Fit>(id));
                    *fit = f.sane();
                }
            }
            Source::Model { cutting, .. } => {
                let mut c: model::Cutting = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| cutting.clone());
                if let Some(v) = number(ui, "Height", f64::from(c.height), (5.0, 200.0), "cm", "How tall the model is") {
                    c.height = v as f32;
                }
                if let Some(v) = number(ui, "Cut at Folds", f64::from(c.fold), (5.0, 120.0), "°", "Folds sharper than this become seams") {
                    (c.fold, c.map) = (v as f32, false);
                }
                ui.horizontal(|ui| {
                    if button(ui, "Turn It", "Turn the model a quarter around") {
                        c.turn = (c.turn + 90.0).rem_euclid(360.0);
                    }
                    if button(ui, "Stand It Up", "For a model that lies on its back") {
                        c.z_up = !c.z_up;
                    }
                });
                if check(ui, c.map, "Use Its Own Flat Map", "Panels as the model's maker laid them out, when it has them") {
                    c.map = !c.map;
                }
                let (cutting_now, joining) = (matches!(self.tool, Tool::Cut(_)), matches!(self.tool, Tool::Join(_)));
                ui.horizontal(|ui| {
                    if button(ui, if cutting_now { "Done Cutting" } else { "Cut by Hand" }, "Click points along the model: it is cut from one to the next") {
                        self.tool = if cutting_now { Tool::Move } else { Tool::Cut(None) };
                    }
                    if button(ui, if joining { "Done Joining" } else { "Join Panels" }, "Click two panels that lie side by side") {
                        self.tool = if joining { Tool::Move } else { Tool::Join(None) };
                    }
                });
                if !(c.cuts.is_empty() && c.joins.is_empty()) && button(ui, "Undo All Cuts", "Back to the seams PhotoCraft found") {
                    c.cuts.clear();
                    c.joins.clear();
                }
                if held && c != *cutting {
                    ui.data_mut(|d| d.insert_temp(id, c));
                } else {
                    ui.data_mut(|d| d.remove::<model::Cutting>(id));
                    *cutting = c;
                }
            }
            Source::File { .. } => {}
        }
        let tip = match self.tool {
            Tool::Move => "",
            Tool::Cut(None) => "Click where the cut starts.",
            Tool::Cut(Some(_)) => "Click where it goes next.",
            Tool::Join(None) => "Click a panel.",
            Tool::Join(Some(_)) => "Click the panel to join to it.",
        };
        if !tip.is_empty() {
            note(ui, tip);
        }
    }

    fn fabric(&mut self, ui: &mut Ui) {
        let t = Tokens::get(ui.ctx());
        let f = &mut self.m.look.fabric;
        let side = (INNER - GAP * 6.0) / 7.0;
        for line in SHADES.chunks(7) {
            ui.horizontal(|ui| {
                for c in line {
                    let (r, resp) = ui.allocate_exact_size(vec2(side, 28.0), Sense::click());
                    let on = f.shade == *c;
                    let edge = if on { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, if resp.hovered() { t.text } else { t.field_border }) };
                    ui.painter().rect(r, t.radius_sm, Color32::from_rgb(c[0], c[1], c[2]), edge, StrokeKind::Inside);
                    if resp.clicked() {
                        f.shade = *c;
                    }
                }
            });
        }
        row(ui, "Shade", "The cloth's shade", |ui| shade(ui, &mut f.shade, "Cloth Shade"));
        if self.garment.as_ref().is_some_and(|g| g.1.panels.iter().any(|p| p.rib)) {
            let mut own = f.rib.is_some();
            if check(ui, own, "Ribbing in Another Shade", "Neck, cuffs and hem") {
                own = !own;
                f.rib = own.then(|| f.shade.map(|v| if v > 127 { v / 2 } else { v / 2 + 110 }));
            }
            if let Some(c) = &mut f.rib {
                row(ui, "Ribbing", "Neck, cuffs and hem", |ui| shade(ui, c, "Ribbing Shade"));
            }
        }
        if let Some(v) = number(ui, "Heather", f64::from(f.heather) * 100.0, (0.0, 100.0), "%", "Light and dark fibers mixed in") {
            f.heather = (v / 100.0).clamp(0.0, 1.0) as f32;
        }
        // The panel of the picked artwork, or the front, can have its own shade.
        let Some((_, g)) = &self.garment else { return };
        let name =
            self.picked.and_then(|i| self.m.look.art.get(i)).map(|a| a.panel.clone()).or_else(|| g.panels.first().map(|p| p.name.clone())).unwrap_or_default();
        let id = egui::Id::new("clothing-panel");
        let mut panel: String = ui.data(|d| d.get_temp(id)).filter(|n: &String| g.find(n).is_some()).unwrap_or(name);
        let names: Vec<(String, &str)> = g.panels.iter().map(|p| (p.name.clone(), p.name.as_str())).collect();
        row(ui, "One Panel", "Give a single panel its own shade", |ui| {
            let mut c = f.panels.get(&panel).copied().unwrap_or(f.shade);
            let was = c;
            shade(ui, &mut c, "Panel Shade");
            if c != was {
                f.panels.insert(panel.clone(), c);
            }
            let w = ui.available_width();
            widgets::dropdown(ui, "clothing-one-panel", &mut panel, &names, w);
        });
        ui.data_mut(|d| d.insert_temp(id, panel));
        if !f.panels.is_empty() && button(ui, "All One Shade", "Every panel in the cloth's shade again") {
            f.panels.clear();
        }
    }

    fn artwork(&mut self, ui: &mut Ui) {
        let n = self.m.look.art.len();
        if n > 0 {
            let textures: Vec<Option<TextureHandle>> = self.m.look.art.clone().iter().map(|a| self.art_thumb(ui.ctx(), a)).collect();
            let mut to = None;
            wrap(ui, n, |ui, i| {
                let a = &self.m.look.art[i];
                if tile(ui, &a.name, &a.name, self.picked == Some(i), textures[i].as_ref(), Some(ART), Sense::click()).clicked() {
                    to = Some(i);
                }
            });
            if to.is_some() {
                self.picked = if to == self.picked { None } else { to };
            }
        }
        let Some(i) = self.picked.filter(|i| *i < n) else {
            note(ui, if n == 0 { "Add a picture, drop one on the garment, or drag a layer onto it." } else { "Click a picture to change it." });
            return;
        };
        widgets::hairline(ui);
        let mut print = self.m.look.art[i].print;
        let kinds = Print::ALL;
        wrap(ui, kinds.len(), |ui, k| {
            if tile(ui, tl!(kinds[k].label()), kinds[k].label(), print == kinds[k], self.thumbs.get(&format!("{:?}", kinds[k])), None, Sense::click()).clicked()
            {
                print = kinds[k];
            }
        });
        let g = self.garment.as_ref().map(|g| g.1.clone());
        let a = &mut self.m.look.art[i];
        a.print = print;
        if let Some(v) = number(ui, "Width", f64::from(a.width), (1.0, 80.0), "cm", "How wide it is on the cloth") {
            a.width = (v as f32).clamp(0.2, 500.0);
        }
        let turn = (a.turn + 180.0).rem_euclid(360.0) - 180.0;
        if let Some(v) = number(ui, "Turn", -f64::from(turn), (-180.0, 180.0), "°", "Clockwise") {
            a.turn = -v as f32;
        }
        ui.horizontal(|ui| {
            ui.set_width(INNER);
            if check(ui, a.over, "Over Seams", "It goes on over the next panel instead of stopping at the seam") {
                a.over = !a.over;
            }
            ui.add_space(GAP);
            if check(ui, a.flip, "Mirror", "Left and right swapped") {
                a.flip = !a.flip;
            }
        });
        ui.horizontal(|ui| {
            ui.set_width(INNER);
            if check(ui, a.clear, "See-Through White", "White parts are left out") {
                a.clear = !a.clear;
            }
            ui.add_space(GAP);
            if check(ui, a.ink.is_some(), "One Ink", "All of it in one shade") {
                a.ink = if a.ink.is_some() { None } else { Some([240, 240, 236]) };
            }
            if let Some(c) = &mut a.ink {
                shade(ui, c, "Ink Shade");
            }
        });
        ui.horizontal(|ui| {
            if button(ui, "Center", "In the middle of its panel, side to side")
                && let Some(p) = g.as_ref().and_then(|g| g.panels.get(g.find(&self.m.look.art[i].panel)?))
            {
                self.m.look.art[i].at[0] = (p.lo[0] + p.hi[0]) / 2.0;
            }
            if button(ui, "Make a Copy", "The same picture once more") {
                let mut b = self.m.look.art[i].clone();
                b.at = [b.at[0] + 3.0, b.at[1] - 3.0];
                self.m.look.art.insert(i + 1, b);
                self.picked = Some(i + 1);
            }
        });
        ui.horizontal(|ui| {
            // Only with something to move past; nothing is shown that does nothing.
            if i + 1 < n && button(ui, "Bring Up", "Over the next picture") {
                self.m.look.art.swap(i, i + 1);
                self.picked = Some(i + 1);
            }
            if button(ui, "Remove", "Take this picture off (Delete)") {
                self.m.look.art.remove(i);
                self.picked = None;
            }
        });
    }

    fn art_thumb(&mut self, ctx: &egui::Context, a: &Art) -> Option<TextureHandle> {
        let bytes = self.m.pictures.get(a.picture)?;
        let key = format!("art-{:p}", Arc::as_ptr(bytes));
        if let Some(t) = self.thumbs.get(&key) {
            return Some(t.clone());
        }
        let p = self.m.art().get(a.picture)?.clone();
        let k = THUMB as f32 / 1f32.max(p.aspect());
        let (w, h) = ((k as usize).max(1), ((k * p.aspect()) as usize).max(1));
        let t = ctx.load_texture(&key, egui::ColorImage::from_rgba_unmultiplied([w, h], &p.scaled(w, h)), egui::TextureOptions::LINEAR);
        self.thumbs.insert(key, t.clone());
        Some(t)
    }

    fn camera(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (name, yaw) in [("Front", 0.0), ("Back", 180.0), ("Left", 90.0), ("Right", -90.0), ("Angled", 32.0)] {
                let on = (self.m.camera.yaw - yaw).abs() < 0.5;
                if widgets::pill_tab(ui, tl!(name), on).clicked() {
                    self.m.camera = Camera { yaw, ..Default::default() };
                }
            }
        });
        if let Some(v) = number(ui, "Zoom", f64::from(self.m.camera.zoom) * 100.0, (30.0, 600.0), "%", "How near the garment is") {
            self.m.camera.zoom = (v / 100.0).clamp(0.3, 30.0) as f32;
        }
        let [w, h] = self.m.size;
        if let Some(v) =
            number(ui, "Sharpness", f64::from(w.max(h)), (600.0, 6000.0), "px", "Pixels along the picture's longer side; its size on the canvas stays")
        {
            let k = v.clamp(100.0, 6000.0) / f64::from(w.max(h));
            self.m.size = [w, h].map(|s| ((f64::from(s) * k).round() as u32).max(16));
        }
    }
}

fn note(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    ui.label(RichText::new(tl!(text)).size(12.0).color(t.text_dim));
}

/// A garment's tile: the cut or the file, not how it is changed.
fn tile_key(s: &Source) -> String {
    match s {
        Source::Cut { kind, .. } => format!("{kind:?}"),
        Source::File { path } => path.clone(),
        Source::Model { name, .. } => format!("model {name}"),
    }
}

/// Artwork keeps its place when the garment changes: as far across its panel, as far below the top.
fn rehome(art: &mut [Art], old: &Garment, new: &Garment) {
    for a in art {
        let Some(from) = old.find(&a.panel).map(|i| &old.panels[i]) else { continue };
        let Some(to) = new.find(&a.panel).or_else(|| new.find("Front")).or(Some(0)).and_then(|i| new.panels.get(i)) else { continue };
        let x = (a.at[0] - from.lo[0]) / (from.hi[0] - from.lo[0]).max(1e-3);
        a.at = [to.lo[0] + x * (to.hi[0] - to.lo[0]), to.hi[1] - (from.hi[1] - a.at[1])];
        a.panel.clone_from(&to.name);
    }
}

fn fail(app: &mut PhotocraftApp, e: String) {
    app.ui.status = e;
    app.ui.status_error = true;
}

/// A picture, a model or a garment, from a file.
fn take(app: &mut PhotocraftApp, ctx: &egui::Context, path: &str, bytes: Vec<u8>, at: Option<Pos2>) {
    let Some(s) = app.clothing.as_mut() else { return };
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    let ext = ext.to_lowercase();
    let r = if MODELS.contains(&ext.as_str()) {
        cmds::parsed(file, &bytes).map_err(|e| e.to_string()).map(|_| {
            s.m.garment = Source::Model { name: file.into(), cutting: Default::default() };
            s.m.model = Some(Arc::new(bytes));
            // Points and panels clicked on the last one mean nothing here.
            s.tool = Tool::Move;
            s.trouble = None;
        })
    } else if ext == "sgar" {
        s.m.garment = Source::File { path: path.into() };
        s.trouble = None;
        Ok(())
    } else if ext == "svg" {
        let uri = format!("bytes://clothing-{}.svg", blake(&bytes));
        ctx.include_bytes(uri.clone(), bytes);
        s.svgs.push((stem.into(), uri, at));
        Ok(())
    } else {
        cmds::file_picture(file, bytes).map_err(|e| e.to_string()).and_then(|b| s.put(stem, b, at))
    };
    if let Err(e) = r {
        fail(app, e);
    }
}

/// A short name for some bytes.
fn blake(b: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    format!("{:x}", h.finish())
}

/// SVG files are drawn large once, then they are pictures like any other.
fn svgs(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(s) = app.clothing.as_mut() else { return };
    let mut trouble = None;
    for (name, uri, at) in std::mem::take(&mut s.svgs) {
        match ctx.try_load_image(&uri, egui::SizeHint::Width(2048)) {
            Ok(egui::load::ImagePoll::Ready { image }) => {
                let px: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
                let img = photocraft_codecs::Image::from_u8(image.size[0] as u32, image.size[1] as u32, photocraft_codecs::ChannelLayout::Rgba, px);
                let r = img
                    .and_then(|i| photocraft_codecs::encode(&i, photocraft_codecs::Format::Png, &Default::default()))
                    .map_err(|e| e.to_string())
                    .and_then(|b| s.put(&name, b, at));
                trouble = trouble.or(r.err());
            }
            Ok(egui::load::ImagePoll::Pending { .. }) => {
                s.svgs.push((name, uri, at));
                ctx.request_repaint();
            }
            Err(e) => trouble = Some(format!("{name}: {e}")),
        }
    }
    if let Some(e) = trouble {
        fail(app, e);
    }
}

/// Files dropped from the Finder while the window is open.
pub fn dropped(app: &mut PhotocraftApp, ctx: &egui::Context, files: Vec<egui::DroppedFileHandle>) {
    let at = app.services.cursor_pos.as_mut().and_then(|f| f(ctx)).or_else(|| ctx.pointer_latest_pos());
    for f in files {
        let path = f.path().to_string_lossy().into_owned();
        match crate::read_dropped(&*f) {
            Ok(b) => take(app, ctx, &path, b, at),
            Err(e) => fail(app, e),
        }
    }
}

fn pick(app: &mut PhotocraftApp, ctx: &egui::Context, exts: &[&str]) {
    match app.services.pick_kind.as_mut().and_then(|p| p(exts)) {
        Some((name, Ok(b))) => take(app, ctx, &name, b, None),
        Some((name, Err(e))) => fail(app, format!("{name}: {e}")),
        None => {}
    }
}

fn pick_folder(app: &mut PhotocraftApp) {
    let start = app.clothing.as_ref().and_then(|s| s.folder.clone()).unwrap_or_default();
    let Some(dir) = app.services.pick_folder.as_mut().and_then(|p| p(&start)) else { return };
    let files = cmds::in_folder(std::path::Path::new(&dir));
    if files.is_empty() {
        return fail(app, "that folder has no .sgar garments".into());
    }
    app.session.prefs.edit(|p| p.dialogs.insert(cmds::NEW.into(), json!({"folder": dir})));
    if let Some(s) = app.clothing.as_mut() {
        (s.files, s.folder, s.pending) = (files, Some(dir), None);
    }
}

/// Layers of the document to put on the cloth, as their pictures.
fn layers(app: &mut PhotocraftApp, ui: &mut Ui) {
    let Some(st) = app.session.active() else { return };
    let rev = st.revision;
    let list: Vec<(LayerId, String)> = st
        .doc
        .walk()
        .into_iter()
        .map(|w| w.2)
        .filter(|l| !matches!(l.content, LayerContent::Adjustment(_)) && app.clothing.as_ref().is_some_and(|s| s.layer != l.id))
        .map(|l| (l.id, l.name.clone()))
        .take(60)
        .collect();
    let key = |id: LayerId| format!("layer-{}-{rev}", id.0);
    // One more picture a frame.
    if let Some((id, _)) = list.iter().find(|l| app.clothing.as_ref().is_some_and(|s| !s.thumbs.contains_key(&key(l.0)))) {
        let png = cmds::layer_picture(&app.session, &[*id]).ok();
        if let Some(s) = app.clothing.as_mut() {
            let m = Mockup { pictures: png.map(|p| Arc::new(p.1)).into_iter().collect(), ..Default::default() };
            let img = m.art().first().map(|p| {
                let k = THUMB as f32 / 1f32.max(p.aspect());
                let (w, h) = ((k as usize).max(1), ((k * p.aspect()) as usize).max(1));
                egui::ColorImage::from_rgba_unmultiplied([w, h], &p.scaled(w, h))
            });
            let img = img.unwrap_or_else(|| egui::ColorImage::filled([1, 1], Color32::TRANSPARENT));
            let t = ui.ctx().load_texture(key(*id), img, egui::TextureOptions::LINEAR);
            s.thumbs.insert(key(*id), t);
        }
        ui.ctx().request_repaint();
    }
    let Some(s) = app.clothing.as_mut() else { return };
    let mut put = None;
    wrap(ui, list.len(), |ui, i| {
        let r = tile(ui, &list[i].1, "Click to put it on, or drag it to a spot", false, s.thumbs.get(&key(list[i].0)), Some(ART), Sense::click_and_drag());
        if r.clicked() {
            put = Some((list[i].0, None));
        }
        if r.drag_started() {
            s.layer_drag = Some(list[i].0);
        }
        if r.drag_stopped() && s.layer_drag.take().is_some() {
            put = r.interact_pointer_pos().filter(|p| s.views.iter().any(|v| v.contains(*p))).map(|p| (list[i].0, Some(p)));
        }
    });
    if let Some((id, p)) = s.layer_drag.zip(ui.ctx().pointer_latest_pos())
        && let Some(t) = s.thumbs.get(&key(id))
    {
        let over = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("clothing-drag")));
        let size = t.size_vec2() * 0.6;
        over.image(t.id(), Rect::from_center_size(p, size), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha(210));
    }
    if let Some((id, at)) = put {
        match cmds::layer_picture(&app.session, &[id]) {
            Ok((name, png)) => {
                if let Some(Err(e)) = app.clothing.as_mut().map(|s| s.put(&name, png, at)) {
                    fail(app, e);
                }
            }
            Err(e) => fail(app, e.to_string()),
        }
    }
}

/// Done draws it into the layer; Cancel leaves the layer as it was, or takes a new one away.
pub(crate) fn close(app: &mut PhotocraftApp, keep: bool) {
    let Some(s) = app.clothing.take() else { return };
    let on = app.session.active().is_some_and(|d| d.doc.layer(s.layer).is_some());
    if keep && on && s.m != s.first {
        if let Err(e) = cmds::store(&mut app.session, s.layer, "Clothing Mock-Up", s.m) {
            fail(app, e.to_string());
        }
    } else if !keep && s.fresh && on {
        let _ = app.run("edit.undo", json!({}));
    }
}

pub fn window(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(s) = app.clothing.as_mut() else { return };
    // The document or its layer went away.
    if !app.session.active().is_some_and(|d| d.doc.layer(s.layer).is_some()) {
        app.clothing = None;
        return;
    }
    s.fetch(ctx);
    s.draw_thumbs(ctx);
    s.keys(ctx);
    svgs(app, ctx);
    let t = Tokens::get(ctx);
    let whole = app.last_canvas_rect.shrink(8.0);
    let margin = 14.0;
    let frame = egui::Frame::NONE
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .corner_radius(egui::CornerRadius::same(t.radius_lg as u8))
        .shadow(egui::Shadow { offset: [0, 10], blur: 30, spread: 0, color: t.shadow })
        .inner_margin(egui::Margin::same(margin as i8));
    let mut end = None;
    egui::Window::new(tl!("Clothing Mock-Up"))
        .id(egui::Id::new("clothing"))
        .title_bar(false)
        .resizable(false)
        .movable(false)
        .frame(frame)
        .fixed_pos(whole.min)
        .show(ctx, |ui| {
            let size = whole.size() - egui::Vec2::splat(margin * 2.0);
            ui.set_min_size(size);
            ui.set_max_size(size);
            ui.spacing_mut().item_spacing = vec2(GAP, ROWS);
            ui.horizontal(|ui| {
                ui.set_height(28.0);
                ui.label(RichText::new(tl!("Clothing Mock-Up")).font(theme::semibold(14.0)).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::primary_button(ui, tl!("Done"), 84.0).clicked() {
                        end = Some(true);
                    }
                    if widgets::secondary_button(ui, tl!("Cancel"), 84.0).clicked() {
                        end = Some(false);
                    }
                    if let Some(s) = app.clothing.as_mut() {
                        if !s.future.is_empty() && widgets::secondary_button(ui, tl!("Redo"), 60.0).clicked() {
                            s.step(false);
                        }
                        if !s.past.is_empty() && widgets::secondary_button(ui, tl!("Undo"), 60.0).clicked() {
                            s.step(true);
                        }
                        if let Some((_, e)) = &s.trouble {
                            ui.label(RichText::new(e).size(12.0).color(t.text));
                        }
                    }
                });
            });
            let all = ui.available_rect_before_wrap();
            let all = Rect::from_min_max(all.min, pos2(all.min.x + size.x, whole.bottom() - margin));
            let side = Rect::from_min_max(pos2(all.right() - INNER - 12.0, all.top()), all.max);
            let left = Rect::from_min_max(all.min, pos2(side.left() - 12.0, all.bottom()));
            let cut = left.top() + left.height() * 0.62;
            ui.allocate_rect(all, Sense::hover());
            if let Some(s) = app.clothing.as_mut() {
                s.show(ui, 0, Rect::from_min_max(left.min, pos2(left.right(), cut - 6.0)));
                s.show(ui, 1, Rect::from_min_max(pos2(left.left(), cut + 6.0), left.max));
            }
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(side));
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut ui, |ui| {
                ui.set_width(INNER);
                settings(app, ui);
            });
        });
    if let Some(s) = app.clothing.as_mut() {
        s.settle(ctx.input(|i| i.pointer.any_down()));
    }
    if let Some(keep) = end {
        close(app, keep);
        ctx.request_repaint();
    }
}

fn settings(app: &mut PhotocraftApp, ui: &mut Ui) {
    if header(ui, "clothing.garment", "Garment") {
        if let Some(s) = app.clothing.as_mut() {
            s.garments(ui);
        }
        ui.horizontal(|ui| {
            if button(ui, "My Own Model…", "An OBJ or STL file: it is cut into flat panels") {
                pick(app, &ui.ctx().clone(), MODELS);
            }
            if button(ui, "Garment Folder…", "A folder on this Mac with .sgar garments; they are read where they are") {
                pick_folder(app);
            }
        });
        if let Some(s) = app.clothing.as_mut() {
            s.fit(ui);
        }
    }
    if header(ui, "clothing.art", "Pictures on It") {
        if let Some(s) = app.clothing.as_mut() {
            s.artwork(ui);
        }
        if ui
            .add_sized(vec2(HALF * 2.0 + GAP, 28.0), egui::Button::new(RichText::new(tl!("Add a Picture…")).size(12.0)))
            .on_hover_text(tl!("A picture or SVG file"))
            .clicked()
        {
            pick(app, &ui.ctx().clone(), PICTURES);
        }
    }
    if header(ui, "clothing.layers", "From My Layers") {
        layers(app, ui);
    }
    if header(ui, "clothing.fabric", "Fabric")
        && let Some(s) = app.clothing.as_mut()
    {
        s.fabric(ui);
    }
    if header(ui, "clothing.view", "View")
        && let Some(s) = app.clothing.as_mut()
    {
        s.camera(ui);
    }
}

#[cfg(test)]
#[path = "clothing_ui_tests.rs"]
mod tests;
