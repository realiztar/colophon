//! Plain text of content documents.
//!
//! Used for search and for layout-independent positions: a reading position is
//! also stored as "non-whitespace characters before this point in the book",
//! which survives font, margin and screen changes and gives a stable percentage.
//! Whitespace is not counted because its rendering depends on CSS (`white-space`)
//! and on how a document is indented, not on the text a reader sees.

use roxmltree::Node;

use crate::book::Book;
use crate::cfi::roxml;
use crate::error::{Error, Result};

/// Elements whose content never renders as text.
const SKIPPED: &[&str] = &["head", "script", "style", "template", "rp", "rt"];

/// Elements that start a new line in the extracted text.
pub(crate) const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "br",
    "caption",
    "dd",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "td",
    "th",
    "tr",
    "ul",
];

/// Size of a text, for progress and reading-time statistics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextStats {
    /// Characters other than whitespace.
    pub chars: usize,
    pub words: usize,
}

impl TextStats {
    pub fn of(text: &str) -> Self {
        Self {
            chars: text.chars().filter(|c| !c.is_whitespace()).count(),
            words: text.split_whitespace().count(),
        }
    }
}

impl std::ops::Add for TextStats {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self { chars: self.chars + other.chars, words: self.words + other.words }
    }
}

/// Extracts the text of an XHTML document: one line per block, whitespace collapsed
/// except inside `<pre>`.
pub fn plain_text(xhtml: &str) -> std::result::Result<String, roxmltree::Error> {
    let source = roxml::xml_compatible(xhtml);
    let doc = roxml::parse(&source)?;
    let root = doc.root_element();
    let body = root.children().find(|n| n.has_tag_name("body")).unwrap_or(root);
    let mut out = String::new();
    collect(body, false, &mut out);
    let lines: Vec<&str> = out
        .lines()
        .map(|l| l.trim_matches(|c: char| c.is_ascii_whitespace()))
        .filter(|l| !l.is_empty())
        .collect();
    Ok(lines.join("\n"))
}

/// Appends the text of `node` to `out`, one line per block.
pub(crate) fn collect(node: Node<'_, '_>, preformatted: bool, out: &mut String) {
    for child in node.children() {
        if child.is_text() {
            let text = child.text().unwrap_or_default();
            if preformatted {
                out.push_str(text);
            } else {
                push_collapsed(text, out);
            }
        } else if child.is_element() {
            let name = child.tag_name().name();
            if SKIPPED.contains(&name) {
                continue;
            }
            let block = BLOCKS.contains(&name);
            if block {
                out.push('\n');
            }
            collect(child, preformatted || name == "pre", out);
            if block {
                out.push('\n');
            }
        }
    }
}

fn push_collapsed(text: &str, out: &mut String) {
    // CSS collapses only ASCII whitespace: a no-break space (U+00A0) is kept.
    let is_space = |c: char| c.is_ascii_whitespace();
    let mut pending_space = text.starts_with(is_space);
    for word in text.split(is_space).filter(|w| !w.is_empty()) {
        if pending_space && !out.is_empty() && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
        out.push_str(word);
        pending_space = true;
    }
    if text.ends_with(is_space) && !text.trim_matches(is_space).is_empty() {
        out.push(' ');
    }
}

impl Book {
    /// Plain text of spine item `index`.
    pub fn text(&self, index: usize) -> Result<String> {
        let source = self.document(index)?;
        // `document` checked that `index` is in the spine.
        plain_text(&source)
            .map_err(|e| Error::Xml { path: self.spine()[index].path.clone(), message: e.to_string() })
    }

    /// Plain text of the element with id `id` in spine item `index`: a note,
    /// say. When the element holds no text (an empty anchor before the
    /// note), the text of the block around it.
    pub fn text_of_id(&self, index: usize, id: &str) -> Result<Option<String>> {
        let source = self.document(index)?;
        let source = roxml::xml_compatible(&source);
        let doc = roxml::parse(&source)
            .map_err(|e| Error::Xml { path: self.spine()[index].path.clone(), message: e.to_string() })?;
        let Some(mut node) = doc
            .descendants()
            .find(|n| n.is_element() && n.attributes().any(|a| a.name() == "id" && a.value() == id))
        else {
            return Ok(None);
        };
        loop {
            let mut out = String::new();
            collect(node, false, &mut out);
            let text: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            // Without the arrow back to the text that notes often end with.
            let text =
                text.join("\n").trim_matches(['↩', '↑', '⤴', '\u{fe0e}', '\u{fe0f}', ' ', '\n']).to_string();
            if text.chars().filter(|c| c.is_alphanumeric()).count() > 3 {
                return Ok(Some(text));
            }
            match node.parent_element() {
                Some(parent) if !parent.has_tag_name("body") => node = parent,
                _ => return Ok((!text.is_empty()).then_some(text)),
            }
        }
    }

    /// Text size of every spine item, in reading order. Documents that fail to
    /// parse count as empty (and are reported in the log).
    pub fn text_stats(&self) -> Vec<TextStats> {
        (0..self.spine().len())
            .map(|i| match self.text(i) {
                Ok(text) => TextStats::of(&text),
                Err(e) => {
                    log::warn!("skipping unparseable document: {e}");
                    TextStats::default()
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_blocks_and_collapses_whitespace() {
        let xhtml = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title><style>p{}</style></head>
<body>
  <h1>Capítulo   I</h1>
  <p>En un lugar de la <em>Mancha</em>,
     de cuyo nombre&nbsp;no quiero acordarme…</p>
  <p>—¿Qué? <ruby>漢<rt>kan</rt></ruby>dijo.</p>
  <pre>  línea 1
  línea 2</pre>
</body></html>"#;
        let text = plain_text(xhtml).unwrap();
        assert_eq!(
            text,
            "Capítulo I\nEn un lugar de la Mancha, de cuyo nombre\u{a0}no quiero acordarme…\n—¿Qué? 漢dijo.\nlínea 1\nlínea 2"
        );
    }

    #[test]
    fn counts_characters_and_words() {
        let stats = TextStats::of("¡Ñandú! dijo\n¿Qué?");
        assert_eq!(stats, TextStats { chars: 16, words: 3 });
    }
}
