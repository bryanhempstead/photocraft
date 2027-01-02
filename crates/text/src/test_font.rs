//! A font for tests with a family name in two languages: bundled Inter with its `name` table
//! swapped. Shared with the UI's tests by `#[path]`, so it uses nothing but the bytes given.

/// `font` renamed to `english` (en-US) and `japanese` (ja-JP).
pub fn renamed(font: &[u8], english: &str, japanese: &str) -> Vec<u8> {
    // Family (1), subfamily (2) and full (4) names; Windows Unicode BMP records, sorted as the
    // format wants: by language, then name.
    let names = [(0x409u16, 1u16, english), (0x409, 2, "Regular"), (0x409, 4, english), (0x411, 1, japanese), (0x411, 4, japanese)];
    let mut records = Vec::new();
    let mut strings: Vec<u8> = Vec::new();
    for (language, id, text) in names {
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for v in [3, 1, language, id, utf16.len() as u16, strings.len() as u16] {
            records.extend(v.to_be_bytes());
        }
        strings.extend(utf16);
    }
    let mut table = Vec::new();
    for v in [0u16, names.len() as u16, 6 + records.len() as u16] {
        table.extend(v.to_be_bytes());
    }
    table.extend(records);
    table.extend(strings);

    let mut out = font.to_vec();
    out.resize(out.len().next_multiple_of(4), 0);
    let tables = u16::from_be_bytes([out[4], out[5]]) as usize;
    let entry = (0..tables).map(|i| 12 + i * 16).find(|&at| &out[at..at + 4] == b"name").expect("a name table");
    let (at, len) = (out.len() as u32, table.len() as u32);
    out[entry + 8..entry + 12].copy_from_slice(&at.to_be_bytes());
    out[entry + 12..entry + 16].copy_from_slice(&len.to_be_bytes());
    out.extend(table);
    out
}
