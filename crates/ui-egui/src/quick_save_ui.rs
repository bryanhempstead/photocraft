//! File › Export › Quick Export… (⌘⇧E). A document without artboards is written at once; with
//! artboards a dialog lists them, each with its own name and format. The folder and options are
//! remembered across restarts (`prefs.dialogs`). Work is done by the engine's `file.export.quickSave`.

use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::state::DialogKind;
use crate::theme::Tokens;

pub const COMMAND: &str = photocraft_engine::quick_save::COMMAND;
const FITS: [(&str, &str); 3] = [("whole", "Fit Whole Picture"), ("fill", "Fill the Page (Crops)"), ("actual", "Actual Size")];
/// The choices kept for next time.
const KEPT: [&str; 9] = ["dir", "format", "date", "group", "quality", "open", "onePdf", "page", "fit"];

pub fn owns(f: &Map<String, Value>) -> bool {
    f.contains_key("__quickSave")
}

fn text(f: &Map<String, Value>, k: &str) -> String {
    f.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn on(f: &Map<String, Value>, k: &str) -> bool {
    f.get(k).and_then(Value::as_bool).unwrap_or(false)
}

/// The formats chosen in Preferences › Export; JPEG XL when none is.
fn formats(app: &PhotocraftApp) -> Vec<(String, &'static str)> {
    let on = &app.session.prefs().export.quick_formats;
    let v: Vec<_> = photocraft_engine::quick_save::FORMATS.iter().filter(|(k, _)| on.iter().any(|o| o == k)).map(|(k, l)| (k.to_string(), *l)).collect();
    if v.is_empty() { vec![("jxl".into(), "JPEG XL")] } else { v }
}

/// Today as it goes at the end of a name: `-06.27.2026`.
#[cfg(not(target_arch = "wasm32"))]
fn date_suffix() -> String {
    chrono::Local::now().format("-%m.%d.%Y").to_string()
}
#[cfg(target_arch = "wasm32")]
fn date_suffix() -> String {
    String::new()
}

fn desktop() -> String {
    std::env::home_dir().map(|h| h.join("Desktop").to_string_lossy().into_owned()).unwrap_or_default()
}

/// The remembered choices over the defaults; a damaged entry falls back to its default, and a
/// folder that is gone (an unplugged drive) to the Desktop.
fn choices(app: &PhotocraftApp) -> Map<String, Value> {
    let mut f = Map::new();
    let defaults = [json!(desktop()), json!("jxl"), json!(true), json!(false), json!(90), json!(false), json!(true), json!(""), json!("whole")];
    let saved = app.session.prefs().dialogs.get(COMMAND);
    for (k, d) in KEPT.into_iter().zip(defaults) {
        let v = saved.and_then(|s| s.get(k)).filter(|v| std::mem::discriminant(*v) == std::mem::discriminant(&d));
        f.insert(k.into(), v.cloned().unwrap_or(d));
    }
    if !std::path::Path::new(&text(&f, "dir")).is_dir() {
        f.insert("dir".into(), json!(desktop()));
    }
    let formats = formats(app);
    if !formats.iter().any(|(k, _)| *k == text(&f, "format")) {
        f.insert("format".into(), json!(formats[0].0));
    }
    f
}

/// The command without parameters (menu, shortcut).
pub fn start(app: &mut PhotocraftApp) -> Result<Value, String> {
    let doc = app.session.active().ok_or("no document")?.doc.clone();
    let mut f = choices(app);
    let stem = doc.name.rsplit_once('.').map_or(doc.name.as_str(), |(a, _)| a).to_string();
    let format = f["format"].clone();
    let boards = doc.artboards();
    if boards.len() < 2 {
        // No questions asked, so nothing carried over from the dialog but where files go: always
        // a JPEG XL of the whole picture.
        let id = boards.first().map(|b| b.0.0);
        f.insert("group".into(), json!(false));
        f.insert("items".into(), json!([{"artboard": id, "name": stem, "format": "jxl", "on": true}]));
        f.insert("page".into(), json!(""));
        return export(app, &f);
    }
    // Top of the Layers panel first.
    let items: Vec<Value> = boards
        .iter()
        .rev()
        .map(|b| json!({"artboard": b.0.0, "name": doc.layer(b.0).map(|l| l.name.clone()).unwrap_or_default(), "format": format, "on": true}))
        .collect();
    f.insert("items".into(), json!(items));
    f.insert("folder".into(), json!(stem));
    f.insert("pdfName".into(), json!(stem));
    f.insert("__quickSave".into(), json!(true));
    f.insert("__label".into(), json!("Quick Export"));
    Ok(json!({"dialog": app.ui.open_dialog(DialogKind::Command, f)}))
}

fn export(app: &mut PhotocraftApp, f: &Map<String, Value>) -> Result<Value, String> {
    let items: Vec<Value> = f
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|i| i["on"] == json!(true))
        .map(|i| {
            let mut o = json!({"name": i["name"], "format": i["format"]});
            if i["artboard"].is_u64() {
                o["artboard"] = i["artboard"].clone();
            }
            o
        })
        .collect();
    let p = json!({
        "dir": text(f, "dir"),
        "folder": if on(f, "group") { text(f, "folder") } else { String::new() },
        "suffix": if on(f, "date") { date_suffix() } else { String::new() },
        "quality": f.get("quality").cloned().unwrap_or(json!(90)),
        "onePdf": if on(f, "onePdf") { text(f, "pdfName") } else { String::new() },
        "page": text(f, "page"),
        "fit": text(f, "fit"),
        "items": items,
    });
    let r = app.run(COMMAND, p)?;
    let dir = r["dir"].as_str().unwrap_or_default().to_string();
    let files = r["files"].as_array().map_or(0, Vec::len);
    app.ui.status = match r["files"][0].as_str() {
        Some(one) if files == 1 => format!("Exported {one}"),
        _ => format!("Exported {files} files to {dir}"),
    };
    app.ui.status_error = false;
    if on(f, "open")
        && let Some(open) = app.services.open_url.as_mut()
    {
        let _ = open(&dir);
    }
    Ok(r)
}

pub fn confirm(app: &mut PhotocraftApp, f: &Map<String, Value>) -> Result<Value, String> {
    let kept: Map<String, Value> = KEPT.iter().filter_map(|k| Some((k.to_string(), f.get(*k)?.clone()))).collect();
    app.session.prefs.edit(|p| p.dialogs.insert(COMMAND.into(), Value::Object(kept)));
    let r = export(app, f);
    if let Err(e) = &r {
        // Nothing was written: the choices come back to be corrected.
        app.ui.status = e.clone();
        app.ui.status_error = true;
        let mut again = f.clone();
        again.insert("__error".into(), json!(e));
        app.ui.open_dialog(DialogKind::Command, again);
    }
    r
}

pub fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui, f: &mut Map<String, Value>) {
    let t = Tokens::get(ui.ctx());
    let formats = formats(app);
    let mut items: Vec<Value> = f.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    ui.set_width(560.0);
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 12.0);

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tl!("Save to")).color(t.text_dim));
        if crate::widgets::secondary_button(ui, tl!("Choose…"), 84.0).clicked()
            && let Some(dir) = app.services.pick_folder.as_mut().and_then(|p| p(&text(f, "dir")))
        {
            f.insert("dir".into(), json!(dir));
        }
        ui.add(egui::Label::new(egui::RichText::new(text(f, "dir")).color(t.text)).truncate());
    });
    crate::widgets::hairline(ui);
    ui.horizontal(|ui| {
        let all = crate::widgets::secondary_button(ui, tl!("Select All"), 84.0).clicked();
        if all || crate::widgets::secondary_button(ui, tl!("Select None"), 84.0).clicked() {
            items.iter_mut().for_each(|i| i["on"] = json!(all));
        }
        let n = items.iter().filter(|i| i["on"] == json!(true)).count();
        ui.label(egui::RichText::new(format!("{n} of {}", items.len())).color(t.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(12.0);
            let same = items.iter().all(|i| i["format"] == items[0]["format"]);
            let mut fmt = if same { items[0]["format"].as_str().unwrap_or("jxl").to_string() } else { String::new() };
            if crate::widgets::dropdown(ui, "quick-save-all", &mut fmt, &formats, 84.0) {
                items.iter_mut().for_each(|i| i["format"] = json!(fmt));
                f.insert("format".into(), json!(fmt));
            }
            ui.label(egui::RichText::new(tl!("All formats")).color(t.text_dim));
        });
    });

    let suffix = if on(f, "date") { date_suffix() } else { String::new() };
    let last_id = egui::Id::new("quick-save-last");
    // A set height: the dialog doesn't move as boards are picked.
    egui::ScrollArea::vertical().max_height(264.0).auto_shrink([false, true]).show(ui, |ui| {
        let mut run = None;
        let mut dragged = None;
        let mut rows = Vec::new();
        for (i, it) in items.iter_mut().enumerate() {
            let row = ui.horizontal(|ui| {
                // Ids follow the board, not the row, so a drag survives the rows changing places.
                let board = it["artboard"].as_u64().unwrap_or(i as u64);
                let (grip, _) = ui.allocate_exact_size(egui::vec2(12.0, 14.0), egui::Sense::hover());
                let g = ui.interact(grip.expand(4.0), egui::Id::new(("quick-save-grip", board)), egui::Sense::drag());
                let ink = egui::Stroke::new(1.5, if g.hovered() || g.dragged() { t.text } else { t.text_dim });
                for y in [-4.0, 0.0, 4.0] {
                    ui.painter().hline(grip.x_range(), grip.center().y + y, ink);
                }
                if g.dragged() {
                    dragged = Some(i);
                }
                g.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(tl!("Drag to change the order"));
                let mut picked = it["on"] == json!(true);
                if crate::widgets::checkbox(ui, &mut picked, "").clicked() {
                    it["on"] = json!(picked);
                    // ⇧-click carries the choice over the run since the last click.
                    let from = ui.data(|d| d.get_temp::<usize>(last_id)).filter(|_| ui.input(|k| k.modifiers.shift));
                    run = Some((from.unwrap_or(i), i, picked));
                    ui.data_mut(|d| d.insert_temp(last_id, i));
                }
                let mut name = it["name"].as_str().unwrap_or_default().to_string();
                if ui.add(egui::TextEdit::singleline(&mut name).id_salt(("quick-save-name", board)).desired_width(262.0)).changed() {
                    it["name"] = json!(name);
                }
                ui.label(egui::RichText::new(format!("{suffix}.{}", it["format"].as_str().unwrap_or_default())).color(t.text_dim));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(12.0);
                    let mut fmt = it["format"].as_str().unwrap_or("jxl").to_string();
                    if crate::widgets::dropdown(ui, &format!("quick-save-format-{board}"), &mut fmt, &formats, 84.0) {
                        it["format"] = json!(fmt);
                    }
                });
            });
            rows.push(row.response.rect);
        }
        if let (Some(from), Some(p)) = (dragged, ui.input(|k| k.pointer.latest_pos())) {
            let to = rows.iter().position(|r| p.y < r.bottom() + 6.0).unwrap_or(rows.len() - 1);
            let it = items.remove(from);
            items.insert(to, it);
            // Held near the top or bottom edge, the list scrolls.
            ui.scroll_to_rect(egui::Rect::from_center_size(egui::pos2(rows[0].left(), p.y), egui::vec2(1.0, 48.0)), None);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.ctx().request_repaint();
        }
        if let Some((a, b, v)) = run {
            items.iter_mut().take(a.max(b) + 1).skip(a.min(b)).for_each(|i| i["on"] = json!(v));
        }
    });
    crate::widgets::hairline(ui);

    let check = |ui: &mut egui::Ui, f: &mut Map<String, Value>, key: &str, label: &str| {
        let mut v = on(f, key);
        if crate::widgets::checkbox(ui, &mut v, label).changed() {
            f.insert(key.into(), json!(v));
        }
        v
    };
    let picked = |k: &str| items.iter().filter(|i| i["on"] == json!(true) && i["format"] == json!(k)).count();
    if picked("pdf") > 1 {
        ui.horizontal(|ui| {
            if check(ui, f, "onePdf", tl!("One PDF, pages in this order")) {
                let mut name = text(f, "pdfName");
                if ui.add(egui::TextEdit::singleline(&mut name).id_salt("quick-save-pdf").desired_width(262.0)).changed() {
                    f.insert("pdfName".into(), json!(name));
                }
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tl!("Print size")).color(t.text_dim));
        let mut pages: Vec<(String, &str)> = vec![(String::new(), "Same as Artboard")];
        pages.extend(photocraft_engine::quick_save::PAGES.iter().map(|p| (p.0.to_string(), p.1)));
        let mut page = text(f, "page");
        if crate::widgets::dropdown(ui, "quick-save-page", &mut page, &pages, 160.0) {
            f.insert("page".into(), json!(page));
        }
        if !page.is_empty() {
            let fits: Vec<(String, &str)> = FITS.iter().map(|(k, l)| (k.to_string(), *l)).collect();
            let mut fit = text(f, "fit");
            if crate::widgets::dropdown(ui, "quick-save-fit", &mut fit, &fits, 160.0) {
                f.insert("fit".into(), json!(fit));
            }
        }
    });
    check(ui, f, "date", &format!("{} ({})", tl!("Date at the end"), date_suffix()));
    ui.horizontal(|ui| {
        if check(ui, f, "group", tl!("Put them in their own folder")) {
            let mut folder = text(f, "folder");
            if ui.add(egui::TextEdit::singleline(&mut folder).id_salt("quick-save-folder").desired_width(286.0)).changed() {
                f.insert("folder".into(), json!(folder));
            }
        }
    });
    check(ui, f, "open", tl!("Open the folder when done"));
    if items.iter().any(|i| i["on"] == json!(true) && matches!(i["format"].as_str(), Some("jxl" | "jpg" | "webp" | "pdf"))) {
        let mut q = f.get("quality").and_then(Value::as_f64).unwrap_or(90.0) as f32;
        crate::widgets::slider_row(ui, tl!("Quality"), &mut q, 1.0..=100.0, "%", None);
        f.insert("quality".into(), json!(q.round() as u32));
    }
    if let Some(e) = f.get("__error").and_then(Value::as_str) {
        ui.label(egui::RichText::new(format!("⚠ {e}")).color(t.text));
    }
    f.insert("items".into(), json!(items));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(dir: &str, boards: &[&str]) -> PhotocraftApp {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 40, "height": 30, "name": "wall"})).unwrap();
        for (i, n) in boards.iter().enumerate() {
            app.run("layer.new.artboard", json!({"rect": [i * 50, 0, 20, 10], "name": n})).unwrap();
        }
        app.session.prefs.edit(|p| p.dialogs.insert(COMMAND.into(), json!({"dir": dir, "format": "png", "quality": "lots"})));
        app
    }

    fn temp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("photocraft-quick-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().into_owned()
    }

    #[test]
    fn no_artboards_saves_at_once_under_the_dated_name() {
        let dir = temp("one");
        let mut app = app(&dir, &[]);
        let r = crate::menus::invoke(&mut app, &egui::Context::default(), COMMAND, json!({}));
        if !photocraft_io::can_write("jxl") {
            assert!(r.is_err(), "built without the JPEG XL encoder");
            return;
        }
        let r = r.unwrap();
        assert_eq!(r["files"], json!([format!("{dir}/wall{}.jxl", date_suffix())]));
        assert!(app.ui.dialogs.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn artboards_open_the_dialog_and_choices_are_remembered() {
        let dir = temp("many");
        let mut app = app(&dir, &["a", "b", "c"]);
        start(&mut app).unwrap();
        let id = app.ui.dialogs[0].id;
        let f = &mut app.ui.dialog_mut(id).unwrap().fields;
        assert_eq!(f["quality"], json!(90), "a damaged choice falls back");
        let items = f["items"].as_array().unwrap().clone();
        assert!(items.len() == 3 && items.iter().all(|i| i["on"] == json!(true)), "all picked at first");
        f["items"][1]["on"] = json!(false);
        f["items"][0]["format"] = json!("webp");
        f["items"][0]["name"] = json!("renamed");
        f["date"] = json!(false);
        f["group"] = json!(true);
        crate::dialogs::confirm(&mut app, id).unwrap();
        let mut got: Vec<String> = std::fs::read_dir(format!("{dir}/wall")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        got.sort();
        assert_eq!(got, ["a.png", "renamed.webp"]);
        let again = choices(&app);
        assert_eq!((again["date"].clone(), again["group"].clone(), again["dir"].clone()), (json!(false), json!(true), json!(dir)));
        // PDF pages follow the dialog's order.
        start(&mut app).unwrap();
        let id = app.ui.dialogs[0].id;
        let f = &mut app.ui.dialog_mut(id).unwrap().fields;
        f["items"].as_array_mut().unwrap().iter_mut().for_each(|i| i["format"] = json!("pdf"));
        f["page"] = json!("letter");
        let r = crate::dialogs::confirm(&mut app, id).unwrap();
        assert_eq!(r["files"], json!([format!("{dir}/wall/wall.pdf")]));
        assert_eq!(choices(&app)["page"], json!("letter"));
        // Preferences › Export decides what is offered; a remembered format that isn't gives way.
        app.run("prefs.set", json!({"values": {"export.quickFormats": ["psd", "png"]}})).unwrap();
        assert_eq!(formats(&app), [("png".to_string(), "PNG"), ("psd".to_string(), "PSD")]);
        app.session.prefs.edit(|p| p.dialogs.insert(COMMAND.into(), json!({"dir": dir, "format": "jxl"})));
        assert_eq!(choices(&app)["format"], json!("png"));
        app.run("prefs.set", json!({"values": {"export.quickFormats": []}})).unwrap();
        assert_eq!(formats(&app), [("jxl".to_string(), "JPEG XL")]);
        // Nothing picked: an explanation, and the dialog comes back.
        start(&mut app).unwrap();
        let id = app.ui.dialogs[0].id;
        for i in 0..3 {
            app.ui.dialog_mut(id).unwrap().fields["items"][i]["on"] = json!(false);
        }
        assert!(crate::dialogs::confirm(&mut app, id).is_err());
        assert_eq!(app.ui.dialogs.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_shortcut_is_quick_export() {
        assert_eq!(crate::shortcuts::default_shortcut(COMMAND).as_deref(), Some("Cmd+Shift+E"));
        assert_eq!(crate::shortcuts::default_shortcut("layer.mergeVisible"), None);
    }
}
