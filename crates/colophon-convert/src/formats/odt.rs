//! OpenDocument text (ODT): headings by outline level, paragraphs and spans
//! with their automatic styles, lists, tables, images, links and notes.
//! Chapters start at each top-level heading.

use std::collections::HashMap;

use roxmltree::Node as XmlNode;

use super::xmldoc::{attr, child, parse, text};
use super::zipfile::Archive;
use crate::model::{Book, Element, MAX_DEPTH, Node, Note, Resources, collapse_whitespace, heading};
use crate::split::{self, Level};
use crate::{Error, Result};

const FORMAT: &str = "ODT";

pub(crate) fn convert(bytes: &[u8]) -> Result<Book> {
    let mut archive = Archive::open(bytes, FORMAT)?;
    let content_xml = archive
        .read_text("content.xml")
        .ok_or_else(|| Error::unreadable(FORMAT, "content.xml is missing"))?;
    let styles_xml = archive.read_text("styles.xml").unwrap_or_default();
    let meta_xml = archive.read_text("meta.xml").unwrap_or_default();

    let content = parse(&content_xml, FORMAT)?;
    let mut styles = Styles::default();
    if let Ok(doc) = parse(&styles_xml, FORMAT) {
        styles.add(doc.root_element());
    }
    styles.add(content.root_element());

    let text_root = content
        .root_element()
        .descendants()
        .find(|n| n.tag_name().name() == "text" && n.parent().is_some_and(|p| p.tag_name().name() == "body"))
        .ok_or_else(|| Error::unreadable(FORMAT, "the document has no text body"))?;
    let mut reader =
        Reader { archive, resources: Resources::default(), styles, notes: Vec::new(), title: None };
    let body = reader.blocks(text_root, 0);

    let mut book = Book { notes: reader.notes, resources: reader.resources, ..Book::default() };
    if let Ok(meta) = parse(&meta_xml, FORMAT)
        && let Some(info) = meta.root_element().children().find(|n| n.tag_name().name() == "meta")
    {
        let mut creator = None;
        for node in info.children().filter(XmlNode::is_element) {
            let value = collapse_whitespace(&text(node));
            if value.is_empty() {
                continue;
            }
            match node.tag_name().name() {
                "title" => book.title = Some(value),
                "initial-creator" => book.authors.push(value),
                "creator" => creator = Some(value),
                "language" => book.language = Some(value),
                "description" => book.description = Some(value),
                "creation-date" => book.date = Some(value),
                _ => {}
            }
        }
        if book.authors.is_empty() {
            book.authors.extend(creator);
        }
    }
    book.title = book.title.or(reader.title).or_else(|| super::html::first_h1(&body));
    book.chapters = split::at_headings(body, Level::Top, 0);
    Ok(book)
}

/// Text formatting, as set by a style (`None`: inherited).
#[derive(Debug, Clone, Copy, Default)]
struct Props {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    position: Option<i8>,
    small_caps: Option<bool>,
    align: Option<&'static str>,
}

#[derive(Debug, Default)]
struct StyleDef {
    parent: Option<String>,
    name: String,
    props: Props,
}

/// Paragraph and text styles (named and automatic), and list styles.
#[derive(Debug, Default)]
struct Styles {
    styles: HashMap<String, StyleDef>,
    /// List style → ordered, per level (1-based).
    lists: HashMap<String, HashMap<u32, (bool, Option<u32>)>>,
}

impl Styles {
    fn add(&mut self, root: XmlNode<'_, '_>) {
        for node in root.descendants().filter(XmlNode::is_element) {
            match node.tag_name().name() {
                "style" => {
                    let Some(name) = attr(node, "name") else { continue };
                    let mut props = Props::default();
                    if let Some(t) = child(node, "text-properties") {
                        props.bold = attr(t, "font-weight")
                            .map(|w| w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600));
                        props.italic = attr(t, "font-style").map(|s| s == "italic" || s == "oblique");
                        props.underline = attr(t, "text-underline-style").map(|s| s != "none");
                        props.strike = attr(t, "text-line-through-style").map(|s| s != "none");
                        props.small_caps = attr(t, "font-variant").map(|v| v == "small-caps");
                        props.position = attr(t, "text-position").map(|p| {
                            let first = p.split_whitespace().next().unwrap_or_default();
                            match first {
                                "super" => 1,
                                "sub" => -1,
                                n => n.trim_end_matches('%').parse::<f32>().map_or(0, |v| v.signum() as i8),
                            }
                        });
                    }
                    if let Some(p) = child(node, "paragraph-properties") {
                        props.align = attr(p, "text-align").and_then(|a| match a {
                            "center" => Some("center"),
                            "end" | "right" => Some("right"),
                            "start" | "left" | "justify" => Some("left"),
                            _ => None,
                        });
                    }
                    let display = attr(node, "display-name").unwrap_or(name);
                    self.styles.insert(
                        name.to_string(),
                        StyleDef {
                            parent: attr(node, "parent-style-name").map(str::to_string),
                            name: display.to_lowercase(),
                            props,
                        },
                    );
                }
                "list-style" => {
                    let Some(name) = attr(node, "name") else { continue };
                    let mut levels = HashMap::new();
                    for level in node.children().filter(XmlNode::is_element) {
                        let Some(n) = attr(level, "level").and_then(|l| l.parse().ok()) else { continue };
                        let ordered = level.tag_name().name() == "list-level-style-number"
                            && attr(level, "num-format").is_some_and(|f| !f.is_empty());
                        let start = attr(level, "start-value").and_then(|s| s.parse().ok());
                        levels.insert(n, (ordered, start));
                    }
                    self.lists.insert(name.to_string(), levels);
                }
                _ => {}
            }
        }
    }

    /// The formatting a style gives, with what it inherits.
    fn props(&self, name: Option<&str>) -> Props {
        let mut out = Props::default();
        let mut current = name;
        for _ in 0..12 {
            let Some(def) = current.and_then(|n| self.styles.get(n)) else { break };
            let p = def.props;
            out.bold = out.bold.or(p.bold);
            out.italic = out.italic.or(p.italic);
            out.underline = out.underline.or(p.underline);
            out.strike = out.strike.or(p.strike);
            out.position = out.position.or(p.position);
            out.small_caps = out.small_caps.or(p.small_caps);
            out.align = out.align.or(p.align);
            current = def.parent.as_deref();
        }
        out
    }

    /// Whether a style is, or inherits from, one with this (lowercase) name.
    fn is(&self, name: Option<&str>, wanted: &[&str]) -> bool {
        let mut current = name;
        for _ in 0..12 {
            let Some(def) = current.and_then(|n| self.styles.get(n)) else { return false };
            if wanted.contains(&def.name.as_str()) {
                return true;
            }
            current = def.parent.as_deref();
        }
        false
    }
}

struct Reader<'b> {
    archive: Archive<'b>,
    resources: Resources,
    styles: Styles,
    notes: Vec<Note>,
    title: Option<String>,
}

impl Reader<'_> {
    fn blocks(&mut self, parent: XmlNode<'_, '_>, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        for node in parent.children().filter(XmlNode::is_element) {
            self.block(node, depth, &mut out);
        }
        out
    }

    fn block(&mut self, node: XmlNode<'_, '_>, depth: usize, out: &mut Vec<Node>) {
        if depth > MAX_DEPTH {
            out.push(Element::new("p").child(collapse_whitespace(&text(node))).into());
            return;
        }
        match node.tag_name().name() {
            "h" => {
                let level = attr(node, "outline-level").and_then(|l| l.parse().ok()).unwrap_or(1);
                let element = heading(level).children(self.inline(node, Props::default(), depth));
                if crate::model::has_content(&element.children) {
                    out.push(element.into());
                }
            }
            "p" => {
                let style = attr(node, "style-name");
                let base = self.styles.props(style);
                let content = self.inline(node, base, depth);
                if !crate::model::has_content(&content) {
                    // Keep anchors; drop spacing paragraphs.
                    out.extend(
                        content
                            .into_iter()
                            .filter(|n| matches!(n, Node::Element(e) if e.attr("id").is_some())),
                    );
                    return;
                }
                let mut p = Element::new("p");
                if self.styles.is(style, &["title"]) {
                    p.set_attr("class", "title");
                    if self.title.is_none() {
                        self.title = Some(crate::model::plain_text(&content)).filter(|t| !t.is_empty());
                    }
                } else if self.styles.is(style, &["subtitle"]) {
                    p.set_attr("class", "subtitle");
                } else {
                    match base.align {
                        Some("center") => p.set_attr("style", "text-align: center"),
                        Some("right") => p.set_attr("style", "text-align: right"),
                        _ => {}
                    }
                }
                p.children = content;
                if self.styles.is(style, &["quotations", "quote"]) {
                    out.push(Element::new("blockquote").child(p).into());
                } else {
                    out.push(p.into());
                }
            }
            "list" => out.push(self.list(node, None, 1, depth).into()),
            "table" => out.push(self.table(node, depth).into()),
            "section" | "deletion" | "insertion" => out.extend(self.blocks(node, depth + 1)),
            "frame" => out.extend(self.frame(node, depth)),
            "bookmark" | "bookmark-start" => {
                if let Some(name) = attr(node, "name") {
                    out.push(Element::new("a").with("id", name).into());
                }
            }
            // Generated indexes (the book gets its own contents), tracked changes.
            _ => {}
        }
    }

    fn list(&mut self, list: XmlNode<'_, '_>, inherited: Option<&str>, level: u32, depth: usize) -> Element {
        let style = attr(list, "style-name").or(inherited).map(str::to_string);
        let (ordered, start) = style
            .as_deref()
            .and_then(|s| self.styles.lists.get(s))
            .and_then(|levels| levels.get(&level).copied())
            .unwrap_or((false, None));
        let mut element = Element::new(if ordered { "ol" } else { "ul" });
        if let Some(start) = start.filter(|s| ordered && *s != 1) {
            element.set_attr("start", start.to_string());
        }
        for item in list.children().filter(|n| matches!(n.tag_name().name(), "list-item" | "list-header")) {
            let mut li = Element::new("li");
            let blocks: Vec<XmlNode<'_, '_>> = item.children().filter(XmlNode::is_element).collect();
            for block in blocks.iter().copied() {
                match block.tag_name().name() {
                    "list" if depth < MAX_DEPTH => {
                        li.children.push(self.list(block, style.as_deref(), level + 1, depth + 1).into())
                    }
                    // A lone paragraph's content goes straight into the item.
                    "p" if blocks.iter().filter(|b| b.tag_name().name() == "p").count() == 1 => {
                        let base = self.styles.props(attr(block, "style-name"));
                        li.children.extend(self.inline(block, base, depth + 1));
                    }
                    _ => self.block(block, depth + 1, &mut li.children),
                }
            }
            element.children.push(li.into());
        }
        element
    }

    fn table(&mut self, table: XmlNode<'_, '_>, depth: usize) -> Element {
        let mut out = Element::new("table");
        let mut stack = vec![table];
        let mut rows = Vec::new();
        while let Some(node) = stack.pop() {
            for c in node.children().filter(XmlNode::is_element).collect::<Vec<_>>().into_iter().rev() {
                match c.tag_name().name() {
                    "table-row" => rows.push(c),
                    "table-header-rows" | "table-rows" | "table-row-group" => stack.push(c),
                    _ => {}
                }
            }
            // Rows were collected in reverse within each group.
        }
        rows.sort_by_key(|r| r.range().start);
        for row in rows {
            let mut tr = Element::new("tr");
            for cell in row.children().filter(|c| c.tag_name().name() == "table-cell") {
                let mut td = Element::new("td").children(self.blocks(cell, depth + 1));
                for (from, to) in [("number-columns-spanned", "colspan"), ("number-rows-spanned", "rowspan")]
                {
                    if let Some(n) = attr(cell, from).filter(|n| n.parse::<u32>().is_ok_and(|n| n > 1)) {
                        td.set_attr(to, n);
                    }
                }
                tr.children.push(td.into());
            }
            out.children.push(tr.into());
        }
        out
    }

    /// Images of a frame (and the text of a text box in it).
    fn frame(&mut self, frame: XmlNode<'_, '_>, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        for c in frame.children().filter(XmlNode::is_element) {
            match c.tag_name().name() {
                "image" => {
                    if let Some(img) = self.image(c, frame) {
                        out.push(img);
                        break; // Further images are fallbacks of the first.
                    }
                }
                "text-box" if depth < MAX_DEPTH => {
                    for p in c.descendants().filter(|n| matches!(n.tag_name().name(), "p" | "h")) {
                        let base = self.styles.props(attr(p, "style-name"));
                        let content = self.inline(p, base, depth + 1);
                        if !content.is_empty() {
                            if !out.is_empty() {
                                out.push(Element::new("br").into());
                            }
                            out.extend(content);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn image(&mut self, image: XmlNode<'_, '_>, frame: XmlNode<'_, '_>) -> Option<Node> {
        let href = attr(image, "href")?;
        if href.contains("://") {
            return None;
        }
        let path = crate::text::percent_decode(href.trim_start_matches("./"));
        let alt = child(frame, "desc").or_else(|| child(frame, "title")).map(text).unwrap_or_default();
        let archive = &mut self.archive;
        let src = self.resources.add_image_with(&path, || archive.read(&path))?;
        Some(Element::new("img").with("src", src).with("alt", alt.trim()).into())
    }

    /// Inline content, formatted relative to `base` (the paragraph's style).
    fn inline(&mut self, parent: XmlNode<'_, '_>, base: Props, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        for c in parent.children() {
            if c.is_text() {
                out.push(styled(base, Node::Text(c.text().unwrap_or_default().to_string())));
                continue;
            }
            if !c.is_element() {
                continue;
            }
            if depth > MAX_DEPTH {
                out.push(Node::Text(text(c)));
                continue;
            }
            match c.tag_name().name() {
                "span" => {
                    let props = self.styles.props(attr(c, "style-name"));
                    let merged = Props {
                        bold: props.bold.or(base.bold),
                        italic: props.italic.or(base.italic),
                        underline: props.underline.or(base.underline),
                        strike: props.strike.or(base.strike),
                        position: props.position.or(base.position),
                        small_caps: props.small_caps.or(base.small_caps),
                        align: None,
                    };
                    out.extend(self.inline(c, merged, depth + 1));
                }
                "a" => {
                    let content = self.inline(c, base, depth + 1);
                    match attr(c, "href").and_then(super::html::default_link) {
                        Some(href) => out.push(Element::new("a").with("href", href).children(content).into()),
                        None => out.extend(content),
                    }
                }
                "s" => {
                    let n: usize = attr(c, "c").and_then(|n| n.parse().ok()).unwrap_or(1).clamp(1, 100);
                    out.push(Node::Text(format!(" {}", "\u{a0}".repeat(n - 1))));
                }
                "tab" => out.push(Node::Text("\t".into())),
                "line-break" => out.push(Element::new("br").into()),
                "note" => out.extend(self.note(c, depth)),
                "frame" => out.extend(self.frame(c, depth + 1)),
                "bookmark" | "bookmark-start" => {
                    if let Some(name) = attr(c, "name") {
                        out.push(Element::new("a").with("id", name).into());
                    }
                }
                "annotation"
                | "annotation-end"
                | "soft-page-break"
                | "bookmark-end"
                | "reference-mark-start"
                | "reference-mark-end"
                | "change"
                | "change-start"
                | "change-end" => {}
                "ruby" => {
                    let base_text = child(c, "ruby-base").map(text).unwrap_or_default();
                    let ruby_text = child(c, "ruby-text").map(text).unwrap_or_default();
                    out.push(
                        Element::new("ruby")
                            .child(base_text)
                            .child(Element::new("rt").child(ruby_text))
                            .into(),
                    );
                }
                _ => out.extend(self.inline(c, base, depth + 1)),
            }
        }
        out
    }

    fn note(&mut self, note: XmlNode<'_, '_>, depth: usize) -> Option<Node> {
        let body = child(note, "note-body")?;
        let id = attr(note, "id").map_or_else(|| format!("note-{}", self.notes.len() + 1), str::to_string);
        let citation = child(note, "note-citation")
            .map(|c| text(c).trim().to_string())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| (self.notes.len() + 1).to_string());
        let content = self.blocks(body, depth + 1);
        self.notes.push(Note { id: id.clone(), body: content });
        let a = Element::new("a").with("epub:type", "noteref").with("href", format!("#{id}")).child(citation);
        Some(Element::new("sup").child(a).into())
    }
}

/// Wraps a text node in the elements its formatting needs.
fn styled(props: Props, node: Node) -> Node {
    let mut node = node;
    let mut wrap = |name: &'static str, on: Option<bool>| {
        if on == Some(true) {
            node = Element::new(name).child(std::mem::replace(&mut node, Node::Text(String::new()))).into();
        }
    };
    wrap("s", props.strike);
    wrap("u", props.underline);
    wrap("em", props.italic);
    wrap("strong", props.bold);
    wrap("sup", props.position.map(|p| p > 0));
    wrap("sub", props.position.map(|p| p < 0));
    if props.small_caps == Some(true) {
        node = Element::new("span").with("style", "font-variant: small-caps").child(node).into();
    }
    node
}
