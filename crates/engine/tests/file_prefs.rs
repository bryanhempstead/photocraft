//! Preferences that change what placing and opening files do (General, File Handling, Camera Raw
//! Defaults). Each test sets the preference both ways.

use photocraft_doc::{Document, LayerContent};
use photocraft_engine::Session;
use serde_json::{Value, json};

/// A fresh temp folder; tests never touch real user folders.
fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("photocraft-file-prefs-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn set(s: &mut Session, path: &str, v: Value) {
    s.execute("prefs.set", json!({"values": {path: v}})).unwrap();
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn active_content(s: &Session) -> LayerContent {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().content.clone()
}

/// A solid red PNG of `w` × `h` px.
fn png(dir: &std::path::Path, w: u32, h: u32) -> String {
    let px: Vec<u8> = (0..w * h).flat_map(|_| [255u8, 0, 0]).collect();
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    let path = dir.join(format!("red{w}x{h}.png"));
    std::fs::write(&path, photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn smart_objects_when_placing_can_be_turned_off_but_linked_stays_smart() {
    let dir = tmp("smart");
    let file = png(&dir, 10, 10);
    for on in [true, false] {
        let mut s = Session::new();
        set(&mut s, "general.alwaysCreateSmartObjectsWhenPlacing", json!(on));
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        s.execute("file.placeEmbedded", json!({"path": file})).unwrap();
        match active_content(&s) {
            LayerContent::Smart(_) => assert!(on, "a smart object although the setting is off"),
            LayerContent::Raster(px) => {
                assert!(!on, "pixels although the setting is on");
                assert_eq!(px.content_bounds(), photocraft_geom::Rect::new(15, 15, 25, 25));
            }
            other => panic!("unexpected layer: {other:?}"),
        }
        s.execute("file.placeLinked", json!({"path": file})).unwrap();
        assert!(matches!(active_content(&s), LayerContent::Smart(_)), "Place Linked is always a smart object");
    }
}

/// A pixel layer placed for Free Transform drops the selection (in the same history step), so the
/// transform takes the whole layer.
#[test]
fn a_pixel_place_drops_the_selection_only_when_asked() {
    let dir = tmp("deselect");
    let file = png(&dir, 10, 10);
    for ask in [false, true] {
        let mut s = Session::new();
        set(&mut s, "general.alwaysCreateSmartObjectsWhenPlacing", json!(false));
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("file.placeEmbedded", json!({"path": file, "deselect": ask})).unwrap();
        assert_eq!(doc(&s).selection.is_none(), ask);
        assert!(s.undo());
        assert!(doc(&s).selection.is_some(), "undo brings the selection back");
    }
}

#[test]
fn resize_during_place_can_be_turned_off_and_params_still_win() {
    let dir = tmp("resize");
    let file = png(&dir, 200, 100);
    for on in [true, false] {
        let mut s = Session::new();
        set(&mut s, "general.resizeImageDuringPlace", json!(on));
        s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
        let r = s.execute("file.placeEmbedded", json!({"path": file})).unwrap();
        assert_eq!(r["scale"].as_f64(), Some(if on { 50.0 } else { 100.0 }), "on={on}");
        let r = s.execute("file.placeEmbedded", json!({"path": file, "fit": true})).unwrap();
        assert_eq!(r["scale"].as_f64(), Some(50.0), "fit wins, on={on}");
        let r = s.execute("file.placeEmbedded", json!({"path": file, "fit": false})).unwrap();
        assert_eq!(r["scale"].as_f64(), Some(100.0), "fit wins, on={on}");
        let r = s.execute("file.placeEmbedded", json!({"path": file, "scale": 25})).unwrap();
        assert_eq!(r["scale"].as_f64(), Some(25.0), "scale wins, on={on}");
    }
}

// ---------- File Handling: EXIF profile tag ----------

/// A JPEG with no embedded profile; with `color_space`, its EXIF says which one it is in.
fn jpeg_with_exif(color_space: Option<u16>) -> Vec<u8> {
    let px: Vec<u8> = (0..8 * 8).flat_map(|_| [200u8, 40, 40]).collect();
    let mut img = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    if let Some(cs) = color_space {
        // IFD0 with one entry (the Exif IFD pointer), then the Exif IFD with ColorSpace.
        let mut e = b"II*\0\x08\0\0\0\x01\0".to_vec();
        e.extend_from_slice(&[0x69, 0x87, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0]);
        e.extend_from_slice(&[1, 0, 0x01, 0xA0, 3, 0, 1, 0, 0, 0]);
        e.extend_from_slice(&cs.to_le_bytes());
        e.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        img.meta.exif = Some(e);
    }
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Jpeg, &Default::default()).unwrap()
}

#[test]
fn an_exif_srgb_tag_counts_unless_ignored() {
    let srgb = photocraft_cms::Builtin::Srgb.profile().to_bytes();
    for ignore in [false, true] {
        for (tag, is_srgb) in [(Some(1), true), (Some(0xFFFF), false), (None, false)] {
            let mut s = Session::new();
            set(&mut s, "fileHandling.ignoreExifProfileTag", json!(ignore));
            photocraft_engine::file_cmds::open_bytes_as(&mut s, "a.jpg", &jpeg_with_exif(tag), None, None).unwrap();
            let want = (!ignore && is_srgb).then(|| srgb.clone());
            assert_eq!(doc(&s).icc_profile, want, "ignore={ignore} tag={tag:?}");
        }
    }
}

// ---------- File Handling: PSD compatibility and previews ----------

/// A white Background with a red pixel layer in the middle and one alpha channel.
fn layered(dir: &std::path::Path) -> Session {
    let mut s = Session::new();
    set(&mut s, "general.alwaysCreateSmartObjectsWhenPlacing", json!(false));
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s.execute("file.placeEmbedded", json!({"path": png(dir, 10, 10)})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 5, "height": 5})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1", "channel": "new"})).unwrap();
    s
}

fn thumbnail_of(file: &photocraft_psd::PsdFile) -> Option<&[u8]> {
    file.resource(photocraft_psd::resources::ids::THUMBNAIL).map(|r| r.data.as_slice())
}

#[test]
fn psd_compatibility_never_writes_a_white_composite_and_keeps_the_layers() {
    let dir = tmp("compat");
    for (choice, real) in [("always", true), ("ask", true), ("never", false)] {
        let mut s = layered(&dir);
        set(&mut s, "fileHandling.maximizePsdCompatibility", json!(choice));
        let path = dir.join(format!("{choice}.psd")).to_string_lossy().into_owned();
        s.execute("file.saveACopy", json!({"path": path})).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let file = photocraft_psd::PsdFile::from_bytes(&bytes).unwrap();
        assert_eq!(file.has_real_merged_data(), Some(real), "{choice}");
        let merged = file.decode_merged().unwrap();
        // The middle pixel of the red plane and of the green plane.
        let middle = 15 * 40 + 20;
        assert_eq!((merged[middle], merged[40 * 30 + middle]), if real { (255, 0) } else { (255, 255) }, "{choice}");
        if !real {
            assert!(merged[..3 * 40 * 30].iter().all(|&v| v == 255), "a white composite");
        }
        // The alpha channel still follows the colour planes.
        assert_eq!((merged[3 * 40 * 30], merged[4 * 40 * 30 - 1]), (255, 0), "{choice}");
        let back = photocraft_io::import("back.psd", &bytes).unwrap().document;
        assert_eq!(back.layers.len(), 2, "{choice}");
        assert_eq!(back.layers[1].surface().unwrap().content_bounds(), photocraft_geom::Rect::new(15, 10, 25, 20), "{choice}");
        assert_eq!(back.channels.len(), 1, "{choice}");
    }
}

#[test]
fn a_flat_psd_keeps_its_picture_even_without_compatibility() {
    let dir = tmp("flat");
    let mut s = Session::new();
    set(&mut s, "fileHandling.maximizePsdCompatibility", json!("never"));
    photocraft_engine::file_cmds::open_bytes_as(&mut s, "a.jpg", &jpeg_with_exif(None), None, None).unwrap();
    let path = dir.join("flat.psd").to_string_lossy().into_owned();
    s.execute("file.saveACopy", json!({"path": path})).unwrap();
    let file = photocraft_psd::PsdFile::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(file.has_real_merged_data(), Some(true));
    assert!(file.decode_merged().unwrap().iter().any(|&v| v != 255));
}

#[test]
fn image_previews_write_the_thumbnail_unless_never() {
    let dir = tmp("thumb");
    for (choice, want) in [("always", true), ("ask", true), ("never", false)] {
        let mut s = Session::new();
        set(&mut s, "fileHandling.imagePreviews", json!(choice));
        s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
        let path = dir.join(format!("{choice}.psd")).to_string_lossy().into_owned();
        s.execute("file.saveACopy", json!({"path": path})).unwrap();
        let file = photocraft_psd::PsdFile::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
        let thumb = thumbnail_of(&file);
        assert_eq!(thumb.is_some(), want, "{choice}");
        if let Some(t) = thumb {
            let word = |i: usize| u32::from_be_bytes(t[i * 4..i * 4 + 4].try_into().unwrap());
            // Format 1 (JPEG), 160 × 80, rows padded to 4 bytes, then the compressed size.
            assert_eq!([word(0), word(1), word(2), word(3), word(4), word(5)], [1, 160, 80, 480, 38400, (t.len() - 28) as u32]);
            assert_eq!(&t[24..30], &[0, 24, 0, 1, 0xFF, 0xD8]);
            let jpg = photocraft_io::import("t.jpg", &t[28..]).unwrap().document;
            assert_eq!((jpg.size.width, jpg.size.height), (160, 80));
        }
    }
}

// ---------- File Handling: extension case ----------

#[test]
fn layer_files_get_the_extension_case_asked_for() {
    for lower in [true, false] {
        let dir = tmp(&format!("case{lower}"));
        let mut s = Session::new();
        set(&mut s, "fileHandling.lowercaseExtension", json!(lower));
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let r = s.execute("file.export.layersToFiles", json!({"dir": dir.to_string_lossy()})).unwrap();
        let path = r["files"][0].as_str().unwrap();
        assert!(path.ends_with(if lower { ".png" } else { ".PNG" }), "{path}");
        assert!(std::path::Path::new(path).exists(), "{path}");
    }
}

// ---------- Camera Raw Defaults ----------

/// A small synthetic camera raw (DNG).
fn dng() -> Vec<u8> {
    use photocraft_raw::testgen::{DngSpec, mosaic, scene};
    let (w, h) = (64, 48);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
    spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
    spec.build()
}

/// Opens the raw with one Camera Raw Default changed (`null` changes nothing).
fn open_raw_with(key: &str, v: Value) -> Session {
    let mut s = Session::new();
    if !v.is_null() {
        set(&mut s, &format!("rawDefaults.{key}"), v);
    }
    photocraft_engine::file_cmds::open_bytes_as(&mut s, "shot.dng", &dng(), None, None).unwrap();
    s
}

fn pixels(d: &Document) -> Vec<f32> {
    let px = d.layers[0].surface().unwrap();
    px.read_region(d.bounds())
}

#[test]
fn camera_raw_defaults_leave_a_raw_as_developed() {
    let s = open_raw_with("colorSpace", Value::Null);
    let d = doc(&s);
    let plain = photocraft_io::import("shot.dng", &dng()).unwrap().document;
    assert_eq!((d.depth, d.resolution_dpi), (plain.depth, plain.resolution_dpi));
    assert_eq!(d.depth, photocraft_color::SampleType::U16);
    assert_eq!(d.icc_profile, plain.icc_profile);
    assert_eq!(d.icc_profile, Some(photocraft_cms::Builtin::ProPhotoCompat.profile().to_bytes()));
    assert!(matches!(d.layers[0].content, LayerContent::Raster(_)));
    assert_eq!(pixels(d), pixels(&plain));
}

#[test]
fn camera_raw_defaults_change_how_a_raw_opens() {
    let plain_session = open_raw_with("colorSpace", Value::Null);
    let plain = doc(&plain_session);

    for (name, profile) in
        [("srgb", photocraft_cms::Builtin::Srgb), ("adobeRgb", photocraft_cms::Builtin::AdobeRgbCompat), ("displayP3", photocraft_cms::Builtin::DisplayP3)]
    {
        let s = open_raw_with("colorSpace", json!(name));
        assert_eq!(doc(&s).icc_profile, Some(profile.profile().to_bytes()), "{name}");
        assert_ne!(pixels(doc(&s)), pixels(plain), "{name}: converted, not just retagged");
    }

    let s = open_raw_with("bitDepth", json!("8"));
    assert_eq!(doc(&s).depth, photocraft_color::SampleType::U8);
    assert_eq!(doc(&s).layers[0].surface().unwrap().format().sample, photocraft_color::SampleType::U8);

    let s = open_raw_with("resolution", json!(300));
    assert_eq!(doc(&s).resolution_dpi, 300.0);

    for sharpen in ["screen", "glossy", "matte"] {
        let s = open_raw_with("sharpenFor", json!(sharpen));
        assert_ne!(pixels(doc(&s)), pixels(plain), "{sharpen}");
    }

    let s = open_raw_with("applyAutoTone", json!(true));
    assert_ne!(pixels(doc(&s)), pixels(plain));
    assert_eq!(doc(&s).layers.len(), 1);

    let s = open_raw_with("openAsSmartObject", json!(true));
    let LayerContent::Smart(so) = &doc(&s).layers[0].content else { panic!("not a smart object") };
    assert!(matches!(&so.source, photocraft_doc::SmartSource::Embedded { file_name, bytes } if file_name == "shot.dng" && **bytes == dng()));
}

#[test]
fn a_background_open_takes_the_same_camera_raw_defaults() {
    let mut s = Session::new();
    set(&mut s, "rawDefaults.bitDepth", json!("8"));
    set(&mut s, "rawDefaults.colorSpace", json!("srgb"));
    let source = photocraft_engine::jobs::OpenSource::Bytes(std::sync::Arc::new(dng()));
    if let photocraft_engine::jobs::Started::Job(id) = s.start_open("shot.dng", source).unwrap() {
        s.wait_job(id).unwrap();
    }
    assert_eq!(doc(&s).depth, photocraft_color::SampleType::U8);
    assert_eq!(doc(&s).icc_profile, Some(photocraft_cms::Builtin::Srgb.profile().to_bytes()));
}

#[test]
fn a_placed_raw_takes_the_camera_raw_colour() {
    let dir = tmp("placeraw");
    let file = dir.join("shot.dng");
    std::fs::write(&file, dng()).unwrap();
    for (space, suffix) in [("proPhoto", ".dng"), ("srgb", ".pcraft")] {
        let mut s = Session::new();
        set(&mut s, "rawDefaults.colorSpace", json!(space));
        s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        s.execute("file.placeEmbedded", json!({"path": file.to_string_lossy()})).unwrap();
        let LayerContent::Smart(so) = active_content(&s) else { panic!("not a smart object") };
        assert!(matches!(&so.source, photocraft_doc::SmartSource::Embedded { file_name, .. } if file_name.ends_with(suffix)), "{space}");
    }
}

// ---------- preferences saved by an older version ----------

#[test]
fn old_camera_raw_defaults_move_once_and_a_later_choice_stays() {
    use photocraft_engine::prefs::{RawColorSpace, RawDepth};
    let mut s = Session::new();
    s.load_prefs_json(r#"{"version": 1, "rawDefaults": {"colorSpace": "adobeRgb", "bitDepth": "16", "resolution": 300.0}}"#).unwrap();
    let d = &s.prefs().raw_defaults;
    assert_eq!((d.color_space, d.bit_depth, d.resolution), (RawColorSpace::ProPhoto, RawDepth::Sixteen, 72.0));

    set(&mut s, "rawDefaults.colorSpace", json!("adobeRgb"));
    set(&mut s, "rawDefaults.resolution", json!(300));
    let saved = s.prefs_value().to_string();
    let mut again = Session::new();
    again.load_prefs_json(&saved).unwrap();
    assert_eq!((again.prefs().raw_defaults.color_space, again.prefs().raw_defaults.resolution), (RawColorSpace::AdobeRgb, 300.0));

    // Values the old version never defaulted to were chosen, and stay.
    let mut other = Session::new();
    other.load_prefs_json(r#"{"version": 1, "rawDefaults": {"colorSpace": "srgb", "resolution": 240.0}}"#).unwrap();
    assert_eq!((other.prefs().raw_defaults.color_space, other.prefs().raw_defaults.resolution), (RawColorSpace::Srgb, 240.0));
}
