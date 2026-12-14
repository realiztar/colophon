//! `mathvariant`: letters and digits in another style are other characters,
//! in Unicode's Mathematical Alphanumeric Symbols (U+1D400–U+1D7FF) and a
//! few older ones of the Letterlike Symbols block.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    Normal,
    Bold,
    Italic,
    BoldItalic,
    DoubleStruck,
    Script,
    BoldScript,
    Fraktur,
    BoldFraktur,
    SansSerif,
    BoldSansSerif,
    SansSerifItalic,
    SansSerifBoldItalic,
    Monospace,
}

impl Variant {
    pub fn parse(value: &str) -> Option<Variant> {
        Some(match value {
            "normal" => Variant::Normal,
            "bold" => Variant::Bold,
            "italic" => Variant::Italic,
            "bold-italic" => Variant::BoldItalic,
            "double-struck" => Variant::DoubleStruck,
            "script" => Variant::Script,
            "bold-script" => Variant::BoldScript,
            "fraktur" => Variant::Fraktur,
            "bold-fraktur" => Variant::BoldFraktur,
            "sans-serif" => Variant::SansSerif,
            "bold-sans-serif" => Variant::BoldSansSerif,
            "sans-serif-italic" => Variant::SansSerifItalic,
            "sans-serif-bold-italic" => Variant::SansSerifBoldItalic,
            "monospace" => Variant::Monospace,
            _ => return None,
        })
    }
}

/// `c` in `variant`, or `c` itself where Unicode has no such character.
pub(crate) fn apply(c: char, variant: Variant) -> char {
    let mapped = match variant {
        Variant::Normal => None,
        _ => latin(c, variant).or_else(|| greek(c, variant)).or_else(|| digit(c, variant)),
    };
    mapped.unwrap_or(c)
}

/// Exceptions: characters of the Letterlike Symbols block that were in
/// Unicode before the mathematical block, which leaves holes for them.
const HOLES: &[(Variant, char, char)] = &[
    (Variant::Italic, 'h', 'ℎ'),
    (Variant::Script, 'B', 'ℬ'),
    (Variant::Script, 'E', 'ℰ'),
    (Variant::Script, 'F', 'ℱ'),
    (Variant::Script, 'H', 'ℋ'),
    (Variant::Script, 'I', 'ℐ'),
    (Variant::Script, 'L', 'ℒ'),
    (Variant::Script, 'M', 'ℳ'),
    (Variant::Script, 'R', 'ℛ'),
    (Variant::Script, 'e', 'ℯ'),
    (Variant::Script, 'g', 'ℊ'),
    (Variant::Script, 'o', 'ℴ'),
    (Variant::Fraktur, 'C', 'ℭ'),
    (Variant::Fraktur, 'H', 'ℌ'),
    (Variant::Fraktur, 'I', 'ℑ'),
    (Variant::Fraktur, 'R', 'ℜ'),
    (Variant::Fraktur, 'Z', 'ℨ'),
    (Variant::DoubleStruck, 'C', 'ℂ'),
    (Variant::DoubleStruck, 'H', 'ℍ'),
    (Variant::DoubleStruck, 'N', 'ℕ'),
    (Variant::DoubleStruck, 'P', 'ℙ'),
    (Variant::DoubleStruck, 'Q', 'ℚ'),
    (Variant::DoubleStruck, 'R', 'ℝ'),
    (Variant::DoubleStruck, 'Z', 'ℤ'),
];

fn latin(c: char, variant: Variant) -> Option<char> {
    if let Some(&(_, _, hole)) = HOLES.iter().find(|(v, from, _)| *v == variant && *from == c) {
        return Some(hole);
    }
    let base = match variant {
        Variant::Normal => return None,
        Variant::Bold => 0x1D400,
        Variant::Italic => 0x1D434,
        Variant::BoldItalic => 0x1D468,
        Variant::Script => 0x1D49C,
        Variant::BoldScript => 0x1D4D0,
        Variant::Fraktur => 0x1D504,
        Variant::DoubleStruck => 0x1D538,
        Variant::BoldFraktur => 0x1D56C,
        Variant::SansSerif => 0x1D5A0,
        Variant::BoldSansSerif => 0x1D5D4,
        Variant::SansSerifItalic => 0x1D608,
        Variant::SansSerifBoldItalic => 0x1D63C,
        Variant::Monospace => 0x1D670,
    };
    let index = match c {
        'A'..='Z' => c as u32 - 'A' as u32,
        'a'..='z' => c as u32 - 'a' as u32 + 26,
        'ı' if variant == Variant::Italic => return Some('𝚤'),
        'ȷ' if variant == Variant::Italic => return Some('𝚥'),
        _ => return None,
    };
    char::from_u32(base + index)
}

/// Position of a Greek letter (and the symbols that go with them) in each
/// style of the mathematical block: 25 capitals (ϴ in the place of the
/// missing U+03A2), ∇, 25 small letters (with ς), then ∂ ϵ ϑ ϰ ϕ ϱ ϖ.
fn greek_index(c: char) -> Option<u32> {
    Some(match c {
        'Α'..='Ρ' | 'Σ'..='Ω' => c as u32 - 'Α' as u32,
        'ϴ' => 17,
        '∇' => 25,
        'α'..='ω' => c as u32 - 'α' as u32 + 26,
        '∂' => 51,
        'ϵ' => 52,
        'ϑ' => 53,
        'ϰ' => 54,
        'ϕ' => 55,
        'ϱ' => 56,
        'ϖ' => 57,
        _ => return None,
    })
}

fn greek(c: char, variant: Variant) -> Option<char> {
    let base = match variant {
        Variant::Bold => 0x1D6A8,
        Variant::Italic => 0x1D6E2,
        Variant::BoldItalic => 0x1D71C,
        Variant::BoldSansSerif => 0x1D756,
        Variant::SansSerifBoldItalic => 0x1D790,
        _ => return None,
    };
    char::from_u32(base + greek_index(c)?)
}

fn digit(c: char, variant: Variant) -> Option<char> {
    let base = match variant {
        Variant::Bold => 0x1D7CE,
        Variant::DoubleStruck => 0x1D7D8,
        Variant::SansSerif => 0x1D7E2,
        Variant::BoldSansSerif => 0x1D7EC,
        Variant::Monospace => 0x1D7F6,
        _ => return None,
    };
    let d = c.to_digit(10).filter(|_| c.is_ascii_digit())?;
    char::from_u32(base + d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_letters_greek_and_digits() {
        assert_eq!(apply('x', Variant::Italic), '𝑥');
        assert_eq!(apply('h', Variant::Italic), 'ℎ');
        assert_eq!(apply('R', Variant::DoubleStruck), 'ℝ');
        assert_eq!(apply('A', Variant::DoubleStruck), '𝔸');
        assert_eq!(apply('L', Variant::Script), 'ℒ');
        assert_eq!(apply('g', Variant::Fraktur), '𝔤');
        assert_eq!(apply('α', Variant::Italic), '𝛼');
        assert_eq!(apply('Ω', Variant::Italic), '𝛺');
        assert_eq!(apply('ϕ', Variant::Italic), '𝜙');
        assert_eq!(apply('∂', Variant::Italic), '𝜕');
        assert_eq!(apply('3', Variant::Bold), '𝟑');
        assert_eq!(apply('3', Variant::Italic), '3');
        assert_eq!(apply('+', Variant::Bold), '+');
        assert_eq!(apply('x', Variant::Normal), 'x');
    }
}
