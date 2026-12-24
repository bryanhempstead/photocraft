//! The "Edge" option of the Object Selection, Quick Selection and Magic Wand tools: how far inside
//! (below 0) or outside (above 0) the found outline the selection ends, in pixels, so a cut-out
//! leaves no rim of what was around it. The outline as found is kept beside the document, so
//! changing the option, or adding to the selection, starts from it instead of trimming twice.

use photocraft_algo::matting::region_surface;
use photocraft_algo::selection::{Region, SelectionMode, combine_region, contract, expand, mask_from_surface};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{DocState, EngineError, Result, Session};

const MAX: f64 = 100.0;
const TILE: i32 = 256;

/// The selection as the tools found it, while the document still shows it with its edge moved.
#[derive(Clone, Debug)]
pub struct SelectionEdge {
    found: Surface,
    shown: Surface,
}

/// The `edge` param, in pixels.
pub(crate) fn param(cmd: &str, p: &Value) -> Result<Option<f32>> {
    match p.get("edge") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64().filter(|v| v.abs() <= MAX) {
            Some(v) => Ok(Some(v as f32)),
            None => Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("edge must be a number in -{MAX}..{MAX}") }),
        },
    }
}

/// The outline as found behind the current selection, if nothing else changed the selection since.
fn found(d: &DocState) -> Option<&Surface> {
    d.selection_edge.as_ref().filter(|e| d.doc.selection.as_ref() == Some(&e.shown)).map(|e| &e.found)
}

/// `s` with its edge moved by `px` pixels; the canvas edge isn't a selection edge. `None`: nothing
/// is left. Only tiles near the outline are computed.
fn moved(s: &Surface, canvas: Rect, px: f32) -> Option<Surface> {
    let pad = px.abs().ceil() as i32 + 2;
    let area = s.content_bounds().inflate(pad).intersect(&canvas);
    if area.is_empty() {
        return None;
    }
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut mask = vec![0u8; w.checked_mul(h)?];
    for ty in (area.y0..area.y1).step_by(TILE as usize) {
        for tx in (area.x0..area.x1).step_by(TILE as usize) {
            let tile = Rect::new(tx, ty, (tx + TILE).min(area.x1), (ty + TILE).min(area.y1));
            // Past the canvas the selection goes on as at its edge.
            let (big, inside) = (tile.inflate(pad), tile.inflate(pad).intersect(&canvas));
            let (bw, bh, iw) = (big.width() as usize, big.height() as usize, inside.width() as usize);
            let read = mask_from_surface(Some(s), inside);
            let first = read.first().copied().unwrap_or(0.0);
            let flat = (first == 0.0 || first == 1.0) && read.iter().all(|v| *v == first);
            let out = if flat {
                vec![first; bw * bh]
            } else {
                let at = |x: i32, y: i32| {
                    let (x, y) = (x.clamp(inside.x0, inside.x1 - 1) - inside.x0, y.clamp(inside.y0, inside.y1 - 1) - inside.y0);
                    read.get(y as usize * iw + x as usize).copied().unwrap_or(0.0)
                };
                let m: Vec<f32> = (big.y0..big.y1).flat_map(|y| (big.x0..big.x1).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect();
                if px < 0.0 { contract(&m, bw, bh, -px) } else { expand(&m, bw, bh, px) }
            };
            for y in tile.y0..tile.y1 {
                let src = (y - big.y0) as usize * bw + pad as usize;
                let dst = (y - area.y0) as usize * w + (tile.x0 - area.x0) as usize;
                let n = tile.width() as usize;
                if let (Some(a), Some(b)) = (out.get(src..src + n), mask.get_mut(dst..dst + n)) {
                    for (v, o) in a.iter().zip(b) {
                        *o = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
            }
        }
    }
    mask.iter().any(|v| *v > 0).then(|| region_surface(&Region { bbox: area, mask }))
}

/// A tool found `region`: combine it with the selection by `m`, its edge moved by `edge` pixels, as
/// one history step. Returns whether anything is selected.
pub(crate) fn select(s: &mut Session, label: &str, region: Option<&Region>, m: SelectionMode, edge: Option<f32>) -> Result<bool> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let old = d.doc.selection.clone();
    let px = edge.unwrap_or(0.0);
    let base = match (edge, found(d)) {
        (Some(_), Some(f)) => Some(f.clone()),
        _ => None,
    };
    let new = if edge.is_none() {
        combine_region(old.as_ref(), region, m).map(|s| (s.clone(), s))
    } else if m == SelectionMode::Replace || old.is_none() || base.is_some() {
        // All of it was found by these tools: one outline, moved as a whole (no seams between strokes).
        combine_region(base.as_ref().or(old.as_ref()), region, m).map(|f| (moved(&f, canvas, px).unwrap_or_else(|| f.clone()), f))
    } else {
        // The rest was made some other way and stays as it is.
        let sign = if m == SelectionMode::Subtract { -px } else { px };
        let part = region.and_then(|r| moved(&region_surface(r), canvas, sign)).map(|p| {
            let bbox = p.content_bounds();
            let mask = mask_from_surface(Some(&p), bbox).iter().map(|v| (v * 255.0).round() as u8).collect();
            Region { bbox, mask }
        });
        combine_region(old.as_ref(), part.as_ref().or(region), m).map(|s| (s.clone(), s))
    };
    store(s, label, new)
}

fn store(s: &mut Session, label: &str, new: Option<(Surface, Surface)>) -> Result<bool> {
    let shown = new.as_ref().map(|n| n.0.clone());
    s.edit(label, |doc, _| {
        doc.selection = shown;
        Ok(())
    })?;
    let any = new.is_some();
    if let Some(d) = s.active_mut() {
        d.selection_edge = new.map(|(shown, found)| SelectionEdge { found, shown });
    }
    Ok(any)
}

/// `select.edge`: move the edge of the current selection, measured from the outline as found.
fn set_edge(s: &mut Session, p: &Value) -> Result<Value> {
    let px = param("select.edge", p)?.ok_or_else(|| EngineError::BadParams { cmd: "select.edge".into(), msg: "missing `edge`".into() })?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let from = found(d).or(d.doc.selection.as_ref()).cloned().ok_or_else(|| EngineError::Other("no selection".into()))?;
    let shown = moved(&from, d.doc.bounds(), px).ok_or_else(|| EngineError::Other("nothing would be left of the selection".into()))?;
    store(s, "Selection Edge", Some((shown, from)))?;
    Ok(json!({ "selected": true }))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "select.edge",
        label: "Selection Edge",
        menu: &[],
        shortcut: None,
        params: r##"{"edge":-100..100} (pixels from the outline the selection tools found: below 0 cuts in tighter, above 0 reaches further out)"##,
        enabled: |s| s.active().filter(|d| d.doc.selection.is_some()).map(|_| ()).ok_or_else(|| "no selection".into()),
        journal: true,
        run: set_edge,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 700×60 white page with a red 400×40 bar from (150, 10): wider than one tile.
    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 700, "height": 60, "background": "white"})).unwrap();
        s.execute("select.rect", json!({"x": 150, "y": 10, "width": 400, "height": 40})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s
    }

    fn wand(s: &mut Session, x: i32, mode: &str, edge: Value) {
        s.execute("select.magicWand", json!({"x": x, "y": 30, "antiAlias": false, "mode": mode, "edge": edge})).unwrap();
    }

    fn bounds(s: &Session) -> Rect {
        s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds()
    }

    #[test]
    fn the_edge_moves_in_and_out_from_the_found_outline() {
        let mut s = session();
        wand(&mut s, 300, "replace", json!(-3));
        assert_eq!(bounds(&s), Rect::new(153, 13, 547, 47));
        // Not from where it is now: from the outline, both ways, and back exactly.
        for (edge, want) in [(-5, Rect::new(155, 15, 545, 45)), (4, Rect::new(146, 6, 554, 54)), (0, Rect::new(150, 10, 550, 50))] {
            s.execute("select.edge", json!({"edge": edge, "coalesce": "e"})).unwrap();
            assert_eq!(bounds(&s), want, "{edge}");
        }
        // One undo step for the whole drag.
        s.undo();
        assert_eq!(bounds(&s), Rect::new(153, 13, 547, 47));
    }

    #[test]
    fn a_cut_out_brings_nothing_of_the_background() {
        let mut s = session();
        wand(&mut s, 300, "replace", json!(-1));
        let sel = s.active().unwrap().doc.selection.clone().unwrap();
        let px = s.active().unwrap().doc.layers[0].surface().unwrap().clone();
        let mut row = vec![[0.0f32; 4]; 700];
        px.read_rgba_into(Rect::new(0, 30, 700, 31), &mut row);
        for (x, m) in mask_from_surface(Some(&sel), Rect::new(0, 30, 700, 31)).iter().enumerate() {
            assert!(*m == 0.0 || row[x][1] < 0.01, "white at {x}");
        }
    }

    #[test]
    fn the_canvas_edge_is_not_an_outline_and_the_background_can_grow_into_the_object() {
        let mut s = session();
        wand(&mut s, 5, "replace", json!(-2));
        assert_eq!(bounds(&s), Rect::new(0, 0, 700, 60), "the page's own edge stays selected");
        s.execute("select.edge", json!({"edge": 2})).unwrap();
        let m = mask_from_surface(s.active().unwrap().doc.selection.as_ref(), Rect::new(148, 30, 156, 31));
        assert_eq!(m, [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0], "two pixels into the bar");
    }

    #[test]
    fn adding_never_trims_twice_and_leaves_other_selections_alone() {
        let mut s = session();
        wand(&mut s, 300, "replace", json!(-3));
        wand(&mut s, 300, "add", json!(-3));
        assert_eq!(bounds(&s), Rect::new(153, 13, 547, 47));
        s.execute("select.rect", json!({"x": 10, "y": 20, "width": 20, "height": 20})).unwrap();
        wand(&mut s, 300, "add", json!(-3));
        let sel = s.active().unwrap().doc.selection.clone();
        assert_eq!(mask_from_surface(sel.as_ref(), Rect::new(10, 20, 30, 40)), vec![1.0; 400], "the marquee is untouched");
        assert_eq!(bounds(&s), Rect::new(10, 13, 547, 47));
    }

    #[test]
    fn hostile_values_are_refused_and_a_thin_selection_survives() {
        let mut s = session();
        assert!(s.execute("select.edge", json!({"edge": -1})).is_err(), "no selection");
        wand(&mut s, 300, "replace", json!(-50));
        assert_eq!(bounds(&s), Rect::new(150, 10, 550, 50), "trimmed to nothing: left as found");
        for bad in [json!(1e9), json!("x"), json!(-101)] {
            assert!(s.execute("select.edge", json!({"edge": bad})).is_err());
        }
        assert!(s.execute("select.edge", json!({"edge": -60})).is_err());
        assert_eq!(bounds(&s), Rect::new(150, 10, 550, 50));
    }
}
