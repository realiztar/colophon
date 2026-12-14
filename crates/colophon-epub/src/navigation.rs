//! The book's own navigation besides its table of contents: landmarks (the
//! EPUB 3 `landmarks` nav, or the EPUB 2 `<guide>`) and the print page list
//! (the EPUB 3 `page-list` nav, or the NCX `pageList`).

use std::collections::HashMap;

use rbook::ebook::toc::TocEntryKind;
use rbook::epub::toc::EpubTocEntry;

use crate::book::{Book, NCX_MEDIA_TYPE, SpineItem, collapse_whitespace, decode_text, resolve_href};
use crate::cfi::roxml;
use crate::encryption::percent_decode;

/// A landmark: where the cover, the table of contents, the start of the text… are.
#[derive(Debug, Clone, PartialEq)]
pub struct Landmark {
    /// What the target is, in EPUB 3 structural semantics: `cover`, `toc`,
    /// `bodymatter`, `titlepage`, `loi`, `lot`… EPUB 2 guide types are mapped
    /// to them (`text` → `bodymatter`, `title-page` → `titlepage`).
    pub kind: String,
    pub label: String,
    pub path: Option<String>,
    pub fragment: Option<String>,
    /// Spine position of `path`, if it is in the reading order.
    pub spine_index: Option<usize>,
}

/// A page of the printed edition the book follows.
#[derive(Debug, Clone, PartialEq)]
pub struct PageTarget {
    /// The page number as printed: `xii`, `37`.
    pub label: String,
    pub path: Option<String>,
    pub fragment: Option<String>,
    /// Spine position of `path`, if it is in the reading order.
    pub spine_index: Option<usize>,
}

impl Book {
    /// Landmarks, from the EPUB 3 `landmarks` nav or else the EPUB 2 `<guide>`.
    pub fn landmarks(&self) -> Vec<Landmark> {
        let landmarks = self.declared_landmarks();
        if is_page_list(&landmarks) { Vec::new() } else { landmarks }
    }

    /// The `landmarks` nav or `<guide>` as written.
    fn declared_landmarks(&self) -> Vec<Landmark> {
        let Some(root) = self.navigation_epub().toc().landmarks() else { return Vec::new() };
        let spine = spine_positions(self.spine());
        root.flatten()
            .map(|entry| {
                let (path, fragment) = target(&entry);
                Landmark {
                    kind: landmark_kind(entry.kind_raw().unwrap_or_default()),
                    label: collapse_whitespace(entry.label()),
                    spine_index: path.as_deref().and_then(|p| spine.get(p).copied()),
                    path,
                    fragment,
                }
            })
            .collect()
    }

    /// The print page list, from the EPUB 3 `page-list` nav or else the NCX
    /// `pageList`. Empty when the book has none. Read once, then cached.
    pub fn page_list(&self) -> Vec<PageTarget> {
        self.page_list.get_or_init(|| self.read_page_list()).clone()
    }

    fn read_page_list(&self) -> Vec<PageTarget> {
        let spine = spine_positions(self.spine());
        let page = |label: String, (path, fragment): Target| PageTarget {
            label,
            spine_index: path.as_deref().and_then(|p| spine.get(p).copied()),
            path,
            fragment,
        };
        if let Some(root) = self.navigation_epub().toc().page_list() {
            let pages: Vec<PageTarget> = root
                .flatten()
                .map(|entry| {
                    let mut label = collapse_whitespace(entry.label());
                    if label.is_empty() {
                        // NCX `<pageTarget value="37">` with an empty label.
                        label = entry.attributes().get_value("value").unwrap_or_default().trim().to_string();
                    }
                    page(label, target(&entry))
                })
                .collect();
            if !pages.is_empty() {
                return pages;
            }
        }
        // rbook reads only one of the nav and the NCX of an EPUB 3 book: the
        // page list may be in the other.
        let pages: Vec<PageTarget> =
            self.ncx_pages().into_iter().map(|(label, target)| page(label, target)).collect();
        if !pages.is_empty() {
            return pages;
        }
        // Last, a page list written as a `landmarks` nav.
        let landmarks = self.declared_landmarks();
        if !is_page_list(&landmarks) {
            return Vec::new();
        }
        landmarks
            .into_iter()
            .map(|l| page(l.label.trim_matches(['[', ']']).trim().to_string(), (l.path, l.fragment)))
            .collect()
    }

    /// The NCX `pageList`, read directly: labels and targets.
    fn ncx_pages(&self) -> Vec<(String, Target)> {
        let Some(ncx) = self.epub().manifest().iter().find(|e| e.media_type() == NCX_MEDIA_TYPE) else {
            return Vec::new();
        };
        let ncx_path = ncx.href().path().decode().into_owned();
        let Ok(bytes) = self.resource(&ncx_path) else { return Vec::new() };
        let source = decode_text(bytes);
        let source = roxml::xml_compatible(&source);
        let Ok(doc) = roxml::parse(&source) else {
            log::warn!("unparseable NCX {ncx_path}");
            return Vec::new();
        };
        doc.descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "pageTarget")
            .map(|target| {
                let text = child(target, "text").and_then(|t| t.text()).map(collapse_whitespace);
                let label = text
                    .filter(|t| !t.is_empty())
                    .or_else(|| target.attribute("value").map(|v| v.trim().to_string()))
                    .unwrap_or_default();
                let src = child(target, "content").and_then(|c| c.attribute("src"));
                let link = src.and_then(|src| resolve_href(&ncx_path, src));
                (label, link.map_or((None, None), |(path, fragment)| (Some(path), fragment)))
            })
            .collect()
    }
}

/// The first descendant element of `node` named `name`.
fn child<'a, 'input>(node: roxmltree::Node<'a, 'input>, name: &str) -> Option<roxmltree::Node<'a, 'input>> {
    node.descendants().find(|n| n.is_element() && n.tag_name().name() == name)
}

/// Spine positions by document path.
fn spine_positions(spine: &[SpineItem]) -> HashMap<&str, usize> {
    spine.iter().map(|item| (item.path.as_str(), item.index)).collect()
}

/// The decoded path and fragment a navigation entry points to.
type Target = (Option<String>, Option<String>);

fn target(entry: &EpubTocEntry<'_>) -> Target {
    let href = entry.href();
    (href.map(|h| h.path().decode().into_owned()), href.and_then(|h| h.fragment()).map(percent_decode))
}

/// Whether a `landmarks` nav is really a page list, as in some Project
/// Gutenberg books (`<nav epub:type="landmarks" aria-label="Page List">`):
/// most of its labels are page numbers.
fn is_page_list(landmarks: &[Landmark]) -> bool {
    let pages = landmarks.iter().filter(|l| is_page_number(&l.label)).count();
    2 * pages > landmarks.len()
}

/// `37`, `xii`, `[iv]`.
fn is_page_number(label: &str) -> bool {
    let number = label.trim_matches(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')'));
    !number.is_empty()
        && (number.chars().all(|c| c.is_ascii_digit())
            || number.chars().all(|c| "ivxlcdm".contains(c.to_ascii_lowercase())))
}

/// A landmark's `epub:type` (or guide `type`) in EPUB 3 vocabulary.
fn landmark_kind(raw: &str) -> String {
    let Some(token) = raw.split_whitespace().next() else { return String::new() };
    let token = token.to_ascii_lowercase();
    match token.as_str() {
        // EPUB 2 guide types without an EPUB 3 spelling in rbook.
        "acknowledgements" => "acknowledgments".into(),
        "notes" => "endnotes".into(),
        // `text` → `bodymatter`, `title-page` → `titlepage`, `copyright` → `copyright-page`.
        other => TocEntryKind::from(other).as_str().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{epub, package, xhtml};

    const NAV: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head>
<body>
<nav epub:type="toc"><ol><li><a href="c1.xhtml">One</a></li><li><a href="c2.xhtml">Two</a></li></ol></nav>
<nav epub:type="landmarks" hidden=""><ol>
  <li><a epub:type="cover" href="cover.xhtml">Cover</a></li>
  <li><a epub:type="toc" href="nav.xhtml#toc">Contents</a></li>
  <li><a epub:type="bodymatter" href="c1.xhtml#start">Start   reading</a></li>
  <li><a epub:type="loi" href="c2.xhtml#illustrations">Illustrations</a></li>
</ol></nav>
<nav epub:type="page-list" hidden=""><ol>
  <li><a href="c1.xhtml#pxii">xii</a></li>
  <li><a href="c1.xhtml#p1">1</a></li>
  <li><a href="c2.xhtml#p37"> 37 </a></li>
</ol></nav>
</body></html>"##;

    const MANIFEST: &str = r#"
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="cover" href="cover.xhtml" media-type="application/xhtml+xml"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>"#;

    const SPINE: &str =
        r#"<spine><itemref idref="cover"/><itemref idref="c1"/><itemref idref="c2"/></spine>"#;

    fn book(files: &[(&str, &[u8])]) -> Book {
        Book::from_bytes(epub(files)).unwrap()
    }

    #[test]
    fn reads_epub3_landmarks_and_page_list() {
        let opf = package("3.0", "", MANIFEST, SPINE);
        let page = xhtml("<p>Text</p>");
        let book = book(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", NAV.as_bytes()),
            ("OEBPS/cover.xhtml", page.as_bytes()),
            ("OEBPS/c1.xhtml", page.as_bytes()),
            ("OEBPS/c2.xhtml", page.as_bytes()),
        ]);
        let landmarks = book.landmarks();
        let kinds: Vec<&str> = landmarks.iter().map(|l| l.kind.as_str()).collect();
        assert_eq!(kinds, ["cover", "toc", "bodymatter", "loi"]);
        assert_eq!(landmarks[0].spine_index, Some(0));
        assert_eq!(landmarks[1].spine_index, None, "the nav is not in the spine");
        assert_eq!(landmarks[2].label, "Start reading");
        assert_eq!(landmarks[2].spine_index, Some(1));
        assert_eq!(landmarks[2].fragment.as_deref(), Some("start"));

        let pages = book.page_list();
        let labels: Vec<&str> = pages.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["xii", "1", "37"]);
        assert_eq!(pages[2].spine_index, Some(2));
        assert_eq!(pages[2].fragment.as_deref(), Some("p37"));
        assert_eq!(pages[2].path.as_deref(), Some("/OEBPS/c2.xhtml"));
    }

    const NCX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <head><meta name="dtb:uid" content="x"/></head>
  <docTitle><text>Test</text></docTitle>
  <navMap>
    <navPoint id="n1" playOrder="1"><navLabel><text>One</text></navLabel><content src="c1.xhtml"/></navPoint>
    <navPoint id="n2" playOrder="2"><navLabel><text>Two</text></navLabel><content src="c2.xhtml"/></navPoint>
  </navMap>
  <pageList>
    <pageTarget id="p5" type="normal" value="5" playOrder="3"><navLabel><text>5</text></navLabel><content src="c1.xhtml#page5"/></pageTarget>
    <pageTarget id="p6" type="normal" value="6" playOrder="4"><navLabel><text></text></navLabel><content src="c2.xhtml#page6"/></pageTarget>
  </pageList>
</ncx>"#;

    #[test]
    fn reads_epub2_guide_and_ncx_page_list() {
        let manifest = r#"
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="cover" href="cover.xhtml" media-type="application/xhtml+xml"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>"#;
        let spine = r#"<spine toc="ncx"><itemref idref="cover"/><itemref idref="c1"/><itemref idref="c2"/></spine>
  <guide>
    <reference type="cover" title="Cover" href="cover.xhtml"/>
    <reference type="title-page" title="Title page" href="c1.xhtml#title"/>
    <reference type="text" title="Text" href="c1.xhtml"/>
    <reference type="acknowledgements" title="Thanks" href="c2.xhtml"/>
  </guide>"#;
        let opf = package("2.0", "", manifest, spine);
        let page = xhtml("<p>Text</p>");
        let book = book(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/toc.ncx", NCX.as_bytes()),
            ("OEBPS/cover.xhtml", page.as_bytes()),
            ("OEBPS/c1.xhtml", page.as_bytes()),
            ("OEBPS/c2.xhtml", page.as_bytes()),
        ]);
        assert_eq!(book.version(), "2.0");
        assert_eq!(book.toc().len(), 2);

        let kinds: Vec<String> = book.landmarks().into_iter().map(|l| l.kind).collect();
        assert_eq!(kinds, ["cover", "titlepage", "bodymatter", "acknowledgments"]);
        assert_eq!(book.landmarks()[1].fragment.as_deref(), Some("title"));

        let pages = book.page_list();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].label, "5");
        assert_eq!(pages[0].spine_index, Some(1));
        assert_eq!(pages[1].label, "6", "an empty label falls back to the value");
        assert_eq!(pages[1].fragment.as_deref(), Some("page6"));
    }

    #[test]
    fn epub3_book_takes_the_page_list_from_its_ncx() {
        let nav = NAV.split("<nav epub:type=\"landmarks\"").next().unwrap().to_string() + "</body></html>";
        let manifest =
            format!(r#"{MANIFEST}<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#);
        let spine = SPINE.replace("<spine>", r#"<spine toc="ncx">"#);
        let opf = package("3.0", "", &manifest, &spine);
        let page = xhtml("<p>Text</p>");
        let book = book(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/toc.ncx", NCX.as_bytes()),
            ("OEBPS/cover.xhtml", page.as_bytes()),
            ("OEBPS/c1.xhtml", page.as_bytes()),
            ("OEBPS/c2.xhtml", page.as_bytes()),
        ]);
        assert!(book.landmarks().is_empty());
        let labels: Vec<String> = book.page_list().into_iter().map(|p| p.label).collect();
        assert_eq!(labels, ["5", "6"]);
    }

    #[test]
    fn a_landmarks_nav_of_page_numbers_is_a_page_list() {
        // As in Project Gutenberg books.
        let nav = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head>
<body>
<nav epub:type="toc"><ol><li><a href="c1.xhtml">One</a></li><li><a href="c2.xhtml">Two</a></li></ol></nav>
<nav epub:type="landmarks" aria-label="Page List"><ol id="pages" class="pagelist">
  <li><a href="cover.xhtml#p4" epub:type="frontmatter">[iv]</a></li>
  <li><a href="c1.xhtml#Page_1" epub:type="normal">[1]</a></li>
  <li><a href="c2.xhtml#Page_2" epub:type="normal">[2]</a></li>
</ol></nav>
</body></html>"#;
        let opf = package("3.0", "", MANIFEST, SPINE);
        let page = xhtml("<p>Text</p>");
        let book = book(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/cover.xhtml", page.as_bytes()),
            ("OEBPS/c1.xhtml", page.as_bytes()),
            ("OEBPS/c2.xhtml", page.as_bytes()),
        ]);
        assert!(book.landmarks().is_empty());
        let pages = book.page_list();
        let labels: Vec<&str> = pages.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["iv", "1", "2"]);
        assert_eq!(pages[1].spine_index, Some(1));
        assert_eq!(pages[1].fragment.as_deref(), Some("Page_1"));
    }

    #[test]
    fn recognises_page_numbers() {
        for label in ["37", "xii", "[iv]", " (12) ", "XLII"] {
            assert!(is_page_number(label), "{label}");
        }
        for label in ["", "[]", "Cover", "Contents", "12a", "Chapter 1"] {
            assert!(!is_page_number(label), "{label}");
        }
    }

    #[test]
    fn maps_guide_types_to_epub3_semantics() {
        assert_eq!(landmark_kind("text"), "bodymatter");
        assert_eq!(landmark_kind("title-page"), "titlepage");
        assert_eq!(landmark_kind("LOI"), "loi");
        assert_eq!(landmark_kind("other.map"), "other.map");
        assert_eq!(landmark_kind(""), "");
    }
}
