//! The operator dictionary: spacing and behavior of the common `<mo>`
//! operators, after the dictionary of MathML Core.
//!
//! Spaces are in eighteenths of an em, as the dictionary gives them: 3 is
//! a thin space, 4 a medium one, 5 a thick one.

/// Where an operator stands: before its operand, between two, or after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    Prefix,
    Infix,
    Postfix,
}

impl Form {
    pub fn parse(value: &str) -> Option<Form> {
        match value {
            "prefix" => Some(Form::Prefix),
            "infix" => Some(Form::Infix),
            "postfix" => Some(Form::Postfix),
            _ => None,
        }
    }
}

pub(crate) const STRETCHY: u8 = 1;
pub(crate) const SYMMETRIC: u8 = 1 << 1;
pub(crate) const FENCE: u8 = 1 << 2;
pub(crate) const LARGEOP: u8 = 1 << 3;
pub(crate) const MOVABLELIMITS: u8 = 1 << 4;
pub(crate) const ACCENT: u8 = 1 << 5;
pub(crate) const SEPARATOR: u8 = 1 << 6;

/// An entry: spaces before and after, and properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub lspace: u8,
    pub rspace: u8,
    pub flags: u8,
}

/// The entry of `text` in `form`, or in another form if it has none in
/// that one (infix, then postfix, then prefix), as MathML Core looks up.
pub(crate) fn lookup(text: &str, form: Form) -> Option<Entry> {
    let find = |form: Form| {
        DICTIONARY
            .iter()
            .find(|(t, f, ..)| *f == form && *t == text)
            .map(|&(_, _, lspace, rspace, flags)| Entry { lspace, rspace, flags })
    };
    find(form).or_else(|| [Form::Infix, Form::Postfix, Form::Prefix].into_iter().find_map(find))
}

/// Operators that stretch sideways (the others stretch up and down).
pub(crate) fn stretches_horizontally(text: &str) -> bool {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return false };
    matches!(c,
        '←'..='⇿' if !matches!(c, '↑' | '↓' | '↕' | '⇑' | '⇓' | '⇕' | '↥' | '↧' | '⇅' | '⇵')
    ) || matches!(
        c,
        '⟵'..='⟿'
            | '‾'
            | '¯'
            | '_'
            | '^'
            | '~'
            | 'ˆ'
            | '˜'
            | 'ˇ'
            | '⏜'..='⏡'
            | '⎴'
            | '⎵'
            | '\u{0302}'..='\u{0333}'
            | '\u{20D0}'..='\u{20EF}'
    )
}

use Form::{Infix as I, Postfix as X, Prefix as P};

const FS: u8 = FENCE | STRETCHY | SYMMETRIC;
const BIG: u8 = LARGEOP | MOVABLELIMITS | SYMMETRIC;
const INT: u8 = LARGEOP | SYMMETRIC;
const ACC: u8 = ACCENT | STRETCHY;
const ARROW: u8 = STRETCHY;

/// (text, form, lspace, rspace, flags).
#[rustfmt::skip]
static DICTIONARY: &[(&str, Form, u8, u8, u8)] = &[
    // Fences.
    ("(", P, 0, 0, FS), (")", X, 0, 0, FS),
    ("[", P, 0, 0, FS), ("]", X, 0, 0, FS),
    ("{", P, 0, 0, FS), ("}", X, 0, 0, FS),
    ("|", P, 0, 0, FS), ("|", X, 0, 0, FS), ("|", I, 5, 5, STRETCHY | SYMMETRIC),
    ("‖", P, 0, 0, FS), ("‖", X, 0, 0, FS), ("‖", I, 5, 5, STRETCHY | SYMMETRIC),
    ("⟨", P, 0, 0, FS), ("⟩", X, 0, 0, FS),
    ("〈", P, 0, 0, FS), ("〉", X, 0, 0, FS),
    ("⌈", P, 0, 0, FS), ("⌉", X, 0, 0, FS),
    ("⌊", P, 0, 0, FS), ("⌋", X, 0, 0, FS),
    ("⟦", P, 0, 0, FS), ("⟧", X, 0, 0, FS),
    ("⟮", P, 0, 0, FS), ("⟯", X, 0, 0, FS),
    ("⦃", P, 0, 0, FS), ("⦄", X, 0, 0, FS),
    ("⦅", P, 0, 0, FS), ("⦆", X, 0, 0, FS),
    // Separators and invisible operators.
    (",", I, 0, 3, SEPARATOR), (";", I, 0, 3, SEPARATOR),
    ("\u{2063}", I, 0, 0, SEPARATOR),
    ("\u{2061}", I, 0, 0, 0), ("\u{2062}", I, 0, 0, 0), ("\u{2064}", I, 0, 0, 0),
    // Relations.
    ("=", I, 5, 5, 0), ("≠", I, 5, 5, 0), ("<", I, 5, 5, 0), (">", I, 5, 5, 0),
    ("≤", I, 5, 5, 0), ("≥", I, 5, 5, 0), ("≦", I, 5, 5, 0), ("≧", I, 5, 5, 0),
    ("⩽", I, 5, 5, 0), ("⩾", I, 5, 5, 0), ("≪", I, 5, 5, 0), ("≫", I, 5, 5, 0),
    ("≮", I, 5, 5, 0), ("≯", I, 5, 5, 0), ("≰", I, 5, 5, 0), ("≱", I, 5, 5, 0),
    ("≈", I, 5, 5, 0), ("≃", I, 5, 5, 0), ("≅", I, 5, 5, 0), ("≡", I, 5, 5, 0),
    ("≢", I, 5, 5, 0), ("∼", I, 5, 5, 0), ("~", I, 5, 5, 0), ("∝", I, 5, 5, 0),
    ("≍", I, 5, 5, 0), ("≐", I, 5, 5, 0), ("≔", I, 5, 5, 0), ("≕", I, 5, 5, 0),
    ("≜", I, 5, 5, 0), ("≝", I, 5, 5, 0), ("≟", I, 5, 5, 0), (":=", I, 5, 5, 0),
    ("≺", I, 5, 5, 0), ("≻", I, 5, 5, 0), ("⪯", I, 5, 5, 0), ("⪰", I, 5, 5, 0),
    ("∈", I, 5, 5, 0), ("∉", I, 5, 5, 0), ("∋", I, 5, 5, 0), ("∌", I, 5, 5, 0),
    ("⊂", I, 5, 5, 0), ("⊃", I, 5, 5, 0), ("⊆", I, 5, 5, 0), ("⊇", I, 5, 5, 0),
    ("⊄", I, 5, 5, 0), ("⊅", I, 5, 5, 0), ("⊊", I, 5, 5, 0), ("⊋", I, 5, 5, 0),
    ("⊏", I, 5, 5, 0), ("⊐", I, 5, 5, 0), ("⊑", I, 5, 5, 0), ("⊒", I, 5, 5, 0),
    ("⊲", I, 5, 5, 0), ("⊳", I, 5, 5, 0), ("⊴", I, 5, 5, 0), ("⊵", I, 5, 5, 0),
    ("⊢", I, 5, 5, 0), ("⊣", I, 5, 5, 0), ("⊤", I, 5, 5, 0), ("⊥", I, 5, 5, 0),
    ("⊨", I, 5, 5, 0), ("⊩", I, 5, 5, 0), ("∴", I, 5, 5, 0), ("∵", I, 5, 5, 0),
    ("∣", I, 5, 5, STRETCHY | SYMMETRIC), ("∤", I, 5, 5, 0), ("∥", I, 5, 5, 0), ("∦", I, 5, 5, 0),
    ("⋈", I, 5, 5, 0), ("≀", I, 4, 4, 0), (":", I, 1, 2, 0), ("∶", I, 5, 5, 0),
    ("∷", I, 5, 5, 0),
    // Arrows.
    ("→", I, 5, 5, ARROW), ("←", I, 5, 5, ARROW), ("↔", I, 5, 5, ARROW),
    ("⇒", I, 5, 5, ARROW), ("⇐", I, 5, 5, ARROW), ("⇔", I, 5, 5, ARROW),
    ("↦", I, 5, 5, ARROW), ("↤", I, 5, 5, ARROW), ("↪", I, 5, 5, ARROW), ("↩", I, 5, 5, ARROW),
    ("⟶", I, 5, 5, ARROW), ("⟵", I, 5, 5, ARROW), ("⟷", I, 5, 5, ARROW),
    ("⟹", I, 5, 5, ARROW), ("⟸", I, 5, 5, ARROW), ("⟺", I, 5, 5, ARROW), ("⟼", I, 5, 5, ARROW),
    ("⇀", I, 5, 5, ARROW), ("↼", I, 5, 5, ARROW), ("⇁", I, 5, 5, ARROW), ("↽", I, 5, 5, ARROW),
    ("⇌", I, 5, 5, ARROW), ("⇋", I, 5, 5, ARROW), ("⇄", I, 5, 5, ARROW), ("⇆", I, 5, 5, ARROW),
    ("↗", I, 5, 5, 0), ("↘", I, 5, 5, 0), ("↖", I, 5, 5, 0), ("↙", I, 5, 5, 0),
    ("↑", I, 5, 5, ARROW), ("↓", I, 5, 5, ARROW), ("↕", I, 5, 5, ARROW),
    ("⇑", I, 5, 5, ARROW), ("⇓", I, 5, 5, ARROW), ("⇕", I, 5, 5, ARROW),
    // Binary operators.
    ("+", I, 4, 4, 0), ("−", I, 4, 4, 0), ("±", I, 4, 4, 0), ("∓", I, 4, 4, 0),
    ("×", I, 4, 4, 0), ("÷", I, 4, 4, 0), ("⋅", I, 4, 4, 0), ("·", I, 4, 4, 0),
    ("∙", I, 4, 4, 0), ("∗", I, 4, 4, 0), ("*", I, 3, 3, 0), ("∘", I, 4, 4, 0),
    ("∪", I, 4, 4, 0), ("∩", I, 4, 4, 0), ("∧", I, 4, 4, 0), ("∨", I, 4, 4, 0),
    ("⊕", I, 4, 4, 0), ("⊖", I, 4, 4, 0), ("⊗", I, 4, 4, 0), ("⊘", I, 4, 4, 0),
    ("⊙", I, 4, 4, 0), ("⊚", I, 4, 4, 0), ("⊛", I, 4, 4, 0), ("⊞", I, 4, 4, 0),
    ("⊟", I, 4, 4, 0), ("⊠", I, 4, 4, 0), ("⊡", I, 4, 4, 0), ("∖", I, 4, 4, 0),
    ("⊎", I, 4, 4, 0), ("⊓", I, 4, 4, 0), ("⊔", I, 4, 4, 0), ("⋄", I, 4, 4, 0),
    ("⋆", I, 4, 4, 0), ("†", I, 4, 4, 0), ("‡", I, 4, 4, 0), ("⨯", I, 4, 4, 0),
    ("⊻", I, 4, 4, 0), ("⋉", I, 4, 4, 0), ("⋊", I, 4, 4, 0), ("∔", I, 4, 4, 0),
    ("⋒", I, 4, 4, 0), ("⋓", I, 4, 4, 0), ("⨿", I, 4, 4, 0),
    ("/", I, 0, 0, 0), ("\\", I, 0, 0, 0), ("∕", I, 0, 0, 0), ("&", I, 0, 0, 0),
    // Signs before an operand.
    ("+", P, 0, 0, 0), ("−", P, 0, 0, 0), ("±", P, 0, 0, 0), ("∓", P, 0, 0, 0),
    ("¬", P, 0, 1, 0), ("∀", P, 0, 1, 0), ("∃", P, 0, 1, 0), ("∄", P, 0, 1, 0),
    ("∂", P, 0, 1, 0), ("∇", P, 0, 1, 0), ("ⅆ", P, 2, 1, 0), ("ⅅ", P, 2, 1, 0),
    ("√", P, 1, 1, STRETCHY), ("∛", P, 1, 1, STRETCHY), ("∜", P, 1, 1, STRETCHY),
    ("∠", P, 0, 0, 0), ("∡", P, 0, 0, 0), ("∢", P, 0, 0, 0), ("△", P, 0, 0, 0),
    ("lim", P, 0, 3, MOVABLELIMITS), ("max", P, 0, 3, MOVABLELIMITS), ("min", P, 0, 3, MOVABLELIMITS),
    ("sup", P, 0, 3, MOVABLELIMITS), ("inf", P, 0, 3, MOVABLELIMITS),
    ("lim sup", P, 0, 3, MOVABLELIMITS), ("lim inf", P, 0, 3, MOVABLELIMITS),
    ("limsup", P, 0, 3, MOVABLELIMITS), ("liminf", P, 0, 3, MOVABLELIMITS),
    // Large operators.
    ("∑", P, 1, 2, BIG), ("∏", P, 1, 2, BIG), ("∐", P, 1, 2, BIG),
    ("⋀", P, 1, 2, BIG), ("⋁", P, 1, 2, BIG), ("⋂", P, 1, 2, BIG), ("⋃", P, 1, 2, BIG),
    ("⨀", P, 1, 2, BIG), ("⨁", P, 1, 2, BIG), ("⨂", P, 1, 2, BIG), ("⨃", P, 1, 2, BIG),
    ("⨄", P, 1, 2, BIG), ("⨅", P, 1, 2, BIG), ("⨆", P, 1, 2, BIG), ("⨉", P, 1, 2, BIG),
    ("⫿", P, 1, 2, BIG),
    ("∫", P, 0, 1, INT), ("∬", P, 0, 1, INT), ("∭", P, 0, 1, INT), ("⨌", P, 0, 1, INT),
    ("∮", P, 0, 1, INT), ("∯", P, 0, 1, INT), ("∰", P, 0, 1, INT), ("∱", P, 0, 1, INT),
    ("∲", P, 0, 1, INT), ("∳", P, 0, 1, INT), ("⨍", P, 0, 1, INT), ("⨎", P, 0, 1, INT),
    ("⨏", P, 0, 1, INT), ("⨐", P, 0, 1, INT), ("⨑", P, 0, 1, INT), ("⨒", P, 0, 1, INT),
    ("⨓", P, 0, 1, INT), ("⨔", P, 0, 1, INT), ("⨕", P, 0, 1, INT), ("⨖", P, 0, 1, INT),
    ("⨗", P, 0, 1, INT),
    // After an operand.
    ("!", X, 0, 0, 0), ("!!", X, 0, 0, 0), ("%", X, 0, 0, 0), ("°", X, 0, 0, 0),
    ("′", X, 0, 0, 0), ("″", X, 0, 0, 0), ("‴", X, 0, 0, 0), ("⁗", X, 0, 0, 0),
    ("'", X, 0, 0, 0), ("‵", X, 0, 0, 0),
    // Accents (in `<mover>` and `<munder>`).
    ("^", X, 0, 0, ACC), ("ˆ", X, 0, 0, ACC), ("~", X, 0, 0, ACC), ("˜", X, 0, 0, ACC),
    ("ˇ", X, 0, 0, ACC), ("¯", X, 0, 0, ACC), ("‾", X, 0, 0, ACC), ("_", X, 0, 0, ACC),
    ("˘", X, 0, 0, ACCENT), ("˙", X, 0, 0, ACCENT), ("¨", X, 0, 0, ACCENT), ("´", X, 0, 0, ACCENT),
    ("`", X, 0, 0, ACCENT), ("˚", X, 0, 0, ACCENT), ("˝", X, 0, 0, ACCENT), ("¸", X, 0, 0, ACCENT),
    ("⏞", X, 0, 0, ACC), ("⏟", X, 0, 0, ACC), ("⏜", X, 0, 0, ACC), ("⏝", X, 0, 0, ACC),
    ("⎴", X, 0, 0, ACC), ("⎵", X, 0, 0, ACC), ("⏠", X, 0, 0, ACC), ("⏡", X, 0, 0, ACC),
    ("\u{0300}", X, 0, 0, ACCENT), ("\u{0301}", X, 0, 0, ACCENT), ("\u{0302}", X, 0, 0, ACC),
    ("\u{0303}", X, 0, 0, ACC), ("\u{0304}", X, 0, 0, ACC), ("\u{0305}", X, 0, 0, ACC),
    ("\u{0306}", X, 0, 0, ACCENT), ("\u{0307}", X, 0, 0, ACCENT), ("\u{0308}", X, 0, 0, ACCENT),
    ("\u{030A}", X, 0, 0, ACCENT), ("\u{030C}", X, 0, 0, ACC), ("\u{0332}", X, 0, 0, ACC),
    ("\u{20D6}", X, 0, 0, ACC), ("\u{20D7}", X, 0, 0, ACC), ("\u{20E1}", X, 0, 0, ACC),
    // Dots.
    ("…", I, 0, 0, 0), ("⋯", I, 0, 0, 0), ("⋮", I, 0, 0, 0), ("⋱", I, 0, 0, 0), ("⋰", I, 0, 0, 0),
    (".", I, 0, 0, 0),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_by_form_then_falls_back() {
        assert_eq!(lookup("+", Form::Infix), Some(Entry { lspace: 4, rspace: 4, flags: 0 }));
        assert_eq!(lookup("+", Form::Prefix).map(|e| e.rspace), Some(0));
        assert!(lookup("(", Form::Infix).is_some_and(|e| e.flags & STRETCHY != 0));
        assert!(lookup("∑", Form::Infix).is_some_and(|e| e.flags & MOVABLELIMITS != 0));
        assert_eq!(lookup("x", Form::Infix), None);
        assert!(stretches_horizontally("→") && stretches_horizontally("⏞") && !stretches_horizontally("("));
        assert!(!stretches_horizontally("↑"));
    }
}
