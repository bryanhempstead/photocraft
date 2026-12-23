//! The second batch of `filter.*` commands: Pixelate, Stylize, Distort (Displace, Shear,
//! ZigZag), Render (Fibers, Lens Flare, Lighting Effects, Relight), Reduce Noise, Smart/Lens/Shape Blur,
//! Blur Gallery, Other (Custom, HSB/HSL) and Video.
//!
//! They run through [`crate::filters::run_filter`] (selection, smart objects, history and
//! `filter.lastFilter` work the same as for every other filter). This module adds what some of
//! them need from the session: the foreground/background colours, a displacement map from
//! another document or a file, and a layer mask as Lens Blur depth.

use std::sync::Arc;

use photocraft_algo::{
    self as algo, BlurPath, BlurQuality, BlurShape, DepthSource, DiffuseMode, Distribution, ExtrudeType, FieldPin, FilterParams, HsbModel, IrisPin, LensType,
    Light, LightKind, MezzotintType, SmartBlurMode, SpinPin, TextureChannel, TileFill, UndefinedAreas, WindMethod, ZigZagStyle,
};
use photocraft_doc::{Document, Layer};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

fn f(p: &Value, k: &str, d: f32) -> f32 {
    p.get(k).and_then(Value::as_f64).map_or(d, |v| v as f32)
}
fn i(p: &Value, k: &str, d: i64) -> i64 {
    p.get(k).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))).unwrap_or(d)
}
fn b(p: &Value, k: &str, d: bool) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(d)
}
fn s<'a>(p: &'a Value, k: &str, d: &'a str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or(d)
}
fn seed(p: &Value) -> u32 {
    i(p, "seed", 0) as u32
}
/// Straight RGBA colour from `[r, g, b(, a)]` (0–1) or `#rrggbb`.
fn colour(p: &Value, k: &str, d: [f32; 4]) -> [f32; 4] {
    match p.get(k) {
        Some(Value::Array(a)) if a.len() >= 3 => {
            let c = |j: usize, dv: f32| a.get(j).and_then(Value::as_f64).map_or(dv, |v| v as f32);
            [c(0, 0.0), c(1, 0.0), c(2, 0.0), c(3, 1.0)]
        }
        Some(Value::String(h)) if h.len() == 7 && h.starts_with('#') => {
            let ch = |j: usize| h.get(j..j + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).map_or(0.0, |v| v as f32 / 255.0);
            [ch(1), ch(3), ch(5), 1.0]
        }
        _ => d,
    }
}
/// A colour (`[r, g, b]` 0-1 or `#rrggbb`) from a JSON value.
fn colour_value(v: &Value) -> Option<[f32; 3]> {
    let c = colour(&json!({"c": v}), "c", [-1.0; 4]);
    (c[0] >= 0.0).then_some([c[0], c[1], c[2]])
}

fn colour3(p: &Value, k: &str, d: [f32; 3]) -> [f32; 3] {
    p.get(k).and_then(colour_value).unwrap_or(d)
}

/// The Dither command's parameters (DitherTone's panel, plus the names older PhotoCraft versions used:
/// `dark` / `light`, `black` / `white`, a boolean `invert`, `levels`; the old `midtones` gamma is now `gamma`).
fn dither_spec(p: &Value) -> algo::DitherSpec {
    let mut sp = algo::DitherSpec::default();
    sp.algo = algo::DitherAlgo::from_id(s(p, "algorithm", "floydSteinberg"));
    sp.scale = i(p, "scale", 4).clamp(1, 64) as u32;
    sp.input_dpi = i(p, "inputDpi", 300).clamp(25, 1200) as u32;
    sp.tonal = s(p, "mode", "tonal") != "grade";
    // A grade render that names its output levels is the older per-channel dither.
    sp.colorspace = match s(p, "colorspace", if p.get("levels").is_some() { "rgb" } else { "indexed" }) {
        "gray" | "grey" => algo::Colorspace::Gray,
        "rgb" => algo::Colorspace::Rgb,
        _ => algo::Colorspace::Indexed,
    };
    sp.tonal_colors = i(p, "tonalMapping", 1).clamp(1, 3) as u8;
    sp.highlights = f(p, "highlights", sp.highlights).clamp(0.0, 170.0);
    sp.midtones = f(p, "midtones", sp.midtones).clamp(0.0, 128.0);
    sp.shadows = f(p, "shadows", sp.shadows).clamp(0.0, 78.0);
    sp.highlight_color = colour3(p, "highlightColor", sp.highlight_color);
    sp.midtone_color = colour3(p, "midtoneColor", sp.midtone_color);
    sp.shadow_color = colour3(p, "shadowColor", sp.shadow_color);
    if p.get("dark").is_some() || p.get("light").is_some() {
        let (dark, light) = (colour3(p, "dark", [0.0; 3]), colour3(p, "light", [1.0; 3]));
        let lum = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        sp.bg_black = lum(dark) <= lum(light);
        sp.highlight_color = if sp.bg_black { light } else { dark };
    }
    match s(p, "background", "") {
        "black" => sp.bg_black = true,
        "white" => sp.bg_black = false,
        _ => {}
    }
    sp.knockout = b(p, "knockout", false);
    if let Some(v) = p.get("black").and_then(Value::as_f64) {
        sp.levels_low = (v as f32 * 255.0).clamp(0.0, 254.0);
    }
    if let Some(v) = p.get("white").and_then(Value::as_f64) {
        sp.levels_high = (v as f32 * 255.0).clamp(1.0, 255.0);
    }
    sp.gamma = f(p, "gamma", 1.0).clamp(0.1, 9.99);
    sp.levels_low = f(p, "levelsLow", sp.levels_low).clamp(0.0, 254.0);
    sp.levels_mid = f(p, "levelsMid", sp.levels_mid).clamp(0.0, 255.0);
    sp.levels_high = f(p, "levelsHigh", sp.levels_high).clamp(1.0, 255.0);
    sp.luma_black = f(p, "lumaBlack", 0.0).clamp(0.0, 255.0);
    sp.luma_white = f(p, "lumaWhite", 255.0).clamp(0.0, 255.0);
    sp.sharpen_strength = f(p, "sharpenStrength", sp.sharpen_strength).clamp(0.0, 200.0);
    sp.sharpen_radius = f(p, "sharpenRadius", sp.sharpen_radius).clamp(0.0, 100.0);
    sp.noise = f(p, "noise", 0.0).clamp(-25.0, 50.0);
    sp.blur = f(p, "blur", 0.0).clamp(0.0, 50.0);
    sp.indexed_colors = i(p, "indexedColors", 8).clamp(2, 64) as u32;
    if let Some(a) = p.get("palette").and_then(Value::as_array) {
        sp.palette = a.iter().filter_map(colour_value).take(256).collect();
    }
    sp.spread = f(p, "spread", 100.0).clamp(0.0, 100.0);
    sp.hue = f(p, "hue", 0.0).clamp(-180.0, 180.0);
    sp.saturation = f(p, "saturation", 0.0).clamp(-100.0, 100.0);
    match p.get("invert") {
        Some(Value::Bool(v)) => sp.tone_invert = *v,
        Some(v) => sp.invert = v.as_f64().unwrap_or(0.0).clamp(0.0, 100.0) as f32,
        None => {}
    }
    sp.out_levels = i(p, "levels", 2).clamp(2, 256) as u32;
    sp.amount = f(p, "amount", 100.0).clamp(0.0, 100.0);
    // "none" is the dialog's word for no preset / no bias palette.
    let named = |k: &str| match s(p, k, "") {
        "none" => String::new(),
        v => v.to_string(),
    };
    sp.palette_preset = named("palettePreset");
    sp.bias_palette = named("biasPalette");
    sp.bias_strength = f(p, "biasStrength", 0.0).clamp(0.0, 100.0);
    sp.bias_screen = s(p, "biasStyle", "screen") != "plain";
    sp.fade = b(p, "fade", true);
    sp.index_dither = match s(p, "indexDither", "none") {
        "diffusion" => algo::IndexDither::Diffusion,
        "pattern" => algo::IndexDither::Pattern,
        "noise" => algo::IndexDither::Noise,
        _ => algo::IndexDither::None,
    };
    sp.bleed = f(p, "bleed", 0.0).clamp(0.0, 32.0);
    sp.offset = f(p, "offset", 0.0).clamp(-20.0, 20.0);
    sp.rounding = b(p, "rounding", false);
    sp.doc_dpi = f(p, "docDpi", sp.doc_dpi).clamp(1.0, 2400.0);
    sp.smooth_resample = s(p, "resample", "nearest") != "nearest";
    sp
}

/// The Skin Smoothing command's parameters (Portraiture 4's panel; `amount`, `tolerance`, `skinOnly`,
/// `radius` and a 1-255 `threshold` are the names older PhotoCraft versions used).
fn skin_spec(p: &Value) -> algo::SkinSpec {
    let mut sp = algo::SkinSpec::default();
    sp.fine = f(p, "fine", sp.fine).clamp(-20.0, 20.0);
    sp.medium = f(p, "medium", sp.medium).clamp(-20.0, 20.0);
    sp.large = f(p, "large", sp.large).clamp(-20.0, 20.0);
    let t = f(p, "threshold", sp.threshold);
    // Older callers sent 1-255 (or 0-100); the panel's range is 0-40.
    sp.threshold = if t > 100.0 { t / 255.0 * 40.0 } else { t }.clamp(0.0, 40.0);
    sp.smoothing = f(p, "smoothing", f(p, "amount", sp.smoothing)).clamp(0.0, 100.0);
    sp.portrait_size = algo::PortraitSize::from_id(s(p, "portraitSize", "auto"));
    sp.mask = b(p, "mask", b(p, "skinOnly", sp.mask));
    sp.mask_hue = f(p, "maskHue", sp.mask_hue).clamp(0.0, 200.0);
    sp.mask_sat = f(p, "maskSat", sp.mask_sat).clamp(0.0, 100.0);
    sp.mask_lum = f(p, "maskLum", sp.mask_lum).clamp(0.0, 100.0);
    sp.mask_latitude = f(p, "maskLatitude", f(p, "tolerance", sp.mask_latitude)).clamp(0.0, 100.0);
    sp.mask_fuzz = f(p, "maskFuzz", sp.mask_fuzz).clamp(0.0, 100.0);
    sp.mask_tone = f(p, "maskTone", sp.mask_tone).clamp(0.0, 100.0);
    sp.enhance = b(p, "enhance", sp.enhance);
    sp.use_mask = b(p, "useMask", sp.use_mask);
    sp.sharpness = f(p, "sharpness", 0.0).clamp(0.0, 40.0);
    sp.softness = f(p, "softness", 0.0).clamp(0.0, 40.0);
    sp.warmth = f(p, "warmth", 0.0).clamp(-20.0, 20.0);
    sp.tint = f(p, "tint", 0.0).clamp(-20.0, 20.0);
    sp.brightness = f(p, "brightness", 0.0).clamp(-20.0, 20.0);
    sp.contrast = f(p, "contrast", 0.0).clamp(-20.0, 20.0);
    sp.texture = f(p, "texture", 0.0).clamp(0.0, 100.0);
    sp.radius = p.get("radius").and_then(Value::as_f64).map(|v| (v as f32).clamp(1.0, 40.0));
    sp
}
fn undefined(p: &Value, d: &str) -> UndefinedAreas {
    match s(p, "undefinedAreas", d) {
        "repeat" => UndefinedAreas::Repeat,
        "transparent" => UndefinedAreas::Transparent,
        _ => UndefinedAreas::Wrap,
    }
}
/// A JSON array param deserialized into `T`s (invalid entries are skipped).
fn list<T: serde::de::DeserializeOwned>(p: &Value, k: &str) -> Option<Vec<T>> {
    let a = p.get(k)?.as_array()?;
    let v: Vec<T> = a.iter().filter_map(|e| serde_json::from_value(e.clone()).ok()).collect();
    (!v.is_empty()).then_some(v)
}

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// Algorithm parameters for the ids this module owns (Photoshop dialog units).
pub fn params_for(id: &str, p: &Value) -> Option<FilterParams> {
    let blur = |d: f32| f(p, "blur", d).clamp(0.0, 500.0);
    Some(match id {
        // ---- Pixelate ----
        "filter.pixelate.colorHalftone" => FilterParams::ColorHalftone {
            max_radius: f(p, "maxRadius", 8.0).clamp(4.0, 127.0),
            angles: [f(p, "channel1", 108.0), f(p, "channel2", 162.0), f(p, "channel3", 90.0), f(p, "channel4", 45.0)],
        },
        "filter.pixelate.crystallize" => FilterParams::Crystallize { cell_size: f(p, "cellSize", 10.0).clamp(3.0, 300.0), seed: seed(p) },
        "filter.pixelate.facet" => FilterParams::Facet,
        "filter.pixelate.fragment" => FilterParams::Fragment,
        "filter.pixelate.mezzotint" => FilterParams::Mezzotint {
            kind: match s(p, "type", "fineDots") {
                "mediumDots" => MezzotintType::MediumDots,
                "grainyDots" => MezzotintType::GrainyDots,
                "coarseDots" => MezzotintType::CoarseDots,
                "shortLines" => MezzotintType::ShortLines,
                "mediumLines" => MezzotintType::MediumLines,
                "longLines" => MezzotintType::LongLines,
                "shortStrokes" => MezzotintType::ShortStrokes,
                "mediumStrokes" => MezzotintType::MediumStrokes,
                "longStrokes" => MezzotintType::LongStrokes,
                _ => MezzotintType::FineDots,
            },
            seed: seed(p),
        },
        "filter.pixelate.dither" => FilterParams::Dither(Box::new(dither_spec(p))),
        "filter.noise.skinSmoothing" => FilterParams::SkinSmooth(Box::new(skin_spec(p))),
        "filter.pixelate.pointillize" => {
            FilterParams::Pointillize { cell_size: f(p, "cellSize", 5.0).clamp(3.0, 300.0), seed: seed(p), background: colour(p, "background", WHITE) }
        }
        // ---- Stylize ----
        "filter.stylize.diffuse" => FilterParams::Diffuse {
            mode: match s(p, "mode", "normal") {
                "darkenOnly" => DiffuseMode::DarkenOnly,
                "lightenOnly" => DiffuseMode::LightenOnly,
                "anisotropic" => DiffuseMode::Anisotropic,
                _ => DiffuseMode::Normal,
            },
            seed: seed(p),
        },
        "filter.stylize.extrude" => FilterParams::Extrude {
            kind: if s(p, "type", "blocks") == "pyramids" { ExtrudeType::Pyramids } else { ExtrudeType::Blocks },
            size: f(p, "size", 30.0).clamp(2.0, 255.0),
            depth: f(p, "depth", 30.0).clamp(1.0, 255.0),
            level_based: s(p, "depthMode", "random") == "levelBased",
            solid_front: b(p, "solidFrontFaces", false),
            mask_incomplete: b(p, "maskIncompleteBlocks", false),
            seed: seed(p),
        },
        "filter.stylize.oilPaint" => FilterParams::OilPaint {
            stylization: f(p, "stylization", 4.0).clamp(0.1, 10.0),
            cleanliness: f(p, "cleanliness", 5.0).clamp(0.0, 10.0),
            scale: f(p, "scale", 1.0).clamp(0.1, 10.0),
            bristle_detail: f(p, "bristleDetail", 5.0).clamp(0.0, 10.0),
            lighting: b(p, "lighting", true),
            angle: f(p, "angle", -60.0),
            shine: f(p, "shine", 1.0).clamp(0.0, 10.0),
        },
        "filter.stylize.tiles" => FilterParams::Tiles {
            count: i(p, "count", 10).clamp(1, 99) as u32,
            max_offset: f(p, "maxOffset", 10.0).clamp(1.0, 99.0),
            fill: match s(p, "fill", "background") {
                "foreground" => TileFill::Foreground,
                "inverse" => TileFill::Inverse,
                "unaltered" => TileFill::Unaltered,
                _ => TileFill::Background,
            },
            foreground: colour(p, "foreground", BLACK),
            background: colour(p, "background", WHITE),
            seed: seed(p),
        },
        "filter.stylize.traceContour" => FilterParams::TraceContour { level: f(p, "level", 128.0).clamp(0.0, 255.0), upper: s(p, "edge", "lower") == "upper" },
        "filter.stylize.wind" => FilterParams::Wind {
            method: match s(p, "method", "wind") {
                "blast" => WindMethod::Blast,
                "stagger" => WindMethod::Stagger,
                _ => WindMethod::Wind,
            },
            from_right: s(p, "direction", "fromRight") != "fromLeft",
            seed: seed(p),
        },
        // ---- Distort ----
        "filter.distort.displace" => FilterParams::Displace {
            horizontal: f(p, "horizontal", 10.0).clamp(-999.0, 999.0),
            vertical: f(p, "vertical", 10.0).clamp(-999.0, 999.0),
            stretch: s(p, "fit", "stretch") != "tile",
            undefined: undefined(p, "repeat"),
            map: None,
        },
        "filter.distort.shear" => FilterParams::Shear {
            points: list::<[f32; 2]>(p, "points").unwrap_or_else(|| {
                let a = f(p, "amount", 0.0).clamp(-100.0, 100.0) / 100.0;
                vec![[0.0, 0.0], [0.5, a], [1.0, 0.0]]
            }),
            undefined: undefined(p, "wrap"),
        },
        "filter.distort.zigZag" => FilterParams::ZigZag {
            amount: f(p, "amount", 10.0).clamp(-100.0, 100.0),
            ridges: f(p, "ridges", 5.0).clamp(0.0, 20.0),
            style: match s(p, "style", "pondRipples") {
                "outFromCenter" => ZigZagStyle::OutFromCenter,
                "aroundCenter" => ZigZagStyle::AroundCenter,
                _ => ZigZagStyle::PondRipples,
            },
        },
        // ---- Render ----
        "filter.render.fibers" => FilterParams::Fibers {
            variance: f(p, "variance", 16.0).clamp(1.0, 64.0),
            strength: f(p, "strength", 4.0).clamp(1.0, 64.0),
            seed: seed(p),
            foreground: colour(p, "foreground", BLACK),
            background: colour(p, "background", WHITE),
        },
        "filter.render.lensFlare" => FilterParams::LensFlare {
            brightness: f(p, "brightness", 100.0).clamp(10.0, 300.0),
            center_x: f(p, "centerX", 0.5).clamp(-0.5, 1.5),
            center_y: f(p, "centerY", 0.5).clamp(-0.5, 1.5),
            lens: match s(p, "lens", "zoom") {
                "prime35" => LensType::Prime35,
                "prime105" => LensType::Prime105,
                "moviePrime" => LensType::MoviePrime,
                _ => LensType::Zoom,
            },
        },
        "filter.render.relight" => FilterParams::Relight {
            angle: f(p, "angle", 45.0).clamp(-180.0, 180.0),
            elevation: f(p, "elevation", 40.0).clamp(0.0, 90.0),
            intensity: f(p, "intensity", 40.0).clamp(0.0, 100.0),
            ambient: f(p, "ambient", 55.0).clamp(0.0, 100.0),
            warmth: f(p, "warmth", 0.0).clamp(-100.0, 100.0),
            softness: f(p, "softness", 25.0).clamp(1.0, 100.0),
        },
        "filter.render.lightingEffects" => FilterParams::LightingEffects {
            lights: list::<Light>(p, "lights").unwrap_or_else(|| {
                vec![Light {
                    kind: match s(p, "lightType", "spot") {
                        "point" => LightKind::Point,
                        "infinite" => LightKind::Infinite,
                        _ => LightKind::Spot,
                    },
                    x: f(p, "lightX", 0.25),
                    y: f(p, "lightY", 0.2),
                    z: f(p, "lightZ", 0.6).clamp(0.0, 10.0),
                    target_x: f(p, "targetX", 0.5),
                    target_y: f(p, "targetY", 0.55),
                    angle: f(p, "angle", 135.0),
                    elevation: f(p, "elevation", 45.0).clamp(0.0, 90.0),
                    color: {
                        let c = colour(p, "color", WHITE);
                        [c[0], c[1], c[2]]
                    },
                    intensity: f(p, "intensity", 75.0).clamp(-100.0, 100.0),
                    cone: f(p, "cone", 45.0).clamp(1.0, 89.0),
                    hotspot: f(p, "hotspot", 50.0).clamp(0.0, 100.0),
                    radius: f(p, "radius", 0.8).clamp(0.01, 10.0),
                }]
            }),
            gloss: f(p, "gloss", 0.0).clamp(-100.0, 100.0),
            metallic: f(p, "metallic", 0.0).clamp(-100.0, 100.0),
            exposure: f(p, "exposure", 0.0).clamp(-100.0, 100.0),
            ambience: f(p, "ambience", 8.0).clamp(-100.0, 100.0),
            texture: match s(p, "texture", "none") {
                "red" => TextureChannel::Red,
                "green" => TextureChannel::Green,
                "blue" => TextureChannel::Blue,
                "alpha" => TextureChannel::Alpha,
                "luminance" => TextureChannel::Luminance,
                _ => TextureChannel::None,
            },
            height: f(p, "height", 50.0).clamp(0.0, 100.0),
            white_is_high: b(p, "whiteIsHigh", true),
        },
        // ---- Noise ----
        "filter.noise.reduceNoise" => FilterParams::ReduceNoise {
            strength: f(p, "strength", 6.0).clamp(0.0, 10.0),
            preserve_details: f(p, "preserveDetails", 60.0).clamp(0.0, 100.0),
            reduce_color_noise: f(p, "reduceColorNoise", 45.0).clamp(0.0, 100.0),
            sharpen_details: f(p, "sharpenDetails", 25.0).clamp(0.0, 100.0),
            remove_jpeg_artifact: b(p, "removeJpegArtifact", false),
        },
        // ---- Blur ----
        "filter.blur.smartBlur" => FilterParams::SmartBlur {
            radius: f(p, "radius", 3.0).clamp(0.1, 100.0),
            threshold: f(p, "threshold", 25.0).clamp(0.1, 100.0),
            quality: match s(p, "quality", "high") {
                "low" => BlurQuality::Low,
                "medium" => BlurQuality::Medium,
                _ => BlurQuality::High,
            },
            mode: match s(p, "mode", "normal") {
                "edgeOnly" => SmartBlurMode::EdgeOnly,
                "overlayEdge" => SmartBlurMode::OverlayEdge,
                _ => SmartBlurMode::Normal,
            },
        },
        "filter.blur.lensBlur" => FilterParams::LensBlur {
            radius: f(p, "radius", 15.0).clamp(0.0, 100.0),
            blades: match s(p, "shape", "hexagon") {
                "triangle" => 3,
                "square" => 4,
                "pentagon" => 5,
                "heptagon" => 7,
                "octagon" => 8,
                _ => 6,
            },
            curvature: f(p, "bladeCurvature", 0.0).clamp(0.0, 100.0),
            rotation: f(p, "rotation", 0.0),
            depth: match s(p, "depthMap", "none") {
                "transparency" => DepthSource::Transparency,
                "layerMask" => DepthSource::LayerMask,
                _ => DepthSource::None,
            },
            focal_distance: f(p, "focalDistance", 0.0).clamp(0.0, 255.0),
            invert_depth: b(p, "invert", false),
            brightness: f(p, "brightness", 0.0).clamp(0.0, 100.0),
            threshold: f(p, "threshold", 255.0).clamp(0.0, 255.0),
            noise: f(p, "noise", 0.0).clamp(0.0, 100.0),
            distribution: if s(p, "distribution", "uniform") == "gaussian" { Distribution::Gaussian } else { Distribution::Uniform },
            monochromatic: b(p, "monochromatic", false),
            seed: seed(p),
            depth_map: None,
        },
        "filter.blur.shapeBlur" => FilterParams::ShapeBlur {
            radius: f(p, "radius", 10.0).clamp(5.0, 1000.0),
            shape: match s(p, "shape", "circle") {
                "ring" => BlurShape::Ring,
                "square" => BlurShape::Square,
                "diamond" => BlurShape::Diamond,
                "triangle" => BlurShape::Triangle,
                "hexagon" => BlurShape::Hexagon,
                "star" => BlurShape::Star,
                "heart" => BlurShape::Heart,
                "cross" => BlurShape::Cross,
                _ => BlurShape::Circle,
            },
        },
        // ---- Blur Gallery ----
        "filter.blurGallery.tiltShift" => FilterParams::TiltShift {
            blur: blur(15.0),
            center_x: f(p, "centerX", 0.5),
            center_y: f(p, "centerY", 0.5),
            angle: f(p, "angle", 0.0),
            focus: f(p, "focus", 0.1).clamp(0.0, 2.0),
            transition: f(p, "transition", 0.15).clamp(0.001, 2.0),
        },
        "filter.blurGallery.irisBlur" => FilterParams::IrisBlur {
            pins: list::<IrisPin>(p, "pins").unwrap_or_else(|| {
                vec![IrisPin {
                    x: f(p, "centerX", 0.5),
                    y: f(p, "centerY", 0.5),
                    radius_x: f(p, "radiusX", 0.35).max(0.001),
                    radius_y: f(p, "radiusY", 0.25).max(0.001),
                    angle: f(p, "angle", 0.0),
                    roundness: f(p, "roundness", 0.0).clamp(0.0, 100.0),
                    feather: f(p, "feather", 0.5).clamp(0.0, 0.99),
                    blur: blur(15.0),
                }]
            }),
        },
        "filter.blurGallery.fieldBlur" => FilterParams::FieldBlur {
            pins: list::<FieldPin>(p, "pins").unwrap_or_else(|| vec![FieldPin { x: f(p, "centerX", 0.5), y: f(p, "centerY", 0.5), blur: blur(15.0) }]),
        },
        "filter.blurGallery.spinBlur" => FilterParams::SpinBlur {
            pins: list::<SpinPin>(p, "pins").unwrap_or_else(|| {
                vec![SpinPin {
                    x: f(p, "centerX", 0.5),
                    y: f(p, "centerY", 0.5),
                    radius_x: f(p, "radiusX", 0.3).max(0.001),
                    radius_y: f(p, "radiusY", 0.3).max(0.001),
                    angle: f(p, "angle", 0.0),
                    blur_angle: f(p, "blurAngle", 15.0).clamp(0.0, 360.0),
                }]
            }),
        },
        "filter.blurGallery.pathBlur" => FilterParams::PathBlur {
            paths: list::<BlurPath>(p, "paths")
                .map(|mut v| {
                    // Entry speeds bypass the scalar clamp above; the halo
                    // casts one to i32 and adds, so an unclamped value
                    // overflows (#708).
                    for b in &mut v {
                        b.speed = b.speed.clamp(0.0, 500.0);
                    }
                    v
                })
                .unwrap_or_else(|| {
                    vec![BlurPath {
                        points: vec![[f(p, "startX", 0.2), f(p, "startY", 0.5)], [f(p, "endX", 0.8), f(p, "endY", 0.5)]],
                        speed: f(p, "speed", 50.0).clamp(0.0, 500.0),
                        taper: f(p, "taper", 0.0).clamp(0.0, 100.0),
                    }]
                }),
        },
        // ---- Other ----
        "filter.other.custom" => FilterParams::Custom {
            kernel: p
                .get("kernel")
                .and_then(Value::as_array)
                .map(|a| a.iter().take(25).map(|v| v.as_f64().unwrap_or(0.0).clamp(-999.0, 999.0) as f32).collect())
                .unwrap_or_else(|| (0..25).map(|k| if k == 12 { 1.0 } else { 0.0 }).collect()),
            scale: f(p, "scale", 1.0).clamp(1.0, 9999.0),
            offset: f(p, "offset", 0.0).clamp(-9999.0, 9999.0),
        },
        "filter.other.hsbHsl" => {
            let m = |k: &str, d: &str| match s(p, k, d) {
                "hsb" => HsbModel::Hsb,
                "hsl" => HsbModel::Hsl,
                _ => HsbModel::Rgb,
            };
            FilterParams::HsbHsl { input: m("inputMode", "rgb"), output: m("rowOrder", "hsb") }
        }
        // ---- Video ----
        "filter.video.deInterlace" => FilterParams::DeInterlace {
            eliminate_even: s(p, "eliminate", "oddFields") == "evenFields",
            interpolate: s(p, "createBy", "interpolation") != "duplication",
        },
        "filter.video.ntscColors" => FilterParams::NtscColors,
        _ => return crate::gallery_cmds::params_for(id, p),
    })
}

/// Ids whose rendering uses the foreground/background colours.
fn uses_colours(id: &str) -> bool {
    matches!(id, "filter.render.fibers" | "filter.stylize.tiles" | "filter.pixelate.pointillize") || crate::gallery_cmds::uses_colours(id)
}

/// Fills in session state a filter reads (the current colours) as explicit params, so the
/// recorded params (journal, smart filters) reproduce the result.
pub(crate) fn prepare(s: &Session, id: &str, p: &Value) -> Value {
    let mut out = if p.is_object() { p.clone() } else { json!({}) };
    if uses_colours(id)
        && let Value::Object(m) = &mut out
    {
        m.entry("foreground").or_insert_with(|| json!(s.tools.foreground));
        m.entry("background").or_insert_with(|| json!(s.tools.background));
    }
    out
}

/// A flattened document (or one of its layers) as an RGBA map image.
fn map_from_document(doc: &Document, layer: Option<u64>) -> Option<algo::Image> {
    let buf = match layer.and_then(|l| doc.layer(photocraft_doc::LayerId(l))) {
        Some(l) => photocraft_compose::render_layer(l, l.surface().map(|s| s.content_bounds()).filter(|r| !r.is_empty()).unwrap_or_else(|| doc.bounds())),
        None => photocraft_compose::flatten(doc),
    };
    if buf.rect.is_empty() {
        return None;
    }
    Some(algo::Image { rect: buf.rect, ch: 4, data: buf.px.iter().flatten().copied().collect() })
}

/// Resolves inputs that live outside the target layer: Displace's map (`mapPath`, or
/// `mapDocument` index with optional `mapLayer` id).
pub(crate) fn resolve(s: &Session, fp: &mut FilterParams, p: &Value) -> Result<()> {
    // The dither's beam smoothing follows the document's own resolution unless the command names one.
    if let FilterParams::Dither(spec) = fp {
        if p.get("docDpi").is_none()
            && let Some(d) = s.active()
        {
            spec.doc_dpi = d.doc.resolution_dpi.clamp(1.0, 2400.0);
        }
        return Ok(());
    }
    let FilterParams::Displace { map, .. } = fp else { return Ok(()) };
    if map.is_some() {
        return Ok(());
    }
    let layer = p.get("mapLayer").and_then(Value::as_u64);
    let img = if let Some(path) = p.get("mapPath").and_then(Value::as_str).filter(|p| !p.is_empty()) {
        let bytes = std::fs::read(path).map_err(|e| EngineError::Other(format!("cannot read displacement map `{path}`: {e}")))?;
        let imported = photocraft_io::import(path, &bytes).map_err(|e| EngineError::Other(format!("cannot open displacement map `{path}`: {e}")))?;
        map_from_document(&imported.document, layer)
    } else if let Some(d) = p.get("mapDocument") {
        let docs = s.documents();
        let found = match d {
            Value::String(name) => docs.iter().find(|ds| ds.doc.name == *name || ds.path.as_deref() == Some(name.as_str())),
            other => other.as_u64().and_then(|k| docs.get(k as usize)),
        };
        let ds = found.ok_or_else(|| EngineError::Other("displacement map document not found".into()))?;
        map_from_document(&ds.doc, layer)
    } else {
        return Err(EngineError::Other("Displace needs a displacement map: pass `mapPath` or `mapDocument`".into()));
    };
    *map = Some(Arc::new(img.ok_or_else(|| EngineError::Other("the displacement map is empty".into()))?));
    Ok(())
}

/// Resolves inputs read from the target layer itself: the layer mask as Lens Blur depth.
pub(crate) fn resolve_in_layer(fp: &mut FilterParams, layer: &Layer, bounds: Rect) {
    if let FilterParams::LensBlur { depth: DepthSource::LayerMask, depth_map, .. } = fp
        && depth_map.is_none()
        && let Some(m) = &layer.mask
    {
        *depth_map = Some(Arc::new(algo::Image::read(&m.surface, bounds)));
    }
}

fn relight_bad(msg: &str) -> EngineError {
    EngineError::BadParams { cmd: "filter.render.relight".into(), msg: msg.into() }
}

fn relight_num(p: &Value, key: &str, default: f32, min: f32, max: f32) -> Result<f32> {
    match p.get(key) {
        None => Ok(default),
        Some(Value::Number(n)) => {
            let Some(x) = n.as_f64() else {
                return Err(relight_bad(&format!("\"{key}\" must be a finite number")));
            };
            let x = x as f32;
            if !x.is_finite() {
                return Err(relight_bad(&format!("\"{key}\" must be finite")));
            }
            if x < min || x > max {
                return Err(relight_bad(&format!("\"{key}\" must be in {min}..{max}")));
            }
            Ok(x)
        }
        Some(_) => Err(relight_bad(&format!("\"{key}\" must be a number"))),
    }
}

fn validate_relight(p: &Value) -> Result<()> {
    if p.is_null() {
        return Err(relight_bad("params must be a JSON object"));
    }
    if !p.is_object() {
        return Err(relight_bad("params must be a JSON object"));
    }
    relight_num(p, "angle", 45.0, -180.0, 180.0)?;
    relight_num(p, "elevation", 40.0, 0.0, 90.0)?;
    relight_num(p, "intensity", 40.0, 0.0, 100.0)?;
    relight_num(p, "ambient", 55.0, 0.0, 100.0)?;
    relight_num(p, "warmth", 0.0, -100.0, 100.0)?;
    relight_num(p, "softness", 25.0, 1.0, 100.0)?;
    Ok(())
}

fn relight_enabled(s: &Session) -> std::result::Result<(), String> {
    crate::filters::has_filterable_layer(s)?;
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    let l = crate::active_layer_of(s)?;
    let locks = s.active().ok_or("no document open")?.doc.effective_locks(l.id);
    if locks.pixels || locks.all { Err(format!("the layer \"{}\" is locked", l.name)) } else { Ok(()) }
}

fn run_relight(s: &mut Session, p: &Value) -> Result<Value> {
    validate_relight(p)?;
    crate::filters::run_filter(s, "filter.render.relight", p)
}

macro_rules! cmd {
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal) => {
        CommandSpec {
            id: $id,
            label: $label,
            menu: &[$($m),*],
            shortcut: None,
            params: $params,
            enabled: crate::filters::has_filterable_layer,
            run: |s, p| crate::filters::run_filter(s, $id, p),
            journal: true,
        }
    };
}

/// The command specs of this batch.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        // Pixelate
        cmd!(
            "filter.pixelate.colorHalftone",
            "Color Halftone…",
            ["Filter", "Pixelate"],
            r##"{"maxRadius":4..127=8,"channel1":-360..360=108,"channel2":-360..360=162,"channel3":-360..360=90,"channel4":-360..360=45}"##
        ),
        cmd!("filter.pixelate.crystallize", "Crystallize…", ["Filter", "Pixelate"], r##"{"cellSize":3..300=10,"seed":u32=0}"##),
        cmd!("filter.pixelate.facet", "Facet", ["Filter", "Pixelate"], "{}"),
        cmd!("filter.pixelate.fragment", "Fragment", ["Filter", "Pixelate"], "{}"),
        cmd!(
            "filter.pixelate.mezzotint",
            "Mezzotint…",
            ["Filter", "Pixelate"],
            r##"{"type":"fineDots|mediumDots|grainyDots|coarseDots|shortLines|mediumLines|longLines|shortStrokes|mediumStrokes|longStrokes","seed":u32=0}"##
        ),
        cmd!(
            "filter.pixelate.dither",
            "Dither…",
            ["Filter", "Pixelate"],
            r##"{"algorithm":"floydSteinberg|jarvisJudiceNinke|stucki|burkes|atkinson|rowModulation|columnModulation|dispersedModulation|mediumModulation|heavyModulation|circuitModulation|tiltModulation|gridModulation|sierra|sierraTwoRow|sierraLite|skipNeighbours|skip1Neighbours|skip2Neighbours|matrix|knit|crossSquare|serpentine|rektBlock|variableHatch|bayer2|bayer4|bayer8|halftone|halftone225|halftone45|star|grid|verticalStitch|horizontalStitch|clock|cyber|biThread|bytewav|bitslash|mosaicHalftone|zModulation|diamondHalftone|squareHalftone|hBeamModulation|vBeamModulation|xeroxGrain|noise","mode":"tonal|grade","scale":1..25=4,"inputDpi":75..600=300,"tonalMapping":1..3=1,"highlights":0..170=85,"midtones":0..128=96,"shadows":0..78=78,"highlightColor":json,"midtoneColor":json,"shadowColor":json,"background":"black|white","knockout":bool,"levelsLow":0..255=0,"levelsMid":0..255=127,"levelsHigh":0..255=255,"lumaBlack":0..255=0,"lumaWhite":0..255=255,"sharpenStrength":0..200=1,"sharpenRadius":0..100=1,"noise":-25..50=0,"blur":0..50=0,"colorspace":"indexed|rgb|gray","indexedColors":2..64=8,"palette":json,"palettePreset":"none","indexDither":"none|diffusion|pattern|noise","biasPalette":"none","biasStyle":"screen|plain","biasStrength":0..100=0,"fade":bool=true,"spread":0..100=100,"hue":-180..180=0,"saturation":-100..100=0,"invert":0..100=0,"amount":0..100=100,"bleed":0..32=0,"offset":-20..20=0,"rounding":bool=false,"resample":"nearest|smooth","docDpi":json}"##
        ),
        cmd!(
            "filter.noise.skinSmoothing",
            "Skin Smoothing…",
            ["Filter", "Noise"],
            r##"{"fine":-20..20=0,"medium":-20..20=6,"large":-20..20=10,"threshold":0..40=20,"smoothing":0..100=100,"portraitSize":"auto|small|medium|large","mask":bool=true,"maskHue":0..200=98,"maskSat":0..100=26,"maskLum":0..100=50,"maskLatitude":0..100=86,"maskFuzz":0..100=100,"maskTone":0..100=50,"enhance":bool=true,"useMask":bool,"sharpness":0..40=0,"softness":0..40=0,"warmth":-20..20=0,"tint":-20..20=0,"brightness":-20..20=0,"contrast":-20..20=0,"texture":0..100=0}"##
        ),
        cmd!("filter.pixelate.pointillize", "Pointillize…", ["Filter", "Pixelate"], r##"{"cellSize":3..300=5,"seed":u32=0,"background":json}"##),
        // Stylize
        cmd!("filter.stylize.diffuse", "Diffuse…", ["Filter", "Stylize"], r##"{"mode":"normal|darkenOnly|lightenOnly|anisotropic","seed":u32=0}"##),
        cmd!(
            "filter.stylize.extrude",
            "Extrude…",
            ["Filter", "Stylize"],
            r##"{"type":"blocks|pyramids","size":2..255=30,"depth":1..255=30,"depthMode":"random|levelBased","solidFrontFaces":bool,"maskIncompleteBlocks":bool,"seed":u32=0}"##
        ),
        cmd!(
            "filter.stylize.oilPaint",
            "Oil Paint…",
            ["Filter", "Stylize"],
            r##"{"stylization":0.1..10=4,"cleanliness":0..10=5,"scale":0.1..10=1,"bristleDetail":0..10=5,"lighting":bool=true,"angle":-180..180=-60,"shine":0..10=1}"##
        ),
        cmd!(
            "filter.stylize.tiles",
            "Tiles…",
            ["Filter", "Stylize"],
            r##"{"count":1..99=10,"maxOffset":1..99=10,"fill":"background|foreground|inverse|unaltered","seed":u32=0,"foreground":json,"background":json}"##
        ),
        cmd!("filter.stylize.traceContour", "Trace Contour…", ["Filter", "Stylize"], r##"{"level":0..255=128,"edge":"lower|upper"}"##),
        cmd!("filter.stylize.wind", "Wind…", ["Filter", "Stylize"], r##"{"method":"wind|blast|stagger","direction":"fromRight|fromLeft","seed":u32=0}"##),
        // Distort
        cmd!(
            "filter.distort.displace",
            "Displace…",
            ["Filter", "Distort"],
            r##"{"horizontal":-999..999=10,"vertical":-999..999=10,"fit":"stretch|tile","undefinedAreas":"repeat|wrap","mapDocument":doc,"mapPath":text,"mapLayer":json}"##
        ),
        cmd!("filter.distort.shear", "Shear…", ["Filter", "Distort"], r##"{"amount":-100..100=0,"undefinedAreas":"wrap|repeat","points":json}"##),
        cmd!(
            "filter.distort.zigZag",
            "ZigZag…",
            ["Filter", "Distort"],
            r##"{"amount":-100..100=10,"ridges":0..20=5,"style":"pondRipples|outFromCenter|aroundCenter"}"##
        ),
        // Render
        cmd!(
            "filter.render.fibers",
            "Fibers…",
            ["Filter", "Render"],
            r##"{"variance":1..64=16,"strength":1..64=4,"seed":u32=0,"foreground":json,"background":json}"##
        ),
        cmd!(
            "filter.render.lensFlare",
            "Lens Flare…",
            ["Filter", "Render"],
            r##"{"brightness":10..300=100,"centerX":0..1=0.5,"centerY":0..1=0.5,"lens":"zoom|prime35|prime105|moviePrime"}"##
        ),
        cmd!(
            "filter.render.lightingEffects",
            "Lighting Effects…",
            ["Filter", "Render"],
            r##"{"lightType":"spot|point|infinite","intensity":-100..100=75,"lightX":0..1=0.25,"lightY":0..1=0.2,"lightZ":0..2=0.6,"targetX":0..1=0.5,"targetY":0..1=0.55,"cone":1..89=45,"hotspot":0..100=50,"angle":-180..180=135,"elevation":0..90=45,"gloss":-100..100=0,"metallic":-100..100=0,"exposure":-100..100=0,"ambience":-100..100=8,"texture":"none|red|green|blue|alpha|luminance","height":0..100=50,"whiteIsHigh":bool=true,"lights":json}"##
        ),
        CommandSpec {
            id: "filter.render.relight",
            label: "Relight…",
            menu: &["Filter", "Render"],
            shortcut: None,
            params: r##"{"angle":-180..180=45,"elevation":0..90=40,"intensity":0..100=40,"ambient":0..100=55,"warmth":-100..100=0,"softness":1..100=25}"##,
            enabled: relight_enabled,
            run: run_relight,
            journal: true,
        },
        // Noise
        cmd!(
            "filter.noise.reduceNoise",
            "Reduce Noise…",
            ["Filter", "Noise"],
            r##"{"strength":0..10=6,"preserveDetails":0..100=60,"reduceColorNoise":0..100=45,"sharpenDetails":0..100=25,"removeJpegArtifact":bool}"##
        ),
        // Blur
        cmd!(
            "filter.blur.smartBlur",
            "Smart Blur…",
            ["Filter", "Blur"],
            r##"{"radius":0.1..100=3,"threshold":0.1..100=25,"quality":"high|medium|low","mode":"normal|edgeOnly|overlayEdge"}"##
        ),
        cmd!(
            "filter.blur.lensBlur",
            "Lens Blur…",
            ["Filter", "Blur"],
            r##"{"radius":0..100=15,"shape":"hexagon|triangle|square|pentagon|heptagon|octagon","bladeCurvature":0..100=0,"rotation":0..360=0,"depthMap":"none|transparency|layerMask","focalDistance":0..255=0,"invert":bool,"brightness":0..100=0,"threshold":0..255=255,"noise":0..100=0,"distribution":"uniform|gaussian","monochromatic":bool,"seed":u32=0}"##
        ),
        cmd!(
            "filter.blur.shapeBlur",
            "Shape Blur…",
            ["Filter", "Blur"],
            r##"{"radius":5..1000=10,"shape":"circle|ring|square|diamond|triangle|hexagon|star|heart|cross"}"##
        ),
        // Blur Gallery
        cmd!(
            "filter.blurGallery.tiltShift",
            "Tilt-Shift…",
            ["Filter", "Blur Gallery"],
            r##"{"blur":0..500=15,"centerX":0..1=0.5,"centerY":0..1=0.5,"angle":-90..90=0,"focus":0..1=0.1,"transition":0.01..1=0.15}"##
        ),
        cmd!(
            "filter.blurGallery.irisBlur",
            "Iris Blur…",
            ["Filter", "Blur Gallery"],
            r##"{"blur":0..500=15,"centerX":0..1=0.5,"centerY":0..1=0.5,"radiusX":0.01..1=0.35,"radiusY":0.01..1=0.25,"angle":-180..180=0,"roundness":0..100=0,"feather":0..0.99=0.5,"pins":json}"##
        ),
        cmd!(
            "filter.blurGallery.fieldBlur",
            "Field Blur…",
            ["Filter", "Blur Gallery"],
            r##"{"blur":0..500=15,"centerX":0..1=0.5,"centerY":0..1=0.5,"pins":json}"##
        ),
        cmd!(
            "filter.blurGallery.spinBlur",
            "Spin Blur…",
            ["Filter", "Blur Gallery"],
            r##"{"blurAngle":0..360=15,"centerX":0..1=0.5,"centerY":0..1=0.5,"radiusX":0.01..1=0.3,"radiusY":0.01..1=0.3,"angle":-180..180=0,"pins":json}"##
        ),
        cmd!(
            "filter.blurGallery.pathBlur",
            "Path Blur…",
            ["Filter", "Blur Gallery"],
            r##"{"speed":0..500=50,"taper":0..100=0,"startX":0..1=0.2,"startY":0..1=0.5,"endX":0..1=0.8,"endY":0..1=0.5,"paths":json}"##
        ),
        // Other
        cmd!("filter.other.custom", "Custom…", ["Filter", "Other"], r##"{"kernel":int[25],"scale":1..9999=1,"offset":-9999..9999=0}"##),
        cmd!("filter.other.hsbHsl", "HSB/HSL", ["Filter", "Other"], r##"{"inputMode":"rgb|hsb|hsl","rowOrder":"hsb|hsl|rgb"}"##),
        // Video
        cmd!(
            "filter.video.deInterlace",
            "De-Interlace…",
            ["Filter", "Video"],
            r##"{"eliminate":"oddFields|evenFields","createBy":"interpolation|duplication"}"##
        ),
        cmd!("filter.video.ntscColors", "NTSC Colors", ["Filter", "Video"], "{}"),
    ]
}

#[cfg(test)]
mod tests;
