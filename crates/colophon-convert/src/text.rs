//! Text decoding, language tags and small string helpers.

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

/// Decodes text of unknown encoding: UTF-8 or UTF-16 by BOM, UTF-16 when the
/// bytes look like it, UTF-8 when they are valid UTF-8, else Windows-1252.
pub(crate) fn decode(bytes: &[u8]) -> String {
    if let Some((encoding, bom)) = Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[bom..]).0.into_owned();
    }
    // Before UTF-8: UTF-16 text is valid UTF-8 too, full of NULs.
    if let Some(encoding) = sniff_utf16(bytes) {
        return encoding.decode_without_bom_handling(bytes).0.into_owned();
    }
    if let Some(text) = UTF_8.decode_without_bom_handling_and_without_replacement(bytes) {
        return text.into_owned();
    }
    WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned()
}

/// Decodes with a declared encoding label (`windows-1251`, `koi8-r`…). A BOM
/// wins; an unknown label falls back to [`decode`].
pub(crate) fn decode_as(bytes: &[u8], label: Option<&str>) -> String {
    if Encoding::for_bom(bytes).is_some() {
        return decode(bytes);
    }
    match label.and_then(|l| Encoding::for_label(l.trim().as_bytes())) {
        // A declared UTF-16 without BOM is almost always wrong (the file was
        // re-saved); a declared UTF-8 that isn't valid is Windows-1252 text.
        Some(e) if e == UTF_8 || e == UTF_16LE || e == UTF_16BE => decode(bytes),
        Some(encoding) => encoding.decode_without_bom_handling(bytes).0.into_owned(),
        None => decode(bytes),
    }
}

/// UTF-16 without BOM: many zero bytes, all on the same side of each pair.
fn sniff_utf16(bytes: &[u8]) -> Option<&'static Encoding> {
    let sample = &bytes[..bytes.len().min(4096) & !1];
    if sample.len() < 8 {
        return None;
    }
    let pairs = sample.len() / 2;
    let even = sample.iter().step_by(2).filter(|&&b| b == 0).count();
    let odd = sample.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    if odd * 10 > pairs * 4 && even * 20 < pairs {
        Some(UTF_16LE)
    } else if even * 10 > pairs * 4 && odd * 20 < pairs {
        Some(UTF_16BE)
    } else {
        None
    }
}

/// The value of `encoding="…"` in an XML declaration.
pub(crate) fn xml_declared_encoding(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(200)];
    if !head.starts_with(b"<?xml") {
        return None;
    }
    let end = head.windows(2).position(|w| w == b"?>")?;
    let decl = std::str::from_utf8(&head[..end]).ok()?;
    let rest = &decl[decl.find("encoding")? + "encoding".len()..];
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    Some(value[..value.find(quote)?].to_string())
}

/// A tidy title from a file name: no extension, separators as spaces.
pub(crate) fn title_from_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut stem = base;
    // One extension, two for `.fb2.zip` and the like.
    for round in 0..2 {
        if let Some((s, ext)) = stem.rsplit_once('.')
            && !s.is_empty()
            && (1..=8).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && (round == 0 || matches!(ext.to_ascii_lowercase().as_str(), "fb2" | "txt" | "html" | "htm"))
        {
            stem = s;
        }
    }
    let title = stem.replace(['_', '+'], " ");
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() { "Untitled".into() } else { title }
}

/// A language tag as declared, if it looks like BCP 47 (`es`, `en-US`, `pt_BR`).
pub(crate) fn language_tag(value: &str) -> Option<String> {
    let value = value.trim().replace('_', "-");
    let mut parts = value.split('-');
    let primary = parts.next()?;
    let primary_ok = (2..=3).contains(&primary.len()) && primary.chars().all(|c| c.is_ascii_alphabetic());
    let rest_ok = parts.all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()));
    let lower = primary.to_ascii_lowercase();
    (primary_ok && rest_ok && !matches!(lower.as_str(), "und" | "mul" | "zxx")).then_some(value)
}

/// Detects the language of a text sample: an ISO 639-1 code when there is
/// one, otherwise ISO 639-3.
pub(crate) fn detect_language(sample: &str) -> Option<String> {
    let info = whatlang::detect(sample)?;
    let iso3 = info.lang().code();
    Some(iso639_1(iso3).unwrap_or(iso3).to_string())
}

fn iso639_1(iso3: &str) -> Option<&'static str> {
    Some(match iso3 {
        "spa" => "es",
        "eng" => "en",
        "por" => "pt",
        "fra" => "fr",
        "deu" => "de",
        "ita" => "it",
        "cat" => "ca",
        "nld" => "nl",
        "lat" => "la",
        "rus" => "ru",
        "ukr" => "uk",
        "bel" => "be",
        "bul" => "bg",
        "srp" => "sr",
        "hrv" => "hr",
        "slv" => "sl",
        "pol" => "pl",
        "ces" => "cs",
        "slk" => "sk",
        "hun" => "hu",
        "ron" => "ro",
        "swe" => "sv",
        "dan" => "da",
        "nob" => "nb",
        "fin" => "fi",
        "est" => "et",
        "lit" => "lt",
        "lav" => "lv",
        "tur" => "tr",
        "ell" => "el",
        "heb" => "he",
        "ara" => "ar",
        "pes" => "fa",
        "hin" => "hi",
        "jpn" => "ja",
        "kor" => "ko",
        "cmn" => "zh",
        "vie" => "vi",
        "ind" => "id",
        "epo" => "eo",
        _ => return None,
    })
}

/// Percent-decodes `%XX` sequences (as UTF-8), leaving malformed ones as they are.
pub(crate) fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Current UTC time as `CCYY-MM-DDThh:mm:ssZ`, for `dcterms:modified`.
pub(crate) fn utc_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (y, m, d) = civil_from_days(days as i64);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Days since 1970-01-01 → (year, month, day), proleptic Gregorian.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_by_bom_and_fallback() {
        assert_eq!(decode(b"\xEF\xBB\xBFhola"), "hola");
        assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
        assert_eq!(decode("¿Qué?".as_bytes()), "¿Qué?");
        assert_eq!(decode(b"caf\xE9 \x93ok\x94"), "café \u{201C}ok\u{201D}");
        let utf16: Vec<u8> = "plain text here".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&utf16), "plain text here");
    }

    #[test]
    fn decodes_declared_encodings() {
        assert_eq!(decode_as(b"\xcf\xf0\xe8\xe2\xe5\xf2", Some("windows-1251")), "Привет");
        assert_eq!(
            xml_declared_encoding(b"<?xml version=\"1.0\" encoding='windows-1251'?><a/>").unwrap(),
            "windows-1251"
        );
        assert_eq!(xml_declared_encoding(b"<a/>"), None);
    }

    #[test]
    fn titles_from_file_names() {
        assert_eq!(title_from_name("/books/El_Quijote.fb2.zip"), "El Quijote");
        assert_eq!(title_from_name("notes.v2.md"), "notes.v2");
        assert_eq!(title_from_name(".txt"), ".txt");
    }

    #[test]
    fn language_tags() {
        assert_eq!(language_tag("en_US").as_deref(), Some("en-US"));
        assert_eq!(language_tag("und"), None);
        assert_eq!(language_tag("Spanish"), None);
    }

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_801), (2026, 12, 14));
        assert_eq!(utc_now().len(), 20);
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("caf%C3%A9%20x%2"), "café x%2");
    }
}
