//! PDF text strings (titles, outline entries, page label prefixes).

/// Decodes a PDF text string: UTF-16BE or UTF-8 with a byte order mark,
/// otherwise PDFDocEncoding. Control characters become spaces and the
/// result is trimmed.
pub(crate) fn decode_text(bytes: &[u8]) -> String {
    let raw = if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        utf16(rest, u16::from_be_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        // Not allowed by the spec, but some writers do it.
        utf16(rest, u16::from_le_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else {
        bytes.iter().filter_map(|&b| pdf_doc_char(b)).collect()
    };
    let cleaned: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    cleaned.trim().to_string()
}

/// Han, kana and full-width forms: scripts written without spaces.
pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3000}'..='\u{30FF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FF00}'..='\u{FFEF}'
        | '\u{20000}'..='\u{3FFFF}')
}

fn utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let (pairs, _) = bytes.as_chunks::<2>();
    let mut in_escape = false;
    for &pair in pairs {
        let unit = read(pair);
        // ESC ... ESC marks a language tag, not text.
        if unit == 0x001B {
            in_escape = !in_escape;
            continue;
        }
        if !in_escape {
            units.push(unit);
        }
    }
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// One PDFDocEncoding byte (PDF 32000 Annex D).
fn pdf_doc_char(b: u8) -> Option<char> {
    let c = match b {
        0x18 => '\u{02D8}',
        0x19 => '\u{02C7}',
        0x1A => '\u{02C6}',
        0x1B => '\u{02D9}',
        0x1C => '\u{02DD}',
        0x1D => '\u{02DB}',
        0x1E => '\u{02DA}',
        0x1F => '\u{02DC}',
        0x80 => '\u{2022}',
        0x81 => '\u{2020}',
        0x82 => '\u{2021}',
        0x83 => '\u{2026}',
        0x84 => '\u{2014}',
        0x85 => '\u{2013}',
        0x86 => '\u{0192}',
        0x87 => '\u{2044}',
        0x88 => '\u{2039}',
        0x89 => '\u{203A}',
        0x8A => '\u{2212}',
        0x8B => '\u{2030}',
        0x8C => '\u{201E}',
        0x8D => '\u{201C}',
        0x8E => '\u{201D}',
        0x8F => '\u{2018}',
        0x90 => '\u{2019}',
        0x91 => '\u{201A}',
        0x92 => '\u{2122}',
        0x93 => '\u{FB01}',
        0x94 => '\u{FB02}',
        0x95 => '\u{0141}',
        0x96 => '\u{0152}',
        0x97 => '\u{0160}',
        0x98 => '\u{0178}',
        0x99 => '\u{017D}',
        0x9A => '\u{0131}',
        0x9B => '\u{0142}',
        0x9C => '\u{0153}',
        0x9D => '\u{0161}',
        0x9E => '\u{017E}',
        0x9F | 0xAD => return None,
        0xA0 => '\u{20AC}',
        _ => char::from(b),
    };
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::decode_text;

    #[test]
    fn decodes_the_three_encodings() {
        assert_eq!(decode_text(b"Plain \x93le\x84x"), "Plain \u{FB01}le\u{2014}x");
        assert_eq!(
            decode_text(&[0xFE, 0xFF, 0x00, 0x41, 0x00, 0xF1, 0xD8, 0x3D, 0xDE, 0x00]),
            "A\u{F1}\u{1F600}"
        );
        assert_eq!(decode_text("\u{FEFF}caf\u{E9}".as_bytes()), "caf\u{E9}");
        assert_eq!(decode_text(b"  line\nbreak\r"), "line break");
    }

    #[test]
    fn skips_language_tags() {
        let bytes = [0xFE, 0xFF, 0x00, 0x1B, 0x00, 0x65, 0x00, 0x6E, 0x00, 0x1B, 0x00, 0x48, 0x00, 0x69];
        assert_eq!(decode_text(&bytes), "Hi");
    }
}
