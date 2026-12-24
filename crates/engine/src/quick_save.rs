//! File › Export › Quick Export… (⌘⇧E): writes the document, or each chosen artboard, straight to
//! a folder under a given name and format, keeping its metadata. The dialog is `ui-egui`'s
//! `quick_save_ui`.

use std::sync::Arc;

use photocraft_doc::{Color, ColorMode, Document, LayerId, Size};
use rayon::prelude::*;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::file_cmds::{f64_param, join, native_doc, sanitize, str_param, write_file};
use crate::{EngineError, Result, Session};

pub const COMMAND: &str = "file.export.quickSave";

/// US print sizes: (id, label, width, height in inches, upright). A sheet turns to match its picture.
pub const PAGES: &[(&str, &str, f64, f64)] = &[
    ("letter", "Letter (8.5 × 11 in)", 8.5, 11.0),
    ("legal", "Legal (8.5 × 14 in)", 8.5, 14.0),
    ("tabloid", "Tabloid (11 × 17 in)", 11.0, 17.0),
    ("4x6", "4 × 6 in", 4.0, 6.0),
    ("5x7", "5 × 7 in", 5.0, 7.0),
    ("8x10", "8 × 10 in", 8.0, 10.0),
    ("11x14", "11 × 14 in", 11.0, 14.0),
    ("12x18", "12 × 18 in", 12.0, 18.0),
    ("13x19", "13 × 19 in", 13.0, 19.0),
    ("16x20", "16 × 20 in", 16.0, 20.0),
    ("18x24", "18 × 24 in", 18.0, 24.0),
    ("24x36", "24 × 36 in", 24.0, 36.0),
];

/// Every format a quick export can write: (extension, label). Which ones the dialog lists is
/// `prefs.export.quick_formats`.
pub const FORMATS: &[(&str, &str)] = &[
    ("jxl", "JPEG XL"),
    ("png", "PNG"),
    ("jpg", "JPG"),
    ("webp", "WebP"),
    ("tif", "TIFF"),
    ("pdf", "PDF"),
    ("psd", "PSD"),
    ("gif", "GIF"),
    ("bmp", "BMP"),
    ("tga", "Targa"),
];

/// How a picture sits on a print size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// All of it, with white where the shapes differ.
    Whole,
    /// The page is covered; what sticks out is cut off.
    Fill,
    /// At the document's own resolution, centred.
    Actual,
}

/// `doc` flattened over white in the middle of a `w` × `h` inch sheet (`None`: a sheet its own
/// size). Its pixels are never resampled: the sheet's resolution is what makes them fit.
fn on_page(doc: &Document, page: Option<(f64, f64)>, fit: Fit, srgb: bool) -> Result<Document> {
    let st = crate::web_cmds::WebSettings { convert_to_srgb: srgb, ..Default::default() };
    let (doc, _, _) = crate::web_cmds::web_document(doc, &json!({}), &st)?;
    let (iw, ih) = (f64::from(doc.size.width), f64::from(doc.size.height));
    let own = f64::from(doc.resolution_dpi).max(1.0);
    let (size, dpi) = match page {
        // A PDF page is at most 200 inches a side.
        None => (doc.size, own.max(iw.max(ih) / 200.0)),
        Some((w, h)) => {
            let (w, h) = if (iw > ih) == (w > h) || iw == ih { (w, h) } else { (h, w) };
            let dpi = match fit {
                Fit::Whole => (iw / w).max(ih / h),
                Fit::Fill => (iw / w).min(ih / h),
                Fit::Actual => own,
            };
            let (pw, ph) = ((w * dpi).round().max(1.0), (h * dpi).round().max(1.0));
            if pw * ph > f64::from(1u32 << 30) {
                return Err(bad(format!("{} is too large for this print size", doc.name)));
            }
            (Size::new(pw as u32, ph as u32), dpi)
        }
    };
    let buf = photocraft_compose::flatten(&doc).over_background([1.0; 3]);
    let mut out = Document::with_background(&doc.name, size, ColorMode::Rgb, doc.depth, Color::WHITE);
    let (sw, sh, dw, dh) = (doc.size.width as usize, doc.size.height as usize, size.width as usize, size.height as usize);
    let (cw, ch) = (sw.min(dw), sh.min(dh));
    let (sx, sy, dx, dy) = ((sw - cw) / 2, (sh - ch) / 2, (dw - cw) / 2, (dh - ch) / 2);
    if let Some(s) = out.layers.first_mut().and_then(|l| l.surface_mut()) {
        let fmt = s.format();
        // In bands, so no second full-size float copy is made.
        for y in (0..ch).step_by(256) {
            let rows = 256.min(ch - y);
            let vals: Vec<f32> = (y..y + rows)
                .flat_map(|r| &buf.px[(sy + r) * sw + sx..(sy + r) * sw + sx + cw])
                .flat_map(|px| photocraft_raster::from_rgba(&fmt, *px))
                .collect();
            let (x0, y0) = (dx as i32, (dy + y) as i32);
            s.write_region(photocraft_geom::Rect::new(x0, y0, x0 + cw as i32, y0 + rows as i32), &vals);
        }
    }
    out.resolution_dpi = dpi as f32;
    out.icc_profile = doc.icc_profile.clone();
    out.metadata.exif = doc.metadata.exif.clone();
    out.metadata.xmp = doc.metadata.xmp.clone();
    Ok(out)
}

/// One file to write: a picture, or a PDF of one or more pages.
struct Job {
    docs: Vec<Arc<Document>>,
    path: String,
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: COMMAND.into(), msg: msg.into() }
}

/// `<dir>/<name>.<ext>`, or `<name>-2`, `-3`… when that file exists or is already `taken`: a quick
/// export never replaces an earlier one. Compared ignoring case, as macOS and Windows do.
fn free_path(dir: &str, name: &str, ext: &str, taken: &[String]) -> String {
    let mut n = 1u32;
    loop {
        let path = join(dir, &if n == 1 { format!("{name}.{ext}") } else { format!("{name}-{n}.{ext}") });
        if !std::path::Path::new(&path).exists() && !taken.iter().any(|t| t.to_lowercase() == path.to_lowercase()) {
            return path;
        }
        n += 1;
    }
}

fn quick_save(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let mut dir = str_param(p, "dir", COMMAND)?.to_string();
    if let Some(folder) = p.get("folder").and_then(Value::as_str).filter(|f| !f.trim().is_empty()) {
        dir = join(&dir, &sanitize(folder));
    }
    let suffix = p.get("suffix").and_then(Value::as_str).unwrap_or_default();
    let quality = f64_param(p, "quality").unwrap_or(90.0).clamp(1.0, 100.0).round() as u8;
    let items = p.get("items").and_then(Value::as_array).filter(|v| !v.is_empty()).ok_or_else(|| bad("nothing chosen to export"))?;

    let page = match p.get("page").and_then(Value::as_str).filter(|v| !v.is_empty()) {
        Some(id) => Some(PAGES.iter().find(|q| q.0 == id).map(|q| (q.2, q.3)).ok_or_else(|| bad(format!("unknown print size `{id}`")))?),
        None => None,
    };
    let fit = match p.get("fit").and_then(Value::as_str) {
        Some("fill") => Fit::Fill,
        Some("actual") => Fit::Actual,
        _ => Fit::Whole,
    };

    // Every name is settled before any picture is encoded.
    let mut jobs: Vec<Job> = Vec::new();
    let mut pages = Vec::new();
    let mut taken = Vec::new();
    let mut claim = |name: &str, ext: &str| {
        let path = free_path(&dir, &sanitize(&format!("{}{suffix}", name.trim())), ext, &taken);
        taken.push(path.clone());
        path
    };
    let one_pdf = p.get("onePdf").and_then(Value::as_str).filter(|n| !n.trim().is_empty());
    for it in items {
        let ext = it.get("format").and_then(Value::as_str).unwrap_or("jxl").trim_start_matches('.').to_ascii_lowercase();
        let one = match it.get("artboard").and_then(Value::as_u64) {
            Some(id) => {
                let mut one = crate::artboard_cmds::artboard_document(&doc, LayerId(id)).ok_or_else(|| bad(format!("no artboard {id}")))?;
                // The photo on this board describes it better than the document around it.
                if let Some(m) = photocraft_io::placed_metadata(&one) {
                    one.metadata.exif = m.exif.map(Arc::new);
                    one.metadata.xmp = m.xmp.or(one.metadata.xmp);
                }
                Arc::new(one)
            }
            None => doc.clone(),
        };
        if ext == "pdf" && one_pdf.is_some() {
            pages.push(one);
            continue;
        }
        let name = it.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).unwrap_or(&one.name);
        jobs.push(Job { path: claim(name, &ext), docs: vec![one] });
    }
    if let (Some(name), false) = (one_pdf, pages.is_empty()) {
        jobs.push(Job { path: claim(name, "pdf"), docs: pages });
    }

    let mut opts = photocraft_io::ExportOptions::default();
    opts.encode.jpeg_quality = quality;
    opts.encode.jxl_quality = quality;
    opts.encode.webp_quality = quality;
    opts.encode.webp_lossless = quality == 100;
    let export = |d: &Document, path: &str| photocraft_io::export(d, path, &opts).map_err(|e| EngineError::Other(format!("{}: {e}", d.name)));
    // All files are encoded first: a format that can't hold one of them leaves no half set.
    let encoded: Vec<(Vec<u8>, Vec<String>)> = jobs
        .par_iter()
        .map(|job| {
            if job.path.ends_with(".pdf") {
                let mut warnings = Vec::new();
                let mut sheets = Vec::new();
                for d in &job.docs {
                    let sheet = on_page(d, page, fit, true)?;
                    let r = export(&sheet, "page.jpg")?;
                    warnings.extend(r.warnings);
                    sheets.push((sheet.size.width, sheet.size.height, sheet.resolution_dpi, r.bytes));
                }
                return Ok((crate::artboard_cmds::raster_pdf(&sheets), warnings));
            }
            let d = &job.docs[0];
            let r = if page.is_some() { export(&on_page(d, page, fit, false)?, &job.path)? } else { export(d, &job.path)? };
            Ok((r.bytes, r.warnings))
        })
        .collect::<Result<_>>()?;
    #[cfg(not(target_arch = "wasm32"))]
    std::fs::create_dir_all(&dir).map_err(|e| EngineError::Other(format!("{dir}: {e}")))?;
    let mut warnings = Vec::new();
    for (job, (bytes, w)) in jobs.iter().zip(&encoded) {
        write_file(&job.path, bytes)?;
        warnings.extend(w.iter().cloned());
    }
    crate::automate_cmds::fire_event(s, "export");
    Ok(json!({"dir": dir, "files": taken, "warnings": warnings}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: COMMAND,
        label: "Quick Export…",
        menu: &["File", "Export"],
        shortcut: Some("Cmd+Shift+E"),
        params: r##"{"dir":path,"folder":str? (a new folder inside dir),"suffix":str? (after every name, e.g. "-06.27.2026"),"quality":1..100=90 (JPEG XL, JPEG, WebP; 100 = lossless for JPEG XL and WebP),"items":[{"artboard":id? (default: the whole document),"name":str?,"format":"jxl|png|jpg|webp|tif|pdf|psd|gif|bmp|tga"="jxl"}] (in page order),"onePdf":str? (every "pdf" item as a page of one PDF of this name),"page":"letter|legal|tabloid|4x6|5x7|8x10|11x14|12x18|13x19|16x20|18x24|24x36"? (a US print size, turned to match each picture),"fit":"whole|fill|actual"="whole"} → {dir, files, warnings} (never replaces a file: adds -2, -3…)"##,
        enabled: native_doc,
        journal: true,
        run: quick_save,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boards_go_out_with_their_own_names_formats_and_metadata() {
        let dir = std::env::temp_dir().join(format!("photocraft-quick-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.to_string_lossy().into_owned();
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 40, "height": 30, "name": "wall"})).unwrap();
        let mut ids = Vec::new();
        for (x, n) in [(0, "one"), (50, "two")] {
            ids.push(s.execute("layer.new.artboard", json!({"rect": [x, 0, 20, 10], "name": n})).unwrap()["layer"].as_u64().unwrap());
        }
        // A photo with camera data, placed on the second board only.
        let exif = photocraft_algo::exif::build(&photocraft_algo::exif::CameraInfo { model: Some("Cam".into()), ..Default::default() });
        let photo = photocraft_codecs::Image::from_u8(20, 10, photocraft_codecs::ChannelLayout::Rgb, vec![90; 600])
            .unwrap()
            .with_meta(photocraft_codecs::Metadata { exif: Some(exif), ..Default::default() });
        let jpg = photocraft_codecs::encode(&photo, photocraft_codecs::Format::Jpeg, &Default::default()).unwrap();
        crate::file_cmds::place_bytes(&mut s, "photo.jpg", jpg, None, &json!({"x": 60, "y": 5})).unwrap();

        let p = json!({"dir": dir, "folder": "set", "suffix": "-06.27.2026",
            "items": [{"artboard": ids[0], "name": "first", "format": "png"}, {"artboard": ids[1], "format": "webp"}]});
        let r = s.execute(COMMAND, p.clone()).unwrap();
        let files: Vec<&str> = r["files"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(files, [format!("{dir}/set/first-06.27.2026.png"), format!("{dir}/set/two-06.27.2026.webp")]);
        let png = std::fs::read(files[0]).unwrap();
        let img = photocraft_codecs::decode(&png).unwrap();
        assert_eq!(img.dimensions(), (20, 10));
        assert!(img.meta.exif.is_none(), "the other board's photo is not this one's");
        let m = photocraft_codecs::read_metadata(&std::fs::read(files[1]).unwrap()).unwrap();
        assert_eq!(photocraft_algo::exif::read(&m.exif.unwrap()).model.as_deref(), Some("Cam"));
        // Again: nothing is replaced.
        let r = s.execute(COMMAND, p).unwrap();
        assert_eq!(r["files"][0], json!(format!("{dir}/set/first-06.27.2026-2.png")));
        assert_eq!(std::fs::read(files[0]).unwrap(), png);
        assert!(s.execute(COMMAND, json!({"dir": dir, "items": []})).is_err());

        // One PDF, pages in the order given, on Letter sheets turned to match (20 × 10 pictures).
        let items = json!([{"artboard": ids[1], "format": "pdf"}, {"artboard": ids[0], "format": "pdf"}]);
        let r = s.execute(COMMAND, json!({"dir": dir, "onePdf": "both", "page": "letter", "items": items})).unwrap();
        assert_eq!(r["files"], json!([format!("{dir}/both.pdf")]));
        let pdf = std::fs::read(format!("{dir}/both.pdf")).unwrap();
        let text = String::from_utf8_lossy(&pdf).into_owned();
        assert!(text.contains("/Count 2"));
        let first = text.find("Cam").unwrap();
        assert!(first < text.rfind("/Type /Page ").unwrap(), "the photo's board is the first page and keeps its camera data");
        let bx: Vec<f64> = text.split("/MediaBox [0 0 ").nth(1).unwrap().split(']').next().unwrap().split(' ').map(|v| v.parse().unwrap()).collect();
        assert!((bx[0] - 792.0).abs() < 20.0 && bx[0] > bx[1], "a landscape sheet: {bx:?}");
        // Apart: a file each.
        let r = s.execute(COMMAND, json!({"dir": dir, "items": items})).unwrap();
        assert_eq!(r["files"], json!([format!("{dir}/two.pdf"), format!("{dir}/one.pdf")]));
        assert!(s.execute(COMMAND, json!({"dir": dir, "page": "a4", "items": items})).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picture_sits_on_a_print_size() {
        let mut d = Document::with_background("p", Size::new(800, 800), ColorMode::Rgb, photocraft_doc::SampleType::U8, Color::rgb(1.0, 0.0, 0.0));
        d.resolution_dpi = 200.0;
        let at = |fit, x: usize, y: usize| {
            let o = on_page(&d, Some((8.0, 10.0)), fit, false).unwrap();
            let w = o.size.width as usize;
            (o.size.width, o.size.height, o.resolution_dpi, photocraft_compose::flatten(&o).px[y * w + x][1] > 0.5)
        };
        assert_eq!(at(Fit::Whole, 400, 50), (800, 1000, 100.0, true), "white above");
        assert_eq!(at(Fit::Whole, 400, 150), (800, 1000, 100.0, false));
        assert_eq!(at(Fit::Fill, 0, 0), (640, 800, 80.0, false), "covered to the corner");
        assert_eq!(at(Fit::Actual, 399, 1000), (1600, 2000, 200.0, true));
        assert_eq!(at(Fit::Actual, 800, 1000), (1600, 2000, 200.0, false));
    }
}
