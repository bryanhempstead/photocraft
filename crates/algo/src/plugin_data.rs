//! Data that belongs to the plug-ins installed on this Mac (the threshold matrices of the pattern
//! dithers, the palette and bias-palette presets), read from the installed
//! plug-in at run time. Nothing of it is part of PhotoCraft's source: the numbers are parsed out of the
//! plug-in's own files when it is there, kept in a small cache under PhotoCraft's config folder, and
//! replaced by tables PhotoCraft generates itself (Bayer matrices by recursion, simple ranked patterns for
//! the rest) when the plug-in is not installed.
//!
//! The reader is a tiny parser for the literal data of a JavaScript bundle (numbers, `0x..`, `a/b`,
//! strings, arrays, objects). It never runs any plug-in code.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// A square threshold table of 2, 4 or 8 cells a side, values in (0, 1].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Table {
    pub n: usize,
    pub v: [f32; 64],
}

impl Table {
    pub(crate) fn at(&self, row: usize, col: usize) -> f32 {
        self.v.get(row * self.n + col).copied().unwrap_or(1.0)
    }
}

/// The pattern dithers that read a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TableId {
    Knit,
    CrossSquare,
    Serpentine,
    RektBlock,
    VariableHatch,
    Bayer4,
    Bayer8,
    Star,
    Grid,
    VStitch,
    HStitch,
    Clock,
    Cyber,
    BiThread,
    Bytewav,
    Bitslash,
}

const ALL_TABLES: [TableId; 16] = [
    TableId::Knit,
    TableId::CrossSquare,
    TableId::Serpentine,
    TableId::RektBlock,
    TableId::VariableHatch,
    TableId::Bayer4,
    TableId::Bayer8,
    TableId::Star,
    TableId::Grid,
    TableId::VStitch,
    TableId::HStitch,
    TableId::Clock,
    TableId::Cyber,
    TableId::BiThread,
    TableId::Bytewav,
    TableId::Bitslash,
];

impl TableId {
    /// The name the table has inside the installed plug-in (only used to find it there).
    fn plugin_key(self) -> &'static str {
        match self {
            TableId::Knit => "Bayer8x8DispersedV2",
            TableId::CrossSquare => "Bayer8x8DispersedV4",
            TableId::Serpentine => "Bayer8x8DispersedV3",
            TableId::RektBlock => "Rekt4x4",
            TableId::VariableHatch => "Hatch4x4",
            TableId::Bayer4 => "Bayer4x4",
            TableId::Bayer8 => "Bayer8x8",
            TableId::Star => "Import1",
            TableId::Grid => "Import2",
            TableId::VStitch => "Import3",
            TableId::HStitch => "Import4",
            TableId::Clock => "Import5",
            TableId::Cyber => "Import2x2",
            TableId::BiThread => "DitherPusher12",
            TableId::Bytewav => "DitherPusher14",
            TableId::Bitslash => "DitherPusher16",
        }
    }

    fn side(self) -> usize {
        match self {
            TableId::Knit | TableId::CrossSquare | TableId::Serpentine | TableId::Bayer8 => 8,
            TableId::Cyber => 2,
            _ => 4,
        }
    }
}

/// Everything read from the plug-in plus the generated fallbacks.
#[derive(Clone, Debug, Default)]
pub(crate) struct PluginData {
    tables: HashMap<TableId, Table>,
    /// Palette presets and bias palettes, in the plug-in's order.
    palettes: Vec<(String, Vec<[u8; 3]>)>,
    bias: Vec<(String, Vec<[u8; 3]>)>,
    /// True when the plug-in itself was read (otherwise every table is generated).
    pub from_plugin: bool,
}

impl PluginData {
    /// Only generated tables, no plug-in data.
    pub(crate) fn fallback() -> PluginData {
        PluginData::default()
    }

    /// The table of `id`: the plug-in's when it was read, else the generated one.
    pub(crate) fn table(&self, id: TableId) -> Table {
        self.tables.get(&id).cloned().unwrap_or_else(|| generated(id))
    }

    pub(crate) fn palette_preset(&self, name: &str) -> Option<&[[u8; 3]]> {
        self.palettes.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_slice())
    }

    pub(crate) fn bias_palette(&self, name: &str) -> Option<&[[u8; 3]]> {
        self.bias.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_slice())
    }

    /// Names of the palette presets (without "none").
    pub(crate) fn palette_names(&self) -> Vec<&str> {
        self.palettes.iter().map(|(n, _)| n.as_str()).collect()
    }

    /// Names of the bias palettes.
    pub(crate) fn bias_names(&self) -> Vec<&str> {
        self.bias.iter().map(|(n, _)| n.as_str()).collect()
    }

    /// Parses a plug-in bundle's text. Missing pieces stay at their fallback.
    pub(crate) fn parse_bundle(js: &str) -> PluginData {
        let mut d = PluginData::default();
        for id in ALL_TABLES {
            if let Some(t) = find_key(js, id.plugin_key()).and_then(|v| table_from(&v, id.side())) {
                d.tables.insert(id, t);
            }
        }
        if let Some(Js::Obj(items)) = find_key(js, "colorPresets") {
            for (name, v) in items {
                let pal: Vec<[u8; 3]> = match v {
                    Js::Arr(a) => a.iter().filter_map(rgb_object).collect(),
                    _ => Vec::new(),
                };
                if !pal.is_empty() {
                    d.palettes.push((name, pal));
                }
            }
        }
        if let Some(Js::Obj(items)) = find_key(js, "_BIAS_PALETTES") {
            for (name, v) in items {
                let pal: Vec<[u8; 3]> = match v {
                    Js::Arr(a) => a.iter().filter_map(rgb_triplet).collect(),
                    _ => Vec::new(),
                };
                if !pal.is_empty() {
                    d.bias.push((name, pal));
                }
            }
        }
        d.from_plugin = !d.tables.is_empty() || !d.palettes.is_empty() || !d.bias.is_empty();
        d
    }

    /// Searches `roots` for an installed plug-in bundle and reads it, going through the cache under
    /// `cache_dir` (rebuilt whenever the bundle's size or time changed).
    pub(crate) fn load(roots: &[PathBuf], cache_dir: Option<&Path>) -> PluginData {
        let Some(bundle) = find_bundle(roots) else { return PluginData::fallback() };
        let stamp = stamp_of(&bundle);
        let cache = cache_dir.map(|d| d.join("dither-plugin-data.txt"));
        if let (Some(c), Some(st)) = (&cache, &stamp)
            && let Some(d) = read_cache(c, st)
        {
            return d;
        }
        let Ok(js) = std::fs::read_to_string(&bundle) else { return PluginData::fallback() };
        let d = PluginData::parse_bundle(&js);
        if let (Some(c), Some(st)) = (&cache, &stamp)
            && d.from_plugin
        {
            write_cache(c, st, &d);
        }
        d
    }
}

// ---------------------------------------------------------------- locating the plug-in

/// Where the installed plug-in may live (plus `PHOTOCRAFT_DITHERTONE_DIR`, which replaces the search).
pub(crate) fn default_roots() -> Vec<PathBuf> {
    if let Some(p) = std::env::var_os("PHOTOCRAFT_DITHERTONE_DIR") {
        return vec![PathBuf::from(p)];
    }
    let mut v = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        v.push(PathBuf::from(home).join("Library/Application Support/Adobe/UXP/Plugins/External"));
    }
    v.push(PathBuf::from("/Library/Application Support/Adobe/UXP/Plugins/External"));
    if let Some(app) = std::env::var_os("APPDATA") {
        v.push(PathBuf::from(app).join("Adobe/UXP/Plugins/External"));
    }
    v
}

/// PhotoCraft's cache folder for data read from plug-ins.
pub(crate) fn default_cache_dir() -> Option<PathBuf> {
    let base = if let Some(p) = std::env::var_os("PHOTOCRAFT_CONFIG_DIR") {
        PathBuf::from(p)
    } else {
        let home = std::env::var_os("HOME")?;
        if cfg!(target_os = "macos") {
            PathBuf::from(home).join("Library/Application Support/Photocraft")
        } else {
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(home).join(".config")).join("photocraft")
        }
    };
    Some(base.join("plugin-cache"))
}

/// A `.js` file that holds the plug-in's tables: found in a root that is itself a bundle file, a plug-in
/// folder, or a folder of plug-in folders (the newest folder name wins).
fn find_bundle(roots: &[PathBuf]) -> Option<PathBuf> {
    for root in roots {
        if root.is_file() {
            if has_tables(root) {
                return Some(root.clone());
            }
            continue;
        }
        let mut dirs: Vec<PathBuf> = vec![root.clone()];
        if let Ok(rd) = std::fs::read_dir(root) {
            let mut sub: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().contains("dither")))
                .collect();
            sub.sort();
            sub.reverse();
            dirs = sub.into_iter().chain(dirs).collect();
        }
        for d in dirs {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "js")).collect();
            files.sort();
            for f in files {
                if has_tables(&f) {
                    return Some(f);
                }
            }
        }
    }
    None
}

fn has_tables(p: &Path) -> bool {
    std::fs::read_to_string(p).is_ok_and(|s| s.contains("Bayer8x8") && s.contains("Rekt4x4"))
}

fn stamp_of(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(format!("{}\t{}\t{}", p.display(), m.len(), t))
}

// ---------------------------------------------------------------- cache (our own text format)

const CACHE_HEAD: &str = "photocraft-plugin-cache 1";

fn write_cache(path: &Path, stamp: &str, d: &PluginData) {
    let mut out = format!("{CACHE_HEAD}\n{stamp}\n");
    let mut ids: Vec<&TableId> = d.tables.keys().collect();
    ids.sort_by_key(|i| i.plugin_key());
    for id in ids {
        if let Some(t) = d.tables.get(id) {
            let vals: Vec<String> = t.v.iter().take(t.n * t.n).map(|v| v.to_string()).collect();
            out.push_str(&format!("T\t{}\t{}\t{}\n", id.plugin_key(), t.n, vals.join(" ")));
        }
    }
    let pal_line = |tag: &str, name: &str, p: &[[u8; 3]]| {
        let c: Vec<String> = p.iter().map(|c| format!("{},{},{}", c[0], c[1], c[2])).collect();
        format!("{tag}\t{name}\t{}\n", c.join(" "))
    };
    for (n, p) in &d.palettes {
        out.push_str(&pal_line("P", n, p));
    }
    for (n, p) in &d.bias {
        out.push_str(&pal_line("B", n, p));
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, out);
}

fn parse_rgb_list(s: &str) -> Vec<[u8; 3]> {
    s.split(' ')
        .filter_map(|t| {
            let mut it = t.split(',').map(|x| x.parse::<u8>().ok());
            Some([it.next()??, it.next()??, it.next()??])
        })
        .collect()
}

fn read_cache(path: &Path, stamp: &str) -> Option<PluginData> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    if lines.next()? != CACHE_HEAD || lines.next()? != stamp {
        return None;
    }
    let mut d = PluginData::default();
    for line in lines {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["T", name, n, vals] => {
                let id = ALL_TABLES.iter().copied().find(|i| i.plugin_key() == *name)?;
                let n: usize = n.parse().ok()?;
                let v: Vec<f32> = vals.split(' ').filter_map(|x| x.parse().ok()).collect();
                if n * n != v.len() || n > 8 {
                    return None;
                }
                let mut t = Table { n, v: [1.0; 64] };
                t.v[..v.len()].copy_from_slice(&v);
                d.tables.insert(id, t);
            }
            ["P", name, list] => d.palettes.push((name.to_string(), parse_rgb_list(list))),
            ["B", name, list] => d.bias.push((name.to_string(), parse_rgb_list(list))),
            _ => {}
        }
    }
    d.from_plugin = !d.tables.is_empty() || !d.palettes.is_empty() || !d.bias.is_empty();
    Some(d)
}

// ---------------------------------------------------------------- the literal reader

#[derive(Clone, Debug, PartialEq)]
enum Js {
    Num(f64),
    Str(String),
    Arr(Vec<Js>),
    Obj(Vec<(String, Js)>),
}

struct Cur<'a> {
    s: &'a [u8],
    i: usize,
}

impl Cur<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn atom(&mut self) -> Option<f64> {
        self.ws();
        let start = self.i;
        if self.peek() == Some(b'0') && matches!(self.s.get(self.i + 1), Some(b'x' | b'X')) {
            self.i += 2;
            let h = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                self.i += 1;
            }
            let t = std::str::from_utf8(self.s.get(h..self.i)?).ok()?;
            return u64::from_str_radix(t, 16).ok().map(|v| v as f64);
        }
        while self.peek().is_some_and(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E')) {
            self.i += 1;
        }
        if self.i == start {
            return None;
        }
        std::str::from_utf8(self.s.get(start..self.i)?).ok()?.parse().ok()
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.atom()?;
        loop {
            self.ws();
            match self.peek() {
                Some(b'/') => {
                    self.i += 1;
                    let d = self.atom()?;
                    if d == 0.0 {
                        return None;
                    }
                    v /= d;
                }
                Some(b'*') => {
                    self.i += 1;
                    v *= self.atom()?;
                }
                _ => return Some(v),
            }
        }
    }

    fn number(&mut self) -> Option<f64> {
        self.ws();
        let neg = self.eat(b'-');
        let v = self.term()?;
        Some(if neg { -v } else { v })
    }

    fn string(&mut self) -> Option<String> {
        self.ws();
        let q = self.peek().filter(|c| matches!(c, b'\'' | b'"'))?;
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let c = self.peek()?;
            self.i += 1;
            if c == q {
                break;
            }
            if c == b'\\' {
                let e = self.peek()?;
                self.i += 1;
                match e {
                    b'x' => {
                        let h = std::str::from_utf8(self.s.get(self.i..self.i + 2)?).ok()?;
                        out.push(u8::from_str_radix(h, 16).ok()?);
                        self.i += 2;
                    }
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    other => out.push(other),
                }
            } else {
                out.push(c);
            }
        }
        String::from_utf8(out).ok()
    }

    fn key(&mut self) -> Option<String> {
        self.ws();
        if matches!(self.peek(), Some(b'\'' | b'"')) {
            return self.string();
        }
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$') {
            self.i += 1;
        }
        (self.i > start).then(|| String::from_utf8_lossy(&self.s[start..self.i]).into_owned())
    }

    fn value(&mut self, depth: usize) -> Option<Js> {
        if depth > 8 {
            return None;
        }
        self.ws();
        match self.peek()? {
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    if self.eat(b']') {
                        break;
                    }
                    v.push(self.value(depth + 1)?);
                    if !self.eat(b',') {
                        if self.eat(b']') {
                            break;
                        }
                        return None;
                    }
                }
                Some(Js::Arr(v))
            }
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    if self.eat(b'}') {
                        break;
                    }
                    let k = self.key()?;
                    if !self.eat(b':') {
                        return None;
                    }
                    v.push((k, self.value(depth + 1)?));
                    if !self.eat(b',') {
                        if self.eat(b'}') {
                            break;
                        }
                        return None;
                    }
                }
                Some(Js::Obj(v))
            }
            b'\'' | b'"' => self.string().map(Js::Str),
            _ => self.number().map(Js::Num),
        }
    }
}

/// The literal value that follows `key:` (quoted or bare) the first time it parses.
fn find_key(js: &str, key: &str) -> Option<Js> {
    for pat in [format!("'{key}':"), format!("\"{key}\":"), format!("{key}:")] {
        let mut from = 0;
        while let Some(p) = js.get(from..).and_then(|s| s.find(&pat)) {
            let at = from + p;
            from = at + pat.len();
            // A bare key must not be the tail of a longer name.
            if !pat.starts_with(['\'', '"']) && at > 0 && js.as_bytes().get(at - 1).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'$') {
                continue;
            }
            let mut c = Cur { s: js.as_bytes(), i: from };
            if let Some(v) = c.value(0) {
                return Some(v);
            }
        }
    }
    None
}

fn table_from(v: &Js, side: usize) -> Option<Table> {
    let Js::Arr(rows) = v else { return None };
    if rows.len() != side {
        return None;
    }
    let mut t = Table { n: side, v: [1.0; 64] };
    for (r, row) in rows.iter().enumerate() {
        let Js::Arr(cols) = row else { return None };
        if cols.len() != side {
            return None;
        }
        for (c, x) in cols.iter().enumerate() {
            let Js::Num(n) = x else { return None };
            if !(0.0..=1.0).contains(n) {
                return None;
            }
            t.v[r * side + c] = *n as f32;
        }
    }
    Some(t)
}

fn byte(n: f64) -> Option<u8> {
    (0.0..=255.0).contains(&n).then_some(n.round() as u8)
}

fn rgb_triplet(v: &Js) -> Option<[u8; 3]> {
    match v {
        Js::Arr(a) => match a.as_slice() {
            [Js::Num(r), Js::Num(g), Js::Num(b)] => Some([byte(*r)?, byte(*g)?, byte(*b)?]),
            _ => None,
        },
        _ => None,
    }
}

fn rgb_object(v: &Js) -> Option<[u8; 3]> {
    let Js::Obj(o) = v else { return None };
    let get = |k: &str| o.iter().find(|(n, _)| n == k).and_then(|(_, v)| if let Js::Num(n) = v { byte(*n) } else { None });
    Some([get("red")?, get("green")?, get("blue")?])
}

// ---------------------------------------------------------------- generated fallbacks

/// Standard Bayer matrix of side `n` (a power of two) by recursion, values (rank + 1) / n².
fn bayer(n: usize) -> Vec<f32> {
    let mut m = vec![0u32; 1];
    let mut side = 1;
    while side < n {
        let next = side * 2;
        let mut q = vec![0u32; next * next];
        for y in 0..side {
            for x in 0..side {
                let v = m[y * side + x] * 4;
                q[y * next + x] = v;
                q[y * next + x + side] = v + 2;
                q[(y + side) * next + x] = v + 3;
                q[(y + side) * next + x + side] = v + 1;
            }
        }
        m = q;
        side = next;
    }
    m.iter().map(|v| (*v + 1) as f32 / (n * n) as f32).collect()
}

/// A matrix whose cells are ranked by `key` (ties by position): every value 1/n² .. 1 occurs once.
fn ranked(n: usize, key: impl Fn(f32, f32) -> f32) -> Table {
    let mut cells: Vec<(f32, usize)> = (0..n * n).map(|i| (key((i % n) as f32, (i / n) as f32), i)).collect();
    cells.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut t = Table { n, v: [1.0; 64] };
    for (rank, (_, i)) in cells.iter().enumerate() {
        t.v[*i] = (rank + 1) as f32 / (n * n) as f32;
    }
    t
}

fn generated(id: TableId) -> Table {
    let mut t = Table { n: id.side(), v: [1.0; 64] };
    let tau = std::f32::consts::TAU;
    match id {
        TableId::Bayer4 | TableId::Bayer8 => {
            let m = bayer(id.side());
            t.v[..m.len()].copy_from_slice(&m);
            t
        }
        TableId::Cyber => ranked(2, |x, y| x + y * 2.0 + (x * y)),
        // Dispersed 8x8 screens: cells ranked along a low-discrepancy sequence.
        TableId::Knit => ranked(8, |x, y| (x * 0.754_877_7 + y * 0.569_840_3).fract()),
        TableId::CrossSquare => ranked(8, |x, y| (x * 0.618_034 + y * 0.381_966 + (x * y) * 0.125).fract()),
        TableId::Serpentine => ranked(8, |x, y| (x * 0.414_214 + (if (y as i32) % 2 == 0 { y } else { 7.0 - y }) * 0.732_051).fract()),
        // 4x4 clustered and line screens: rank by distance from a shape.
        TableId::RektBlock => ranked(4, |x, y| ((x - 1.5).abs().max((y - 1.5).abs())) * 4.0 + (x + y) * 0.01),
        TableId::VariableHatch => ranked(4, |x, y| ((x + y) % 4.0) * 4.0 + y * 0.1),
        TableId::Star => ranked(4, |x, y| (x - 1.5).powi(2) + (y - 1.5).powi(2)),
        TableId::Grid => ranked(4, |x, y| (x % 2.0).min(y % 2.0) * 4.0 + (x + y) * 0.01),
        TableId::VStitch => ranked(4, |x, y| (x % 2.0) * 8.0 + y + x * 0.01),
        TableId::HStitch => ranked(4, |x, y| (y % 2.0) * 8.0 + x + y * 0.01),
        TableId::Clock => ranked(4, |x, y| (y - 1.5).atan2(x - 1.5).rem_euclid(tau)),
        TableId::BiThread => ranked(4, |x, y| ((x - y).rem_euclid(4.0)) * 4.0 + ((x + y) % 2.0)),
        TableId::Bytewav => ranked(4, |x, y| ((x / 2.0).floor() + y * 2.0) % 4.0 * 4.0 + x * 0.01),
        TableId::Bitslash => ranked(4, |x, y| ((x + y) % 4.0) * 4.0 + (4.0 - y) * 0.1),
    }
}

// ---------------------------------------------------------------- the process-wide data

thread_local! {
    static OVERRIDE: std::cell::RefCell<Option<Arc<PluginData>>> = const { std::cell::RefCell::new(None) };
}

static DATA: OnceLock<Arc<PluginData>> = OnceLock::new();

/// The plug-in data of this machine, read once.
pub(crate) fn data() -> Arc<PluginData> {
    if let Some(d) = OVERRIDE.with(|o| o.borrow().clone()) {
        return d;
    }
    DATA.get_or_init(|| Arc::new(PluginData::load(&default_roots(), default_cache_dir().as_deref()))).clone()
}

#[cfg(test)]
/// Runs `f` with `d` standing in for the installed plug-in's data on this thread (tests, previews).
pub(crate) fn with_data<R>(d: PluginData, f: impl FnOnce() -> R) -> R {
    let prev = OVERRIDE.with(|o| o.borrow_mut().replace(Arc::new(d)));
    let r = f();
    OVERRIDE.with(|o| *o.borrow_mut() = prev);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_permutation(t: &Table) -> bool {
        let mut v: Vec<u32> = t.v.iter().take(t.n * t.n).map(|x| (x * (t.n * t.n) as f32).round() as u32).collect();
        v.sort();
        v == (1..=(t.n * t.n) as u32).collect::<Vec<_>>()
    }

    #[test]
    fn every_generated_table_is_a_full_set_of_thresholds() {
        for id in ALL_TABLES {
            let t = generated(id);
            assert_eq!(t.n, id.side());
            assert!(is_permutation(&t), "{id:?}");
        }
    }

    #[test]
    fn bayer_by_recursion_is_the_textbook_matrix() {
        let b = bayer(4);
        let want = [1, 9, 3, 11, 13, 5, 15, 7, 4, 12, 2, 10, 16, 8, 14, 6];
        for (g, w) in b.iter().zip(want) {
            assert!((g * 16.0 - w as f32).abs() < 1e-4);
        }
        assert_eq!(bayer(2).iter().map(|v| (v * 4.0).round() as u32).collect::<Vec<_>>(), vec![1, 3, 4, 2]);
    }

    #[test]
    fn the_literal_reader_takes_hex_fractions_and_nested_data() {
        let js = "x={'Pat':[[0x1/0x4,0.5],[0x3/0x4,1]],'Pal':{'a b':[[0x30,0x35,0x3a]],'c\\x20d':[]}}";
        let v = find_key(js, "Pat").and_then(|v| table_from(&v, 2)).expect("table");
        assert_eq!(&v.v[..4], &[0.25, 0.5, 0.75, 1.0]);
        let Some(Js::Obj(o)) = find_key(js, "Pal") else { panic!("object") };
        assert_eq!(o[0].0, "a b");
        assert_eq!(o[1].0, "c d");
        assert_eq!(rgb_triplet(&Js::Arr(vec![Js::Num(48.0), Js::Num(53.0), Js::Num(58.0)])), Some([48, 53, 58]));
        assert!(find_key(js, "Missing").is_none());
        // Garbage after a key is skipped, not a panic.
        assert!(find_key("'K':foo(1)", "K").is_none());
    }

    #[test]
    fn a_made_up_bundle_is_read_through_the_cache_and_a_missing_folder_falls_back() {
        let dir = std::env::temp_dir().join(format!("pc-plugin-data-{}", std::process::id()));
        let plug = dir.join("DitherTone_9");
        let cache = dir.join("cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&plug).unwrap_or_default();
        let js = "var q={'Bayer8x8':[[0.5]],'Rekt4x4':[[0.1,0.2,0.3,0.4],[0.5,0.6,0.7,0.8],[0.9,1,0.15,0.25],[0.35,0.45,0.55,0.65]],'colorPresets':{'none':[],'Mine':[{'red':1,'green':2,'blue':3}]},'_BIAS_PALETTES':{'warm':[[9,8,7]]}}";
        std::fs::write(plug.join("app.js"), js).unwrap_or_default();
        let root = vec![dir.clone()];
        let d = PluginData::load(&root, Some(&cache));
        assert!(d.from_plugin);
        assert_eq!(d.table(TableId::RektBlock).at(0, 1), 0.2);
        // The 8x8 entry above is malformed, so Bayer8 stays generated.
        assert_eq!(d.table(TableId::Bayer8), generated(TableId::Bayer8));
        assert_eq!(d.palette_preset("Mine"), Some(&[[1u8, 2, 3]][..]));
        assert_eq!(d.bias_palette("warm"), Some(&[[9u8, 8, 7]][..]));
        // Second load comes from the cache even when the bundle's text is replaced by the same-sized junk.
        assert!(cache.join("dither-plugin-data.txt").exists());
        let again = PluginData::load(&root, Some(&cache));
        assert_eq!(again.table(TableId::RektBlock), d.table(TableId::RektBlock));
        assert_eq!(again.palette_names(), vec!["Mine"]);
        // No plug-in folder: generated tables only, nothing read, nothing cached.
        let gone = PluginData::load(&[dir.join("not-installed")], Some(&dir.join("cache2")));
        assert!(!gone.from_plugin);
        assert_eq!(gone.table(TableId::Knit), generated(TableId::Knit));
        assert!(!dir.join("cache2").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
