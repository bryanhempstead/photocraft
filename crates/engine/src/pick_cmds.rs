//! Move tool Auto-Select: pick the topmost visible layer with pixels at a canvas point (Photoshop's
//! options bar "Auto-Select: Layer | Group", ⌘-click with the Move tool, and the canvas right-click
//! layer list).

use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document".into())
}

/// Layers with visible pixels at (x, y), topmost first (hidden layers and hidden groups skipped, and
/// what an artboard cuts off: a sky wider than its board isn't there on the next board).
pub fn layers_at(doc: &Document, x: i32, y: i32) -> Vec<LayerId> {
    // A 1×1 read at i32::MAX would be an empty rect (huge `x` params saturate there).
    if x.checked_add(1).is_none() || y.checked_add(1).is_none() {
        return Vec::new();
    }
    let rows = doc.walk();
    let mut out = Vec::new();
    for (path, _, l) in rows.iter().rev() {
        // The layer and every enclosing group must be visible.
        if !(1..=path.len()).all(|n| doc.layer_at(&path[..n]).is_some_and(|a| a.visible)) {
            continue;
        }
        if matches!(l.content, LayerContent::Group(_) | LayerContent::Adjustment(_)) {
            continue;
        }
        let board = doc.artboard_of(l.id).and_then(|b| doc.layer(b)).and_then(|b| b.artboard());
        if board.is_some_and(|b| b.rect.intersect(&Rect::from_xywh(x, y, 1, 1)).is_empty()) {
            continue;
        }
        let alpha = match &l.content {
            // Fill layers cover the canvas (their mask limits them).
            LayerContent::Fill(_) => 1.0,
            _ => match l.surface() {
                Some(s) => {
                    let mut px = [[0.0f32; 4]; 1];
                    s.read_rgba_into(Rect::from_xywh(x, y, 1, 1), &mut px);
                    px[0][3]
                }
                None => 0.0,
            },
        };
        let mask = l.mask.as_ref().filter(|m| m.enabled).map_or(1.0, |m| {
            let mut v = [0.0f32];
            m.surface.read_pixel(x, y, &mut v);
            v[0]
        });
        if alpha * mask > 0.0 {
            out.push(l.id);
        }
    }
    out
}

/// The outermost group containing `id`, inside its artboard (the layer itself when it isn't in a
/// group): clicking something on a board never takes the whole board.
fn top_group(doc: &Document, id: LayerId) -> LayerId {
    let Some(path) = doc.path_of(id) else { return id };
    (1..=path.len()).filter_map(|n| doc.layer_at(path.get(..n)?)).find(|l| l.artboard().is_none()).map_or(id, |l| l.id)
}

/// `layer.pickIn`: every visible layer that shows somewhere in a box, as the Move tool's
/// Auto-Select does when a drag starts where there is nothing to move. Locked layers (the
/// Background) stay out.
fn pick_in(s: &mut Session, p: &Value) -> Result<Value> {
    let v: Vec<f64> = p.get("rect").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    let [x0, y0, x1, y1] = v[..] else { return Err(EngineError::BadParams { cmd: "layer.pickIn".into(), msg: "missing `rect`: [x0, y0, x1, y1]".into() }) };
    let area = Rect::new(x0.min(x1).floor() as i32, y0.min(y1).floor() as i32, x0.max(x1).ceil() as i32, y0.max(y1).ceil() as i32);
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc = st.doc.clone();
    let groups = p.get("target").and_then(Value::as_str) == Some("group");
    let mut ids = if p.get("mode").and_then(Value::as_str) == Some("add") { st.selected_layers() } else { Vec::new() };
    for (path, _, l) in doc.walk() {
        let shown = (1..=path.len()).all(|n| path.get(..n).and_then(|q| doc.layer_at(q)).is_some_and(|a| a.visible));
        let locks = doc.effective_locks(l.id);
        if !shown || locks.position || locks.all || matches!(l.content, LayerContent::Group(_) | LayerContent::Adjustment(_)) {
            continue;
        }
        let mut b = l.surface().map_or(Rect::EMPTY, photocraft_compose::bounds::content_bounds);
        if matches!(l.content, LayerContent::Fill(_)) {
            b = doc.bounds();
        }
        if let Some(board) = doc.artboard_of(l.id).and_then(|b| doc.layer(b)).and_then(|b| b.artboard()) {
            b = b.intersect(&board.rect);
        }
        let id = if groups { top_group(&doc, l.id) } else { l.id };
        if !b.intersect(&area).is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    let picked: Vec<u64> = ids.iter().map(|l| l.0).collect();
    match ids.last().copied() {
        Some(top) => crate::layer_multi_cmds::set_selection(s, ids, Some(top), Some(top))?,
        None => {
            s.execute("select.deselectLayers", json!({}))?;
        }
    }
    Ok(json!({ "layers": picked }))
}

fn pick(s: &mut Session, p: &Value) -> Result<Value> {
    let x = p.get("x").and_then(Value::as_f64).ok_or_else(|| EngineError::BadParams { cmd: "layer.pickAt".into(), msg: "missing `x`".into() })?.floor() as i32;
    let y = p.get("y").and_then(Value::as_f64).ok_or_else(|| EngineError::BadParams { cmd: "layer.pickAt".into(), msg: "missing `y`".into() })?.floor() as i32;
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let hits = layers_at(&doc, x, y);
    if p.get("list").and_then(Value::as_bool).unwrap_or(false) {
        let names: Vec<Value> = hits.iter().filter_map(|id| doc.layer(*id)).map(|l| json!({"layer": l.id.0, "name": l.name})).collect();
        return Ok(json!({ "layers": names }));
    }
    let Some(&hit) = hits.first() else { return Ok(json!({ "layer": null })) };
    let target = if p.get("target").and_then(Value::as_str) == Some("group") { top_group(&doc, hit) } else { hit };
    if p.get("select").and_then(Value::as_bool).unwrap_or(true) {
        let mode = p.get("mode").and_then(Value::as_str).unwrap_or("replace");
        // Like Photoshop, a plain click on one of several selected layers keeps them all
        // selected, so the drag that follows moves the whole selection.
        let keeps = mode == "replace" && s.active().is_some_and(|st| st.is_layer_selected(target) && st.selected_layers().len() > 1);
        if !keeps {
            s.execute("layer.select", json!({"layer": target.0, "mode": mode}))?;
        }
    }
    Ok(json!({ "layer": target.0 }))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "layer.pickAt",
            label: "Auto-Select Layer",
            menu: &[],
            shortcut: None,
            params: r##"{"x":px,"y":px,"target":"layer|group"="layer","select":bool=true,"mode":"replace|toggle|add"="replace","list":bool=false (return every layer with pixels there, topmost first)} → {layer} | {layers}"##,
            enabled: has_doc,
            journal: false,
            run: pick,
        },
        CommandSpec {
            id: "layer.pickIn",
            label: "Auto-Select Layers in a Box",
            menu: &[],
            shortcut: None,
            params: r##"{"rect":[x0,y0,x1,y1],"target":"layer|group"="layer","mode":"replace|add"="replace"} → {layers} (none there: no layer stays selected)"##,
            enabled: has_doc,
            journal: false,
            run: pick_in,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_topmost_layer_with_pixels() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        let a = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        // Empty B is skipped; A wins inside its square, the Background elsewhere.
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5})).unwrap()["layer"], a.0);
        assert_eq!(s.active().unwrap().active_layer, Some(a));
        assert_eq!(s.execute("layer.pickAt", json!({"x": 30, "y": 30, "select": false})).unwrap()["layer"], bg.0);
        let list = s.execute("layer.pickAt", json!({"x": 5, "y": 5, "list": true})).unwrap();
        assert_eq!(list["layers"].as_array().unwrap().len(), 2);
        // Hidden layers are ignored.
        s.execute("layer.setProps", json!({"layer": a.0, "visible": false})).unwrap();
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "select": false})).unwrap()["layer"], bg.0);
    }

    #[test]
    fn a_box_picks_the_layers_it_touches_and_groups_stop_at_the_board() {
        let (mut s, a, b) = two_squares();
        let mut at = |r: [i32; 4], mode: &str| s.execute("layer.pickIn", json!({"rect": r, "mode": mode})).unwrap()["layers"].clone();
        assert_eq!(at([25, 25, 0, 0], "replace"), json!([a.0, b.0]), "any corner first, the Background stays out");
        assert_eq!(at([12, 12, 18, 18], "replace"), json!([]));
        assert_eq!(s.active().unwrap().active_layer, None, "nothing there: nothing picked");
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        assert_eq!(s.execute("layer.pickIn", json!({"rect": [22, 22, 24, 24], "mode": "add"})).unwrap()["layers"], json!([a.0, b.0]));
        assert!(s.execute("layer.pickIn", json!({"rect": [1, 2]})).is_err());
        // On a board, Auto-Select: Group takes the group, not the board.
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        let g = s.execute("layer.new.groupFromLayers", json!({})).unwrap()["layer"].clone();
        s.execute("layer.new.artboard", json!({"rect": [0, 0, 15, 15]})).unwrap();
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "target": "group"})).unwrap()["layer"], g);
    }

    /// Two filled squares: A at (0..10), B at (20..30), both in their own layers.
    fn two_squares() -> (Session, LayerId, LayerId) {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        let mut ids = Vec::new();
        for (name, x) in [("A", 0), ("B", 20)] {
            s.execute("layer.new.layer", json!({"name": name})).unwrap();
            s.execute("select.rect", json!({"x": x, "y": x, "width": 10, "height": 10})).unwrap();
            s.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
            ids.push(s.active().unwrap().active_layer.unwrap());
        }
        s.execute("select.deselect", json!({})).unwrap();
        (s, ids[0], ids[1])
    }

    #[test]
    fn group_target_selects_the_outermost_group() {
        let (mut s, a, _) = two_squares();
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        let inner = s.execute("layer.new.groupFromLayers", json!({"name": "Inner"})).unwrap()["layer"].as_u64().unwrap();
        let outer = s.execute("layer.new.groupFromLayers", json!({"name": "Outer"})).unwrap()["layer"].as_u64().unwrap();
        assert_ne!(inner, outer);
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "target": "group"})).unwrap()["layer"], outer);
        assert_eq!(s.active().unwrap().active_layer, Some(LayerId(outer)));
        // Layer mode reaches through the groups to the pixels.
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "target": "layer"})).unwrap()["layer"], a.0);
        // Hiding the outer group hides its layers from the pick.
        s.execute("layer.setProps", json!({"layer": outer, "visible": false})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "select": false})).unwrap()["layer"], bg.0);
    }

    #[test]
    fn a_click_on_a_selected_layer_keeps_the_multi_selection() {
        let (mut s, a, b) = two_squares();
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
        assert_eq!(s.active().unwrap().selected_layers().len(), 2);
        // Clicking A (selected) keeps both so the drag moves both.
        s.execute("layer.pickAt", json!({"x": 5, "y": 5})).unwrap();
        let st = s.active().unwrap();
        assert!(st.is_layer_selected(a) && st.is_layer_selected(b));
        // Clicking the Background (not selected) replaces the selection.
        s.execute("layer.pickAt", json!({"x": 35, "y": 5})).unwrap();
        assert_eq!(s.active().unwrap().selected_layers().len(), 1);
        assert!(!s.active().unwrap().is_layer_selected(a));
        // Shift-click (add) builds a selection up again.
        s.execute("layer.pickAt", json!({"x": 5, "y": 5})).unwrap();
        s.execute("layer.pickAt", json!({"x": 25, "y": 25, "mode": "add"})).unwrap();
        let st = s.active().unwrap();
        assert!(st.is_layer_selected(a) && st.is_layer_selected(b));
    }

    #[test]
    fn hostile_params_are_errors_or_misses_not_panics() {
        let (mut s, _, _) = two_squares();
        assert!(s.execute("layer.pickAt", json!({})).is_err());
        assert!(s.execute("layer.pickAt", json!({"x": "5", "y": 5})).is_err());
        for (x, y) in [(-1e12, 5.0), (1e12, 1e12), (-0.5, -0.5), (40.0, 40.0)] {
            assert_eq!(s.execute("layer.pickAt", json!({"x": x, "y": y})).unwrap()["layer"], Value::Null, "({x}, {y})");
        }
        let mut empty = Session::new();
        assert!(empty.execute("layer.pickAt", json!({"x": 1, "y": 1})).is_err());
    }
}
