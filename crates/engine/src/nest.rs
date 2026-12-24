//! Auto-nesting (Photoshop): a layer belongs to the artboard it lies on. Moving, transforming,
//! pasting or dropping a layer onto another board puts it in that board's group; moving it off
//! every board takes it out. Lock › "Prevent auto-nesting" on the layer, one of its groups or
//! its board keeps it where it is.

use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::Value;

use crate::layer_multi_cmds::{layer_bounds, top_level};

fn overlap(a: &Rect, b: &Rect) -> i64 {
    let r = a.intersect(b);
    if r.is_empty() { 0 } else { i64::from(r.width()) * i64::from(r.height()) }
}

fn center(r: &Rect) -> (f64, f64) {
    ((f64::from(r.x0) + f64::from(r.x1)) / 2.0, (f64::from(r.y0) + f64::from(r.y1)) / 2.0)
}

fn holds(r: &Rect, (x, y): (f64, f64)) -> bool {
    x >= f64::from(r.x0) && x < f64::from(r.x1) && y >= f64::from(r.y0) && y < f64::from(r.y1)
}

/// The artboard something covering `r` lies on: the one under its centre, else the one it is in
/// (`current`) while it still touches it, else the one it covers most. `None`: off every board.
pub fn board_for(doc: &Document, r: &Rect, current: Option<LayerId>) -> Option<LayerId> {
    let boards = doc.artboards();
    let c = center(r);
    let cur = boards.iter().find(|b| Some(b.0) == current).map(|b| (b.0, b.2.rect));
    if let Some((id, rect)) = cur
        && holds(&rect, c)
    {
        return Some(id);
    }
    if let Some(b) = boards.iter().rev().find(|b| holds(&b.2.rect, c)) {
        return Some(b.0);
    }
    if let Some((id, rect)) = cur
        && overlap(&rect, r) > 0
    {
        return Some(id);
    }
    boards.iter().map(|b| (overlap(&b.2.rect, r), b.0)).filter(|b| b.0 > 0).max_by_key(|b| b.0).map(|b| b.1)
}

/// Where `id` belongs now, when that isn't where it is.
fn destination(before: &Document, doc: &Document, roots: &[LayerId], id: LayerId) -> Option<Option<LayerId>> {
    let l = doc.layer(id)?;
    if l.artboard().is_some() || doc.effective_locks(id).artboard {
        return None;
    }
    let path = doc.path_of(id)?;
    let (&at, parent) = path.split_last()?;
    let siblings: &[Layer] = if parent.is_empty() {
        &doc.layers
    } else {
        match &doc.layer_at(parent)?.content {
            LayerContent::Group(g) => &g.children,
            _ => return None,
        }
    };
    // A clipping group stays together: it changes boards only when all of it moved, by its base.
    let mut base = at;
    while base > 0 && siblings.get(base).is_some_and(|l| l.clipped) {
        base -= 1;
    }
    let clipped = siblings.get(base + 1..).unwrap_or_default().iter().take_while(|l| l.clipped).count();
    let run = siblings.get(base..=base + clipped)?;
    if !run.iter().all(|l| roots.contains(&l.id)) {
        return None;
    }
    let base = run.first()?;
    let current = doc.artboard_of(id);
    let target = board_for(doc, &layer_bounds(base)?, current);
    if target == current {
        return None;
    }
    // A layer kept in an ordinary group leaves it only when this very change crossed a board edge.
    if path.len() > 1
        && current.is_none()
        && let Some(old) = before.layer(base.id).and_then(layer_bounds)
        && board_for(before, &old, None) == target
    {
        return None;
    }
    Some(target)
}

/// Put the layers `ids`, just moved or added, in the artboards they lie on now (on top of what is
/// there). `before` is the document before the change. Returns whether anything changed boards.
pub fn auto_nest(before: &Document, doc: &mut Document, ids: &[LayerId]) -> bool {
    if !doc.has_artboards() {
        return false;
    }
    let roots = top_level(doc, ids);
    let moves: Vec<(LayerId, Option<LayerId>)> = roots.iter().filter_map(|id| Some((*id, destination(before, doc, &roots, *id)?))).collect();
    if moves.is_empty() {
        return false;
    }
    let saved = doc.layers.clone();
    // Layers leaving the boards land just above the board they were in, in their old order.
    let mut above: Vec<(LayerId, LayerId)> = Vec::new();
    for (id, target) in moves {
        let from = doc.artboard_of(id);
        let Some(layer) = doc.remove(id) else { continue };
        if let Some(children) = target.and_then(|b| doc.layer_mut(b)).and_then(Layer::children_mut) {
            children.push(layer);
            continue;
        }
        let after = from.map(|b| above.iter().rev().find(|a| a.0 == b).map_or(b, |a| a.1));
        let at = after.and_then(|a| doc.layers.iter().position(|l| l.id == a)).map_or(doc.layers.len(), |i| i + 1);
        doc.layers.insert(at, layer);
        if let Some(b) = from {
            above.push((b, id));
        }
    }
    if doc.max_group_depth() > photocraft_doc::MAX_GROUP_DEPTH {
        doc.layers = saved;
        return false;
    }
    true
}

/// A layer dragged in the Layers panel into another artboard keeps its place relative to the board
/// (centred there when it would still miss it), so it shows up instead of being cut off.
pub(crate) fn follow_board(before: &Document, doc: &mut Document, id: LayerId) -> crate::Result<()> {
    let board = |d: &Document| d.artboard_of(id).and_then(|b| d.layer(b)).and_then(Layer::artboard).map(|a| a.rect);
    let (Some(to), Some(r)) = (board(doc), doc.layer(id).filter(|l| l.artboard().is_none()).and_then(layer_bounds)) else { return Ok(()) };
    let locks = doc.effective_locks(id);
    if overlap(&to, &r) > 0 || locks.position || locks.all {
        return Ok(());
    }
    let mut d = board(before).map_or((0, 0), |from| (to.x0 - from.x0, to.y0 - from.y0));
    if overlap(&to, &r.translate(d.0, d.1)) == 0 {
        let (a, b) = (center(&to), center(&r));
        d = ((a.0 - b.0).round() as i32, (a.1 - b.1).round() as i32);
    }
    crate::layer_multi_cmds::move_layers(doc, &[(id, d.0, d.1)])
}

/// A `"view": [x0, y0, x1, y1]` param: the part of the document on screen.
pub(crate) fn view_param(p: &Value) -> Option<Rect> {
    let v: Vec<f64> = p.get("view")?.as_array()?.iter().filter_map(Value::as_f64).filter(|v| v.is_finite()).collect();
    let [x0, y0, x1, y1] = v[..] else { return None };
    let c = |v: f64| v.clamp(-1e7, 1e7) as i32;
    let r = Rect::new(c(x0), c(y0), c(x1), c(y1));
    (!r.is_empty()).then_some(r)
}

/// Where something new goes in a document with artboards: the board being worked on (the active
/// layer's, unless it is mostly scrolled away; then the one in view) and its visible part.
pub(crate) fn landing(doc: &Document, active: Option<LayerId>, view: Option<Rect>) -> Option<(Rect, Rect)> {
    let rect_of = |id: LayerId| doc.layer(id).and_then(Layer::artboard).map(|a| a.rect);
    let current = active.and_then(|a| doc.artboard_of(a)).and_then(rect_of);
    let Some(v) = view else { return current.map(|r| (r, r)) };
    let area = |r: &Rect| i64::from(r.width()) * i64::from(r.height());
    let mostly = current.filter(|r| overlap(r, &v).saturating_mul(4) >= area(r).min(area(&v)).max(1));
    let board = mostly.or_else(|| board_for(doc, &v, None).and_then(rect_of))?;
    Some((board, board.intersect(&v)))
}

#[cfg(test)]
#[path = "nest_tests.rs"]
mod tests;
