//! [`CfiDom`] for chapters parsed with roxmltree, plus a forgiving XHTML loader.

use std::borrow::Cow;

use roxmltree::{Document, NodeId, ParsingOptions};

use super::dom::{CfiDom, NodeKind};
use crate::entities::HTML4_ENTITIES;

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

impl CfiDom for Document<'_> {
    type Node = NodeId;

    fn root_element(&self) -> Option<NodeId> {
        Some(Document::root_element(self).id())
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.get_node(node)?.parent().map(|n| n.id())
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.get_node(node).map(|n| n.children().map(|c| c.id()).collect()).unwrap_or_default()
    }

    fn kind(&self, node: NodeId) -> NodeKind {
        match self.get_node(node) {
            Some(n) if n.is_element() => NodeKind::Element,
            Some(n) if n.is_text() => NodeKind::Text,
            _ => NodeKind::Other,
        }
    }

    fn text(&self, node: NodeId) -> &str {
        match self.get_node(node) {
            Some(n) if n.is_text() => n.text().unwrap_or_default(),
            _ => "",
        }
    }

    fn id(&self, node: NodeId) -> Option<&str> {
        let n = self.get_node(node)?;
        n.attribute("id").or_else(|| n.attribute((XML_NS, "id")))
    }

    fn element_by_id(&self, id: &str) -> Option<NodeId> {
        self.descendants()
            .find(|n| {
                n.is_element() && (n.attribute("id") == Some(id) || n.attribute((XML_NS, "id")) == Some(id))
            })
            .map(|n| n.id())
    }
}

/// Parsing options for EPUB content documents (DOCTYPEs are common).
pub fn parsing_options<'input>() -> ParsingOptions<'input> {
    ParsingOptions { allow_dtd: true, ..ParsingOptions::default() }
}

/// Parses an XHTML content document, as text already passed through [`xml_compatible`].
pub fn parse(text: &str) -> Result<Document<'_>, roxmltree::Error> {
    Document::parse_with_options(text, parsing_options())
}

/// Makes XHTML parseable by a strict XML parser: replaces HTML named entities
/// (`&nbsp;`, `&mdash;`…), which XHTML 1.x content may use through its DTD but
/// XML parsers don't know, with numeric references. Borrows when nothing changes.
pub fn xml_compatible(source: &str) -> Cow<'_, str> {
    if !source.contains('&') {
        return Cow::Borrowed(source);
    }
    let mut out: Option<String> = None;
    let mut last = 0;
    let bytes = source.as_bytes();
    let mut i = 0;
    while let Some(rel) = source[i..].find('&') {
        let start = i + rel;
        let name_end = source[start + 1..]
            .find(|c: char| !c.is_ascii_alphanumeric())
            .map(|e| start + 1 + e)
            .unwrap_or(source.len());
        i = start + 1;
        if name_end >= source.len() || bytes[name_end] != b';' || name_end == start + 1 {
            continue;
        }
        let name = &source[start + 1..name_end];
        if matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") {
            continue;
        }
        if let Some((_, cp)) = HTML4_ENTITIES.iter().find(|(n, _)| *n == name) {
            let buf = out.get_or_insert_with(|| String::with_capacity(source.len()));
            buf.push_str(&source[last..start]);
            buf.push_str(&format!("&#{cp};"));
            last = name_end + 1;
            i = last;
        }
    }
    match out {
        Some(mut buf) => {
            buf.push_str(&source[last..]);
            Cow::Owned(buf)
        }
        None => Cow::Borrowed(source),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cfi::dom::{DomPoint, generate, resolve};
    use crate::cfi::{Cfi, CfiPath};

    /// The content document used by the examples of the EPUB CFI specification.
    const SPEC_CHAPTER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
<title>…</title>
</head>
<body id="body01">
<p>…</p><p>…</p><p>…</p><p>…</p>
<p id="para05">xxx<em>yyy</em>0123456789</p>
<p>…</p>
<p>…</p>
<img id="svgimg" src="foo.svg" alt="…"/>
<p>…</p>
<p>…</p>
</body>
</html>"#;

    fn doc(text: &str) -> Document<'_> {
        Document::parse_with_options(text, parsing_options()).expect("valid XML")
    }

    fn content_steps(cfi: &str) -> (Vec<crate::cfi::Step>, Option<crate::cfi::Offset>) {
        let cfi: Cfi = cfi.parse().unwrap();
        let CfiPath { segments, offset } = cfi.path;
        (segments[1].clone(), offset)
    }

    #[test]
    fn resolves_spec_examples() {
        let d = doc(SPEC_CHAPTER);
        // "/4[body01]/10[para05]/3:10" → the '0' after "yyy" … the 10th character
        // of the text run after <em>, i.e. the end of "0123456789".
        let (steps, offset) = content_steps("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/3:10)");
        let point = resolve(&d, &steps, offset.as_ref()).unwrap();
        let DomPoint::Text { node, offset } = point else { panic!("expected text") };
        let text = d.get_node(node).unwrap().text().unwrap();
        assert_eq!(text, "0123456789");
        assert_eq!(offset, 10);

        // "/2/1:3" inside <em>: after "yyy".
        let (steps, offset) = content_steps("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/2/1:3)");
        let DomPoint::Text { node, offset } = resolve(&d, &steps, offset.as_ref()).unwrap() else {
            panic!("expected text")
        };
        assert_eq!(d.get_node(node).unwrap().text(), Some("yyy"));
        assert_eq!(offset, 3);

        // "/16[svgimg]" is the img element.
        let (steps, offset) = content_steps("epubcfi(/6/4[chap01ref]!/4[body01]/16[svgimg])");
        let DomPoint::Element(node) = resolve(&d, &steps, offset.as_ref()).unwrap() else {
            panic!("expected element")
        };
        assert_eq!(d.get_node(node).unwrap().attribute("id"), Some("svgimg"));
    }

    #[test]
    fn generates_spec_examples() {
        let d = doc(SPEC_CHAPTER);
        let para = d.descendants().find(|n| n.attribute("id") == Some("para05")).unwrap();
        let tail = para.last_child().unwrap(); // "0123456789"
        let (steps, offset) = generate(&d, DomPoint::Text { node: tail.id(), offset: 10 }).unwrap();
        let path = CfiPath::new(vec![steps], offset);
        assert_eq!(path.to_string(), "/4[body01]/10[para05]/3:10");

        let em_text = para.children().find(|n| n.is_element()).unwrap().first_child().unwrap();
        let (steps, offset) = generate(&d, DomPoint::Text { node: em_text.id(), offset: 3 }).unwrap();
        assert_eq!(CfiPath::new(vec![steps], offset).to_string(), "/4[body01]/10[para05]/2/1:3");
    }

    #[test]
    fn stale_index_is_corrected_by_id_assertion() {
        let d = doc(SPEC_CHAPTER);
        // Index 12 is wrong (para05 is the 5th element child), the assertion fixes it.
        let (steps, offset) = content_steps("epubcfi(/6/4!/4[body01]/12[para05]/3:2)");
        let DomPoint::Text { node, offset } = resolve(&d, &steps, offset.as_ref()).unwrap() else {
            panic!("expected text")
        };
        assert_eq!(d.get_node(node).unwrap().text(), Some("0123456789"));
        assert_eq!(offset, 2);
    }

    #[test]
    fn round_trips_every_character_position() {
        let source = "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body>\n<p>Él dijo: «¿Qué?» <i>¡Ñandú!</i> fin.</p>\n<p>Second <b>bold <i>nested</i></b> 📖 tail</p>\n</body></html>";
        let d = doc(source);
        let mut checked = 0;
        for node in d.descendants().filter(|n| n.is_text()) {
            let text = node.text().unwrap();
            for (offset, _) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
                let point = DomPoint::Text { node: node.id(), offset };
                let (steps, cfi_offset) = generate(&d, point).unwrap();
                let back = resolve(&d, &steps, cfi_offset.as_ref()).unwrap();
                // A position at the end of a text node may resolve to the same place.
                assert_eq!(back, point, "round trip of {point:?} via {steps:?} {cfi_offset:?}");
                checked += 1;
            }
        }
        assert!(checked > 50);
    }

    #[test]
    fn replaces_html_entities() {
        let fixed = xml_compatible("a&nbsp;b &amp; c&mdash;d &iquest;e? &unknown; &#233;");
        assert_eq!(fixed, "a&#160;b &amp; c&#8212;d &#191;e? &unknown; &#233;");
        assert!(matches!(xml_compatible("plain &amp; text"), Cow::Borrowed(_)));
    }
}
