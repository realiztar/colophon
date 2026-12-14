//! How the publisher wants the pages shown: fixed layout (`pre-paginated`)
//! documents, their size (viewport), which side of a spread each page goes
//! on, vertical writing, and the stylesheets a document applies.

use std::ops::Range;

use crate::book::{Book, decode_text, non_empty, resolve_href};
use crate::features::{has_vertical_writing, start_tags};

const APPLE_DISPLAY_OPTIONS: &str = "/META-INF/com.apple.ibooks.display-options.xml";

/// Which side of a two-page spread a page of a fixed-layout book goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageSpread {
    /// Not said: the page follows the one before.
    Auto,
    Left,
    Right,
    /// Alone, across the middle of the spread.
    Center,
}

/// When a fixed-layout book wants two pages side by side (`rendition:spread`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spreads {
    /// Never: one page at a time.
    None,
    /// In a landscape window (also `auto`, and when the book says nothing).
    Landscape,
    /// In any window wide enough.
    Both,
}

impl Book {
    /// Whether the whole book is laid out by its publisher (`pre-paginated`),
    /// unless a document says otherwise: EPUB 3 `rendition:layout`, the
    /// EPUB 2 `fixed-layout` flag (Kobo, Amazon) or Apple's display options.
    pub fn fixed_layout(&self) -> bool {
        let meta = self.epub().metadata();
        let meta_value = |property: &str| meta.by_property(property).find_map(|m| non_empty(m.value()));
        meta_value("rendition:layout").is_some_and(|v| v == "pre-paginated")
            || meta_value("fixed-layout").is_some_and(|v| v.eq_ignore_ascii_case("true"))
            || apple_fixed_layout(self)
    }

    /// Whether document `index` of the reading order is a fixed-layout page:
    /// its own `rendition:layout-…` property, else the book's.
    pub fn is_fixed(&self, index: usize) -> bool {
        let Some(item) = self.spine().get(index) else { return false };
        let has = |property: &str| item.properties.iter().any(|p| p == property);
        if has("rendition:layout-pre-paginated") {
            true
        } else if has("rendition:layout-reflowable") {
            false
        } else {
            self.fixed_layout()
        }
    }

    /// The side of a spread document `index` goes on, as its spine entry says.
    pub fn page_spread(&self, index: usize) -> PageSpread {
        let Some(item) = self.spine().get(index) else { return PageSpread::Auto };
        let mut side = PageSpread::Auto;
        for property in &item.properties {
            side = match property.strip_prefix("rendition:").unwrap_or(property) {
                "page-spread-left" => PageSpread::Left,
                "page-spread-right" => PageSpread::Right,
                "page-spread-center" | "spread-none" => PageSpread::Center,
                _ => continue,
            };
        }
        side
    }

    /// When the book wants spreads (`rendition:spread`).
    pub fn spreads(&self) -> Spreads {
        let meta = self.epub().metadata();
        match meta.by_property("rendition:spread").find_map(|m| non_empty(m.value())).as_deref() {
            Some("none") => Spreads::None,
            Some("both") => Spreads::Both,
            // `portrait` asked for spreads in portrait only, which the
            // specification has dropped: landscape is the sensible reading.
            _ => Spreads::Landscape,
        }
    }

    /// The size in CSS px a fixed-layout document is laid out at: its
    /// `<meta name="viewport">`, the `viewBox` (or size) of an SVG document,
    /// else the book's `rendition:viewport`. `None` if none is given.
    pub fn viewport(&self, index: usize) -> Option<(f32, f32)> {
        let item = self.spine().get(index)?;
        let own = self.document(index).ok().and_then(|source| {
            if item.media_type.contains("svg") { svg_size(&source) } else { meta_viewport(&source) }
        });
        own.or_else(|| {
            let meta = self.epub().metadata();
            meta.by_property("rendition:viewport").find_map(|m| parse_viewport(m.value()))
        })
    }
}

impl Book {
    /// Whether a content document (its path and source) is set in vertical
    /// writing: its own styles, or a stylesheet it applies, give a vertical
    /// `writing-mode`. Alternate stylesheets do not count.
    pub fn is_vertical(&self, path: &str, source: &str) -> bool {
        has_vertical_writing(source)
            || style_links(source).iter().filter(|link| !link.alternate).any(|link| {
                let Some((css, _)) = link.href.and_then(|href| resolve_href(path, href)) else {
                    return false;
                };
                self.resource(&css).is_ok_and(|bytes| has_vertical_writing(&decode_text(bytes)))
            })
    }
}

/// A document's source with only the stylesheets a reader applies on: its
/// own and preferred ones, not its alternate ones (`rel="alternate
/// stylesheet"`), which Blitz would load too. With `horizontal`, for a
/// document in vertical writing shown horizontally, its horizontal
/// alternate (EPUB Alternate Style Tags: `class="horizontal"`) replaces its
/// vertical stylesheets (`class="vertical"`), when it has one.
pub fn choose_stylesheets(source: &str, horizontal: bool) -> String {
    let links = style_links(source);
    let swap = horizontal && links.iter().any(|link| link.alternate && link.has_class("horizontal"));
    let mut chosen = source.to_string();
    // From the end, so that the ranges before stay where they are.
    for link in links.iter().rev() {
        let on = match link.alternate {
            true => swap && link.has_class("horizontal"),
            false => !(swap && link.has_class("vertical")),
        };
        if link.alternate || !on {
            // Without the `stylesheet` token, a link loads nothing.
            chosen.replace_range(link.rel.clone(), if on { "stylesheet" } else { "alternate" });
        }
    }
    chosen
}

/// A `<link>` of a document to a stylesheet.
struct StyleLink<'a> {
    /// Where its `rel` value is in the document.
    rel: Range<usize>,
    /// An alternate stylesheet, which applies only when chosen.
    alternate: bool,
    href: Option<&'a str>,
    class: &'a str,
}

impl StyleLink<'_> {
    fn has_class(&self, class: &str) -> bool {
        self.class.split_whitespace().any(|c| c.eq_ignore_ascii_case(class))
    }
}

/// The stylesheet links of a document, leaving out those in comments.
fn style_links(source: &str) -> Vec<StyleLink<'_>> {
    start_tags(source)
        .filter(|(at, name)| name.eq_ignore_ascii_case("link") && !in_comment(source, *at))
        .filter_map(|(at, _)| {
            let tag = &source[at..at + source[at..].find('>')?];
            let rel = attribute(tag, "rel")?;
            let tokens = || rel.split_whitespace();
            if !tokens().any(|t| t.eq_ignore_ascii_case("stylesheet")) {
                return None;
            }
            // `rel` is a slice of `source`: where it starts in it.
            let start = rel.as_ptr() as usize - source.as_ptr() as usize;
            Some(StyleLink {
                rel: start..start + rel.len(),
                alternate: tokens().any(|t| t.eq_ignore_ascii_case("alternate")),
                href: attribute(tag, "href"),
                class: attribute(tag, "class").unwrap_or_default(),
            })
        })
        .collect()
}

/// Whether byte `at` of markup is inside a comment.
fn in_comment(source: &str, at: usize) -> bool {
    source[..at].rfind("<!--").is_some_and(|open| !source[open..at].contains("-->"))
}

/// The spreads of a fixed-layout book, in reading order: each with its two
/// slots in reading order, the first one the left page (the right one when
/// `rtl`). `pages` has each document's side, or `None` for a document that
/// is not a fixed page, which gets a spread of its own (it flows in pages of
/// its own), as does a centered page. A page whose side is not given takes
/// the next free slot; a book's first page goes alone on the second slot,
/// as the first page of a printed book (a recto) does.
pub fn pair_pages(pages: &[Option<PageSpread>], rtl: bool) -> Vec<[Option<usize>; 2]> {
    let slot_of = |side: PageSpread| match (side, rtl) {
        (PageSpread::Left, false) | (PageSpread::Right, true) => Some(0),
        (PageSpread::Right, false) | (PageSpread::Left, true) => Some(1),
        _ => None,
    };
    let mut spreads = Vec::new();
    let mut current: [Option<usize>; 2] = [None, None];
    // The next free slot of `current`.
    let mut next = 1;
    for (index, page) in pages.iter().enumerate() {
        let slot = match page {
            Some(side @ (PageSpread::Left | PageSpread::Right)) => slot_of(*side),
            Some(PageSpread::Auto) => Some(next % 2),
            Some(PageSpread::Center) | None => None,
        };
        let Some(slot) = slot else {
            if current != [None, None] {
                spreads.push(current);
            }
            spreads.push([Some(index), None]);
            current = [None, None];
            next = 0;
            continue;
        };
        if slot < next && current != [None, None] {
            spreads.push(current);
            current = [None, None];
        }
        current[slot] = Some(index);
        next = slot + 1;
        if next == 2 {
            spreads.push(current);
            current = [None, None];
            next = 0;
        }
    }
    if current != [None, None] {
        spreads.push(current);
    }
    spreads
}

/// Apple's `com.apple.ibooks.display-options.xml` with `fixed-layout` set.
pub(crate) fn apple_fixed_layout(book: &Book) -> bool {
    if !book.epub().contains_resource(APPLE_DISPLAY_OPTIONS) {
        return false;
    }
    let Ok(bytes) = book.resource(APPLE_DISPLAY_OPTIONS) else { return false };
    let source = decode_text(bytes);
    let Ok(doc) = roxmltree::Document::parse(&source) else { return false };
    doc.descendants().any(|n| {
        n.has_tag_name("option")
            && n.attribute("name") == Some("fixed-layout")
            && n.text().is_some_and(|t| t.trim() == "true")
    })
}

/// The size a viewport declaration gives: `width=1200, height=1600` (also
/// with `;` between, `px` after the numbers, or other keys around).
/// Values like `device-width` give nothing.
pub fn parse_viewport(content: &str) -> Option<(f32, f32)> {
    let (mut width, mut height) = (None, None);
    for pair in content.split([',', ';']) {
        let Some((key, value)) = pair.split_once('=') else { continue };
        let value = value.trim().trim_end_matches("px").trim();
        let Ok(number) = value.parse::<f32>() else { continue };
        if !(number.is_finite() && number > 0.0) {
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "width" => width = Some(number),
            "height" => height = Some(number),
            _ => {}
        }
    }
    Some((width?, height?))
}

/// The viewport of an XHTML document: its `<meta name="viewport">`.
fn meta_viewport(source: &str) -> Option<(f32, f32)> {
    start_tags(source).filter(|(_, name)| name.eq_ignore_ascii_case("meta")).find_map(|(at, _)| {
        let tag = &source[at..at + source[at..].find('>')?];
        let name = attribute(tag, "name")?;
        if !name.trim().eq_ignore_ascii_case("viewport") {
            return None;
        }
        parse_viewport(attribute(tag, "content")?)
    })
}

/// The size of an SVG document: its `viewBox`, else its `width` and
/// `height` when they are lengths in px (not percentages).
fn svg_size(source: &str) -> Option<(f32, f32)> {
    let (at, _) = start_tags(source).find(|(_, name)| *name == "svg")?;
    let tag = &source[at..at + source[at..].find('>')?];
    if let Some(view_box) = attribute(tag, "viewBox") {
        let numbers: Vec<f32> = view_box
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|n| !n.is_empty())
            .filter_map(|n| n.parse().ok())
            .collect();
        if let [_, _, width, height] = numbers[..]
            && width > 0.0
            && height > 0.0
        {
            return Some((width, height));
        }
    }
    let length = |name: &str| -> Option<f32> {
        let value = attribute(tag, name)?.trim();
        let number = value.strip_suffix("px").unwrap_or(value).trim().parse::<f32>().ok()?;
        (number > 0.0).then_some(number)
    };
    Some((length("width")?, length("height")?))
}

/// The value of attribute `name` in a start tag (`<meta name="x" …`), as
/// written: entities are not decoded.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    while let Some(i) = rest.find(name) {
        let before = rest[..i].bytes().last();
        let after = rest[i + name.len()..].trim_start();
        rest = &rest[i + name.len()..];
        if !matches!(before, Some(b' ' | b'\t' | b'\n' | b'\r')) {
            continue;
        }
        let Some(value) = after.strip_prefix('=').map(str::trim_start) else { continue };
        let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\'')) else { continue };
        let value = &value[1..];
        return value.find(quote).map(|end| &value[..end]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{epub, package, xhtml};

    #[test]
    fn reads_viewport_declarations() {
        assert_eq!(parse_viewport("width=1200, height=1577"), Some((1200.0, 1577.0)));
        assert_eq!(parse_viewport(" height = 800px ; width = 600px "), Some((600.0, 800.0)));
        assert_eq!(parse_viewport("width=1024,height=697,initial-scale=1"), Some((1024.0, 697.0)));
        assert_eq!(parse_viewport("width=device-width, height=device-height"), None);
        assert_eq!(parse_viewport("width=600"), None);
        assert_eq!(parse_viewport("width=0, height=10"), None);
    }

    #[test]
    fn finds_the_viewport_of_documents() {
        let page = r#"<html><head><meta content="width=1474, height=2324" name="viewport"/>
            <meta name="author" content="width=1, height=1"/></head><body/></html>"#;
        assert_eq!(meta_viewport(page), Some((1474.0, 2324.0)));
        assert_eq!(meta_viewport("<html><head><meta charset='utf-8'/></head></html>"), None);
        let svg = r#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="100%"
            height="100%" viewBox="0 0 1100 1700"><rect/></svg>"#;
        assert_eq!(svg_size(svg), Some((1100.0, 1700.0)));
        assert_eq!(svg_size(r#"<svg width="300px" height='200'></svg>"#), Some((300.0, 200.0)));
        assert_eq!(svg_size(r#"<svg width="100%" height="100%"></svg>"#), None);
    }

    #[test]
    fn pairs_pages_in_spreads() {
        use PageSpread::{Auto, Center, Left, Right};
        // No sides given: the first page alone on the right, then pairs.
        let auto = [Some(Auto); 5];
        let pairs = [[None, Some(0)], [Some(1), Some(2)], [Some(3), Some(4)]];
        assert_eq!(pair_pages(&auto, false), pairs);
        // Right to left, the second slot is the left page: the same pairs.
        assert_eq!(pair_pages(&auto, true), pairs);
        // Sides as a publisher gives them (Page Blanche starts on the right).
        let sides = [Some(Right), Some(Left), Some(Right), Some(Right), Some(Left)];
        let expected = [[None, Some(0)], [Some(1), Some(2)], [None, Some(3)], [Some(4), None]];
        assert_eq!(pair_pages(&sides, false), expected);
        // A manga starting on the left page, right to left.
        let manga = [Some(Left), Some(Right), Some(Left), None];
        assert_eq!(pair_pages(&manga, true), [[None, Some(0)], [Some(1), Some(2)], [Some(3), None]]);
        // A centered page, and a flowing document, stand alone.
        let mixed = [Some(Left), Some(Center), Some(Auto), Some(Auto), None, Some(Auto)];
        let expected =
            [[Some(0), None], [Some(1), None], [Some(2), Some(3)], [Some(4), None], [Some(5), None]];
        assert_eq!(pair_pages(&mixed, false), expected);
        // Every page lands in exactly one slot, in reading order.
        let all: Vec<usize> = pair_pages(&sides, true).iter().flatten().flatten().copied().collect();
        assert_eq!(all, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn reads_layout_and_sides_from_the_package() {
        let manifest = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="p1" href="p1.xhtml" media-type="application/xhtml+xml"/>
    <item id="p2" href="p2.xhtml" media-type="application/xhtml+xml"/>
    <item id="p3" href="p3.svg" media-type="image/svg+xml"/>
    <item id="about" href="about.xhtml" media-type="application/xhtml+xml"/>"#;
        let metadata = r#"<meta property="rendition:layout">pre-paginated</meta>
    <meta property="rendition:spread">both</meta>
    <meta property="rendition:viewport">width=500, height=700</meta>"#;
        let spine = r#"<spine page-progression-direction="rtl">
    <itemref idref="p1" properties="page-spread-left"/>
    <itemref idref="p2" properties="rendition:page-spread-center"/>
    <itemref idref="p3"/>
    <itemref idref="about" properties="rendition:layout-reflowable"/></spine>"#;
        let opf = package("3.0", metadata, manifest, spine);
        let nav = xhtml(r#"<nav epub:type="toc"><ol><li><a href="p1.xhtml">1</a></li></ol></nav>"#);
        let p1 = xhtml("<p>One</p>")
            .replace("<title>", r#"<meta name="viewport" content="width=1200, height=1600"/><title>"#);
        let p2 = xhtml("<p>Two</p>");
        let p3 = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 400"/>"#;
        let book = Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/p1.xhtml", p1.as_bytes()),
            ("OEBPS/p2.xhtml", p2.as_bytes()),
            ("OEBPS/p3.svg", p3.as_bytes()),
            ("OEBPS/about.xhtml", p2.as_bytes()),
        ]))
        .unwrap();
        assert!(book.fixed_layout());
        assert!(book.is_fixed(0) && book.is_fixed(2) && !book.is_fixed(3));
        assert_eq!(book.spreads(), Spreads::Both);
        let sides: Vec<PageSpread> = (0..4).map(|i| book.page_spread(i)).collect();
        assert_eq!(sides, [PageSpread::Left, PageSpread::Center, PageSpread::Auto, PageSpread::Auto]);
        assert_eq!(book.viewport(0), Some((1200.0, 1600.0)));
        assert_eq!(book.viewport(1), Some((500.0, 700.0)), "the book's viewport");
        assert_eq!(book.viewport(2), Some((300.0, 400.0)));
    }

    #[test]
    fn a_reflowable_book_has_fixed_pages_only_where_it_says() {
        let manifest = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="plate" href="plate.xhtml" media-type="application/xhtml+xml"/>"#;
        let spine = r#"<spine><itemref idref="c1"/>
    <itemref idref="plate" properties="rendition:layout-pre-paginated rendition:spread-none"/></spine>"#;
        let opf = package("3.0", "", manifest, spine);
        let nav = xhtml(r#"<nav epub:type="toc"><ol><li><a href="c1.xhtml">1</a></li></ol></nav>"#);
        let c1 = xhtml("<p>Text</p>");
        let book = Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/c1.xhtml", c1.as_bytes()),
            ("OEBPS/plate.xhtml", c1.as_bytes()),
        ]))
        .unwrap();
        assert!(!book.fixed_layout());
        assert!(!book.is_fixed(0) && book.is_fixed(1));
        assert_eq!(book.page_spread(1), PageSpread::Center);
        assert_eq!(book.spreads(), Spreads::Landscape);
        assert_eq!(book.viewport(1), None);
    }

    #[test]
    fn chooses_the_stylesheets_a_reader_applies() {
        let head = r#"<link rel="alternate stylesheet" type="text/css" href="h.css"
        class="horizontal" title="Yoko" />
  <link rel="stylesheet" type="text/css" href="v.css" class="vertical" title="Tate" />
  <!-- <link rel="alternate stylesheet" href="old.css"/> -->
  <link rel="stylesheet" href="base.css"/>"#;
        // As published: the alternate stylesheet is off.
        let chosen = choose_stylesheets(head, false);
        assert!(chosen.contains(r#"rel="alternate" type="text/css" href="h.css""#));
        assert!(chosen.contains(r#"rel="stylesheet" type="text/css" href="v.css""#));
        assert!(chosen.contains(r#"<link rel="alternate stylesheet" href="old.css"/>"#), "a comment");
        // Shown horizontally: the horizontal alternate instead of the vertical one.
        let chosen = choose_stylesheets(head, true);
        assert!(chosen.contains(r#"rel="stylesheet" type="text/css" href="h.css""#));
        assert!(chosen.contains(r#"rel="alternate" type="text/css" href="v.css""#));
        assert!(chosen.contains(r#"<link rel="stylesheet" href="base.css"/>"#));
        // Without a horizontal alternate, the vertical stylesheet stays.
        let single =
            r#"<link rel="stylesheet" href="v.css" class="vertical"/><link rel="icon" href="i.png"/>"#;
        assert_eq!(choose_stylesheets(single, true), single);
    }

    #[test]
    fn finds_vertical_writing_in_a_document_and_its_stylesheets() {
        let manifest = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="text/c2.xhtml" media-type="application/xhtml+xml"/>
    <item id="c3" href="text/c3.xhtml" media-type="application/xhtml+xml"/>
    <item id="v" href="css/vertical.css" media-type="text/css"/>
    <item id="h" href="css/horizontal.css" media-type="text/css"/>"#;
        let spine = r#"<spine page-progression-direction="rtl"><itemref idref="c1"/><itemref idref="c2"/>
    <itemref idref="c3"/></spine>"#;
        let opf = package("3.0", "", manifest, spine);
        let nav = xhtml(r#"<nav epub:type="toc"><ol><li><a href="text/c1.xhtml">1</a></li></ol></nav>"#);
        let with_head = |head: &str| xhtml("<p>x</p>").replace("<title>", &format!("{head}<title>"));
        // Vertical by its stylesheet, with a horizontal alternate.
        let c1 = with_head(
            r#"<link rel="alternate stylesheet" href="../css/horizontal.css" class="horizontal"/>
            <link rel="stylesheet" href="../css/vertical.css" class="vertical"/>"#,
        );
        // Vertical by its own style.
        let c2 = with_head(r#"<style>html { writing-mode: vertical-rl }</style>"#);
        // Horizontal, with a vertical alternate it does not apply.
        let c3 = with_head(
            r#"<link rel="stylesheet" href="../css/horizontal.css"/>
            <link rel="alternate stylesheet" href="../css/vertical.css"/>"#,
        );
        let book = Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/text/c1.xhtml", c1.as_bytes()),
            ("OEBPS/text/c2.xhtml", c2.as_bytes()),
            ("OEBPS/text/c3.xhtml", c3.as_bytes()),
            ("OEBPS/css/vertical.css", b"html { -epub-writing-mode: vertical-rl; }"),
            ("OEBPS/css/horizontal.css", b"html { max-width: 28em; }"),
        ]))
        .unwrap();
        let vertical: Vec<bool> =
            (0..3).map(|i| book.is_vertical(&book.spine()[i].path, &book.document(i).unwrap())).collect();
        assert_eq!(vertical, [true, true, false]);
    }
}
