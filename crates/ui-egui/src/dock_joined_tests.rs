//! The Photoshop workspace: one Color … Layers column, an icon rail that opens the other panels.

use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::*;

fn harness(layers: usize) -> Harness<'static, PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    for _ in 0..layers {
        app.run("layer.new.layer", json!({})).unwrap();
    }
    app.sync_views();
    app.ui.theme = crate::theme::ThemeKind::ProMedium;
    app.ui.workspace = PHOTOSHOP.into();
    crate::menus::apply_workspace(&mut app);
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, app.ui.theme);
        app
    });
    h.run_steps(5);
    h
}

fn column(h: &Harness<'static, PhotocraftApp>) -> Rect {
    last_rects(&h.ctx).first().map(|r| r.1).expect("the column is drawn")
}

fn pointer(h: &mut Harness<'static, PhotocraftApp>, pos: Pos2, button: Option<(PointerButton, bool)>) {
    h.event(match button {
        Some((button, pressed)) => Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE },
        None => Event::PointerMoved(pos),
    });
    h.run_steps(1);
}

fn drag(h: &mut Harness<'static, PhotocraftApp>, from: Pos2, to: Pos2) {
    pointer(h, from, None);
    pointer(h, from, Some((PointerButton::Primary, true)));
    for i in 1..=6 {
        pointer(h, from + (to - from) * (i as f32 / 6.0), None);
    }
    pointer(h, to, Some((PointerButton::Primary, false)));
    h.run_steps(3);
}

fn invoke(h: &mut Harness<'static, PhotocraftApp>, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(3);
}

#[test]
fn layers_fills_one_column_whose_left_edge_resizes_it() {
    let mut h = harness(3);
    let r = column(&h);
    assert!(r.height() > 750.0, "{r:?}");
    assert_eq!(last_strips(&h.ctx)[0].tabs.len(), 5, "Color, Swatches, Gradients, Patterns, Layers");
    for dx in [-200.0, 260.0] {
        let before = column(&h);
        let edge = pos2(before.left() - 2.0, 500.0);
        drag(&mut h, edge, edge + vec2(dx, 0.0));
        let now = column(&h);
        assert!((before.width() - now.width() - dx).abs() < 12.0, "{dx}: {before:?} -> {now:?}");
    }
}

#[test]
fn layers_can_be_closed_and_brought_back() {
    let mut h = harness(1);
    invoke(&mut h, "window.panel.layers");
    assert!(!h.state().ui.panels.layers);
    assert_eq!(last_strips(&h.ctx)[0].tabs.len(), 4);
    invoke(&mut h, "window.panel.layers");
    assert!(joined_showing(h.state(), Group::Layers, 0));
    // Collapsed to icons, the canvas gets the room and Layers opens beside the rail.
    let wide = h.state().last_canvas_rect.width();
    h.state_mut().ui.dock.iconic = true;
    h.run_steps(3);
    assert!(h.state().last_canvas_rect.width() > wide + 200.0);
    invoke(&mut h, "window.panel.layers");
    assert_eq!(h.state().ui.dock.flyout, Some((Group::Layers, 0)));
    invoke(&mut h, "window.panel.layers");
    assert_eq!(h.state().ui.dock.flyout, None);
}

#[test]
fn right_clicking_the_tabs_opens_the_menu_with_close() {
    use egui_kittest::kittest::Queryable;
    let mut h = harness(1);
    let tab = last_strips(&h.ctx)[0].tabs[4].1.center();
    pointer(&mut h, tab, None);
    pointer(&mut h, tab, Some((PointerButton::Secondary, true)));
    pointer(&mut h, tab, Some((PointerButton::Secondary, false)));
    h.run_steps(4);
    h.get_by_label("Close Layers").click();
    h.run_steps(4);
    assert!(!h.state().ui.panels.layers);
}

#[test]
fn every_other_panel_opens_beside_the_rail() {
    let mut h = harness(1);
    let canvas = h.state().last_canvas_rect;
    for (id, want) in [
        ("window.panel.properties", (Group::Properties, 0)),
        ("window.panel.adjustments", (Group::Properties, 1)),
        ("window.panel.history", (Group::History, 0)),
        ("window.panel.actions", (Group::History, 1)),
        ("window.panel.channels", (Group::Layers, 1)),
        ("window.panel.paths", (Group::Layers, 2)),
        ("window.panel.character", (Group::Character, 0)),
        ("window.panel.navigator", (Group::Navigator, 0)),
    ] {
        invoke(&mut h, id);
        assert_eq!(h.state().ui.dock.flyout, Some(want), "{id}");
        assert_eq!(crate::menus::checked(h.state(), id), Some(true), "{id}");
        assert!(joined_showing(h.state(), Group::Layers, 0), "{id}: Layers stays");
        assert_eq!(h.state().last_canvas_rect, canvas, "{id}: over the canvas, nothing moves");
    }
    invoke(&mut h, "window.panel.swatches");
    assert!(h.state().ui.dock.color_front && !joined_showing(h.state(), Group::Layers, 0));
}

#[test]
fn an_older_remembered_layout_moves_to_the_photoshop_workspace_once() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.edit(|p| p.panel_layout = json!({"workspace": "Essentials", "panels": Panels::default(), "dock": {"collapsed": []}}));
    restore(&mut app);
    assert!(app.ui.dock.joined && app.ui.workspace == PHOTOSHOP);
    crate::workspace_ui::menu(&mut app, "window.workspace.select", &json!({"name": "Essentials"})).unwrap().unwrap();
    assert!(!app.ui.dock.joined);
    let now = snapshot(&app);
    app.session.prefs.edit(|p| p.panel_layout = now);
    restore(&mut app);
    assert!(!app.ui.dock.joined, "a choice made since is kept");
}

#[test]
fn holding_a_dragged_layer_at_the_bottom_scrolls_the_list() {
    let mut h = harness(60);
    let row = |h: &Harness<'static, PhotocraftApp>, n: usize| {
        let id = h.state().session.active().unwrap().doc.layers[n].id.0;
        crate::layer_row_ui::recorded(&h.ctx).iter().find(|r| r.layer == id).map(|r| r.row)
    };
    let r = column(&h);
    let top = row(&h, 60).expect("the top layer is in view");
    assert!(row(&h, 0).is_none_or(|b| b.top() > r.bottom()), "the bottom layer starts out of view");
    let hold = pos2(top.center().x, r.bottom() - 60.0);
    pointer(&mut h, top.center(), None);
    pointer(&mut h, top.center(), Some((PointerButton::Primary, true)));
    pointer(&mut h, top.center() + vec2(0.0, 30.0), None);
    pointer(&mut h, hold, None);
    h.run_steps(240);
    let bottom = row(&h, 0).expect("scrolled to the bottom layer");
    assert!(bottom.bottom() < r.bottom(), "{bottom:?} in {r:?}");
    // Dropped there, it lands at the bottom of the stack; then the top edge scrolls back up.
    let dragged = h.state().session.active().unwrap().doc.layers[60].id;
    let at = row(&h, 2).unwrap().center();
    pointer(&mut h, at, None);
    pointer(&mut h, at, Some((PointerButton::Primary, false)));
    h.run_steps(3);
    let pos = h.state().session.active().unwrap().doc.layers.iter().position(|l| l.id == dragged).unwrap();
    assert!(pos <= 5, "dropped near the bottom: {pos}");
}

#[test]
fn v_picks_the_move_tool_and_shows_the_plain_arrow() {
    let mut h = harness(1);
    h.state_mut().ui.tool = crate::state::Tool::Brush;
    h.key_press(egui::Key::V);
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, crate::state::Tool::Move);
    let c = h.state().last_canvas_rect.center();
    pointer(&mut h, c, None);
    h.run_steps(2);
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::Default);
}

#[test]
fn the_toolbar_is_one_column_at_laptop_height() {
    let mut h = harness(1);
    let one = h.state().last_canvas_rect.left();
    h.state_mut().ui.dock.wide_toolbar = true;
    h.run_steps(3);
    assert!(h.state().last_canvas_rect.left() > one + 20.0);
}

/// Boards A (0..100) and B (1900..2000) with a painted square in A; zoomed in on A.
fn boards() -> (Harness<'static, PhotocraftApp>, photocraft_doc::LayerId, photocraft_doc::LayerId, photocraft_doc::LayerId) {
    let mut h = harness(0);
    let app = h.state_mut();
    app.run("file.new", json!({"width": 2000, "height": 100, "background": "transparent"})).unwrap();
    let mut board =
        |x: i32| photocraft_doc::LayerId(app.run("layer.new.artboard", json!({"name": "B", "rect": [x, 0, 100, 100]})).unwrap()["layer"].as_u64().unwrap());
    let (a, b) = (board(0), board(1900));
    app.run("layer.select", json!({"layer": a.0})).unwrap();
    app.run("layer.new.layer", json!({"name": "sq"})).unwrap();
    let sq = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(sq).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(20, 20, 80, 80), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Move;
    app.ui.extras.snap = false;
    h.run_steps(4);
    let i = h.state().session.active_index().unwrap();
    let v = &mut h.state_mut().ui.views[i];
    (v.zoom, v.center) = (2.0, [50.0, 50.0]);
    h.run_steps(3);
    (h, a, b, sq)
}

fn row_of(h: &Harness<'static, PhotocraftApp>, id: photocraft_doc::LayerId) -> Option<Rect> {
    crate::layer_row_ui::recorded(&h.ctx).iter().find(|r| r.layer == id.0).map(|r| r.row)
}

fn board_of(h: &Harness<'static, PhotocraftApp>, id: photocraft_doc::LayerId) -> Option<photocraft_doc::LayerId> {
    h.state().session.active().unwrap().doc.artboard_of(id)
}

#[test]
fn a_layer_dropped_anywhere_on_an_artboard_row_goes_into_it() {
    for f in [0.1, 0.5, 0.9] {
        let (mut h, a, b, sq) = boards();
        assert_eq!(board_of(&h, sq), Some(a));
        let (from, to) = (row_of(&h, sq).unwrap(), row_of(&h, b).unwrap());
        drag(&mut h, from.center(), pos2(to.center().x, to.top() + to.height() * f));
        assert_eq!(board_of(&h, sq), Some(b), "dropped at {f} of the row");
    }
}

#[test]
fn holding_a_drag_at_the_canvas_edge_scrolls_to_the_next_artboard() {
    let (mut h, a, b, sq) = boards();
    let i = h.state().session.active_index().unwrap();
    let canvas = h.state().last_canvas_rect;
    let from = canvas.center();
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some((PointerButton::Primary, true)));
    pointer(&mut h, from + vec2(30.0, 0.0), None);
    h.run_steps(10);
    assert_eq!(h.state().ui.views[i].center, [50.0, 50.0], "no scrolling away from the edges");
    let edge = pos2(canvas.right() - 24.0, from.y);
    pointer(&mut h, edge, None);
    let mut left = 4000;
    while h.state().ui.views[i].center[0] < 1900.0 && left > 0 {
        h.run_steps(1);
        left -= 1;
    }
    assert!(left > 0, "scrolled to {:?}", h.state().ui.views[i].center);
    assert_eq!(board_of(&h, sq), Some(a), "nothing is committed while it is held");
    // Back off the edge over board B: the scrolling stops there.
    let at = h.state().ui.views[i].center;
    let over = from + vec2((1950.0 - at[0]) * 2.0, 0.0);
    pointer(&mut h, over, None);
    pointer(&mut h, over, Some((PointerButton::Primary, false)));
    h.run_steps(3);
    assert_eq!(h.state().ui.views[i].center, at);
    assert_eq!(board_of(&h, sq), Some(b));
}

#[test]
fn clicking_the_active_object_opens_its_closed_artboard_in_the_layers_panel() {
    let (mut h, a, _, sq) = boards();
    h.state_mut().run("layer.setExpanded", json!({"layer": a.0, "expanded": false})).unwrap();
    h.run_steps(3);
    assert!(row_of(&h, sq).is_none(), "its artboard is closed");
    let c = h.state().last_canvas_rect.center();
    pointer(&mut h, c, None);
    pointer(&mut h, c, Some((PointerButton::Primary, true)));
    pointer(&mut h, c, Some((PointerButton::Primary, false)));
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(sq));
    let r = row_of(&h, sq).expect("its row is listed");
    assert!(column(&h).contains_rect(r));
}

/// Preferences › Workspace › Auto-Collapse Iconic Panels.
#[test]
fn a_panel_opened_from_the_rail_closes_on_a_press_elsewhere_only_when_asked() {
    for auto in [true, false] {
        let mut h = harness(1);
        h.state_mut().run("prefs.set", json!({"path": "workspace.autoCollapseIconPanels", "value": auto})).unwrap();
        show_joined(h.state_mut(), Group::History, 0, true);
        h.run_steps(5);
        let open = Some((Group::History, 0));
        assert_eq!(h.state().ui.dock.flyout, open);
        // A press inside it keeps it open.
        let inside = h.ctx.memory(|m| m.area_rect(egui::Id::new("dock-flyout"))).expect("flyout drawn").center();
        pointer(&mut h, inside, None);
        pointer(&mut h, inside, Some((PointerButton::Primary, true)));
        pointer(&mut h, inside, Some((PointerButton::Primary, false)));
        h.run_steps(2);
        assert_eq!(h.state().ui.dock.flyout, open, "auto {auto}");
        let canvas = h.state().last_canvas_rect;
        let away = canvas.left_center() + vec2(40.0, 0.0);
        pointer(&mut h, away, None);
        pointer(&mut h, away, Some((PointerButton::Primary, true)));
        pointer(&mut h, away, Some((PointerButton::Primary, false)));
        h.run_steps(2);
        assert_eq!(h.state().ui.dock.flyout, if auto { None } else { open }, "auto {auto}");
    }
}
