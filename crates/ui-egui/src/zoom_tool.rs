//! Zoom tool drags (#171).
//!
//! With Scrubby Zoom on (the default, as in Photoshop) press-and-drag zooms continuously: right
//! zooms in, left zooms out, anchored at the point where the button went down. With it off, the
//! drag draws a rectangle and the release zooms to fit it. A click (no drag) still steps the zoom
//! in, or out with ⌥ (handled by the canvas).
//!
//! Preferences › General › Animated Zoom: zoom commands and Zoom tool clicks glide to their
//! target, and press-and-hold with the Zoom tool zooms continuously. The view in `UiState`
//! holds the target throughout; only the canvas draws the in-between.

use egui::{Pos2, Rect, vec2};

use crate::PhotocraftApp;
use crate::canvas::ViewXform;
use crate::paint_mouse::Buttons;
use crate::state::View;

/// Zoom limits of the canvas (1 % … 6400 %).
pub const MIN_ZOOM: f32 = 0.01;
pub const MAX_ZOOM: f32 = 64.0;
/// Horizontal drag (screen points) that doubles, or halves, the zoom.
pub const DOUBLING: f32 = 100.0;

/// A Zoom-tool drag in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ZoomDrag {
    /// Screen point where the button went down.
    anchor: Pos2,
    /// The document point under it when the drag began (it stays under the anchor).
    doc: [f64; 2],
    zoom0: f32,
    /// Scrubby Zoom off: a zoom rectangle, its current corner.
    rect_to: Option<Pos2>,
}

fn id() -> egui::Id {
    egui::Id::new("pc-zoom-tool-drag")
}

/// How long an animated zoom takes (seconds).
pub const GLIDE_SECS: f64 = 0.15;
/// Press-and-hold with the Zoom tool: the delay before it zooms, and the time to double.
const HOLD_DELAY: f64 = 0.4;
const HOLD_DOUBLING: f32 = 0.6;

/// Zoom and centre of a view.
type Camera = (f32, [f32; 2]);

fn camera(v: &View) -> Camera {
    (v.zoom, v.center)
}

fn with_camera(v: View, (zoom, center): Camera) -> View {
    View { zoom, center, ..v }
}

/// One canvas view's animated zoom.
#[derive(Clone, Copy, Debug)]
struct Glide {
    /// The view's real zoom and centre.
    target: Camera,
    from: Camera,
    /// Frame time the glide began (`None`: at rest).
    since: Option<f64>,
    /// What the canvas drew last.
    shown: Camera,
}

impl Glide {
    fn at(c: Camera) -> Self {
        Self { target: c, from: c, since: None, shown: c }
    }
}

/// The camera `e` (0..=1) of the way from `a` to `b`: the zoom moves evenly in ratio, and the
/// centre follows `1 / zoom`, so a point both ends show at the same screen position stays put.
fn between(a: Camera, b: Camera, e: f32) -> Camera {
    let (z0, z1) = (a.0.max(1e-6), b.0.max(1e-6));
    let zoom = z0 * (z1 / z0).powf(e);
    let span = 1.0 / z0 - 1.0 / z1;
    let w = if span.abs() > 1e-6 { (1.0 / z0 - 1.0 / zoom) / span } else { e };
    (zoom, [a.1[0] + (b.1[0] - a.1[0]) * w, a.1[1] + (b.1[1] - a.1[1]) * w])
}

/// The view the canvas draws this frame for the real `view`. A zoom changed from outside the
/// canvas (a command, a shortcut, `ui.set`) glides there; a pan, or a change made while a button
/// is down (a slider drag), is immediate.
pub fn glide_begin(ctx: &egui::Context, key: egui::Id, view: &View, animated: bool) -> View {
    let (now, down) = ctx.input(|i| (i.time, i.pointer.any_down()));
    let target = camera(view);
    let mut g = ctx.data(|d| d.get_temp::<Glide>(key)).unwrap_or_else(|| Glide::at(target));
    if g.target != target {
        g = if animated && !down && g.target.0 != target.0 { Glide { target, from: g.shown, since: Some(now), shown: g.shown } } else { Glide::at(target) };
    }
    // A press ends the glide, so tools map the pointer with the real view.
    let t = g.since.filter(|_| animated && !down).map(|since| ((now - since) / GLIDE_SECS) as f32).filter(|t| *t < 1.0);
    g.shown = match t {
        // Ease out: fast off the mark, settling onto the target.
        Some(t) => between(g.from, g.target, 1.0 - (1.0 - t.max(0.0)).powi(3)),
        None => {
            g.since = None;
            g.target
        }
    };
    if g.since.is_some() {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(key, g));
    with_camera(view.clone(), g.shown)
}

/// End a canvas frame: `after` is the view as the frame's input left it, having started from
/// `shown`. Untouched, the real view is still `target`; changed, that is the new target, reached
/// by a glide for a Zoom tool click (`click`) and at once otherwise.
pub fn glide_end(ctx: &egui::Context, key: egui::Id, shown: &View, target: &View, after: View, animated: bool, click: bool) -> View {
    if camera(&after) == camera(shown) {
        return with_camera(after, camera(target));
    }
    let new = camera(&after);
    let g = if click && animated {
        ctx.request_repaint();
        Glide { target: new, from: camera(shown), since: Some(ctx.input(|i| i.time)), shown: camera(shown) }
    } else {
        Glide::at(new)
    };
    ctx.data_mut(|d| d.insert_temp(key, g));
    after
}

/// A Zoom-tool click at screen point `p`, to `zoom`: the clicked point stays under the pointer,
/// or moves to the centre (Preferences › Tools › Zoom Clicked Point to Center).
pub fn click_zoom(app: &PhotocraftApp, view: &mut View, xf: &ViewXform, p: Pos2, zoom: f32) {
    let doc = xf.to_doc(p);
    let at = if app.session.prefs().tools.zoom_clicked_point_to_center { xf.rect.center() } else { p };
    anchor_view(view, xf, at, doc, zoom);
}

#[derive(Clone, Copy, Debug)]
struct Hold {
    /// The document point pressed on.
    doc: [f64; 2],
    moved: bool,
    held: bool,
}

/// Animated Zoom: press and hold still with the Zoom tool zooms continuously. Returns true while
/// it does, and on the release that ends it (the press is then neither a click nor a drag).
pub fn hold(app: &PhotocraftApp, ctx: &egui::Context, view: &mut View, xf: &ViewXform, pressed_here: bool, out: bool) -> bool {
    let key = egui::Id::new("pc-zoom-hold");
    let prev = ctx.data(|d| d.get_temp::<Hold>(key));
    let (down, origin, since, at, now, dt) =
        ctx.input(|i| (i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.press_start_time(), i.pointer.latest_pos(), i.time, i.stable_dt));
    if !down {
        let held = prev.is_some_and(|h| h.held);
        ctx.data_mut(|d| {
            d.remove::<Hold>(key);
            if held {
                d.remove::<ZoomDrag>(id());
            }
        });
        return held;
    }
    let (Some(origin), Some(since)) = (origin.filter(|p| pressed_here && xf.rect.contains(*p)), since) else { return false };
    if !app.session.prefs().general.animated_zoom {
        return false;
    }
    let mut h = prev.unwrap_or(Hold { doc: xf.to_doc(origin), moved: false, held: false });
    h.moved |= at.is_some_and(|p| p.distance(origin) > 6.0);
    let wait = HOLD_DELAY - (now - since);
    h.held = !h.moved && wait <= 0.0;
    ctx.data_mut(|d| d.insert_temp(key, h));
    if !h.held {
        if !h.moved {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.max(0.0)));
        }
        return false;
    }
    let step = dt.clamp(0.0, 0.1) / HOLD_DOUBLING * if out { -1.0 } else { 1.0 };
    let zoom = (view.zoom * step.exp2()).clamp(MIN_ZOOM, MAX_ZOOM);
    if app.session.prefs().tools.zoom_clicked_point_to_center {
        (view.zoom, view.center) = (zoom, [h.doc[0] as f32, h.doc[1] as f32]);
    } else {
        anchor_view(view, xf, origin, h.doc, zoom);
    }
    // A drag that takes over from here (the pointer moves off) carries on from this zoom.
    let now_xf = ViewXform { zoom: view.zoom, center: view.center, ..*xf };
    let rect_to = (!app.ui.tool_options.zoom_scrubby).then_some(origin);
    ctx.data_mut(|d| d.insert_temp(id(), ZoomDrag { anchor: origin, doc: now_xf.to_doc(origin), zoom0: zoom, rect_to }));
    ctx.request_repaint();
    true
}

/// The scrubby zoom for a horizontal drag of `dx` points from a press at zoom `zoom0`.
pub fn scrub_zoom(zoom0: f32, dx: f32) -> f32 {
    // ±40 doublings already span far more than the zoom range; it keeps the power finite.
    let e = if dx.is_finite() { (dx / DOUBLING).clamp(-40.0, 40.0) } else { 0.0 };
    let z = zoom0 * e.exp2();
    if z.is_finite() { z.clamp(MIN_ZOOM, MAX_ZOOM) } else { 1.0 }
}

/// Set `view` to `zoom` with document point `doc` shown at screen point `screen`.
pub fn anchor_view(view: &mut View, xf: &ViewXform, screen: Pos2, doc: [f64; 2], zoom: f32) {
    view.zoom = zoom;
    let d = (screen - xf.rect.center()) / zoom;
    let dx = if xf.flip { -d.x } else { d.x };
    view.center = [doc[0] as f32 - dx, doc[1] as f32 - d.y];
}

/// Route the canvas buttons for the Zoom tool. Returns true when it consumed the drag (the
/// canvas then handles only the click).
pub fn drag(app: &PhotocraftApp, ctx: &egui::Context, view: &mut View, xf: &ViewXform, b: &Buttons, pointer: Option<Pos2>) -> bool {
    let scrubby = app.ui.tool_options.zoom_scrubby;
    if b.started {
        let anchor = ctx.input(|i| i.pointer.press_origin()).filter(|p| xf.rect.contains(*p)).or(pointer);
        if let Some(anchor) = anchor {
            let z = ZoomDrag { anchor, doc: xf.to_doc(anchor), zoom0: view.zoom, rect_to: (!scrubby).then_some(anchor) };
            ctx.data_mut(|d| d.insert_temp(id(), z));
        }
    }
    let Some(mut z) = ctx.data(|d| d.get_temp::<ZoomDrag>(id())) else { return b.started || b.dragged || b.stopped };
    if let Some(p) = pointer.filter(|_| b.dragged || b.stopped) {
        match z.rect_to.as_mut() {
            Some(to) => *to = p,
            None => anchor_view(view, xf, z.anchor, z.doc, scrub_zoom(z.zoom0, p.x - z.anchor.x)),
        }
        ctx.data_mut(|d| d.insert_temp(id(), z));
    }
    if b.stopped {
        ctx.data_mut(|d| d.remove::<ZoomDrag>(id()));
        if let Some(to) = z.rect_to {
            zoom_to_rect(app, view, xf, Rect::from_two_pos(z.anchor, to), z.anchor, ctx.input(|i| i.modifiers.alt));
        }
    }
    true
}

/// Scrubby Zoom off: zoom so the dragged rectangle fills the canvas (a tiny one steps the zoom
/// at the press point; ⌥ steps out).
fn zoom_to_rect(app: &PhotocraftApp, view: &mut View, xf: &ViewXform, r: Rect, anchor: Pos2, out: bool) {
    if out || r.width() < 4.0 || r.height() < 4.0 {
        click_zoom(app, view, xf, anchor, crate::canvas::zoom_step(view.zoom, if out { -1 } else { 1 }).clamp(MIN_ZOOM, MAX_ZOOM));
        return;
    }
    let k = (xf.rect.width() / r.width()).min(xf.rect.height() / r.height());
    let zoom = (view.zoom * k).clamp(MIN_ZOOM, MAX_ZOOM);
    let c = xf.to_doc(r.center());
    anchor_view(view, xf, xf.rect.center(), c, zoom);
}

/// Scrubby Zoom off: the zoom rectangle being dragged, as marching ants.
pub fn draw(ctx: &egui::Context, painter: &egui::Painter) {
    let Some(z) = ctx.data(|d| d.get_temp::<ZoomDrag>(id())) else { return };
    let Some(to) = z.rect_to else { return };
    let r = Rect::from_two_pos(z.anchor, to);
    let r = Rect::from_min_max(r.min.round() + vec2(0.5, 0.5), r.max.round() + vec2(0.5, 0.5));
    crate::tool_feedback::draw_ants(painter, &[r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()], true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton};
    use egui_kittest::Harness;
    use serde_json::json;

    #[test]
    fn scrub_zoom_is_continuous_and_clamped() {
        assert_eq!(scrub_zoom(1.0, 0.0), 1.0);
        assert!((scrub_zoom(1.0, DOUBLING) - 2.0).abs() < 1e-5);
        assert!((scrub_zoom(1.0, -DOUBLING) - 0.5).abs() < 1e-5);
        // Monotone: every point of drag to the right zooms in a little more.
        let zs: Vec<f32> = (0..50).map(|i| scrub_zoom(0.7, i as f32 * 3.0)).collect();
        assert!(zs.windows(2).all(|w| w[1] > w[0]));
        assert_eq!(scrub_zoom(1.0, 1e6), MAX_ZOOM);
        assert_eq!(scrub_zoom(1.0, -1e6), MIN_ZOOM);
        assert_eq!(scrub_zoom(2.0, f32::NAN), 2.0);
    }

    fn harness(scrubby: bool) -> Harness<'static, PhotocraftApp> {
        harness_at(scrubby, 0.25)
    }

    fn harness_at(scrubby: bool, step_dt: f32) -> Harness<'static, PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.sync_views();
        app.ui.extras.rulers = false;
        app.ui.tool = crate::state::Tool::Zoom;
        app.ui.tool_options.zoom_scrubby = scrubby;
        let mut h = Harness::builder().with_size(vec2(1000.0, 700.0)).with_step_dt(step_dt).build_ui_state(
            |ui, app: &mut PhotocraftApp| {
                // Fonts set up after the first frame only apply from the next one.
                if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                    return;
                }
                egui::CentralPanel::default().show(ui, |ui| crate::canvas::document_area(app, ui));
            },
            app,
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        h.run_steps(4);
        h
    }

    fn view_xf(h: &Harness<'static, PhotocraftApp>) -> ViewXform {
        let app = h.state();
        let v = &app.ui.views[0];
        ViewXform { rect: app.last_canvas_rect, zoom: v.zoom, center: v.center, flip: false }
    }

    fn press(h: &mut Harness<'static, PhotocraftApp>, p: Pos2, pressed: bool) {
        h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Default::default() });
        h.step();
    }

    fn set_pref(h: &mut Harness<'static, PhotocraftApp>, path: &str, value: bool) {
        h.state_mut().run("prefs.set", json!({"path": path, "value": value})).unwrap();
    }

    /// The zoom the canvas is drawing: read back from the document point under screen point `p`
    /// (for a view whose centre isn't moving).
    fn drawn_zoom(h: &Harness<'static, PhotocraftApp>, p: Pos2) -> f32 {
        let app = h.state();
        let doc = app.hover_doc.expect("the pointer is over the canvas");
        (p.x - app.last_canvas_rect.center().x) / (doc[0] as f32 - app.ui.views[0].center[0])
    }

    /// A view at 100 %, at rest, with the pointer to the right of the centre.
    fn at_rest(h: &mut Harness<'static, PhotocraftApp>) -> Pos2 {
        let v = &mut h.state_mut().ui.views[0];
        (v.zoom, v.center, v.fit_pending) = (1.0, [200.0, 150.0], false);
        let p = h.state().last_canvas_rect.center() + vec2(120.0, 40.0);
        h.event(Event::PointerMoved(p));
        h.run_steps(30);
        p
    }

    #[test]
    fn animated_zoom_glides_commands_but_reports_the_target_at_once() {
        for animated in [true, false] {
            let mut h = harness_at(true, 1.0 / 60.0);
            set_pref(&mut h, "general.animatedZoom", animated);
            let p = at_rest(&mut h);
            let ctx = h.ctx.clone();
            crate::menus::invoke(h.state_mut(), &ctx, "view.zoomIn", json!({})).unwrap();
            assert_eq!(h.state().current_zoom(), 2.0, "the target, at once");
            let seen: Vec<f32> = (0..20)
                .map(|_| {
                    h.step();
                    assert_eq!(h.state().current_zoom(), 2.0, "the state keeps the target during the glide");
                    drawn_zoom(&h, p)
                })
                .collect();
            if animated {
                assert!(seen[1] > 1.05 && seen[1] < 1.95, "part way after 16 ms: {seen:?}");
                assert!(seen.windows(2).all(|w| w[1] >= w[0] - 1e-3), "monotone: {seen:?}");
                assert!(seen[5] < 2.0 - 1e-3, "still gliding at 80 ms: {seen:?}");
            } else {
                assert!((seen[0] - 2.0).abs() < 1e-3, "jumps: {seen:?}");
            }
            assert!((seen[19] - 2.0).abs() < 1e-3, "ends on the target: {seen:?}");
            assert!(!h.ctx.has_requested_repaint(), "at rest again");
        }
    }

    #[test]
    fn a_second_zoom_during_a_glide_retargets_it() {
        let mut h = harness_at(true, 1.0 / 60.0);
        let p = at_rest(&mut h);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "view.zoomIn", json!({})).unwrap();
        h.run_steps(3);
        let mid = drawn_zoom(&h, p);
        crate::menus::invoke(h.state_mut(), &ctx, "view.zoomIn", json!({})).unwrap();
        assert_eq!(h.state().current_zoom(), 3.0);
        h.step();
        assert!((drawn_zoom(&h, p) - mid).abs() < 0.5, "no jump: {mid} -> {}", drawn_zoom(&h, p));
        h.run_steps(20);
        assert!((drawn_zoom(&h, p) - 3.0).abs() < 1e-3);
        // A press ends the glide: the tool under it maps the pointer with the real view.
        crate::menus::invoke(h.state_mut(), &ctx, "view.zoomIn", json!({})).unwrap();
        h.run_steps(2);
        press(&mut h, p, true);
        assert!((drawn_zoom(&h, p) - h.state().current_zoom()).abs() < 1e-3);
        press(&mut h, p, false);
    }

    #[test]
    fn zoom_clicked_point_to_center_preference() {
        for center in [false, true] {
            let mut h = harness(true);
            set_pref(&mut h, "tools.zoomClickedPointToCenter", center);
            h.run_steps(2);
            let p = h.state().last_canvas_rect.center() + vec2(-90.0, 50.0);
            let doc = view_xf(&h).to_doc(p);
            h.event(Event::PointerMoved(p));
            h.step();
            press(&mut h, p, true);
            press(&mut h, p, false);
            h.run_steps(3);
            let xf = view_xf(&h);
            let s = xf.to_screen(doc[0] as f32, doc[1] as f32);
            let want = if center { xf.rect.center() } else { p };
            assert!(s.distance(want) < 0.5, "center {center}: {s:?} vs {want:?}");
        }
    }

    #[test]
    fn holding_the_zoom_tool_zooms_continuously_only_with_animated_zoom() {
        for animated in [true, false] {
            let mut h = harness_at(true, 0.05);
            set_pref(&mut h, "general.animatedZoom", animated);
            h.run_steps(2);
            let p = h.state().last_canvas_rect.center() + vec2(-90.0, 50.0);
            let doc = view_xf(&h).to_doc(p);
            let z0 = h.state().current_zoom();
            h.event(Event::PointerMoved(p));
            h.step();
            press(&mut h, p, true);
            h.run_steps(4);
            assert_eq!(h.state().current_zoom(), z0, "not before the hold delay");
            let zooms: Vec<f32> = (0..12)
                .map(|_| {
                    h.step();
                    h.state().current_zoom()
                })
                .collect();
            if !animated {
                assert_eq!(zooms[11], z0, "animatedZoom off: holding does nothing");
                continue;
            }
            assert!(zooms.windows(2).skip(5).all(|w| w[1] > w[0]), "keeps zooming: {zooms:?}");
            let xf = view_xf(&h);
            assert!(xf.to_screen(doc[0] as f32, doc[1] as f32).distance(p) < 1.0, "the held point stays put");
            let held = h.state().current_zoom();
            press(&mut h, p, false);
            h.run_steps(10);
            let end = h.state().current_zoom();
            assert!(end >= held && end < held * 1.2, "the release adds no click step: {held} -> {end}");
        }
    }

    #[test]
    fn scrubby_zoom_drags_continuously_about_the_press_point() {
        let mut h = harness(true);
        let r = h.state().last_canvas_rect;
        let p0 = r.center() + vec2(-150.0, 60.0);
        let doc0 = view_xf(&h).to_doc(p0);
        let z0 = h.state().current_zoom();
        h.event(Event::PointerMoved(p0));
        h.step();
        press(&mut h, p0, true);
        // Right: zooms in a little more each frame, the pressed document point stays put.
        let mut last = z0;
        for i in 1..=8 {
            h.event(Event::PointerMoved(p0 + vec2(i as f32 * 15.0, (i % 3) as f32)));
            h.step();
            let z = h.state().current_zoom();
            assert!(z > last, "frame {i}: {last} -> {z}");
            last = z;
            let s = view_xf(&h).to_screen(doc0[0] as f32, doc0[1] as f32);
            assert!(s.distance(p0) < 0.5, "anchor drifted to {s:?} (pressed at {p0:?})");
        }
        // Back left past the press point: zooms out below the start.
        h.event(Event::PointerMoved(p0 - vec2(60.0, 0.0)));
        h.step();
        let z = h.state().current_zoom();
        assert!(z < z0 && (z - scrub_zoom(z0, -60.0)).abs() < 1e-4, "{z0} -> {z}");
        press(&mut h, p0 - vec2(60.0, 0.0), false);
        h.run_steps(2);
        // Release keeps the zoom; nothing was painted or recorded.
        assert!((h.state().current_zoom() - z).abs() < 1e-5);
        assert_eq!(h.state().session.documents()[0].history.past_len(), 0);
        // A plain click still steps in.
        let zc = h.state().current_zoom();
        h.event(Event::PointerMoved(p0));
        h.step();
        press(&mut h, p0, true);
        press(&mut h, p0, false);
        h.run_steps(2);
        assert_eq!(h.state().current_zoom(), crate::canvas::zoom_step(zc, 1));
    }

    #[test]
    fn zoom_rectangle_without_scrubby_zoom() {
        let mut h = harness(false);
        let r = h.state().last_canvas_rect;
        let z0 = h.state().current_zoom();
        let a = r.center() - vec2(60.0, 40.0);
        let b = r.center() + vec2(60.0, 40.0);
        let mid = view_xf(&h).to_doc(r.center());
        h.event(Event::PointerMoved(a));
        h.step();
        press(&mut h, a, true);
        for t in [0.3, 0.7, 1.0] {
            h.event(Event::PointerMoved(a + (b - a) * t));
            h.step();
        }
        assert_eq!(h.state().current_zoom(), z0, "no zoom while the rectangle is drawn");
        press(&mut h, b, false);
        h.run_steps(2);
        let z = h.state().current_zoom();
        let k = (r.width() / 120.0).min(r.height() / 80.0);
        assert!((z - z0 * k).abs() < z0 * k * 0.02, "{z0} * {k} vs {z}");
        // The rectangle's centre is now the view centre.
        let c = h.state().ui.views[0].center;
        assert!((c[0] as f64 - mid[0]).abs() < 1.0 && (c[1] as f64 - mid[1]).abs() < 1.0, "{c:?} vs {mid:?}");
    }
}
