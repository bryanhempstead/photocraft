//! Preferences › Type settings the engine honours. Its own test binary: the type engine is
//! process-wide, so switching a setting off here can't disturb other tests.

use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::Session;
use serde_json::json;

fn pixels(s: &Session, id: u64) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    let LayerContent::Text(t) = &doc.layer(LayerId(id)).unwrap().content else { panic!("type layer") };
    t.cache.as_ref().unwrap().read_region(doc.bounds())
}

#[test]
fn missing_glyph_protection_follows_the_preference() {
    // A character the monospace face lacks and the default face has.
    let missing = {
        let mut e = photocraft_text::TextEngine::new();
        let mono = e.fonts.charmap(photocraft_text::fonts::MONO_FAMILY, 400, false);
        let inter = e.fonts.charmap(photocraft_text::fonts::DEFAULT_FAMILY, 400, false);
        inter.into_iter().find(|c| *c > '\u{a0}' && c.is_alphabetic() && !mono.contains(c)).unwrap()
    };
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    let create = |s: &mut Session| {
        let p = json!({"text": missing.to_string(), "font": photocraft_text::fonts::MONO_FAMILY, "size": 60, "x": 40, "y": 80});
        s.execute("type.create", p).unwrap()["layer"].as_u64().unwrap()
    };
    let protected = create(&mut s);
    s.execute("prefs.set", json!({"path": "type.missingGlyphProtection", "value": false})).unwrap();
    let boxed = create(&mut s);
    assert_ne!(pixels(&s, protected), pixels(&s, boxed), "off draws the font's missing-glyph box");
    // The setting is saved, and restoring it applies it.
    let saved = s.prefs_to_json();
    s.execute("prefs.set", json!({"path": "type.missingGlyphProtection", "value": true})).unwrap();
    let again = create(&mut s);
    assert_eq!(pixels(&s, protected), pixels(&s, again));
    s.load_prefs_json(&saved).unwrap();
    let loaded = create(&mut s);
    assert_eq!(pixels(&s, boxed), pixels(&s, loaded));
}
