//! Text for speech: sentences with their byte ranges, words, the language
//! of a text, and UTF-16 offsets (Java's, Windows') back to UTF-8.

use std::ops::Range;

/// Sentences longer than this many bytes are cut at a clause or a space.
const MAX_SENTENCE: usize = 1000;

/// Abbreviations, lowercase, that a period after does not end a sentence
/// (English and Spanish). Single letters (initials, "p. ej.") and words with
/// inner periods ("e.g.", "EE.UU.") are abbreviations too.
const ABBREVIATIONS: &[&str] = &[
    // English
    "mr", "mrs", "ms", "messrs", "dr", "prof", "sr", "jr", "st", "mt", "ft", "vs", "fig", "figs", "no", "nos",
    "vol", "vols", "ch", "chap", "sec", "pp", "ed", "eds", "approx", "dept", "est", "gen", "gov", "lt",
    "col", "capt", "sgt", "rev", "hon", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept",
    "oct", "nov", "dec", "inc", "ltd", "co", "corp", "cf", "al", "ave", "blvd", // Spanish
    "sra", "srta", "sres", "srs", "dra", "dña", "ud", "uds", "vd", "vds", "lic", "ing", "arq", "profa",
    "pág", "págs", "cap", "caps", "núm", "art", "arts", "ej", "tel", "aprox", "av", "avda", "cía", "dto",
    "admón", "apdo", "gral", "excmo", "excma", "ilmo", "ilma", "sto", "sta", "fr", "pbro", "mons", "ss",
    "cfr", "op", "cit", "ibíd", "íd", "atte", "dpto", "depto", "máx", "mín", "nº", "n.º", "ee", "uu", "aa",
    "vv",
];

/// The text's sentences: the byte range of each (without surrounding
/// spaces) and its text, with line breaks and tabs as spaces. The text has
/// the range's length, so offsets in it map straight back to `text`.
///
/// A sentence ends at `.`, `!`, `?` or `…` (with any closing quotes or
/// brackets) followed by a space and something that is not lowercase, unless
/// the period follows an abbreviation; and at a blank line.
pub fn sentences(text: &str) -> Vec<(Range<usize>, String)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let byte_at = |i: usize| chars.get(i).map_or(text.len(), |c| c.0);
    let mut ranges = Vec::new();
    let mut start: Option<usize> = None;
    let mut i = 0;
    while i < chars.len() {
        let (pos, c) = chars[i];
        if start.is_none() {
            if !c.is_whitespace() {
                start = Some(pos);
            }
            i += 1;
            continue;
        }
        if c == '\n' {
            // A blank line ends a paragraph.
            let mut j = i + 1;
            while j < chars.len() && chars[j].1.is_whitespace() && chars[j].1 != '\n' {
                j += 1;
            }
            if j < chars.len() && chars[j].1 == '\n' {
                ranges.push(start.take().unwrap_or(pos)..pos);
                i = j;
                continue;
            }
        }
        if is_terminal(c) {
            let mut j = i + 1;
            while j < chars.len() && is_terminal(chars[j].1) {
                j += 1;
            }
            let ellipsis = c == '…' || j - i >= 3;
            let last_terminal = chars[j - 1].1;
            while j < chars.len() && is_closer(chars[j].1) {
                j += 1;
            }
            if j == chars.len() || chars[j].1.is_whitespace() {
                let mut k = j;
                while k < chars.len() && chars[k].1.is_whitespace() {
                    k += 1;
                }
                let next = next_letter(&chars, k);
                let ends = match next {
                    None => true,
                    Some(next) if next.is_lowercase() => false,
                    Some(_) if c == '.' && !ellipsis && last_terminal == '.' => {
                        !is_abbreviation(&text[start.unwrap_or(0)..pos])
                    }
                    Some(_) => true,
                };
                if ends {
                    ranges.push(start.take().unwrap_or(pos)..byte_at(j));
                    i = k;
                    continue;
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    if let Some(start) = start {
        ranges.push(start..text.len());
    }
    ranges
        .into_iter()
        .flat_map(|range| split_long(text, trim(text, range)))
        .filter(|range| !range.is_empty())
        .map(|range| {
            let sentence = text[range.clone()].replace(['\n', '\r', '\t'], " ");
            (range, sentence)
        })
        .collect()
}

fn is_terminal(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…' | '‼' | '⁇' | '⁈' | '⁉' | '。' | '！' | '？')
}

fn is_closer(c: char) -> bool {
    matches!(c, '"' | '\'' | '”' | '’' | '»' | '›' | ')' | ']' | '}')
}

/// The first character from `k` on that tells how the next words start:
/// after a dash ("—dijo"), the letter after it.
fn next_letter(chars: &[(usize, char)], k: usize) -> Option<char> {
    let c = chars.get(k)?.1;
    if matches!(c, '—' | '–' | '-')
        && let Some(&(_, after)) = chars.get(k + 1)
        && after.is_alphabetic()
    {
        return Some(after);
    }
    Some(c)
}

/// Whether the sentence so far ends with an abbreviation (its period
/// excluded).
fn is_abbreviation(before: &str) -> bool {
    let token: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '.' || *c == 'º')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let token = token.trim_start_matches('.').to_lowercase();
    if token.is_empty() {
        return false;
    }
    let letters = token.chars().filter(|c| c.is_alphabetic()).count();
    (letters == 1 && token.chars().count() == 1)
        || token.contains('.')
        || ABBREVIATIONS.contains(&token.as_str())
}

fn trim(text: &str, range: Range<usize>) -> Range<usize> {
    let slice = &text[range.clone()];
    let start = range.start + (slice.len() - slice.trim_start().len());
    let end = range.start + slice.trim_end().len();
    start..end.max(start)
}

/// Cuts a range longer than [`MAX_SENTENCE`] at the last clause mark or
/// space before the limit.
fn split_long(text: &str, range: Range<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut rest = range;
    while rest.len() > MAX_SENTENCE {
        let mut limit = rest.start + MAX_SENTENCE;
        while !text.is_char_boundary(limit) {
            limit -= 1;
        }
        let window = &text[rest.start..limit];
        let cut = window
            .rfind(['；', ';', ':', ','])
            .map(|i| i + window[i..].chars().next().map_or(1, char::len_utf8))
            .or_else(|| window.rfind(char::is_whitespace))
            .filter(|&i| i > 0)
            .map_or(limit, |i| rest.start + i);
        out.push(trim(text, rest.start..cut));
        rest = trim(text, cut..rest.end);
    }
    out.push(rest);
    out
}

/// The words of `text` as byte ranges: letters and digits, with the
/// apostrophes, hyphens and periods inside them ("don't", "well-known",
/// "3.5").
pub fn words(text: &str) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let is_word = |c: char| c.is_alphanumeric() || ('\u{300}'..='\u{36f}').contains(&c);
    let mut out = Vec::new();
    let mut start = None;
    for (i, &(pos, c)) in chars.iter().enumerate() {
        let joiner = matches!(c, '\'' | '’' | '-' | '‐' | '.' | ',')
            && start.is_some()
            && chars.get(i + 1).is_some_and(|n| is_word(n.1))
            && ((c != ',' && c != '.')
                || (chars[i - 1].1.is_ascii_digit() && chars[i + 1].1.is_ascii_digit()));
        if is_word(c) || joiner {
            start.get_or_insert(pos);
        } else if let Some(s) = start.take() {
            out.push(s..pos);
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

/// whatlang's languages, ISO 639-3 to 639-1.
const LANGUAGES: &[(&str, &str)] = &[
    ("afr", "af"),
    ("aka", "ak"),
    ("amh", "am"),
    ("ara", "ar"),
    ("aze", "az"),
    ("bel", "be"),
    ("ben", "bn"),
    ("bul", "bg"),
    ("cat", "ca"),
    ("ces", "cs"),
    ("cmn", "zh"),
    ("cym", "cy"),
    ("dan", "da"),
    ("deu", "de"),
    ("ell", "el"),
    ("eng", "en"),
    ("epo", "eo"),
    ("est", "et"),
    ("fin", "fi"),
    ("fra", "fr"),
    ("guj", "gu"),
    ("heb", "he"),
    ("hin", "hi"),
    ("hrv", "hr"),
    ("hun", "hu"),
    ("hye", "hy"),
    ("ind", "id"),
    ("ita", "it"),
    ("jav", "jv"),
    ("jpn", "ja"),
    ("kan", "kn"),
    ("kat", "ka"),
    ("khm", "km"),
    ("kor", "ko"),
    ("lat", "la"),
    ("lav", "lv"),
    ("lit", "lt"),
    ("mal", "ml"),
    ("mar", "mr"),
    ("mkd", "mk"),
    ("mya", "my"),
    ("nep", "ne"),
    ("nld", "nl"),
    ("nob", "nb"),
    ("ori", "or"),
    ("pan", "pa"),
    ("pes", "fa"),
    ("pol", "pl"),
    ("por", "pt"),
    ("ron", "ro"),
    ("rus", "ru"),
    ("sin", "si"),
    ("slk", "sk"),
    ("slv", "sl"),
    ("sna", "sn"),
    ("spa", "es"),
    ("srp", "sr"),
    ("swe", "sv"),
    ("tam", "ta"),
    ("tel", "te"),
    ("tgl", "tl"),
    ("tha", "th"),
    ("tuk", "tk"),
    ("tur", "tr"),
    ("ukr", "uk"),
    ("urd", "ur"),
    ("uzb", "uz"),
    ("vie", "vi"),
    ("yid", "yi"),
    ("zul", "zu"),
];

fn iso639_1(lang: whatlang::Lang) -> Option<&'static str> {
    let code = lang.code();
    LANGUAGES.iter().find(|(three, _)| *three == code).map(|(_, two)| *two)
}

/// The language of `text` as an ISO 639-1 code ("es"), when it is clear
/// enough; pure Rust (whatlang). A sentence or two is usually enough.
pub fn detect_language(text: &str) -> Option<String> {
    let info = whatlang::detect(text)?;
    info.is_reliable().then(|| iso639_1(info.lang())).flatten().map(str::to_string)
}

/// Like [`detect_language`], choosing only among `languages` (ISO 639-1
/// codes, such as the reader's): more reliable with short texts.
pub fn detect_language_among(text: &str, languages: &[&str]) -> Option<String> {
    let allowed: Vec<whatlang::Lang> = languages
        .iter()
        .filter_map(|code| {
            let code = primary(code);
            LANGUAGES
                .iter()
                .find(|(_, two)| *two == code)
                .and_then(|(three, _)| whatlang::Lang::from_code(*three))
        })
        .collect();
    if allowed.is_empty() {
        return None;
    }
    if allowed.len() == 1 {
        return iso639_1(allowed[0]).map(str::to_string);
    }
    let info = whatlang::Detector::with_allowlist(allowed).detect(text)?;
    (info.confidence() > 0.2).then(|| iso639_1(info.lang())).flatten().map(str::to_string)
}

/// The primary subtag of a language tag, lowercase ("es-ES", "es_MX": "es").
pub(crate) fn primary(tag: &str) -> String {
    tag.trim().split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase()
}

/// The UTF-8 byte range in `text` of a UTF-16 code-unit range (Java's and
/// Windows' string offsets); `None` past the end.
pub fn utf16_range_to_utf8(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let mut units = 0;
    let mut start = None;
    for (byte, c) in text.char_indices() {
        if start.is_none() && units >= range.start {
            start = Some(byte);
        }
        if units >= range.end {
            return Some(start.unwrap_or(byte)..byte);
        }
        units += c.len_utf16();
    }
    if units >= range.end {
        let start = start.unwrap_or(text.len());
        return Some(start..text.len());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str) -> Vec<String> {
        sentences(text).into_iter().map(|(_, s)| s).collect()
    }

    #[test]
    fn splits_english() {
        let text = "Mr. Smith went to Washington. He met Dr. Jones at 5 p.m. on Jan. 3. \"Is it true?\" she asked. \
                    It was! J. R. R. Tolkien wrote it, e.g. in 1937... Then nothing.";
        assert_eq!(
            texts(text),
            [
                "Mr. Smith went to Washington.",
                "He met Dr. Jones at 5 p.m. on Jan. 3.",
                "\"Is it true?\" she asked.",
                "It was!",
                "J. R. R. Tolkien wrote it, e.g. in 1937...",
                "Then nothing.",
            ]
        );
    }

    #[test]
    fn splits_spanish() {
        let text = "El Sr. García llegó tarde, p. ej. a las 3.30 h. Lo dijo la Dra. Pérez.\n\
                    —¿Vienes? —preguntó Ud. con calma. ¡Claro! Vivía en EE. UU. desde 1990. Fin";
        assert_eq!(
            texts(text),
            [
                "El Sr. García llegó tarde, p. ej. a las 3.30 h. Lo dijo la Dra. Pérez.",
                "—¿Vienes? —preguntó Ud. con calma.",
                "¡Claro!",
                "Vivía en EE. UU. desde 1990.",
                "Fin",
            ]
        );
    }

    #[test]
    fn ranges_map_back_to_the_text() {
        let text = "  Primera línea\npartida en dos.  Segunda.\n\n  Un título sin punto\n\nY otra.";
        let got = sentences(text);
        for (range, sentence) in &got {
            assert_eq!(range.len(), sentence.len());
            assert_eq!(text[range.clone()].replace('\n', " "), *sentence);
        }
        let all: Vec<&str> = got.iter().map(|(_, s)| s.as_str()).collect();
        assert_eq!(all, ["Primera línea partida en dos.", "Segunda.", "Un título sin punto", "Y otra."]);
    }

    #[test]
    fn closing_quotes_stay_with_their_sentence() {
        assert_eq!(
            texts("«¡Corre!» Y corrió. “Done.” Next."),
            ["«¡Corre!»", "Y corrió.", "“Done.”", "Next."]
        );
    }

    #[test]
    fn long_sentences_are_cut() {
        let text = format!("{}; {}.", "palabra ".repeat(100).trim(), "otra ".repeat(150).trim());
        let got = sentences(&text);
        assert!(got.len() >= 2);
        assert!(got.iter().all(|(r, _)| r.len() <= MAX_SENTENCE));
        assert!(got[0].1.ends_with(';'), "{}", got[0].1);
    }

    #[test]
    fn finds_words() {
        let text = "Don't stop—it's well-known: 3.5 l, 1,000 ¿años? Café\u{301}!";
        let got: Vec<&str> = words(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(got, ["Don't", "stop", "it's", "well-known", "3.5", "l", "1,000", "años", "Café\u{301}"]);
    }

    #[test]
    fn detects_languages() {
        assert_eq!(
            detect_language("En un lugar de la Mancha, de cuyo nombre no quiero acordarme, no ha mucho tiempo que vivía un hidalgo.")
                .as_deref(),
            Some("es")
        );
        assert_eq!(
            detect_language("It was the best of times, it was the worst of times, it was the age of wisdom, it was the age of foolishness.")
                .as_deref(),
            Some("en")
        );
        assert_eq!(detect_language("12345"), None);
        assert_eq!(detect_language_among("Hola, ¿qué tal?", &["en", "es-ES"]).as_deref(), Some("es"));
        assert_eq!(detect_language_among("anything", &["pt-BR"]).as_deref(), Some("pt"));
        assert_eq!(detect_language_among("anything", &["xx"]), None);
    }

    #[test]
    fn utf16_offsets() {
        let text = "Año 😀 más";
        // "Año" is 3 units; the emoji is 2 units (4 bytes); "más" starts at unit 6.
        assert_eq!(utf16_range_to_utf8(text, 0..3), Some(0..4));
        assert_eq!(utf16_range_to_utf8(text, 4..6), Some(5..9));
        assert_eq!(utf16_range_to_utf8(text, 7..10), Some(10..14));
        assert_eq!(&text[10..14], "más");
        assert_eq!(utf16_range_to_utf8(text, 7..11), None);
    }
}
