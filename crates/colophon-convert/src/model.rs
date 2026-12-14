//! What every converter produces: a book as chapters of XHTML element trees,
//! plus metadata, images and footnotes. [`crate::epub`] writes it out.

use std::collections::{HashMap, HashSet};

/// Internal element that marks a forced page break (MOBI `<mbp:pagebreak>`).
/// The chapter splitter consumes it; it never reaches the output.
pub(crate) const PAGE_BREAK: &str = "colophon-page-break";

/// How deep converters build element trees. Deeper input is flattened to
/// text, so malformed files can't exhaust the stack.
pub(crate) const MAX_DEPTH: usize = 96;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Element(Element),
    Text(String),
}

/// An XHTML element. Names are static: converters only emit known elements.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Element {
    pub name: &'static str,
    pub attrs: Vec<(&'static str, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn new(name: &'static str) -> Self {
        Self { name, attrs: Vec::new(), children: Vec::new() }
    }

    /// Builder: adds an attribute.
    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.set_attr(name, value);
        self
    }

    /// Builder: appends a child.
    pub fn child(mut self, node: impl Into<Node>) -> Self {
        self.children.push(node.into());
        self
    }

    /// Builder: appends children.
    pub fn children(mut self, nodes: Vec<Node>) -> Self {
        self.children.extend(nodes);
        self
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
    }

    pub fn set_attr(&mut self, name: &'static str, value: impl Into<String>) {
        let value = value.into();
        match self.attrs.iter_mut().find(|(n, _)| *n == name) {
            Some(slot) => slot.1 = value,
            None => self.attrs.push((name, value)),
        }
    }

    pub fn remove_attr(&mut self, name: &str) -> Option<String> {
        let index = self.attrs.iter().position(|(n, _)| *n == name)?;
        Some(self.attrs.remove(index).1)
    }

    /// Level of an `h1`…`h6` element.
    pub fn heading_level(&self) -> Option<u8> {
        match self.name {
            "h1" => Some(1),
            "h2" => Some(2),
            "h3" => Some(3),
            "h4" => Some(4),
            "h5" => Some(5),
            "h6" => Some(6),
            _ => None,
        }
    }

    pub fn has_epub_type(&self, kind: &str) -> bool {
        self.attr("epub:type").is_some_and(|t| t.split_whitespace().any(|t| t == kind))
    }

    pub fn is_footnote(&self) -> bool {
        self.name == "aside" && (self.has_epub_type("footnote") || self.has_epub_type("endnote"))
    }

    /// Text content, with `<br>` and block boundaries as spaces.
    pub fn text(&self) -> String {
        let mut out = String::new();
        collect_text(&self.children, &mut out);
        out
    }
}

impl From<Element> for Node {
    fn from(element: Element) -> Self {
        Node::Element(element)
    }
}

impl From<String> for Node {
    fn from(text: String) -> Self {
        Node::Text(text)
    }
}

impl From<&str> for Node {
    fn from(text: &str) -> Self {
        Node::Text(text.to_string())
    }
}

/// Heading `h1`…`h6` of `level` (clamped).
pub(crate) fn heading(level: usize) -> Element {
    Element::new(["h1", "h2", "h3", "h4", "h5", "h6"][level.clamp(1, 6) - 1])
}

/// Elements whose text is apart from the text around them.
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "dt",
    "dd",
    "td",
    "th",
    "caption",
    "blockquote",
    "pre",
    "section",
    "aside",
    "article",
    "header",
    "footer",
    "figure",
    "figcaption",
    "address",
    "tr",
];

fn collect_text(nodes: &[Node], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(t) => out.push_str(t),
            Node::Element(e) if e.name == "br" => out.push(' '),
            Node::Element(e) if BLOCKS.contains(&e.name) => {
                out.push(' ');
                collect_text(&e.children, out);
                out.push(' ');
            }
            Node::Element(e) => collect_text(&e.children, out),
        }
    }
}

/// Text content of nodes, whitespace collapsed.
pub(crate) fn plain_text(nodes: &[Node]) -> String {
    let mut out = String::new();
    collect_text(nodes, &mut out);
    collapse_whitespace(&out)
}

pub(crate) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Characters other than whitespace.
pub(crate) fn text_len(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Text(t) => t.chars().filter(|c| !c.is_whitespace()).count(),
            Node::Element(e) => text_len(&e.children),
        })
        .sum()
}

/// Whether nodes show anything: text or an image.
pub(crate) fn has_content(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Text(t) => !t.trim().is_empty(),
        Node::Element(e) => matches!(e.name, "img" | "hr") || has_content(&e.children),
    })
}

/// Calls `f` on every element, parents before children.
pub(crate) fn walk(nodes: &[Node], f: &mut impl FnMut(&Element)) {
    for node in nodes {
        if let Node::Element(e) = node {
            f(e);
            walk(&e.children, f);
        }
    }
}

/// Calls `f` on every element, parents before children.
pub(crate) fn walk_mut(nodes: &mut [Node], f: &mut impl FnMut(&mut Element)) {
    for node in nodes {
        if let Node::Element(e) = node {
            f(e);
            walk_mut(&mut e.children, f);
        }
    }
}

/// Removes the elements `take` selects, anywhere in the tree, and returns them.
pub(crate) fn extract(nodes: &mut Vec<Node>, take: &impl Fn(&Element) -> bool) -> Vec<Element> {
    let mut taken = Vec::new();
    let mut kept = Vec::with_capacity(nodes.len());
    for node in nodes.drain(..) {
        match node {
            Node::Element(e) if take(&e) => taken.push(e),
            Node::Element(mut e) => {
                taken.extend(extract(&mut e.children, take));
                kept.push(Node::Element(e));
            }
            text => kept.push(text),
        }
    }
    *nodes = kept;
    taken
}

/// A converted book, before it is written as EPUB.
#[derive(Debug, Default)]
pub(crate) struct Book {
    pub title: Option<String>,
    pub authors: Vec<String>,
    /// As declared by the source (a BCP 47 tag); detected when missing.
    pub language: Option<String>,
    pub description: Option<String>,
    pub publisher: Option<String>,
    pub date: Option<String>,
    pub chapters: Vec<Chapter>,
    /// Footnotes kept apart from the text, placed after the first chapter that
    /// references them. Asides with `epub:type="footnote"` in chapters are
    /// treated the same way.
    pub notes: Vec<Note>,
    pub resources: Resources,
    /// Href of the cover image.
    pub cover: Option<String>,
    /// Table of contents; built from the headings when empty.
    pub toc: Vec<TocEntry>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Chapter {
    pub title: Option<String>,
    pub body: Vec<Node>,
}

impl Chapter {
    pub fn new(body: Vec<Node>) -> Self {
        Self { title: None, body }
    }
}

/// A footnote: its id (what note references point to) and its content (blocks).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Note {
    pub id: String,
    pub body: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TocEntry {
    pub label: String,
    /// Chapter index; when `None`, the chapter holding `fragment`.
    pub chapter: Option<usize>,
    pub fragment: Option<String>,
    pub children: Vec<TocEntry>,
}

/// Images of the book, by the key the source uses for them (a path, an id).
#[derive(Debug, Default)]
pub(crate) struct Resources {
    items: Vec<Resource>,
    by_key: HashMap<String, Option<String>>,
    hrefs: HashSet<String>,
}

#[derive(Debug)]
pub(crate) struct Resource {
    /// Path relative to the package document, e.g. `images/cover.jpg`.
    pub href: String,
    pub media_type: &'static str,
    pub data: Vec<u8>,
}

impl Resources {
    /// Adds an image and returns its href, or `None` when `data` is not an
    /// image type EPUB readers must support (JPEG, PNG, GIF, WebP, SVG).
    /// Adding the same key again returns the first href.
    pub fn add_image(&mut self, key: &str, data: Vec<u8>) -> Option<String> {
        self.add_image_with(key, || Some(data))
    }

    /// Like [`Self::add_image`], loading the data only for a new key.
    pub fn add_image_with(&mut self, key: &str, load: impl FnOnce() -> Option<Vec<u8>>) -> Option<String> {
        if let Some(known) = self.by_key.get(key) {
            return known.clone();
        }
        let href = load().and_then(|data| {
            let (media_type, ext) = image_type(&data)?;
            let href = self.unique_href(key, ext);
            self.items.push(Resource { href: href.clone(), media_type, data });
            Some(href)
        });
        if href.is_none() {
            log::debug!("skipping image {key}: missing or not a supported image type");
        }
        self.by_key.insert(key.to_string(), href.clone());
        href
    }

    pub fn items(&self) -> &[Resource] {
        &self.items
    }

    fn unique_href(&mut self, key: &str, ext: &str) -> String {
        let stem = key.rsplit(['/', '\\']).next().unwrap_or_default();
        let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
        let mut clean: String = stem
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .take(40)
            .collect();
        if clean.trim_matches('_').is_empty() {
            clean = "image".into();
        }
        let mut href = format!("images/{clean}.{ext}");
        let mut n = 2;
        while self.hrefs.contains(&href) {
            href = format!("images/{clean}-{n}.{ext}");
            n += 1;
        }
        self.hrefs.insert(href.clone());
        href
    }
}

/// Media type and file extension of an image, from its first bytes.
pub(crate) fn image_type(data: &[u8]) -> Option<(&'static str, &'static str)> {
    if data.starts_with(b"\xFF\xD8\xFF") {
        Some(("image/jpeg", "jpg"))
    } else if data.starts_with(b"\x89PNG\r\n\x1A\n") {
        Some(("image/png", "png"))
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else if data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some(("image/webp", "webp"))
    } else if is_svg(data) {
        Some(("image/svg+xml", "svg"))
    } else {
        None
    }
}

fn is_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    if !head.windows(4).any(|w| w == b"<svg") {
        return false;
    }
    let Ok(text) = std::str::from_utf8(data) else { return false };
    roxmltree::Document::parse(text.trim_start_matches('\u{feff}'))
        .is_ok_and(|doc| doc.root_element().tag_name().name() == "svg")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_get_unique_hrefs() {
        let png = b"\x89PNG\r\n\x1A\nrest".to_vec();
        let mut resources = Resources::default();
        assert_eq!(resources.add_image("a/pic.png", png.clone()).as_deref(), Some("images/pic.png"));
        assert_eq!(resources.add_image("b/pic.png", png.clone()).as_deref(), Some("images/pic-2.png"));
        assert_eq!(resources.add_image("a/pic.png", png).as_deref(), Some("images/pic.png"));
        assert_eq!(resources.add_image("x.bmp", b"BM....".to_vec()), None);
        assert_eq!(resources.items().len(), 2);
    }

    #[test]
    fn extracts_nested_elements() {
        let mut nodes = vec![Node::Element(
            Element::new("p").child("a").child(Element::new("aside").with("id", "n1")).child("b"),
        )];
        let taken = extract(&mut nodes, &|e| e.name == "aside");
        assert_eq!(taken.len(), 1);
        assert_eq!(plain_text(&nodes), "ab");
    }
}
