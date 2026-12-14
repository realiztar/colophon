//! Writing model nodes as well-formed XHTML.

use crate::model::{Element, Node};

/// Elements written as `<x/>`; every other element gets an end tag, even
/// when empty, since an HTML parser reads `<a/>` as an open tag.
const VOID: &[&str] = &["br", "hr", "img", "col", "wbr"];

/// Elements followed by a line break in the output, for readability.
const BLOCK: &[&str] = &[
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "ul",
    "ol",
    "dl",
    "dt",
    "dd",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "caption",
    "blockquote",
    "section",
    "aside",
    "article",
    "header",
    "footer",
    "figure",
    "figcaption",
    "hr",
    "pre",
    "address",
    "nav",
];

/// Appends `text` escaped for XML content.
pub(crate) fn escape_text(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
}

/// Appends `text` escaped for a double-quoted attribute.
pub(crate) fn escape_attr(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            '\r' => {}
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
}

/// `text` escaped for XML content.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    escape_text(text, &mut out);
    out
}

/// `text` escaped for an attribute value.
pub(crate) fn escape_attribute(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    escape_attr(text, &mut out);
    out
}

/// Characters XML 1.0 allows.
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

pub(crate) fn write_nodes(nodes: &[Node], out: &mut String) {
    write_nodes_in(nodes, false, out);
}

fn write_nodes_in(nodes: &[Node], pre: bool, out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => escape_text(text, out),
            Node::Element(e) => write_element(e, pre, out),
        }
    }
}

fn write_element(e: &Element, pre: bool, out: &mut String) {
    out.push('<');
    out.push_str(e.name);
    for (name, value) in &e.attrs {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        escape_attr(value, out);
        out.push('"');
    }
    if VOID.contains(&e.name) {
        out.push_str("/>");
    } else {
        out.push('>');
        let pre = pre || e.name == "pre";
        write_nodes_in(&e.children, pre, out);
        out.push_str("</");
        out.push_str(e.name);
        out.push('>');
    }
    if !pre && BLOCK.contains(&e.name) {
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_closes() {
        let p = Element::new("p")
            .with("title", "a \"b\" & <c>")
            .child("x < y & z\u{1}")
            .child(Element::new("br"))
            .child(Element::new("a").with("id", "n"));
        let mut out = String::new();
        write_nodes(&[p.into()], &mut out);
        assert_eq!(
            out,
            "<p title=\"a &quot;b&quot; &amp; &lt;c&gt;\">x &lt; y &amp; z<br/><a id=\"n\"></a></p>\n"
        );
    }

    #[test]
    fn keeps_preformatted_text_as_is() {
        let pre = Element::new("pre").child(Element::new("code").child("a\n  b"));
        let mut out = String::new();
        write_nodes(&[pre.into()], &mut out);
        assert_eq!(out, "<pre><code>a\n  b</code></pre>\n");
    }
}
