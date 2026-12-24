//! Options shown as pictures: a dialog's choices rendered on a small copy of the user's own layer
//! with the dialog's current settings, a few milliseconds a frame, and kept while the settings stand.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, LayerId, Size};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

/// Thumbnails are rendered at twice this size.
pub const THUMB: egui::Vec2 = vec2(84.0, 60.0);

/// The colors of a tile.
pub struct Inks {
    pub on: Color32,
    pub text: Color32,
    pub edge: Color32,
    pub back: Color32,
}

/// The small copy of the layer and the options rendered from it. Lives in egui's memory while the app runs.
#[derive(Default)]
struct Thumbs {
    source: Option<(u64, Arc<Document>, u32)>,
    /// By `command field=value`: the settings it was rendered with, and the picture.
    done: HashMap<String, (u64, egui::TextureHandle)>,
}

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// The middle of the active layer (of the whole picture when it has no pixels of its own) as a
/// one-layer document of at most twice [`THUMB`], and how much smaller it is.
pub fn small_copy(doc: &Document, active: Option<LayerId>) -> (Document, u32) {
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
    (out, k)
}

/// What a dialog needs to render its options.
pub struct Shop {
    thumbs: Arc<Mutex<Thumbs>>,
    source: Option<(Arc<Document>, u32)>,
    command: String,
    /// The dialog's settings, as command parameters.
    params: Map<String, Value>,
    /// Stop starting new renderings at this time (ms), so the panel stays quick.
    until: f64,
}

impl Shop {
    pub fn new(app: &PhotocraftApp, ctx: &egui::Context, command: &str, f: &Map<String, Value>) -> Self {
        let thumbs: Arc<Mutex<Thumbs>> = ctx.data_mut(|d| d.get_temp_mut_or_default::<Arc<Mutex<Thumbs>>>(egui::Id::new("option-thumbs")).clone());
        let source = app.session.active().map(|st| {
            let key = hash(&format!("{:?} {} {:?}", st.doc.id, st.revision, st.active_layer));
            let mut t = thumbs.lock().unwrap_or_else(|e| e.into_inner());
            match &t.source {
                Some((k, d, small)) if *k == key => (d.clone(), *small),
                _ => {
                    let (d, small) = small_copy(&st.doc, st.active_layer);
                    let d = Arc::new(d);
                    t.source = Some((key, d.clone(), small));
                    (d, small)
                }
            }
        });
        let mut params = crate::filter_dialog::params_of(f).as_object().cloned().unwrap_or_default();
        params.remove("target");
        if command == crate::dither_ui::COMMAND {
            // Dots of a size that reads on a thumbnail, whatever the picture's scale.
            params.insert("scale".into(), json!(f.get("scale").and_then(Value::as_f64).unwrap_or(1.0).clamp(1.0, 2.0)));
            params.insert("inputDpi".into(), json!(300));
        }
        Shop { thumbs, source, command: command.into(), params, until: crate::gpu_canvas::now_ms() + 12.0 }
    }

    /// The rendering of `with`, cached as `key`. An outdated one stays up until its turn comes.
    pub fn get(&self, ctx: &egui::Context, key: &str, with: &[(&str, Value)]) -> Option<egui::TextureId> {
        let (source, small) = self.source.as_ref()?;
        let key = &format!("{} {key}", self.command);
        let mut p = self.params.clone();
        p.extend(with.iter().map(|(k, v)| (k.to_string(), v.clone())));
        let p = Value::Object(p);
        let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
        let want = hash(&format!("{:?}{p}", t.source.as_ref().map(|s| s.0)));
        let old = t.done.get(key.as_str()).map(|(h, tex)| (*h, tex.id()));
        if let Some((h, id)) = old
            && h == want
        {
            return Some(id);
        }
        if crate::gpu_canvas::now_ms() > self.until {
            ctx.request_repaint();
            return old.map(|o| o.1);
        }
        // Blurs and the like shrink with the picture, but not so far that nothing shows.
        let k = if self.command == crate::dither_ui::COMMAND { 1 } else { (*small).min(4) };
        let Some(r) = crate::filter_dialog::run_on((**source).clone(), source.layers.first().map(|l| l.id), &self.command, &p, k) else {
            return old.map(|o| o.1);
        };
        let buf = photocraft_compose::flatten(&r);
        let px: Vec<u8> = buf.px.iter().flatten().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        let img = egui::ColorImage::from_rgba_unmultiplied([buf.rect.width() as usize, buf.rect.height() as usize], &px);
        let tex = ctx.load_texture(format!("option {key}"), img, egui::TextureOptions::NEAREST);
        let id = tex.id();
        t.done.insert(key.into(), (want, tex));
        Some(id)
    }

    /// One option: its picture over its name. True when clicked.
    #[allow(clippy::too_many_arguments)]
    pub fn tile(&self, ui: &mut Ui, key: &str, value: &str, label: &str, picked: bool, with: &[(&str, Value)], inks: &Inks) -> bool {
        let (r, resp) = ui.allocate_exact_size(THUMB + vec2(0.0, 18.0), Sense::click());
        if !ui.is_rect_visible(r) {
            return false;
        }
        let pic = Rect::from_min_size(r.min, THUMB);
        ui.painter().rect_filled(pic, 3.0, inks.back);
        if let Some(id) = self.get(ui.ctx(), &format!("{key}={value}"), with) {
            // The whole picture, centred, in its own proportions.
            let size = self.source.as_ref().map_or(THUMB, |(d, _)| vec2(d.size.width as f32, d.size.height as f32));
            let s = (THUMB.x / size.x).min(THUMB.y / size.y);
            ui.painter().image(id, Rect::from_center_size(pic.center(), size * s), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
        let edge = if picked { Stroke::new(2.0, inks.on) } else { Stroke::new(1.0, if resp.hovered() { inks.text } else { inks.edge }) };
        ui.painter().rect_stroke(pic, 3.0, edge, StrokeKind::Inside);
        let mut job = egui::text::LayoutJob::simple_singleline(label.into(), egui::FontId::proportional(10.0), if picked { inks.on } else { inks.text });
        job.wrap = egui::text::TextWrapping::truncate_at_width(THUMB.x);
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, pic.bottom() + 4.0), g, inks.text);
        resp.on_hover_text(label).clicked()
    }
}
