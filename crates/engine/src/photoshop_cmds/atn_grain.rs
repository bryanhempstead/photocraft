//! The grain of Photoshop's Blur Gallery (its Noise panel: amount, size, roughness).
//!
//! A look-alike, not Adobe's algorithm: monochrome gaussian grain, smoothed over cells of the
//! recorded size and mixed with fine noise by the recorded roughness, added to the targeted layer
//! (or layer mask) inside the selection. The same seed gives the same grain.

use serde_json::{Value, json};

use crate::{EngineError, Result, Session};

/// SplitMix64: a well-mixed 64-bit hash of three integers and the seed.
fn mix(seed: u64, x: i64, y: i64) -> u64 {
    let mut z = seed ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Roughly gaussian with unit variance: four uniforms summed.
fn gauss(seed: u64, x: i64, y: i64) -> f32 {
    let h = mix(seed, x, y);
    let u = |shift: u32| ((h >> shift) & 0xFFFF) as f32 / 65535.0;
    (u(0) + u(16) + u(32) + u(48) - 2.0) * 3.0f32.sqrt()
}

/// Grain value at a pixel: smooth lattice noise (cells of `cell` pixels, smoothstep-blended)
/// mixed with per-pixel noise by `rough` (0..1), at unit variance.
fn grain_at(seed: u64, cell: f32, rough: f32, x: i32, y: i32) -> f32 {
    let (fx, fy) = (x as f32 / cell, y as f32 / cell);
    let (ix, iy) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - ix, fy - iy);
    let sm = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v) = (sm(tx), sm(ty));
    let (ix, iy) = (ix as i64, iy as i64);
    let n = |dx: i64, dy: i64| gauss(seed, ix + dx, iy + dy);
    let smooth = (n(0, 0) * (1.0 - u) + n(1, 0) * u) * (1.0 - v) + (n(0, 1) * (1.0 - u) + n(1, 1) * u) * v;
    // Interpolation shrinks the variance; put it back (about 1 / 0.55 on average).
    let smooth = smooth * 1.55;
    let fine = gauss(seed ^ 0xA5A5_5A5A_1234_4321, i64::from(x), i64::from(y));
    smooth * (1.0 - rough) + fine * rough
}

/// Add grain to the active layer. `g` = `{"amount":0..100,"size":0..100,"roughness":0..100,"seed":u32}`.
pub(super) fn add_grain(s: &mut Session, g: &Value) -> Result<()> {
    let f = |k: &str| g.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0).clamp(0.0, 100.0) as f32;
    let (amount, size, rough) = (f("amount") / 100.0, f("size") / 100.0, f("roughness") / 100.0);
    if amount <= 0.0 {
        return Ok(());
    }
    let seed = g.get("seed").and_then(Value::as_u64).unwrap_or(0);
    // Grain cells from a pixel up to about nine at the largest size.
    let cell = 1.0 + size * 8.0;
    let amp = amount * 0.2;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = st.active_layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
    let target = if crate::mask_view_cmds::current(st).is_some() { json!({"target": "mask"}) } else { json!({}) };
    s.edit("Blur Gallery Noise", |doc, _| {
        let sel = doc.selection.clone();
        let surf = crate::commands::paint_surface(doc, id, &target)?;
        let r = surf.content_bounds();
        if r.is_empty() {
            return Ok(());
        }
        let fmt = surf.format();
        let n = fmt.channels();
        let colors = if fmt.alpha { n.saturating_sub(1) } else { n };
        let w = usize::try_from(r.width()).map_err(|_| EngineError::Other("the layer is too wide".into()))?;
        let mut px = surf.read_region(r);
        for (i, p) in px.chunks_exact_mut(n.max(1)).enumerate() {
            let (x, y) = (r.x0 + (i % w) as i32, r.y0 + (i / w) as i32);
            if fmt.alpha && p.get(colors).is_some_and(|a| *a <= 0.0) {
                continue;
            }
            let k = sel.as_ref().map_or(1.0, |m| m.sample_channel(x, y, 0));
            if k <= 0.0 {
                continue;
            }
            let d = grain_at(seed, cell, rough, x, y) * amp * k;
            for c in p.iter_mut().take(colors) {
                *c = (*c + d).clamp(0.0, 1.0);
            }
        }
        surf.write_region(r, &px);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grain_is_deterministic_and_roughly_unit_variance() {
        let n = 64;
        let v: Vec<f32> = (0..n * n).map(|i| grain_at(7, 3.0, 0.3, i % n, i / n)).collect();
        let again: Vec<f32> = (0..n * n).map(|i| grain_at(7, 3.0, 0.3, i % n, i / n)).collect();
        assert_eq!(v, again);
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        let var = v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / v.len() as f32;
        assert!(mean.abs() < 0.25, "mean {mean}");
        assert!((0.4..2.0).contains(&var), "variance {var}");
        assert_ne!(v, (0..n * n).map(|i| grain_at(8, 3.0, 0.3, i % n, i / n)).collect::<Vec<_>>(), "another seed, another grain");
    }

    #[test]
    fn grain_changes_a_gray_layer_and_respects_zero_amount() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32, "background": "#808080"})).unwrap();
        let spread = |s: &Session| {
            let st = s.active().unwrap();
            let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            let v: Vec<f32> = (0..32 * 32).map(|i| surf.sample_channel(i % 32, i / 32, 0)).collect();
            let mean = v.iter().sum::<f32>() / v.len() as f32;
            v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / v.len() as f32
        };
        add_grain(&mut s, &json!({"amount": 0, "size": 40, "roughness": 30, "seed": 1})).unwrap();
        assert!(!s.active().unwrap().history.can_undo(), "no grain, no history step");
        assert!(spread(&s) < 1e-9);
        add_grain(&mut s, &json!({"amount": 100, "size": 40, "roughness": 30, "seed": 1})).unwrap();
        assert!(s.active().unwrap().history.can_undo());
        assert!(spread(&s) > 1e-4, "grain left the gray flat");
    }
}
