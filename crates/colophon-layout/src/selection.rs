//! Text under a finger, ranges of text, and the reader's highlights: what
//! selecting, copying and marking passages need from a laid-out document.
//!
//! A place in the text is a [`TextPos`]: an inline formatting context (a
//! paragraph, say) and a byte offset into the text Parley laid out for it.
//! Such places only hold while the document's layout lives; to keep one,
//! turn it into a DOM position ([`Chapter::dom_point`]), then an EPUB CFI.

use anyrender::PaintScene;
use blitz_dom::NodeId;
use colophon_epub::cfi::dom::DomPoint;
use kurbo::{Affine, Rect};
use parley::{Affinity, Cursor, Selection};
use parley_web::Affinity as MapAffinity;
use peniko::{Color, Fill, Mix};

use crate::chapter::{Chapter, inline_origin, inline_root_of};
use crate::hyphenate::SHY;

/// A place in the text of a laid-out document, between two characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextPos {
    /// The inline formatting context: the block holding the text.
    pub root: NodeId,
    /// Byte offset into the context's laid-out text.
    pub offset: usize,
}

/// A rectangle on a page, in CSS px from the page's top left corner,
/// margins included.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PageRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A highlight to paint over a page: where, and how.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub rects: Vec<PageRect>,
    pub color: [u8; 3],
    /// A line under the text, rather than color behind it.
    pub underline: bool,
}

/// A block of text (a paragraph, say) that shows on a page: all its laid-out
/// text, soft hyphens included, and the byte range of it on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageBlock {
    pub root: NodeId,
    pub text: String,
    pub on_page: std::ops::Range<usize>,
}

impl Chapter {
    /// The blocks of text on page `index`, in reading order: to read the
    /// page aloud a sentence at a time, whole sentences even where a block
    /// runs on from the page before or onto the next.
    pub fn page_blocks(&self, index: usize) -> Vec<PageBlock> {
        let Some(page) = self.pages.get(index) else { return Vec::new() };
        self.blocks_between(page.top, page.bottom)
    }

    /// The blocks of text of the lines that start between `top` and
    /// `bottom`, in CSS px down the document, as
    /// [`page_blocks`](Self::page_blocks) gives them: of a view of
    /// continuous scrolling.
    pub fn blocks_between(&self, top: f32, bottom: f32) -> Vec<PageBlock> {
        let mut blocks: Vec<PageBlock> = Vec::new();
        for (atom, source) in self.atoms.iter().zip(&self.sources) {
            if atom.top < top - 0.5 || atom.top >= bottom {
                continue;
            }
            let Some(line) = source.line else { continue };
            let Some(inline) = self.inline(source.node) else { continue };
            let Some(range) = inline.layout.get(line).map(|l| l.text_range()) else { continue };
            match blocks.iter_mut().find(|b| b.root == source.node) {
                Some(block) => {
                    block.on_page.start = block.on_page.start.min(range.start);
                    block.on_page.end = block.on_page.end.max(range.end);
                }
                None => {
                    blocks.push(PageBlock { root: source.node, text: inline.text.clone(), on_page: range })
                }
            }
        }
        blocks
    }

    /// The place in the text nearest a point of page `index`, given in CSS px
    /// from the page's top left corner, margins included. A point between
    /// lines or in a margin finds the nearest line of the page. `None` when
    /// the page has no text.
    pub fn text_at(&self, index: usize, x: f32, y: f32) -> Option<TextPos> {
        let (root, _, lx, ly) = self.line_near(index, x, y)?;
        let inline = self.inline(root)?;
        let cursor = Cursor::from_point(&inline.layout, lx, ly);
        Some(TextPos { root, offset: cursor.index().min(inline.text.len()) })
    }

    /// The word nearest a point of page `index` (as [`text_at`](Self::text_at)
    /// finds it): its start and its end.
    pub fn word_at(&self, index: usize, x: f32, y: f32) -> Option<(TextPos, TextPos)> {
        let (root, _, lx, ly) = self.line_near(index, x, y)?;
        let inline = self.inline(root)?;
        let range = Selection::word_from_point(&inline.layout, lx, ly).text_range();
        let text = &inline.text;
        let (mut start, mut end) = (range.start.min(text.len()), range.end.min(text.len()));
        // Parley's words keep the spaces after them, and the punctuation
        // around them: the word alone.
        while end > start {
            let c = text[..end].chars().next_back().unwrap_or(' ');
            if c.is_alphanumeric() || c == '\'' || c == '’' || (c == '-' && end - 1 > start) {
                break;
            }
            end -= c.len_utf8();
        }
        while start < end {
            let c = text[start..].chars().next().unwrap_or(' ');
            if c.is_alphanumeric() {
                break;
            }
            start += c.len_utf8();
        }
        if start == end {
            return None;
        }
        Some((TextPos { root, offset: start }, TextPos { root, offset: end }))
    }

    /// `a` and `b` in document order.
    pub fn ordered(&self, a: TextPos, b: TextPos) -> (TextPos, TextPos) {
        if self.order_key(b) < self.order_key(a) { (b, a) } else { (a, b) }
    }

    /// The rectangles the text from `start` to `end` covers on page `index`.
    pub fn range_rects(&self, index: usize, start: TextPos, end: TextPos) -> Vec<PageRect> {
        let Some(page) = self.pages.get(index) else { return Vec::new() };
        let (start, end) = self.ordered(start, end);
        let s = &self.settings;
        let mut rects = Vec::new();
        for (root, from, to) in self.pieces(start, end) {
            let Some(node) = self.doc.get_node(root) else { continue };
            let Some(inline) = node.element_data().and_then(|e| e.inline_layout_data.as_ref()) else {
                continue;
            };
            let layout = &inline.layout;
            let scale = layout.scale();
            let (left, top) = content_origin(node, inline);
            // A line at a time: Parley measures the lines between the
            // first and the last without the room justified text adds.
            let mut boxes = Vec::new();
            for (index, line) in layout.lines().enumerate() {
                let range = line.text_range();
                let (a, b) = (from.max(range.start), to.min(range.end));
                if a >= b {
                    continue;
                }
                let selection = Selection::new(
                    Cursor::from_byte_index(layout, a, Affinity::Downstream),
                    Cursor::from_byte_index(layout, b, Affinity::Upstream),
                );
                boxes.extend(selection.geometry(layout).into_iter().filter(|(_, l)| *l == index));
            }
            for (bounds, line) in boxes {
                // Only the lines this page shows.
                let on_page = self
                    .line_atoms
                    .get(&(root, line))
                    .is_some_and(|&atom| self.shows(page, &self.atoms[atom]));
                if !on_page {
                    continue;
                }
                let x0 = left + bounds.x0 as f32 / scale;
                let x1 = left + bounds.x1 as f32 / scale;
                let y0 = top + bounds.y0 as f32 / scale;
                let y1 = top + bounds.y1 as f32 / scale;
                if x1 - x0 < 0.5 {
                    continue;
                }
                rects.push(PageRect {
                    x: x0 + s.margin_left,
                    y: y0 - page.top + s.margin_top,
                    width: x1 - x0,
                    height: y1 - y0,
                });
            }
        }
        rects
    }

    /// The text from `start` to `end`, a line break between blocks, without
    /// the soft hyphens the layout inserted.
    pub fn range_text(&self, start: TextPos, end: TextPos) -> String {
        let (start, end) = self.ordered(start, end);
        let mut out = String::new();
        for (root, from, to) in self.pieces(start, end) {
            let Some(inline) = self.inline(root) else { continue };
            let Some(text) = inline.text.get(from..to) else { continue };
            let text: String = text.chars().filter(|&c| c != SHY && c != '\u{FFFC}').collect();
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&text);
        }
        out
    }

    /// A place as a DOM position in the book's own text (soft hyphens left
    /// out), for an EPUB CFI.
    pub fn dom_point(&self, pos: TextPos, end: bool) -> Option<DomPoint<NodeId>> {
        let inline = self.inline(pos.root)?;
        let affinity = if end { MapAffinity::Upstream } else { MapAffinity::Downstream };
        let (node, offset) = inline.offset_map.source_position(pos.offset, affinity)?;
        if self.doc.get_node(node)?.text_data().is_some() {
            Some(DomPoint::Text { node, offset: self.hyphenation.to_original(node, offset) })
        } else {
            Some(DomPoint::Element(node))
        }
    }

    /// A DOM position (as [`dom_point`](Self::dom_point) gives it) back as a
    /// place in the laid-out text.
    pub fn text_pos(&self, point: DomPoint<NodeId>) -> Option<TextPos> {
        let (node, offset) = match point {
            DomPoint::Text { node, offset } => (node, offset),
            DomPoint::Element(node) => {
                let root = inline_root_of(&self.doc, node)?;
                let inline = self.inline(root)?;
                let offset = inline.offset_map.layout_range(node).map_or(0, |r| r.start);
                return Some(TextPos { root, offset });
            }
        };
        let offset = self.hyphenation.to_dom(node, offset);
        let root = inline_root_of(&self.doc, node)?;
        let inline = self.inline(root)?;
        let offset = inline
            .offset_map
            .layout_offset(node, offset)
            .or_else(|| inline.offset_map.layout_range(node).map(|r| r.end))?;
        Some(TextPos { root, offset })
    }

    /// The first page showing a place.
    pub fn page_of_pos(&self, pos: TextPos) -> Option<usize> {
        let atom = self.atom_of(pos)?;
        let top = self.atoms[atom].top;
        let index = self.pages.partition_point(|p| p.top <= top + 0.01).saturating_sub(1);
        Some(index)
    }

    /// The `src` of the image under a point of page `index` (CSS px from the
    /// page's corner, margins included), as the book writes it.
    pub fn image_at(&self, index: usize, x: f32, y: f32) -> Option<String> {
        let page = self.pages.get(index)?;
        let s = &self.settings;
        let (x, y) = (x - s.margin_left, page.top + (y - s.margin_top));
        for (&node, &atom) in &self.box_atoms {
            let atom = self.atoms[atom];
            if y < atom.top || y > atom.bottom {
                continue;
            }
            let Some(n) = self.doc.get_node(node) else { continue };
            let Some(element) = n.element_data() else { continue };
            let position = n.absolute_position(0.0, 0.0);
            let size = n.final_layout().size;
            if x < position.x || x > position.x + size.width {
                continue;
            }
            match &*element.name.local {
                "img" => return element.attr(blitz_dom::local_name!("src")).map(str::to_string),
                "image" | "svg" => {
                    // An SVG wrapper around a picture: its `<image>`'s link.
                    let mut stack = vec![node];
                    while let Some(id) = stack.pop() {
                        let Some(child) = self.doc.get_node(id) else { continue };
                        if let Some(e) = child.element_data()
                            && &*e.name.local == "image"
                            && let Some(href) = e.attrs.iter().find(|a| &*a.name.local == "href")
                        {
                            return Some(href.value.to_string());
                        }
                        stack.extend(child.children.iter().copied());
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Whether page `index` shows a picture (that [`image_at`](Self::image_at)
    /// would find).
    pub fn has_images(&self, index: usize) -> bool {
        let Some(page) = self.pages.get(index) else { return false };
        self.box_atoms.iter().any(|(&node, &atom)| {
            let atom = self.atoms[atom];
            atom.bottom > page.top
                && atom.top < page.bottom
                && self
                    .doc
                    .get_node(node)
                    .and_then(|n| n.element_data())
                    .is_some_and(|e| matches!(&*e.name.local, "img" | "svg" | "image"))
        })
    }

    fn inline(&self, root: NodeId) -> Option<&blitz_dom::node::TextLayout> {
        self.doc.get_node(root)?.element_data()?.inline_layout_data.as_deref()
    }

    /// The line of page `index` nearest a point (page CSS px), with the
    /// point in that line's layout coordinates, kept inside the line.
    fn line_near(&self, index: usize, x: f32, y: f32) -> Option<(NodeId, usize, f32, f32)> {
        let page = self.pages.get(index)?;
        let s = &self.settings;
        let (dx, dy) = (x - s.margin_left, page.top + (y - s.margin_top));
        let mut best: Option<(f32, NodeId, usize)> = None;
        for (atom, source) in self.atoms.iter().zip(&self.sources) {
            if atom.top < page.top - 0.5 || atom.top >= page.bottom {
                continue;
            }
            let Some(line) = source.line else { continue };
            let Some(node) = self.doc.get_node(source.node) else { continue };
            let Some(inline) = node.element_data().and_then(|e| e.inline_layout_data.as_ref()) else {
                continue;
            };
            let Some(metrics) = inline.layout.get(line).map(|l| *l.metrics()) else { continue };
            let scale = inline.layout.scale();
            let (left, _) = content_origin(node, inline);
            let x0 = left + metrics.offset / scale;
            let x1 = x0 + metrics.advance / scale;
            let below = (atom.top - dy).max(0.0);
            let above = (dy - atom.bottom).max(0.0);
            let beside = (x0 - dx).max(0.0).max(dx - x1);
            // Lines side by side (columns, table cells) are told apart by
            // their distance across; above all, the nearest line down the page.
            let distance = (below + above) * 3.0 + beside;
            if best.is_none_or(|(d, _, _)| distance < d) {
                best = Some((distance, source.node, line));
            }
        }
        let (_, root, line) = best?;
        let node = self.doc.get_node(root)?;
        let inline = node.element_data()?.inline_layout_data.as_ref()?;
        let metrics = *inline.layout.get(line)?.metrics();
        let scale = inline.layout.scale();
        let (left, top) = content_origin(node, inline);
        let lx = (dx - left) * scale;
        let ly = ((dy - top) * scale).clamp(metrics.block_min_coord + 0.5, metrics.block_max_coord - 0.5);
        Some((root, line, lx, ly))
    }

    /// The atom of the line holding `pos`.
    fn atom_of(&self, pos: TextPos) -> Option<usize> {
        let inline = self.inline(pos.root)?;
        let lines = inline.layout.len();
        let line = inline
            .layout
            .lines()
            .position(|l| l.text_range().contains(&pos.offset))
            .unwrap_or(lines.saturating_sub(1));
        // Lines without an atom (blank ones) take the nearest one above.
        (0..=line)
            .rev()
            .find_map(|l| self.line_atoms.get(&(pos.root, l)).copied())
            .or_else(|| (line..lines).find_map(|l| self.line_atoms.get(&(pos.root, l)).copied()))
    }

    fn order_key(&self, pos: TextPos) -> (usize, usize) {
        (self.atom_of(pos).unwrap_or(usize::MAX), pos.offset)
    }

    /// The pieces of text from `start` to `end` (in order): each inline
    /// formatting context they cross, with the byte range of its text.
    fn pieces(&self, start: TextPos, end: TextPos) -> Vec<(NodeId, usize, usize)> {
        let (Some(first), Some(last)) = (self.atom_of(start), self.atom_of(end)) else { return Vec::new() };
        let mut roots: Vec<NodeId> = Vec::new();
        for source in &self.sources[first..=last.max(first)] {
            if source.line.is_some() && !roots.contains(&source.node) {
                roots.push(source.node);
            }
        }
        roots
            .into_iter()
            .filter_map(|root| {
                let len = self.inline(root)?.text.len();
                let from = if root == start.root { start.offset.min(len) } else { 0 };
                let to = if root == end.root { end.offset.min(len) } else { len };
                (from < to).then_some((root, from, to))
            })
            .collect()
    }
}

/// Where an inline formatting context's layout starts, in document CSS px:
/// its content box's left edge and the top of its first line.
fn content_origin(node: &blitz_dom::Node, inline: &blitz_dom::node::TextLayout) -> (f32, f32) {
    let layout = node.final_layout();
    let position = node.absolute_position(0.0, 0.0);
    let x = position.x + layout.border.left + layout.padding.left + inline.content_box_subpixel_offset.x;
    (x, inline_origin(node, inline))
}

/// Paints highlights over a page painted with `background`: behind the
/// text's color on light pages (multiplied), lighter on dark ones (screen).
pub(crate) fn paint_highlights(
    scene: &mut impl PaintScene,
    marks: &[Highlight],
    background: [u8; 3],
    scale: f64,
) {
    if marks.is_empty() {
        return;
    }
    let [r, g, b] = background;
    let light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b) > 128.0;
    let rect = |p: &PageRect| {
        Rect::new(
            f64::from(p.x) * scale,
            f64::from(p.y) * scale,
            f64::from(p.x + p.width) * scale,
            f64::from(p.y + p.height) * scale,
        )
    };
    for mark in marks {
        let [r, g, b] = mark.color;
        if mark.underline {
            let color = Color::from_rgb8(r, g, b);
            for p in &mark.rects {
                let r = rect(p);
                let thick = (1.6 * scale).max(1.0);
                let line = Rect::new(r.x0, r.y1 - thick * 1.2, r.x1, r.y1 - thick * 0.2);
                scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &line, Default::default());
            }
            continue;
        }
        let Some(bounds) = mark.rects.iter().map(rect).reduce(|a, b| a.union(b)) else { continue };
        let (mix, color) = if light {
            (Mix::Multiply, Color::from_rgb8(r, g, b))
        } else {
            // A darker shade, so that light text stays readable on it.
            let dim = |c: u8| (f32::from(c) * 0.42) as u8;
            (Mix::Screen, Color::from_rgb8(dim(r), dim(g), dim(b)))
        };
        scene.push_layer(Fill::NonZero, mix, 1.0, Affine::IDENTITY, &bounds.inflate(1.0, 1.0), None, None);
        for p in &mark.rects {
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &rect(p), Default::default());
        }
        scene.pop_layer();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;
    use std::sync::Arc;

    use super::*;
    use crate::Settings;

    /// An EPUB of one document with `body` as its body.
    pub(crate) fn book_of(body: &str) -> Arc<colophon_epub::Book> {
        book_with("", "", body)
    }

    /// An EPUB of one document, with `metadata` in its package, `head` in
    /// the document's head and `body` as its body.
    pub(crate) fn book_with(metadata: &str, head: &str, body: &str) -> Arc<colophon_epub::Book> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let stored =
            zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let files = [
            ("mimetype", "application/epub+zip".to_string()),
            (
                "META-INF/container.xml",
                r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_string(),
            ),
            (
                "book.opf",
                format!(r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">test</dc:identifier><dc:title>Test</dc:title><dc:language>en</dc:language>{metadata}</metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="c1"/></spine></package>"#),
            ),
            (
                "nav.xhtml",
                r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">One</a></li></ol></nav></body></html>"#.to_string(),
            ),
            (
                "c1.xhtml",
                format!(r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title>{head}</head><body>{body}</body></html>"#),
            ),
        ];
        for (name, text) in files {
            zip.start_file(name, stored).expect("zip entry");
            zip.write_all(text.as_bytes()).expect("zip write");
        }
        let bytes = zip.finish().expect("zip").into_inner();
        Arc::new(colophon_epub::Book::from_bytes(bytes).expect("a valid EPUB"))
    }

    fn chapter(body: &str) -> Chapter {
        let book = book_of(body);
        let settings = Settings { hyphenate: false, justify: false, ..Settings::default() };
        Chapter::layout(&book, 0, &settings, &crate::font_context()).expect("layout")
    }

    #[test]
    fn select_copy_and_keep() {
        let chapter = chapter("<p>Hello brave new world.</p><p>Second paragraph here.</p>");
        let s = &chapter.settings;
        let first_line = s.margin_top + s.font_size * s.line_height * 0.5;
        // The first word, from a point on it.
        let (start, end) = chapter.word_at(0, s.margin_left + 3.0, first_line).expect("a word");
        assert_eq!(chapter.range_text(start, end), "Hello");
        // Everything, from a point above the text to one far below it.
        let top = chapter.text_at(0, 0.0, 0.0).expect("the first line");
        let bottom = chapter.text_at(0, 10_000.0, s.margin_top + 400.0).expect("the last line");
        assert_eq!(chapter.range_text(bottom, top), "Hello brave new world.\nSecond paragraph here.");
        let rects = chapter.range_rects(0, top, bottom);
        assert_eq!(rects.len(), 2, "{rects:?}");
        assert!(
            rects[0].y < rects[1].y && rects.iter().all(|r| r.width > 10.0 && r.x >= s.margin_left - 1.0)
        );
        // Kept as DOM positions, and found again.
        let kept =
            (chapter.dom_point(start, false).expect("start"), chapter.dom_point(end, true).expect("end"));
        assert!(matches!(kept.0, DomPoint::Text { offset: 0, .. }), "{:?}", kept.0);
        assert!(matches!(kept.1, DomPoint::Text { offset: 5, .. }), "{:?}", kept.1);
        assert_eq!(chapter.text_pos(kept.0), Some(start));
        assert_eq!(chapter.text_pos(kept.1), Some(end));
        assert_eq!(chapter.page_of_pos(end), Some(0));
    }

    #[test]
    fn marks_paint_over_the_page() {
        let mut chapter = chapter("<p>Marked words on a page.</p>");
        let s = chapter.settings.clone();
        let (start, end) = chapter.word_at(0, s.margin_left + 3.0, s.margin_top + 10.0).expect("a word");
        let rects = chapter.range_rects(0, start, end);
        let (width, height) = chapter.page_size_px();
        let mut renderer =
            <anyrender_vello_cpu::VelloCpuImageRenderer as anyrender::ImageRenderer>::new(width, height);
        let mut plain = Vec::new();
        chapter.render_page(0, &mut renderer, &mut plain);
        let mut marked = Vec::new();
        let mark = Highlight { rects: rects.clone(), color: [255, 214, 0], underline: false };
        chapter.render_page_marked(0, &mut renderer, &mut marked, &[mark]);
        // A pixel inside the word's box, between letters' strokes or not:
        // the page's white turned yellow there, or the ink stayed dark.
        let r = rects[0];
        let at = |x: f32, y: f32| {
            let (x, y) = ((x * s.scale) as usize, (y * s.scale) as usize);
            let i = (y * width as usize + x) * 4;
            (plain[i..i + 4].to_vec(), marked[i..i + 4].to_vec())
        };
        let (before, after) = at(r.x + 0.5, r.y + 0.5);
        assert_eq!(before[..3], [255, 255, 255]);
        assert!(after[2] < 80 && after[0] > 200, "{after:?}");
        // Outside it, nothing changed.
        let (before, after) = at(r.x + r.width + 40.0, r.y + r.height + 30.0);
        assert_eq!(before, after);
    }
}

#[cfg(test)]
mod spacing {
    use super::tests::book_of;
    use crate::{Chapter, Settings};

    /// The width the first line of a paragraph takes, in CSS px.
    fn first_line_width(settings: &Settings) -> f32 {
        let book = book_of("<p>Few words here.</p><p>Next.</p>");
        let chapter = Chapter::layout(&book, 0, settings, &crate::font_context()).expect("layout");
        let s = &chapter.settings;
        let rects = chapter.range_rects(
            0,
            chapter.text_at(0, 0.0, 0.0).expect("text"),
            chapter.text_at(0, 10_000.0, s.margin_top + s.font_size).expect("text"),
        );
        rects[0].x + rects[0].width
    }

    #[test]
    fn reader_spacing_applies() {
        let base = Settings { hyphenate: false, justify: false, ..Settings::default() };
        let plain = first_line_width(&base);
        let letters = first_line_width(&Settings { letter_spacing: 0.1, ..base.clone() });
        let words = first_line_width(&Settings { word_spacing: 0.5, ..base.clone() });
        let indent = first_line_width(&Settings { indent: Some(2.0), ..base.clone() });
        assert!(letters > plain + 20.0, "{plain} {letters}");
        assert!(words > plain + 10.0, "{plain} {words}");
        assert!(indent > plain + 20.0, "{plain} {indent}");
    }
}
