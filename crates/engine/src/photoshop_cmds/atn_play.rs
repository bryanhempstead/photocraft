//! An ActionDescriptor interpreter for Photoshop action steps that address layers, channels and
//! selections by reference (`select`, `set`, `make`, `duplicate`, `move`, `delete`, `transform`…).
//!
//! Two halves:
//!
//! * [`map`] reads a step's descriptor when an action is imported and turns it into a PhotoCraft
//!   step: a plain command (`edit.fill`, `filter.pixelate.crystallize`…) or one `actions.psStep`
//!   op with plain JSON params. It only accepts descriptor shapes it fully understands; anything
//!   else stays unsupported, never guessed.
//! * [`run_step`] is `actions.psStep`: it plays one op against the open document. Photoshop's
//!   references are relative to what is targeted ("the layer above", "the target channel"), so an
//!   op resolves them against the session when it runs, not when the action is imported.
//!
//! Where a reference names a layer by its recorded id (`LyrI`, `Idnt`), the id is ignored:
//! Photoshop plays those steps from their ordinal or name reference (`null`) too, and the ids
//! belong to the document the action was recorded in.

use photocraft_psd::atn::AtnStep;
use photocraft_psd::descriptor::{Descriptor, Id, ReferenceItem, Value as D};
use serde_json::{Value, json};

use super::atn_map::Mapped;
use crate::{EngineError, Result, Session};

/// The command that plays one interpreted step.
pub const STEP_ID: &str = "actions.psStep";

/// `Descriptor::get` with a short key padded to its four-character code (`"T"` is `"T   "`).
trait At {
    fn at(&self, k: &str) -> Option<&D>;
}

impl At for Descriptor {
    fn at(&self, k: &str) -> Option<&D> {
        let mut key = k.to_string();
        while key.len() < 4 {
            key.push(' ');
        }
        self.get(&key)
    }
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: STEP_ID.into(), msg: msg.into() }
}

fn op(v: Value) -> Option<Mapped> {
    Some(Mapped::Run(STEP_ID, v))
}

fn run(id: &'static str, v: Value) -> Option<Mapped> {
    Some(Mapped::Run(id, v))
}

// ---------------------------------------------------------------------------------------------
// Reading descriptors

fn sid(i: &Id) -> String {
    String::from_utf8_lossy(i.as_bytes()).trim_end().to_string()
}

fn number(v: &D) -> Option<f64> {
    match v {
        D::Double(x) => Some(*x),
        D::UnitFloat { value, .. } => Some(*value),
        D::Integer(i) => Some(f64::from(*i)),
        D::LargeInteger(i) => Some(*i as f64),
        _ => None,
    }
    .filter(|x| x.is_finite())
}

fn unit(v: &D) -> Option<String> {
    match v {
        D::UnitFloat { unit, .. } => Some(String::from_utf8_lossy(unit).to_string()),
        _ => None,
    }
}

fn num(d: &Descriptor, k: &str) -> Option<f64> {
    d.at(k).and_then(number)
}

fn flag(d: &Descriptor, k: &str) -> Option<bool> {
    match d.at(k)? {
        D::Boolean(b) => Some(*b),
        _ => None,
    }
}

fn text(d: &Descriptor, k: &str) -> Option<String> {
    match d.at(k)? {
        D::Text(t) => Some(t.to_string_lossy()),
        _ => None,
    }
}

/// An enum value's id with trailing blanks trimmed (`"Wht "` → `"Wht"`).
fn en(d: &Descriptor, k: &str) -> Option<String> {
    match d.at(k)? {
        D::Enumerated { value, .. } => Some(sid(value)),
        _ => None,
    }
}

fn obj<'a>(d: &'a Descriptor, k: &str) -> Option<&'a Descriptor> {
    match d.at(k)? {
        D::Descriptor(x) | D::GlobalObject(x) => Some(x),
        _ => None,
    }
}

fn list<'a>(d: &'a Descriptor, k: &str) -> Option<&'a [D]> {
    match d.at(k)? {
        D::List(l) => Some(l),
        _ => None,
    }
}

fn as_obj(v: &D) -> Option<&Descriptor> {
    match v {
        D::Descriptor(x) | D::GlobalObject(x) => Some(x),
        _ => None,
    }
}

/// A class id of a `class` value (`T: class RGBM`).
fn class_of(d: &Descriptor, k: &str) -> Option<String> {
    match d.at(k)? {
        D::Class(c) | D::GlobalClass(c) => Some(sid(&c.class_id)),
        _ => None,
    }
}

/// Every key of `d` is in `allowed`.
fn only_keys(d: &Descriptor, allowed: &[&str]) -> bool {
    d.items.iter().all(|(k, _)| allowed.contains(&sid(k).as_str()))
}

/// A percentage (`50#Prc`) or a bare number as a percentage.
fn percent(d: &Descriptor, k: &str) -> Option<f64> {
    let v = d.at(k)?;
    match unit(v).as_deref() {
        None | Some("#Prc") => number(v),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// References

#[derive(Clone, Debug, PartialEq)]
enum LayerRef {
    Target,
    Above,
    Below,
    Top,
    Bottom,
    /// `Ordn.Prvs`: one step toward the back (Move).
    Previous,
    /// `Ordn.Nxt`: one step toward the front (Move).
    Next,
    Name(String),
    /// `indx`: an absolute position (0 = the bottom of the stack).
    Index(u32),
}

#[derive(Clone, Debug, PartialEq)]
enum ChanRef {
    Composite,
    Mask,
    Transparency,
    /// The channel currently targeted (`Ordn.Trgt`).
    Target,
    Named(String),
    /// A single color channel (`Rd  `, `Grn `, `Bl  `…).
    Color(String),
    /// A smart object's filter mask (`Chnl.filterMask`).
    FilterMask,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
enum Tgt {
    Layer(LayerRef),
    Chan(ChanRef),
    /// `prop(Chnl, fsel)`: the selection.
    Selection,
    Foreground,
    Background,
    /// `prop(Lyr, Bckg)`: the Background layer, as the thing `Set` turns into a normal layer.
    BackgroundLayer,
    /// `prop(Prpr, Lefx)` of the target layer.
    Effects,
    /// `enum(AdjL, Ordn, Trgt)`.
    Adjustment,
    /// `enum(contentLayer, Ordn, Trgt)`.
    FillLayer,
    /// `class(X)`.
    Class(String),
    /// `name(Actn, …) name(ASet, …)`.
    Action(String, String),
}

fn parse_items(items: &[ReferenceItem]) -> Option<Tgt> {
    use ReferenceItem as R;
    match items {
        [R::Class(c)] => Some(Tgt::Class(sid(&c.class_id))),
        [R::Enumerated { class, type_id, value }] => {
            let (c, t, v) = (sid(&class.class_id), sid(type_id), sid(value));
            match (c.as_str(), t.as_str()) {
                ("Lyr", "Ordn") => Some(Tgt::Layer(match v.as_str() {
                    "Trgt" => LayerRef::Target,
                    "Frwr" => LayerRef::Above,
                    "Bckw" => LayerRef::Below,
                    "Frnt" => LayerRef::Top,
                    "Back" => LayerRef::Bottom,
                    "Prvs" => LayerRef::Previous,
                    "Nxt" => LayerRef::Next,
                    _ => return None,
                })),
                ("Chnl", "Ordn") if v == "Trgt" => Some(Tgt::Chan(ChanRef::Target)),
                ("Chnl", "Chnl") => Some(Tgt::Chan(match v.as_str() {
                    "RGB" | "Cmps" | "Gry" | "CMYK" | "Lab" => ChanRef::Composite,
                    "Msk" => ChanRef::Mask,
                    "Trsp" => ChanRef::Transparency,
                    "Rd" | "Grn" | "Bl" | "Cyn" | "Mgnt" | "Ylw" | "Blck" => ChanRef::Color(v),
                    "filterMask" => ChanRef::FilterMask,
                    _ => ChanRef::Other,
                })),
                ("AdjL", "Ordn") if v == "Trgt" => Some(Tgt::Adjustment),
                ("contentLayer", "Ordn") if v == "Trgt" => Some(Tgt::FillLayer),
                _ => None,
            }
        }
        [R::Name { class, name }] => match sid(&class.class_id).as_str() {
            "Lyr" => Some(Tgt::Layer(LayerRef::Name(name.to_string_lossy()))),
            "Chnl" => Some(Tgt::Chan(ChanRef::Named(name.to_string_lossy()))),
            _ => None,
        },
        [R::Index { class, index }] if sid(&class.class_id) == "Lyr" => Some(Tgt::Layer(LayerRef::Index(*index))),
        [R::Property { class, key }] => match (sid(&class.class_id).as_str(), sid(key).as_str()) {
            ("Chnl", "fsel") => Some(Tgt::Selection),
            ("Clr", "FrgC") => Some(Tgt::Foreground),
            ("Clr", "BckC") => Some(Tgt::Background),
            ("Lyr", "Bckg") => Some(Tgt::BackgroundLayer),
            _ => None,
        },
        [R::Property { class: pc, key }, R::Enumerated { class, type_id, value }]
            if sid(&pc.class_id) == "Prpr" && sid(key) == "Lefx" && sid(&class.class_id) == "Lyr" && sid(type_id) == "Ordn" && sid(value) == "Trgt" =>
        {
            Some(Tgt::Effects)
        }
        [R::Name { class: a, name: an }, R::Name { class: s, name: sn }] if sid(&a.class_id) == "Actn" && sid(&s.class_id) == "ASet" => {
            Some(Tgt::Action(photocraft_psd::atn::zstring(&an.to_string_lossy()), photocraft_psd::atn::zstring(&sn.to_string_lossy())))
        }
        _ => None,
    }
}

fn target_of(v: &D) -> Option<Tgt> {
    match v {
        D::Reference(items) => parse_items(items),
        // `Show` / `Hide` carry their one layer in a list.
        D::List(l) => match l.as_slice() {
            [one] => target_of(one),
            _ => None,
        },
        _ => None,
    }
}

fn tgt(d: &Descriptor, k: &str) -> Option<Tgt> {
    target_of(d.at(k)?)
}

// ---------------------------------------------------------------------------------------------
// Colors and blend modes

fn rgb_of(c: &Descriptor) -> Option<[f64; 3]> {
    let cls = sid(&c.class_id);
    let ch = |k: &str| num(c, k);
    let to1 = |v: f64| (v / 255.0).clamp(0.0, 1.0);
    match cls.as_str() {
        "RGBC" => Some([to1(ch("Rd")?), to1(ch("Grn")?), to1(ch("Bl")?)]),
        "HSBC" => {
            let (h, s, b) = (ch("H")?.rem_euclid(360.0), (ch("Strt")? / 100.0).clamp(0.0, 1.0), (ch("Brgh")? / 100.0).clamp(0.0, 1.0));
            let (c1, hp) = (b * s, h / 60.0);
            let x = c1 * (1.0 - (hp % 2.0 - 1.0).abs());
            let (r, g, bl) = match hp as u32 {
                0 => (c1, x, 0.0),
                1 => (x, c1, 0.0),
                2 => (0.0, c1, x),
                3 => (0.0, x, c1),
                4 => (x, 0.0, c1),
                _ => (c1, 0.0, x),
            };
            let m = b - c1;
            Some([r + m, g + m, bl + m])
        }
        "CMYC" => {
            let p = |k: &str| ch(k).map(|v| (v / 100.0).clamp(0.0, 1.0) as f32);
            let rgb = photocraft_color::convert::cmyk_to_rgb([p("Cyn")?, p("Mgnt")?, p("Ylw")?, p("Blck")?]);
            Some([f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2])])
        }
        _ => None,
    }
}

fn hex(c: [f64; 3]) -> String {
    let b = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

/// A `BlnM` enum as the label PhotoCraft's blend parser reads (`"Linear Dodge (Add)"`).
fn blend_label(d: &Descriptor, k: &str) -> Option<String> {
    match d.at(k)? {
        D::Enumerated { value, .. } => photocraft_io::effects_map::blend_from_id(value.as_bytes()).map(|m| m.label().to_string()),
        _ => None,
    }
}

fn label_name(v: &str) -> Option<&'static str> {
    Some(match v {
        "None" => "none",
        "Rd" => "red",
        "Orng" => "orange",
        "Ylw" => "yellow",
        "Grn" => "green",
        "Bl" => "blue",
        "Vlt" => "violet",
        "Gry" => "gray",
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------
// Adjustments

/// The channel key of a levels / curves entry: `None` = the composite (or the targeted channel).
fn adj_channel(e: &Descriptor) -> Option<Option<&'static str>> {
    let Some(D::Reference(items)) = e.at("Chnl") else { return Some(None) };
    match parse_items(items)? {
        Tgt::Chan(ChanRef::Composite | ChanRef::Target) => Some(None),
        Tgt::Chan(ChanRef::Color(c)) => Some(Some(match c.as_str() {
            "Rd" => "red",
            "Grn" => "green",
            "Bl" => "blue",
            _ => return None,
        })),
        _ => None,
    }
}

fn pair(d: &Descriptor, k: &str) -> Option<[f64; 2]> {
    match list(d, k)? {
        [a, b] => Some([number(a)?, number(b)?]),
        _ => None,
    }
}

fn levels_params(d: &Descriptor) -> Option<Value> {
    let mut out = serde_json::Map::new();
    for e in list(d, "Adjs")? {
        let e = as_obj(e)?;
        if !only_keys(e, &["Chnl", "Inpt", "Otpt", "Gmm"]) {
            return None;
        }
        let mut p = serde_json::Map::new();
        if e.at("Inpt").is_some() {
            let [b, w] = pair(e, "Inpt")?;
            p.insert("inBlack".into(), json!(b));
            p.insert("inWhite".into(), json!(w));
        }
        if e.at("Otpt").is_some() {
            let [b, w] = pair(e, "Otpt")?;
            p.insert("outBlack".into(), json!(b));
            p.insert("outWhite".into(), json!(w));
        }
        if let Some(g) = e.at("Gmm") {
            p.insert("gamma".into(), json!(number(g)?));
        }
        match adj_channel(e)? {
            None => out.extend(p),
            Some(k) => {
                out.insert(k.into(), Value::Object(p));
            }
        }
    }
    Some(Value::Object(out))
}

fn curves_params(d: &Descriptor) -> Option<Value> {
    let mut out = serde_json::Map::new();
    for e in list(d, "Adjs")? {
        let e = as_obj(e)?;
        if !only_keys(e, &["Chnl", "Crv"]) {
            return None;
        }
        let mut pts = Vec::new();
        for p in list(e, "Crv")? {
            let p = as_obj(p)?;
            pts.push(json!([num(p, "Hrzn")?, num(p, "Vrtc")?]));
        }
        match adj_channel(e)? {
            None => {
                out.insert("points".into(), Value::Array(pts));
            }
            Some(k) => {
                out.insert(k.into(), Value::Array(pts));
            }
        }
    }
    Some(Value::Object(out))
}

fn hue_params(d: &Descriptor) -> Option<Value> {
    if !only_keys(d, &["presetKind", "Clrz", "Adjs"]) {
        return None;
    }
    let [one] = list(d, "Adjs")? else { return None };
    let e = as_obj(one)?;
    if !only_keys(e, &["H", "Strt", "Lght"]) {
        return None;
    }
    Some(json!({
        "hue": num(e, "H").unwrap_or(0.0),
        "saturation": num(e, "Strt").unwrap_or(0.0),
        "lightness": num(e, "Lght").unwrap_or(0.0),
        "colorize": flag(d, "Clrz").unwrap_or(false),
    }))
}

fn tone(d: &Descriptor, k: &str) -> Option<Value> {
    match list(d, k)? {
        [a, b, c] => Some(json!([number(a)?, number(b)?, number(c)?])),
        _ => None,
    }
}

fn balance_params(d: &Descriptor) -> Option<Value> {
    if !only_keys(d, &["ShdL", "MdtL", "HghL", "PrsL", "presetKind"]) {
        return None;
    }
    Some(json!({
        "shadows": tone(d, "ShdL")?, "midtones": tone(d, "MdtL")?, "highlights": tone(d, "HghL")?,
        "preserveLuminosity": flag(d, "PrsL").unwrap_or(true),
    }))
}

fn mixer_params(d: &Descriptor) -> Option<Value> {
    if !only_keys(d, &["Mnch", "Gry", "presetKind"]) || flag(d, "Mnch") != Some(true) {
        return None;
    }
    let g = obj(d, "Gry")?;
    Some(json!({"monochrome": true, "gray": [num(g, "Rd")?, num(g, "Grn")?, num(g, "Bl")?, num(g, "Cnst").unwrap_or(0.0)]}))
}

fn gradient_params(d: &Descriptor) -> Option<Value> {
    let g = obj(d, "Grad")?;
    if en(g, "GrdF").as_deref() != Some("CstS") {
        return None;
    }
    // Opacity stops other than fully opaque would need a transparency-aware gradient map.
    for t in list(g, "Trns")? {
        if percent(as_obj(t)?, "Opct")? < 99.9 {
            return None;
        }
    }
    let interval = num(g, "Intr").filter(|v| *v > 0.0).unwrap_or(4096.0);
    let mut stops = Vec::new();
    for c in list(g, "Clrs")? {
        let c = as_obj(c)?;
        if en(c, "Type").as_deref() != Some("UsrS") {
            return None;
        }
        stops.push(json!([(num(c, "Lctn")? / interval).clamp(0.0, 1.0), hex(rgb_of(obj(c, "Clr")?)?)]));
    }
    Some(json!({"stops": stops, "reverse": flag(d, "Rvrs").unwrap_or(false), "dither": flag(d, "Dthr").unwrap_or(false)}))
}

/// `(engine kind, params)` of an adjustment descriptor (`Lvls`, `Crvs`, `HStr`, `ClrB`, `GdMp`);
/// a descriptor with no `Adjs` is the kind's defaults.
fn adjustment_of(d: &Descriptor) -> Option<(&'static str, Value)> {
    let has_adjs = d.at("Adjs").is_some();
    match sid(&d.class_id).as_str() {
        "Lvls" => Some(("levels", if has_adjs { levels_params(d)? } else { json!({}) })),
        "Crvs" => Some(("curves", if has_adjs { curves_params(d)? } else { json!({}) })),
        "HStr" => Some(("hueSaturation", if has_adjs { hue_params(d)? } else { json!({}) })),
        "ClrB" => Some(("colorBalance", if d.at("ShdL").is_some() { balance_params(d)? } else { json!({}) })),
        "GdMp" => Some(("gradientMap", gradient_params(d)?)),
        "Invr" => Some(("invert", json!({}))),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Events

/// A `Select` of a smart object's filter mask. PhotoCraft's filter mask can't be targeted (filters and
/// adjustments run on pixels, a layer mask or an alpha channel), so [`super::atn_map::map_action`] reads
/// the select as "what follows edits the filter mask" and drops those edits until the next layer or
/// channel select (see the GLASS actions: Clouds, Gaussian Blur and Levels on the mask).
pub(super) fn selects_filter_mask(step: &AtnStep) -> bool {
    let is_select = matches!(step.event.trim(), "select" | "slct");
    is_select && step.descriptor.as_ref().and_then(|d| tgt(d, "null")) == Some(Tgt::Chan(ChanRef::FilterMask))
}

/// Map one step the interpreter knows the event of. `None` means the event is not one of its
/// own; `Some(Mapped::Unsupported)` means it is, but this descriptor shape is not understood.
pub fn map(step: &AtnStep) -> Option<Mapped> {
    let d = step.descriptor.as_ref();
    let ev = step.event.trim();
    let f: fn(&Descriptor) -> Option<Mapped> = match ev {
        "select" | "slct" => select,
        "set" | "setd" => set,
        "make" | "Mk" => make,
        "duplicate" | "Dplc" => duplicate,
        "move" | "Mv" => move_layer,
        "delete" | "Dlt" => delete,
        "show" | "Shw" => |d| show_hide(d, true),
        "hide" | "Hd" => |d| show_hide(d, false),
        "transform" | "Trnf" => transform,
        "fill" | "Fl" => fill,
        "add" | "Add" => |d| selection_arith(d, "add"),
        "subtract" | "Sbtr" => |d| selection_arith(d, "subtract"),
        "convertMode" | "CnvM" => convert_mode,
        "canvasSize" | "CnvS" => canvas_size,
        "levels" | "Lvls" => |d| adjust(d, "levels"),
        "curves" | "Crvs" => |d| adjust(d, "curves"),
        "hueSaturation" | "HStr" => |d| adjust(d, "hueSaturation"),
        "colorBalance" | "ClrB" => |d| adjust(d, "colorBalance"),
        "channelMixer" | "ChnM" => |d| adjust(d, "channelMixer"),
        "crystallize" | "Crst" => crystallize,
        "pointillize" | "Pntl" => pointillize,
        "ripple" | "Rppl" => ripple,
        "plaster" | "Plst" => plaster,
        "GEfc" => filter_gallery,
        "blurbTransform" => blur_gallery,
        "paste" | "past" => paste,
        "stop" | "Stop" => stop,
        "play" | "Ply" => play,
        "mergeLayersNew" => |_| run("layer.mergeLayers", json!({})),
        _ => return None,
    };
    Some(
        match d {
            Some(d) => f(d),
            // A step with no descriptor: only `Paste` and `Merge Layers` mean something without one.
            None => f(&Descriptor::new("null")),
        }
        .unwrap_or(Mapped::Unsupported),
    )
}

/// `selectionModifier` of a Select step as the layers panel's click mode.
fn click_mode(d: &Descriptor) -> Option<&'static str> {
    match en(d, "selectionModifier").as_deref() {
        None => Some("replace"),
        Some("addToSelection") => Some("add"),
        Some("addToSelectionContinuous") => Some("range"),
        _ => None,
    }
}

fn select(d: &Descriptor) -> Option<Mapped> {
    match tgt(d, "null")? {
        Tgt::Layer(r) => {
            let mode = click_mode(d)?;
            let (pick, name) = match r {
                LayerRef::Above => ("above", None),
                LayerRef::Below => ("below", None),
                LayerRef::Top => ("top", None),
                LayerRef::Bottom => ("bottom", None),
                LayerRef::Name(n) => ("name", Some(n)),
                LayerRef::Target if mode == "replace" => return Some(Mapped::Skip),
                _ => return None,
            };
            op(json!({"op": "selectLayer", "pick": pick, "name": name, "mode": mode}))
        }
        Tgt::Chan(c) => {
            let channel = match c {
                ChanRef::Composite => json!("composite"),
                ChanRef::Mask => json!("mask"),
                ChanRef::Named(n) => json!({"name": n}),
                // Selecting the channel that is already targeted changes nothing.
                ChanRef::Target => return Some(Mapped::Skip),
                _ => return None,
            };
            op(json!({"op": "targetChannel", "channel": channel}))
        }
        _ => None,
    }
}

fn set(d: &Descriptor) -> Option<Mapped> {
    let t = d.at("T")?;
    match tgt(d, "null")? {
        Tgt::Selection => match t {
            D::Enumerated { value, .. } if sid(value) == "None" => op(json!({"op": "deselect"})),
            D::Enumerated { value, .. } if sid(value) == "Al" => run("select.all", json!({})),
            D::Reference(_) => {
                let channel = match target_of(t)? {
                    Tgt::Chan(ChanRef::Transparency) => json!("transparency"),
                    Tgt::Chan(ChanRef::Mask) => json!("mask"),
                    Tgt::Chan(ChanRef::Named(n)) => json!({"name": n}),
                    Tgt::Chan(ChanRef::Target) => json!("target"),
                    _ => return None,
                };
                op(json!({"op": "loadSelection", "channel": channel, "operation": "new"}))
            }
            D::Descriptor(r) if sid(&r.class_id) == "Rctn" => {
                let side = |k: &str| -> Option<(f64, String)> { Some((num(r, k)?, unit(r.at(k)?)?)) };
                let (top, left, bottom, right) = (side("Top")?, side("Left")?, side("Btom")?, side("Rght")?);
                let u = top.1.clone();
                if ![&left.1, &bottom.1, &right.1].iter().all(|x| **x == u) || !(u == "#Prc" || u == "#Pxl") {
                    return None;
                }
                op(json!({"op": "selectRect", "top": top.0, "left": left.0, "bottom": bottom.0, "right": right.0, "percent": u == "#Prc"}))
            }
            _ => None,
        },
        Tgt::Foreground | Tgt::Background => {
            let key = if tgt(d, "null")? == Tgt::Foreground { "foreground" } else { "background" };
            run("tools.setColors", json!({ key: hex(rgb_of(as_obj(t)?)?) }))
        }
        Tgt::Layer(LayerRef::Target) => set_layer(as_obj(t)?),
        // `Set Background` to a layer "Layer 0" (100%, Normal) is Layer From Background.
        Tgt::BackgroundLayer => {
            let t = as_obj(t)?;
            let plain = only_keys(t, &["Nm", "Opct", "Md"])
                && (t.at("Nm").is_none() || text(t, "Nm").as_deref() == Some("Layer 0"))
                && (t.at("Opct").is_none() || percent(t, "Opct") == Some(100.0))
                && (t.at("Md").is_none() || en(t, "Md").is_some_and(|m| m == "normal" || m == "Nrml"));
            if !plain {
                return None;
            }
            run("layer.new.layerFromBackground", json!({}))
        }
        Tgt::Effects => {
            let (master, effects) = photocraft_io::effects_map::effects_from_descriptor(as_obj(t)?);
            if !master {
                return None;
            }
            let mut out = Vec::new();
            for e in &effects {
                out.push(json!({"kind": crate::layer_style::kind_of(e), "fx": serde_json::to_value(e).ok()?}));
            }
            op(json!({"op": "layerStyle", "effects": out}))
        }
        Tgt::Adjustment => {
            let (kind, params) = adjustment_of(as_obj(t)?)?;
            op(json!({"op": "setAdjustment", "kind": kind, "params": params}))
        }
        Tgt::FillLayer => {
            let t = as_obj(t)?;
            if sid(&t.class_id) != "solidColorLayer" || !only_keys(t, &["Clr"]) {
                return None;
            }
            op(json!({"op": "setFillColor", "color": hex(rgb_of(obj(t, "Clr")?)?)}))
        }
        _ => None,
    }
}

/// `set` on the target layer: name, opacity, fill, blend mode, mask on / off, color label, locks
/// and Blend If.
fn set_layer(t: &Descriptor) -> Option<Mapped> {
    if !only_keys(t, &["Nm", "Opct", "fillOpacity", "Md", "Usrs", "Clr", "layerLocking", "Blnd"]) || t.items.is_empty() {
        return None;
    }
    let mut p = serde_json::Map::new();
    p.insert("op".into(), json!("setLayer"));
    if t.at("Nm").is_some() {
        p.insert("name".into(), json!(text(t, "Nm")?));
    }
    if t.at("Opct").is_some() {
        p.insert("opacity".into(), json!(percent(t, "Opct")? / 100.0));
    }
    if t.at("fillOpacity").is_some() {
        p.insert("fill".into(), json!(percent(t, "fillOpacity")? / 100.0));
    }
    if t.at("Md").is_some() {
        p.insert("blend".into(), json!(blend_label(t, "Md")?));
    }
    if t.at("Usrs").is_some() {
        p.insert("maskEnabled".into(), json!(flag(t, "Usrs")?));
    }
    if t.at("Clr").is_some() {
        p.insert("label".into(), json!(label_name(&en(t, "Clr")?)?));
    }
    if let Some(l) = obj(t, "layerLocking") {
        let mut locks = serde_json::Map::new();
        for (k, v) in &l.items {
            let key = match sid(k).as_str() {
                "protectAll" => "all",
                "protectTransparency" => "transparency",
                "protectComposite" => "pixels",
                "protectPosition" => "position",
                "protectArtboard" => "artboard",
                _ => return None,
            };
            match v {
                D::Boolean(b) => locks.insert(key.into(), json!(b)),
                _ => return None,
            };
        }
        p.insert("locks".into(), Value::Object(locks));
    }
    if t.at("Blnd").is_some() {
        let mut entries = Vec::new();
        for b in list(t, "Blnd")? {
            let b = as_obj(b)?;
            let Some(D::Reference(items)) = b.at("Chnl") else { return None };
            let channel = match parse_items(items)? {
                Tgt::Chan(ChanRef::Composite) => "gray",
                Tgt::Chan(ChanRef::Color(c)) => match c.as_str() {
                    "Rd" => "red",
                    "Grn" => "green",
                    "Bl" => "blue",
                    _ => return None,
                },
                _ => return None,
            };
            let four = |keys: [&str; 4]| -> Option<Value> { Some(json!([num(b, keys[0])?, num(b, keys[1])?, num(b, keys[2])?, num(b, keys[3])?])) };
            entries.push(json!({
                "channel": channel,
                "thisLayer": four(["SrcB", "Srcl", "SrcW", "Srcm"])?,
                "underlying": four(["DstB", "Dstl", "DstW", "Dstt"])?,
            }));
        }
        p.insert("blendIf".into(), Value::Array(entries));
    }
    op(Value::Object(p))
}

fn make(d: &Descriptor) -> Option<Mapped> {
    // `Mk` carries what to make in `null` (a class reference) with `Usng` the new object's
    // properties, or in `Nw` (the new object itself).
    let made = d.at("Nw");
    let class = match tgt(d, "null") {
        Some(Tgt::Class(c)) => c,
        Some(_) => return None,
        None => match made {
            Some(D::Descriptor(x)) => sid(&x.class_id),
            Some(D::Class(c)) => sid(&c.class_id),
            _ => return None,
        },
    };
    let props: Option<&Descriptor> = obj(d, "Usng").or_else(|| obj(d, "Nw"));
    match class.as_str() {
        "SnpS" => Some(Mapped::Skip),
        "Lyr" => {
            if !only_keys(d, &["null", "Usng", "LyrI"]) || props.is_some_and(|p| !only_keys(p, &["Nm"])) {
                return None;
            }
            op(json!({"op": "newLayer", "name": props.and_then(|p| text(p, "Nm"))}))
        }
        "contentLayer" => {
            let t = obj(props?, "Type")?;
            if sid(&t.class_id) != "solidColorLayer" || !only_keys(props?, &["Type"]) || !only_keys(t, &["Clr"]) {
                return None;
            }
            op(json!({"op": "newFill", "color": hex(rgb_of(obj(t, "Clr")?)?)}))
        }
        "AdjL" => {
            let p = props?;
            if !only_keys(p, &["Nm", "Clr", "Grup", "Opct", "Type"]) {
                return None;
            }
            let (kind, params) = adjustment_of(obj(p, "Type")?)?;
            let label = match en(p, "Clr") {
                Some(c) => Some(label_name(&c)?),
                None => None,
            };
            op(json!({
                "op": "newAdjustment", "kind": kind, "params": params, "name": text(p, "Nm"), "label": label,
                "clip": flag(p, "Grup").unwrap_or(false), "opacity": percent(p, "Opct").map(|v| v / 100.0),
            }))
        }
        "layerSection" => {
            if !matches!(tgt(d, "From"), None | Some(Tgt::Layer(LayerRef::Target))) {
                return None;
            }
            let name = text(d, "Nm").or_else(|| props.and_then(|p| text(p, "Nm")));
            op(json!({"op": "group", "name": name}))
        }
        "Chnl" => {
            // A layer mask: `Mk Nw: class Chnl At: ref(Msk) Usng: UsrM.*`.
            if matches!(d.at("At"), Some(D::Reference(items)) if parse_items(items) == Some(Tgt::Chan(ChanRef::Mask))) {
                let using = match en(d, "Usng")?.as_str() {
                    "RvlA" => "revealAll",
                    "HdAl" => "hideAll",
                    "RvlS" => "revealSelection",
                    "HdSl" => "hideSelection",
                    "Trns" => "transparency",
                    _ => return None,
                };
                return op(json!({"op": "newMask", "using": using}));
            }
            // A new alpha channel: `Mk Nw: obj Chnl {Nm, ClrI, Clr, Opct}`.
            let c = props?;
            if !only_keys(c, &["Nm", "ClrI", "Clr", "Opct"]) {
                return None;
            }
            let indicates = match en(c, "ClrI").as_deref() {
                Some("MskA") | None => "masked",
                Some("MskS") => "selected",
                _ => return None,
            };
            op(json!({
                "op": "newChannel", "name": text(c, "Nm"), "indicates": indicates,
                "color": obj(c, "Clr").and_then(rgb_of).map(hex), "opacity": num(c, "Opct"),
            }))
        }
        _ => None,
    }
}

fn duplicate(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["null", "Nm", "Vrsn", "Idnt", "Vrsn"]) {
        return None;
    }
    match tgt(d, "null")? {
        Tgt::Layer(LayerRef::Target) => op(json!({"op": "duplicate", "name": text(d, "Nm")})),
        Tgt::Selection => op(json!({"op": "saveSelection", "name": text(d, "Nm")?})),
        Tgt::Chan(ChanRef::Target) => op(json!({"op": "duplicateChannel", "name": text(d, "Nm")})),
        _ => None,
    }
}

fn move_layer(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["null", "T", "Adjs", "Vrsn"]) || d.at("Adjs").is_some_and(|a| !matches!(a, D::Boolean(false))) {
        return None;
    }
    if tgt(d, "null")? != Tgt::Layer(LayerRef::Target) {
        return None;
    }
    match tgt(d, "T")? {
        Tgt::Layer(LayerRef::Previous) => run("layer.arrange.sendBackward", json!({})),
        Tgt::Layer(LayerRef::Next) => run("layer.arrange.bringForward", json!({})),
        // Index 0 is the bottom of the stack; other positions are not read.
        Tgt::Layer(LayerRef::Index(0)) => run("layer.arrange.sendToBack", json!({})),
        _ => None,
    }
}

fn delete(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["null", "LyrI"]) {
        return None;
    }
    match tgt(d, "null")? {
        Tgt::Layer(LayerRef::Target) => run("layer.delete", json!({})),
        Tgt::Chan(ChanRef::Named(n)) => op(json!({"op": "deleteChannel", "name": n})),
        _ => None,
    }
}

fn show_hide(d: &Descriptor, show: bool) -> Option<Mapped> {
    if !only_keys(d, &["null", "TglO"]) || tgt(d, "null")? != Tgt::Layer(LayerRef::Target) {
        return None;
    }
    match (show, flag(d, "TglO")) {
        (true, Some(true)) => run("layer.showOnly", json!({})),
        (true, None | Some(false)) => run("layer.showLayers", json!({})),
        (false, None | Some(false)) => run("layer.hideLayers", json!({})),
        _ => None,
    }
}

fn transform(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["null", "FTcs", "Ofst", "Pstn", "Rltv", "Wdth", "Hght", "Usng", "Intr", "Angl", "Skew"]) {
        return None;
    }
    if !matches!(tgt(d, "null")?, Tgt::Layer(LayerRef::Target)) {
        return None;
    }
    let interp = match en(d, "Intr").as_deref() {
        None | Some("Bcbc") => "bicubic",
        Some("Blnr") => "bilinear",
        Some("Nrst") => "nearest",
        _ => return None,
    };
    // Where the frame is anchored (`QCSt`: average = center, 0-3 corners, 4-7 sides).
    let pivot = match en(d, "FTcs").as_deref() {
        None | Some("Qcsa") => "center",
        Some("Qcs0") => "topLeft",
        Some("Qcs1") => "topRight",
        Some("Qcs2") => "bottomRight",
        Some("Qcs3") => "bottomLeft",
        Some("Qcs4") => "top",
        Some("Qcs5") => "right",
        Some("Qcs6") => "bottom",
        Some("Qcs7") => "left",
        _ => return None,
    };
    let (mut dx, mut dy) = (0.0, 0.0);
    // The recorded offset: how far the frame moved, in pixels.
    for key in ["Ofst", "Pstn"] {
        let Some(o) = obj(d, key) else { continue };
        if key == "Pstn" && flag(d, "Rltv") != Some(true) {
            return None;
        }
        let part = |k: &str| -> Option<f64> {
            let v = o.at(k)?;
            match unit(v).as_deref() {
                Some("#Pxl") => number(v),
                Some(_) => number(v).filter(|x| *x == 0.0),
                None => None,
            }
        };
        dx += part("Hrzn")?;
        dy += part("Vrtc")?;
    }
    // The reference point offset (`Usng`) in a few hundredths of the frame: a rounding of where
    // the pivot was dragged; larger offsets move the pivot visibly and are not read.
    if let Some(u) = obj(d, "Usng")
        && (percent(u, "Hrzn")?.abs() > 1.0 || percent(u, "Vrtc")?.abs() > 1.0)
    {
        return None;
    }
    let scale = |k: &str| -> Option<f64> { if d.at(k).is_some() { percent(d, k).map(|v| v / 100.0) } else { Some(1.0) } };
    let (sx, sy) = (scale("Wdth")?, scale("Hght")?);
    if sx == 0.0 || sy == 0.0 {
        return None;
    }
    // Rotation (`Angl`, degrees, clockwise) and skew (`Skew`, a point of horizontal / vertical angles).
    let degrees = |v: &D, limit: f64| -> Option<f64> { (unit(v).as_deref() == Some("#Ang")).then(|| number(v)).flatten().filter(|a| a.abs() <= limit) };
    let angle = match d.at("Angl") {
        Some(v) => degrees(v, 360.0)?,
        None => 0.0,
    };
    let (skew_h, skew_v) = match obj(d, "Skew") {
        Some(k) => (degrees(k.at("Hrzn")?, 85.0)?, degrees(k.at("Vrtc")?, 85.0)?),
        None if d.at("Skew").is_some() => return None,
        None => (0.0, 0.0),
    };
    op(json!({
        "op": "transform", "dx": dx, "dy": dy, "sx": sx, "sy": sy, "pivot": pivot, "interpolation": interp,
        "angle": angle, "skewH": skew_h, "skewV": skew_v,
    }))
}

fn fill(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["Usng", "Opct", "Md", "PrsT"]) {
        return None;
    }
    let contents = match en(d, "Usng")?.as_str() {
        "FrgC" => "foreground",
        "BckC" => "background",
        "Blck" => "black",
        "Gry" => "gray",
        "Wht" => "white",
        _ => return None,
    };
    let mut p = json!({"contents": contents, "opacity": percent(d, "Opct").unwrap_or(100.0)});
    if d.at("Md").is_some() {
        p["mode"] = json!(blend_label(d, "Md")?);
    }
    if let Some(keep) = flag(d, "PrsT") {
        p["preserveTransparency"] = json!(keep);
    }
    run("edit.fill", p)
}

fn selection_arith(d: &Descriptor, operation: &str) -> Option<Mapped> {
    // `Add null: ref(channel) T: ref(selection)` / `Subtract null: ref(channel) From: ref(selection)`.
    let to = if operation == "add" { "T" } else { "From" };
    if !only_keys(d, &["null", to]) || tgt(d, to)? != Tgt::Selection {
        return None;
    }
    let channel = match tgt(d, "null")? {
        Tgt::Chan(ChanRef::Transparency) => json!("transparency"),
        Tgt::Chan(ChanRef::Mask) => json!("mask"),
        Tgt::Chan(ChanRef::Named(n)) => json!({"name": n}),
        _ => return None,
    };
    op(json!({"op": "loadSelection", "channel": channel, "operation": operation}))
}

fn convert_mode(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["T"]) {
        return None;
    }
    let mode = match class_of(d, "T")?.as_str() {
        "RGBM" => "rgb",
        "Grys" => "grayscale",
        "CMYM" => "cmyk",
        "LbCM" => "lab",
        _ => return None,
    };
    op(json!({"op": "convertMode", "mode": mode}))
}

fn canvas_size(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["Wdth", "Hght", "Hrzn", "Vrtc", "Rltv"]) {
        return None;
    }
    let dim = |k: &str| -> Option<Value> {
        let v = d.at(k)?;
        match unit(v).as_deref() {
            Some("#Pxl") => Some(json!({"px": number(v)?})),
            Some("#Prc") => Some(json!({"percent": number(v)?})),
            _ => None,
        }
    };
    let h = match en(d, "Hrzn").as_deref() {
        None | Some("Cntr") => "",
        Some("Left") => "Left",
        Some("Rght") => "Right",
        _ => return None,
    };
    let v = match en(d, "Vrtc").as_deref() {
        None | Some("Cntr") => "",
        Some("Top") => "top",
        Some("Btom") => "bottom",
        _ => return None,
    };
    let anchor = match (v, h) {
        ("", "") => "center".to_string(),
        ("", h) => h.to_lowercase(),
        (v, "") => v.to_string(),
        (v, h) => format!("{v}{h}"),
    };
    op(json!({"op": "canvasSize", "width": dim("Wdth")?, "height": dim("Hght")?, "relative": flag(d, "Rltv").unwrap_or(false), "anchor": anchor}))
}

fn adjust(d: &Descriptor, kind: &str) -> Option<Mapped> {
    let (id, params) = match kind {
        "levels" => ("image.adjustments.levels", levels_params(d)?),
        "curves" => ("image.adjustments.curves", curves_params(d)?),
        "hueSaturation" => ("image.adjustments.hueSaturation", hue_params(d)?),
        "colorBalance" => ("image.adjustments.colorBalance", balance_params(d)?),
        "channelMixer" => ("image.adjustments.channelMixer", mixer_params(d)?),
        _ => return None,
    };
    if !only_keys(d, &["presetKind", "Adjs", "Clrz", "ShdL", "MdtL", "HghL", "PrsL", "Mnch", "Gry"]) {
        return None;
    }
    run(id, params)
}

fn crystallize(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["ClSz"]) {
        return None;
    }
    run("filter.pixelate.crystallize", json!({"cellSize": num(d, "ClSz")?}))
}

fn pointillize(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["ClSz", "FlRs"]) {
        return None;
    }
    let seed = num(d, "FlRs").unwrap_or(0.0).clamp(0.0, f64::from(u32::MAX)) as u32;
    run("filter.pixelate.pointillize", json!({"cellSize": num(d, "ClSz")?, "seed": seed}))
}

fn ripple(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["Amnt", "RplS"]) {
        return None;
    }
    let size = match en(d, "RplS")?.as_str() {
        "Sml" => "small",
        "Mdm" => "medium",
        "Lrg" => "large",
        _ => return None,
    };
    run("filter.distort.ripple", json!({"amount": num(d, "Amnt")?, "size": size}))
}

fn plaster(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["ImgB", "Smth", "LghP"]) {
        return None;
    }
    let light = match en(d, "LghP")?.as_str() {
        "LPTp" => "top",
        "LPTR" => "topRight",
        "LPRg" => "right",
        "LPBR" => "bottomRight",
        "LPBt" => "bottom",
        "LPBL" => "bottomLeft",
        "LPLf" => "left",
        "LPTL" => "topLeft",
        _ => return None,
    };
    run("filter.gallery.plaster", json!({"imageBalance": num(d, "ImgB")?, "smoothness": num(d, "Smth")?, "light": light}))
}

/// Filter Gallery with one effect: only Glass (`GEft.Gls`) is read.
fn filter_gallery(d: &Descriptor) -> Option<Mapped> {
    if en(d, "GEfk")? != "Gls" || !only_keys(d, &["GEfk", "Dstr", "Smth", "TxtT", "Scln", "InvT"]) {
        return None;
    }
    let texture = match en(d, "TxtT")?.as_str() {
        "TxFr" => "frosted",
        "TxBl" => "blocks",
        "TxCn" => "canvas",
        "TxTL" => "tinyLens",
        _ => return None,
    };
    run(
        "filter.gallery.glass",
        json!({"distortion": num(d, "Dstr")?, "smoothness": num(d, "Smth")?, "texture": texture, "scaling": num(d, "Scln")?, "invert": flag(d, "InvT")?}),
    )
}

/// Blur Gallery with Field Blur pins (widget type 0), and its noise.
fn blur_gallery(d: &Descriptor) -> Option<Mapped> {
    let rect = obj(d, "referenceRect")?;
    let (w, h) = (num(rect, "Rght")? - num(rect, "Left")?, num(rect, "Btom")? - num(rect, "Top")?);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut pins = Vec::new();
    for wd in list(d, "blurbWidgetList")? {
        let wd = as_obj(wd)?;
        if num(wd, "blurbWidgetType")? != 0.0 {
            return None;
        }
        if flag(wd, "blurbWidgetEffectEnabled") == Some(false) {
            continue;
        }
        pins.push(json!({
            "x": ((num(wd, "blurbWidgetLocationX")? - num(rect, "Left")?) / w).clamp(0.0, 1.0),
            "y": ((num(wd, "blurbWidgetLocationY")? - num(rect, "Top")?) / h).clamp(0.0, 1.0),
            "blur": num(wd, "blurbGeneralBlurAmount")?.clamp(0.0, 500.0),
        }));
    }
    if pins.is_empty() {
        return None;
    }
    let grain = match obj(d, "Nose") {
        Some(n) => Some(json!({
            "amount": percent(n, "Amnt")?, "size": percent(n, "Sz")?, "roughness": percent(n, "roughness")?,
            "seed": num(n, "RndS").unwrap_or(0.0).clamp(0.0, f64::from(u32::MAX)) as u32,
        })),
        None => None,
    };
    op(json!({"op": "blurGallery", "pins": pins, "grain": grain}))
}

fn paste(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["AntA", "As", "inPlace"]) {
        return None;
    }
    if d.at("As").is_some() && class_of(d, "As")? != "Pxel" {
        return None;
    }
    if flag(d, "inPlace") == Some(true) { run("edit.pasteSpecial.pasteInPlace", json!({})) } else { run("edit.paste", json!({})) }
}

/// `Stop` pauses an action with a message; one that carries on afterwards (`Cntn`) has no effect
/// on the document.
fn stop(d: &Descriptor) -> Option<Mapped> {
    (flag(d, "Cntn") == Some(true)).then_some(Mapped::Skip)
}

fn play(d: &Descriptor) -> Option<Mapped> {
    if !only_keys(d, &["null"]) {
        return None;
    }
    let Tgt::Action(action, set) = tgt(d, "null")? else { return None };
    op(json!({"op": "play", "action": action, "set": set}))
}

// ---------------------------------------------------------------------------------------------
// Playing an op

/// `actions.psStep`: play one interpreted step.
pub fn run_step(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p.get("op").and_then(Value::as_str).ok_or_else(|| bad("needs \"op\""))?;
    match name {
        "selectLayer" => select_layer(s, p),
        "newLayer" => {
            let mut q = json!({});
            if let Some(n) = p.get("name").and_then(Value::as_str) {
                q["name"] = json!(n);
            }
            s.execute("layer.new.layer", q)
        }
        "newFill" => {
            let r = s.execute("layer.newFillLayer.solidColor", json!({"color": p.get("color").cloned().unwrap_or(Value::Null)}))?;
            add_mask(s)?;
            Ok(r)
        }
        // Deselect with nothing selected is not an error in Photoshop.
        "deselect" => {
            if s.active().is_some_and(|d| d.doc.selection.is_some()) {
                s.execute("select.deselect", json!({}))?;
            }
            Ok(Value::Null)
        }
        "newAdjustment" => new_adjustment(s, p),
        "setAdjustment" => set_adjustment(s, p),
        "setFillColor" => set_fill_color(s, p),
        "group" => {
            let mut q = json!({});
            if let Some(n) = p.get("name").and_then(Value::as_str) {
                q["name"] = json!(n);
            }
            s.execute("layer.groupLayers", q)
        }
        "duplicate" => {
            let r = s.execute("layer.duplicate", json!({}))?;
            if let (Some(n), Some(id)) = (p.get("name").and_then(Value::as_str), r.get("layer").and_then(Value::as_u64)) {
                s.execute("layer.setProps", json!({"layer": id, "name": n}))?;
            }
            Ok(r)
        }
        "setLayer" => set_layer_props(s, p),
        "layerStyle" => s.execute("layer.layerStyle.replace", json!({"effects": p.get("effects").cloned().unwrap_or(Value::Null)})),
        "newMask" => new_mask(s, p),
        "targetChannel" => target_channel(s, p),
        "newChannel" => {
            let mut q = json!({"fill": "black"});
            for (from, to) in [("name", "name"), ("color", "color"), ("opacity", "opacity"), ("indicates", "indicates")] {
                if let Some(v) = p.get(from).filter(|v| !v.is_null()) {
                    q[to] = v.clone();
                }
            }
            s.execute("channel.new", q)
        }
        "deleteChannel" => s.execute("channel.delete", json!({"channel": p.get("name").cloned().unwrap_or(Value::Null)})),
        "duplicateChannel" => {
            let from = current_channel(s)?;
            let mut q = json!({"channel": from});
            if let Some(n) = p.get("name").and_then(Value::as_str) {
                q["name"] = json!(n);
            }
            s.execute("channel.duplicate", q)
        }
        "saveSelection" => s.execute("select.saveSelection", json!({"name": p.get("name").cloned().unwrap_or(Value::Null), "channel": "new"})),
        "loadSelection" => load_selection(s, p),
        "selectRect" => select_rect(s, p),
        "transform" => transform_op(s, p),
        "convertMode" => convert_mode_op(s, p),
        "canvasSize" => canvas_size_op(s, p),
        "blurGallery" => blur_gallery_op(s, p),
        "play" => play_op(s, p),
        other => Err(bad(format!("unknown op `{other}`"))),
    }
}

fn str_of<'a>(p: &'a Value, k: &str) -> Result<&'a str> {
    p.get(k).and_then(Value::as_str).ok_or_else(|| bad(format!("needs \"{k}\"")))
}

fn select_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let pick = str_of(p, "pick")?;
    let mode = p.get("mode").and_then(Value::as_str).unwrap_or("replace");
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let rows = crate::layer_nav_cmds::panel_rows(&st.doc);
    let here = st.active_layer.and_then(|a| crate::layer_nav_cmds::row_of(&st.doc, &rows, a));
    let none = |what: &str| EngineError::Other(format!("there is no layer {what}"));
    let id = match pick {
        // Photoshop's Select Forward / Backward Layer wraps around at the ends of the stack
        // (Wood Frame relies on it to reach the Background from the top layer).
        "above" => match here {
            Some(i) if i > 0 => rows.get(i - 1),
            Some(_) => rows.last(),
            None => None,
        }
        .copied()
        .ok_or_else(|| none("above"))?,
        "below" => match here {
            Some(i) if i + 1 < rows.len() => rows.get(i + 1),
            Some(_) => rows.first(),
            None => None,
        }
        .copied()
        .ok_or_else(|| none("below"))?,
        "top" => rows.first().copied().ok_or_else(|| none("at the top"))?,
        "bottom" => rows.last().copied().ok_or_else(|| none("at the bottom"))?,
        "name" => {
            let want = str_of(p, "name")?;
            // The topmost layer of that name (the walk runs bottom to top).
            st.doc
                .walk()
                .into_iter()
                .rev()
                .find(|(_, _, l)| l.name == want)
                .map(|(_, _, l)| l.id)
                .ok_or_else(|| EngineError::Other(format!("no layer named \"{want}\"")))?
        }
        other => return Err(bad(format!("unknown pick `{other}`"))),
    };
    s.execute("layer.select", json!({"layer": id.0, "mode": mode}))
}

/// Photoshop's fill and adjustment layers are made with a layer mask: the selection when there
/// is one (which it uses up), else a mask that reveals everything.
fn add_mask(s: &mut Session) -> Result<()> {
    if s.active().is_some_and(|d| d.doc.selection.is_some()) {
        s.execute("layer.layerMask.revealSelection", json!({}))?;
        s.execute("select.deselect", json!({}))?;
    } else {
        s.execute("layer.layerMask.revealAll", json!({}))?;
    }
    Ok(())
}

fn new_adjustment(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = str_of(p, "kind")?;
    if !kind.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(bad("bad adjustment kind"));
    }
    let params = p.get("params").cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let r = s.execute(&format!("layer.newAdjustmentLayer.{kind}"), params)?;
    let mut props = serde_json::Map::new();
    if let Some(id) = r.get("layer").and_then(Value::as_u64) {
        props.insert("layer".into(), json!(id));
    }
    if let Some(n) = p.get("name").and_then(Value::as_str) {
        props.insert("name".into(), json!(n));
    }
    if let Some(l) = p.get("label").and_then(Value::as_str) {
        props.insert("label".into(), json!(l));
    }
    if p.get("clip").and_then(Value::as_bool) == Some(true) {
        props.insert("clipped".into(), json!(true));
    }
    if let Some(o) = p.get("opacity").and_then(Value::as_f64) {
        props.insert("opacity".into(), json!(o));
    }
    if props.len() > 1 {
        s.execute("layer.setProps", Value::Object(props))?;
    }
    add_mask(s)?;
    Ok(r)
}

fn set_adjustment(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = str_of(p, "kind")?;
    let active = s.active().and_then(|d| d.active_layer.and_then(|id| d.doc.layer(id))).ok_or_else(|| EngineError::Other("no active layer".into()))?;
    let is = match &active.content {
        photocraft_doc::LayerContent::Adjustment(a) => a.label().to_lowercase().replace([' ', '/'], ""),
        _ => return Err(EngineError::Other("the active layer is not an adjustment layer".into())),
    };
    // The step names the kind it edits; refuse to edit another kind of adjustment with it.
    if !is.contains(&kind.to_lowercase()) {
        return Err(EngineError::Other(format!("the active layer is a {is} adjustment, not {kind}")));
    }
    s.execute("layer.setAdjustment", p.get("params").cloned().filter(Value::is_object).unwrap_or_else(|| json!({})))
}

fn set_fill_color(s: &mut Session, p: &Value) -> Result<Value> {
    let hex = str_of(p, "color")?;
    let rgb = crate::commands::color_param(&json!({"c": hex}), "c", [0.0, 0.0, 0.0, 1.0]);
    s.edit("Change Fill Color", |doc, active| {
        let id = (*active).ok_or_else(|| EngineError::Other("no active layer".into()))?;
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        match &mut l.content {
            photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Solid(c)) => *c = photocraft_color::Color::rgba(rgb[0], rgb[1], rgb[2], rgb[3]),
            _ => return Err(EngineError::Other("the active layer is not a solid color fill".into())),
        }
        l.fill_cache = None;
        Ok(())
    })?;
    Ok(Value::Null)
}

fn set_layer_props(s: &mut Session, p: &Value) -> Result<Value> {
    let mut props = serde_json::Map::new();
    for k in ["name", "opacity", "fill", "blend", "label", "locks"] {
        if let Some(v) = p.get(k) {
            props.insert(k.into(), v.clone());
        }
    }
    if !props.is_empty() {
        s.execute("layer.setProps", Value::Object(props))?;
    }
    if let Some(on) = p.get("maskEnabled").and_then(Value::as_bool) {
        s.execute("layer.layerMask.enabled", json!({"enabled": on}))?;
    }
    if let Some(b) = p.get("blendIf") {
        s.execute("layer.layerStyle.blendingOptions", json!({"blendIf": b}))?;
    }
    Ok(Value::Null)
}

fn new_mask(s: &mut Session, p: &Value) -> Result<Value> {
    let has_sel = s.active().is_some_and(|d| d.doc.selection.is_some());
    let id = match str_of(p, "using")? {
        "revealAll" => "layer.layerMask.revealAll",
        "hideAll" => "layer.layerMask.hideAll",
        // With nothing selected "reveal selection" is "reveal all" and "hide selection" hides all.
        "revealSelection" if has_sel => "layer.layerMask.revealSelection",
        "revealSelection" => "layer.layerMask.revealAll",
        "hideSelection" if has_sel => "layer.layerMask.hideSelection",
        "hideSelection" => "layer.layerMask.hideAll",
        "transparency" => "layer.layerMask.fromTransparency",
        other => return Err(bad(format!("unknown mask kind `{other}`"))),
    };
    s.execute(id, json!({}))?;
    // The new mask is the targeted channel.
    s.execute("view.layerMask", json!({"mode": "gray"}))
}

fn target_channel(s: &mut Session, p: &Value) -> Result<Value> {
    match p.get("channel") {
        Some(Value::String(c)) if c == "composite" => {
            s.execute("view.layerMask", json!({"mode": "off"}))?;
            s.execute("channel.target", json!({"channel": "composite"}))
        }
        Some(Value::String(c)) if c == "mask" => {
            s.execute("channel.target", json!({"channel": "composite"}))?;
            s.execute("view.layerMask", json!({"mode": "gray"}))
        }
        Some(v) => match v.get("name").and_then(Value::as_str) {
            Some(n) => {
                s.execute("view.layerMask", json!({"mode": "off"}))?;
                s.execute("channel.target", json!({"channel": n}))
            }
            None => Err(bad("bad channel")),
        },
        None => Err(bad("needs \"channel\"")),
    }
}

/// The channel pixel commands currently edit, as `channel.duplicate` / `select.loadSelection`
/// name it: the layer mask, an alpha channel's index, or the composite.
fn current_channel(s: &Session) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if crate::mask_view_cmds::current(st).is_some() {
        return Ok(json!("mask"));
    }
    Ok(match st.channel_view.target {
        crate::channel_cmds::ChannelTarget::Alpha(i) => json!(i),
        _ => json!("composite"),
    })
}

fn load_selection(s: &mut Session, p: &Value) -> Result<Value> {
    let channel = match p.get("channel") {
        Some(Value::String(c)) if c == "target" => current_channel(s)?,
        Some(Value::String(c)) => json!(c),
        Some(v) => v.get("name").cloned().ok_or_else(|| bad("bad channel"))?,
        None => return Err(bad("needs \"channel\"")),
    };
    s.execute("select.loadSelection", json!({"channel": channel, "operation": p.get("operation").cloned().unwrap_or_else(|| json!("new"))}))
}

fn select_rect(s: &mut Session, p: &Value) -> Result<Value> {
    let b = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
    let (w, h) = (f64::from(b.width()), f64::from(b.height()));
    let get = |k: &str| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad(format!("needs \"{k}\"")));
    let pct = p.get("percent").and_then(Value::as_bool).unwrap_or(false);
    let at = |v: f64, size: f64| if pct { v / 100.0 * size } else { v };
    let (x0, x1) = (at(get("left")?, w).round(), at(get("right")?, w).round());
    let (y0, y1) = (at(get("top")?, h).round(), at(get("bottom")?, h).round());
    if x1 <= x0 || y1 <= y0 {
        return Err(bad("the rectangle is empty"));
    }
    s.execute("select.rect", json!({"x": x0 as i64, "y": y0 as i64, "width": (x1 - x0) as i64, "height": (y1 - y0) as i64}))
}

fn transform_op(s: &mut Session, p: &Value) -> Result<Value> {
    let f = |k: &str, d: f64| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(d);
    let (dx, dy, sx, sy) = (f("dx", 0.0), f("dy", 0.0), f("sx", 1.0), f("sy", 1.0));
    // What is transformed: the targeted alpha channel or layer mask, else the layer's pixels.
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let target = match current_channel(s)? {
        Value::String(c) if c == "mask" => json!("mask"),
        Value::Number(n) => json!({"channel": n}),
        _ => json!("pixels"),
    };
    let doc = &st.doc;
    let frame = match crate::transform_cmds::lone_target(doc, st.active_layer, &json!({"target": target}))? {
        Some(surf) => crate::transform_cmds::target_bounds(doc, surf),
        None => {
            let id = st.active_layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            crate::transform_cmds::transform_bounds(doc, doc.layer(id).ok_or(EngineError::NoLayer(id))?)
        }
    };
    if frame.is_empty() {
        return Err(EngineError::Other("nothing to transform".into()));
    }
    let (x0, y0, x1, y1) = (f64::from(frame.x0), f64::from(frame.y0), f64::from(frame.x1), f64::from(frame.y1));
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (px, py) = match p.get("pivot").and_then(Value::as_str).unwrap_or("center") {
        "center" => (cx, cy),
        "top" => (cx, y0),
        "bottom" => (cx, y1),
        "left" => (x0, cy),
        "right" => (x1, cy),
        "topLeft" => (x0, y0),
        "topRight" => (x1, y0),
        "bottomLeft" => (x0, y1),
        "bottomRight" => (x1, y1),
        other => return Err(bad(format!("unknown pivot `{other}`"))),
    };
    // Scale, then skew (x += y·tan h, y += x·tan v), then rotate clockwise, all about the pivot.
    let (angle, skew_h, skew_v) = (f("angle", 0.0).to_radians(), f("skewH", 0.0).to_radians().tan(), f("skewV", 0.0).to_radians().tan());
    let (sin, cos) = angle.sin_cos();
    let (k00, k01, k10, k11) = (sx, skew_h * sy, skew_v * sx, sy);
    let (l00, l01, l10, l11) = (cos * k00 - sin * k10, cos * k01 - sin * k11, sin * k00 + cos * k10, sin * k01 + cos * k11);
    let matrix = [l00, l10, l01, l11, px + dx - (l00 * px + l01 * py), py + dy - (l10 * px + l11 * py)];
    let interp = p.get("interpolation").and_then(Value::as_str).unwrap_or("bicubic");
    s.execute("edit.transform", json!({"matrix": matrix, "interpolation": interp, "target": target}))
}

fn convert_mode_op(s: &mut Session, p: &Value) -> Result<Value> {
    use photocraft_color::ColorMode as M;
    let want = str_of(p, "mode")?;
    let mode = s.active().ok_or(EngineError::NoDocument)?.doc.mode;
    let same = matches!((want, mode), ("rgb", M::Rgb) | ("grayscale", M::Grayscale) | ("cmyk", M::Cmyk) | ("lab", M::Lab));
    if same {
        // Already in that mode: Photoshop's step does nothing then.
        return Ok(Value::Null);
    }
    let id = match want {
        "rgb" => "image.mode.rgb",
        "grayscale" => "image.mode.grayscale",
        "cmyk" => "image.mode.cmyk",
        "lab" => "image.mode.lab",
        other => return Err(bad(format!("unknown mode `{other}`"))),
    };
    s.execute(id, json!({}))
}

fn canvas_size_op(s: &mut Session, p: &Value) -> Result<Value> {
    let b = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
    let relative = p.get("relative").and_then(Value::as_bool).unwrap_or(false);
    let dim = |k: &str, now: u32| -> Result<i64> {
        let d = p.get(k).ok_or_else(|| bad(format!("needs \"{k}\"")))?;
        let now = f64::from(now);
        let v = match (d.get("px").and_then(Value::as_f64), d.get("percent").and_then(Value::as_f64)) {
            (Some(px), _) if relative => now + px,
            (Some(px), _) => px,
            (_, Some(pc)) if relative => now + now * pc / 100.0,
            (_, Some(pc)) => now * pc / 100.0,
            _ => return Err(bad(format!("bad \"{k}\""))),
        };
        if !v.is_finite() || v < 1.0 {
            return Err(bad("the canvas would be empty"));
        }
        Ok(v.round() as i64)
    };
    let (w, h) = (dim("width", b.width())?, dim("height", b.height())?);
    s.execute("image.canvasSize", json!({"width": w, "height": h, "anchor": p.get("anchor").cloned().unwrap_or_else(|| json!("center"))}))
}

fn blur_gallery_op(s: &mut Session, p: &Value) -> Result<Value> {
    let r = s.execute("filter.blurGallery.fieldBlur", json!({"pins": p.get("pins").cloned().unwrap_or(Value::Null)}))?;
    if let Some(g) = p.get("grain").filter(|g| g.is_object()) {
        super::atn_grain::add_grain(s, g)?;
    }
    Ok(r)
}

/// `Play` another action of the imported sets (one level deep).
fn play_op(s: &mut Session, p: &Value) -> Result<Value> {
    let (name, set) = (str_of(p, "action")?, str_of(p, "set")?);
    if s.actions.playing > 1 {
        return Err(bad("actions play each other too deep"));
    }
    let Some(action) = s.actions.list.iter().find(|a| a.name == name && (set.is_empty() || a.set == set)).cloned() else {
        return Err(EngineError::Other(format!("no action named \"{name}\" in \"{set}\"")));
    };
    if !action.unsupported.is_empty() {
        return Err(EngineError::Other(format!("\"{name}\" has steps PhotoCraft can't run: {}", action.unsupported.join(", "))));
    }
    s.actions.playing = s.actions.playing.saturating_add(1);
    let (ran, failed) = crate::actions_cmds::run_recorded(s, &action.steps, 0);
    s.actions.playing = s.actions.playing.saturating_sub(1);
    match failed {
        Some(f) => Err(EngineError::Other(format!("\"{name}\" stopped: {f}"))),
        None => Ok(json!({"action": name, "ran": ran})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_psd::descriptor::{Class, UnicodeString};

    fn step(event: &str, d: Descriptor) -> AtnStep {
        AtnStep { event: event.into(), name: event.into(), enabled: true, with_dialog: false, descriptor: Some(d) }
    }

    fn id(c: &str) -> Class {
        Class { name: UnicodeString::default(), class_id: Id::new(c) }
    }

    fn ord(class: &str, v: &str) -> ReferenceItem {
        ReferenceItem::Enumerated { class: id(class), type_id: Id::new("Ordn"), value: Id::new(v) }
    }

    fn chan(v: &str) -> ReferenceItem {
        ReferenceItem::Enumerated { class: id("Chnl"), type_id: Id::new("Chnl"), value: Id::new(v) }
    }

    fn rf(items: Vec<ReferenceItem>) -> D {
        D::Reference(items)
    }

    fn enum_v(t: &str, v: &str) -> D {
        D::Enumerated { type_id: Id::new(t), value: Id::new(v) }
    }

    /// The `(id, params)` a step maps to; panics on anything else (tests only).
    fn run_of(step: &AtnStep) -> (String, Value) {
        match crate::photoshop_cmds::atn_map::map_step(step) {
            Mapped::Run(id, p) => (id.to_string(), p),
            other => panic!("{} mapped to {other:?}", step.event),
        }
    }

    fn play(s: &mut Session, step: &AtnStep) -> Result<Value> {
        let (id, p) = run_of(step);
        s.execute(&id, p)
    }

    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 64, "height": 64, "background": "#ffffff"})).unwrap();
        s
    }

    fn layer_names(s: &Session) -> Vec<String> {
        s.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect()
    }

    #[test]
    fn selecting_layers_by_ordinal_and_name_follows_the_target_and_wraps() {
        let mut s = session();
        for n in ["A", "B", "C"] {
            s.execute("layer.new.layer", json!({"name": n})).unwrap();
        }
        let active = |s: &Session| {
            let st = s.active().unwrap();
            st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone()
        };
        let sel = |ord_value: &str| step("select", Descriptor::new("slct").with("null", rf(vec![ord("Lyr ", ord_value)])));
        assert_eq!(active(&s), "C");
        play(&mut s, &sel("Bckw")).unwrap();
        assert_eq!(active(&s), "B");
        play(&mut s, &sel("Frwr")).unwrap();
        play(&mut s, &sel("Frwr")).unwrap();
        assert_eq!(active(&s), "Background", "Forward Layer from the top wraps to the bottom");
        play(&mut s, &sel("Frnt")).unwrap();
        assert_eq!(active(&s), "C");
        play(&mut s, &sel("Back")).unwrap();
        assert_eq!(active(&s), "Background");
        let by_name = step("select", Descriptor::new("slct").with("null", rf(vec![ReferenceItem::Name { class: id("Lyr "), name: UnicodeString::new("B") }])));
        play(&mut s, &by_name).unwrap();
        assert_eq!(active(&s), "B");
        // ⇧-click to the bottom, then ⌘-click to add the one above.
        let range = step(
            "select",
            Descriptor::new("slct")
                .with("null", rf(vec![ord("Lyr ", "Back")]))
                .with("selectionModifier", enum_v("selectionModifierType", "addToSelectionContinuous")),
        );
        play(&mut s, &range).unwrap();
        assert_eq!(s.active().unwrap().selected_layers().len(), 3, "B, A and the Background");
        let missing =
            step("select", Descriptor::new("slct").with("null", rf(vec![ReferenceItem::Name { class: id("Lyr "), name: UnicodeString::new("nope") }])));
        assert!(play(&mut s, &missing).is_err());
    }

    #[test]
    fn make_set_and_move_layers() {
        let mut s = session();
        let make_layer = step(
            "make",
            Descriptor::new("Mk  ")
                .with("null", rf(vec![ReferenceItem::Class(id("Lyr "))]))
                .with("Usng", D::Descriptor(Descriptor::new("Lyr ").with("Nm  ", D::Text(UnicodeString::new("frame"))))),
        );
        play(&mut s, &make_layer).unwrap();
        assert_eq!(layer_names(&s), vec!["Background", "frame"]);
        // Set opacity, blend mode and a name together.
        let set = step(
            "set",
            Descriptor::new("setd").with("null", rf(vec![ord("Lyr ", "Trgt")])).with(
                "T   ",
                D::Descriptor(
                    Descriptor::new("Lyr ")
                        .with("Opct", D::UnitFloat { unit: *b"#Prc", value: 43.0 })
                        .with("Md  ", enum_v("BlnM", "overlay"))
                        .with("Nm  ", D::Text(UnicodeString::new("NOISE"))),
                ),
            ),
        );
        play(&mut s, &set).unwrap();
        let st = s.active().unwrap();
        let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert_eq!((l.name.as_str(), l.blend.label()), ("NOISE", "Overlay"));
        assert!((l.opacity - 0.43).abs() < 1e-6);
        // Move: Previous sends it backward, but never under the locked Background.
        play(&mut s, &make_layer).unwrap();
        let mv = step("move", Descriptor::new("move").with("null", rf(vec![ord("Lyr ", "Trgt")])).with("T   ", rf(vec![ord("Lyr ", "Prvs")])));
        play(&mut s, &mv).unwrap();
        assert_eq!(layer_names(&s), vec!["Background", "frame", "NOISE"]);
        play(&mut s, &mv).unwrap();
        assert_eq!(layer_names(&s), vec!["Background", "frame", "NOISE"]);
        // An unknown property in a layer `set` is not guessed at.
        let odd = step(
            "set",
            Descriptor::new("setd")
                .with("null", rf(vec![ord("Lyr ", "Trgt")]))
                .with("T   ", D::Descriptor(Descriptor::new("Lyr ").with("Wild", D::Integer(1)))),
        );
        assert_eq!(crate::photoshop_cmds::atn_map::map_step(&odd), Mapped::Unsupported);
    }

    #[test]
    fn a_mask_made_from_a_selection_takes_the_filters_that_follow() {
        let mut s = session();
        s.execute("select.rect", json!({"x": 16, "y": 16, "width": 32, "height": 32})).unwrap();
        let mask =
            step("make", Descriptor::new("Mk  ").with("Nw  ", D::Class(id("Chnl"))).with("At  ", rf(vec![chan("Msk")])).with("Usng", enum_v("UsrM", "RvlS")));
        play(&mut s, &mask).unwrap();
        let mask_at = |s: &Session, x, y| {
            let st = s.active().unwrap();
            st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0)
        };
        assert_eq!((mask_at(&s, 32, 32), mask_at(&s, 2, 2)), (1.0, 0.0));
        // A blur now lands on the mask, not the layer pixels.
        let blur = step("gaussianBlur", Descriptor::new("GsnB").with("Rds ", D::UnitFloat { unit: *b"#Pxl", value: 4.0 }));
        play(&mut s, &blur).unwrap();
        let edge = mask_at(&s, 16, 32);
        assert!(edge > 0.05 && edge < 0.95, "blurred mask edge {edge}");
        let st = s.active().unwrap();
        let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().sample_channel(16, 32, 0);
        assert!((px - 1.0).abs() < 1e-6, "the layer's own pixels stay white");
        // Selecting RGB goes back to the pixels; Select Mask comes back to the mask.
        let rgb = step("select", Descriptor::new("slct").with("null", rf(vec![chan("RGB ")])));
        play(&mut s, &rgb).unwrap();
        assert!(crate::mask_view_cmds::current(s.active().unwrap()).is_none());
        let msk = step("select", Descriptor::new("slct").with("null", rf(vec![chan("Msk ")])));
        play(&mut s, &msk).unwrap();
        assert!(crate::mask_view_cmds::current(s.active().unwrap()).is_some());
    }
    fn pxl(v: f64) -> D {
        D::UnitFloat { unit: *b"#Pxl", value: v }
    }

    fn prc(v: f64) -> D {
        D::UnitFloat { unit: *b"#Prc", value: v }
    }

    fn level(chan_v: &str, key: &str, a: i32, b: i32) -> D {
        D::Descriptor(Descriptor::new("LvlA").with("Chnl", rf(vec![chan(chan_v)])).with(key, D::List(vec![D::Integer(a), D::Integer(b)])))
    }

    #[test]
    fn levels_fill_and_canvas_size_compile_to_engine_commands() {
        let lv = step("levels", Descriptor::new("Lvls").with("Adjs", D::List(vec![level("Cmps", "Otpt", 15, 255), level("Rd  ", "Inpt", 29, 255)])));
        let (id, p) = run_of(&lv);
        assert_eq!(id, "image.adjustments.levels");
        assert_eq!((p["outBlack"].as_f64(), p["red"]["inBlack"].as_f64()), (Some(15.0), Some(29.0)));
        let fill = step("fill", Descriptor::new("Fl  ").with("Usng", enum_v("FlCn", "Gry ")).with("Opct", prc(100.0)).with("Md  ", enum_v("BlnM", "normal")));
        let (id, p) = run_of(&fill);
        assert_eq!((id.as_str(), p["contents"].as_str()), ("edit.fill", Some("gray")));
        let canvas = step("canvasSize", Descriptor::new("CnvS").with("Rltv", D::Boolean(true)).with("Wdth", pxl(50.0)).with("Hght", pxl(50.0)));
        let Mapped::Run(id, p) = crate::photoshop_cmds::atn_map::map_step(&canvas) else { panic!("canvas size not mapped") };
        assert_eq!((id, p["op"].as_str(), p["relative"].as_bool()), ("actions.psStep", Some("canvasSize"), Some(true)));
    }

    #[test]
    fn shapes_the_interpreter_does_not_know_stay_unsupported() {
        let map = |e: &AtnStep| crate::photoshop_cmds::atn_map::map_step(e);
        // A smart filter's mask channel alone: only an action's pass over its steps reads it (below).
        let fm = step("select", Descriptor::new("slct").with("null", rf(vec![chan("filterMask")])));
        assert_eq!(map(&fm), Mapped::Unsupported);
        // Moving a layer to an absolute index other than the bottom.
        let to_index = ReferenceItem::Index { class: id("Lyr "), index: 3 };
        let mv = step("move", Descriptor::new("move").with("null", rf(vec![ord("Lyr ", "Trgt")])).with("T   ", rf(vec![to_index])));
        assert_eq!(map(&mv), Mapped::Unsupported);
        // A rotation in some other unit, and a skew that is not a point.
        let t = || Descriptor::new("Trnf").with("null", rf(vec![ord("Lyr ", "Trgt")]));
        assert_eq!(map(&step("transform", t().with("Angl", prc(5.0)))), Mapped::Unsupported);
        assert_eq!(map(&step("transform", t().with("Skew", D::Double(1.0)))), Mapped::Unsupported);
        assert_eq!(map(&step("transform", t().with("Angl", D::UnitFloat { unit: *b"#Ang", value: 720.0 }))), Mapped::Unsupported);
        // A pivot dragged far off the frame centre.
        let off = Descriptor::new("Ofst").with("Hrzn", prc(40.0)).with("Vrtc", prc(0.0));
        let far = step("transform", Descriptor::new("Trnf").with("null", rf(vec![ord("Lyr ", "Trgt")])).with("Usng", D::Descriptor(off)));
        assert_eq!(map(&far), Mapped::Unsupported);
    }

    fn ang(v: f64) -> D {
        D::UnitFloat { unit: *b"#Ang", value: v }
    }

    /// The recorded CUTOUT FINAL transform (a tiny straighten) maps and runs; a 90 degree rotation turns the frame.
    #[test]
    fn transform_rotates_and_skews_about_the_pivot() {
        let mut s = session();
        s.execute("layer.new.layer", json!({"name": "bar"})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 20, "width": 40, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"contents": "black"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let size = |s: &Session| {
            let st = s.active().unwrap();
            let b = crate::transform_cmds::transform_bounds(&st.doc, st.doc.layer(st.active_layer.unwrap()).unwrap());
            (b.width(), b.height())
        };
        assert_eq!(size(&s), (40, 10));
        let t = || Descriptor::new("Trnf").with("null", rf(vec![ord("Lyr ", "Trgt")])).with("Intr", enum_v("Intp", "Bcbc"));
        let turn = step("transform", t().with("Angl", ang(90.0)));
        let (id, p) = run_of(&turn);
        assert_eq!((id.as_str(), p["angle"].as_f64()), ("actions.psStep", Some(90.0)));
        play(&mut s, &turn).unwrap();
        let (w, h) = size(&s);
        assert!(w.abs_diff(10) <= 2 && h.abs_diff(40) <= 2, "turned a quarter: {w}x{h}");
        // The recorded one: a fraction of a degree of rotation and skew, scale about 100%.
        let skew = Descriptor::new("Pnt").with("Hrzn", ang(0.1088930564033324)).with("Vrtc", ang(0.0));
        let cutout = step(
            "transform",
            t().with("Wdth", prc(100.29346644616366)).with("Hght", prc(99.96645183026945)).with("Skew", D::Descriptor(skew)).with("Angl", ang(0.19)),
        );
        play(&mut s, &cutout).unwrap();
        let (w, h) = size(&s);
        assert!(w.abs_diff(10) <= 3 && h.abs_diff(40) <= 3, "still about the same size: {w}x{h}");
        // No rotation or skew: the plain scale and move path is unchanged.
        let plain = step("transform", t().with("Wdth", prc(200.0)));
        let (_, p) = run_of(&plain);
        assert_eq!((p["angle"].as_f64(), p["skewH"].as_f64(), p["skewV"].as_f64()), (Some(0.0), Some(0.0), Some(0.0)));
    }

    /// The Mixer Brush setup: Set Background to "Layer 0", then Move to index 0 (the bottom).
    #[test]
    fn background_to_layer_and_move_to_the_bottom() {
        let mut s = session();
        let bckg = ReferenceItem::Property { class: id("Lyr "), key: Id::new("Bckg") };
        let to = Descriptor::new("Lyr ").with("Nm  ", D::Text(UnicodeString::new("Layer 0"))).with("Opct", prc(100.0)).with("Md  ", enum_v("BlnM", "normal"));
        let set = step("set", Descriptor::new("setd").with("null", rf(vec![bckg.clone()])).with("T   ", D::Descriptor(to)));
        assert_eq!(run_of(&set).0, "layer.new.layerFromBackground");
        play(&mut s, &set).unwrap();
        assert_eq!(layer_names(&s), vec!["Layer 0"]);
        s.execute("layer.new.layer", json!({"name": "top"})).unwrap();
        let to_bottom = ReferenceItem::Index { class: id("Lyr "), index: 0 };
        let mv = step("move", Descriptor::new("move").with("null", rf(vec![ord("Lyr ", "Trgt")])).with("T   ", rf(vec![to_bottom])));
        assert_eq!(run_of(&mv).0, "layer.arrange.sendToBack");
        play(&mut s, &mv).unwrap();
        assert_eq!(s.active().unwrap().doc.layers.first().map(|l| l.name.clone()), Some("top".to_string()));
        // A renamed result is not "Layer From Background": stays unsupported.
        let renamed = Descriptor::new("Lyr ").with("Nm  ", D::Text(UnicodeString::new("Base")));
        let other = step("set", Descriptor::new("setd").with("null", rf(vec![bckg])).with("T   ", D::Descriptor(renamed)));
        assert_eq!(crate::photoshop_cmds::atn_map::map_step(&other), Mapped::Unsupported);
    }

    /// Steps aimed at a smart object's filter mask are dropped (PhotoCraft can't edit one), up to the next channel or layer select.
    #[test]
    fn edits_aimed_at_the_smart_filter_mask_are_dropped() {
        let fm = step("select", Descriptor::new("slct").with("null", rf(vec![chan("filterMask")])));
        let blur = step("gaussianBlur", Descriptor::new("GsnB").with("Rds ", pxl(4.0)));
        let composite = step("select", Descriptor::new("slct").with("null", rf(vec![chan("RGB ")])));
        let before = step("gaussianBlur", Descriptor::new("GsnB").with("Rds ", pxl(1.0)));
        let after = step("gaussianBlur", Descriptor::new("GsnB").with("Rds ", pxl(9.0)));
        let (run, unsupported, names) = crate::photoshop_cmds::atn_map::map_action(&[before, fm.clone(), blur, composite, after, fm]);
        assert!(unsupported.is_empty(), "{unsupported:?}");
        assert_eq!(names.len(), 6);
        let radii: Vec<f64> = run.iter().filter(|(id, _)| id == "filter.blur.gaussianBlur").filter_map(|(_, p)| p["radius"].as_f64()).collect();
        assert_eq!(radii, vec![1.0, 9.0], "the blur between the two selects went to the mask");
    }

    #[test]
    fn the_hidden_step_command_fails_cleanly_on_bad_params() {
        let mut s = session();
        for bad_params in [
            json!({}),
            json!({"op": 5}),
            json!({"op": "nope"}),
            json!({"op": "selectLayer"}),
            json!({"op": "selectLayer", "pick": "sideways"}),
            json!({"op": "newMask", "using": "x"}),
            json!({"op": "canvasSize"}),
            json!({"op": "play"}),
            json!(null),
        ] {
            assert!(s.execute(STEP_ID, bad_params.clone()).is_err(), "{bad_params} should be refused");
        }
        // And with no document at all.
        assert!(Session::new().execute(STEP_ID, json!({"op": "selectLayer", "pick": "top"})).is_err());
    }

    #[test]
    fn a_fill_layer_gets_a_mask_from_the_selection_and_uses_it_up() {
        let mut s = session();
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
        let mk = step(
            "make",
            Descriptor::new("Mk  ").with("null", rf(vec![ReferenceItem::Class(id("contentLayer"))])).with(
                "Usng",
                D::Descriptor(Descriptor::new("contentLayer").with(
                    "Type",
                    D::Descriptor(Descriptor::new("solidColorLayer").with(
                        "Clr ",
                        D::Descriptor(Descriptor::new("RGBC").with("Rd  ", D::Double(255.0)).with("Grn ", D::Double(0.0)).with("Bl  ", D::Double(0.0))),
                    )),
                )),
            ),
        );
        play(&mut s, &mk).unwrap();
        let st = s.active().unwrap();
        assert!(st.doc.selection.is_none(), "the selection is spent on the mask");
        let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
        let m = l.mask.as_ref().expect("fill layers always carry a mask");
        assert_eq!((m.surface.sample_channel(16, 16, 0), m.surface.sample_channel(40, 40, 0)), (1.0, 0.0));
    }
}
