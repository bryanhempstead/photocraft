//! Reads `.sgar` garment files a person keeps on their own computer: panels, corners in 3D and on
//! their panel, triangles. Nothing of them is part of PhotoCraft.

use std::collections::HashMap;

use crate::mesh::{Garment, MAX_VERTS, Panel, Vertex};

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn int(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    /// A count of things at least `each` bytes long: no more than can still follow.
    fn count(&mut self, each: usize) -> Option<usize> {
        let n = self.int()? as usize;
        (n.checked_mul(each)? <= self.0.len()).then_some(n)
    }
    fn nums<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut o = [0.0; N];
        for v in &mut o {
            *v = f32::from_bits(self.int()?);
        }
        Some(o)
    }
    fn text(&mut self) -> Option<String> {
        let n = self.count(1)?;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

pub fn is_garment(bytes: &[u8]) -> bool {
    bytes.starts_with(b"SGAR")
}

/// Its name only.
pub fn name(bytes: &[u8]) -> Option<String> {
    let mut b = Bytes(bytes.get(8..)?);
    is_garment(bytes).then(|| b.text()).flatten()
}

pub fn read(bytes: &[u8]) -> Option<Garment> {
    let mut b = Bytes(bytes);
    if b.take(4)? != b"SGAR" {
        return None;
    }
    let version = b.int()?;
    if !(1..=3).contains(&version) {
        return None;
    }
    let mut g = Garment { name: b.text()?, ..Default::default() };
    for _ in 0..b.count(12)? {
        let name = b.text()?;
        let kind = if version >= 3 { b.int()? } else { 0 };
        let n = b.count(8)?;
        b.take(n * 8)?;
        for _ in 0..b.count(8)? {
            b.text()?;
            b.int()?;
        }
        g.panels.push(Panel { rib: kind & 1 != 0, name, ..Default::default() });
    }
    // Corners in one place are sewn together.
    let mut knots: HashMap<[i32; 3], u32> = HashMap::new();
    let n = b.count(36)?;
    if n > MAX_VERTS {
        return None;
    }
    for i in 0..n as u32 {
        let p: [f32; 3] = b.nums()?;
        let panel = b.int()?;
        let uv = b.nums()?;
        let _: [f32; 3] = b.nums()?;
        let knot = *knots.entry(p.map(|v| (v * 200.0).round() as i32)).or_insert(i);
        g.verts.push(Vertex { p, uv, panel, knot, ..Default::default() });
    }
    for _ in 0..b.count(12)? {
        g.tris.push([b.int()?, b.int()?, b.int()?]);
    }
    g.finish()
}
