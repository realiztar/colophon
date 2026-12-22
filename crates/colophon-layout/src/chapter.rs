//! One content document of a book, laid out and split into pages.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyrender::{ImageRenderer, PaintScene};
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, Node, NodeId, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use colophon_epub::Book;
use colophon_epub::book::resolve_href;
use colophon_epub::cfi::dom::DomPoint;
use colophon_epub::cfi::roxml::xml_compatible;
use colophon_epub::rendition::choose_stylesheets;
use kurbo::{Affine, Rect};
use parley::PositionedLayoutItem;
use parley_web::Affinity;
use peniko::{Color, Fill};

use crate::breaks::{self, BreakSide};
use crate::compat;
use crate::dom::BlitzDom;
use crate::hyphenate::{Hyphenation, Language, SHY};
use crate::net::{EpubNetProvider, url_for};
use crate::paginate::{self, Atom, Page, Rules};
use crate::selection::Highlight;
use crate::{Error, Settings};

/// What produced an atom: a line of an inline formatting context, or a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AtomSource {
    pub(crate) node: NodeId,
    pub(crate) line: Option<usize>,
}

/// Time spent in each phase of [`Chapter::layout`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Timings {
    /// XHTML parsing and DOM construction.
    pub parse: Duration,
    /// Inserting soft hyphens.
    pub hyphenate: Duration,
    /// Style resolution and layout.
    pub layout: Duration,
    /// Finding forced breaks and splitting into pages.
    pub paginate: Duration,
}

/// A link of a page, as [`Chapter::link_at`] finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Where it leads, as the book writes it: relative to its document.
    pub href: String,
    /// The book marks it as a note reference (`epub:type="noteref"`).
    pub note: bool,
    /// Its text, like "12" or "*".
    pub text: String,
}

/// A fixed-layout page: laid out at the size its publisher gave it, then
/// scaled to fit the reader's page and placed in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fixed {
    /// The reader's page in its CSS px, margins included.
    area: (f32, f32),
    /// The size the page is laid out at, in the book's CSS px.
    viewport: (f32, f32),
    /// The images painted, in device pixels: as large as the reader's pages.
    size_px: (u32, u32),
    /// The reader's device pixels per CSS px.
    scale: f32,
}

impl Fixed {
    /// A page of `viewport` (the reader's own page if the book gives no
    /// size) in the page `settings` describe.
    pub(crate) fn new(settings: &Settings, viewport: Option<(f32, f32)>) -> Self {
        let s = settings;
        let area =
            (s.page_width + s.margin_left + s.margin_right, s.page_height + s.margin_top + s.margin_bottom);
        let size_px = ((area.0 * s.scale).round() as u32, (area.1 * s.scale).round() as u32);
        Self { area, viewport: viewport.unwrap_or(area), size_px, scale: s.scale }
    }

    /// How much the page is scaled to fit the reader's: as large as it fits whole.
    pub(crate) fn fit(&self) -> f32 {
        (self.area.0 / self.viewport.0).min(self.area.1 / self.viewport.1)
    }

    /// Settings that lay the page out at its own size, and put it in the
    /// reader's page: `align` 0 against the left edge, 1 against the right
    /// one (toward the spine of a spread), 0.5 centered. The margins are
    /// the room around it, in the page's CSS px. The rest is `base`'s.
    pub(crate) fn settings(&self, base: &Settings, align: f32) -> Settings {
        let fit = self.fit();
        let (width, height) = self.viewport;
        let free_x = (self.area.0 / fit - width).max(0.0);
        let free_y = (self.area.1 / fit - height).max(0.0);
        Settings {
            page_width: width,
            page_height: height,
            margin_left: free_x * align,
            margin_right: free_x * (1.0 - align),
            margin_top: free_y / 2.0,
            margin_bottom: free_y / 2.0,
            scale: self.scale * fit,
            hyphenate: false,
            ..base.clone()
        }
    }
}

/// The page a fixed-layout SVG document is shown in.
fn svg_page(path: &str) -> String {
    let src = url_for(path).replace('&', "&amp;");
    format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><style>html, body {{ margin: 0; height: 100%; }}
        img {{ display: block; width: 100%; height: 100%; }}</style></head><body><img src="{src}" alt=""/></body></html>"#
    )
}

/// Lays out a document written vertically as horizontal text: the sizes it
/// gives the page for vertical lines (a height for the line length) do not
/// fit horizontal ones.
const HORIZONTAL_CSS: &str = "html, body, body * { writing-mode: horizontal-tb !important; }
     html { max-height: none !important; max-width: none !important; }";

/// A content document laid out in pages.
pub struct Chapter {
    pub(crate) doc: HtmlDocument,
    pub(crate) pages: Vec<Page>,
    pub(crate) atoms: Vec<Atom>,
    pub(crate) sources: Vec<AtomSource>,
    /// Atom of each line (inline formatting context, line index) that has one.
    pub(crate) line_atoms: HashMap<(NodeId, usize), usize>,
    /// Atom of each element drawn as one box (images, rules).
    pub(crate) box_atoms: HashMap<NodeId, usize>,
    pub(crate) hyphenation: Hyphenation,
    /// The geometry of the pages: the reader's settings, or for a fixed
    /// layout page, its own size and place (see [`Fixed::settings`]).
    pub(crate) settings: Settings,
    /// Set for a fixed-layout page.
    pub(crate) fixed: Option<Fixed>,
    /// A document in vertical writing, laid out horizontally.
    horizontal: bool,
    timings: Timings,
}

impl std::fmt::Debug for Chapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chapter").field("pages", &self.pages.len()).finish_non_exhaustive()
    }
}

impl Chapter {
    /// Lays out spine item `spine_index` of `book` with `settings`. A fixed
    /// layout page (`pre-paginated`) is laid out at its own size, as one
    /// page scaled to fit, with none of the reader's typography.
    pub fn layout(
        book: &Arc<Book>,
        spine_index: usize,
        settings: &Settings,
        fonts: &FontContext,
    ) -> Result<Self, Error> {
        let item = book.spine().get(spine_index).ok_or(Error::NoSuchDocument(spine_index))?;
        let path = item.path.clone();
        let fixed = book.is_fixed(spine_index).then(|| Fixed::new(settings, book.viewport(spine_index)));
        let reader = settings;
        let settings = &match fixed {
            Some(fixed) => fixed.settings(reader, 0.5),
            // Bands of a scrolling column meet: no margins above and below.
            None if reader.scroll => Settings {
                page_height: reader.page_height + reader.margin_top + reader.margin_bottom,
                margin_top: 0.0,
                margin_bottom: 0.0,
                ..reader.clone()
            },
            None => reader.clone(),
        };
        let source = match fixed.is_some() && item.media_type.contains("svg") {
            true => svg_page(&path),
            false => book.document(spine_index)?,
        };
        // Blitz cannot lay out vertical text yet: such a document is shown
        // horizontally, with its horizontal stylesheet if it has one.
        let horizontal = book.is_vertical(&path, &source);
        let source = choose_stylesheets(&source, horizontal);

        let start = Instant::now();
        let scale = settings.scale;
        let mut ua_stylesheets = vec![UserAgentStylesheet::default_sheet()];
        if fixed.is_none() {
            ua_stylesheets.push(UserAgentStylesheet::parse(&settings.reader_css()));
        }
        if horizontal {
            ua_stylesheets.push(UserAgentStylesheet::parse(HORIZONTAL_CSS));
        }
        // Audio and video stand in the page as boxes the app fills.
        ua_stylesheets.push(UserAgentStylesheet::parse(crate::media::MEDIA_CSS));
        let config = DocumentConfig {
            viewport: Some(Viewport::new(
                (settings.page_width * scale).round() as u32,
                (settings.page_height * scale).round() as u32,
                scale,
                ColorScheme::Light,
            )),
            base_url: Some(url_for(&path)),
            ua_stylesheets,
            net_provider: Some(Arc::new(EpubNetProvider { book: Arc::clone(book) })),
            font_ctx: Some(fonts.clone()),
            ..Default::default()
        };
        let mut doc = HtmlDocument::from_xml(
            &crate::math::draw_equations(
                xml_compatible(&source),
                if fixed.is_some() { f32::INFINITY } else { settings.page_width / settings.font_size },
            ),
            config,
        );
        let parse = start.elapsed();

        let start = Instant::now();
        let hyphenation = if settings.hyphenate {
            let language = book.language().as_deref().and_then(Language::from_tag);
            Hyphenation::apply(&mut doc, language)
        } else {
            Hyphenation::default()
        };
        let hyphenate = start.elapsed();

        let start = Instant::now();
        // The first pass loads the stylesheets; the second the fonts and images
        // they reference (all delivered synchronously by the net provider).
        doc.resolve_at_frame_time();
        doc.resolve_at_frame_time();
        let repaired = compat::fix_pseudo_tables(&mut doc) + compat::fix_list_markers(&mut doc);
        if repaired > 0 {
            // Incremental layout would keep the boxes it already built (none,
            // for the children a table dropped): rebuild everything once.
            doc.set_incremental_layout(false);
            doc.resolve_at_frame_time();
            doc.set_incremental_layout(true);
        }
        compat::keep_thin_borders(&mut doc);
        let layout = start.elapsed();

        let start = Instant::now();
        let mut atoms = Vec::new();
        let mut sources = Vec::new();
        let root = doc.root_element().id;
        collect_atoms(&doc, root, false, &mut atoms, &mut sources);
        let pages = if fixed.is_some() {
            // One page, whatever overflows it.
            let first_atom = (!atoms.is_empty()).then_some(0);
            vec![Page { top: 0.0, bottom: settings.page_height, first_atom }]
        } else if settings.scroll {
            // Some room after the end, before the next document.
            let content = atoms.iter().map(|a| a.trail).fold(0.0, f32::max);
            let height = doc.root_element().final_layout().size.height.max(content);
            paginate::bands(&atoms, height + 2.0 * settings.font_size, settings.page_height)
        } else {
            let forced = forced_break_positions(&doc, book, &path);
            let rules = Rules { page_height: settings.page_height, orphans: 2, widows: 2 };
            paginate::paginate(&atoms, &forced, &rules)
        };
        let line_atoms =
            sources.iter().enumerate().filter_map(|(i, s)| Some(((s.node, s.line?), i))).collect();
        let box_atoms =
            sources.iter().enumerate().filter(|(_, s)| s.line.is_none()).map(|(i, s)| (s.node, i)).collect();
        let paginate = start.elapsed();

        Ok(Self {
            doc,
            pages,
            atoms,
            sources,
            line_atoms,
            box_atoms,
            hyphenation,
            settings: settings.clone(),
            fixed,
            horizontal,
            timings: Timings { parse, hyphenate, layout, paginate },
        })
    }

    /// Whether this is a fixed-layout page, laid out by its publisher.
    pub fn is_fixed(&self) -> bool {
        self.fixed.is_some()
    }

    /// Whether this document is written vertically and shown horizontally,
    /// as Colophon cannot lay out vertical text yet.
    pub fn shown_horizontally(&self) -> bool {
        self.horizontal
    }

    /// Places a fixed-layout page in the reader's page: `align` 0 against
    /// the left edge, 1 against the right one, 0.5 centered. (In a spread,
    /// pages sit against the spine.) Nothing to do for other documents.
    pub fn set_align(&mut self, align: f32) {
        if let Some(fixed) = self.fixed {
            self.settings = fixed.settings(&self.settings, align);
        }
    }

    /// Size of a page in CSS px, margins included: the unit of the points
    /// [`link_at`](Self::link_at) and the selection take. For a fixed
    /// layout page, the page's own px.
    pub fn page_size_css(&self) -> (f32, f32) {
        let s = &self.settings;
        (s.page_width + s.margin_left + s.margin_right, s.page_height + s.margin_top + s.margin_bottom)
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    pub fn timings(&self) -> Timings {
        self.timings
    }

    pub fn document(&self) -> &BaseDocument {
        &self.doc
    }

    /// The document for EPUB CFIs: its text is the book's own, and offsets in
    /// [`page_start`](Self::page_start) and [`page_of`](Self::page_of) refer to it.
    pub fn cfi_dom(&self) -> BlitzDom<'_> {
        BlitzDom::hyphenated(&self.doc, &self.hyphenation)
    }

    /// Size in device pixels of the images [`render_page`](Self::render_page) produces.
    pub fn page_size_px(&self) -> (u32, u32) {
        if let Some(fixed) = self.fixed {
            return fixed.size_px;
        }
        let s = &self.settings;
        (
            ((s.page_width + s.margin_left + s.margin_right) * s.scale).round() as u32,
            ((s.page_height + s.margin_top + s.margin_bottom) * s.scale).round() as u32,
        )
    }

    /// Paints page `index` (margins included) with `renderer`, which must be
    /// [`page_size_px`](Self::page_size_px) large, into `buffer` as RGBA8.
    pub fn render_page<R: ImageRenderer>(&mut self, index: usize, renderer: &mut R, buffer: &mut Vec<u8>) {
        self.render_page_marked(index, renderer, buffer, &[]);
    }

    /// Paints page `index` as [`render_page`](Self::render_page) does, with
    /// the reader's highlights over the text.
    pub fn render_page_marked<R: ImageRenderer>(
        &mut self,
        index: usize,
        renderer: &mut R,
        buffer: &mut Vec<u8>,
        marks: &[Highlight],
    ) {
        let page = self.pages[index];
        let s = self.settings.clone();
        let (width, height) = self.page_size_px();
        let scale = f64::from(s.scale);
        let left = (f64::from(s.margin_left) * scale).round();
        let top = (f64::from(s.margin_top) * scale).round();
        // Only what belongs to this page: not the partial lines above or below.
        let mut clip = Rect::new(0.0, top, f64::from(width), top + f64::from(page.bottom - page.top) * scale);
        let fixed = self.fixed.is_some();
        if fixed {
            // A fixed layout page is a white sheet of its own size.
            clip.x0 = left;
            clip.x1 = left + f64::from(s.page_width) * scale;
        }
        let [r, g, b] = s.theme.background;
        let background = Color::from_rgb8(r, g, b);
        let background_rgb = if fixed { [0xFF; 3] } else { s.theme.background };

        // Lines on this page broken at a soft hyphen.
        let lines: Vec<(NodeId, usize)> = self
            .atoms
            .iter()
            .zip(&self.sources)
            .filter(|(a, _)| self.shows(&page, a))
            .filter_map(|(_, s)| Some((s.node, s.line?)))
            .filter(|&(node, line)| ends_with_soft_hyphen(&self.doc, node, line))
            .collect();

        self.doc.set_viewport_scroll(blitz_dom::Point { x: 0.0, y: f64::from(page.top) });
        let doc: &mut BaseDocument = &mut self.doc;
        renderer.render_to_vec(
            |scene| {
                let full = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
                scene.fill(Fill::NonZero, Affine::IDENTITY, background, None, &full, Default::default());
                if fixed {
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::WHITE,
                        None,
                        &clip,
                        Default::default(),
                    );
                }
                scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &clip);
                blitz_paint::paint_scene(scene, doc, scale, width, height, left as u32, top as u32);
                let origin = Affine::translate((left, top - f64::from(page.top) * scale));
                paint_hyphens(scene, doc, &lines, origin, scale);
                scene.pop_layer();
                crate::selection::paint_highlights(scene, marks, background_rgb, scale);
            },
            buffer,
        );
    }

    /// Height of the whole laid-out document, in CSS px.
    pub fn document_height(&self) -> f32 {
        self.doc.root_element().final_layout().size.height
    }

    /// Paints the document from `top` (CSS px) down, with no margins and no
    /// pages, filling `renderer`, whose size is `size` in pixels: to compare
    /// the layout with other engines.
    pub fn render_region<R: ImageRenderer>(
        &mut self,
        top: f32,
        size: (u32, u32),
        renderer: &mut R,
        buffer: &mut Vec<u8>,
    ) {
        let scale = f64::from(self.settings.scale);
        let [r, g, b] = self.settings.theme.background;
        let background = Color::from_rgb8(r, g, b);
        self.doc.set_viewport_scroll(blitz_dom::Point { x: 0.0, y: f64::from(top) });
        let doc: &mut BaseDocument = &mut self.doc;
        let (width, height) = size;
        renderer.render_to_vec(
            |scene| {
                let full = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
                scene.fill(Fill::NonZero, Affine::IDENTITY, background, None, &full, Default::default());
                blitz_paint::paint_scene(scene, doc, scale, width, height, 0, 0);
            },
            buffer,
        );
    }

    /// Whether `page` shows atom `atom`: one that starts on it, or in
    /// continuous scrolling, where lines cut by the edge of a band show on
    /// both bands, one that reaches into it.
    pub(crate) fn shows(&self, page: &Page, atom: &Atom) -> bool {
        if self.settings.scroll && self.fixed.is_none() {
            atom.bottom > page.top && atom.top < page.bottom
        } else {
            atom.top >= page.top - 0.5 && atom.top < page.bottom
        }
    }

    /// The DOM position where page `index` starts: the first character of the
    /// first line starting on it, or the first image. `None` when nothing starts
    /// on the page (the middle of an image taller than a page).
    pub fn page_start(&self, index: usize) -> Option<DomPoint<NodeId>> {
        let page = self.pages.get(index)?;
        let Some(atom) = page.first_atom else {
            // A document with nothing to show (blank paragraphs only) still
            // has a position: its body.
            return (index == 0).then(|| DomPoint::Element(self.body()));
        };
        self.atom_start(atom)
    }

    /// The DOM position at the top of a view that starts `y` CSS px down
    /// the document: the first line (or image) at least half below `y`.
    /// What continuous scrolling saves as the place of the view.
    pub fn point_at(&self, y: f32) -> Option<DomPoint<NodeId>> {
        match self.atoms.iter().position(|a| (a.top + a.bottom) / 2.0 >= y) {
            Some(atom) => self.atom_start(atom),
            None => self.page_start(self.pages.len().saturating_sub(1)),
        }
    }

    /// The DOM position where atom `atom` starts: its first visible
    /// character, or its element.
    fn atom_start(&self, atom: usize) -> Option<DomPoint<NodeId>> {
        let AtomSource { node, line } = *self.sources.get(atom)?;
        let Some(line) = line else { return Some(DomPoint::Element(node)) };
        let inline = self.doc.get_node(node)?.element_data()?.inline_layout_data.as_ref()?;
        let start = inline.layout.get(line)?.text_range().start;
        let (source_node, offset) = inline.offset_map.source_position(start, Affinity::Downstream)?;
        // The first visible character: lines can start with collapsed white
        // space, or with an inline element (`<span>`, `<a>`…), which has no box
        // of its own. Text positions are also the sturdiest CFIs.
        Some(match visible_text_from(&self.doc, source_node, offset) {
            Some((node, offset)) => {
                DomPoint::Text { node, offset: self.hyphenation.to_original(node, offset) }
            }
            None => DomPoint::Element(source_node),
        })
    }

    fn body(&self) -> NodeId {
        let root = self.doc.root_element();
        root.children
            .iter()
            .copied()
            .find(|&c| self.doc.get_node(c).and_then(local_name) == Some("body"))
            .unwrap_or(root.id)
    }

    /// The page showing a DOM position.
    pub fn page_of(&self, point: DomPoint<NodeId>) -> Option<usize> {
        let (top, _) = self.extent_of(point)?;
        let index = self.pages.partition_point(|p| p.top <= top + 0.01).saturating_sub(1);
        // A position in the gap a natural break leaves between two pages (an
        // empty element in the dropped margins) belongs to the page after it,
        // where what follows it is.
        let in_gap = self.pages.get(index).is_some_and(|p| top >= p.bottom) && index + 1 < self.pages.len();
        Some(index + usize::from(in_gap))
    }

    /// Vertical extent, in document CSS px, of what shows a DOM position (in
    /// the book's text): its line, or the top of a block element.
    pub fn extent_of(&self, point: DomPoint<NodeId>) -> Option<(f32, f32)> {
        match point {
            DomPoint::Text { node, offset } => {
                let offset = self.hyphenation.to_dom(node, offset);
                let root = inline_root_of(&self.doc, node)?;
                let inline = self.doc.get_node(root)?.element_data()?.inline_layout_data.as_ref()?;
                let layout_offset = inline.offset_map.layout_offset(node, offset).or_else(|| {
                    // Past the end of the node: its last character.
                    inline.offset_map.layout_range(node).map(|r| r.end.saturating_sub(1))
                })?;
                let line = inline
                    .layout
                    .lines()
                    .position(|l| l.text_range().contains(&layout_offset))
                    .unwrap_or_else(|| inline.layout.len().saturating_sub(1));
                self.line_extent(root, line)
            }
            DomPoint::Element(node) if self.box_atoms.contains_key(&node) => {
                let atom = self.atoms[self.box_atoms[&node]];
                Some((atom.top, atom.bottom))
            }
            DomPoint::Element(node) => match self.inline_element_line(node) {
                Some((root, line)) => self.line_extent(root, line),
                None => {
                    let y = self.doc.get_node(node)?.absolute_position(0.0, 0.0).y;
                    Some((y, y))
                }
            },
        }
    }

    /// The atoms the pages were cut from (line boxes and whole boxes).
    pub fn atoms(&self) -> &[Atom] {
        &self.atoms
    }

    /// The page where the element with this `id` starts: the target of a
    /// link such as a table of contents entry's `#fragment`.
    pub fn page_of_id(&self, id: &str) -> Option<usize> {
        self.page_of(DomPoint::Element(self.node_of_id(id)?))
    }

    /// Where the element with this `id` starts, in document CSS px.
    pub fn top_of_id(&self, id: &str) -> Option<f32> {
        Some(self.extent_of(DomPoint::Element(self.node_of_id(id)?))?.0)
    }

    fn node_of_id(&self, id: &str) -> Option<NodeId> {
        let mut stack = vec![self.doc.root_element().id];
        while let Some(current) = stack.pop() {
            let node = self.doc.get_node(current)?;
            if node.element_data().and_then(|e| e.attr(blitz_dom::local_name!("id"))) == Some(id) {
                return Some(current);
            }
            stack.extend(node.children.iter().rev().copied());
        }
        None
    }

    /// The link under a point of page `index`, given in CSS px from the
    /// page's top left corner, margins included: where it leads as the book
    /// writes it, and whether the book marks it as a note reference.
    pub fn link_at(&self, index: usize, x: f32, y: f32) -> Option<Link> {
        let page = self.pages.get(index)?;
        let s = &self.settings;
        let (x, y) = (x - s.margin_left, page.top + (y - s.margin_top));
        if y < page.top || y >= page.bottom || x < 0.0 || x > s.page_width {
            return None;
        }
        let hit = self.doc.hit(x, y)?;
        let mut node = Some(hit.node_id);
        while let Some(id) = node {
            let current = self.doc.get_node(id)?;
            if let Some(element) = current.element_data()
                && &*element.name.local == "a"
                && let Some(href) = element.attr(blitz_dom::local_name!("href"))
            {
                // `epub:type="noteref"`, with or without its namespace.
                let note = element.attrs.iter().any(|a| {
                    a.name.local.ends_with("type") && a.value.split_whitespace().any(|t| t == "noteref")
                });
                let text = current.text_content().trim().to_string();
                return Some(Link { href: href.to_string(), note, text });
            }
            node = current.parent;
        }
        None
    }

    /// Whether page `index` may have a link on it: a block with a line on
    /// the page holds one.
    pub fn has_links(&self, index: usize) -> bool {
        let Some(page) = self.pages.get(index) else { return false };
        let mut seen = Vec::new();
        for (atom, source) in self.atoms.iter().zip(&self.sources) {
            if atom.top < page.top - 0.5 || atom.top >= page.bottom || seen.contains(&source.node) {
                continue;
            }
            seen.push(source.node);
            let mut stack = vec![source.node];
            while let Some(id) = stack.pop() {
                let Some(node) = self.doc.get_node(id) else { continue };
                if node.element_data().is_some_and(|e| {
                    &*e.name.local == "a" && e.attr(blitz_dom::local_name!("href")).is_some()
                }) {
                    return true;
                }
                stack.extend(node.children.iter().copied());
            }
        }
        false
    }

    /// The text of page `index`, a line per line of the page, without the
    /// soft hyphens the layout inserted: to search it, or to send it to an
    /// assistant when the reader asks.
    pub fn page_text(&self, index: usize) -> String {
        let Some(page) = self.pages.get(index) else { return String::new() };
        self.text_between(page.top, page.bottom)
    }

    /// The text of the lines that start between `top` and `bottom`, in CSS
    /// px down the document, as [`page_text`](Self::page_text) gives it: of
    /// a view of continuous scrolling.
    pub fn text_between(&self, top: f32, bottom: f32) -> String {
        let mut text = String::new();
        // The last line broke a word at a soft hyphen: the next goes on.
        let mut joined = true;
        for (atom, source) in self.atoms.iter().zip(&self.sources) {
            if atom.top < top - 0.5 || atom.top >= bottom {
                continue;
            }
            let Some(line) = source.line else { continue };
            let Some(inline) =
                self.doc.get_node(source.node).and_then(|n| n.element_data()?.inline_layout_data.as_ref())
            else {
                continue;
            };
            let Some(range) = inline.layout.get(line).map(|l| l.text_range()) else { continue };
            let Some(words) = inline.text.get(range) else { continue };
            let broken = words.trim_end().ends_with(SHY);
            let words: String = words.chars().filter(|&c| c != SHY).collect();
            let words = words.trim();
            if !words.is_empty() {
                if !text.is_empty() && !joined {
                    text.push('\n');
                }
                text.push_str(words);
                joined = broken;
            }
        }
        text
    }
}

impl Chapter {
    /// The line where an inline element (or the text inside it) starts: its
    /// inline formatting context and line index. `None` for blocks.
    fn inline_element_line(&self, node: NodeId) -> Option<(NodeId, usize)> {
        let n = self.doc.get_node(node)?;
        let root = n.inline_root_ancestor()?.id;
        if root == node {
            return None; // A block: it has a box.
        }
        let inline = self.doc.get_node(root)?.element_data()?.inline_layout_data.as_ref()?;
        let start = match inline.offset_map.layout_range(node) {
            Some(range) => range.start,
            None => inline.offset_map.layout_offset(first_text_in(&self.doc, node)?, 0)?,
        };
        let line = inline.layout.lines().position(|l| l.text_range().end > start)?;
        Some((root, line))
    }

    /// Extent of line `line` of the inline formatting context `root`: that of
    /// its atom, or of the line box for lines without one (blank lines, white
    /// space around an inline-block).
    fn line_extent(&self, root: NodeId, line: usize) -> Option<(f32, f32)> {
        if let Some(&atom) = self.line_atoms.get(&(root, line)) {
            return Some((self.atoms[atom].top, self.atoms[atom].bottom));
        }
        let node = self.doc.get_node(root)?;
        let inline = node.element_data()?.inline_layout_data.as_ref()?;
        let metrics = inline.layout.get(line)?.metrics();
        let origin = inline_origin(node, inline);
        let scale = inline.layout.scale();
        Some((origin + metrics.block_min_coord / scale, origin + metrics.block_max_coord / scale))
    }
}

/// Whether line `line` of the inline formatting context `node` ends at a soft
/// hyphen (and is not the paragraph's last line).
fn ends_with_soft_hyphen(doc: &BaseDocument, node: NodeId, line: usize) -> bool {
    let Some(inline) = doc.get_node(node).and_then(|n| n.element_data()?.inline_layout_data.as_ref()) else {
        return false;
    };
    line + 1 < inline.layout.len()
        && inline.layout.get(line).is_some_and(|l| inline.text[l.text_range()].ends_with(SHY))
}

/// Paints a hyphen after each line of `lines` (inline formatting context and
/// line index), which Parley broke at a soft hyphen without drawing one. The
/// hyphen hangs in the margin: line breaking did not make room for it.
/// `origin` maps document CSS px (times `scale`) to the page image.
fn paint_hyphens(
    scene: &mut impl PaintScene,
    doc: &BaseDocument,
    lines: &[(NodeId, usize)],
    origin: Affine,
    scale: f64,
) {
    for &(node_id, line) in lines {
        let Some(node) = doc.get_node(node_id) else { continue };
        let Some(inline) = node.element_data().and_then(|e| e.inline_layout_data.as_ref()) else { continue };
        let Some(line) = inline.layout.get(line) else { continue };
        let Some(glyph_run) = line
            .items()
            .filter_map(|item| match item {
                PositionedLayoutItem::GlyphRun(run) => Some(run),
                PositionedLayoutItem::InlineBox(_) => None,
            })
            .last()
        else {
            continue;
        };
        let run = glyph_run.run();
        let font = run.font();
        let Some(glyph) = hyphen_glyph(font) else { continue };
        let layout = node.final_layout();
        let position = node.absolute_position(0.0, 0.0);
        let x = position.x + layout.border.left + layout.padding.left + inline.content_box_subpixel_offset.x;
        let y = inline_origin(node, inline);
        let transform = origin * Affine::translate((f64::from(x) * scale, f64::from(y) * scale));
        let coords: Vec<i16> = run.normalized_coords().iter().map(|c| c.to_bits()).collect();
        let skew =
            run.synthesis().skew().map(|angle| Affine::skew(-f64::from(angle).to_radians().tan(), 0.0));
        let color = text_color(doc, glyph_run.style().brush.id);
        scene.draw_glyphs(
            font,
            run.font_size(),
            anyrender::GlyphPixelSnap::Hinted,
            &coords,
            kurbo::Vec2::ZERO,
            Fill::NonZero,
            &anyrender::Paint::from(color),
            1.0,
            transform,
            skew,
            std::iter::once(anyrender::Glyph {
                id: glyph,
                x: glyph_run.offset() + glyph_run.advance(),
                y: glyph_run.baseline(),
            }),
            anyrender::AntiAliasing::Enabled,
        );
    }
}

/// The font's glyph for HYPHEN (U+2010), or HYPHEN-MINUS.
fn hyphen_glyph(font: &peniko::FontData) -> Option<u32> {
    let font = skrifa::FontRef::from_index(font.data.data(), font.index).ok()?;
    let charmap = skrifa::MetadataProvider::charmap(&font);
    charmap.map('\u{2010}').or_else(|| charmap.map('-')).map(|g| g.to_u32())
}

/// The computed `color` of an element, from its serialized value.
fn text_color(doc: &BaseDocument, node: NodeId) -> Color {
    let value = doc.resolved_style_value(node, "color");
    let parse = || -> Option<Color> {
        let inner = value.strip_prefix("rgba(").or_else(|| value.strip_prefix("rgb("))?.strip_suffix(')')?;
        let mut parts = inner.split(',').map(|p| p.trim().parse::<f32>().ok());
        let (r, g, b) = (parts.next()??, parts.next()??, parts.next()??);
        let a = parts.next().flatten().unwrap_or(1.0);
        Some(Color::new([r / 255.0, g / 255.0, b / 255.0, a]))
    };
    parse().unwrap_or(Color::BLACK)
}

/// Document position of the top of an inline formatting context's layout.
pub(crate) fn inline_origin(node: &Node, inline: &blitz_dom::node::TextLayout) -> f32 {
    let layout = node.final_layout();
    node.absolute_position(0.0, 0.0).y
        + layout.border.top
        + layout.padding.top
        + inline.content_box_subpixel_offset.y
        + inline.block_offset
}

/// The first non-white-space character at or after `offset` in `node`, in
/// document order (looking a few nodes ahead at most).
fn visible_text_from(doc: &BaseDocument, node: NodeId, offset: usize) -> Option<(NodeId, usize)> {
    let (mut current, mut start) = match compat::generated_content_owner(doc, node) {
        // Generated text (`::before`, `::after`) is not in the book: start
        // right after it, in the owner's content or past the owner.
        Some((owner, true)) => (next_in_document_order(doc, owner), 0),
        Some((owner, false)) => (next_after_subtree(doc, owner), 0),
        None => (Some(node), offset),
    };
    for _ in 0..64 {
        let id = current?;
        let n = doc.get_node(id)?;
        if let Some(text) = n.text_data()
            && let Some(rest) = text.content.get(start..)
            && let Some(i) = rest.find(|c: char| !c.is_ascii_whitespace())
        {
            return Some((id, start + i));
        }
        start = 0;
        current = next_in_document_order(doc, id);
    }
    None
}

fn next_in_document_order(doc: &BaseDocument, id: NodeId) -> Option<NodeId> {
    let node = doc.get_node(id)?;
    if let Some(&first) = node.children.first() {
        return Some(first);
    }
    next_after_subtree(doc, id)
}

/// The node that follows `id` and its descendants in document order.
fn next_after_subtree(doc: &BaseDocument, id: NodeId) -> Option<NodeId> {
    let mut current = doc.get_node(id)?;
    loop {
        let parent = doc.get_node(current.parent?)?;
        let index = parent.children.iter().position(|&c| c == current.id)?;
        if let Some(&next) = parent.children.get(index + 1) {
            return Some(next);
        }
        current = parent;
    }
}

/// The first non-empty text node inside `node`, in document order.
fn first_text_in(doc: &BaseDocument, node: NodeId) -> Option<NodeId> {
    let n = doc.get_node(node)?;
    if n.text_data().is_some_and(|t| !t.content.is_empty()) {
        return Some(node);
    }
    n.children.iter().find_map(|&child| first_text_in(doc, child))
}

/// The inline formatting context containing `node`: found through the layout
/// tree, as inline content mixed with blocks lives in anonymous blocks that are
/// not DOM ancestors.
pub(crate) fn inline_root_of(doc: &BaseDocument, node: NodeId) -> Option<NodeId> {
    doc.get_node(node)?.inline_root_ancestor().map(|n| n.id)
}

fn owner(id: NodeId) -> usize {
    id.as_u64() as usize
}

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];
/// Elements drawn as one unbreakable box: replaced elements, and rules (a
/// scene break must show on one of the pages it falls between).
const WHOLE: &[&str] = &["img", "svg", "video", "canvas", "iframe", "object", "embed", "audio", "hr"];

pub(crate) fn local_name(node: &Node) -> Option<&str> {
    node.element_data().map(|e| &*e.name.local)
}

/// Collects line boxes and replaced elements of the layout tree under `id`.
fn collect_atoms(
    doc: &BaseDocument,
    id: NodeId,
    in_heading: bool,
    atoms: &mut Vec<Atom>,
    sources: &mut Vec<AtomSource>,
) {
    let Some(node) = doc.get_node(id) else { return };
    let name = local_name(node);
    let heading = in_heading || name.is_some_and(|n| HEADINGS.contains(&n));
    let layout = node.final_layout();

    if name.is_some_and(|n| WHOLE.contains(&n)) {
        if layout.size.height > 0.0 {
            let top = node.absolute_position(0.0, 0.0).y;
            atoms.push(Atom::new(top, top + layout.size.height, owner(id), heading));
            sources.push(AtomSource { node: id, line: None });
        }
        return;
    }
    let first = atoms.len();

    if node.flags.is_inline_root()
        && let Some(inline) = node.element_data().and_then(|e| e.inline_layout_data.as_ref())
    {
        let origin = inline_origin(node, inline);
        let scale = inline.layout.scale();
        let visible = |range: std::ops::Range<usize>| {
            inline.text.get(range).is_some_and(|t| t.chars().any(|c| !c.is_whitespace()))
        };
        for (index, line) in inline.layout.lines().enumerate() {
            let has_box = line.items().any(|item| matches!(item, PositionedLayoutItem::InlineBox(_)));
            let (min, max) = if has_box {
                // An inline-block (Project Gutenberg sets whole poems in one)
                // or an inline image makes the line as tall as itself. The
                // box's content has atoms of its own, collected below, so the
                // line only covers its own text, if any.
                let mut band: Option<(f32, f32)> = None;
                for item in line.items() {
                    if let PositionedLayoutItem::GlyphRun(run) = item
                        && visible(run.run().text_range())
                    {
                        let m = run.span_metrics();
                        let (top, bottom) = (run.baseline() - m.ascent, run.baseline() + m.descent);
                        band = Some(band.map_or((top, bottom), |(t, b)| (t.min(top), b.max(bottom))));
                    }
                }
                match band {
                    Some(band) => band,
                    None => continue,
                }
            } else if visible(line.text_range()) {
                let metrics = line.metrics();
                (metrics.block_min_coord, metrics.block_max_coord)
            } else {
                // Nothing visible: an empty `<p><span/></p>` (zero height for
                // CSS, but Parley still gives it a line, overlapping the next
                // block) or the line after a trailing `<br>`.
                continue;
            };
            atoms.push(Atom::new(origin + min / scale, origin + max / scale, owner(id), heading));
            sources.push(AtomSource { node: id, line: Some(index) });
        }
    }

    let children = node.layout_children.borrow();
    for &child in children.iter().flat_map(|c| c.iter()) {
        collect_atoms(doc, child, heading, atoms, sources);
    }
    drop(children);

    // The box's border and padding go with its first and last atoms, so a
    // page shows them (a page starting inside a margin skips the margin).
    let inside = first..atoms.len();
    if !inside.is_empty() && layout.size.height > 0.0 {
        let top = node.absolute_position(0.0, 0.0).y;
        let bottom = top + layout.size.height;
        let opening = inside.clone().min_by(|&a, &b| atoms[a].top.total_cmp(&atoms[b].top));
        let closing = inside.max_by(|&a, &b| atoms[a].bottom.total_cmp(&atoms[b].bottom));
        if let (Some(a), Some(z)) = (opening, closing) {
            atoms[a].lead = atoms[a].lead.min(top);
            atoms[z].trail = atoms[z].trail.max(bottom);
        }
    }
}

/// Document positions where the book's CSS forces a new page.
fn forced_break_positions(doc: &BaseDocument, book: &Book, doc_path: &str) -> Vec<f32> {
    let mut rules: Vec<breaks::BreakRule> = Vec::new();
    let mut inline = Vec::new();
    // Node slots are created in document order while parsing, so stylesheets
    // come out in cascade order.
    for (id, node) in doc.tree().iter() {
        let css = match local_name(node) {
            Some("link")
                if node.attr(blitz_dom::local_name!("rel")).is_some_and(|r| r.contains("stylesheet")) =>
            {
                node.attr(blitz_dom::local_name!("href"))
                    .and_then(|href| resolve_href(doc_path, href))
                    .and_then(|(path, _)| book.resource(&path).ok())
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            }
            Some("style") => Some(
                node.children
                    .iter()
                    .filter_map(|c| doc.get_node(*c).and_then(|c| c.text_data()))
                    .map(|t| t.content.as_str())
                    .collect(),
            ),
            _ => None,
        };
        if let Some(css) = css {
            let found = breaks::rules(&css, rules.len());
            rules.extend(found);
        }
        if let Some(style) = node.attr(blitz_dom::local_name!("style")) {
            for (side, forced, precedence) in breaks::inline_rules(style, rules.len() + inline.len()) {
                inline.push((id, side, forced, precedence));
            }
        }
    }

    // The winning declaration for each element and side.
    let mut winners: HashMap<(NodeId, BreakSide), (bool, breaks::Precedence)> = HashMap::new();
    let mut apply = |node: NodeId, side: BreakSide, forced: bool, precedence: breaks::Precedence| {
        let entry = winners.entry((node, side)).or_insert((forced, precedence));
        if precedence >= entry.1 {
            *entry = (forced, precedence);
        }
    };
    for rule in &rules {
        match doc.query_selector_all(&rule.selector) {
            Ok(nodes) => nodes.into_iter().for_each(|n| apply(n, rule.side, rule.forced, rule.precedence)),
            Err(_) => log::debug!("unsupported selector in a page-break rule: {}", rule.selector),
        }
    }
    for (node, side, forced, precedence) in inline {
        apply(node, side, forced, precedence);
    }

    winners
        .into_iter()
        .filter(|(_, (forced, _))| *forced)
        .filter_map(|((id, side), _)| {
            let node = doc.get_node(id)?;
            if inside_table(doc, node) {
                return None; // Browsers ignore forced breaks in table cells.
            }
            let size = node.final_layout().size;
            if size.width <= 0.0 && size.height <= 0.0 {
                return None; // Not displayed.
            }
            let top = node.absolute_position(0.0, 0.0).y;
            Some(match side {
                BreakSide::Before => top,
                BreakSide::After => top + size.height,
            })
        })
        .collect()
}

fn inside_table(doc: &BaseDocument, node: &Node) -> bool {
    let mut parent = node.parent.and_then(|p| doc.get_node(p));
    while let Some(p) = parent {
        if matches!(local_name(p), Some("td" | "th" | "table")) {
            return true;
        }
        parent = p.parent.and_then(|id| doc.get_node(id));
    }
    false
}

#[cfg(test)]
mod fixed_layout {
    use crate::selection::tests::book_with;
    use crate::{Chapter, Settings, Theme};

    const FIXED: &str = r#"<meta property="rendition:layout">pre-paginated</meta>"#;
    const VIEWPORT: &str = r#"<meta name="viewport" content="width=600, height=800"/>"#;

    fn chapter(settings: &Settings) -> Chapter {
        let body = r#"<p style="margin: 0; position: absolute; left: 100px; top: 200px; font-size: 40px">Hello fixed world</p>"#;
        let book = book_with(FIXED, VIEWPORT, body);
        Chapter::layout(&book, 0, settings, &crate::font_context()).expect("layout")
    }

    #[test]
    fn a_fixed_page_is_scaled_into_the_page() {
        let reader = Settings { theme: Theme::SEPIA, font_size: 30.0, ..Settings::default() };
        let mut chapter = chapter(&reader);
        assert!(chapter.is_fixed());
        assert_eq!(chapter.pages().len(), 1, "one page, whatever the reader's");
        let reader_page = Chapter::layout(
            &book_with("", "", "<p>Text</p>"),
            0,
            &Settings { hyphenate: false, ..reader.clone() },
            &crate::font_context(),
        )
        .expect("layout");
        assert_eq!(chapter.page_size_px(), reader_page.page_size_px(), "as large as the reader's pages");
        // 600×800 into 412×915: as wide as the page, centered top to bottom.
        let fit = 412.0 / 600.0;
        let s = &chapter.settings;
        assert_eq!((s.page_width, s.page_height), (600.0, 800.0));
        assert!((s.scale - Settings::default().scale * fit).abs() < 1e-4);
        assert!(s.margin_left.abs() < 0.01 && s.margin_right.abs() < 0.01);
        let free = 915.0 / fit - 800.0;
        assert!((s.margin_top - free / 2.0).abs() < 0.01 && (s.margin_bottom - free / 2.0).abs() < 0.01);
        let (width, height) = chapter.page_size_css();
        assert!((width - 600.0).abs() < 0.01 && (height - 915.0 / fit).abs() < 0.01);

        // The book's own size, not the reader's 30 px: a 40 px line, where
        // the book put it.
        let top = s.margin_top;
        let (start, end) = chapter.word_at(0, 110.0, top + 220.0).expect("a word");
        assert_eq!(chapter.range_text(start, end), "Hello");
        let rects = chapter.range_rects(0, start, end);
        assert_eq!(rects.len(), 1);
        let r = rects[0];
        assert!((r.x - 100.0).abs() < 2.0 && r.y > top + 195.0 && r.y < top + 215.0, "{r:?}");
        assert!(r.height > 38.0 && r.height < 60.0, "{r:?}");

        // A white sheet on the reader's paper.
        let (w, h) = chapter.page_size_px();
        let mut renderer =
            <anyrender_vello_cpu::VelloCpuImageRenderer as anyrender::ImageRenderer>::new(w, h);
        let mut rgba = Vec::new();
        chapter.render_page(0, &mut renderer, &mut rgba);
        let at = |x: u32, y: u32| rgba[((y * w + x) * 4) as usize..][..3].to_vec();
        assert_eq!(at(w / 2, 2), Theme::SEPIA.background, "above the sheet");
        assert_eq!(at(w / 2, h / 2 + 30), [255, 255, 255], "on the sheet");

        // In a spread, against the spine: the room on the other side.
        chapter.set_align(1.0);
        let s = &chapter.settings;
        assert!(s.margin_right.abs() < 0.01 && s.margin_left.abs() < 0.01, "as wide as the page");
    }

    #[test]
    fn a_page_without_a_size_takes_the_readers() {
        let book = book_with(FIXED, "", "<p>No viewport</p>");
        let reader = Settings::default();
        let chapter = Chapter::layout(&book, 0, &reader, &crate::font_context()).expect("layout");
        let s = &chapter.settings;
        assert_eq!((s.page_width, s.page_height), (412.0, 915.0));
        assert_eq!(s.scale, reader.scale);
    }
}

#[cfg(test)]
mod scrolling {
    use crate::selection::tests::book_with;
    use crate::{Chapter, Settings};

    #[test]
    fn a_scrolling_column_is_cut_in_bands_that_meet() {
        let body = "<p>A line of text, and another one after it, long enough to wrap twice.</p>".repeat(40);
        let reader = Settings { scroll: true, hyphenate: false, ..Settings::default() };
        let chapter =
            Chapter::layout(&book_with("", "", &body), 0, &reader, &crate::font_context()).expect("layout");
        // A band is the whole page, margins included, and none are left.
        let whole = reader.page_height + reader.margin_top + reader.margin_bottom;
        assert_eq!(chapter.page_size_css().1, whole);
        assert_eq!(
            chapter.page_size_px(),
            Chapter::layout(
                &book_with("", "", "<p>x</p>"),
                0,
                &Settings { scroll: false, ..reader.clone() },
                &crate::font_context(),
            )
            .expect("layout")
            .page_size_px()
        );
        let pages = chapter.pages();
        assert!(pages.len() > 2, "{} bands", pages.len());
        assert!(pages.iter().all(|b| b.bottom - b.top == whole));
        for pair in pages[..pages.len() - 1].windows(2) {
            assert_eq!(pair[0].bottom, pair[1].top, "bands meet");
        }
        let last = chapter.atoms().iter().map(|a| a.bottom).fold(0.0, f32::max);
        assert!(pages.last().unwrap().bottom > last, "the last band ends after the text");

        // The top of a view in the middle of a band is the first line at
        // least half below it.
        let y = pages[1].top + 100.0;
        let point = chapter.point_at(y).expect("a line");
        let (top, bottom) = chapter.extent_of(point).expect("its line");
        assert!((top + bottom) / 2.0 >= y && top < y + (bottom - top), "{top}..{bottom} for {y}");
        assert_eq!(chapter.page_of(point), Some(1));

        // The text of a view: the lines starting in it.
        assert_eq!(chapter.text_between(pages[0].top, pages[0].bottom), chapter.page_text(0));
        assert_eq!(chapter.text_between(0.0, f32::MAX).matches("A line of text").count(), 40);
        let lines = |top: f32, bottom: f32| chapter.text_between(top, bottom).lines().count();
        assert_eq!(lines(y, y + whole), lines(y, pages[1].bottom) + lines(pages[1].bottom, y + whole));
    }
}
