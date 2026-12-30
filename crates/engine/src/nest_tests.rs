//! Layers join the artboard they are moved, pasted or dropped onto.

use photocraft_doc::{LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// Boards A (0..100) and B (200..300), 100 high, with a red 20×20 square "sq" at (10, 10) in A.
fn session() -> (Session, LayerId, LayerId, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 100, "background": "transparent"})).unwrap();
    let mut board = |name: &str, x: i32| {
        let r = s.execute("layer.new.artboard", json!({"name": name, "rect": [x, 0, 100, 100]})).unwrap();
        LayerId(r["layer"].as_u64().unwrap())
    };
    let (a, b) = (board("A", 0), board("B", 200));
    s.select_layer(a).unwrap();
    s.execute("layer.new.layer", json!({"name": "sq"})).unwrap();
    let sq = active(&s);
    s.edit("paint", |doc, _| {
        doc.layer_mut(sq).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    (s, a, b, sq)
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn board(s: &Session, id: LayerId) -> Option<LayerId> {
    s.active().unwrap().doc.artboard_of(id)
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    crate::layer_multi_cmds::layer_bounds(s.active().unwrap().doc.layer(id).unwrap()).unwrap()
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, p).unwrap()
}

#[test]
fn a_new_layer_goes_inside_the_active_artboard() {
    let (s, a, _, sq) = session();
    assert_eq!(board(&s, sq), Some(a));
}

#[test]
fn moving_a_layer_changes_its_artboard_in_one_step() {
    let (mut s, a, b, sq) = session();
    run(&mut s, "layer.translate", json!({"dx": 200, "dy": 0}));
    assert_eq!(board(&s, sq), Some(b));
    assert_eq!(active(&s), sq);
    s.undo();
    assert_eq!((board(&s, sq), bounds(&s, sq)), (Some(a), Rect::new(10, 10, 30, 30)));
    // Still touching its board: stays. Off every board: out, on top of the stack.
    run(&mut s, "layer.translate", json!({"dx": 75, "dy": 0}));
    assert_eq!(board(&s, sq), Some(a));
    run(&mut s, "layer.translate", json!({"dx": 60, "dy": 0}));
    assert_eq!(board(&s, sq), None);
    assert_eq!(s.active().unwrap().doc.layers.last().map(|l| l.id), Some(sq));
    run(&mut s, "layer.translate", json!({"dx": 60, "dy": 0}));
    assert_eq!(board(&s, sq), Some(b));
}

#[test]
fn the_drag_preview_and_free_transform_nest_too() {
    let (mut s, _, b, sq) = session();
    let shown = crate::layer_multi_cmds::moved(&s.active().unwrap().doc, &[sq], 200, 0).unwrap();
    assert_eq!(shown.artboard_of(sq), Some(b));
    run(&mut s, "edit.transform", json!({"matrix": [1, 0, 0, 1, 200, 0]}));
    assert_eq!(board(&s, sq), Some(b));
}

#[test]
fn the_auto_nesting_lock_and_clipping_groups_are_kept() {
    let (mut s, a, b, sq) = session();
    run(&mut s, "layer.setProps", json!({"locks": {"artboard": true}}));
    run(&mut s, "layer.translate", json!({"dx": 200, "dy": 0}));
    assert_eq!(board(&s, sq), Some(a), "locked against auto-nesting");
    s.undo();
    s.undo();
    let top = LayerId(run(&mut s, "layer.duplicate", json!({}))["layers"][0].as_u64().unwrap_or(active(&s).0));
    run(&mut s, "layer.setProps", json!({"layer": top.0, "clipped": true}));
    run(&mut s, "layer.translate", json!({"layer": sq.0, "dx": 200, "dy": 0}));
    assert_eq!((board(&s, sq), board(&s, top)), (Some(b), Some(b)), "what is clipped to it comes along");
    s.undo();
    crate::layer_multi_cmds::set_selection(&mut s, vec![sq, top], Some(top), None).unwrap();
    run(&mut s, "layer.translate", json!({"dx": 200, "dy": 0}));
    assert_eq!((board(&s, sq), board(&s, top)), (Some(b), Some(b)));
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layer(b).unwrap().children().unwrap().iter().map(|l| l.id).collect::<Vec<_>>(), vec![sq, top]);
}

#[test]
fn a_layer_in_an_ordinary_group_is_left_there_by_a_nudge() {
    let (mut s, _, b, sq) = session();
    run(&mut s, "layer.translate", json!({"dx": 130, "dy": 0}));
    run(&mut s, "layer.groupLayers", json!({}));
    let g = active(&s);
    run(&mut s, "layer.translate", json!({"layer": sq.0, "dx": 5, "dy": 0}));
    assert_eq!(s.active().unwrap().doc.path_of(sq).unwrap().len(), 2);
    assert!(s.active().unwrap().doc.layer(g).is_some());
    run(&mut s, "layer.translate", json!({"layer": sq.0, "dx": 70, "dy": 0}));
    assert_eq!(board(&s, sq), Some(b));
}

#[test]
fn paste_lands_on_the_artboard_being_worked_on() {
    let (mut s, a, b, sq) = session();
    run(&mut s, "edit.copy", json!({}));
    // Another board selected: centred there.
    s.select_layer(b).unwrap();
    run(&mut s, "edit.paste", json!({}));
    let id = active(&s);
    assert_eq!((board(&s, id), bounds(&s, id)), (Some(b), Rect::new(240, 40, 260, 60)));
    // In place: the same spot on that board.
    s.select_layer(b).unwrap();
    run(&mut s, "edit.pasteSpecial.pasteInPlace", json!({}));
    let id = active(&s);
    assert_eq!((board(&s, id), bounds(&s, id)), (Some(b), Rect::new(210, 10, 230, 30)));
    // A layer of board A is active but B is what's on screen.
    s.select_layer(sq).unwrap();
    run(&mut s, "edit.paste", json!({"view": [190, 0, 310, 100], "center": [250, 50]}));
    assert_eq!(board(&s, active(&s)), Some(b));
    // Its own board, in view: centered there too.
    s.select_layer(sq).unwrap();
    run(&mut s, "edit.paste", json!({"view": [0, 0, 400, 100]}));
    let id = active(&s);
    assert_eq!((board(&s, id), bounds(&s, id)), (Some(a), Rect::new(40, 40, 60, 60)));
}

#[test]
fn copying_whole_layers_pastes_them_as_layers() {
    let (mut s, _, b, sq) = session();
    run(&mut s, "layer.smartObjects.convertToSmartObject", json!({}));
    let smart = active(&s);
    s.select_layer(smart).unwrap();
    run(&mut s, "layer.duplicate", json!({}));
    let second = active(&s);
    crate::layer_multi_cmds::set_selection(&mut s, vec![smart, second], Some(second), None).unwrap();
    run(&mut s, "edit.copy", json!({}));
    s.select_layer(b).unwrap();
    run(&mut s, "edit.paste", json!({}));
    let st = s.active().unwrap();
    let kids = st.doc.layer(b).unwrap().children().unwrap();
    assert_eq!(kids.len(), 2);
    assert!(kids.iter().all(|l| matches!(l.content, LayerContent::Smart(_)) && l.id != sq));
    assert_eq!(st.selected_layers().len(), 2);
}

#[test]
fn panel_moves_between_boards_bring_the_pixels_along() {
    let (mut s, a, b, sq) = session();
    run(&mut s, "layer.moveTo", json!({"layer": sq.0, "target": b.0, "position": "into"}));
    assert_eq!((board(&s, sq), bounds(&s, sq)), (Some(b), Rect::new(210, 10, 230, 30)));
    // Reordering beside a board only takes it out.
    run(&mut s, "layer.moveTo", json!({"layer": sq.0, "target": a.0, "position": "above"}));
    assert_eq!((board(&s, sq), bounds(&s, sq)), (None, Rect::new(210, 10, 230, 30)));
}

#[test]
fn odd_views_are_ignored() {
    let (mut s, ..) = session();
    run(&mut s, "edit.copy", json!({}));
    for v in [json!(null), json!([1, 2]), json!(["a", 0, 0, 0]), json!([5, 5, 5, 5]), json!([1e300, -1e300, 1e300, 1e300])] {
        assert!(s.execute("edit.paste", json!({"view": v})).is_ok());
    }
}

/// Bryan's sky: a layer painted wider than its artboard isn't what a click on another board hits.
#[test]
fn a_click_ignores_what_an_artboard_cuts_off() {
    let (mut s, a, b, sq) = session();
    s.select_layer(b).unwrap();
    run(&mut s, "layer.new.layer", json!({"name": "sky"}));
    let sky = active(&s);
    s.edit("paint", |doc, _| {
        doc.layer_mut(sky).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 400, 100), &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    assert_eq!((board(&s, sq), board(&s, sky)), (Some(a), Some(b)));
    let mut at = |x: i32| run(&mut s, "layer.pickAt", json!({"x": x, "y": 20, "select": false}))["layer"].clone();
    assert_eq!(at(20), json!(sq.0), "the square on A, not B's sky over it");
    assert_eq!(at(250), json!(sky.0));
    assert_eq!(at(150), Value::Null, "between the boards there is nothing");
}

/// Measured in Photoshop 2026: a layer in the gap that only grazes the next board stays loose.
#[test]
fn a_layer_grazing_a_board_stays_loose() {
    let (mut s, _, b, sq) = session();
    run(&mut s, "layer.translate", json!({"dx": 172, "dy": 0}));
    assert_eq!((bounds(&s, sq).x1, board(&s, sq)), (202, None), "a tenth of it");
    run(&mut s, "layer.translate", json!({"dx": 4, "dy": 0}));
    assert_eq!(board(&s, sq), Some(b));
}
