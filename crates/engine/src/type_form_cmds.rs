//! Type › Text Shape: ready-made looks for a type layer (along a path, bent, stretched into an
//! outline), and places on it that puff up or pinch in. The text stays editable: only
//! [`photocraft_doc::TextLayer::form`] and `warp` change, and the layer is drawn again from them.

use photocraft_doc::text::TextWarp;
use photocraft_doc::text_form::{FormKind, TextForm};
use photocraft_doc::{Affine, Knot, LayerContent, LayerId, Path, Subpath, TextLayer};
use photocraft_text::form::{self, Style};
use serde_json::{Map, Value, json};

use crate::commands::{CommandSpec, layer_param};
use crate::type_cmds::refresh;
use crate::vector_cmds::{bad, resolve_path};
use crate::{EngineError, Result, Session};

pub const SET: &str = "type.textShape";
/// The settings a caller names as they are in [`TextForm`].
const KEYS: [&str; 10] = ["kind", "bend", "round", "start", "waves", "lift", "inside", "bendLetters", "upright", "spots"];
/// Most points of a hand-drawn line.
const MOST: usize = 4000;

/// The active layer's text, when it is a type layer.
pub fn active(s: &Session) -> Option<(LayerId, &TextLayer)> {
    let d = s.active()?;
    let l = d.doc.layer(d.active_layer?)?;
    match &l.content {
        LayerContent::Text(t) => Some((l.id, t)),
        _ => None,
    }
}

fn has_text(s: &Session) -> std::result::Result<(), String> {
    active(s).map(|_| ()).ok_or_else(|| "the active layer is not a type layer".into())
}

/// Gives the text a ready-made look; its own line and spots stay.
pub fn apply(style: &Style, t: &mut TextLayer) {
    let was = t.form.take().unwrap_or_default();
    t.warp = style.warp.and_then(|(id, value)| {
        let style = photocraft_text::warp::psd_style(id)?.to_string();
        Some(TextWarp { style, value, horizontal: true, ..Default::default() })
    });
    t.form = Some(TextForm { line: was.line, spots: was.spots, ..style.form.clone() });
}

/// A drawn line through its points, smoothed: each handle runs along its neighbours.
fn smooth(pts: &[[f64; 2]], closed: bool) -> Option<Path> {
    let mut v: Vec<[f64; 2]> = pts.iter().copied().filter(|p| p.iter().all(|c| c.is_finite() && c.abs() < 1e7)).take(MOST).collect();
    let far = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    v.dedup_by(|a, b| far(*a, *b) < 0.5);
    if v.len() < 2 {
        return None;
    }
    let n = v.len();
    let at = |i: isize| if closed { v[i.rem_euclid(n as isize) as usize] } else { v[i.clamp(0, n as isize - 1) as usize] };
    let knots = (0..n as isize)
        .map(|i| {
            let (a, p, b) = (at(i - 1), at(i), at(i + 1));
            let d = [(b[0] - a[0]) / 6.0, (b[1] - a[1]) / 6.0];
            let pt = |x: f64, y: f64| photocraft_geom::Point::new(x, y);
            Knot { anchor: pt(p[0], p[1]), in_ctrl: pt(p[0] - d[0], p[1] - d[1]), out_ctrl: pt(p[0] + d[0], p[1] + d[1]), smooth: true }
        })
        .collect();
    Some(Path::new(vec![Subpath { closed, knots, ..Default::default() }]))
}

/// `line`: points, a path's name, "work", or a shape layer's id; in document space.
fn own_line(s: &Session, v: &Value, closed: bool) -> Result<Path> {
    let none = || bad(SET, "the line needs at least two points");
    let p = match v {
        Value::Array(_) => {
            let pts: Vec<[f64; 2]> = serde_json::from_value(v.clone()).map_err(|_| bad(SET, "`line` is a list of [x,y], a path name or a shape layer's id"))?;
            return smooth(&pts, closed).ok_or_else(none);
        }
        Value::String(name) => resolve_path(s, Some(name))?,
        Value::Number(_) => {
            let d = s.active().ok_or(EngineError::NoDocument)?;
            match v.as_u64().and_then(|id| d.doc.layer(LayerId(id))).map(|l| &l.content) {
                Some(LayerContent::Shape(sh)) => sh.path.clone(),
                _ => return Err(bad(SET, "`line` needs a shape layer")),
            }
        }
        _ => return Err(bad(SET, "`line` is a list of [x,y], a path name or a shape layer's id")),
    };
    if p.subpaths.iter().all(|s| s.knots.len() < 2) { Err(none()) } else { Ok(p) }
}

/// Applies the parameters of [`SET`] to `t`.
fn change(s: &Session, t: &mut TextLayer, p: &Value) -> Result<()> {
    if let Some(v) = p.get("style") {
        let name = v.as_str().ok_or_else(|| bad(SET, "`style` is a name"))?;
        let all = form::styles();
        let found = all.iter().find(|q| q.name.eq_ignore_ascii_case(name)).ok_or_else(|| bad(SET, format!("no text style named “{name}”")))?;
        apply(found, t);
    }
    let given: Map<String, Value> =
        p.as_object().into_iter().flatten().filter(|(k, _)| KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut f = t.form.clone().unwrap_or_default();
    if !given.is_empty() {
        let line = f.line.take();
        let mut v = serde_json::to_value(&f).map_err(|e| EngineError::Other(e.to_string()))?;
        if let Some(o) = v.as_object_mut() {
            o.extend(given);
        }
        f = TextForm { line, ..serde_json::from_value(v).map_err(|e| bad(SET, e.to_string()))? };
    }
    if let Some(v) = p.get("line") {
        let back = t.transform.inverse().ok_or_else(|| EngineError::Other("the text is squeezed flat".into()))?;
        f.line = Some(own_line(s, v, p.get("closed").and_then(Value::as_bool).unwrap_or(false))?.transform(&back));
        if !f.kind.is_own() {
            f.kind = FormKind::MyLine;
        }
    }
    if f.kind.is_own() && f.line.is_none() {
        return Err(EngineError::Other("draw a line or pick a path or shape for the text first".into()));
    }
    if !f.is_plain() && t.orientation == photocraft_doc::text::Orientation::Vertical {
        return Err(EngineError::Other("text shapes need horizontal type (Type › Orientation › Horizontal)".into()));
    }
    f = form::sane(&f);
    // The own line is kept for coming back to it.
    t.form = (!f.is_plain() || f.line.is_some()).then_some(f);
    if let Some(w) = p.get("warp") {
        t.warp = match w {
            Value::Null => None,
            _ => {
                let o = w.as_object().ok_or_else(|| bad(SET, "`warp` is an object or null"))?;
                let mut now = t.warp.clone().unwrap_or(TextWarp { style: "warpArc".into(), value: 50.0, horizontal: true, ..Default::default() });
                if let Some(v) = o.get("style") {
                    now.style = v.as_str().and_then(photocraft_text::warp::psd_style).ok_or_else(|| bad(SET, "unknown warp style"))?.into();
                }
                for (k, to) in [("bend", &mut now.value), ("across", &mut now.horizontal_distortion), ("down", &mut now.vertical_distortion)] {
                    if let Some(v) = o.get(k) {
                        *to = v.as_f64().ok_or_else(|| bad(SET, format!("`warp.{k}` is a number")))?.clamp(-100.0, 100.0) as f32;
                    }
                }
                Some(now)
            }
        };
    }
    Ok(())
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let l = s.active().ok_or(EngineError::NoDocument)?.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let LayerContent::Text(now) = &l.content else {
        return Err(EngineError::Other(format!("“{}” is not a type layer", l.name)));
    };
    let mut t = now.clone();
    change(s, &mut t, p)?;
    if t.form != now.form || t.warp != now.warp {
        s.edit("Text Shape", |doc, _| {
            let snapshot = doc.clone();
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            refresh(&snapshot, &mut t);
            l.content = LayerContent::Text(t);
            Ok(())
        })?;
    }
    info(s, id)
}

fn info(s: &Session, id: LayerId) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let Some(LayerContent::Text(t)) = d.doc.layer(id).map(|l| &l.content) else { return Err(EngineError::Other("not a type layer".into())) };
    let f = t.form.clone().unwrap_or_default();
    let mut v = serde_json::to_value(TextForm { line: None, ..f.clone() }).map_err(|e| EngineError::Other(e.to_string()))?;
    if let Some(o) = v.as_object_mut() {
        o.insert("line".into(), json!(f.line.is_some()));
        o.insert("layer".into(), json!(id.0));
        o.insert("warp".into(), json!(t.warp));
    }
    Ok(v)
}

/// The box the text has without its spots, in text space, and the text's transform: what spots are
/// placed in.
pub fn frame(s: &Session, id: LayerId) -> Option<([f64; 4], Affine, f64)> {
    let d = s.active()?;
    let LayerContent::Text(t) = &d.doc.layer(id)?.content else { return None };
    let layout = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).layout(t, d.doc.resolution_dpi);
    let high = layout.lines.first().map(|l| f64::from(l.ascent + l.descent))?;
    let bare = TextLayer { form: t.form.clone().map(|f| TextForm { spots: Vec::new(), ..f }), ..t.clone() };
    let warp = photocraft_text::render::layout_form(&layout, &bare);
    Some((photocraft_text::render::text_bounds(&layout, warp.as_ref())?, t.transform, high))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: SET,
            label: "Text Shape…",
            menu: &["Type"],
            shortcut: None,
            params: r##"{"layer":id?,"style":name?,"kind":"straight|arch|circle|wave|sCurve|spiral|slope|heartLine|squareLine|myLine|fillCircle|fillOval|fillHeart|fillDiamond|fillShield|fillHexagon|fillBanner|fillStar|myShape"?,"bend":-1..1?,"round":deg?,"start":deg?,"waves":n?,"lift":line heights?,"inside":bool?,"bendLetters":bool?,"upright":bool?,"line":[[x,y],…]|path name|"work"|shape layer id?,"closed":bool?,"spots":[{"at":[-1..1,-1..1],"size":line heights,"power":-1..1}]?,"warp":{"style":…,"bend":-100..100,"across":…,"down":…}|null?}"##,
            enabled: has_text,
            run: set,
            journal: true,
        },
        CommandSpec {
            id: "type.textShape.styles",
            label: "List Text Styles",
            menu: &[],
            shortcut: None,
            params: "{} → {styles:[{name,group}]}",
            enabled: |_| Ok(()),
            run: |_, _| Ok(json!({"styles": form::styles().iter().map(|s| json!({"name": s.name, "group": s.group})).collect::<Vec<_>>()})),
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> (Session, u64) {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
        let id = s.execute("type.create", json!({"x": 150, "y": 200, "text": "SUMMER", "size": 40})).unwrap()["layer"].as_u64().unwrap();
        (s, id)
    }

    fn text(s: &Session) -> TextLayer {
        active(s).unwrap().1.clone()
    }

    fn ink(s: &Session) -> photocraft_geom::Rect {
        text(s).cache.unwrap().content_bounds()
    }

    #[test]
    fn every_style_applies_undoes_and_leaves_the_text_editable() {
        let (mut s, id) = session();
        let plain = ink(&s);
        for st in form::styles().iter().filter(|s| !s.form.kind.is_own()) {
            s.execute(SET, json!({"style": st.name})).unwrap();
            assert_eq!(ink(&s) != plain, st.name != "Straight", "{}", st.name);
            let before = ink(&s);
            s.execute("type.edit", json!({"layer": id, "text": "SUMMERTIME"})).unwrap();
            assert_ne!(ink(&s), before, "{}: typing draws it again", st.name);
            assert_eq!(text(&s).form.is_some(), st.warp.is_none() && st.name != "Straight", "{}", st.name);
            s.undo();
            s.execute(SET, json!({"style": "Straight"})).unwrap();
            assert_eq!(ink(&s), plain, "{}", st.name);
        }
        assert!(s.execute(SET, json!({"style": "Nope"})).is_err());
    }

    #[test]
    fn own_lines_are_where_they_were_drawn_and_move_with_the_text() {
        let (mut s, _) = session();
        assert!(s.execute(SET, json!({"style": "My Line"})).is_err(), "nothing drawn yet");
        s.execute(SET, json!({"line": [[50, 350], [200, 300], [350, 320], [550, 250]]})).unwrap();
        let r = ink(&s);
        assert!(r.y0 > 230 && r.y1 < 360 && r.x0 > 50 && r.x1 < 550, "{r:?}");
        let t = text(&s);
        // Its line is kept while another look is tried.
        s.execute(SET, json!({"style": "Arch"})).unwrap();
        s.execute(SET, json!({"style": "My Line"})).unwrap();
        assert_eq!(text(&s).form, t.form);
        s.execute("layer.translate", json!({"dx": 10, "dy": -20})).unwrap();
        let m = ink(&s);
        assert_eq!((m.x0 - r.x0, m.y0 - r.y0), (10, -20));
        // A shape layer: around it, or into it.
        s.execute("shape.create", json!({"kind": "ellipse", "rect": [100, 50, 200, 300]})).unwrap();
        let (shape, words) = {
            let d = s.active().unwrap();
            let words = d.doc.walk().into_iter().find(|(_, _, l)| matches!(l.content, LayerContent::Text(_))).unwrap().2.id;
            (d.active_layer.unwrap().0, words.0)
        };
        s.execute("layer.select", json!({"layer": words})).unwrap();
        s.execute(SET, json!({"kind": "myShape", "bend": 1.0, "line": shape})).unwrap();
        let r = ink(&s);
        assert!(r.x0 >= 99 && r.x1 <= 301 && r.y0 >= 49 && r.y1 <= 351 && r.height() > 260, "{r:?}");
    }

    #[test]
    fn sliders_warp_and_spots_and_bad_values() {
        let (mut s, id) = session();
        s.execute(SET, json!({"style": "Flag", "warp": {"bend": 20, "across": 30}})).unwrap();
        let w = text(&s).warp.unwrap();
        assert_eq!((w.value, w.horizontal_distortion, w.style.as_str()), (20.0, 30.0, "warpFlag"));
        let flat = ink(&s);
        s.execute(SET, json!({"spots": [{"at": [0, 0], "size": 1.5, "power": 1.0}]})).unwrap();
        assert_ne!(ink(&s), flat);
        assert!(frame(&s, LayerId(id)).is_some());
        for bad in [
            json!({"kind": "blob"}),
            json!({"line": []}),
            json!({"line": [[1, 1]]}),
            json!({"line": "nothing"}),
            json!({"line": {"a": 1}}),
            json!({"spots": 3}),
            json!({"warp": 5}),
            json!({"warp": {"bend": "x"}}),
        ] {
            assert!(s.execute(SET, bad.clone()).is_err(), "{bad}");
        }
        s.execute("type.orientation.vertical", json!({"layer": id})).unwrap();
        assert!(s.execute(SET, json!({"style": "Circle"})).is_err());
    }

    #[test]
    fn converts_to_a_shape_as_drawn() {
        let (mut s, _) = session();
        s.execute(SET, json!({"style": "Fill Heart"})).unwrap();
        let r = ink(&s);
        s.execute("type.convertToShape", json!({})).unwrap();
        let d = s.active().unwrap();
        let LayerContent::Shape(sh) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!() };
        let b = sh.path.control_bounds().unwrap();
        for (a, b) in [(r.x0, b.0), (r.y0, b.1), (r.x1, b.2), (r.y1, b.3)] {
            assert!((f64::from(a) - b).abs() < 4.0, "{r:?} {b:?}");
        }
    }
}
