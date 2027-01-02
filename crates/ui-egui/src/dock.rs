//! Right-dock layout (#88): panel groups with fixed heights, like Photoshop's dock columns.
//!
//! A group's height never follows its content: content taller than the group scrolls inside
//! it. The last expanded group (Layers by default) fills what the others leave. Drag the gap
//! between two groups to resize them, double-click a tab (or use the panel menu) to collapse a
//! group to its tab strip, and drag a tab strip to move the group up or down the column
//! (unless Window › Workspace › Lock Workspace is on).
//!
//! The layout is [`DockLayout`] in `UiState::dock` (serialisable, drivable with `ui.set`), saved
//! with Window › Workspace › New Workspace…, reset by Reset Workspace, and remembered across
//! launches in the preferences (`panelLayout`) while Remember Workspace Changes is on.

use std::collections::BTreeMap;

use egui::{Rect, Sense, Stroke, pos2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::{DockTabs, Panels};
use crate::theme::Tokens;
use crate::widgets;

/// A dock panel group (one tab strip).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Group {
    /// Color | Swatches | Gradients | Patterns.
    Color,
    /// Properties | Adjustments.
    Properties,
    /// Character | Paragraph (not in the default workspace; Window › Character opens it, #150).
    Character,
    /// Navigator | Histogram | Info.
    Navigator,
    /// History | Actions | Layer Comps.
    History,
    /// Layers | Channels | Paths.
    Layers,
}

impl Group {
    /// Photoshop Essentials order, top to bottom.
    pub const ALL: [Group; 6] = [Group::Color, Group::Properties, Group::Character, Group::Navigator, Group::History, Group::Layers];

    pub fn key(self) -> &'static str {
        match self {
            Group::Color => "color",
            Group::Properties => "properties",
            Group::Character => "character",
            Group::Navigator => "navigator",
            Group::History => "history",
            Group::Layers => "layers",
        }
    }

    /// Height (points, tab strip included) a group gets until the user resizes it, when the
    /// column has room (see [`DockLayout::heights_for`]).
    pub fn default_height(self) -> f32 {
        match self {
            Group::Color => 190.0,
            Group::Properties => 250.0,
            Group::Character => 270.0,
            Group::Navigator => 210.0,
            Group::History => 200.0,
            Group::Layers => 320.0,
        }
    }

    /// What a group left at its default height gives way down to so the filler (Layers) keeps
    /// [`Group::preferred_fill`] in a short column (#147). Content taller than this scrolls.
    pub fn compact_height(self) -> f32 {
        match self {
            Group::Color => 130.0,
            Group::Properties => 160.0,
            Group::Character => 160.0,
            Group::Navigator => 140.0,
            Group::History => 130.0,
            Group::Layers => 200.0,
        }
    }

    /// The height the filling group asks for before default-sized groups above it get their
    /// full defaults: Layers wants room for about ten rows at 900 pt (#147).
    pub fn preferred_fill(self) -> f32 {
        match self {
            Group::Layers => 500.0,
            g => g.min_height(),
        }
    }

    /// The smallest height an expanded group can be dragged or squeezed to.
    pub fn min_height(self) -> f32 {
        match self {
            Group::Layers => 140.0,
            _ => 80.0,
        }
    }

    pub fn tabs(self, pro: bool) -> &'static [&'static str] {
        match self {
            // Photoshop Essentials: Color | Swatches | Gradients | Patterns.
            Group::Color if pro => &["Color", "Swatches", "Gradients", "Patterns"],
            Group::Color => &["Swatches", "Color", "Gradients", "Patterns"],
            Group::Properties => &["Properties", "Adjustments"],
            Group::Character => &["Character", "Paragraph"],
            Group::Navigator => &["Navigator", "Histogram", "Info"],
            Group::History => &["History", "Actions", "Layer Comps"],
            Group::Layers => &["Layers", "Channels", "Paths"],
        }
    }

    /// Tabs that lay out their own scrolling list and footer (they fill the group).
    pub fn scrolls_itself(self, tab: usize) -> bool {
        matches!((self, tab), (Group::Layers, 0) | (Group::History, 0))
    }

    fn tab_mut(self, tabs: &mut DockTabs) -> &mut usize {
        match self {
            Group::Color => &mut tabs.color,
            Group::Properties => &mut tabs.properties,
            Group::Character => &mut tabs.character,
            Group::Navigator => &mut tabs.navigator,
            Group::History => &mut tabs.history,
            Group::Layers => &mut tabs.layers,
        }
    }

    /// The group for a `panels` / `dockTabs` key ("color", "properties", …).
    pub fn from_key(key: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|g| g.key() == key)
    }

    pub fn shown(self, panels: &Panels) -> bool {
        match self {
            Group::Color => panels.color,
            Group::Properties => panels.properties,
            Group::Character => panels.character,
            Group::Navigator => panels.navigator,
            Group::History => panels.history,
            Group::Layers => panels.layers,
        }
    }

    fn shown_mut(self, panels: &mut Panels) -> &mut bool {
        match self {
            Group::Color => &mut panels.color,
            Group::Properties => &mut panels.properties,
            Group::Character => &mut panels.character,
            Group::Navigator => &mut panels.navigator,
            Group::History => &mut panels.history,
            Group::Layers => &mut panels.layers,
        }
    }
}

/// Order, heights and collapsed state of the dock groups.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockLayout {
    /// Top-to-bottom order; a group missing here (say one added after the layout was saved)
    /// goes just below the nearest group that precedes it by default (or last).
    pub order: Vec<Group>,
    /// Heights the user dragged groups to (points, tab strip included). Unset = default.
    pub heights: BTreeMap<Group, f32>,
    /// Groups collapsed to their tab strip.
    pub collapsed: Vec<Group>,
    /// The Photoshop workspace: Color | Swatches | Gradients | Patterns | Layers share one
    /// full-height group, and the icon rail opens every other panel beside it.
    pub joined: bool,
    /// In the joined group, a Color-group tab is in front (else Layers).
    pub color_front: bool,
    /// The whole column is collapsed to icons (the » above the rail).
    pub iconic: bool,
    /// The panel opened from the rail, beside it.
    pub flyout: Option<(Group, usize)>,
    /// Two-column toolbar (the » above it); it also doubles when one column doesn't fit.
    pub wide_toolbar: bool,
}

/// The workspace laid out like Photoshop's (see [`DockLayout::joined`]).
pub const PHOTOSHOP: &str = "Photoshop";

/// Gap between groups; it is also the splitter's grab area.
pub const GAP: f32 = 6.0;
/// Upper bound on a stored height (guards against absurd values from `ui.set`).
const MAX_HEIGHT: f32 = 4000.0;

impl DockLayout {
    /// Every group once, in display order.
    pub fn order(&self) -> Vec<Group> {
        let mut out: Vec<Group> = Vec::with_capacity(Group::ALL.len());
        for g in &self.order {
            if !out.contains(g) {
                out.push(*g);
            }
        }
        // Missing groups slot in below their default predecessor, so a group new to an old
        // saved layout (Character) never lands below Layers and takes over as the filler.
        for (i, g) in Group::ALL.iter().enumerate() {
            if out.contains(g) {
                continue;
            }
            let prev = Group::ALL.iter().take(i).rev().find_map(|p| out.iter().position(|x| x == p));
            match prev {
                Some(at) => out.insert(at + 1, *g),
                None => out.push(*g),
            }
        }
        out
    }

    pub fn is_collapsed(&self, g: Group) -> bool {
        self.collapsed.contains(&g)
    }

    pub fn set_collapsed(&mut self, g: Group, on: bool) {
        self.collapsed.retain(|c| *c != g);
        if on {
            self.collapsed.push(g);
        }
    }

    /// The stored (or default) height, sanitised.
    pub fn height(&self, g: Group) -> f32 {
        match self.heights.get(&g) {
            Some(h) if h.is_finite() => h.clamp(g.min_height(), MAX_HEIGHT),
            _ => g.default_height(),
        }
    }

    /// Move `g` so it is drawn just before `before` (or last when `None`).
    pub fn move_group(&mut self, g: Group, before: Option<Group>) {
        if before == Some(g) {
            return;
        }
        let mut order = self.order();
        order.retain(|x| *x != g);
        let at = before.and_then(|b| order.iter().position(|x| *x == b)).unwrap_or(order.len());
        order.insert(at, g);
        self.order = order;
    }

    /// Lay out the `shown` groups (in display order) in a column `avail` points tall with
    /// `strip`-high tab strips. Returns each group's height. The last expanded group fills the
    /// rest. Groups the user never resized give way first, down to their compact heights, so
    /// the filler gets its preferred height (Layers: ~10 rows, #147); when the column is still
    /// too short every group gives way down to its minimum height.
    pub fn heights_for(&self, shown: &[Group], avail: f32, strip: f32) -> Vec<(Group, f32)> {
        let avail = if avail.is_finite() { avail.max(0.0) } else { 0.0 };
        let filler = shown.iter().rposition(|g| !self.is_collapsed(*g));
        let mut hs: Vec<f32> = shown
            .iter()
            .enumerate()
            .map(|(i, g)| {
                if self.is_collapsed(*g) {
                    strip
                } else if Some(i) == filler {
                    0.0
                } else {
                    self.height(*g)
                }
            })
            .collect();
        if let Some(f) = filler {
            let gaps = GAP * shown.len().saturating_sub(1) as f32;
            let min_fill = shown.get(f).map_or(0.0, |g| g.min_height());
            let pref_fill = shown.get(f).map_or(0.0, |g| g.preferred_fill());
            let used: f32 = hs.iter().sum::<f32>() + gaps;
            let mut deficit = (used + pref_fill - avail).max(0.0);
            for i in (0..f).rev() {
                if deficit <= 0.0 {
                    break;
                }
                let Some(g) = shown.get(i) else { continue };
                if self.is_collapsed(*g) || self.heights.contains_key(g) {
                    continue;
                }
                if let Some(h) = hs.get_mut(i) {
                    let give = (*h - g.compact_height()).max(0.0).min(deficit);
                    *h -= give;
                    deficit -= give;
                }
            }
            let used: f32 = hs.iter().sum::<f32>() + gaps;
            let mut deficit = (used + min_fill - avail).max(0.0);
            // Squeeze the expanded groups nearest the filler first.
            for i in (0..f).rev() {
                if deficit <= 0.0 {
                    break;
                }
                let Some(g) = shown.get(i) else { continue };
                if self.is_collapsed(*g) {
                    continue;
                }
                if let Some(h) = hs.get_mut(i) {
                    let give = (*h - g.min_height()).max(0.0).min(deficit);
                    *h -= give;
                    deficit -= give;
                }
            }
            let rest = avail - hs.iter().sum::<f32>() - gaps;
            if let Some(h) = hs.get_mut(f) {
                *h = rest.max(min_fill);
            }
        }
        shown.iter().copied().zip(hs).collect()
    }
}

/// Show `g` and expand it (Window › <panel>, the icon rail): a panel asked for is always
/// brought back, whatever state it was left in (#129).
pub fn reveal(app: &mut PhotocraftApp, g: Group) {
    if app.ui.dock.joined {
        let tab = *g.tab_mut(&mut app.ui.dock_tabs);
        app.ui.dock.flyout = None;
        show_joined(app, g, tab, true);
        return;
    }
    *g.shown_mut(&mut app.ui.panels) = true;
    app.ui.dock.set_collapsed(g, false);
}

/// Icon rail click: a hidden group is shown, a collapsed one expanded and an expanded one
/// collapsed to its tab strip. A docked group is never hidden from the rail (it used to
/// toggle visibility, so one stray click made a panel vanish: #129); `docked` is false for
/// Studio's floating Properties card, which the rail shows and hides.
pub fn rail_click(app: &mut PhotocraftApp, g: Group, docked: bool) {
    if !g.shown(&app.ui.panels) {
        reveal(app, g);
    } else if !docked {
        *g.shown_mut(&mut app.ui.panels) = false;
    } else {
        let collapse = !app.ui.dock.is_collapsed(g);
        app.ui.dock.set_collapsed(g, collapse);
    }
}

/// Whether the joined column holds this panel (when open); the others open from the rail.
fn in_column(g: Group, tab: usize) -> bool {
    g == Group::Color || (g == Group::Layers && tab == 0)
}

/// Whether panel `tab` of `g` is on screen in the joined workspace.
pub fn joined_showing(app: &PhotocraftApp, g: Group, tab: usize) -> bool {
    let d = &app.ui.dock;
    let front = match g {
        Group::Color => (d.color_front || !app.ui.panels.layers) && app.ui.dock_tabs.color == tab,
        _ => !d.color_front || !app.ui.panels.color,
    };
    d.flyout == Some((g, tab)) || (in_column(g, tab) && !d.iconic && g.shown(&app.ui.panels) && front)
}

/// Show or hide panel `tab` of `g` in the joined workspace: Color, Swatches, Gradients, Patterns
/// and Layers in the column, anything else (or everything, while the column is icons) beside the
/// rail.
pub fn show_joined(app: &mut PhotocraftApp, g: Group, tab: usize, on: bool) {
    let column = in_column(g, tab);
    if !on {
        if app.ui.dock.flyout == Some((g, tab)) {
            app.ui.dock.flyout = None;
        } else if column {
            *g.shown_mut(&mut app.ui.panels) = false;
        }
        return;
    }
    if column {
        *g.shown_mut(&mut app.ui.panels) = true;
        app.ui.dock.color_front = g == Group::Color;
    }
    if g != Group::Layers {
        *g.tab_mut(&mut app.ui.dock_tabs) = tab;
    }
    if !column || app.ui.dock.iconic {
        app.ui.dock.flyout = Some((g, tab));
    }
}

/// The joined column's tabs: (group, tab, label).
fn joined_tabs(app: &PhotocraftApp, pro: bool) -> Vec<(Group, usize, &'static str)> {
    let mut out = Vec::new();
    if app.ui.panels.color {
        out.extend(Group::Color.tabs(pro).iter().enumerate().map(|(i, l)| (Group::Color, i, *l)));
    }
    if app.ui.panels.layers {
        out.push((Group::Layers, 0, "Layers"));
    }
    out
}

/// A tab group's body: panels that scroll themselves fill it, the others scroll in it.
fn scrolled(app: &mut PhotocraftApp, ui: &mut egui::Ui, g: Group, tab: usize, body: Body) {
    let inner = ui.available_height().max(0.0);
    if g.scrolls_itself(tab) {
        ui.set_min_height(inner);
        body(app, ui, g, tab);
    } else {
        egui::ScrollArea::vertical().id_salt(("dock-scroll", g.key(), tab)).max_height(inner).auto_shrink([false, false]).show(ui, |ui| body(app, ui, g, tab));
    }
}

/// Draws one panel's content.
pub type Body = fn(&mut PhotocraftApp, &mut egui::Ui, Group, usize);

/// Right-clicking anywhere on a tab strip opens its panel menu (Photoshop).
fn strip_menu_on_right_click(ui: &egui::Ui, resp: &widgets::CardResponse) {
    let strip = resp.strip.rect.union(resp.menu.rect);
    if ui.rect_contains_pointer(strip) && ui.input(|i| i.pointer.secondary_clicked()) {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp.menu));
    }
}

/// The joined workspace's column: one group, as tall as the window.
pub fn show_column(app: &mut PhotocraftApp, ui: &mut egui::Ui, body: Body) {
    let pro = Tokens::get(ui.ctx()).pro;
    let tabs = joined_tabs(app, pro);
    let labels: Vec<&str> = tabs.iter().map(|t| t.2).collect();
    let front = tabs.iter().position(|(g, i, _)| joined_showing(app, *g, *i) && app.ui.dock.flyout != Some((*g, *i))).unwrap_or(0);
    let mut sel = front;
    let area = ui.available_rect_before_wrap();
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("dock-column").max_rect(area));
    child.set_clip_rect(area.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing.y = if pro { 0.0 } else { 6.0 };
    let resp = widgets::card_ex(&mut child, "column", &labels, &mut sel, false, |ui, i| {
        if let Some((g, tab, _)) = tabs.get(i) {
            scrolled(app, ui, *g, *tab, body);
        }
    });
    if sel != front
        && let Some((g, tab, _)) = tabs.get(sel)
    {
        show_joined(app, *g, *tab, true);
    }
    strip_menu_on_right_click(ui, &resp);
    egui::Popup::menu(&resp.menu).show(|ui| {
        ui.set_min_width(190.0);
        let Some((g, tab, label)) = tabs.get(sel).copied() else { return };
        if g == Group::Layers {
            crate::layer_row_ui::panel_menu(app, ui);
            ui.separator();
        }
        let close = if g == Group::Layers { crate::i18n::fmt(tl!("Close {name}"), &[("name", tl!(label))]) } else { tl!("Close Color Panels").to_string() };
        if ui.button(close).clicked() {
            show_joined(app, g, tab, false);
            ui.close();
        }
        if ui.button(tl!("Close Tab Group")).clicked() {
            app.ui.panels.color = false;
            app.ui.panels.layers = false;
            ui.close();
        }
        if ui.button(tl!("Collapse to Icons")).clicked() {
            app.ui.dock.iconic = true;
            ui.close();
        }
    });
    let gs: Vec<(Group, Rect)> = tabs.get(sel).map(|t| (t.0, area)).into_iter().collect();
    ui.ctx().data_mut(|d| {
        d.insert_temp(rects_id(), gs);
        let strips: Vec<StripRects> =
            tabs.get(sel).map(|t| StripRects { group: t.0, tabs: resp.tabs.clone(), menu: resp.menu.rect, chevron: resp.chevron }).into_iter().collect();
        d.insert_temp(strips_id(), strips);
    });
    ui.advance_cursor_after_rect(area);
}

/// The joined workspace's rail, in the order of Photoshop's icon column: (icon, panel, where it
/// opens). `None` starts a new block.
type RailItem = (&'static str, &'static str, RailTarget);
#[derive(Clone, Copy)]
enum RailTarget {
    Panel(Group, usize),
    /// A floating panel with its own Window menu item.
    Command(&'static str),
}
const RAIL: &[&[RailItem]] = &[
    &[("compass", "Navigator", RailTarget::Panel(Group::Navigator, 0)), ("gauge", "Histogram", RailTarget::Panel(Group::Navigator, 1))],
    &[("brush", "Brush Settings", RailTarget::Command("window.panel.brushSettings"))],
    &[("text-cursor", "Glyphs", RailTarget::Command("window.panel.glyphs"))],
    &[("type", "Character", RailTarget::Panel(Group::Character, 0))],
    &[("align-left", "Paragraph", RailTarget::Panel(Group::Character, 1))],
    &[("blend", "Channels", RailTarget::Panel(Group::Layers, 1))],
    &[("clock", "History", RailTarget::Panel(Group::History, 0))],
    &[("spline", "Paths", RailTarget::Panel(Group::Layers, 2))],
    &[("play", "Actions", RailTarget::Panel(Group::History, 1))],
    &[("sliders-horizontal", "Properties", RailTarget::Panel(Group::Properties, 0))],
    &[("contrast", "Adjustments", RailTarget::Panel(Group::Properties, 1))],
];

/// Draws the joined workspace's rail into `ui`; returns nothing, clicks change the layout.
pub fn joined_rail(app: &mut PhotocraftApp, ui: &mut egui::Ui, size: f32) {
    let t = Tokens::get(ui.ctx());
    let iconic = app.ui.dock.iconic;
    let (icon, tip) = if iconic { ("chevrons-left", tl!("Expand Panels")) } else { ("chevrons-right", tl!("Collapse to Icons")) };
    if crate::icons::button(ui, icon, 16.0, false, tip).clicked() {
        app.ui.dock.iconic = !iconic;
        app.ui.dock.flyout = None;
    }
    let block = |ui: &mut egui::Ui| {
        let (r, _) = ui.allocate_exact_size(vec2(size, 1.0), Sense::hover());
        ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, t.separator));
    };
    for items in RAIL {
        block(ui);
        for (icon, name, target) in *items {
            let on = match target {
                RailTarget::Panel(g, tab) => app.ui.dock.flyout == Some((*g, *tab)),
                RailTarget::Command(id) => crate::menus::checked(app, id) == Some(true),
            };
            if crate::icons::rail_button(ui, icon, size, on, name).clicked() {
                match target {
                    RailTarget::Panel(g, tab) => show_joined(app, *g, *tab, !on),
                    RailTarget::Command(id) => {
                        let ctx = ui.ctx().clone();
                        if let Err(e) = crate::menus::invoke(app, &ctx, id, json!({})) {
                            app.ui.status = e;
                            app.ui.status_error = true;
                        }
                    }
                }
            }
        }
    }
    // Color and Layers get an icon while they aren't in the column, so closing them loses nothing.
    let away: Vec<_> =
        [("palette", "Color", Group::Color), ("layers", "Layers", Group::Layers)].into_iter().filter(|(_, _, g)| iconic || !g.shown(&app.ui.panels)).collect();
    if !away.is_empty() {
        block(ui);
    }
    for (icon, name, g) in away {
        let tab = if g == Group::Color { app.ui.dock_tabs.color } else { 0 };
        let on = app.ui.dock.flyout == Some((g, tab));
        if crate::icons::rail_button(ui, icon, size, on, name).clicked() {
            show_joined(app, g, tab, !on);
        }
    }
}

/// The panel opened from the rail, against its left edge (`rail`), over the canvas.
pub fn flyout(app: &mut PhotocraftApp, ctx: &egui::Context, rail: Rect, body: Body) {
    let Some((g, tab)) = app.ui.dock.flyout else { return };
    let t = Tokens::get(ctx);
    let Some(label) = g.tabs(t.pro).get(tab).copied() else {
        app.ui.dock.flyout = None;
        return;
    };
    let width = 300.0_f32.min((rail.left() - 60.0).max(120.0));
    let height = if g == Group::Layers || g == Group::Properties { 520.0 } else { g.default_height() + 90.0 };
    let size = vec2(width, height.min((rail.height() - 16.0).max(80.0)));
    let id = egui::Id::new("dock-flyout");
    let mut close = false;
    egui::Area::new(id).order(egui::Order::Middle).fixed_pos(pos2(rail.left() - width - 1.0, rail.top())).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(size, Sense::click_and_drag());
        ui.painter().rect_filled(rect, 3.0, t.card);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("flyout", g.key(), tab)).max_rect(rect));
        child.set_clip_rect(rect);
        child.spacing_mut().item_spacing.y = if t.pro { 0.0 } else { 6.0 };
        let mut sel = 0;
        let resp = widgets::card_ex(&mut child, "flyout", &[label], &mut sel, false, |ui, _| {
            scrolled(app, ui, g, tab, body);
        });
        ui.painter().rect_stroke(rect, 3.0, Stroke::new(1.0, t.separator), egui::StrokeKind::Inside);
        strip_menu_on_right_click(ui, &resp);
        egui::Popup::menu(&resp.menu).show(|ui| {
            if ui.button(crate::i18n::fmt(tl!("Close {name}"), &[("name", tl!(label))])).clicked() {
                close = true;
                ui.close();
            }
        });
        // The body may have switched panels itself (Adjustments jumps to Properties).
        if g == Group::Properties && tab == 1 && app.ui.dock_tabs.properties == 0 {
            app.ui.dock.flyout = Some((g, 0));
        }
    });
    // Preferences › Workspace › Auto-Collapse Iconic Panels: a press anywhere else closes it
    // (the rail's own icons switch panels; menus and popups opened from it stay usable).
    if app.session.prefs().workspace.auto_collapse_icon_panels && !close {
        let flyout = ctx.memory(|m| m.area_rect(id));
        let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        let on_popup = pressed.and_then(|p| ctx.layer_id_at(p)).is_some_and(|l| l.order == egui::Order::Foreground);
        close = pressed.is_some_and(|p| !on_popup && !rail.contains(p) && flyout.is_some_and(|r| !r.contains(p)));
    }
    if close {
        app.ui.dock.flyout = None;
    }
}

/// Per-group interactions collected while drawing, applied afterwards.
enum Action {
    ToggleCollapse(Group),
    Close(Group),
    Move(Group, Option<Group>),
}

/// Rects of the groups drawn last frame (screen points), for tests and automation.
pub fn last_rects(ctx: &egui::Context) -> Vec<(Group, Rect)> {
    ctx.data(|d| d.get_temp::<Vec<(Group, Rect)>>(rects_id())).unwrap_or_default()
}

fn rects_id() -> egui::Id {
    egui::Id::new("dock-group-rects")
}

/// A group's tab strip as drawn last frame (screen points), for tests and automation.
#[derive(Clone, Debug, PartialEq)]
pub struct StripRects {
    pub group: Group,
    /// `(tab index, rect)` of the tabs on the strip (the others are in the chevron menu).
    pub tabs: Vec<(usize, Rect)>,
    /// The panel menu button.
    pub menu: Rect,
    /// The » overflow button, when some tabs didn't fit.
    pub chevron: Option<Rect>,
}

/// The tab strips drawn last frame.
pub fn last_strips(ctx: &egui::Context) -> Vec<StripRects> {
    ctx.data(|d| d.get_temp::<Vec<StripRects>>(strips_id())).unwrap_or_default()
}

fn strips_id() -> egui::Id {
    egui::Id::new("dock-strip-rects")
}

/// Draw the `shown` groups (any order; the layout decides) filling `ui`. `body` draws one
/// group's tab content.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, shown: &[Group], body: Body) {
    let t = Tokens::get(ui.ctx());
    let strip = if t.pro { 28.0 } else { 40.0 };
    let order: Vec<Group> = app.ui.dock.order().into_iter().filter(|g| shown.contains(g)).collect();
    let area = ui.available_rect_before_wrap();
    let heights = app.ui.dock.heights_for(&order, area.height(), strip);
    let locked = app.session.prefs().workspace_locked;
    let rects = rects_after_layout(&heights, area);
    let mut actions: Vec<Action> = Vec::new();
    let mut dragging: Option<Group> = None;
    let mut strips: Vec<StripRects> = Vec::with_capacity(rects.len());
    for (i, (g, rect)) in rects.iter().copied().enumerate() {
        let collapsed = app.ui.dock.is_collapsed(g);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("dock-group", g.key())).max_rect(rect));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing.y = if t.pro { 0.0 } else { 6.0 };
        let before = *g.tab_mut(&mut app.ui.dock_tabs);
        let mut sel = before;
        let tabs = g.tabs(t.pro);
        let resp = widgets::card_ex(&mut child, g.key(), tabs, &mut sel, collapsed, |ui, tab| {
            scrolled(app, ui, g, tab, body);
        });
        strips.push(StripRects { group: g, tabs: resp.tabs.clone(), menu: resp.menu.rect, chevron: resp.chevron });
        // The body may switch tabs itself (Adjustments jumps back to Properties).
        if sel != before {
            *g.tab_mut(&mut app.ui.dock_tabs) = sel.min(tabs.len().saturating_sub(1));
        }
        if resp.strip.double_clicked() || resp.tab_double_clicked {
            actions.push(Action::ToggleCollapse(g));
        }
        if !locked && resp.strip.dragged() {
            dragging = Some(g);
        }
        if !locked
            && resp.strip.drag_stopped()
            && let Some(p) = ui.ctx().pointer_interact_pos()
        {
            actions.push(Action::Move(g, drop_before(&order, &rects, g, p.y)));
        }
        if dragging == Some(g) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        strip_menu_on_right_click(ui, &resp);
        egui::Popup::menu(&resp.menu).show(|ui| {
            ui.set_min_width(170.0);
            if tabs.get(sel) == Some(&"Layers") {
                crate::layer_row_ui::panel_menu(app, ui);
                ui.separator();
            }
            if ui.button(if collapsed { tl!("Expand Panel Group") } else { tl!("Collapse Panel Group") }).clicked() {
                actions.push(Action::ToggleCollapse(g));
                ui.close();
            }
            let pos = order.iter().position(|x| *x == g).unwrap_or(0);
            if ui.add_enabled(!locked && pos > 0, egui::Button::new(tl!("Move Group Up"))).clicked() {
                actions.push(Action::Move(g, order.get(pos.saturating_sub(1)).copied()));
                ui.close();
            }
            if ui.add_enabled(!locked && pos + 1 < order.len(), egui::Button::new(tl!("Move Group Down"))).clicked() {
                actions.push(Action::Move(g, order.get(pos + 2).copied()));
                ui.close();
            }
            ui.separator();
            if ui.button(tl!("Close Tab Group")).clicked() {
                actions.push(Action::Close(g));
                ui.close();
            }
        });
        // Splitter in the gap below this group: resizes it against the next expanded group.
        if i + 1 < rects.len() && !collapsed && rects.iter().skip(i + 1).any(|(n, _)| !app.ui.dock.is_collapsed(*n)) {
            let gap = Rect::from_min_size(pos2(rect.left(), rect.bottom()), vec2(rect.width(), GAP)).expand2(vec2(0.0, 2.0));
            let sresp = ui.interact(gap, ui.id().with(("dock-splitter", g.key())), Sense::drag());
            if sresp.hovered() || sresp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                ui.painter().line_segment([gap.left_center(), gap.right_center()], Stroke::new(2.0, t.accent.gamma_multiply(0.7)));
            }
            if sresp.dragged() {
                resize(&mut app.ui.dock, &heights, i, sresp.drag_delta().y);
            }
        }
    }
    // Drop indicator while a group is dragged by its tab strip.
    if let (Some(g), Some(p)) = (dragging, ui.ctx().pointer_interact_pos()) {
        let before = drop_before(&order, &rects, g, p.y);
        let line_y = match before.and_then(|b| rects.iter().find(|(x, _)| *x == b)) {
            Some((_, r)) => r.top() - GAP / 2.0,
            None => rects.last().map_or(area.top(), |(_, r)| r.bottom() + GAP / 2.0),
        };
        ui.painter().line_segment([pos2(area.left(), line_y), pos2(area.right(), line_y)], Stroke::new(3.0, t.accent));
    }
    ui.ctx().data_mut(|d| {
        d.insert_temp(rects_id(), rects);
        d.insert_temp(strips_id(), strips);
    });
    ui.advance_cursor_after_rect(area);
    for a in actions {
        match a {
            Action::ToggleCollapse(g) => {
                let on = !app.ui.dock.is_collapsed(g);
                app.ui.dock.set_collapsed(g, on);
            }
            Action::Close(g) => *g.shown_mut(&mut app.ui.panels) = false,
            Action::Move(g, before) => {
                if before != Some(g) {
                    app.ui.dock.move_group(g, before);
                }
            }
        }
    }
}

fn rects_after_layout(heights: &[(Group, f32)], area: Rect) -> Vec<(Group, Rect)> {
    let mut y = area.top();
    heights
        .iter()
        .map(|(g, h)| {
            let r = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), h.max(0.0)));
            y = r.bottom() + GAP;
            (*g, r)
        })
        .collect()
}

/// The group the dragged one lands before when released at `y` (`None` = last).
fn drop_before(order: &[Group], rects: &[(Group, Rect)], dragged: Group, y: f32) -> Option<Group> {
    let hit = rects.iter().find(|(_, r)| y < r.center().y).map(|(g, _)| *g);
    match hit {
        // Dropping onto itself, or just below itself, keeps the place.
        Some(g) if g == dragged => Some(dragged),
        Some(g) => {
            let after_self = order.iter().position(|x| *x == dragged).zip(order.iter().position(|x| *x == g)).is_some_and(|(a, b)| b == a + 1);
            if after_self { Some(dragged) } else { Some(g) }
        }
        None => None,
    }
}

/// Splitter `i` (below group `i`) dragged by `dy`: group `i` grows or shrinks against the next
/// expanded group (or the filler, which absorbs the difference).
fn resize(layout: &mut DockLayout, heights: &[(Group, f32)], i: usize, dy: f32) {
    if !dy.is_finite() || dy == 0.0 {
        return;
    }
    let Some(&(g, h)) = heights.get(i) else { return };
    let filler = heights.iter().rposition(|(g, _)| !layout.is_collapsed(*g));
    let Some(j) = heights.iter().enumerate().skip(i + 1).find(|(_, (n, _))| !layout.is_collapsed(*n)).map(|(j, _)| j) else { return };
    let Some(&(n, nh)) = heights.get(j) else { return };
    // The first drag pins the other groups at the heights they show, so groups still at their
    // defaults (which give way to the filler) don't shift while this one is resized.
    for (k, (o, oh)) in heights.iter().enumerate() {
        if Some(k) != filler && !layout.is_collapsed(*o) {
            layout.heights.entry(*o).or_insert(*oh);
        }
    }
    let new_h = (h + dy).clamp(g.min_height(), (h + nh - n.min_height()).max(g.min_height()));
    layout.heights.insert(g, new_h);
    if Some(j) != filler {
        layout.heights.insert(n, (nh - (new_h - h)).max(n.min_height()));
    }
}

/// What `prefs.panelLayout` holds: the live layout and open panels.
fn snapshot(app: &PhotocraftApp) -> Value {
    json!({"workspace": app.ui.workspace, "panels": app.ui.panels, "dockTabs": app.ui.dock_tabs, "dock": app.ui.dock})
}

/// Remember the layout in the preferences once the user lets go of the mouse (Workspace ›
/// Remember Workspace Changes). Cheap: a small JSON compare per frame.
pub fn persist(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !app.session.prefs().workspace.remember_workspace_changes || ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    let now = snapshot(app);
    if app.session.prefs().panel_layout != now {
        app.session.prefs.edit(|p| p.panel_layout = now);
    }
}

/// Restore the remembered layout at launch. Unreadable parts keep their defaults.
pub fn restore(app: &mut PhotocraftApp) {
    if !app.session.prefs().workspace.remember_workspace_changes {
        return;
    }
    let saved = app.session.prefs().panel_layout.clone();
    // A layout remembered before the Photoshop workspace existed: start on it, once.
    if saved.get("dock").is_some_and(|d| d.get("joined").is_none()) {
        app.ui.workspace = PHOTOSHOP.into();
        crate::menus::apply_workspace(app);
        return;
    }
    apply(app, &saved);
    app.ui.dock.flyout = None;
    if let Some(ws) = saved.get("workspace").and_then(Value::as_str) {
        app.ui.workspace = ws.to_string();
    }
}

/// Apply the `panels`, `dockTabs` and `dock` parts of a saved layout (a workspace or
/// `panelLayout`). Missing or invalid parts are left alone.
pub fn apply(app: &mut PhotocraftApp, v: &Value) {
    if let Some(p) = v.get("panels").and_then(|p| serde_json::from_value(p.clone()).ok()) {
        app.ui.panels = p;
    }
    if let Some(t) = v.get("dockTabs").and_then(|t| serde_json::from_value(t.clone()).ok()) {
        app.ui.dock_tabs = t;
    }
    if let Some(d) = v.get("dock").and_then(|d| serde_json::from_value(d.clone()).ok()) {
        app.ui.dock = d;
    }
}

#[cfg(test)]
#[path = "dock_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "dock_joined_tests.rs"]
mod joined_tests;
