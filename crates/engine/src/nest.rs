//! Auto-nesting (Photoshop): a layer belongs to the artboard it lies on. Moving, transforming,
//! pasting or dropping a layer onto another board puts it in that board's group; moving it off
//! every board takes it out. Lock › "Prevent auto-nesting" on the layer, one of its groups or
//! its board keeps it where it is.

use photocraft_doc::{Document, Layer, LayerId};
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
/// (`current`) while it still touches it, else the one it covers most, when more than a tenth of it
/// lies there (Photoshop: 10 of 100 px stays loose, 12 joins). `None`: off every board.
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
    let tenth = overlap(r, r) / 10;
    boards.iter().map(|b| (overlap(&b.2.rect, r), b.0)).filter(|b| b.0 > tenth).max_by_key(|b| b.0).map(|b| b.1)
}

/// The layers beside `id` and its place among them.
fn siblings(doc: &Document, id: LayerId) -> Option<(&[Layer], usize, usize)> {
    let path = doc.path_of(id)?;
    let (&at, parent) = path.split_last()?;
    let sib = if parent.is_empty() { doc.layers.as_slice() } else { doc.layer_at(parent)?.children()? };
    Some((sib, at, path.len()))
}

/// `id` and the layers clipped to it, bottom to top.
pub(crate) fn clip_run(doc: &Document, id: LayerId) -> Vec<LayerId> {
    let Some((sib, at, _)) = siblings(doc, id) else { return vec![id] };
    let clipped = sib.get(at + 1..).unwrap_or_default().iter().take_while(|l| l.clipped);
    std::iter::once(id).chain(clipped.map(|l| l.id)).collect()
}

/// The layer `id` is clipped to.
fn clip_base(doc: &Document, id: LayerId) -> Option<LayerId> {
    let (sib, at, _) = siblings(doc, id)?;
    if !sib.get(at)?.clipped {
        return None;
    }
    sib.get(..at)?.iter().rev().find(|l| !l.clipped).map(|l| l.id)
}

/// After layers were reordered, grouped or deleted: a clipped layer whose base is no longer the one
/// it had is released, and a layer in `moved` that landed inside a clipping group joins it
/// (Photoshop).
pub(crate) fn settle_clips(before: &Document, doc: &mut Document, moved: &[LayerId]) {
    let clipped: Vec<LayerId> = doc.walk().iter().filter(|(_, _, l)| l.clipped).map(|(_, _, l)| l.id).collect();
    let joins: Vec<LayerId> = moved
        .iter()
        .copied()
        .filter(|id| {
            let Some((sib, at, _)) = siblings(doc, *id) else { return false };
            let above = sib.get(at + 1..).unwrap_or_default().iter().find(|l| !moved.contains(&l.id));
            above.is_some_and(|l| l.clipped && clip_base(before, l.id).is_some_and(|b| sib.iter().take(at).any(|s| s.id == b)))
        })
        .collect();
    for id in &joins {
        if let Some(l) = doc.layer_mut(*id) {
            l.clipped = true;
        }
    }
    let lost: Vec<LayerId> =
        clipped.into_iter().filter(|id| before.layer(*id).is_some_and(|l| l.clipped) && clip_base(before, *id) != clip_base(doc, *id)).collect();
    for id in lost {
        if let Some(l) = doc.layer_mut(id) {
            l.clipped = false;
        }
    }
}

/// Where `id` belongs now, when that isn't where it is.
fn destination(before: &Document, doc: &Document, id: LayerId) -> Option<Option<LayerId>> {
    let l = doc.layer(id)?;
    if l.artboard().is_some() || doc.effective_locks(id).artboard {
        return None;
    }
    let depth = doc.path_of(id)?.len();
    let current = doc.artboard_of(id);
    let target = board_for(doc, &layer_bounds(l)?, current);
    if target == current {
        return None;
    }
    // A layer kept in an ordinary group leaves it only when this very change crossed a board edge.
    if depth > 1
        && current.is_none()
        && let Some(old) = before.layer(id).and_then(layer_bounds)
        && board_for(before, &old, None) == target
    {
        return None;
    }
    Some(target)
}

/// Put the layers `ids`, just moved or added, in the artboards they lie on now (on top of what is
/// there). A layer takes the layers clipped to it along; a clipped layer that left its base's
/// board is no longer clipped. When boards moved, loose layers they now cover join them.
/// `before` is the document before the change. Returns whether anything changed boards.
pub fn auto_nest(before: &Document, doc: &mut Document, ids: &[LayerId]) -> bool {
    if !doc.has_artboards() {
        return false;
    }
    let roots = top_level(doc, ids);
    // A clipped layer follows its base when that moved too.
    let moves = roots
        .iter()
        .filter(|id| clip_base(doc, **id).is_none_or(|b| !roots.contains(&b)))
        .filter_map(|id| Some((clip_run(doc, *id), destination(before, doc, *id)?)))
        .collect();
    let moved = relocate(doc, moves);
    settle(before, doc, &roots) || moved
}

/// After boards moved, were resized or were added: layers a changed board no longer touches leave
/// it, and loose layers it now covers join it (Photoshop). `skip`: layers already dealt with.
pub(crate) fn settle(before: &Document, doc: &mut Document, skip: &[LayerId]) -> bool {
    let rects = |d: &Document| d.artboards().iter().map(|b| (b.0, b.2.rect)).collect::<Vec<_>>();
    let old = rects(before);
    let changed: Vec<(LayerId, Rect)> = rects(doc).into_iter().filter(|b| !old.contains(b)).collect();
    if changed.is_empty() {
        return false;
    }
    let mut moves = Vec::new();
    for l in &doc.layers {
        if let Some(rect) = l.artboard().map(|a| a.rect) {
            let Some(was) = changed.iter().any(|b| b.0 == l.id).then(|| old.iter().find(|b| b.0 == l.id)).flatten() else { continue };
            for c in l.children().unwrap_or_default().iter().filter(|c| !c.clipped && !skip.contains(&c.id)) {
                let touched = before.layer(c.id).and_then(layer_bounds).is_some_and(|r| overlap(&was.1, &r) > 0);
                if let Some(r) = layer_bounds(c).filter(|r| touched && overlap(&rect, r) == 0)
                    && !doc.effective_locks(c.id).artboard
                {
                    moves.push((clip_run(doc, c.id), board_for(doc, &r, None)));
                }
            }
        } else if !l.clipped && !l.locks.artboard && !skip.contains(&l.id) && !crate::extra_cmds::is_background(l) {
            let on = layer_bounds(l).and_then(|r| board_for(doc, &r, None));
            if let Some(b) = on.filter(|b| changed.iter().any(|c| c.0 == *b) && !doc.effective_locks(*b).artboard) {
                moves.push((clip_run(doc, l.id), Some(b)));
            }
        }
    }
    relocate(doc, moves)
}

/// Move runs of layers (a layer and what is clipped to it) to the top of a board, or of the
/// document. Nothing changes when that would nest too deep.
fn relocate(doc: &mut Document, moves: Vec<(Vec<LayerId>, Option<LayerId>)>) -> bool {
    if moves.is_empty() {
        return false;
    }
    let saved = doc.layers.clone();
    for (run, target) in moves {
        for (i, id) in run.into_iter().enumerate() {
            let Some(mut layer) = doc.remove(id) else { continue };
            layer.clipped &= i > 0;
            match target.and_then(|b| doc.layer_mut(b)).and_then(Layer::children_mut) {
                Some(children) => children.push(layer),
                None => doc.layers.push(layer),
            }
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
