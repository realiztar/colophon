//! Hyphenation for Spanish and English.
//!
//! Neither Blitz nor Parley implement `hyphens: auto`. Parley does break lines
//! after a soft hyphen (U+00AD, line break class BA) and shapes it invisible
//! mid-line, so the words of the DOM's text get soft hyphens at the break
//! points of the TeX patterns (via `hypher`) before layout. The positions are
//! recorded, so that offsets can be mapped back to the book's own text (CFIs
//! must not count them). Parley draws nothing where it breaks: the hyphen is
//! painted by [`Chapter::render_page`](crate::Chapter::render_page), hanging
//! in the margin.

use std::collections::HashMap;

use blitz_dom::{BaseDocument, NodeId};

/// SOFT HYPHEN.
pub(crate) const SHY: char = '\u{AD}';
const SHY_LEN: usize = SHY.len_utf8();

/// Words shorter than this (in characters) are never hyphenated.
const MIN_WORD: usize = 5;

/// A hyphenation language: one of the 40-odd that hypher has TeX patterns
/// for (Spanish, English, Portuguese, French, Italian, German, Catalan…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Language(hypher::Lang);

impl Language {
    pub const ENGLISH: Language = Language(hypher::Lang::English);
    pub const SPANISH: Language = Language(hypher::Lang::Spanish);

    /// The language of a BCP 47 tag (`es`, `es-AR`, `pt-BR`, `fr`…), if
    /// there are patterns for it.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let primary = tag.split(['-', '_']).next()?.trim().to_ascii_lowercase();
        let code = match primary.as_str() {
            // Norwegian Bokmål and Nynorsk share the patterns.
            "nb" | "nn" => "no",
            code => code,
        };
        let &[a, b] = code.as_bytes() else { return None };
        hypher::Lang::from_iso([a, b]).map(Language)
    }

    fn patterns(self) -> hypher::Lang {
        self.0
    }
}

/// `text` with soft hyphens at the hyphenation points of its words, and the
/// byte offsets (in the returned text) of the soft hyphens; `None` when there
/// is nothing to hyphenate.
pub fn hyphenate(text: &str, language: Language) -> Option<(String, Vec<usize>)> {
    let mut out = String::new();
    let mut inserted = Vec::new();
    let mut copied = 0; // `text[..copied]` is in `out`.
    for (start, word) in words(text) {
        if !hyphenatable(word) {
            continue;
        }
        let mut syllables = hypher::hyphenate(word, language.patterns());
        let first = syllables.next().unwrap_or(word);
        if first.len() == word.len() {
            continue;
        }
        if out.is_empty() {
            out.reserve(text.len() + text.len() / 8);
        }
        out.push_str(&text[copied..start]);
        out.push_str(first);
        for syllable in syllables {
            inserted.push(out.len());
            out.push(SHY);
            out.push_str(syllable);
        }
        copied = start + word.len();
    }
    if inserted.is_empty() {
        return None;
    }
    out.push_str(&text[copied..]);
    Some((out, inserted))
}

/// Maximal runs of letters, with their byte offsets.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut rest = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let (start, _) = rest.by_ref().find(|(_, c)| c.is_alphabetic())?;
        let mut end = text.len();
        while let Some(&(i, c)) = rest.peek() {
            if !c.is_alphabetic() {
                end = i;
                break;
            }
            rest.next();
        }
        Some((start, &text[start..end]))
    })
}

/// Long enough, and not an acronym or a word in capitals.
fn hyphenatable(word: &str) -> bool {
    word.chars().count() >= MIN_WORD && word.chars().any(char::is_lowercase)
}

/// Soft hyphens inserted into a document's text nodes, to map offsets between
/// the DOM (laid out, with them) and the book's own text (without).
#[derive(Debug, Default)]
pub struct Hyphenation {
    nodes: HashMap<NodeId, Inserted>,
}

#[derive(Debug)]
struct Inserted {
    /// The text node's content as the book has it.
    original: String,
    /// Byte offsets of the inserted soft hyphens in the DOM's text, ascending.
    positions: Vec<usize>,
}

impl Hyphenation {
    /// Hyphenates the text of `doc` in place. Each text node takes the language
    /// of its closest `lang` (or `xml:lang`) attribute, or `default`. Headings
    /// and preformatted or code text are left alone.
    pub fn apply(doc: &mut BaseDocument, default: Option<Language>) -> Self {
        let mut changes = Vec::new();
        if let Some(root) = doc.try_root_element() {
            collect(doc, root.id, default, &mut changes);
        }
        let mut nodes = HashMap::with_capacity(changes.len());
        let mut mutator = doc.mutate();
        for (id, original, (text, positions)) in changes {
            mutator.set_node_text(id, &text);
            nodes.insert(id, Inserted { original, positions });
        }
        drop(mutator);
        Self { nodes }
    }

    /// The book's own text of a text node whose DOM text was hyphenated.
    pub fn original_text(&self, node: NodeId) -> Option<&str> {
        self.nodes.get(&node).map(|n| n.original.as_str())
    }

    /// Maps an offset in a node's DOM text to the book's text.
    pub fn to_original(&self, node: NodeId, offset: usize) -> usize {
        match self.nodes.get(&node) {
            Some(n) => offset - SHY_LEN * n.positions.partition_point(|&p| p < offset),
            None => offset,
        }
    }

    /// Maps an offset in the book's text of a node to its DOM text: past the
    /// soft hyphens inserted there, so that it stays before the same letter.
    pub fn to_dom(&self, node: NodeId, offset: usize) -> usize {
        match self.nodes.get(&node) {
            Some(n) => {
                // The k-th soft hyphen was inserted at `p - k * SHY_LEN` in the original.
                let before =
                    n.positions.iter().enumerate().take_while(|&(k, &p)| p - k * SHY_LEN <= offset).count();
                offset + SHY_LEN * before
            }
            None => offset,
        }
    }
}

/// Elements whose text is never hyphenated.
const SKIP: &[&str] = &[
    "h1", "h2", "h3", "h4", "h5", "h6", "pre", "code", "kbd", "samp", "tt", "var", "script", "style", "head",
    "svg", "math", "textarea", "input",
];

type Change = (NodeId, String, (String, Vec<usize>));

fn collect(doc: &BaseDocument, id: NodeId, language: Option<Language>, changes: &mut Vec<Change>) {
    let Some(node) = doc.get_node(id) else { return };
    let mut language = language;
    if let Some(element) = node.element_data() {
        if SKIP.contains(&&*element.name.local) {
            return;
        }
        // `lang` and `xml:lang` share the local name; the closest one wins.
        if let Some(tag) = element.attrs.iter().find(|a| &*a.name.local == "lang").map(|a| &*a.value) {
            language = Language::from_tag(tag);
        }
    } else if let Some(text) = node.text_data() {
        if let Some(language) = language
            && let Some(hyphenated) = hyphenate(&text.content, language)
        {
            changes.push((id, text.content.clone(), hyphenated));
        }
        return;
    }
    for &child in &node.children {
        collect(doc, child, language, changes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_from_tags() {
        assert_eq!(Language::from_tag("es-AR"), Some(Language::SPANISH));
        assert_eq!(Language::from_tag("EN_gb"), Some(Language::ENGLISH));
        assert!(Language::from_tag("pt-BR").is_some());
        assert!(Language::from_tag("fr").is_some());
        assert!(Language::from_tag("nb").is_some());
        assert_eq!(Language::from_tag("ja"), None);
        assert_eq!(Language::from_tag("spa"), None);
    }

    #[test]
    fn hyphenates_french_and_portuguese() {
        let french = Language::from_tag("fr").unwrap();
        assert!(shown("extraordinairement", french).contains('-'));
        let portuguese = Language::from_tag("pt").unwrap();
        assert!(shown("independentemente", portuguese).contains('-'));
    }

    fn shown(text: &str, language: Language) -> String {
        hyphenate(text, language).map(|(t, _)| t).unwrap_or_else(|| text.into()).replace(SHY, "-")
    }

    #[test]
    fn hyphenates_spanish() {
        assert_eq!(
            shown("En un lugar de la Mancha, de cuyo nombre no quiero acordarme", Language::SPANISH),
            "En un lu-gar de la Man-cha, de cuyo nom-bre no quie-ro acor-dar-me"
        );
        assert_eq!(shown("¿Pequeñísimo? ¡Corazón!", Language::SPANISH), "¿Pe-que-ñí-si-mo? ¡Co-ra-zón!");
    }

    #[test]
    fn hyphenates_english() {
        assert_eq!(
            shown("It is a truth universally acknowledged", Language::ENGLISH),
            "It is a truth uni-ver-sally ac-knowl-edged"
        );
    }

    #[test]
    fn leaves_short_words_and_capitals_alone() {
        assert_eq!(hyphenate("Hola, sol. UNESCO y la ONU.", Language::SPANISH), None);
        // Hyphenated compounds and apostrophes split words.
        assert_eq!(shown("well-intentioned o’clock", Language::ENGLISH), "well-in-ten-tioned o’clock");
    }

    #[test]
    fn records_soft_hyphen_offsets() {
        let (text, positions) = hyphenate("ñandú y mariposa", Language::SPANISH).unwrap();
        assert_eq!(text, "ñan\u{AD}dú y ma\u{AD}ri\u{AD}po\u{AD}sa");
        assert!(positions.iter().all(|&p| text[p..].starts_with(SHY)));
    }

    #[test]
    fn maps_offsets_both_ways() {
        let original = "La mariposa vuela";
        let (dom, positions) = hyphenate(original, Language::SPANISH).unwrap();
        assert_eq!(dom.replace(SHY, "-"), "La ma-ri-po-sa vue-la");
        let id = NodeId::from_u64(7);
        let mut h = Hyphenation::default();
        h.nodes.insert(id, Inserted { original: original.into(), positions });
        for (offset, c) in original.char_indices() {
            let d = h.to_dom(id, offset);
            assert_eq!(dom[d..].chars().next(), Some(c), "offset {offset}");
            assert_eq!(h.to_original(id, d), offset);
        }
        assert_eq!(h.to_dom(id, original.len()), dom.len());
        // A DOM offset just before a soft hyphen maps to the same letter.
        let shy = dom.find(SHY).unwrap();
        assert_eq!(h.to_original(id, shy), h.to_original(id, shy + SHY_LEN));
    }
}
