//! Book language, from the metadata or detected from the text.
//!
//! The language picks hyphenation patterns, the dictionary and the search
//! normalization rules, so a wrong one is visible. Many EPUBs declare none, or
//! a wrong one (a template's `en` in a Spanish book), so the app can compare
//! the declared language with the detected one.

use crate::book::Book;

/// Result of detecting a text's language.
#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    /// ISO 639-1 code when there is one (`es`), otherwise ISO 639-3.
    pub code: String,
    /// 0.0–1.0, from `whatlang`.
    pub confidence: f64,
    pub reliable: bool,
}

/// Lowercase primary subtag of a BCP 47 tag (`es-AR` → `es`), or `None` for
/// an empty or undetermined (`und`) tag.
pub fn primary_subtag(tag: &str) -> Option<String> {
    let primary = tag.trim().split(['-', '_']).next()?.to_ascii_lowercase();
    let valid = (2..=3).contains(&primary.len()) && primary.chars().all(|c| c.is_ascii_lowercase());
    (valid && primary != "und" && primary != "mul" && primary != "zxx").then_some(primary)
}

/// Detects the language of `text`.
pub fn detect(text: &str) -> Option<Detection> {
    let info = whatlang::detect(text)?;
    let iso3 = info.lang().code();
    Some(Detection {
        code: iso639_1(iso3).unwrap_or(iso3).to_string(),
        confidence: info.confidence(),
        reliable: info.is_reliable(),
    })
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
        "pol" => "pl",
        "ces" => "cs",
        "slk" => "sk",
        "hun" => "hu",
        "ron" => "ro",
        "swe" => "sv",
        "dan" => "da",
        "nob" => "nb",
        "fin" => "fi",
        "tur" => "tr",
        "ell" => "el",
        "heb" => "he",
        "ara" => "ar",
        "jpn" => "ja",
        "kor" => "ko",
        "cmn" => "zh",
        "epo" => "eo",
        _ => return None,
    })
}

/// Characters of text sampled for detection: plenty for `whatlang`, cheap to extract.
const SAMPLE_CHARS: usize = 4000;

impl Book {
    /// The book's primary language.
    ///
    /// A single declared language is trusted. With several, the detected one is
    /// picked among them (Project Gutenberg declares `en, es` for some Spanish
    /// books). With none, the detected one is used.
    pub fn language(&self) -> Option<String> {
        let mut declared: Vec<String> = Vec::new();
        for code in self.metadata().languages.iter().filter_map(|tag| primary_subtag(tag)) {
            if !declared.contains(&code) {
                declared.push(code);
            }
        }
        match declared.as_slice() {
            [only] => Some(only.clone()),
            [first, ..] => {
                let detected = self.detect_language().map(|d| d.code);
                Some(detected.filter(|d| declared.contains(d)).unwrap_or_else(|| first.clone()))
            }
            [] => self.detect_language().map(|d| d.code),
        }
    }

    /// Detects the language from documents around the middle of the reading
    /// order, which skips front matter and boilerplate in other languages (e.g.
    /// Project Gutenberg's English license in a Spanish book).
    pub fn detect_language(&self) -> Option<Detection> {
        let linear: Vec<usize> = self.spine().iter().filter(|s| s.linear).map(|s| s.index).collect();
        let middle = linear.len() / 2;
        let mut order: Vec<(usize, usize)> =
            linear.iter().enumerate().map(|(pos, &index)| (pos.abs_diff(middle), index)).collect();
        order.sort_unstable();

        let mut sample = String::new();
        for (_, index) in order {
            if sample.chars().count() >= SAMPLE_CHARS {
                break;
            }
            if let Ok(text) = self.text(index) {
                sample.extend(text.chars().take(SAMPLE_CHARS));
                sample.push('\n');
            }
        }
        detect(&sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_language_tags() {
        assert_eq!(primary_subtag("es-AR").as_deref(), Some("es"));
        assert_eq!(primary_subtag(" EN_us ").as_deref(), Some("en"));
        assert_eq!(primary_subtag("und"), None);
        assert_eq!(primary_subtag(""), None);
        assert_eq!(primary_subtag("español"), None);
    }

    #[test]
    fn detects_spanish_and_english() {
        let es = detect("En un lugar de la Mancha, de cuyo nombre no quiero acordarme, no ha mucho tiempo que vivía un hidalgo de los de lanza en astillero.").unwrap();
        assert_eq!(es.code, "es");
        let en = detect("It is a truth universally acknowledged, that a single man in possession of a good fortune, must be in want of a wife.").unwrap();
        assert_eq!(en.code, "en");
    }
}
