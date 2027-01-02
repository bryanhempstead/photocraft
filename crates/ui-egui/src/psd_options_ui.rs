//! Photoshop Format Options: the one prompt a PSD/PSB save shows when Preferences › File
//! Handling is "Ask" for Maximize PSD Compatibility or Image Previews, as Photoshop does.
//!
//! The save is parked in [`Prompt`] while the modal is up and written once answered. Automation
//! saves, and the save a closing document waits on, never prompt: "Ask" is "Always" there.

use photocraft_doc::DocId;
use photocraft_engine::prefs::Ask;

use crate::{ExportSettings, PhotocraftApp};

/// A save waiting on the answer.
pub struct Prompt {
    /// The document being saved, whichever tab is in front when the answer comes.
    doc: DocId,
    pub path: String,
    /// File › Save a Copy: the document keeps its own path and unsaved state.
    pub copy: bool,
    /// The "Maximize Compatibility" box, when that is asked.
    pub compatibility: Option<bool>,
    /// The "Image Preview" box, when that is asked.
    pub preview: Option<bool>,
    pub dont_ask_again: bool,
}

/// What the preferences say a save writes ("Ask" is "Always" here).
pub(crate) fn settings(app: &PhotocraftApp) -> ExportSettings {
    let f = &app.session.prefs().file_handling;
    ExportSettings { psd_blank_composite: f.psd_blank_composite(), psd_thumbnail: f.psd_thumbnail(), ..Default::default() }
}

fn is_psd_path(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && (ext.eq_ignore_ascii_case("psd") || ext.eq_ignore_ascii_case("psb")))
}

/// Parks a save of the active document behind the prompt when there is something to ask;
/// `false` when the caller should write now.
pub(crate) fn park(app: &mut PhotocraftApp, path: &str, copy: bool) -> bool {
    if !is_psd_path(path) || app.automation_input || app.discard.is_some() {
        return false;
    }
    let f = &app.session.prefs().file_handling;
    let Some(st) = app.session.active() else { return false };
    // A file without layers always keeps its picture, so there is nothing to ask about it.
    let compatibility = (f.maximize_psd_compatibility == Ask::Ask && photocraft_io::tiff_layers::would_write_layers(&st.doc)).then_some(true);
    let preview = (f.image_previews == Ask::Ask).then_some(true);
    if compatibility.is_none() && preview.is_none() {
        return false;
    }
    app.psd_options = Some(Prompt { doc: st.doc.id, path: path.to_string(), copy, compatibility, preview, dont_ask_again: false });
    true
}

/// Writes the parked save with the prompt's answers.
fn finish(app: &mut PhotocraftApp, p: Prompt) -> Result<(), String> {
    let i = app.session.documents().iter().position(|d| d.doc.id == p.doc).ok_or("the document was closed")?;
    app.session.set_active(i);
    if p.dont_ask_again {
        let choice = |on| if on { Ask::Always } else { Ask::Never };
        app.session.edit_prefs(|prefs| {
            if let Some(on) = p.compatibility {
                prefs.file_handling.maximize_psd_compatibility = choice(on);
            }
            if let Some(on) = p.preview {
                prefs.file_handling.image_previews = choice(on);
            }
        });
    }
    let mut s = settings(app);
    if let Some(on) = p.compatibility {
        s.psd_blank_composite = !on;
    }
    if let Some(on) = p.preview {
        s.psd_thumbnail = on;
    }
    if p.copy { crate::view_cmds::write_copy(app, &p.path, &s).map(|_| ()) } else { app.write_document(p.path, &s).map(|_| ()) }
}

pub fn show(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(p) = &mut app.psd_options else { return };
    let (mut ok, mut cancel) = (false, false);
    let modal = egui::Modal::new(egui::Id::new("psd-options")).show(ctx, |ui| {
        ui.set_max_width(420.0);
        ui.label(egui::RichText::new(tl!("Photoshop Format Options")).font(crate::theme::semibold(15.0)));
        ui.add_space(4.0);
        crate::widgets::hairline(ui);
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        if let Some(on) = &mut p.compatibility {
            crate::widgets::checkbox(ui, on, tl!("Maximize Compatibility"));
        }
        if let Some(on) = &mut p.preview {
            crate::widgets::checkbox(ui, on, tl!("Image Preview"));
        }
        crate::widgets::checkbox(ui, &mut p.dont_ask_again, tl!("Don't show again"));
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ok = crate::widgets::primary_button(ui, tl!("OK"), 84.0).clicked();
            cancel = crate::widgets::secondary_button(ui, tl!("Cancel"), 84.0).clicked();
        });
    });
    cancel |= modal.should_close();
    if ok || ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        let Some(p) = app.psd_options.take() else { return };
        if let Err(e) = finish(app, p) {
            app.ui.status = crate::i18n::fmt(tl!("Save failed: {error}"), &[("error", &e)]);
            app.ui.status_error = true;
        }
    } else if cancel {
        app.psd_options = None;
        app.ui.status = tl!("Save cancelled").into();
        app.ui.status_error = false;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;

    /// What a fake save service saw: the file name, the document's layer count and the settings.
    type Writes = Arc<Mutex<Vec<(String, usize, ExportSettings)>>>;
    type Suggested = Arc<Mutex<Vec<String>>>;

    /// An app whose exporter records instead of encoding, with a two-layer document.
    fn app() -> (PhotocraftApp, Writes, Suggested) {
        let writes: Writes = Default::default();
        let suggested: Suggested = Default::default();
        let (w, s) = (writes.clone(), suggested.clone());
        let services = crate::Services {
            export: Some(Box::new(move |doc, path, settings| {
                w.lock().unwrap().push((path.to_string(), doc.layers.len(), settings.clone()));
                Ok((Vec::new(), Vec::new()))
            })),
            write: Some(Box::new(|_, _| Ok(()))),
            pick_save: Some(Box::new(move |name: &str| {
                s.lock().unwrap().push(name.to_string());
                Some(format!("/picked/{name}"))
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.sync_views();
        (app, writes, suggested)
    }

    fn set(app: &mut PhotocraftApp, path: &str, v: serde_json::Value) {
        app.run("prefs.set", json!({"values": {path: v}})).unwrap();
    }

    fn ask_both(app: &mut PhotocraftApp) {
        set(app, "fileHandling.maximizePsdCompatibility", json!("ask"));
        set(app, "fileHandling.imagePreviews", json!("ask"));
    }

    /// File › Save a Copy, through the menu as the user runs it.
    fn save_a_copy(app: &mut PhotocraftApp) {
        crate::menus::invoke(app, &egui::Context::default(), "file.saveACopy", json!({})).unwrap();
    }

    fn press_enter(app: &mut PhotocraftApp) {
        let ctx = egui::Context::default();
        PhotocraftApp::setup_context(&ctx, Default::default());
        // The theme's fonts are bound from the first frame on.
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let key = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let input = egui::RawInput { events: vec![key], ..Default::default() };
        ctx.run_ui(input, |ui| show(app, ui.ctx())).textures_delta.clear();
    }

    #[test]
    fn the_preferences_decide_what_a_psd_save_writes() {
        for (choice, blank, thumbnail) in [("always", false, true), ("never", true, false)] {
            let (mut app, writes, _) = app();
            set(&mut app, "fileHandling.maximizePsdCompatibility", json!(choice));
            set(&mut app, "fileHandling.imagePreviews", json!(choice));
            app.save_as(Some("/x/a.psd".into())).unwrap();
            assert!(app.psd_options.is_none(), "{choice} never asks");
            let w = writes.lock().unwrap();
            assert_eq!((w[0].2.psd_blank_composite, w[0].2.psd_thumbnail), (blank, thumbnail), "{choice}");
        }
    }

    #[test]
    fn ask_holds_the_save_for_one_prompt_and_remembers_when_told() {
        let (mut app, writes, _) = app();
        ask_both(&mut app);
        app.save_as(Some("/x/a.psd".into())).unwrap();
        assert!(writes.lock().unwrap().is_empty(), "nothing is written before the answer");
        let p = app.psd_options.as_mut().unwrap();
        assert_eq!((p.compatibility, p.preview), (Some(true), Some(true)));
        (p.compatibility, p.dont_ask_again) = (Some(false), true);
        // Another tab comes to the front: the parked document is still the one written.
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        press_enter(&mut app);
        assert!(app.psd_options.is_none());
        {
            let w = writes.lock().unwrap();
            assert_eq!(w.len(), 1);
            assert_eq!((w[0].0.as_str(), w[0].1, w[0].2.psd_blank_composite, w[0].2.psd_thumbnail), ("/x/a.psd", 2, true, true));
        }
        assert_eq!(app.session.active().unwrap().path.as_deref(), Some("/x/a.psd"));
        let f = &app.session.prefs().file_handling;
        assert_eq!((f.maximize_psd_compatibility, f.image_previews), (Ask::Never, Ask::Always));
    }

    #[test]
    fn a_parked_copy_leaves_the_document_unsaved() {
        let (mut app, writes, suggested) = app();
        ask_both(&mut app);
        save_a_copy(&mut app);
        assert!(writes.lock().unwrap().is_empty());
        press_enter(&mut app);
        assert_eq!(writes.lock().unwrap().len(), 1);
        assert!(suggested.lock().unwrap()[0].ends_with(" copy.psd"));
        let st = app.session.active().unwrap();
        assert_eq!((st.path.as_deref(), st.is_dirty()), (None, true));
    }

    #[test]
    fn automation_and_closing_saves_never_wait_for_a_prompt() {
        let (mut app, writes, _) = app();
        ask_both(&mut app);
        app.automation_input = true;
        app.save_as(Some("/x/a.psd".into())).unwrap();
        assert!(app.psd_options.is_none());
        app.automation_input = false;
        // "Save changes?" is up: a parked save would close the document unsaved.
        app.run("layer.new.layer", json!({})).unwrap();
        crate::menus::invoke(&mut app, &egui::Context::default(), "file.close", json!({})).unwrap();
        assert!(app.discard.is_some());
        app.save_as(Some("/x/b.psd".into())).unwrap();
        app.save_as(Some("/x/b.tif".into())).unwrap();
        assert!(app.psd_options.is_none() && app.tiff_options.is_none());
        let w = writes.lock().unwrap();
        assert_eq!(w.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["/x/a.psd", "/x/b.psd", "/x/b.tif"]);
        assert!(w[2].2.tiff_layers, "the layers are kept");
    }

    #[test]
    fn suggested_names_take_the_extension_case_but_existing_paths_keep_theirs() {
        for (lower, ext) in [(true, "psd"), (false, "PSD")] {
            let (mut app, writes, suggested) = app();
            set(&mut app, "fileHandling.lowercaseExtension", json!(lower));
            app.save_as(None).unwrap();
            save_a_copy(&mut app);
            let names = suggested.lock().unwrap().clone();
            assert!(names[0].ends_with(&format!(".{ext}")) && names[1].ends_with(&format!(" copy.{ext}")), "{names:?}");
            // A path already chosen, typed or opened is never re-cased.
            app.save_as(Some("/x/Mine.Psd".into())).unwrap();
            app.save_as(None).unwrap();
            assert_eq!(suggested.lock().unwrap().last().map(String::as_str), Some("/x/Mine.Psd"));
            assert_eq!(writes.lock().unwrap().last().map(|w| w.0.clone()), Some("/picked//x/Mine.Psd".to_string()));
        }
    }
}
