//! An index of the book's illustrations, tables, equations, audio and video,
//! for a "list of figures" panel.
//!
//! Every content document is read once, the first time the index is asked for,
//! and only documents with a figure-like element are parsed. Decorative
//! pictures are left out: tiny ones (by declared size), those marked as
//! presentation or hidden, linked icons without alt text, ornaments repeated
//! across the book, and the cover.

use std::collections::{HashMap, HashSet};

use roxmltree::{Document, Node};

use crate::book::{Book, collapse_whitespace, resolve_href};
use crate::cfi::dom::{DomPoint, generate};
use crate::cfi::{CfiPath, roxml};
use crate::features::start_tags;
use crate::text;

/// Pictures narrower or shorter than this (declared, in CSS pixels) are decorative.
const MIN_SIZE: f64 = 48.0;
/// Labels are cut at a word boundary to about this many characters.
const MAX_LABEL: usize = 120;
/// A picture used this many times (an ornament between sections) is decorative.
const ORNAMENT_USES: usize = 3;

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const OPS_NS: &str = "http://www.idpf.org/2007/ops";

/// A document without any of these elements has no figures and is not parsed.
const FIGURE_TAGS: &[&str] = &["img", "image", "svg", "table", "math", "audio", "video", "figure"];
/// Elements whose content is never listed.
const SKIPPED: &[&str] = &["head", "script", "style", "template", "nav", "noscript"];
/// Alt texts that only say "a picture".
const GENERIC_ALT: &[&str] =
    &["image", "img", "picture", "illustration", "figure", "photo", "graphic", "cover", "imagen", "figura"];
/// Classes of decorative pictures.
const ORNAMENT_CLASSES: &[&str] = &["ornament", "decorat", "dinkus", "fleuron", "separator", "divider"];

/// What a figure is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FigureKind {
    /// A picture (`<img>`, inline `<svg>`) outside a `<figure>`.
    Image,
    /// A data table.
    Table,
    /// A `<figure>` with pictures (or mixed content), usually with a caption.
    Figure,
    /// A displayed MathML equation (not math inside a sentence).
    Equation,
    Audio,
    Video,
}

/// One entry of the index.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    pub kind: FigureKind,
    /// The caption (`<figcaption>`, `<caption>`, a nearby `caption` block), else
    /// the alt text or title, cut to about 120 characters. Empty when none.
    pub label: String,
    pub spine_index: usize,
    /// The element's id, or the id of the nearest element around it: a link target.
    pub id: Option<String>,
    /// Local CFI path to the element inside its document, like `/4/2[fig1]/6`,
    /// to follow [`Book::cfi_spine_steps`] and the `!` indirection.
    pub cfi: String,
}

impl Book {
    /// The figures of the book in reading order. Built on the first call (it
    /// reads every content document), then cached.
    pub fn figures(&self) -> Vec<Figure> {
        self.figure_index().to_vec()
    }

    /// The figures of one kind, from the same cached index.
    pub fn figures_of(&self, kind: FigureKind) -> Vec<Figure> {
        self.figure_index().iter().filter(|f| f.kind == kind).cloned().collect()
    }

    fn figure_index(&self) -> &[Figure] {
        self.figures.get_or_init(|| index_figures(self))
    }
}

/// A figure found in a document, with the picture it shows (to find ornaments).
struct Found {
    figure: Figure,
    picture: Option<String>,
}

fn index_figures(book: &Book) -> Vec<Figure> {
    let cover_pages: HashSet<String> =
        book.landmarks().into_iter().filter(|l| l.kind == "cover").filter_map(|l| l.path).collect();
    let undeclared_cover = cover_pages.is_empty() && book.cover_path().is_none();
    let mut found = Vec::new();
    for (index, item) in book.spine().iter().enumerate() {
        if !item.media_type.contains("html") || cover_pages.contains(&item.path) {
            continue;
        }
        let source = match book.document(index) {
            Ok(source) => source,
            Err(e) => {
                log::warn!("unreadable document: {e}");
                continue;
            }
        };
        if !start_tags(&source).any(|(_, name)| FIGURE_TAGS.iter().any(|t| name.eq_ignore_ascii_case(t))) {
            continue;
        }
        let source = roxml::xml_compatible(&source);
        let doc = match roxml::parse(&source) {
            Ok(doc) => doc,
            Err(e) => {
                log::warn!("skipping unparseable document {}: {e}", item.path);
                continue;
            }
        };
        if index == 0 && undeclared_cover && looks_like_cover_page(&doc) {
            continue;
        }
        let scan = Scan { doc: &doc, path: &item.path, spine_index: index, cover: book.cover_path() };
        walk(doc.root_element(), &scan, &mut found);
    }

    let mut uses: HashMap<&str, usize> = HashMap::new();
    for picture in found.iter().filter_map(|f| f.picture.as_deref()) {
        *uses.entry(picture).or_default() += 1;
    }
    let ornaments: HashSet<String> =
        uses.into_iter().filter(|(_, n)| *n >= ORNAMENT_USES).map(|(p, _)| p.to_string()).collect();
    found
        .into_iter()
        .filter(|f| f.picture.as_ref().is_none_or(|p| !ornaments.contains(p)))
        .map(|f| f.figure)
        .collect()
}

/// The document being indexed.
struct Scan<'a, 'input> {
    doc: &'a Document<'input>,
    path: &'a str,
    spine_index: usize,
    /// The book's cover image.
    cover: Option<&'a str>,
}

impl Scan<'_, '_> {
    fn figure(&self, node: Node<'_, '_>, kind: FigureKind, label: &str) -> Figure {
        let cfi = generate(self.doc, DomPoint::Element(node.id()))
            .map(|(steps, _)| CfiPath::new(vec![steps], None).to_string())
            .unwrap_or_default();
        Figure { kind, label: clean_label(label), spine_index: self.spine_index, id: id_around(node), cfi }
    }

    fn resolve(&self, href: &str) -> Option<String> {
        resolve_href(self.path, href).map(|(path, _)| path)
    }
}

/// What to do with an element.
enum Visit {
    Found {
        kind: FigureKind,
        label: String,
        picture: Option<String>,
    },
    /// Look for figures inside it.
    Descend,
    /// Nothing to list in it.
    Skip,
}

fn walk(node: Node<'_, '_>, scan: &Scan<'_, '_>, out: &mut Vec<Found>) {
    for child in node.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        if SKIPPED.contains(&name) || is_hidden(child) || is_cover(child) {
            continue;
        }
        let visit = match name {
            "figure" => figure(child, scan),
            "img" => image(child, scan),
            "svg" => svg(child, scan),
            "table" => table(child),
            "math" => equation(child),
            "audio" => media(child, FigureKind::Audio),
            "video" => media(child, FigureKind::Video),
            _ => Visit::Descend,
        };
        match visit {
            Visit::Found { kind, label, picture } => {
                out.push(Found { figure: scan.figure(child, kind, &label), picture });
            }
            Visit::Descend => walk(child, scan, out),
            Visit::Skip => {}
        }
    }
}

/// A `<figure>`: one entry for it and everything inside, named by its caption.
fn figure(node: Node<'_, '_>, scan: &Scan<'_, '_>) -> Visit {
    let mut kinds = Vec::new();
    let mut inner_label = None;
    for inner in node.descendants().skip(1).filter(|n| n.is_element() && !is_hidden(*n)) {
        let (kind, visit) = match inner.tag_name().name() {
            "img" => (FigureKind::Figure, image(inner, scan)),
            "svg" => (FigureKind::Figure, svg(inner, scan)),
            "table" => (FigureKind::Table, table(inner)),
            // Any math, displayed or not, makes a figure of it.
            "math" => (
                FigureKind::Equation,
                Visit::Found { kind: FigureKind::Equation, label: math_label(inner), picture: None },
            ),
            "audio" => (FigureKind::Audio, media(inner, FigureKind::Audio)),
            "video" => (FigureKind::Video, media(inner, FigureKind::Video)),
            _ => continue,
        };
        if let Visit::Found { label, .. } = visit {
            kinds.push(kind);
            if inner_label.is_none() && !label.is_empty() {
                inner_label = Some(label);
            }
        }
    }
    let priority =
        [FigureKind::Figure, FigureKind::Table, FigureKind::Equation, FigureKind::Video, FigureKind::Audio];
    let Some(kind) = priority.into_iter().find(|k| kinds.contains(k)) else { return Visit::Descend };
    let caption = node.children().find(|c| c.has_tag_name_local("figcaption")).map(text_of);
    let label = caption.filter(|c| !c.is_empty()).or(inner_label).unwrap_or_default();
    Visit::Found { kind, label, picture: None }
}

fn image(node: Node<'_, '_>, scan: &Scan<'_, '_>) -> Visit {
    if is_presentational(node) || is_tiny(node) || has_ornament_class(node) {
        return Visit::Skip;
    }
    let alt = node.attribute("alt").map(str::trim);
    if alt == Some("") && inside_link(node) {
        return Visit::Skip;
    }
    let picture = node.attribute("src").and_then(|src| scan.resolve(src));
    if picture.is_some() && picture.as_deref() == scan.cover {
        return Visit::Skip;
    }
    let label = alt
        .filter(|alt| !is_generic_alt(alt, picture.as_deref()))
        .map(str::to_string)
        .or_else(|| attribute(node, "title"))
        .or_else(|| attribute(node, "aria-label"))
        .or_else(|| caption_near(node))
        .unwrap_or_default();
    Visit::Found { kind: FigureKind::Image, label, picture }
}

/// An inline `<svg>`: a drawing, or a wrapper around a raster `<image>` (as
/// Calibre makes for covers and full-page pictures).
fn svg(node: Node<'_, '_>, scan: &Scan<'_, '_>) -> Visit {
    if is_presentational(node) || is_tiny(node) || has_ornament_class(node) {
        return Visit::Skip;
    }
    let pictures: Vec<String> = node
        .descendants()
        .filter(|n| n.has_tag_name_local("image"))
        .filter_map(|n| n.attribute((XLINK_NS, "href")).or_else(|| n.attribute("href")))
        .filter_map(|href| scan.resolve(href))
        .collect();
    if pictures.iter().any(|p| Some(p.as_str()) == scan.cover) {
        return Visit::Skip;
    }
    let title = node.children().find(|c| c.has_tag_name_local("title")).map(text_of);
    let label = title
        .filter(|t| !t.is_empty())
        .or_else(|| attribute(node, "aria-label"))
        .or_else(|| caption_near(node))
        .unwrap_or_default();
    let picture = if pictures.len() == 1 { pictures.into_iter().next() } else { None };
    Visit::Found { kind: FigureKind::Image, label, picture }
}

fn table(node: Node<'_, '_>) -> Visit {
    // Not data: tables marked as layout, single cells, a picture with its
    // caption, and rows that are mostly links (contents laid out as a table,
    // as in Gutenberg books).
    if is_presentational(node) {
        return Visit::Descend;
    }
    let cells: Vec<Node> =
        node.descendants().filter(|n| n.has_tag_name_local("td") || n.has_tag_name_local("th")).collect();
    if cells.len() < 2 {
        return Visit::Descend;
    }
    let rows: Vec<Node> = node.descendants().filter(|n| n.has_tag_name_local("tr")).collect();
    let linked = rows.iter().filter(|row| row.descendants().any(|n| n.has_tag_name_local("a"))).count();
    if 2 * linked > rows.len() {
        return Visit::Descend;
    }
    let has_picture = node.descendants().any(|n| n.has_tag_name_local("img") || n.has_tag_name_local("svg"));
    if has_picture && text_of(node).chars().count() < 200 {
        return Visit::Descend;
    }
    let caption = node.children().find(|c| c.has_tag_name_local("caption")).map(text_of);
    let label = caption
        .filter(|c| !c.is_empty())
        .or_else(|| attribute(node, "aria-label"))
        .or_else(|| attribute(node, "title"))
        .or_else(|| attribute(node, "summary"))
        .or_else(|| caption_near(node))
        .unwrap_or_default();
    Visit::Found { kind: FigureKind::Table, label, picture: None }
}

/// MathML: listed when displayed (`display="block"`, or alone on its line).
fn equation(node: Node<'_, '_>) -> Visit {
    let displayed = node.attribute("display") == Some("block")
        || node.attribute("mode") == Some("display")
        || stands_alone(node);
    if !displayed {
        return Visit::Skip;
    }
    Visit::Found { kind: FigureKind::Equation, label: math_label(node), picture: None }
}

/// `alttext`, `aria-label` or the TeX annotation of a `<math>`.
fn math_label(node: Node<'_, '_>) -> String {
    attribute(node, "alttext")
        .or_else(|| attribute(node, "aria-label"))
        .or_else(|| {
            node.descendants()
                .find(|n| {
                    n.has_tag_name_local("annotation")
                        && n.attribute("encoding").is_some_and(|e| e.to_ascii_lowercase().contains("tex"))
                })
                .and_then(|n| n.text())
                .map(collapse_whitespace)
        })
        .unwrap_or_default()
}

fn media(node: Node<'_, '_>, kind: FigureKind) -> Visit {
    let label = attribute(node, "title").or_else(|| attribute(node, "aria-label")).unwrap_or_default();
    Visit::Found { kind, label, picture: None }
}

/// Whether the text around a `<math>` (other than whole blocks) is at most an
/// equation number.
fn stands_alone(node: Node<'_, '_>) -> bool {
    let Some(parent) = node.parent_element() else { return false };
    let mut letters = 0;
    for sibling in parent.children().filter(|s| *s != node) {
        if sibling.is_element() && text::BLOCKS.contains(&sibling.tag_name().name()) {
            continue;
        }
        letters += sibling
            .descendants()
            .filter(|n| n.is_text())
            .map(|n| n.text().unwrap_or_default().chars().filter(|c| c.is_alphanumeric()).count())
            .sum::<usize>();
        if letters > 6 {
            return false;
        }
    }
    true
}

/// A caption for a picture or table without one of its own: the short text of
/// the block holding only it (`<p><img/><br/>Fig. 3</p>`), or a neighbouring
/// block whose class or element says it is a caption.
fn caption_near(node: Node<'_, '_>) -> Option<String> {
    let mut block = node;
    for _ in 0..3 {
        let Some(parent) = block.parent_element() else { break };
        if matches!(parent.tag_name().name(), "body" | "section" | "article" | "figure" | "main") {
            break;
        }
        let others =
            parent.children().filter(|c| c.is_element() && *c != block && !c.has_tag_name_local("br"));
        if others.count() > 0 {
            break;
        }
        let text = text_of(parent);
        if !text.is_empty() {
            return (text.chars().count() <= 200).then_some(text);
        }
        block = parent;
    }
    [block.next_sibling_element(), block.prev_sibling_element()]
        .into_iter()
        .flatten()
        .find(|s| is_caption(*s))
        .map(text_of)
        .filter(|t| !t.is_empty())
}

fn is_caption(node: Node<'_, '_>) -> bool {
    node.has_tag_name_local("figcaption")
        || node.has_tag_name_local("caption")
        || node.attribute("class").is_some_and(|c| c.to_ascii_lowercase().contains("caption"))
}

/// The cover, or a cover page: `epub:type="cover"` or `role="doc-cover"`.
fn is_cover(node: Node<'_, '_>) -> bool {
    node.attribute((OPS_NS, "type")).is_some_and(|t| t.split_whitespace().any(|t| t == "cover"))
        || node.attribute("role") == Some("doc-cover")
}

fn is_hidden(node: Node<'_, '_>) -> bool {
    node.has_attribute("hidden")
        || node.attribute("aria-hidden") == Some("true")
        || style_value(node, "display").is_some_and(|v| v.starts_with("none"))
}

fn is_presentational(node: Node<'_, '_>) -> bool {
    matches!(node.attribute("role"), Some("presentation" | "none"))
}

fn has_ornament_class(node: Node<'_, '_>) -> bool {
    node.attribute("class").is_some_and(|class| {
        let class = class.to_ascii_lowercase();
        ORNAMENT_CLASSES.iter().any(|o| class.contains(o))
    })
}

/// A picture inside a link (an icon or a button).
fn inside_link(node: Node<'_, '_>) -> bool {
    node.ancestors().skip(1).take(4).any(|a| a.has_tag_name_local("a") && a.has_attribute("href"))
}

/// Declared width or height under [`MIN_SIZE`] (style first, then attributes).
fn is_tiny(node: Node<'_, '_>) -> bool {
    ["width", "height"].into_iter().any(|dimension| {
        let declared = style_value(node, dimension).or_else(|| node.attribute(dimension));
        declared.and_then(css_px).is_some_and(|px| px < MIN_SIZE)
    })
}

/// A length in CSS pixels: `40`, `40px`, `2.5em`… `None` for percentages,
/// `auto` and anything else relative to the page.
fn css_px(value: &str) -> Option<f64> {
    let value = value.split_whitespace().next()?.to_ascii_lowercase();
    let split = value.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(value.len());
    let number: f64 = value[..split].parse().ok()?;
    let factor = match &value[split..] {
        "" | "px" => 1.0,
        "em" | "rem" => 16.0,
        "ex" => 8.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        _ => return None,
    };
    Some(number * factor)
}

/// The value of `property` in the element's `style` attribute.
fn style_value<'a>(node: Node<'a, '_>, property: &str) -> Option<&'a str> {
    node.attribute("style")?
        .split(';')
        .filter_map(|declaration| declaration.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case(property))
        .map(|(_, value)| value.trim())
}

/// Alt text that names no picture: "image", the file name…
fn is_generic_alt(alt: &str, picture: Option<&str>) -> bool {
    let alt = alt.to_lowercase();
    let file = picture.and_then(|p| p.rsplit('/').next()).unwrap_or_default().to_lowercase();
    let stem = file.rsplit_once('.').map_or(file.as_str(), |(stem, _)| stem);
    let looks_like_file =
        [".jpg", ".jpeg", ".png", ".gif", ".svg", ".webp"].iter().any(|ext| alt.ends_with(ext));
    alt.is_empty() || GENERIC_ALT.contains(&alt.as_str()) || alt == file || alt == stem || looks_like_file
}

fn attribute(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.attribute(name).map(collapse_whitespace).filter(|v| !v.is_empty())
}

fn text_of(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    text::collect(node, false, &mut out);
    collapse_whitespace(&out)
}

/// The element's id, or the nearest enclosing element's.
fn id_around(node: Node<'_, '_>) -> Option<String> {
    node.ancestors()
        .filter(Node::is_element)
        .find_map(|n| n.attribute("id").or_else(|| n.attribute((XML_NS, "id"))).filter(|id| !id.is_empty()))
        .map(str::to_string)
}

/// A first document that is only a picture: the cover of a book that doesn't
/// declare one.
fn looks_like_cover_page(doc: &Document<'_>) -> bool {
    let Some(body) = doc.root_element().children().find(|n| n.has_tag_name_local("body")) else {
        return false;
    };
    let pictures =
        body.descendants().filter(|n| n.has_tag_name_local("img") || n.has_tag_name_local("svg")).count();
    let letters = text_of(body).chars().filter(|c| c.is_alphanumeric()).count();
    pictures == 1 && letters < 10
}

/// Labels: whitespace collapsed, cut at a word boundary near [`MAX_LABEL`].
fn clean_label(label: &str) -> String {
    let label = collapse_whitespace(label);
    let Some((cut, _)) = label.char_indices().nth(MAX_LABEL) else { return label };
    let head = &label[..cut];
    let head = head.rsplit_once(' ').map_or(head, |(words, _)| words);
    format!("{}…", head.trim_end_matches([' ', ',', ';', ':', '.']))
}

/// Element name tests that ignore the namespace (XHTML, SVG and MathML mix).
trait LocalName {
    fn has_tag_name_local(&self, name: &str) -> bool;
}

impl LocalName for Node<'_, '_> {
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{epub, package, xhtml};

    const NAV: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head>
<body><nav epub:type="toc"><ol><li><a href="c1.xhtml">One</a></li></ol></nav>
<nav epub:type="landmarks"><ol><li><a epub:type="cover" href="cover.xhtml">Cover</a></li></ol></nav></body></html>"#;

    const CHAPTER_1: &str = r#"<figure id="fig1"><img src="img/map.png" alt="map"/>
  <figcaption>Figure 1. The   map of the island</figcaption></figure>
<p><img src="img/icon.png" width="16" height="16" alt="*"/> Tiny icon.</p>
<p><a href="c2.xhtml"><img src="img/next.png" alt=""/></a></p>
<section id="s1">
  <div class="pic"><img src="img/photo.jpg" alt=""/></div>
  <p class="caption">A photo of the harbour</p>
  <p>Text <img src="img/orn.png" alt=""/></p>
</section>
<table><caption>Table 1. Prices</caption><tr><th>Item</th><th>Price</th></tr><tr><td>Fish</td><td>3</td></tr></table>
<table role="presentation"><tr><td>layout</td><td>only</td></tr></table>
<table><tr><td>Contents</td><td><table><tr><td></td><td></td><td>PAGE</td></tr>
<tr><td>I.</td><td>Down the Rabbit-hole</td><td><a href="c1.xhtml">1</a></td></tr>
<tr><td>II.</td><td>The Pool of Tears</td><td><a href="text/c2.xhtml">13</a></td></tr></table></td></tr></table>
<p>Inline <math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math> stays in the text.</p>
<math xmlns="http://www.w3.org/1998/Math/MathML" display="block" alttext="E = mc^2"><mi>E</mi></math>
<p><math xmlns="http://www.w3.org/1998/Math/MathML"><semantics><mi>a</mi>
  <annotation encoding="application/x-tex">a^2 + b^2</annotation></semantics></math> (2)</p>
<audio src="a.mp3" title="Birdsong"/>
<div aria-hidden="true"><img src="img/hidden.png" alt="Hidden"/></div>
<img src="img/deco.png" alt="Deco" role="presentation"/>
<img src="img/small.png" alt="Small" style="width: 2em"/>"#;

    const CHAPTER_2: &str = r#"<p><img src="../img/orn.png" alt=""/></p>
<figure><table><tr><td>1</td><td>2</td></tr></table><figcaption>Table 2. Counts</figcaption></figure>
<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5"/></svg>
<svg xmlns="http://www.w3.org/2000/svg" id="d1" viewBox="0 0 100 100"><title>Diagram</title><rect width="5" height="5"/></svg>
<p id="p9"><img src="img/photo2.jpg" alt="photo2.jpg"/></p>
<img src="../cover.jpg" alt="The cover again"/>
<video src="v.mp4"/>
<p><img src="../img/orn.png" alt=""/></p>
<p><img src="img/long.png" alt="An engraving of the whole fleet leaving the harbour at dawn, with the lighthouse, the old customs house, the fishing boats and the gulls above them all"/></p>"#;

    fn book() -> Book {
        let manifest = r#"
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="cover-page" href="cover.xhtml" media-type="application/xhtml+xml"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="text/c2.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover" href="cover.jpg" media-type="image/jpeg" properties="cover-image"/>"#;
        let spine =
            r#"<spine><itemref idref="cover-page"/><itemref idref="c1"/><itemref idref="c2"/></spine>"#;
        let opf = package("3.0", "", manifest, spine);
        let cover = xhtml(
            r#"<img src="cover.jpg" alt="Cover"/><p>A long title page that is still the cover page.</p>"#,
        );
        let c1 = xhtml(CHAPTER_1);
        let c2 = xhtml(CHAPTER_2);
        Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", NAV.as_bytes()),
            ("OEBPS/cover.xhtml", cover.as_bytes()),
            ("OEBPS/c1.xhtml", c1.as_bytes()),
            ("OEBPS/text/c2.xhtml", c2.as_bytes()),
        ]))
        .unwrap()
    }

    #[test]
    fn indexes_figures_and_skips_decorations() {
        let figures = book().figures();
        let summary: Vec<(FigureKind, &str, usize)> =
            figures.iter().map(|f| (f.kind, f.label.as_str(), f.spine_index)).collect();
        assert_eq!(
            summary,
            [
                (FigureKind::Figure, "Figure 1. The map of the island", 1),
                (FigureKind::Image, "A photo of the harbour", 1),
                (FigureKind::Table, "Table 1. Prices", 1),
                (FigureKind::Equation, "E = mc^2", 1),
                (FigureKind::Equation, "a^2 + b^2", 1),
                (FigureKind::Audio, "Birdsong", 1),
                (FigureKind::Table, "Table 2. Counts", 2),
                (FigureKind::Image, "Diagram", 2),
                (FigureKind::Image, "", 2),
                (FigureKind::Video, "", 2),
                (
                    FigureKind::Image,
                    "An engraving of the whole fleet leaving the harbour at dawn, with the lighthouse, the old customs house, the fishing…",
                    2
                ),
            ]
        );
        // Element ids, else the nearest enclosing one.
        assert_eq!(figures[0].id.as_deref(), Some("fig1"));
        assert_eq!(figures[1].id.as_deref(), Some("s1"));
        assert_eq!(figures[2].id, None);
        assert_eq!(figures[7].id.as_deref(), Some("d1"));
        assert_eq!(figures[8].id.as_deref(), Some("p9"));
        // Local CFIs: <body> is /4 in <html>, then element children by even steps.
        assert_eq!(figures[0].cfi, "/4/2[fig1]");
        assert_eq!(figures[1].cfi, "/4/8[s1]/2/2");
        assert_eq!(figures[2].cfi, "/4/10");
    }

    #[test]
    fn cfis_resolve_to_the_figures() {
        let book = book();
        for figure in book.figures() {
            let source = book.document(figure.spine_index).unwrap();
            let source = roxml::xml_compatible(&source);
            let doc = roxml::parse(&source).unwrap();
            let cfi: crate::cfi::Cfi = format!("epubcfi(/6/2!{})", figure.cfi).parse().unwrap();
            let point = crate::cfi::dom::resolve(&doc, &cfi.path.segments[1], None).unwrap();
            let DomPoint::Element(node) = point else { panic!("{} is not an element", figure.cfi) };
            let name = doc.get_node(node).unwrap().tag_name().name();
            let expected: &[&str] = match figure.kind {
                FigureKind::Image => &["img", "svg"],
                FigureKind::Figure => &["figure"],
                FigureKind::Table => &["table", "figure"],
                FigureKind::Equation => &["math"],
                FigureKind::Audio => &["audio"],
                FigureKind::Video => &["video"],
            };
            assert!(expected.contains(&name), "{:?} at {} is a <{name}>", figure.kind, figure.cfi);
        }
    }

    #[test]
    fn filters_by_kind_from_the_cache() {
        let book = book();
        assert_eq!(book.figures_of(FigureKind::Table).len(), 2);
        assert_eq!(book.figures_of(FigureKind::Equation).len(), 2);
        assert_eq!(book.figures_of(FigureKind::Image).len(), 4);
        assert!(book.figures.get().is_some());
    }

    #[test]
    fn reads_declared_sizes() {
        assert_eq!(css_px("40"), Some(40.0));
        assert_eq!(css_px(" 2em "), Some(32.0));
        assert_eq!(css_px("30px !important"), Some(30.0));
        assert_eq!(css_px("100%"), None);
        assert_eq!(css_px("auto"), None);
    }

    #[test]
    fn cuts_long_labels_at_a_word() {
        let long = "word ".repeat(40);
        let label = clean_label(&long);
        assert!(label.ends_with("word…"), "{label}");
        assert!(label.chars().count() <= MAX_LABEL + 1);
        assert_eq!(clean_label("  short \n label "), "short label");
    }
}
