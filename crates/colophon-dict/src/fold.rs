//! Lookup keys: case and accent folding, and inflection fallbacks for
//! English and Spanish.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Lowercase without accents: "Ñandú" → "nandu", "Straße" → "strasse".
pub(crate) fn fold(word: &str) -> String {
    if word.is_ascii() {
        return word.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(word.len());
    for c in word.nfd().filter(|&c| !is_combining_mark(c)) {
        match c {
            'ß' | 'ẞ' => out.push_str("ss"),
            'æ' | 'Æ' => out.push_str("ae"),
            'œ' | 'Œ' => out.push_str("oe"),
            'ø' | 'Ø' => out.push('o'),
            'đ' | 'Đ' => out.push('d'),
            'ł' | 'Ł' => out.push('l'),
            'þ' | 'Þ' => out.push_str("th"),
            'ı' => out.push('i'),
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Base forms a word may come from, most likely first: plurals, verb forms,
/// comparatives and adverbs in English and Spanish. Only candidates found in
/// a dictionary are used, so wrong guesses cost one lookup each.
pub(crate) fn inflections(word: &str) -> Vec<String> {
    let w = word.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if s.chars().count() >= 2 && s != w && !out.contains(&s) {
            out.push(s);
        }
    };
    let strip = |suffix: &str| w.strip_suffix(suffix).map(str::to_owned);

    // English possessive.
    for apostrophe in ["'s", "’s"] {
        if let Some(s) = w.strip_suffix(apostrophe) {
            add(s.to_owned());
        }
    }
    // -ies, -ied → -y; -ying → -ie.
    for suffix in ["ies", "ied"] {
        if let Some(s) = strip(suffix) {
            add(s + "y");
        }
    }
    if let Some(s) = strip("ying") {
        add(s + "ie");
    }
    // -ing, -ed, -er, -est: doubled consonant, bare stem, stem + e.
    for suffix in ["ing", "ed", "er", "est"] {
        if let Some(stem) = strip(suffix) {
            if let Some(single) = undouble(&stem) {
                add(single);
            }
            add(stem.clone());
            add(stem + "e");
        }
    }
    for suffix in ["ier", "iest", "ily"] {
        if let Some(s) = strip(suffix) {
            add(s + "y");
        }
    }
    if let Some(s) = strip("ly") {
        add(s);
    }
    // Spanish adverbs: rápidamente → rápida → rápido.
    if let Some(s) = strip("mente") {
        add(s.clone());
        if let Some(stem) = s.strip_suffix('a') {
            add(format!("{stem}o"));
        }
    }
    // Plurals: -s first ("horses", "casas"), then -es ("boxes", "flores"),
    // Spanish -ces → -z ("luces"); then the masculine of a feminine form.
    let mut singulars = Vec::new();
    if !w.ends_with("ss") && !w.ends_with("us") {
        singulars.extend(strip("s"));
    }
    singulars.extend(strip("es"));
    if let Some(s) = strip("ces") {
        singulars.push(s + "z");
    }
    for s in singulars {
        add(s.clone());
        if let Some(stem) = s.strip_suffix('a') {
            add(format!("{stem}o"));
        }
    }
    // Spanish gerunds and participles back to the infinitive.
    for (suffix, endings) in [
        ("ando", &["ar"][..]),
        ("iendo", &["er", "ir"][..]),
        ("yendo", &["er", "ir"][..]),
        ("ado", &["ar"][..]),
        ("ada", &["ar"][..]),
        ("ados", &["ar"][..]),
        ("adas", &["ar"][..]),
        ("ido", &["er", "ir"][..]),
        ("ida", &["er", "ir"][..]),
        ("idos", &["er", "ir"][..]),
        ("idas", &["er", "ir"][..]),
    ] {
        if let Some(stem) = strip(suffix) {
            for ending in endings {
                add(format!("{stem}{ending}"));
            }
        }
    }
    out
}

/// "runn" → "run", "stopp" → "stop".
fn undouble(stem: &str) -> Option<String> {
    let mut chars = stem.chars().rev();
    let (last, before) = (chars.next()?, chars.next()?);
    (last == before && !"aeiou".contains(last) && last.is_alphabetic()).then(|| {
        let mut s = stem.to_owned();
        s.pop();
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding() {
        assert_eq!(fold("Ñandú"), "nandu");
        assert_eq!(fold("CAFÉ"), "cafe");
        assert_eq!(fold("Straße"), "strasse");
        assert_eq!(fold("Œuvre"), "oeuvre");
        assert_eq!(fold("plain"), "plain");
        assert_eq!(fold("Ελληνικά"), "ελληνικα");
    }

    #[test]
    fn inflection_candidates() {
        let has = |word: &str, base: &str| inflections(word).iter().any(|c| c == base);
        assert!(has("running", "run"));
        assert!(has("making", "make"));
        assert!(has("walked", "walk"));
        assert!(has("loved", "love"));
        assert!(has("stopped", "stop"));
        assert!(has("studies", "study"));
        assert!(has("studied", "study"));
        assert!(has("boxes", "box"));
        assert!(has("cats", "cat"));
        assert!(has("dying", "die"));
        assert!(has("happier", "happy"));
        assert!(has("bigger", "big"));
        assert!(has("quickly", "quick"));
        assert!(has("John's", "john"));
        assert!(has("casas", "casa"));
        assert!(has("flores", "flor"));
        assert!(has("luces", "luz"));
        assert!(has("bonitas", "bonito"));
        assert!(has("rápidamente", "rápido"));
        assert!(has("cantando", "cantar"));
        assert!(has("comiendo", "comer"));
        assert!(has("vivido", "vivir"));
        // -s before -es, so "horses" finds "horse" before "hors".
        let horses = inflections("horses");
        assert!(horses.iter().position(|c| c == "horse") < horses.iter().position(|c| c == "hors"));
        assert!(!inflections("glass").contains(&"glas".to_owned()));
        assert!(inflections("a").is_empty());
    }
}
