use super::*;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s
}

fn red_png() -> Vec<u8> {
    let img = photocraft_codecs::Image::from_u8(20, 10, photocraft_codecs::ChannelLayout::Rgb, [220, 10, 10].repeat(200)).unwrap();
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

/// How many pixels of the document look red.
fn reds(s: &Session) -> usize {
    let b = photocraft_compose::flatten(&s.active().unwrap().doc);
    b.px.iter().filter(|p| p[0] > 0.45 && p[1] < 0.25 && p[2] < 0.25).count()
}

#[test]
fn a_mockup_takes_a_layer_changes_and_undoes() {
    let mut s = session();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#dd1010"})).unwrap();
    let art = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": art.0, "visible": false})).unwrap();
    s.execute(NEW, json!({"garment": {"from": "cut", "kind": "tee"}})).unwrap();
    let (id, m) = active(&s).unwrap();
    // Sharper than the canvas, but placed to fit it.
    assert_eq!(m.size, [1200, 900]);
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!() };
    let b = sm.cache.as_ref().unwrap().content_bounds();
    assert!(b.x0 > 0 && b.y0 >= 0 && b.x1 < 400 && b.y1 <= 300, "{b:?}");
    let plain = reds(&s);
    s.execute("layer.setProps", json!({"layer": art.0, "visible": true})).unwrap();
    s.execute("clothing.addArt", json!({"to": id.0, "layer": art.0, "art": {"print": "puff", "width": 20.0}})).unwrap();
    s.execute("layer.setProps", json!({"layer": art.0, "visible": false})).unwrap();
    assert!(reds(&s) > plain + 300, "{} {plain}", reds(&s));
    let a = &active(&s).unwrap().1.look.art[0];
    assert!(a.print == photocraft_mockup::Print::Puff && a.width == 20.0 && a.panel == "Front");
    // Seen from behind it is gone.
    s.execute(SET, json!({"camera": {"yaw": 180.0}})).unwrap();
    assert!(reds(&s) < 50);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(reds(&s) > plain + 300);
    // More pixels, the same place.
    s.execute(SET, json!({"size": [600, 450]})).unwrap();
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!() };
    let c = sm.cache.as_ref().unwrap().content_bounds();
    assert!((c.x0 - b.x0).abs() <= 2 && (c.y1 - b.y1).abs() <= 2, "{b:?} {c:?}");
}

#[test]
fn the_file_is_a_picture_that_carries_its_settings() {
    let mut m = Mockup { size: [200, 100], ..Default::default() };
    m.add("Red", red_png(), Some("Back"), Some([1.0, -30.0])).unwrap();
    m.pictures.push(Arc::new(vec![1, 2, 3]));
    let png = m.write().unwrap();
    // The unused picture is left out.
    assert_eq!(m.pictures.len(), 1);
    assert_eq!(Mockup::read(&png).unwrap(), m);
    let img = photocraft_codecs::decode(&png).unwrap();
    assert_eq!((img.width(), img.height()), (200, 100));
    assert!(Mockup::read(&red_png()).is_none());
    for cut in [10, png.len() / 2, png.len() - 20] {
        let _ = Mockup::read(&png[..cut]);
    }
}

#[test]
fn it_survives_saving_and_photoshop_files() {
    let mut s = session();
    s.execute(NEW, json!({})).unwrap();
    let (id, m) = active(&s).unwrap();
    let doc = &s.active().unwrap().doc;
    let back = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(doc, &Default::default()).unwrap()).unwrap();
    assert_eq!(of(&back, back.layer(id).unwrap()).unwrap(), m);
    let psd = photocraft_io::document_to_psd(doc);
    let back = photocraft_io::import("a.psd", &psd.to_bytes().unwrap()).unwrap().document;
    // The settings travel inside the picture, so a PSD keeps them too.
    let (l, found) = back.walk().iter().find_map(|w| Some((w.2.id, of(&back, w.2)?))).unwrap();
    assert_eq!(found, m);
    let mut s = Session::new();
    s.add_document(back, None);
    s.execute(SET, json!({"layer": l.0, "camera": {"yaw": 90.0}})).unwrap();
}

#[test]
fn wrong_input_is_refused() {
    let mut s = session();
    assert!(s.execute(SET, json!({})).is_err());
    s.execute(NEW, json!({})).unwrap();
    assert!(s.execute(SET, json!({"garment": {"from": "file", "path": "/nowhere.sgar"}})).is_err());
    assert!(s.execute(SET, json!({"garment": {"from": "model", "name": "x"}})).is_err());
    assert!(s.execute(SET, json!({"camera": 3})).is_err());
    assert!(s.execute("clothing.addArt", json!({})).is_err());
    let art = |v: Value| json!({"look": {"art": [v]}});
    s.execute(SET, art(json!({"picture": 9, "width": -5}))).unwrap();
    assert!(active(&s).unwrap().1.look.art.is_empty());
    s.execute(SET, json!({"camera": {"zoom": -3, "pan": [1e30, 0]}, "size": [0, 99999999]})).unwrap();
}
