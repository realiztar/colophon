//! Recognizing chapter headings in plain text: "Chapter 1", "CAPÍTULO IV",
//! "Part One", "Prologue", a lone "XII", a short all-caps line.

/// What a heading line starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Part,
    Chapter,
}

impl Kind {
    pub fn level(self) -> usize {
        match self {
            Kind::Part => 1,
            Kind::Chapter => 2,
        }
    }
}

const PART_WORDS: &[&str] = &[
    "part",
    "parte",
    "partie",
    "teil",
    "book",
    "libro",
    "livre",
    "buch",
    "volume",
    "volumen",
    "tome",
    "tomo",
    "часть",
    "книга",
];

const CHAPTER_WORDS: &[&str] = &[
    "chapter",
    "chap",
    "ch",
    "capítulo",
    "capitulo",
    "cap",
    "chapitre",
    "kapitel",
    "capitolo",
    "hoofdstuk",
    "rozdział",
    "rozdzial",
    "глава",
    "kapittel",
    "kapitola",
    "luku",
    "fejezet",
    "section",
    "sección",
    "seccion",
    "canto",
    "letter",
    "carta",
    "lettre",
    "act",
    "acto",
    "scene",
    "escena",
    "episode",
    "episodio",
    "stave",
];

/// Headings that need no number.
const STANDALONE: &[&str] = &[
    "prologue",
    "prólogo",
    "prologo",
    "prolog",
    "epilogue",
    "epílogo",
    "epilogo",
    "epilog",
    "introduction",
    "introducción",
    "introduccion",
    "preface",
    "prefacio",
    "préface",
    "foreword",
    "afterword",
    "postscript",
    "interlude",
    "interludio",
    "acknowledgments",
    "acknowledgements",
    "agradecimientos",
    "appendix",
    "apéndice",
    "apendice",
    "glossary",
    "glosario",
    "dedication",
    "dedicatoria",
    "conclusion",
    "conclusión",
    "notes",
    "notas",
    "contents",
    "índice",
    "indice",
];

const NUMBER_WORDS: &[&str] = &[
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "last",
    "final",
    "uno",
    "una",
    "dos",
    "tres",
    "cuatro",
    "cinco",
    "seis",
    "siete",
    "ocho",
    "nueve",
    "diez",
    "once",
    "doce",
    "trece",
    "catorce",
    "quince",
    "dieciséis",
    "dieciseis",
    "diecisiete",
    "dieciocho",
    "diecinueve",
    "veinte",
    "treinta",
    "primero",
    "primera",
    "segundo",
    "segunda",
    "tercero",
    "tercera",
    "cuarto",
    "cuarta",
    "quinto",
    "quinta",
    "sexto",
    "sexta",
    "séptimo",
    "séptima",
    "septimo",
    "septima",
    "octavo",
    "octava",
    "noveno",
    "novena",
    "décimo",
    "décima",
    "decimo",
    "decima",
    "último",
    "última",
    "ultimo",
    "ultima",
    "único",
    "única",
    "premier",
    "première",
    "un",
    "deux",
    "trois",
    "quatre",
    "cinq",
    "six",
    "sept",
    "huit",
    "neuf",
    "dix",
    "eins",
    "zwei",
    "drei",
    "vier",
    "fünf",
    "erstes",
    "erster",
    "zweites",
    "zweiter",
    "primo",
    "secondo",
    "terzo",
    "um",
    "dois",
    "três",
];

const SEPARATORS: &[char] = &['.', ':', '-', '—', '–', ')', ','];

/// A line that starts a chapter or a part. `isolated`: blank lines around
/// it, which makes a title after the number ("Chapter 1 The Storm") safe.
pub(crate) fn chapter_heading(line: &str, isolated: bool) -> Option<Kind> {
    let line = line.trim();
    if line.is_empty() || line.chars().count() > 80 {
        return None;
    }
    let lower = line.to_lowercase();
    let mut words = lower.split_whitespace();
    let first_raw = words.next()?;
    let first = first_raw.trim_end_matches(SEPARATORS);
    let rest: Vec<&str> = words.collect();

    if STANDALONE.contains(&first) {
        let ok = rest.is_empty() || first_raw.ends_with(SEPARATORS) || isolated || is_number(rest[0]);
        return ok.then_some(Kind::Chapter);
    }
    let kind = if PART_WORDS.contains(&first) {
        Kind::Part
    } else if CHAPTER_WORDS.contains(&first) {
        Kind::Chapter
    } else {
        return None;
    };
    let mut rest = rest.into_iter();
    let mut number = rest.next()?;
    if number == "the" {
        number = rest.next()?;
    }
    let bare = number.trim_end_matches(SEPARATORS);
    if !is_number(bare) {
        return None;
    }
    let after: Vec<&str> = rest.collect();
    let ok = after.is_empty() || bare.len() < number.len() || after[0].starts_with(SEPARATORS) || isolated;
    ok.then_some(kind)
}

/// A line that is only a number: "12", "XII.", "IV".
pub(crate) fn bare_number(line: &str) -> bool {
    let token = line.trim().trim_end_matches('.');
    !token.is_empty()
        && token.len() <= 8
        && ((token.len() <= 4 && token.chars().all(|c| c.is_ascii_digit())) || roman(&token.to_lowercase()))
}

/// A short line with letters and no lowercase: "THE STORM".
pub(crate) fn caps_heading(line: &str) -> bool {
    let line = line.trim();
    let letters = line.chars().filter(|c| c.is_alphabetic()).count();
    let visible = line.chars().filter(|c| !c.is_whitespace()).count();
    letters >= 2
        && line.chars().count() <= 60
        && !line.chars().any(char::is_lowercase)
        && letters * 2 >= visible
        && !line.ends_with([',', ';'])
}

/// A scene break: "* * *", "***", "---", "~~~", "###".
pub(crate) fn scene_break(line: &str) -> bool {
    let line = line.trim();
    let symbols = line.chars().filter(|c| !c.is_whitespace()).count();
    symbols >= 3
        && line.chars().count() <= 40
        && line.chars().all(|c| c.is_whitespace() || "*-=_~#•·◊+".contains(c))
}

fn is_number(token: &str) -> bool {
    let token = token.trim_end_matches(SEPARATORS);
    if token.is_empty() {
        return false;
    }
    if token.chars().all(|c| c.is_ascii_digit()) {
        return token.len() <= 4;
    }
    roman(token) || token.split('-').next().is_some_and(|w| NUMBER_WORDS.contains(&w))
}

/// A well-formed lowercase Roman numeral below 400 (higher ones are more
/// often words: "mix" is 1009).
fn roman(token: &str) -> bool {
    if token.is_empty() || token.len() > 15 || !token.chars().all(|c| "ivxlcdm".contains(c)) {
        return false;
    }
    let value = |c: char| match c {
        'i' => 1,
        'v' => 5,
        'x' => 10,
        'l' => 50,
        'c' => 100,
        'd' => 500,
        _ => 1000,
    };
    let digits: Vec<u32> = token.chars().map(value).collect();
    let mut total = 0;
    for (i, &d) in digits.iter().enumerate() {
        if digits.get(i + 1).is_some_and(|&next| next > d) {
            total -= d as i32;
        } else {
            total += d as i32;
        }
    }
    (1..400).contains(&total) && to_roman(total as u32) == token
}

fn to_roman(mut n: u32) -> String {
    const TABLE: &[(u32, &str)] = &[
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for &(value, letters) in TABLE {
        while n >= value {
            out.push_str(letters);
            n -= value;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_chapter_lines() {
        assert_eq!(chapter_heading("Chapter 1", false), Some(Kind::Chapter));
        assert_eq!(chapter_heading("CHAPTER IV.", false), Some(Kind::Chapter));
        assert_eq!(chapter_heading("Capítulo 3: La tormenta", false), Some(Kind::Chapter));
        assert_eq!(chapter_heading("Part One", false), Some(Kind::Part));
        assert_eq!(chapter_heading("BOOK THE FIRST", false), Some(Kind::Part));
        assert_eq!(chapter_heading("Chapter twenty-one", false), Some(Kind::Chapter));
        assert_eq!(chapter_heading("Prologue", false), Some(Kind::Chapter));
        assert_eq!(chapter_heading("Chapter 2 The Storm", true), Some(Kind::Chapter));
        assert_eq!(chapter_heading("Chapter 2 was the best of all", false), None);
        assert_eq!(chapter_heading("Part of the problem was the rain.", false), None);
        assert_eq!(chapter_heading("Chapter mix", true), None);
        assert_eq!(chapter_heading("Chapter house", true), None);
    }

    #[test]
    fn numbers_caps_and_breaks() {
        assert!(bare_number("XII."));
        assert!(bare_number("12"));
        assert!(!bare_number("Hello"));
        assert!(!bare_number("IIII"));
        assert!(caps_heading("THE STORM"));
        assert!(!caps_heading("The storm"));
        assert!(!caps_heading("I"));
        assert!(scene_break("* * *"));
        assert!(scene_break("----------"));
        assert!(!scene_break("--"));
    }
}
