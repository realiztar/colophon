//! INDX tables: the NCX (table of contents) and, in KF8, the skeleton and
//! fragment tables. Entries are a key and tagged numbers; strings live in
//! CNCX records after the table.

use std::collections::HashMap;

use super::header::{PalmDb, u16_at, u32_at};

#[derive(Debug, Default)]
pub(super) struct Entry {
    pub key: Vec<u8>,
    tags: Vec<(u8, Vec<u32>)>,
}

impl Entry {
    /// The values of tag `tag`.
    pub fn tag(&self, tag: u8) -> Option<&[u32]> {
        self.tags.iter().find(|(t, _)| *t == tag).map(|(_, v)| v.as_slice())
    }

    pub fn value(&self, tag: u8, at: usize) -> Option<u32> {
        self.tag(tag)?.get(at).copied()
    }
}

#[derive(Debug, Default)]
pub(super) struct Index {
    pub entries: Vec<Entry>,
    strings: HashMap<u32, Vec<u8>>,
}

impl Index {
    /// A CNCX string by its offset.
    pub fn string(&self, offset: u32) -> Option<&[u8]> {
        self.strings.get(&offset).map(Vec::as_slice)
    }
}

/// Fields of an INDX record header.
struct IndxHeader {
    length: usize,
    start: usize,
    count: usize,
    strings: usize,
    /// Maps entry key bytes to characters, when the table uses one.
    ordt: Option<Vec<u16>>,
}

fn indx_header(data: &[u8]) -> Option<IndxHeader> {
    if !data.starts_with(b"INDX") {
        return None;
    }
    let field = |n: usize| u32_at(data, 4 + n * 4).map(|v| v as usize);
    let mut header = IndxHeader {
        length: field(0)?,
        start: field(4)?,
        count: field(5)?,
        strings: field(12).unwrap_or(0),
        ordt: None,
    };
    let at = |offset| u32_at(data, offset).unwrap_or(0);
    let (count, entries, ordt2) = (at(0xA4), at(0xA8), at(0xB0) as usize);
    if (count != 0 || entries > 0) && data.get(ordt2..ordt2 + 4) == Some(b"ORDT") {
        header.ordt = (0..entries as usize).map(|i| u16_at(data, ordt2 + 4 + i * 2)).collect();
    }
    Some(header)
}

/// Reads the index whose main record is `at`.
pub(super) fn read(db: &PalmDb<'_>, at: usize) -> Option<Index> {
    let main = db.record(at);
    let header = indx_header(main)?;
    let (control_bytes, tags) = tag_table(main, header.length)?;
    let mut index = Index::default();

    // Counts come from the file: no more records than there are.
    let count = header.count.min(db.len());
    let strings = header.strings.min(db.len());
    for (j, record) in (at + count + 1..at + count + 1 + strings).enumerate() {
        let data = db.record(record);
        let mut offset = 0;
        while offset < data.len() && data[offset] != 0 {
            let (used, len) = varint(data, offset)?;
            let text = data.get(offset + used..offset + used + len as usize)?;
            index.strings.insert((offset + j * 0x10000) as u32, text.to_vec());
            offset += used + len as usize;
        }
    }

    for record in at + 1..=at + count {
        let data = db.record(record);
        let Some(h) = indx_header(data) else { continue };
        let ends: Vec<usize> = (0..h.count)
            .map_while(|j| u16_at(data, h.start + 4 + j * 2).map(usize::from))
            .chain(std::iter::once(h.start))
            .collect();
        for pair in ends.windows(2) {
            let start = pair[0];
            let Some(&len) = data.get(start) else { continue };
            let Some(key) = data.get(start + 1..start + 1 + usize::from(len)) else { continue };
            let key = match &header.ordt {
                Some(map) => key
                    .iter()
                    .filter_map(|&b| map.get(usize::from(b)))
                    .map(|&c| u8::try_from(c).unwrap_or(b'?'))
                    .collect(),
                None => key.to_vec(),
            };
            let tags = tag_map(control_bytes, &tags, data, start + 1 + usize::from(len)).unwrap_or_default();
            index.entries.push(Entry { key, tags });
        }
    }
    Some(index)
}

/// A TAGX entry: tag, values per entry, mask, end-of-control-byte flag.
type Tag = (u8, u8, u8, u8);

fn tag_table(data: &[u8], at: usize) -> Option<(usize, Vec<Tag>)> {
    if data.get(at..at + 4) != Some(b"TAGX") {
        return None;
    }
    let end = u32_at(data, at + 4)? as usize;
    let control_bytes = u32_at(data, at + 8)? as usize;
    let tags = (12..end)
        .step_by(4)
        .map_while(|i| data.get(at + i..at + i + 4).map(|t| (t[0], t[1], t[2], t[3])))
        .collect();
    Some((control_bytes, tags))
}

fn tag_map(control_bytes: usize, table: &[Tag], data: &[u8], start: usize) -> Option<Vec<(u8, Vec<u32>)>> {
    enum Count {
        Values(u32),
        Bytes(u32),
    }
    let mut found = Vec::new();
    let mut control = 0;
    let mut pos = start + control_bytes;
    for &(tag, per_entry, mask, end_flag) in table {
        if end_flag == 1 {
            control += 1;
            continue;
        }
        if mask == 0 {
            continue;
        }
        let value = data.get(start + control)? & mask;
        if value == 0 {
            continue;
        }
        let count = if value == mask && mask.count_ones() > 1 {
            let (used, bytes) = varint(data, pos)?;
            pos += used;
            Count::Bytes(bytes)
        } else {
            Count::Values(u32::from(value >> mask.trailing_zeros()))
        };
        found.push((tag, per_entry, count));
    }
    let mut out = Vec::with_capacity(found.len());
    for (tag, per_entry, count) in found {
        let mut values = Vec::new();
        match count {
            Count::Values(n) => {
                for _ in 0..n * u32::from(per_entry) {
                    let (used, v) = varint(data, pos)?;
                    pos += used;
                    values.push(v);
                }
            }
            Count::Bytes(total) => {
                let stop = pos + total as usize;
                while pos < stop {
                    let (used, v) = varint(data, pos)?;
                    pos += used;
                    values.push(v);
                }
            }
        }
        out.push((tag, values));
    }
    Some(out)
}

/// A forward variable-width number (the high bit marks the last byte):
/// bytes used and value.
pub(super) fn varint(data: &[u8], at: usize) -> Option<(usize, u32)> {
    let mut value: u32 = 0;
    for (i, &byte) in data.get(at..)?.iter().enumerate().take(5) {
        value = value.wrapping_shl(7) | u32::from(byte & 0x7F);
        if byte & 0x80 != 0 {
            return Some((i + 1, value));
        }
    }
    None
}

/// A base-32 number as KF8 writes them (`0`–`9`, `A`–`V`).
pub(super) fn base32(text: &str) -> Option<usize> {
    if text.is_empty() || text.len() > 12 {
        return None;
    }
    text.chars().try_fold(0usize, |acc, c| Some(acc * 32 + c.to_digit(32)? as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(varint(&[0x05, 0x81], 0), Some((2, 5 << 7 | 1)));
        assert_eq!(varint(&[0x85], 0), Some((1, 5)));
        assert_eq!(base32("000A"), Some(10));
        assert_eq!(base32("0010"), Some(32));
        assert_eq!(base32("00V"), Some(31));
        assert_eq!(base32("W"), None);
    }
}
