//! Word (DOCX): paragraphs and runs with their formatting, headings by
//! paragraph style, lists, tables, links, images, footnotes and endnotes.
//! Chapters start at each top-level heading.

use std::collections::HashMap;

use roxmltree::Node as XmlNode;

use super::runs::{Format, Piece, group, wrap_hyperlink};
use super::xmldoc::{child, parse};
use super::zipfile::Archive;
use crate::model::{Book, Element, MAX_DEPTH, Node, Note, Resources, heading, plain_text};
use crate::split::{self, Level};
use crate::{Error, Result};

const FORMAT: &str = "DOCX";

const W: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];
const R: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];

pub(crate) fn convert(bytes: &[u8]) -> Result<Book> {
    let mut archive = Archive::open(bytes, FORMAT)?;
    let document_xml = archive
        .read_text("word/document.xml")
        .ok_or_else(|| Error::unreadable(FORMAT, "word/document.xml is missing"))?;
    let read = |archive: &mut Archive<'_>, name: &str| archive.read_text(name).unwrap_or_default();
    let styles_xml = read(&mut archive, "word/styles.xml");
    let numbering_xml = read(&mut archive, "word/numbering.xml");
    let footnotes_xml = read(&mut archive, "word/footnotes.xml");
    let endnotes_xml = read(&mut archive, "word/endnotes.xml");
    let core_xml = read(&mut archive, "docProps/core.xml");
    let rels = |archive: &mut Archive<'_>, part: &str| {
        relationships(&read(archive, &format!("word/_rels/{part}.rels")))
    };
    let document_rels = rels(&mut archive, "document.xml");
    let footnote_rels = rels(&mut archive, "footnotes.xml");
    let endnote_rels = rels(&mut archive, "endnotes.xml");

    let document = parse(&document_xml, FORMAT)?;
    let mut reader = Reader {
        archive,
        resources: Resources::default(),
        styles: Styles::parse(&styles_xml),
        numbering: Numbering::parse(&numbering_xml),
        rels: document_rels,
        fields: Vec::new(),
        paragraph: 0,
        note_numbers: HashMap::new(),
        note_order: Vec::new(),
        title: None,
    };
    let body = document
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "body")
        .ok_or_else(|| Error::unreadable(FORMAT, "the document has no body"))?;
    let nodes = reader.blocks(body, 0);

    let mut notes = Vec::new();
    for (kind, xml, rels) in
        [(NoteKind::Foot, &footnotes_xml, footnote_rels), (NoteKind::End, &endnotes_xml, endnote_rels)]
    {
        if xml.is_empty() || !reader.note_order.iter().any(|(k, _)| *k == kind) {
            continue;
        }
        let doc = parse(xml, FORMAT)?;
        reader.rels = rels;
        reader.fields.clear();
        let mut bodies: HashMap<String, Vec<Node>> = HashMap::new();
        for note in doc.root_element().children().filter(|n| n.is_element()) {
            let Some(id) = w(note, "id") else { continue };
            if reader.note_numbers.contains_key(&(kind, id.to_string())) {
                bodies.insert(id.to_string(), reader.blocks(note, 0));
            }
        }
        for (k, id) in reader.note_order.clone() {
            if k == kind
                && let Some(body) = bodies.remove(&id)
            {
                notes.push(Note { id: kind.id(&id), body });
            }
        }
    }

    let mut book = Book { notes, resources: reader.resources, ..Book::default() };
    if !core_xml.is_empty()
        && let Ok(core) = parse(&core_xml, FORMAT)
    {
        for node in core.root_element().children().filter(|n| n.is_element()) {
            let value = crate::model::collapse_whitespace(&super::xmldoc::text(node));
            if value.is_empty() {
                continue;
            }
            match node.tag_name().name() {
                "title" => book.title = Some(value),
                "creator" => book.authors.extend(value.split(';').map(|a| a.trim().to_string())),
                "language" => book.language = Some(value),
                "description" => book.description = Some(value),
                "created" => book.date = Some(value),
                _ => {}
            }
        }
    }
    book.title = book.title.or(reader.title).or_else(|| super::html::first_h1(&nodes));
    book.chapters = split::at_headings(nodes, Level::Top, 0);
    Ok(book)
}

/// A WordprocessingML attribute.
fn w<'a>(node: XmlNode<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name && a.namespace().is_some_and(|ns| W.contains(&ns)))
        .map(|a| a.value())
}

/// A relationship attribute (`r:id`, `r:embed`).
fn r<'a>(node: XmlNode<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name && a.namespace().is_some_and(|ns| R.contains(&ns)))
        .map(|a| a.value())
}

/// A toggle property: present means on, unless `w:val` says off.
fn toggle(node: Option<XmlNode<'_, '_>>) -> Option<bool> {
    node.map(|n| !matches!(w(n, "val"), Some("0" | "false" | "off" | "none")))
}

#[derive(Debug, Clone)]
struct Relationship {
    target: String,
    external: bool,
}

fn relationships(xml: &str) -> HashMap<String, Relationship> {
    let Ok(doc) = parse(xml, FORMAT) else { return HashMap::new() };
    doc.root_element()
        .children()
        .filter(|n| n.tag_name().name() == "Relationship")
        .filter_map(|n| {
            let id = n.attribute("Id")?.to_string();
            let target = n.attribute("Target")?.to_string();
            Some((id, Relationship { target, external: n.attribute("TargetMode") == Some("External") }))
        })
        .collect()
}

/// A part's path in the zip, from a relationship target relative to `word/`.
fn part_path(target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(absolute) => absolute.to_string(),
        None => format!("word/{target}"),
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    crate::text::percent_decode(&parts.join("/"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StyleKind {
    Heading(u8),
    Title,
    Subtitle,
    Quote,
}

#[derive(Debug, Default)]
struct StyleDef {
    name: String,
    based_on: Option<String>,
    outline: Option<u8>,
    list: Option<(String, u8)>,
    bold: Option<bool>,
    italic: Option<bool>,
}

#[derive(Debug, Default)]
struct Styles(HashMap<String, StyleDef>);

impl Styles {
    fn parse(xml: &str) -> Self {
        let Ok(doc) = parse(xml, FORMAT) else { return Self::default() };
        let mut styles = HashMap::new();
        for style in doc.root_element().children().filter(|n| n.tag_name().name() == "style") {
            let Some(id) = w(style, "styleId") else { continue };
            let ppr = child(style, "pPr");
            let rpr = child(style, "rPr");
            let list = ppr.and_then(|p| child(p, "numPr")).and_then(num_pr);
            let def = StyleDef {
                name: child(style, "name").and_then(|n| w(n, "val")).unwrap_or_default().to_lowercase(),
                based_on: child(style, "basedOn").and_then(|n| w(n, "val")).map(str::to_string),
                outline: ppr.and_then(|p| child(p, "outlineLvl")).and_then(|o| w(o, "val")?.parse().ok()),
                list,
                bold: toggle(rpr.and_then(|r| child(r, "b"))),
                italic: toggle(rpr.and_then(|r| child(r, "i"))),
            };
            styles.insert(id.to_string(), def);
        }
        Self(styles)
    }

    /// Follows `basedOn` from a style; `f` returns the first answer found.
    fn find<T>(&self, id: &str, f: impl Fn(&StyleDef) -> Option<T>) -> Option<T> {
        let mut current = Some(id);
        for _ in 0..10 {
            let def = self.0.get(current?)?;
            if let Some(found) = f(def) {
                return Some(found);
            }
            current = def.based_on.as_deref();
        }
        None
    }

    fn kind(&self, id: &str) -> Option<StyleKind> {
        self.find(id, |def| {
            let name = def.name.as_str();
            if name == "title" {
                return Some(StyleKind::Title);
            }
            if name == "subtitle" {
                return Some(StyleKind::Subtitle);
            }
            if matches!(name, "quote" | "intense quote" | "block text") {
                return Some(StyleKind::Quote);
            }
            if let Some(n) = name.strip_prefix("heading ").and_then(|n| n.trim().parse::<u8>().ok()) {
                return Some(StyleKind::Heading(n.clamp(1, 6)));
            }
            def.outline.filter(|l| *l < 9).map(|l| StyleKind::Heading((l + 1).min(6)))
        })
    }
}

fn num_pr(numpr: XmlNode<'_, '_>) -> Option<(String, u8)> {
    let id = child(numpr, "numId").and_then(|n| w(n, "val"))?;
    let level = child(numpr, "ilvl").and_then(|n| w(n, "val")?.parse().ok()).unwrap_or(0);
    (id != "0").then(|| (id.to_string(), level))
}

/// List formats from `numbering.xml`.
#[derive(Debug, Default)]
struct Numbering {
    abstract_of: HashMap<String, String>,
    /// (abstract id, level) → (ordered, start).
    levels: HashMap<(String, u8), (bool, Option<u32>)>,
}

impl Numbering {
    fn parse(xml: &str) -> Self {
        let mut numbering = Self::default();
        let Ok(doc) = parse(xml, FORMAT) else { return numbering };
        for node in doc.root_element().children().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "abstractNum" => {
                    let Some(id) = w(node, "abstractNumId") else { continue };
                    for lvl in node.children().filter(|n| n.tag_name().name() == "lvl") {
                        let Some(level) = w(lvl, "ilvl").and_then(|l| l.parse().ok()) else { continue };
                        let format = child(lvl, "numFmt").and_then(|f| w(f, "val")).unwrap_or("bullet");
                        let start = child(lvl, "start").and_then(|s| w(s, "val")?.parse().ok());
                        let ordered = !matches!(format, "bullet" | "none");
                        numbering.levels.insert((id.to_string(), level), (ordered, start));
                    }
                }
                "num" => {
                    if let (Some(id), Some(abstract_id)) =
                        (w(node, "numId"), child(node, "abstractNumId").and_then(|a| w(a, "val")))
                    {
                        numbering.abstract_of.insert(id.to_string(), abstract_id.to_string());
                    }
                }
                _ => {}
            }
        }
        numbering
    }

    fn format(&self, num_id: &str, level: u8) -> (bool, Option<u32>) {
        self.abstract_of
            .get(num_id)
            .and_then(|a| self.levels.get(&(a.clone(), level)))
            .copied()
            .unwrap_or((false, None))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum NoteKind {
    Foot,
    End,
}

impl NoteKind {
    fn id(self, id: &str) -> String {
        match self {
            NoteKind::Foot => format!("footnote-{id}"),
            NoteKind::End => format!("endnote-{id}"),
        }
    }
}

/// A complex field (`fldChar` begin … separate … end).
#[derive(Debug)]
struct Field {
    instruction: String,
    /// Past `separate`: runs are the field's visible result.
    showing: bool,
    /// Paragraph and piece where the result started, for hyperlinks.
    start: Option<(usize, usize)>,
}

struct Reader<'b> {
    archive: Archive<'b>,
    resources: Resources,
    styles: Styles,
    numbering: Numbering,
    rels: HashMap<String, Relationship>,
    fields: Vec<Field>,
    /// Serial number of the paragraph being read.
    paragraph: usize,
    note_numbers: HashMap<(NoteKind, String), usize>,
    note_order: Vec<(NoteKind, String)>,
    title: Option<String>,
}

/// Open lists while reading list paragraphs: (level, list element).
#[derive(Debug, Default)]
struct Lists(Vec<(u8, Element)>);

impl Lists {
    fn push(&mut self, level: u8, ordered: bool, start: Option<u32>, item: Element) {
        while self.0.last().is_some_and(|(l, _)| *l > level) {
            self.close_one();
        }
        if self.0.last().is_none_or(|(l, _)| *l < level) {
            let mut list = Element::new(if ordered { "ol" } else { "ul" });
            if let Some(start) = start.filter(|s| ordered && *s != 1) {
                list.set_attr("start", start.to_string());
            }
            self.0.push((level, list));
        }
        if let Some((_, list)) = self.0.last_mut() {
            list.children.push(item.into());
        }
    }

    fn close_one(&mut self) -> Option<Element> {
        let (_, list) = self.0.pop()?;
        match self.0.last_mut() {
            Some((_, parent)) => {
                match parent.children.last_mut() {
                    Some(Node::Element(li)) if li.name == "li" => li.children.push(list.into()),
                    _ => parent.children.push(Element::new("li").child(list).into()),
                }
                None
            }
            None => Some(list),
        }
    }

    fn close(&mut self, out: &mut Vec<Node>) {
        while !self.0.is_empty() {
            if let Some(root) = self.close_one() {
                out.push(root.into());
            }
        }
    }
}

impl Reader<'_> {
    /// Block content: paragraphs, tables, content controls.
    fn blocks(&mut self, parent: XmlNode<'_, '_>, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        let mut lists = Lists::default();
        self.blocks_into(parent, depth, &mut out, &mut lists);
        lists.close(&mut out);
        out
    }

    fn blocks_into(&mut self, parent: XmlNode<'_, '_>, depth: usize, out: &mut Vec<Node>, lists: &mut Lists) {
        for node in parent.children().filter(XmlNode::is_element) {
            match node.tag_name().name() {
                "p" => self.paragraph(node, out, lists),
                "tbl" if depth < MAX_DEPTH => {
                    lists.close(out);
                    out.push(self.table(node, depth).into());
                }
                "sdt" => {
                    let gallery = node
                        .descendants()
                        .find(|n| n.tag_name().name() == "docPartGallery")
                        .and_then(|g| w(g, "val"))
                        .unwrap_or_default();
                    if !gallery.contains("Table of Contents")
                        && let Some(content) = child(node, "sdtContent")
                    {
                        self.blocks_into(content, depth + 1, out, lists);
                    }
                }
                "customXml" | "ins" | "moveTo" if depth < MAX_DEPTH => {
                    self.blocks_into(node, depth + 1, out, lists)
                }
                "bookmarkStart" => {
                    if let Some(name) = w(node, "name").filter(|n| *n != "_GoBack") {
                        out.push(Element::new("a").with("id", name).into());
                    }
                }
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, p: XmlNode<'_, '_>, out: &mut Vec<Node>, lists: &mut Lists) {
        self.paragraph += 1;
        let ppr = child(p, "pPr");
        let style = ppr.and_then(|x| child(x, "pStyle")).and_then(|s| w(s, "val"));
        let mut kind = style.and_then(|s| self.styles.kind(s));
        if let Some(level) =
            ppr.and_then(|x| child(x, "outlineLvl")).and_then(|o| w(o, "val")?.parse::<u8>().ok())
            && level < 9
        {
            kind = Some(StyleKind::Heading((level + 1).min(6)));
        }
        let list = ppr
            .and_then(|x| child(x, "numPr"))
            .and_then(num_pr)
            .or_else(|| style.and_then(|s| self.styles.find(s, |d| d.list.clone())));
        let align = ppr.and_then(|x| child(x, "jc")).and_then(|j| w(j, "val"));

        let mut pieces = Vec::new();
        self.inline(p, &mut pieces, false, 0);
        let content = group(pieces);
        let has_content = crate::model::has_content(&content);
        let anchors_only =
            !has_content && content.iter().any(|n| matches!(n, Node::Element(e) if e.attr("id").is_some()));
        if !has_content && !anchors_only {
            return;
        }
        if anchors_only {
            lists.close(out);
            out.extend(content);
            return;
        }

        let mut element = match kind {
            Some(StyleKind::Heading(level)) => heading(usize::from(level)),
            Some(StyleKind::Title) => {
                if self.title.is_none() {
                    self.title = Some(plain_text(&content)).filter(|t| !t.is_empty());
                }
                Element::new("p").with("class", "title")
            }
            Some(StyleKind::Subtitle) => Element::new("p").with("class", "subtitle"),
            _ => Element::new("p"),
        };
        match align {
            Some("center") => element.set_attr("style", "text-align: center"),
            Some("right" | "end") => element.set_attr("style", "text-align: right"),
            _ => {}
        }
        element.children = content;

        match (list, kind) {
            (Some((num, level)), None | Some(StyleKind::Quote)) => {
                let (ordered, start) = self.numbering.format(&num, level);
                let mut li = Element::new("li");
                li.attrs = element.attrs;
                li.children = element.children;
                lists.push(level, ordered, start, li);
            }
            _ => {
                lists.close(out);
                if kind == Some(StyleKind::Quote) {
                    out.push(Element::new("blockquote").child(element).into());
                } else {
                    out.push(element.into());
                }
            }
        }
    }

    /// Whether runs are being skipped: inside a field's instructions, or the
    /// result of a table-of-contents field (the book gets its own).
    fn skipping(&self) -> bool {
        self.fields.iter().any(|f| !f.showing || is_toc(&f.instruction))
    }

    fn inline(&mut self, parent: XmlNode<'_, '_>, pieces: &mut Vec<Piece>, in_link: bool, depth: usize) {
        for node in parent.children().filter(XmlNode::is_element) {
            match node.tag_name().name() {
                "r" => self.run(node, pieces, in_link),
                "hyperlink" if depth < MAX_DEPTH => {
                    let href = match (r(node, "id").and_then(|id| self.rels.get(id)), w(node, "anchor")) {
                        (Some(rel), _) if rel.external => Some(rel.target.clone()),
                        (_, Some(anchor)) => Some(format!("#{anchor}")),
                        _ => None,
                    };
                    let mut inner = Vec::new();
                    self.inline(node, &mut inner, true, depth + 1);
                    let content = group(inner);
                    match href.and_then(|h| super::html::default_link(&h)) {
                        Some(href) if !content.is_empty() => pieces
                            .push(Piece::Node(Element::new("a").with("href", href).children(content).into())),
                        _ => pieces.extend(content.into_iter().map(Piece::Node)),
                    }
                }
                "fldSimple" if depth < MAX_DEPTH => {
                    let instruction = w(node, "instr").unwrap_or_default();
                    if !is_toc(instruction) {
                        let start = pieces.len();
                        self.inline(node, pieces, in_link, depth + 1);
                        wrap_hyperlink(instruction, pieces, start);
                    }
                }
                "smartTag" | "customXml" | "ins" | "moveTo" | "sdt" | "sdtContent" | "dir" | "bdo"
                    if depth < MAX_DEPTH =>
                {
                    self.inline(node, pieces, in_link, depth + 1)
                }
                "bookmarkStart" => {
                    if let Some(name) = w(node, "name").filter(|n| *n != "_GoBack") {
                        pieces.push(Piece::Node(Element::new("a").with("id", name).into()));
                    }
                }
                "AlternateContent" => {
                    if let Some(choice) = child(node, "Choice") {
                        self.inline(choice, pieces, in_link, depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    fn run(&mut self, run: XmlNode<'_, '_>, pieces: &mut Vec<Piece>, in_link: bool) {
        let format = self.run_format(run, in_link);
        if child(run, "rPr").and_then(|p| child(p, "vanish")).is_some_and(|v| toggle(Some(v)) == Some(true)) {
            return;
        }
        for node in run.children().filter(XmlNode::is_element) {
            let name = node.tag_name().name();
            match name {
                "fldChar" => {
                    match w(node, "fldCharType") {
                        Some("begin") => self.fields.push(Field {
                            instruction: String::new(),
                            showing: false,
                            start: None,
                        }),
                        Some("separate") => {
                            let place = (self.paragraph, pieces.len());
                            if let Some(field) = self.fields.last_mut() {
                                field.showing = true;
                                field.start = Some(place);
                            }
                        }
                        Some("end") => {
                            if let Some(field) = self.fields.pop()
                                && let Some((paragraph, start)) = field.start
                                && paragraph == self.paragraph
                                && start <= pieces.len()
                            {
                                wrap_hyperlink(&field.instruction, pieces, start);
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                "instrText" => {
                    if let Some(field) = self.fields.last_mut()
                        && !field.showing
                    {
                        field.instruction.push_str(node.text().unwrap_or_default());
                    }
                    continue;
                }
                _ => {}
            }
            if self.skipping() {
                continue;
            }
            match name {
                "t" => pieces.push(Piece::Text(format, node.text().unwrap_or_default().to_string())),
                "tab" | "ptab" => pieces.push(Piece::Text(format, "\t".into())),
                "br" | "cr" => {
                    if !matches!(w(node, "type"), Some("page" | "column")) {
                        pieces.push(Piece::Node(Element::new("br").into()));
                    }
                }
                "noBreakHyphen" => pieces.push(Piece::Text(format, "\u{2011}".into())),
                "softHyphen" => pieces.push(Piece::Text(format, "\u{ad}".into())),
                "drawing" | "pict" | "object" => {
                    if let Some(img) = self.image(node) {
                        pieces.push(Piece::Node(img));
                    }
                }
                "AlternateContent" => {
                    if let Some(choice) = child(node, "Choice")
                        && let Some(img) = self.image(choice)
                    {
                        pieces.push(Piece::Node(img));
                    }
                }
                "footnoteReference" | "endnoteReference" => {
                    let kind = if name == "footnoteReference" { NoteKind::Foot } else { NoteKind::End };
                    if let Some(id) = w(node, "id") {
                        let key = (kind, id.to_string());
                        let count = self.note_order.iter().filter(|(k, _)| *k == kind).count();
                        let number = *self.note_numbers.entry(key.clone()).or_insert(count + 1);
                        if number == count + 1 && !self.note_order.contains(&key) {
                            self.note_order.push(key);
                        }
                        let a = Element::new("a")
                            .with("epub:type", "noteref")
                            .with("href", format!("#{}", kind.id(id)))
                            .child(number.to_string());
                        pieces.push(Piece::Node(Element::new("sup").child(a).into()));
                    }
                }
                _ => {}
            }
        }
    }

    fn run_format(&self, run: XmlNode<'_, '_>, in_link: bool) -> Format {
        let Some(rpr) = child(run, "rPr") else { return Format::default() };
        let style = child(rpr, "rStyle").and_then(|s| w(s, "val"));
        let from_style =
            |f: fn(&StyleDef) -> Option<bool>| style.and_then(|s| self.styles.find(s, f)).unwrap_or(false);
        let get = |name| child(rpr, name);
        let vertical = get("vertAlign").and_then(|v| w(v, "val")).unwrap_or_default();
        Format {
            bold: toggle(get("b")).unwrap_or_else(|| from_style(|d| d.bold)),
            italic: toggle(get("i")).unwrap_or_else(|| from_style(|d| d.italic)),
            underline: !in_link && toggle(get("u")).unwrap_or(false),
            strike: toggle(get("strike")).unwrap_or(false) || toggle(get("dstrike")).unwrap_or(false),
            superscript: vertical == "superscript",
            subscript: vertical == "subscript",
            small_caps: toggle(get("smallCaps")).unwrap_or(false),
        }
    }

    /// The picture of a `drawing` (DrawingML) or `pict` (VML).
    fn image(&mut self, node: XmlNode<'_, '_>) -> Option<Node> {
        let target = node.descendants().find_map(|n| match n.tag_name().name() {
            "blip" => r(n, "embed"),
            "imagedata" => r(n, "id"),
            _ => None,
        })?;
        let rel = self.rels.get(target)?;
        if rel.external {
            return None;
        }
        let path = part_path(&rel.target);
        let alt = node
            .descendants()
            .find(|n| n.tag_name().name() == "docPr")
            .and_then(|d| d.attribute("descr").or_else(|| d.attribute("title")))
            .unwrap_or_default();
        let archive = &mut self.archive;
        let src = self.resources.add_image_with(&path, || archive.read(&path))?;
        Some(Element::new("img").with("src", src).with("alt", alt).into())
    }

    fn table(&mut self, table: XmlNode<'_, '_>, depth: usize) -> Element {
        let mut rows: Vec<Element> = Vec::new();
        // Column → (row, cell) of the cell a vertical merge started at.
        let mut merges: HashMap<usize, (usize, usize)> = HashMap::new();
        for tr in table.children().filter(|n| n.tag_name().name() == "tr") {
            let mut row = Element::new("tr");
            let mut column = 0;
            for tc in tr.children().filter(|n| n.tag_name().name() == "tc") {
                let tcpr = child(tc, "tcPr");
                let span: usize = tcpr
                    .and_then(|p| child(p, "gridSpan"))
                    .and_then(|g| w(g, "val")?.parse().ok())
                    .unwrap_or(1)
                    .max(1);
                let merge = tcpr.and_then(|p| child(p, "vMerge")).map(|m| w(m, "val").unwrap_or("continue"));
                if merge == Some("continue") {
                    if let Some(&(r, c)) = merges.get(&column)
                        && let Some(Node::Element(cell)) =
                            rows.get_mut(r).and_then(|row| row.children.get_mut(c))
                    {
                        let n = cell.attr("rowspan").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1);
                        cell.set_attr("rowspan", (n + 1).to_string());
                    }
                    column += span;
                    continue;
                }
                if merge == Some("restart") {
                    merges.insert(column, (rows.len(), row.children.len()));
                } else {
                    merges.remove(&column);
                }
                let mut cell = Element::new("td").children(self.blocks(tc, depth + 1));
                if span > 1 {
                    cell.set_attr("colspan", span.to_string());
                }
                row.children.push(cell.into());
                column += span;
            }
            rows.push(row);
        }
        Element::new("table").children(rows.into_iter().map(Node::from).collect())
    }
}

fn is_toc(instruction: &str) -> bool {
    instruction.trim_start().starts_with("TOC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_paths() {
        assert_eq!(part_path("media/image1.png"), "word/media/image1.png");
        assert_eq!(part_path("../media/a%20b.png"), "media/a b.png");
        assert_eq!(part_path("/word/media/x.jpeg"), "word/media/x.jpeg");
    }
}
