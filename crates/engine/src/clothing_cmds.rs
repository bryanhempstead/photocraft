//! Clothing mock-ups (Layer › Clothing Mock-Up…). A mock-up is a smart object whose contents are an
//! ordinary PNG of the garment that also carries everything needed to change it: the garment, its
//! fabric, the artwork with its pictures, and the camera. So it moves, scales, saves and opens like
//! any placed picture, in Photoshop too, and stays editable here.

use std::sync::{Arc, Mutex};

use photocraft_doc::{Affine, Document, Layer, LayerContent, LayerId, SmartSource};
use photocraft_mockup::model::Cutting;
use photocraft_mockup::{Art, Camera, Fit, Garment, Kind, Look, Picture, View, drape, file, model, render};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, layer_param};
use crate::vector_cmds::bad;
use crate::{EngineError, Result, Session};

pub const NEW: &str = "clothing.new";
pub const SET: &str = "clothing.set";
/// The PNG chunk that holds the settings: private, and safe to copy.
const CHUNK: &[u8; 4] = b"pcMk";
/// Longest side of a mock-up's picture.
const LARGEST: u32 = 6000;
/// Longest side of a picture on the cloth.
const LARGEST_ART: f64 = 4096.0;
const MOST_ART: usize = 64;

fn other(msg: impl Into<String>) -> EngineError {
    EngineError::Other(msg.into())
}

/// Where the garment comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "camelCase")]
pub enum Source {
    /// One of the built-in cuts.
    Cut {
        kind: Kind,
        #[serde(default)]
        fit: Fit,
    },
    /// A garment file on this computer; it is read where it is, never copied.
    File { path: String },
    /// The user's own 3D model, kept with the mock-up.
    Model {
        name: String,
        #[serde(default)]
        cutting: Cutting,
    },
}

/// Everything about one mock-up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mockup {
    pub garment: Source,
    pub look: Look,
    pub camera: Camera,
    /// Pixels.
    pub size: [u32; 2],
    #[serde(skip)]
    pub pictures: Vec<Arc<Vec<u8>>>,
    #[serde(skip)]
    pub model: Option<Arc<Vec<u8>>>,
}

impl Default for Mockup {
    fn default() -> Self {
        Mockup {
            garment: Source::Cut { kind: Kind::Tee, fit: Fit::default() },
            look: Look::default(),
            camera: Camera::default(),
            size: [1600, 1600],
            pictures: Vec::new(),
            model: None,
        }
    }
}

// ---- The file ----

fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 }))
}

/// Every chunk of a PNG: its name, where it starts, its data.
fn chunks(png: &[u8]) -> impl Iterator<Item = (&[u8], usize, &[u8])> {
    let mut at = 8;
    std::iter::from_fn(move || {
        let n = u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?) as usize;
        let (name, data) = (png.get(at + 4..at + 8)?, png.get(at + 8..at.checked_add(8)?.checked_add(n)?)?);
        let start = at;
        at += 12 + n;
        Some((name, start, data))
    })
}

impl Mockup {
    /// The settings and pictures out of a mock-up's PNG.
    pub fn read(png: &[u8]) -> Option<Mockup> {
        let (_, _, mut d) = chunks(png).find(|c| c.0 == CHUNK)?;
        let mut part = || {
            let (n, rest) = d.split_first_chunk::<4>()?;
            let (part, rest) = rest.split_at_checked(u32::from_le_bytes(*n) as usize)?;
            d = rest;
            Some(part)
        };
        let mut m: Mockup = serde_json::from_slice(part()?).ok()?;
        let model = part()?;
        m.model = (!model.is_empty()).then(|| Arc::new(model.to_vec()));
        while let Some(p) = part() {
            m.pictures.push(Arc::new(p.to_vec()));
        }
        Some(m)
    }

    /// Drawn, as a PNG that carries its settings.
    fn write(&mut self) -> Result<Vec<u8>> {
        self.tidy();
        let [w, h] = self.size;
        let rgba = self.draw(&View::Around(self.camera), w as usize, h as usize, if w.max(h) > 2600 { 2 } else { 3 })?;
        let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgba, rgba).map_err(|e| other(e.to_string()))?;
        let mut png = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).map_err(|e| other(e.to_string()))?;
        let mut body = CHUNK.to_vec();
        let mut part = |b: &[u8]| {
            body.extend(u32::try_from(b.len()).unwrap_or(0).to_le_bytes());
            body.extend(b);
        };
        part(&serde_json::to_vec(self).map_err(|e| other(e.to_string()))?);
        part(self.model.as_ref().map_or(&[], |m| m.as_slice()));
        self.pictures.iter().for_each(|p| part(p));
        let n = u32::try_from(body.len() - 4).ok().filter(|n| *n < 1 << 31).ok_or_else(|| other("the pictures on the garment are too big to keep with it"))?;
        let end = chunks(&png).find(|c| c.0 == b"IEND").map(|c| c.1).ok_or_else(|| other("the mock-up could not be saved"))?;
        let sum = crc(&body);
        png.splice(end..end, n.to_be_bytes().into_iter().chain(body).chain(sum.to_be_bytes()));
        Ok(png)
    }

    /// Keeps only pictures in use, and numbers a person could mean.
    fn tidy(&mut self) {
        self.look.art.truncate(MOST_ART);
        let mut kept: Vec<usize> = Vec::new();
        let have = self.pictures.len();
        self.look.art.retain(|a| a.picture < have);
        for a in &mut self.look.art {
            a.picture = kept.iter().position(|k| *k == a.picture).unwrap_or_else(|| {
                kept.push(a.picture);
                kept.len() - 1
            });
            let sane = |v: &mut f32, or: f32, lo: f32, hi: f32| *v = if v.is_finite() { v.clamp(lo, hi) } else { or };
            sane(&mut a.width, 20.0, 0.2, 500.0);
            sane(&mut a.turn, 0.0, -3600.0, 3600.0);
            a.at.iter_mut().for_each(|v| sane(v, 0.0, -1000.0, 1000.0));
        }
        self.pictures = kept.into_iter().map(|k| self.pictures[k].clone()).collect();
        if !matches!(self.garment, Source::Model { .. }) {
            self.model = None;
        }
        self.size = self.size.map(|v| v.clamp(16, LARGEST));
        for v in [&mut self.camera.yaw, &mut self.camera.pitch, &mut self.camera.zoom].into_iter().chain(&mut self.camera.pan) {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        self.camera.zoom = if self.camera.zoom <= 0.0 { 1.0 } else { self.camera.zoom.clamp(0.1, 40.0) };
    }

    /// The garment, sewn and draped, or read and cut. Kept for the next time.
    pub fn garment(&self) -> Result<Arc<Garment>> {
        let model = self.model.clone();
        let key = format!("{:?} {:?}", self.garment, model.as_ref().filter(|_| matches!(self.garment, Source::Model { .. })).map(|m| blake3::hash(m)));
        if let Some(g) = kept(&GARMENTS, &key) {
            return Ok(g);
        }
        let g = match &self.garment {
            Source::Cut { kind, fit } => drape::garment(*kind, *fit).ok_or_else(|| other("this garment can't be made"))?,
            Source::File { path } => {
                let b = photocraft_format::read_file(std::path::Path::new(path)).map_err(|e| other(format!("can't read the garment \"{path}\": {e}")))?;
                file::read(&b).ok_or_else(|| other(format!("\"{path}\" is not a garment file")))?
            }
            Source::Model { name, cutting } => {
                let b = model.ok_or_else(|| other("the 3D model is missing"))?;
                let m = parsed(name, &b)?;
                m.garment(name, cutting).ok_or_else(|| other(format!("\"{name}\" can't be cut into panels")))?
            }
        };
        Ok(keep(&GARMENTS, key, Arc::new(g), 6))
    }

    /// The pictures, ready to draw.
    pub fn art(&self) -> Vec<Arc<Picture>> {
        self.pictures.iter().map(|b| picture(b)).collect()
    }

    pub fn draw(&self, view: &View, w: usize, h: usize, fine: usize) -> Result<Vec<u8>> {
        let g = self.garment()?;
        Ok(render::draw(&g, &self.look, &self.art(), view, w, h, fine))
    }

    /// Puts one more picture on: on the chest unless told, a comfortable size.
    pub fn add(&mut self, name: &str, bytes: Vec<u8>, panel: Option<&str>, at: Option<[f32; 2]>) -> Result<usize> {
        if self.look.art.len() >= MOST_ART {
            return Err(other(format!("a garment takes up to {MOST_ART} pictures")));
        }
        let g = self.garment()?;
        let i = panel.and_then(|p| g.find(p)).or_else(|| g.find("Front")).unwrap_or(0);
        let p = g.panels.get(i).ok_or_else(|| other("the garment has no panels"))?;
        let (w, h) = (p.hi[0] - p.lo[0], p.hi[1] - p.lo[1]);
        let aspect = picture(&bytes).aspect().max(1e-3);
        let width = (w * 0.55).min(h * 0.42 / aspect);
        let at = at.unwrap_or([(p.lo[0] + p.hi[0]) / 2.0, p.hi[1] - (h * 0.2 + width * aspect / 2.0).min(h / 2.0).max(h * 0.32)]);
        self.pictures.push(Arc::new(bytes));
        self.look.art.push(Art { name: name.into(), panel: p.name.clone(), picture: self.pictures.len() - 1, at, width, ..Default::default() });
        Ok(self.look.art.len() - 1)
    }
}

// ---- Kept for the next time ----

type Shelf<T> = Mutex<Vec<(String, Arc<T>)>>;
static GARMENTS: Shelf<Garment> = Mutex::new(Vec::new());
static PICTURES: Shelf<Picture> = Mutex::new(Vec::new());
static MODELS: Shelf<model::Model> = Mutex::new(Vec::new());

fn kept<T>(shelf: &Shelf<T>, key: &str) -> Option<Arc<T>> {
    let mut s = shelf.lock().unwrap_or_else(|e| e.into_inner());
    let i = s.iter().position(|e| e.0 == key)?;
    let e = s.remove(i);
    let v = e.1.clone();
    s.push(e);
    Some(v)
}

fn keep<T>(shelf: &Shelf<T>, key: String, v: Arc<T>, most: usize) -> Arc<T> {
    let mut s = shelf.lock().unwrap_or_else(|e| e.into_inner());
    s.push((key, v.clone()));
    let over = s.len().saturating_sub(most);
    s.drain(..over);
    v
}

/// A model read once.
pub fn parsed(name: &str, bytes: &[u8]) -> Result<Arc<model::Model>> {
    let key = blake3::hash(bytes).to_string();
    if let Some(m) = kept(&MODELS, &key) {
        return Ok(m);
    }
    let m = model::read(name, bytes).ok_or_else(|| other(format!("can't read the 3D model \"{name}\": use an OBJ or STL file")))?;
    Ok(keep(&MODELS, key, Arc::new(m), 2))
}

fn picture(bytes: &[u8]) -> Arc<Picture> {
    let key = blake3::hash(bytes).to_string();
    if let Some(p) = kept(&PICTURES, &key) {
        return p;
    }
    let read = || {
        let doc = photocraft_io::import("picture.png", bytes).ok()?.document;
        let img = photocraft_compose::flatten(&doc).to_rgba8();
        Picture::new(img.width as usize, img.height as usize, &img.pixels)
    };
    let p = read().or_else(|| Picture::new(1, 1, &[0; 4])).unwrap_or_default();
    keep(&PICTURES, key, Arc::new(p), 24)
}

// ---- In the document ----

/// A layer's contents, when they are a PNG with a mock-up in it (a PSD keeps them apart).
fn contents(doc: &Document, l: &Layer) -> Option<Arc<Vec<u8>>> {
    let LayerContent::Smart(sm) = &l.content else { return None };
    let b = match &sm.source {
        SmartSource::Embedded { bytes, .. } => bytes.clone(),
        SmartSource::Linked { path } => Arc::new(photocraft_io::linked::find_linked_file(&doc.metadata, path)?.bytes),
    };
    (b.starts_with(b"\x89PNG") && chunks(&b).any(|c| c.0 == CHUNK)).then_some(b)
}

/// The mock-up a layer is, if it is one.
pub fn of(doc: &Document, l: &Layer) -> Option<Mockup> {
    Mockup::read(&contents(doc, l)?)
}

/// Whether a layer is a mock-up, without reading its pictures.
pub fn is(doc: &Document, l: &Layer) -> bool {
    contents(doc, l).is_some()
}

/// The active layer, when it is a mock-up.
pub fn active(s: &Session) -> Option<(LayerId, Mockup)> {
    let d = s.active()?;
    let l = d.doc.layer(d.active_layer?)?;
    Some((l.id, of(&d.doc, l)?))
}

fn a_mockup(s: &Session) -> std::result::Result<(), String> {
    let on = s.active().and_then(|d| d.doc.layer(d.active_layer?)).is_some_and(|l| s.active().is_some_and(|d| is(&d.doc, l)));
    on.then_some(()).ok_or_else(|| "the active layer is not a clothing mock-up".into())
}

fn the_mockup(s: &Session, p: &Value) -> Result<(LayerId, Mockup)> {
    let id = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    Ok((id, of(doc, doc.layer(id).ok_or(EngineError::NoLayer(id))?).ok_or_else(|| other("the layer is not a clothing mock-up"))?))
}

/// Draws the mock-up again into its layer: one undo step. It keeps its place, size and filters.
pub fn store(s: &mut Session, id: LayerId, label: &str, mut m: Mockup) -> Result<Value> {
    let old = s.active().and_then(|d| of(&d.doc, d.doc.layer(id)?)).map(|m| m.size);
    let bytes = Arc::new(m.write()?);
    let name = file_name(&m);
    s.edit(label, |doc, active| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        crate::smart_cmds::detach_psd(l);
        let LayerContent::Smart(sm) = &mut l.content else { return Err(other("the layer is not a clothing mock-up")) };
        sm.source = SmartSource::Embedded { file_name: name, bytes };
        // More pixels, same place on the canvas.
        if let Some([w, h]) = old.filter(|o| *o != m.size) {
            let k = (f64::from(w) / f64::from(m.size[0])).min(f64::from(h) / f64::from(m.size[1]));
            let shift = [(f64::from(w) - f64::from(m.size[0]) * k) / 2.0, (f64::from(h) - f64::from(m.size[1]) * k) / 2.0];
            let t = sm.transform.m;
            let at = [t[0] * shift[0] + t[2] * shift[1] + t[4], t[1] * shift[0] + t[3] * shift[1] + t[5]];
            sm.transform = Affine { m: [t[0] * k, t[1] * k, t[2] * k, t[3] * k, at[0], at[1]] };
            sm.perspective = None;
        }
        crate::smart_cmds::refresh(doc, id)?;
        *active = Some(id);
        Ok(json!({"layer": id.0}))
    })
}

fn file_name(m: &Mockup) -> String {
    let n = match &m.garment {
        Source::Cut { kind, .. } => kind.label().to_string(),
        Source::File { path } | Source::Model { name: path, .. } => {
            std::path::Path::new(path).file_stem().map_or_else(|| "Garment".into(), |n| n.to_string_lossy().into_owned())
        }
    };
    format!("{n}.png")
}

/// Settings given by name replace the ones the mock-up has.
fn change(m: &mut Mockup, p: &Value, cmd: &str) -> Result<()> {
    let wrong = |k: &str, e: serde_json::Error| bad(cmd, format!("`{k}`: {e}"));
    if let Some(v) = p.get("garment") {
        m.garment = serde_json::from_value(v.clone()).map_err(|e| wrong("garment", e))?;
    }
    if let Some(path) = p.get("model").and_then(Value::as_str) {
        let b = photocraft_format::read_file(std::path::Path::new(path)).map_err(|e| other(format!("can't read \"{path}\": {e}")))?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        parsed(&name, &b)?;
        m.garment = Source::Model { name, cutting: Default::default() };
        m.model = Some(Arc::new(b));
    }
    if let Some(v) = p.get("look") {
        // Parts not named stay: only the fabric, or only the art.
        if let Some(f) = v.get("fabric") {
            m.look.fabric = serde_json::from_value(f.clone()).map_err(|e| wrong("look.fabric", e))?;
        }
        if let Some(a) = v.get("art") {
            m.look.art = serde_json::from_value(a.clone()).map_err(|e| wrong("look.art", e))?;
        }
    }
    if let Some(v) = p.get("camera") {
        m.camera = serde_json::from_value(v.clone()).map_err(|e| wrong("camera", e))?;
    }
    if let Some(v) = p.get("size") {
        m.size = serde_json::from_value(v.clone()).map_err(|e| wrong("size", e))?;
    }
    Ok(())
}

fn new(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let area = crate::nest::landing(&d.doc, d.active_layer, crate::nest::view_param(p)).map_or(d.doc.bounds(), |b| b.0);
    // Never less than sharp enough to work with; scaled to the canvas.
    let (cw, ch) = (f64::from(area.width().max(1)), f64::from(area.height().max(1)));
    let k = (1200.0 / cw.max(ch)).max(1.0).min(f64::from(LARGEST) / cw.max(ch));
    let mut m = Mockup { size: [(cw * k).round().max(16.0) as u32, (ch * k).round().max(16.0) as u32], ..Default::default() };
    change(&mut m, p, NEW)?;
    let bytes = m.write()?;
    crate::file_cmds::place_bytes(s, &file_name(&m), bytes, None, &json!({"scale": 100.0 * (cw / f64::from(m.size[0])).min(ch / f64::from(m.size[1]))}))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let (id, now) = the_mockup(s, p)?;
    let mut m = now.clone();
    change(&mut m, p, SET)?;
    m.tidy();
    if m == now { Ok(json!({"layer": id.0})) } else { store(s, id, "Clothing Mock-Up", m) }
}

/// A layer (or several) as a PNG of its own pixels, for the cloth.
pub fn layer_picture(s: &Session, ids: &[LayerId]) -> Result<(String, Vec<u8>)> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layers: Vec<Layer> = d.doc.walk().into_iter().map(|w| w.2).filter(|l| ids.contains(&l.id) && !is(&d.doc, l)).cloned().collect();
    let name = layers.last().map(|l| l.name.clone()).ok_or_else(|| other("pick a layer with a picture"))?;
    let group = Layer::group(name.clone(), layers);
    let r = d.doc.bounds();
    let buf = photocraft_compose::render_layer(&group, r);
    // Only what is there.
    let (w, mut b) = (r.width() as usize, [usize::MAX, usize::MAX, 0, 0]);
    for (i, _) in buf.px.iter().enumerate().filter(|p| p.1[3] > 0.004) {
        let (x, y) = (i % w, i / w);
        b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
    }
    if b[0] >= b[2] {
        return Err(other(format!("\"{name}\" is empty")));
    }
    let px: Vec<u8> = (b[1]..b[3]).flat_map(|y| &buf.px[y * w + b[0]..y * w + b[2]]).flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)).collect();
    let img = photocraft_codecs::Image::from_u8((b[2] - b[0]) as u32, (b[3] - b[1]) as u32, photocraft_codecs::ChannelLayout::Rgba, px)
        .map_err(|e| other(e.to_string()))?;
    let png = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).map_err(|e| other(e.to_string()))?;
    Ok((name, png))
}

/// A picture file as it goes on the cloth: checked, and no bigger than the cloth can show.
pub fn file_picture(name: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let doc = photocraft_io::import(name, &bytes).map_err(|e| other(format!("can't read \"{name}\": {e}")))?.document;
    let (w, h) = (f64::from(doc.size.width), f64::from(doc.size.height));
    let plain = photocraft_codecs::decode(&bytes).is_ok();
    if plain && w.max(h) <= LARGEST_ART {
        return Ok(bytes);
    }
    let k = (LARGEST_ART / w.max(h)).min(1.0);
    let mut img = photocraft_compose::flatten(&doc).to_rgba8();
    let (nw, nh) = ((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32);
    if k < 1.0 {
        // The smaller copies a picture has anyway are averaged, so this stays smooth.
        let src = Picture::new(img.width as usize, img.height as usize, &img.pixels).ok_or_else(|| other("the picture is empty"))?;
        img.pixels = src.scaled(nw as usize, nh as usize);
    }
    let img = photocraft_codecs::Image::from_u8(nw, nh, photocraft_codecs::ChannelLayout::Rgba, img.pixels).map_err(|e| other(e.to_string()))?;
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).map_err(|e| other(e.to_string()))
}

fn add_art(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "clothing.addArt";
    let (id, mut m) = match p.get("to") {
        Some(to) => the_mockup(s, &json!({"layer": to}))?,
        None => the_mockup(s, &json!({}))?,
    };
    let (name, bytes) = if let Some(path) = p.get("path").and_then(Value::as_str) {
        let b = photocraft_format::read_file(std::path::Path::new(path)).map_err(|e| other(format!("can't read \"{path}\": {e}")))?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        (name.rsplit_once('.').map_or(name, |n| n.0).to_string(), file_picture(name, b)?)
    } else if let Some(l) = p.get("layer").and_then(Value::as_u64) {
        layer_picture(s, &[LayerId(l)])?
    } else {
        return Err(bad(CMD, "give `path` (a picture file) or `layer` (an id)"));
    };
    let at = p.get("at").and_then(|v| serde_json::from_value(v.clone()).ok());
    let i = m.add(&name, bytes, p.get("panel").and_then(Value::as_str), at)?;
    if let Some(a) = p.get("art").and_then(Value::as_object) {
        let mut v = serde_json::to_value(&m.look.art[i]).map_err(|e| other(e.to_string()))?;
        if let Some(o) = v.as_object_mut() {
            o.extend(a.iter().filter(|(k, _)| *k != "picture").map(|(k, v)| (k.clone(), v.clone())));
        }
        m.look.art[i] = serde_json::from_value(v).map_err(|e| bad(CMD, format!("`art`: {e}")))?;
    }
    store(s, id, "Art on Clothing", m)?;
    Ok(json!({"layer": id.0, "index": i}))
}

fn info(s: &mut Session, p: &Value) -> Result<Value> {
    let (id, m) = the_mockup(s, p)?;
    let g = m.garment()?;
    let mut v = serde_json::to_value(&m).map_err(|e| other(e.to_string()))?;
    if let Some(o) = v.as_object_mut() {
        o.insert("layer".into(), json!(id.0));
        o.insert("name".into(), json!(g.name));
        o.insert("panels".into(), g.panels.iter().map(|p| json!({"name": p.name, "low": p.lo, "high": p.hi, "rib": p.rib})).collect());
    }
    Ok(v)
}

/// Every garment file in a folder: its name and path.
pub fn in_folder(dir: &std::path::Path) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sgar")))
        .take(500)
        .filter_map(|p| {
            use std::io::Read;
            let mut head = Vec::new();
            std::fs::File::open(&p).ok()?.take(300).read_to_end(&mut head).ok()?;
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned());
            file::is_garment(&head).then(|| (file::name(&head).or(stem).unwrap_or_default(), p.to_string_lossy().into_owned()))
        })
        .collect();
    v.sort();
    v
}

fn garments(_: &mut Session, p: &Value) -> Result<Value> {
    let own: Vec<Value> = Kind::ALL.iter().map(|k| json!({"name": k.label(), "garment": Source::Cut { kind: *k, fit: Fit::default() }})).collect();
    let files = p.get("folder").and_then(Value::as_str).map(|f| in_folder(std::path::Path::new(f))).unwrap_or_default();
    let files: Vec<Value> = files.into_iter().map(|(n, path)| json!({"name": n, "garment": Source::File { path }})).collect();
    Ok(json!({"garments": own, "files": files}))
}

pub fn specs() -> Vec<CommandSpec> {
    const SETTINGS: &str = r##"{"garment":{"from":"cut","kind":"tee|oversize|longSleeve|sweatshirt|hoodie|tank|tote","fit":{"length":0.7..1.4,"width":…,"sleeve":…}}|{"from":"file","path":…}|{"from":"model","name":…,"cutting":{"height":cm,"zUp":bool,"turn":deg,"fold":deg,"map":bool,"cuts":[[a,b],…],"joins":[…]}}?,"model":path of an OBJ or STL?,"look":{"fabric":{"shade":[r,g,b],"rib":[r,g,b]|null,"heather":0..1,"panels":{name:[r,g,b]}}?,"art":[{"panel":name,"picture":n,"at":[x,y] cm,"width":cm,"turn":deg,"flip":bool,"over":bool,"ink":[r,g,b]|null,"clear":bool,"print":"screen|puff|embroidery|transfer|direct","hidden":bool}]?}?,"camera":{"yaw":deg,"pitch":deg,"zoom":n,"pan":[x,y]}?,"size":[w,h]?}"##;
    vec![
        CommandSpec {
            id: NEW,
            label: "Clothing Mock-Up…",
            menu: &["Layer"],
            shortcut: None,
            params: SETTINGS,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no open document".into()),
            run: new,
            journal: true,
        },
        CommandSpec { id: SET, label: "Change Clothing Mock-Up", menu: &[], shortcut: None, params: SETTINGS, enabled: a_mockup, run: set, journal: true },
        CommandSpec {
            id: "clothing.addArt",
            label: "Put a Picture on Clothing",
            menu: &[],
            shortcut: None,
            params: r##"{"to":mock-up layer id?,"path":file | "layer":id,"panel":name?,"at":[x,y] cm?,"art":{settings}?}"##,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no open document".into()),
            run: add_art,
            journal: true,
        },
        CommandSpec {
            id: "clothing.info",
            label: "Clothing Mock-Up Info",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?}"##,
            enabled: a_mockup,
            run: info,
            journal: false,
        },
        CommandSpec {
            id: "clothing.garments",
            label: "List Garments",
            menu: &[],
            shortcut: None,
            params: r##"{"folder":path?} → {garments, files}"##,
            enabled: |_| Ok(()),
            run: garments,
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests;
