//! Runs of formatted text, as DOCX and RTF store them: joined by format and
//! wrapped in `strong`, `em`… once a paragraph is complete.

use crate::model::{Element, Node};

/// Character formatting of a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Format {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub small_caps: bool,
}

/// A piece of a paragraph: formatted text, or a ready node (link, image…).
#[derive(Debug)]
pub(crate) enum Piece {
    Text(Format, String),
    Node(Node),
}

/// Wraps the pieces from `start` in a link when the field is a `HYPERLINK`.
pub(crate) fn wrap_hyperlink(instruction: &str, pieces: &mut Vec<Piece>, start: usize) {
    let mut words = instruction.split_whitespace();
    if words.next() != Some("HYPERLINK") || start > pieces.len() {
        return;
    }
    let mut href = None;
    let mut anchor = false;
    let rest: Vec<&str> = words.collect();
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "\\l" => anchor = true,
            s if s.starts_with('\\') => {}
            s => {
                if href.is_none() {
                    href = Some(s.trim_matches('"').to_string());
                }
            }
        }
        i += 1;
    }
    let Some(target) = href.filter(|h| !h.is_empty()) else { return };
    let href = if anchor { format!("#{target}") } else { target };
    let Some(href) = super::html::default_link(&href) else { return };
    let inner: Vec<Piece> = pieces.drain(start..).collect();
    let content = group(inner);
    pieces.push(Piece::Node(Element::new("a").with("href", href).children(content).into()));
}

/// Joins runs with the same formatting and wraps them in their elements.
pub(crate) fn group(pieces: Vec<Piece>) -> Vec<Node> {
    let mut out = Vec::new();
    let mut current: Option<(Format, String)> = None;
    let flush = |current: &mut Option<(Format, String)>, out: &mut Vec<Node>| {
        if let Some((format, text)) = current.take() {
            out.push(wrap(format, text));
        }
    };
    for piece in pieces {
        match piece {
            Piece::Text(format, text) => match &mut current {
                Some((f, existing)) if *f == format => existing.push_str(&text),
                _ => {
                    flush(&mut current, &mut out);
                    current = Some((format, text));
                }
            },
            Piece::Node(node) => {
                flush(&mut current, &mut out);
                out.push(node);
            }
        }
    }
    flush(&mut current, &mut out);
    out
}

fn wrap(format: Format, text: String) -> Node {
    let mut node = Node::Text(text);
    let mut wrap_in = |name: &'static str, on: bool| {
        if on {
            node = Element::new(name).child(std::mem::replace(&mut node, Node::Text(String::new()))).into();
        }
    };
    wrap_in("s", format.strike);
    wrap_in("u", format.underline);
    wrap_in("em", format.italic);
    wrap_in("strong", format.bold);
    wrap_in("sup", format.superscript);
    wrap_in("sub", format.subscript && !format.superscript);
    if format.small_caps {
        node = Element::new("span").with("style", "font-variant: small-caps").child(node).into();
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyperlink_fields() {
        let plain = Format::default();
        let mut pieces = vec![Piece::Text(plain, "see ".into()), Piece::Text(plain, "site".into())];
        wrap_hyperlink(" HYPERLINK \"https://example.org\" \\o \"tip\"", &mut pieces, 1);
        let nodes = group(pieces);
        assert!(matches!(&nodes[1], Node::Element(a) if a.attr("href") == Some("https://example.org")));
    }

    #[test]
    fn joins_runs_by_format() {
        let bold = Format { bold: true, ..Format::default() };
        let pieces = vec![
            Piece::Text(bold, "a".into()),
            Piece::Text(bold, "b".into()),
            Piece::Text(Format::default(), "c".into()),
        ];
        let mut out = String::new();
        crate::xml::write_nodes(&group(pieces), &mut out);
        assert_eq!(out, "<strong>ab</strong>c");
    }
}
