//! Pattern fills: a small shape repeated over a selection, a shape or the canvas, as a shape layer
//! that keeps its settings (`LiveShape::Pattern`), so it can be reopened and changed at any time.
//!
//! While the settings are automatic, every change sizes the pattern to its area again; setting a
//! size, spacing or margin by hand turns that off and later changes keep the hand-set numbers.
//! `"fit": true` turns it back on.

use photocraft_algo::selection as sel;
use photocraft_color::Color;
use photocraft_doc::pattern_fill::{PatternEdge, PatternFill, PatternLayout, PatternPreset, PatternShape, SizeMap};
use photocraft_doc::{Document, Fill, Layer, LayerContent, LayerId, LiveShape, Path, PathOp, ShapeLayer, Subpath};
use photocraft_geom::{Affine, Rect};
use photocraft_vector::{self as vector, pattern, pattern_presets as presets};
use serde_json::{Map, Value, json};

use crate::commands::CommandSpec;
use crate::vector_cmds::{bad, has_doc, layer_id, refresh_shape, resolve_path, with_shape};
use crate::{EngineError, Result, Session};

pub const CREATE: &str = "layer.newFillLayer.shapePattern";
pub const SET: &str = "pattern.fill.set";
/// The user's presets, in `prefs.dialogs`.
const SAVED: &str = "pattern.fill.presets";
/// The group saved presets are listed in.
pub const MINE: &str = "My Presets";
/// Longest side of a stored size map.
const MAP_SIDE: u32 = 160;

/// Settings the commands accept as they are named in [`PatternFill`].
const KEYS: [&str; 25] = [
    "layout",
    "tiling",
    "shape",
    "size",
    "stretch",
    "sides",
    "inner",
    "corners",
    "corner",
    "spacing",
    "margin",
    "angle",
    "spin",
    "follow",
    "offset",
    "edge",
    "seed",
    "cutout",
    "coverage",
    "controls",
    "mix",
    "order",
    "rowShift",
    "rowStep",
    "columnShift",
];
/// Setting one of these by hand turns the automatic sizing off.
const BY_HAND: [&str; 3] = ["size", "spacing", "margin"];

/// The pattern settings of a layer, when it is a pattern fill.
pub fn of(l: &Layer) -> Option<&PatternFill> {
    match &l.content {
        LayerContent::Shape(sh) => match &sh.live {
            Some(LiveShape::Pattern(p)) => Some(p),
            _ => None,
        },
        _ => None,
    }
}

fn active(s: &Session) -> std::result::Result<LayerId, String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    d.doc.layer(id).and_then(of).map(|_| id).ok_or_else(|| "the active layer is not a pattern fill".into())
}

fn is_pattern(s: &Session) -> std::result::Result<(), String> {
    active(s).map(|_| ())
}

/// The path as plain closed loops with holes by nesting: other path operations are worked out by
/// drawing and tracing the area.
fn plain(p: &Path, canvas: Rect) -> Path {
    let simple = !p.inverted && p.subpaths.iter().skip(1).all(|s| matches!(s.op, PathOp::Exclude | PathOp::Join));
    if simple {
        return p.clone();
    }
    let area = match p.control_bounds() {
        Some(b) if !p.inverted => Rect::new(b.0.floor() as i32, b.1.floor() as i32, b.2.ceil() as i32, b.3.ceil() as i32).intersect(&canvas),
        _ => canvas,
    };
    vector::trace::trace_mask(&vector::path_coverage(p, area), area, 0.0, 0.5)
}

fn box_path(r: Rect) -> Path {
    let (x0, y0, x1, y1) = (f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
    Path::new(vec![Subpath::polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])])
}

/// The canvas, or the artboard the active layer is on.
fn page(doc: &Document, active: Option<LayerId>) -> Rect {
    let board =
        active.and_then(|id| doc.layer(id).and_then(|l| l.artboard()).or_else(|| doc.artboard_of(id).and_then(|b| doc.layer(b)).and_then(|l| l.artboard())));
    board.map(|b| b.rect).filter(|r| !r.is_empty()).unwrap_or(doc.bounds())
}

/// What a new pattern fills: the selection, else the active shape, else the page.
fn area_for(s: &Session, want: &str) -> Result<Path> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let selection = d.doc.selection.as_ref();
    let layer = d.active_layer.and_then(|id| d.doc.layer(id));
    let shape = layer.filter(|l| of(l).is_none()).and_then(|l| match &l.content {
        LayerContent::Shape(sh) if !sh.path.is_empty() => Some(&sh.path),
        _ => None,
    });
    let of_selection = |m: &photocraft_doc::Surface| {
        let r = m.content_bounds().intersect(&canvas);
        let v = sel::mask_from_surface(Some(m), r);
        // A plain marquee keeps its exact corners; tracing rounds them a little.
        if v.iter().all(|v| *v >= 0.999) { box_path(r) } else { vector::trace::trace_mask(&v, r, 0.0, 1.0) }
    };
    match want {
        "selection" => selection.map(of_selection).ok_or_else(|| EngineError::Other("no selection".into())),
        "shape" => shape.map(|p| plain(p, canvas)).ok_or_else(|| EngineError::Other("the active layer is not a shape".into())),
        "canvas" => Ok(box_path(page(&d.doc, d.active_layer))),
        "auto" => Ok(selection.map(of_selection).or_else(|| shape.map(|p| plain(p, canvas))).unwrap_or_else(|| box_path(page(&d.doc, d.active_layer)))),
        o => Err(bad(CREATE, format!("unknown area `{o}` (auto, selection, shape or canvas)"))),
    }
}

/// Built-in presets, then the saved ones.
pub fn all_presets(s: &Session) -> Vec<PatternPreset> {
    let mut v = presets::builtin();
    v.extend(saved(s));
    v
}

fn saved(s: &Session) -> Vec<PatternPreset> {
    // A damaged entry is skipped, not an error.
    let list = s.prefs().dialogs.get(SAVED).and_then(Value::as_array);
    list.into_iter().flatten().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect()
}

fn store(s: &mut Session, list: &[PatternPreset]) -> Result<()> {
    let v = serde_json::to_value(list).map_err(|e| EngineError::Other(e.to_string()))?;
    s.edit_prefs(|p| p.dialogs.insert(SAVED.into(), v));
    Ok(())
}

/// Gray values of a picture, box-averaged to at most [`MAP_SIDE`] a side; see-through reads as white.
fn shrink(w: u32, h: u32, rows: impl Fn(u32, &mut [f32])) -> (u32, u32, Vec<u8>) {
    let k = (f64::from(w.max(h)) / f64::from(MAP_SIDE)).max(1.0);
    let (mw, mh) = (((f64::from(w) / k).round() as u32).max(1), ((f64::from(h) / k).round() as u32).max(1));
    let mut line = vec![0.0f32; w as usize];
    let mut out = Vec::with_capacity((mw * mh) as usize);
    for y in 0..mh {
        let mut sum = vec![(0.0f64, 0u32); mw as usize];
        // Four lines of each strip are plenty for a map this small.
        for i in 0..4u32 {
            rows((((f64::from(y) + (f64::from(i) + 0.5) / 4.0) / f64::from(mh) * f64::from(h)) as u32).min(h - 1), &mut line);
            for (x, v) in line.iter().enumerate() {
                if let Some(c) = sum.get_mut((x as u64 * u64::from(mw) / u64::from(w)) as usize) {
                    *c = (c.0 + f64::from(*v), c.1 + 1);
                }
            }
        }
        out.extend(sum.iter().map(|(v, n)| (v / f64::from((*n).max(1)) * 255.0).round().clamp(0.0, 255.0) as u8));
    }
    (mw, mh, out)
}

fn luma(c: [f32; 4]) -> f32 {
    let g = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    g * c[3] + (1.0 - c[3])
}

/// A size map from the layer's own pixels, lying where the layer lies.
fn map_from_layer(doc: &Document, id: LayerId) -> Result<SizeMap> {
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let canvas = doc.bounds();
    let r = photocraft_compose::composite_bounds(l, canvas).unwrap_or(canvas).intersect(&canvas);
    if r.is_empty() {
        return Err(EngineError::Other(format!("“{}” has nothing to read sizes from", l.name)));
    }
    // On its own, but in this canvas: a gradient fill spans the document, not the rows asked for.
    let mut l = l.clone();
    l.visible = true;
    let name = l.name.clone();
    let alone = Document { layers: vec![l], ..doc.clone() };
    let (width, height, gray) = shrink(r.width(), r.height(), |y, line| {
        let y = r.y0 + y as i32;
        let b = photocraft_compose::render(&alone, Rect::new(r.x0, y, r.x1, y + 1));
        for (o, c) in line.iter_mut().zip(&b.px) {
            *o = luma(*c);
        }
    });
    // A blank layer would only make the pattern disappear.
    if gray.iter().max().zip(gray.iter().min()).is_none_or(|(most, least)| most - least < 4) {
        return Err(EngineError::Other(format!("“{}” is all one tone: pick a layer with light and dark parts", name)));
    }
    let place = [f64::from(r.width()), 0.0, 0.0, f64::from(r.height()), f64::from(r.x0), f64::from(r.y0)];
    Ok(SizeMap { name, width, height, gray, place, invert: false, contrast: 1.0 })
}

/// The `map` parameter for a picture file's bytes.
pub fn picture_param(name: &str, bytes: &[u8]) -> std::result::Result<Value, String> {
    use photocraft_codecs::{ChannelLayout, SampleType};
    let img = photocraft_codecs::decode(bytes).map_err(|e| e.to_string())?.convert(ChannelLayout::Rgba, SampleType::U8);
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("empty picture".into());
    }
    let row = w as usize * 4;
    let (width, height, gray) = shrink(w, h, |y, line| {
        let px = img.data().get(y as usize * row..).unwrap_or_default();
        for (o, c) in line.iter_mut().zip(px.as_chunks::<4>().0) {
            *o = luma([c[0], c[1], c[2], c[3]].map(|v| f32::from(v) / 255.0));
        }
    });
    let map = SizeMap { name: name.into(), width, height, gray, contrast: 1.0, ..Default::default() };
    serde_json::to_value(map).map_err(|e| e.to_string())
}

/// `map`: null, `{"layer":id}`, a picture from [`picture_param`], or just `invert` / `contrast`.
fn set_map(cmd: &str, doc: &Document, f: &mut PatternFill, v: &Value) -> Result<()> {
    if v.is_null() {
        f.map = None;
        return Ok(());
    }
    let o = v.as_object().ok_or_else(|| bad(cmd, "`map` is an object or null"))?;
    if let Some(id) = o.get("layer") {
        let id = id.as_u64().ok_or_else(|| bad(cmd, "`map.layer` is a layer id"))?;
        f.map = Some(map_from_layer(doc, LayerId(id))?);
    } else if o.contains_key("gray") {
        let mut m: SizeMap = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, e.to_string()))?;
        if m.width == 0 || m.height == 0 || m.width > 4096 || m.height > 4096 || m.gray.len() as u64 != u64::from(m.width) * u64::from(m.height) {
            return Err(bad(cmd, "`map.gray` needs width × height values"));
        }
        // Over the whole area, cut off where its proportions differ.
        let (x0, y0, x1, y1) = f.area.control_bounds().unwrap_or((0.0, 0.0, 1.0, 1.0));
        let k = ((x1 - x0) / f64::from(m.width)).max((y1 - y0) / f64::from(m.height));
        let (w, h) = (f64::from(m.width) * k, f64::from(m.height) * k);
        m.place = [w, 0.0, 0.0, h, (x0 + x1 - w) / 2.0, (y0 + y1 - h) / 2.0];
        f.map = Some(m);
    }
    let m = f.map.as_mut().ok_or_else(|| bad(cmd, "no picture to change"))?;
    if let Some(i) = o.get("invert") {
        m.invert = i.as_bool().ok_or_else(|| bad(cmd, "`map.invert` is true or false"))?;
    }
    if let Some(c) = o.get("contrast") {
        m.contrast = c.as_f64().ok_or_else(|| bad(cmd, "`map.contrast` is a number"))?.clamp(0.0, 10.0);
    }
    Ok(())
}

/// Settings that suit a layout better than what the last one used.
fn suit_layout(f: &mut PatternFill, was: &PatternFill, p: &Value) {
    if f.is_cells() != was.is_cells() && p.get("edge").is_none() {
        // Cells left out at the edge leave gaps; whole shapes cut in half look like a mistake.
        f.edge = if f.is_cells() { PatternEdge::Cut } else { PatternEdge::Skip };
    }
    // Circles don't show which way a flow runs.
    if f.layout == PatternLayout::Flow && was.layout != PatternLayout::Flow && f.shape == PatternShape::Circle && f.mix.is_empty() && p.get("shape").is_none() {
        (f.shape, f.stretch) = (PatternShape::Slot, 4.0);
    }
}

/// Applies the parameters of [`SET`] to `f`. Used by the panel to preview, too.
pub fn change(s: &Session, cmd: &str, f: &mut PatternFill, p: &Value) -> Result<()> {
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    if let Some(v) = p.get("preset") {
        let name = v.as_str().ok_or_else(|| bad(cmd, "`preset` is a name"))?;
        let all = all_presets(s);
        let found = all.iter().rev().find(|q| q.name.eq_ignore_ascii_case(name)).ok_or_else(|| bad(cmd, format!("no preset named “{name}”")))?;
        presets::apply(found, f);
    }
    let was = f.clone();
    let given: Map<String, Value> =
        p.as_object().into_iter().flatten().filter(|(k, _)| KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut resize = false;
    if !given.is_empty() {
        // The area and the picture are large and never given: they sit out the round trip.
        let (area, map) = (std::mem::take(&mut f.area), f.map.take());
        let mut v = serde_json::to_value(&*f).map_err(|e| EngineError::Other(e.to_string()))?;
        if let Some(o) = v.as_object_mut() {
            o.extend(given.clone());
        }
        let parsed = serde_json::from_value::<PatternFill>(v);
        (f.area, f.map) = (area.clone(), map.clone());
        *f = PatternFill { area, map, ..parsed.map_err(|e| bad(cmd, e.to_string()))? };
        if given.contains_key("mix") {
            let list = std::mem::take(&mut f.mix);
            f.set_pieces(list);
        } else if f.mix.len() > 1 && ["shape", "stretch", "sides", "inner"].iter().any(|k| given.contains_key(*k)) {
            // The pattern's own shape is the first of the mix.
            let mut list = f.pieces();
            let own = PatternFill { mix: Vec::new(), ..f.clone() }.pieces().remove(0);
            list[0] = photocraft_doc::pattern_fill::PatternPiece { size: list[0].size, spin: list[0].spin, ..own };
            f.set_pieces(list);
        }
        suit_layout(f, &was, p);
        if BY_HAND.iter().any(|k| given.contains_key(*k)) {
            f.auto = false;
        }
        resize = given.keys().any(|k| {
            !matches!(k.as_str(), "seed" | "cutout" | "controls" | "follow" | "corners" | "corner" | "order" | "rowShift" | "rowStep" | "columnShift")
        });
    }
    if let Some(v) = p.get("customFrom") {
        let path = match v {
            Value::String(name) => resolve_path(s, Some(name))?,
            Value::Number(_) => match v.as_u64().and_then(|id| doc.layer(LayerId(id))).map(|l| &l.content) {
                Some(LayerContent::Shape(sh)) => sh.path.clone(),
                _ => return Err(bad(cmd, "`customFrom` needs a shape layer")),
            },
            _ => return Err(bad(cmd, "`customFrom` is a path name or a shape layer's id")),
        };
        let own = pattern::unit_path(&plain(&path, doc.bounds())).ok_or_else(|| bad(cmd, "that path is empty or has too many points to repeat"))?;
        let mut list = f.pieces();
        let i = p.get("piece").map_or(Some(0), Value::as_u64).and_then(|i| usize::try_from(i).ok());
        let piece = i.and_then(|i| list.get_mut(i)).ok_or_else(|| bad(cmd, "`piece` is the shape's place in the mix, from 0"))?;
        (piece.custom, piece.shape) = (Some(own), PatternShape::Custom);
        f.set_pieces(list);
        resize = true;
    }
    if let Some(v) = p.get("map") {
        let had = f.map.is_some();
        set_map(cmd, &doc, f, v)?;
        resize |= had != f.map.is_some();
    }
    *f = pattern::sane(f);
    if p.get("fit").and_then(Value::as_bool) == Some(true) || (f.auto && resize) {
        pattern::fit(f);
    }
    Ok(())
}

/// Black or white, whichever shows on `c`.
fn against(c: &Color) -> Color {
    let [r, g, b] = c.to_rgb();
    if 0.299 * r + 0.587 * g + 0.114 * b > 0.5 { Color::BLACK } else { Color::WHITE }
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let want = p.get("area").and_then(Value::as_str).unwrap_or("auto");
    let mut f = PatternFill { area: area_for(s, want)?, ..Default::default() };
    pattern::fit(&mut f);
    change(s, CREATE, &mut f, p)?;
    let mut color = match p.get("color") {
        Some(v) => crate::vector_cmds::color(v).ok_or_else(|| bad(CREATE, "`color` is \"#rrggbb\""))?,
        None => {
            let [r, g, b, a] = s.tools.foreground;
            Color::rgba(r, g, b, a)
        }
    };
    // On a shape of the same paint the pattern would not show.
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if p.get("color").is_none()
        && want != "canvas"
        && let Some(LayerContent::Shape(ShapeLayer { fill: Some(Fill::Solid(c)), .. })) = d.active_layer.and_then(|id| d.doc.layer(id)).map(|l| &l.content)
        && c.to_rgb().iter().zip(color.to_rgb()).all(|(a, b)| (a - b).abs() < 0.08)
    {
        color = against(c);
    }
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    let live = Some(LiveShape::Pattern(Box::new(f)));
    let id = s.edit("New Shape Pattern", |doc, active| {
        let mut sh = ShapeLayer { fill: Some(Fill::Solid(color)), live, ..Default::default() };
        if let Some(l) = &sh.live {
            sh.path = vector::shapes::live_path(l);
        }
        refresh_shape(doc, &mut sh);
        let name = name.unwrap_or_else(|| doc.next_layer_name("Shape Pattern"));
        let id = doc.insert_above(*active, Layer::new(name, LayerContent::Shape(sh)));
        *active = Some(id);
        // The selection became the pattern's area, as with a fill layer's mask.
        doc.selection = None;
        Ok(id)
    })?;
    info(s, id)
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_id(s, p)?;
    let layer = s.active().and_then(|d| d.doc.layer(id)).ok_or(EngineError::NoLayer(id))?;
    let mut f = of(layer).cloned().ok_or_else(|| EngineError::Other(format!("“{}” is not a pattern fill", layer.name)))?;
    let before = f.clone();
    change(s, SET, &mut f, p)?;
    if f != before {
        with_shape(s, id, "Change Shape Pattern", |sh, _| {
            sh.path = pattern::path(&f);
            sh.live = Some(LiveShape::Pattern(Box::new(f)));
            sh.psd_raw = None;
            Ok(())
        })?;
    }
    info(s, id)
}

fn info(s: &Session, id: LayerId) -> Result<Value> {
    let l = s.active().ok_or(EngineError::NoDocument)?.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let f = of(l).ok_or_else(|| EngineError::Other(format!("“{}” is not a pattern fill", l.name)))?;
    let mut light = PatternFill { area: Path::default(), map: None, custom: None, ..f.clone() };
    light.mix.iter_mut().for_each(|p| p.custom = None);
    let mut v = serde_json::to_value(&light).map_err(|e| EngineError::Other(e.to_string()))?;
    let built = pattern::build(f);
    if let Some(o) = v.as_object_mut() {
        o.remove("area");
        o.insert("layer".into(), json!(id.0));
        o.insert("name".into(), json!(l.name));
        o.insert("custom".into(), json!(f.custom.is_some()));
        o.insert("map".into(), f.map.as_ref().map_or(Value::Null, |m| json!({"name": m.name, "invert": m.invert, "contrast": m.contrast})));
        o.insert("bounds".into(), json!(f.area.control_bounds()));
        o.insert("count".into(), json!(built.count));
        o.insert("tooMany".into(), json!(built.capped));
    }
    Ok(v)
}

/// Carries a pattern along with its layer: moved, turned and evenly scaled as drawn; stretched, its
/// area changes and the pattern is laid out again in it.
pub(crate) fn transform(sh: &mut ShapeLayer, f: &PatternFill, a: &Affine) {
    let [m0, m1, m2, m3, ..] = a.m;
    let even = (m0 - m3).abs() < 1e-9 && (m1 + m2).abs() < 1e-9;
    let mut f = f.clone();
    f.transform(a);
    if even {
        sh.path = sh.path.transform(a);
    } else {
        if f.auto {
            pattern::fit(&mut f);
        }
        sh.path = pattern::path(&f);
    }
    sh.live = Some(LiveShape::Pattern(Box::new(f)));
}

fn save_preset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.fill.savePreset";
    let name = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= 60);
    let name = name.ok_or_else(|| bad(CMD, "`name` is needed (up to 60 letters)"))?.to_string();
    if presets::builtin().iter().any(|b| b.name.eq_ignore_ascii_case(&name)) {
        return Err(bad(CMD, format!("“{name}” is a built-in preset; pick another name")));
    }
    let id = layer_id(s, p)?;
    let f = s.active().and_then(|d| d.doc.layer(id)).and_then(of).ok_or_else(|| EngineError::Other("not a pattern fill".into()))?;
    let preset = presets::save(&name, MINE, f).ok_or_else(|| EngineError::Other("the pattern has no area".into()))?;
    let mut list = saved(s);
    list.retain(|q| !q.name.eq_ignore_ascii_case(&name));
    list.push(preset);
    store(s, &list)?;
    Ok(json!({"name": name, "saved": list.len()}))
}

fn delete_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p.get("name").and_then(Value::as_str).ok_or_else(|| bad("pattern.fill.deletePreset", "`name` is needed"))?.to_string();
    let mut list = saved(s);
    let n = list.len();
    list.retain(|q| !q.name.eq_ignore_ascii_case(&name));
    if list.len() == n {
        return Err(bad("pattern.fill.deletePreset", format!("no saved preset named “{name}”")));
    }
    store(s, &list)?;
    Ok(json!({"deleted": name}))
}

pub fn specs() -> Vec<CommandSpec> {
    let settings = r##""preset":name?,"layout":"grid|hex|diamond|rings|spiral|sunflower|outline|random|flow|voronoi|tiling"?,"tiling":"honeycomb|triangles|bricks|herringbone|basket|cubes|kagome|octagons|chevrons|crosses|panels|circuit|glitch|hazard"?,"shape":"circle|slot|rectangle|polygon|star|custom"?,"customFrom":path name|"work"|shape layer id?,"piece":n? (which shape of the mix takes it),"mix":[{"shape":…,"size":times (0 = gap),"stretch":…,"sides":…,"inner":…,"spin":deg}]? (up to 8 shapes in turn; [] = one shape),"order":"alternate|rows|columns|random"?,"rowShift":-1..1|null?,"rowStep":bool?,"columnShift":-1..1?,"stretch":1..40?,"sides":3..24?,"inner":0..1?,"corners":"sharp|round|bevel"?,"corner":0..1?,"angle":deg?,"spin":deg?,"follow":bool?,"offset":[x,y]?,"edge":"skip|cut|shrink"?,"seed":n?,"cutout":bool?,"coverage":0..1?,"size":px?,"spacing":[along,between]?,"margin":px? (these three turn automatic sizing off),"fit":true? (turns it back on),"controls":[{"kind":"point|line","a":[x,y],"b":[x,y],"range":px,"size":times,"rotate":deg,"shape":…,"morph":0..1}]?,"map":{"layer":id}|{"invert":bool,"contrast":n}|null?"##;
    let query = |id, label, params, enabled, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal: false };
    vec![
        CommandSpec {
            id: CREATE,
            label: "Shape Pattern…",
            menu: &["Layer", "New Fill Layer"],
            shortcut: None,
            params: crate::vector_cmds::leak(format!(r##"{{"area":"auto|selection|shape|canvas"="auto","color":"#rrggbb"?,"name":str?,{settings}}}"##)),
            enabled: has_doc,
            run: create,
            journal: true,
        },
        CommandSpec {
            id: SET,
            label: "Change Shape Pattern",
            menu: &[],
            shortcut: None,
            params: crate::vector_cmds::leak(format!(r##"{{"layer":id?,{settings}}}"##)),
            enabled: is_pattern,
            run: set,
            journal: true,
        },
        query("pattern.fill.info", "Shape Pattern Info", r##"{"layer":id?} → its settings, "bounds" and "count""##, is_pattern, |s, p| {
            info(s, layer_id(s, p)?)
        }),
        query(
            "pattern.fill.presets",
            "List Shape Pattern Presets",
            "{} → {presets:[{name,group}]}",
            |_| Ok(()),
            |s, _| Ok(json!({"presets": all_presets(s).iter().map(|p| json!({"name": p.name, "group": p.group})).collect::<Vec<_>>()})),
        ),
        query("pattern.fill.savePreset", "Save Shape Pattern Preset", r##"{"name":str,"layer":id?}"##, is_pattern, save_preset),
        query("pattern.fill.deletePreset", "Delete Shape Pattern Preset", r##"{"name":str}"##, |_| Ok(()), delete_preset),
    ]
}

#[cfg(test)]
mod tests;
