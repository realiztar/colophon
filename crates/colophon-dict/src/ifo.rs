//! The `.ifo` file: a StarDict dictionary's name and layout.

use crate::error::{Error, Result};

/// What a dictionary's `.ifo` says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DictInfo {
    /// `bookname`: the dictionary's display name.
    pub name: String,
    pub version: String,
    /// `wordcount`: entries in the `.idx`.
    pub word_count: u64,
    /// `synwordcount`: entries in the `.syn`, if any.
    pub syn_word_count: u64,
    /// 32 or 64: the width of offsets in the `.idx` (64 only in version 3.0.0).
    pub idx_offset_bits: u8,
    /// `sametypesequence`: the field types of every entry, when they are all alike.
    pub same_type_sequence: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    /// `lang`: not in the format, but some dictionaries carry it ("en-es").
    pub lang: Option<String>,
}

const MAGIC: &str = "StarDict's dict ifo file";

impl DictInfo {
    pub fn parse(text: &str) -> Result<DictInfo> {
        let text = text.trim_start_matches('\u{feff}');
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some(MAGIC) {
            return Err(Error::Invalid("not a StarDict .ifo file".into()));
        }
        let mut info = DictInfo { idx_offset_bits: 32, ..DictInfo::default() };
        for line in lines {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let text = || (!value.is_empty()).then(|| value.to_owned());
            match key.trim() {
                "bookname" => info.name = value.to_owned(),
                "version" => info.version = value.to_owned(),
                "wordcount" => info.word_count = value.parse().unwrap_or(0),
                "synwordcount" => info.syn_word_count = value.parse().unwrap_or(0),
                "idxoffsetbits" => info.idx_offset_bits = if value == "64" { 64 } else { 32 },
                "sametypesequence" => info.same_type_sequence = text(),
                "author" => info.author = text(),
                "description" => info.description = text(),
                "lang" => info.lang = text(),
                _ => {}
            }
        }
        if info.version != "3.0.0" {
            info.idx_offset_bits = 32;
        }
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ifo() {
        let ifo = "\u{feff}StarDict's dict ifo file\nversion=3.0.0\nbookname=Test Dict\nwordcount=3\n\
                   synwordcount=1\nidxoffsetbits=64\nsametypesequence=m\ndescription=A<br>test\n";
        let info = DictInfo::parse(ifo).unwrap();
        assert_eq!(info.name, "Test Dict");
        assert_eq!((info.word_count, info.syn_word_count, info.idx_offset_bits), (3, 1, 64));
        assert_eq!(info.same_type_sequence.as_deref(), Some("m"));
        assert_eq!(info.description.as_deref(), Some("A<br>test"));
        let old = DictInfo::parse("StarDict's dict ifo file\nversion=2.4.2\nidxoffsetbits=64\n").unwrap();
        assert_eq!(old.idx_offset_bits, 32);
        assert!(DictInfo::parse("something else").is_err());
    }
}
