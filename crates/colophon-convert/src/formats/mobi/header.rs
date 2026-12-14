//! The Palm database a MOBI file is, and the headers in its first record
//! (PalmDOC, MOBI and EXTH).

use crate::{Error, Result};

/// Index value meaning "none".
const NULL: u32 = 0xFFFF_FFFF;

pub(super) fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

pub(super) fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

pub(super) fn bad(message: impl Into<String>) -> Error {
    Error::unreadable("MOBI", message)
}

/// The records of a Palm database.
#[derive(Debug)]
pub(super) struct PalmDb<'a> {
    pub name: String,
    /// Type and creator, e.g. `BOOKMOBI` or `TEXtREAd`.
    pub kind: [u8; 8],
    records: Vec<&'a [u8]>,
}

impl<'a> PalmDb<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let count = usize::from(u16_at(bytes, 76).ok_or_else(|| bad("the file is too short"))?);
        let kind: [u8; 8] = bytes[60..68].try_into().map_err(|_| bad("the file is too short"))?;
        let name_end = bytes[..32].iter().position(|&b| b == 0).unwrap_or(32);
        let name = String::from_utf8_lossy(&bytes[..name_end]).trim().to_string();
        let offsets: Vec<usize> =
            (0..count).map_while(|i| u32_at(bytes, 78 + i * 8).map(|o| o as usize)).collect();
        if offsets.len() < count || count == 0 {
            return Err(bad("the record list is damaged"));
        }
        let records = offsets
            .iter()
            .enumerate()
            .map(|(i, &start)| {
                let end = offsets.get(i + 1).copied().unwrap_or(bytes.len()).min(bytes.len());
                bytes.get(start..end).unwrap_or_default()
            })
            .collect();
        Ok(Self { name, kind, records })
    }

    /// Record `index`; empty when missing.
    pub fn record(&self, index: usize) -> &'a [u8] {
        self.records.get(index).copied().unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }
}

/// What record 0 (or the first record of a KF8 section) says.
#[derive(Debug)]
pub(super) struct Header<'a> {
    /// 1: none, 2: PalmDOC, 17480: HUFF/CDIC.
    pub compression: u16,
    pub text_length: usize,
    pub text_records: usize,
    pub encryption: u16,
    pub utf8: bool,
    pub version: u32,
    pub full_name: Option<String>,
    pub locale: u32,
    pub first_image: Option<usize>,
    /// First HUFF record and the number of HUFF and CDIC records.
    pub huffman: Option<(usize, usize)>,
    pub extra_flags: u16,
    pub ncx: Option<usize>,
    pub fdst: Option<usize>,
    pub fragments: Option<usize>,
    pub skeletons: Option<usize>,
    pub exth: Exth<'a>,
}

impl<'a> Header<'a> {
    /// Reads a header record. Record numbers in it are made absolute by
    /// adding `base`, the index of the header record.
    pub fn parse(record: &'a [u8], base: usize, palmdoc_only: bool) -> Result<Self> {
        let short = || bad("the book header is damaged");
        let compression = u16_at(record, 0).ok_or_else(short)?;
        let text_length = u32_at(record, 4).ok_or_else(short)? as usize;
        let text_records = usize::from(u16_at(record, 8).ok_or_else(short)?);
        let encryption = u16_at(record, 12).ok_or_else(short)?;
        let mut header = Header {
            compression,
            text_length,
            text_records,
            encryption,
            utf8: false,
            version: 0,
            full_name: None,
            locale: 0,
            first_image: None,
            huffman: None,
            extra_flags: 0,
            ncx: None,
            fdst: None,
            fragments: None,
            skeletons: None,
            exth: Exth::default(),
        };
        if palmdoc_only || record.get(16..20) != Some(b"MOBI") {
            return Ok(header);
        }
        let length = u32_at(record, 20).ok_or_else(short)? as usize;
        // A field is there when the header reaches past it.
        let field = |at: usize| (16 + length >= at + 4).then(|| u32_at(record, at)).flatten();
        let index = |at: usize| field(at).filter(|&v| v != NULL && v != 0).map(|v| base + v as usize);

        header.utf8 = field(28) == Some(65001);
        header.version = field(36).unwrap_or(0);
        if let (Some(offset), Some(len)) = (field(84), field(88)) {
            let (offset, len) = (offset as usize, len as usize);
            if let Some(raw) = record.get(offset..offset.saturating_add(len)) {
                header.full_name = Some(decode(raw, header.utf8)).filter(|n| !n.trim().is_empty());
            }
        }
        header.locale = field(92).unwrap_or(0);
        header.first_image = field(108).filter(|&v| v != NULL).map(|v| v as usize);
        if compression == HUFFMAN {
            let (Some(first), Some(count)) = (field(112), field(116)) else {
                return Err(bad("the Huffman tables are missing"));
            };
            header.huffman = Some((base + first as usize, count as usize));
        }
        if (0xE4..=500).contains(&length) {
            header.extra_flags = u16_at(record, 0xF2).unwrap_or(0);
        }
        header.ncx = index(0xF4);
        if header.version >= 8 {
            // A table with one flow or none can hold anything.
            header.fdst = index(0xC0).filter(|_| field(0xC4).is_some_and(|n| n > 1));
            header.fragments = index(0xF8);
            header.skeletons = index(0xFC);
        }
        if field(128).is_some_and(|flags| flags & 0x40 != 0) {
            header.exth = Exth::parse(record.get(16 + length..).unwrap_or_default(), header.utf8);
        }
        Ok(header)
    }
}

pub(super) const HUFFMAN: u16 = 17480;

/// Text in the book's encoding.
pub(super) fn decode(raw: &[u8], utf8: bool) -> String {
    let raw = &raw[..raw.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1)];
    if utf8 {
        String::from_utf8_lossy(raw).into_owned()
    } else {
        encoding_rs::WINDOWS_1252.decode_without_bom_handling(raw).0.into_owned()
    }
}

/// Extended metadata records: (type, data).
#[derive(Debug, Default)]
pub(super) struct Exth<'a> {
    records: Vec<(u32, &'a [u8])>,
    utf8: bool,
}

impl<'a> Exth<'a> {
    fn parse(data: &'a [u8], utf8: bool) -> Self {
        let mut records = Vec::new();
        if data.starts_with(b"EXTH") {
            let count = u32_at(data, 8).unwrap_or(0);
            let mut at = 12;
            for _ in 0..count {
                let (Some(kind), Some(len)) = (u32_at(data, at), u32_at(data, at + 4)) else { break };
                let len = len as usize;
                let Some(value) = data.get(at + 8..at + len.max(8)) else { break };
                records.push((kind, value));
                at += len.max(8);
            }
        }
        Self { records, utf8 }
    }

    pub fn strings(&self, kind: u32) -> impl Iterator<Item = String> + '_ {
        self.records
            .iter()
            .filter(move |(k, _)| *k == kind)
            .map(|(_, v)| decode(v, self.utf8).trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn string(&self, kind: u32) -> Option<String> {
        self.strings(kind).next()
    }

    pub fn number(&self, kind: u32) -> Option<u32> {
        let (_, value) = self.records.iter().find(|(k, _)| *k == kind)?;
        u32_at(value, 0).filter(|&v| v != NULL)
    }
}

/// Exth record types.
pub(super) mod exth {
    pub const AUTHOR: u32 = 100;
    pub const PUBLISHER: u32 = 101;
    pub const DESCRIPTION: u32 = 103;
    pub const DATE: u32 = 106;
    pub const KF8_BOUNDARY: u32 = 121;
    pub const COVER: u32 = 201;
    pub const KF8_COVER: u32 = 129;
    pub const TITLE: u32 = 503;
    pub const LANGUAGE: u32 = 524;
}

/// ISO 639-1 code of a Windows locale id (its primary language).
pub(super) fn locale_language(locale: u32) -> Option<&'static str> {
    Some(match locale & 0xFF {
        0x01 => "ar",
        0x02 => "bg",
        0x03 => "ca",
        0x04 => "zh",
        0x05 => "cs",
        0x06 => "da",
        0x07 => "de",
        0x08 => "el",
        0x09 => "en",
        0x0A => "es",
        0x0B => "fi",
        0x0C => "fr",
        0x0D => "he",
        0x0E => "hu",
        0x0F => "is",
        0x10 => "it",
        0x11 => "ja",
        0x12 => "ko",
        0x13 => "nl",
        0x14 => "nb",
        0x15 => "pl",
        0x16 => "pt",
        0x18 => "ro",
        0x19 => "ru",
        0x1A => "hr",
        0x1B => "sk",
        0x1D => "sv",
        0x1E => "th",
        0x1F => "tr",
        0x21 => "id",
        0x22 => "uk",
        0x24 => "sl",
        0x25 => "et",
        0x26 => "lv",
        0x27 => "lt",
        0x29 => "fa",
        0x2A => "vi",
        0x2D => "eu",
        0x36 => "af",
        0x39 => "hi",
        0x3E => "ms",
        0x56 => "gl",
        _ => return None,
    })
}
