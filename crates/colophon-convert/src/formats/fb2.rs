//! FictionBook 2 (also zipped): metadata from `title-info`, a chapter per
//! section, images from `<binary>`, and the `notes` body as popup footnotes.

use std::collections::HashMap;

use roxmltree::Node as XmlNode;

use super::xmldoc::{attr, child, children, text, with_document};
use super::zipfile::Archive;
use crate::model::{
    Book, Chapter, Element, MAX_DEPTH, Node, Note, has_content, heading, plain_text, text_len,
};
use crate::{Error, Result};

const FORMAT: &str = "FB2";

/// Sections longer than this (in characters) are split into their subsections.
const SPLIT_ABOVE: usize = 30_000;

pub(crate) fn convert(bytes: &[u8]) -> Result<Book> {
    let unzipped;
    let bytes = if bytes.starts_with(b"PK\x03\x04") {
        let mut archive = Archive::open(bytes, FORMAT)?;
        let name = archive
            .names()
            .iter()
            .find(|n| n.to_ascii_lowercase().ends_with(".fb2"))
            .cloned()
            .ok_or_else(|| Error::unreadable(FORMAT, "the zip holds no .fb2 file"))?;
        unzipped =
            archive.read(&name).ok_or_else(|| Error::unreadable(FORMAT, "unreadable entry in the zip"))?;
        &unzipped[..]
    } else {
        bytes
    };
    let label = crate::text::xml_declared_encoding(bytes);
    let text = crate::text::decode_as(bytes, label.as_deref());
    with_document(&text, FORMAT, |doc| {
        let root = doc.root_element();
        if root.tag_name().name() != "FictionBook" {
            return Err(Error::unreadable(FORMAT, "the root element is not <FictionBook>"));
        }
        Ok(Reader::new(root).read(root))
    })
}

struct Reader<'a, 'i> {
    book: Book,
    binaries: HashMap<&'a str, XmlNode<'a, 'i>>,
}

impl<'a, 'i> Reader<'a, 'i> {
    fn new(root: XmlNode<'a, 'i>) -> Self {
        let binaries = children(root, "binary").filter_map(|b| Some((attr(b, "id")?, b))).collect();
        Self { book: Book::default(), binaries }
    }

    fn read(mut self, root: XmlNode<'a, 'i>) -> Book {
        if let Some(description) = child(root, "description") {
            self.metadata(description);
        }
        let mut main = true;
        for body in children(root, "body") {
            let name = attr(body, "name").unwrap_or_default().to_ascii_lowercase();
            if !main && (name.contains("note") || name.contains("comment") || name.contains("footnote")) {
                self.notes(body, 0);
            } else {
                self.body(body);
                main = false;
            }
        }
        self.book
    }

    fn metadata(&mut self, description: XmlNode<'a, 'i>) {
        if let Some(info) = child(description, "title-info") {
            self.book.title = child(info, "book-title").map(|t| collapse(&text(t))).filter(|t| !t.is_empty());
            for author in children(info, "author") {
                let part = |name| child(author, name).map(|n| collapse(&text(n))).unwrap_or_default();
                let full = [part("first-name"), part("middle-name"), part("last-name")]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let name = if full.is_empty() { part("nickname") } else { full };
                if !name.is_empty() {
                    self.book.authors.push(name);
                }
            }
            self.book.language = child(info, "lang").map(|l| text(l).trim().to_string());
            if let Some(annotation) = child(info, "annotation") {
                let blocks = self.blocks(annotation, 1);
                let paragraphs: Vec<String> = blocks
                    .iter()
                    .map(|b| plain_text(std::slice::from_ref(b)))
                    .filter(|t| !t.is_empty())
                    .collect();
                self.book.description = Some(paragraphs.join("\n")).filter(|d| !d.is_empty());
            }
            if let Some(date) = child(info, "date") {
                self.book.date = attr(date, "value").map(str::to_string).or_else(|| Some(text(date)));
            }
            let cover =
                child(info, "coverpage").and_then(|c| child(c, "image")).and_then(|i| self.image_href(i));
            self.book.cover = cover;
        }
        if let Some(publish) = child(description, "publish-info") {
            self.book.publisher = child(publish, "publisher").map(|p| collapse(&text(p)));
            if self.book.date.is_none() {
                self.book.date = child(publish, "year").map(|y| text(y).trim().to_string());
            }
        }
    }

    /// The main body: a front chapter (its title, epigraphs) then sections.
    fn body(&mut self, body: XmlNode<'a, 'i>) {
        let mut front = Vec::new();
        for node in body.children().filter(XmlNode::is_element) {
            match node.tag_name().name() {
                "section" => {
                    if has_content(&front) {
                        self.book.chapters.push(Chapter::new(std::mem::take(&mut front)));
                    }
                    self.section(node, 1);
                }
                "title" => front
                    .push(Element::new("div").with("class", "title").children(self.title_lines(node)).into()),
                _ => front.extend(self.block(node, 1)),
            }
        }
        if has_content(&front) {
            self.book.chapters.push(Chapter::new(front));
        }
    }

    /// A section as one chapter, or, when long, as its opening and a chapter
    /// per subsection.
    fn section(&mut self, section: XmlNode<'a, 'i>, depth: usize) {
        let body = self.section_nodes(section, depth);
        let split =
            depth < 3 && children(section, "section").next().is_some() && text_len(&body) > SPLIT_ABOVE;
        if !split {
            self.book.chapters.push(Chapter::new(body));
            return;
        }
        let mut lead: Vec<Node> =
            attr(section, "id").map(|id| Element::new("a").with("id", id).into()).into_iter().collect();
        let mut started = false;
        for node in section.children().filter(XmlNode::is_element) {
            if node.tag_name().name() == "section" {
                let first = self.book.chapters.len();
                let opening = std::mem::take(&mut lead);
                let carry = !started && !has_content(&opening);
                if !started && !carry {
                    self.book.chapters.push(Chapter::new(opening.clone()));
                }
                started = true;
                self.section(node, depth + 1);
                if carry && let Some(chapter) = self.book.chapters.get_mut(first) {
                    chapter.body.splice(0..0, opening);
                }
            } else if !started {
                lead.extend(self.section_child(node, depth));
            } else {
                // Content after the subsections joins the last chapter.
                let nodes = self.section_child(node, depth);
                if let Some(last) = self.book.chapters.last_mut() {
                    last.body.extend(nodes);
                }
            }
        }
    }

    /// A section's content, subsections included, as nodes.
    fn section_nodes(&mut self, section: XmlNode<'a, 'i>, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        for node in section.children().filter(XmlNode::is_element) {
            if node.tag_name().name() == "section" {
                if depth >= MAX_DEPTH {
                    out.push(Element::new("p").child(collapse(&text(node))).into());
                } else {
                    out.extend(self.section_nodes(node, depth + 1));
                }
            } else {
                out.extend(self.section_child(node, depth));
            }
        }
        // The section's id goes on its first element.
        if let Some(id) = attr(section, "id") {
            match out.first_mut() {
                Some(Node::Element(first)) if first.attr("id").is_none() => first.set_attr("id", id),
                _ => out.insert(0, Element::new("a").with("id", id).into()),
            }
        }
        out
    }

    fn section_child(&mut self, node: XmlNode<'a, 'i>, depth: usize) -> Vec<Node> {
        if node.tag_name().name() == "title" {
            let mut h = heading(depth).children(self.title_lines(node));
            if let Some(id) = attr(node, "id") {
                h.set_attr("id", id);
            }
            return vec![h.into()];
        }
        self.block(node, depth)
    }

    /// The lines of a `<title>`, joined by line breaks.
    fn title_lines(&mut self, title: XmlNode<'a, 'i>) -> Vec<Node> {
        let mut out = Vec::new();
        for p in title.children().filter(XmlNode::is_element) {
            if p.tag_name().name() == "p" {
                if !out.is_empty() {
                    out.push(Element::new("br").into());
                }
                out.extend(self.inline(p, 0));
            }
        }
        out
    }

    /// Block content: paragraphs, poems, epigraphs, tables, images.
    fn block(&mut self, node: XmlNode<'a, 'i>, depth: usize) -> Vec<Node> {
        let name = node.tag_name().name();
        let with_id = |mut e: Element| {
            if let Some(id) = attr(node, "id") {
                e.set_attr("id", id);
            }
            e
        };
        let class_p = |class: &str, this: &mut Self| -> Vec<Node> {
            vec![with_id(Element::new("p").with("class", class).children(this.inline(node, 0))).into()]
        };
        match name {
            "p" => vec![with_id(Element::new("p").children(self.inline(node, 0))).into()],
            "empty-line" => vec![Element::new("p").with("class", "empty-line").child("\u{a0}").into()],
            "subtitle" => class_p("subtitle", self),
            "text-author" | "date" => class_p("text-author", self),
            "v" => class_p("verse", self),
            "image" => match self.image(node) {
                Some(img) => vec![with_id(Element::new("div").with("class", "image").child(img)).into()],
                None => Vec::new(),
            },
            "title" => {
                vec![Element::new("p").with("class", "subtitle").children(self.title_lines(node)).into()]
            }
            "poem" | "stanza" | "epigraph" | "cite" | "annotation" => {
                let (tag, class) = match name {
                    "epigraph" => ("blockquote", "epigraph"),
                    "cite" => ("blockquote", "cite"),
                    other => ("div", other),
                };
                let inner = self.blocks(node, depth + 1);
                vec![with_id(Element::new(tag).with("class", class).children(inner)).into()]
            }
            "table" => vec![with_id(self.table(node)).into()],
            "section" => self.section_nodes(node, depth + 1),
            _ => self.blocks(node, depth + 1),
        }
    }

    fn blocks(&mut self, node: XmlNode<'a, 'i>, depth: usize) -> Vec<Node> {
        if depth > MAX_DEPTH {
            return vec![Element::new("p").child(collapse(&text(node))).into()];
        }
        node.children().filter(XmlNode::is_element).flat_map(|c| self.block(c, depth)).collect()
    }

    fn table(&mut self, table: XmlNode<'a, 'i>) -> Element {
        let mut out = Element::new("table");
        for row in children(table, "tr") {
            let mut tr = Element::new("tr");
            for cell in row.children().filter(|c| matches!(c.tag_name().name(), "td" | "th")) {
                let mut td = Element::new(if cell.tag_name().name() == "th" { "th" } else { "td" });
                for (from, to) in [("colspan", "colspan"), ("rowspan", "rowspan")] {
                    if let Some(v) = attr(cell, from).filter(|v| v.parse::<u32>().is_ok_and(|n| n > 1)) {
                        td.set_attr(to, v);
                    }
                }
                if let Some(align @ ("center" | "right")) = attr(cell, "align") {
                    td.set_attr("style", format!("text-align: {align}"));
                }
                tr.children.push(td.children(self.inline(cell, 0)).into());
            }
            out.children.push(tr.into());
        }
        out
    }

    /// Inline content of a paragraph.
    fn inline(&mut self, node: XmlNode<'a, 'i>, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        for c in node.children() {
            if c.is_text() {
                out.push(Node::Text(c.text().unwrap_or_default().to_string()));
                continue;
            }
            if !c.is_element() {
                continue;
            }
            if depth > MAX_DEPTH {
                out.push(Node::Text(text(c)));
                continue;
            }
            let wrap = |tag: &'static str, this: &mut Self| -> Node {
                Element::new(tag).children(this.inline(c, depth + 1)).into()
            };
            match c.tag_name().name() {
                "strong" => out.push(wrap("strong", self)),
                "emphasis" => out.push(wrap("em", self)),
                "strikethrough" => out.push(wrap("s", self)),
                "sub" => out.push(wrap("sub", self)),
                "sup" => out.push(wrap("sup", self)),
                "code" => out.push(wrap("code", self)),
                "image" => out.extend(self.image(c)),
                "a" => out.push(self.link(c, depth)),
                _ => out.extend(self.inline(c, depth + 1)),
            }
        }
        out
    }

    fn link(&mut self, a: XmlNode<'a, 'i>, depth: usize) -> Node {
        let content = self.inline(a, depth + 1);
        let href = attr(a, "href").map(str::trim).unwrap_or_default();
        let note = attr(a, "type") == Some("note");
        let lower = href.to_ascii_lowercase();
        if !(href.starts_with('#')
            || lower.starts_with("http:")
            || lower.starts_with("https:")
            || lower.starts_with("mailto:"))
        {
            return Element::new("span").children(content).into();
        }
        let link = Element::new("a").with("href", href).children(content);
        if note {
            let link = link.with("epub:type", "noteref");
            let short = plain_text(&link.children).chars().count() <= 6;
            return if short { Element::new("sup").child(link).into() } else { link.into() };
        }
        link.into()
    }

    /// The href of an image's binary in the book.
    fn image_href(&mut self, image: XmlNode<'a, 'i>) -> Option<String> {
        let id = attr(image, "href")?.trim().trim_start_matches('#');
        let binary = *self.binaries.get(id)?;
        self.book.resources.add_image_with(id, || Some(crate::base64::decode(&text(binary))))
    }

    fn image(&mut self, image: XmlNode<'a, 'i>) -> Option<Node> {
        let src = self.image_href(image)?;
        let alt = attr(image, "alt").or_else(|| attr(image, "title")).unwrap_or_default();
        Some(Element::new("img").with("src", src).with("alt", alt).into())
    }

    /// Sections of a notes body with an id become footnotes (their titles,
    /// usually just the number, are left out).
    fn notes(&mut self, node: XmlNode<'a, 'i>, depth: usize) {
        for section in children(node, "section") {
            let nested = children(section, "section").next().is_some();
            match attr(section, "id") {
                Some(id) if !nested || depth >= MAX_DEPTH => {
                    let body = section
                        .children()
                        .filter(|c| c.is_element() && c.tag_name().name() != "title")
                        .flat_map(|c| self.block(c, 1))
                        .collect();
                    self.book.notes.push(Note { id: id.to_string(), body });
                }
                _ if depth < MAX_DEPTH => self.notes(section, depth + 1),
                _ => {}
            }
        }
    }
}

fn collapse(text: &str) -> String {
    crate::model::collapse_whitespace(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<description><title-info><author><first-name>Ana</first-name><last-name>Pérez</last-name></author>
<book-title>El faro</book-title><lang>es</lang><coverpage><image l:href="#c.png"/></coverpage></title-info></description>
<body><title><p>El faro</p></title>
<section><title><p>Uno</p></title><p>Texto<a l:href="#n1" type="note">1</a> con <emphasis>énfasis</emphasis>.</p></section>
<section><title><p>Dos</p></title><poem><stanza><v>Verso</v></stanza></poem></section>
</body>
<body name="notes"><section id="n1"><title><p>1</p></title><p>La nota.</p></section></body>
<binary id="c.png" content-type="image/png">iVBORw0KGgo=</binary>
</FictionBook>"##;

    #[test]
    fn reads_sections_notes_and_cover() {
        let book = convert(SAMPLE.as_bytes()).unwrap();
        assert_eq!(book.title.as_deref(), Some("El faro"));
        assert_eq!(book.authors, ["Ana Pérez"]);
        assert_eq!(book.language.as_deref(), Some("es"));
        assert_eq!(book.cover.as_deref(), Some("images/c.png"));
        assert_eq!(book.chapters.len(), 3);
        assert_eq!(plain_text(&book.chapters[1].body), "Uno Texto1 con énfasis.");
        assert_eq!(book.notes.len(), 1);
        assert_eq!(plain_text(&book.notes[0].body), "La nota.");
    }

    #[test]
    fn decodes_windows_1251() {
        let mut bytes =
            b"<?xml version=\"1.0\" encoding=\"windows-1251\"?><FictionBook><body><section><p>".to_vec();
        bytes.extend(b"\xcf\xf0\xe8\xe2\xe5\xf2&nbsp;!");
        bytes.extend(b"</p></section></body></FictionBook>");
        let book = convert(&bytes).unwrap();
        assert_eq!(plain_text(&book.chapters[0].body), "Привет !");
    }
}
