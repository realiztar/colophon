//! A book open at a page, painted by the engine of experiment A (Blitz) with
//! Skia on the CPU. The apps show the page images and animate between them;
//! the position survives changes of typography or screen size as an EPUB
//! CFI, as in the reader of experiment A.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyrender_skia::SkiaImageRenderer;
use blitz_dom::FontContext;
use colophon_epub::cfi::dom::{generate, resolve};
use colophon_epub::cfi::{Cfi, CfiPath, Offset, Step};
use colophon_layout::{Chapter, Error, Settings, Theme};
use colophon_theme::ReadingTheme;

/// A painted page: RGBA, premultiplied (the page is opaque, so it is the
/// same as straight alpha).
#[derive(Debug, Clone)]
pub struct PageImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Time to paint it.
    pub paint: Duration,
}

pub struct BookPages {
    book: Arc<colophon_epub::Book>,
    pub title: String,
    settings: Settings,
    /// Spine item on screen, and its layout.
    document: usize,
    chapter: Chapter,
    /// The first page on screen: in a spread, the left one, always even
    /// so that a document starts on the left.
    page: usize,
    /// Two pages side by side, as an open book.
    spread: bool,
    renderer: SkiaImageRenderer,
    /// Time the last layout took.
    pub last_layout: Duration,
}

impl std::fmt::Debug for BookPages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BookPages")
            .field("title", &self.title)
            .field("document", &self.document)
            .field("page", &self.page)
            .finish_non_exhaustive()
    }
}

/// Reading settings for a page area of `width` × `height` CSS px (dp) at
/// `scale` device pixels per px.
pub fn settings_for(width: f32, height: f32, scale: f32, font_size: f32, theme: ReadingTheme) -> Settings {
    // Margins as a share of the page, within phone-like bounds.
    let side = (width * 0.06).clamp(16.0, 64.0);
    let top = (height * 0.05).clamp(24.0, 56.0);
    let bottom = (height * 0.05).clamp(28.0, 56.0);
    let colors = theme.colors();
    let rgb = |c: colophon_theme::Color| [c.r, c.g, c.b];
    Settings {
        page_width: (width - 2.0 * side).max(120.0),
        page_height: (height - top - bottom).max(160.0),
        margin_top: top,
        margin_right: side,
        margin_bottom: bottom,
        margin_left: side,
        scale,
        font_size,
        theme: Theme {
            background: rgb(colors.background),
            text: rgb(colors.text),
            override_colors: colors.override_book_colors,
        },
        ..Settings::default()
    }
}

/// An entry of the table of contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contents {
    pub label: String,
    /// 0 for the top level.
    pub depth: usize,
    /// Where it leads: a document of the reading order, and an element in
    /// it.
    pub document: usize,
    pub fragment: Option<String>,
}

/// A match of a search in the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub document: usize,
    /// Which match of the query in its document, from 0.
    pub occurrence: usize,
    /// Text around the match, and the match as the book writes it.
    pub before: String,
    pub matched: String,
    pub after: String,
}

/// Lower case without accents, a char for a char: "Corazón" finds
/// "corazon" and the other way round.
pub fn fold(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        '\u{2019}' | '\u{2018}' => '\'',
        c if c.is_whitespace() => ' ',
        c => c,
    }
}

/// Text folded for search, with the byte where each folded char came
/// from, and runs of white space made one.
fn folded(text: &str) -> (Vec<char>, Vec<usize>) {
    let mut chars = Vec::with_capacity(text.len());
    let mut origin = Vec::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let c = fold(c);
        if c == ' ' && chars.last() == Some(&' ') {
            continue;
        }
        chars.push(c);
        origin.push(at);
    }
    (chars, origin)
}

/// Where `query` (folded) starts in `text` (folded), each time.
fn find_all(text: &[char], query: &[char]) -> Vec<usize> {
    if query.is_empty() || query.len() > text.len() {
        return Vec::new();
    }
    (0..=text.len() - query.len()).filter(|&i| text[i..i + query.len()] == *query).collect()
}

/// A place in a book that survives new typography: the spine item, and a
/// CFI inside its document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub document: usize,
    pub cfi: String,
}

impl BookPages {
    /// Opens the EPUB at `path` at its first page.
    pub fn open(path: &Path, settings: Settings, fonts: &FontContext) -> Result<Self, Error> {
        let book = Arc::new(colophon_epub::Book::open(path)?);
        let start = Instant::now();
        let chapter = Chapter::layout(&book, 0, &settings, fonts)?;
        let last_layout = start.elapsed();
        let (width, height) = chapter.page_size_px();
        let title = book.metadata().title.clone().unwrap_or_default();
        Ok(Self {
            book,
            title,
            settings,
            document: 0,
            chapter,
            page: 0,
            spread: false,
            renderer: <SkiaImageRenderer as anyrender::ImageRenderer>::new(width, height),
            last_layout,
        })
    }

    /// Opens the EPUB at `path` where `place` says: a document of the
    /// spine and a CFI inside it, as `place()` gives them. The first page
    /// if the place is gone (another edition of the file, say).
    pub fn open_at(
        path: &Path,
        settings: Settings,
        fonts: &FontContext,
        place: &Place,
    ) -> Result<Self, Error> {
        let mut pages = Self::open(path, settings, fonts)?;
        if place.document > 0 && place.document < pages.book.spine().len() {
            pages.load(place.document, fonts)?;
        }
        if let Ok(cfi) = place.cfi.parse::<Cfi>()
            && let Some(steps) = cfi.path.segments.first()
        {
            pages.page = pages.page_of(steps, cfi.path.offset.as_ref()).unwrap_or(0);
        }
        Ok(pages)
    }

    /// Shows two pages side by side, or one, keeping the position.
    pub fn set_spread(&mut self, spread: bool) {
        self.spread = spread;
        self.page = self.aligned(self.page);
    }

    pub fn spread(&self) -> bool {
        self.spread
    }

    /// Pages a turn moves.
    fn step(&self) -> usize {
        if self.spread { 2 } else { 1 }
    }

    /// The first page of the spread showing `page`.
    fn aligned(&self, page: usize) -> usize {
        if self.spread { page & !1 } else { page }
    }

    /// Opens document `document` of the reading order, at the element with
    /// the id `fragment` if there is one, else at its first page.
    pub fn go_to(
        &mut self,
        document: usize,
        fragment: Option<&str>,
        fonts: &FontContext,
    ) -> Result<(), Error> {
        if document >= self.book.spine().len() {
            return Ok(());
        }
        if document != self.document {
            self.load(document, fonts)?;
        }
        let page = fragment.and_then(|id| self.chapter.page_of_id(id)).unwrap_or(0);
        self.page = self.aligned(page);
        Ok(())
    }

    /// Opens the book `progress` (0 to 1) of the way through, counting
    /// documents as equal parts, as `progress()` does.
    pub fn go_to_progress(&mut self, progress: f32, fonts: &FontContext) -> Result<(), Error> {
        let documents = self.book.spine().len();
        if documents == 0 {
            return Ok(());
        }
        let at = progress.clamp(0.0, 1.0) * documents as f32;
        let document = (at.floor() as usize).min(documents - 1);
        if document != self.document {
            self.load(document, fonts)?;
        }
        let pages = self.chapter.pages().len();
        let page = ((at - document as f32) * pages as f32).floor() as usize;
        self.page = self.aligned(page.min(pages.saturating_sub(1)));
        Ok(())
    }

    /// Goes to a place `place()` gave.
    pub fn go_to_place(&mut self, place: &Place, fonts: &FontContext) -> Result<(), Error> {
        self.go_to(place.document, None, fonts)?;
        if let Ok(cfi) = place.cfi.parse::<Cfi>()
            && let Some(steps) = cfi.path.segments.first()
        {
            self.page = self.aligned(self.page_of(steps, cfi.path.offset.as_ref()).unwrap_or(0));
        }
        Ok(())
    }

    /// The table of contents, flattened: each entry with its depth (0 for
    /// the top level) and where it leads. Entries outside the reading
    /// order are left out.
    pub fn contents(&self) -> Vec<Contents> {
        fn walk(entries: &[colophon_epub::TocEntry], depth: usize, out: &mut Vec<Contents>) {
            for entry in entries {
                if let Some(document) = entry.spine_index {
                    out.push(Contents {
                        label: entry.label.trim().to_string(),
                        depth,
                        document,
                        fragment: entry.fragment.clone(),
                    });
                }
                walk(&entry.children, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        walk(self.book.toc(), 0, &mut out);
        out
    }

    /// The name of the part being read: the last table of contents entry
    /// at or before the document on screen.
    pub fn chapter_title(&self) -> String {
        self.contents()
            .into_iter()
            .filter(|c| c.document <= self.document)
            .max_by_key(|c| c.document)
            .map(|c| c.label)
            .unwrap_or_default()
    }

    /// The matches of `query` in the whole book, at most `limit`, with
    /// some text around each.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let (query, _) = folded(query.trim());
        let mut hits = Vec::new();
        if query.len() < 2 {
            return hits;
        }
        for document in 0..self.book.spine().len() {
            let Ok(text) = self.book.text(document) else { continue };
            let (chars, origin) = folded(&text);
            for (occurrence, start) in find_all(&chars, &query).into_iter().enumerate() {
                let end = start + query.len();
                let from = origin[start];
                let to = origin.get(end).copied().unwrap_or(text.len());
                let before = &text[..from];
                let before: String =
                    before.chars().rev().take(48).collect::<Vec<_>>().into_iter().rev().collect();
                let after: String = text[to..].chars().take(72).collect();
                hits.push(Hit {
                    document,
                    occurrence,
                    before: before.trim_start().replace(char::is_whitespace, " "),
                    matched: text[from..to].to_string(),
                    after: after.trim_end().replace(char::is_whitespace, " "),
                });
                if hits.len() >= limit {
                    return hits;
                }
            }
        }
        hits
    }

    /// Opens the page with match `occurrence` of `query` in `document`.
    pub fn go_to_hit(
        &mut self,
        document: usize,
        occurrence: usize,
        query: &str,
        fonts: &FontContext,
    ) -> Result<(), Error> {
        self.go_to(document, None, fonts)?;
        let (query, _) = folded(query.trim());
        let mut seen = 0;
        for page in 0..self.chapter.pages().len() {
            let (chars, _) = folded(&self.chapter.page_text(page));
            seen += find_all(&chars, &query).len();
            if seen > occurrence {
                self.page = self.aligned(page);
                return Ok(());
            }
        }
        Ok(())
    }

    /// Which of `places` show on screen now: a bookmark of these pages.
    pub fn showing(&self, places: &[Place]) -> Option<usize> {
        let shown = self.page..self.page + self.shown();
        places.iter().position(|place| {
            place.document == self.document
                && place
                    .cfi
                    .parse::<Cfi>()
                    .ok()
                    .and_then(|cfi| {
                        let steps = cfi.path.segments.first()?;
                        self.page_of(steps, cfi.path.offset.as_ref())
                    })
                    .is_some_and(|page| shown.contains(&page))
        })
    }

    /// The text of the pages on screen.
    pub fn text(&self) -> String {
        let mut text = self.chapter.page_text(self.page);
        if self.spread && self.page + 1 < self.chapter.pages().len() {
            let right = self.chapter.page_text(self.page + 1);
            if !right.is_empty() {
                text.push('\n');
                text.push_str(&right);
            }
        }
        text
    }

    /// The text of the book up to the pages on screen, at most `limit`
    /// bytes of it, the latest: what the reader has read, and no more.
    pub fn text_so_far(&self, limit: usize) -> String {
        let mut parts = vec![self.text()];
        let mut size = parts[0].len();
        // The pages before, in this document.
        for page in (0..self.page).rev() {
            if size >= limit {
                break;
            }
            let text = self.chapter.page_text(page);
            size += text.len() + 1;
            parts.push(text);
        }
        // Earlier documents, as plain text.
        for document in (0..self.document).rev() {
            if size >= limit {
                break;
            }
            let Ok(text) = self.book.text(document) else { continue };
            size += text.len() + 1;
            parts.push(text);
        }
        parts.reverse();
        let all = parts.join("\n");
        let mut start = all.len().saturating_sub(limit);
        while !all.is_char_boundary(start) {
            start += 1;
        }
        all[start..].to_string()
    }

    /// Where the page on screen starts, to open the book there again.
    pub fn place(&self) -> Option<Place> {
        let (steps, offset) = self.position()?;
        let cfi = Cfi::position(CfiPath::new(vec![steps], offset)).to_string();
        Some(Place { document: self.document, cfi })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Next page, crossing into the next document. False at the end.
    pub fn next(&mut self, fonts: &FontContext) -> Result<bool, Error> {
        if self.page + self.step() < self.chapter.pages().len() {
            self.page += self.step();
        } else if self.document + 1 < self.book.spine().len() {
            self.load(self.document + 1, fonts)?;
            self.page = 0;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// Previous page, crossing into the end of the previous document.
    pub fn previous(&mut self, fonts: &FontContext) -> Result<bool, Error> {
        if self.page > 0 {
            self.page = self.aligned(self.page.saturating_sub(self.step()));
        } else if self.document > 0 {
            self.load(self.document - 1, fonts)?;
            self.page = self.aligned(self.chapter.pages().len().saturating_sub(1));
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// Lays the book out again with new settings, at the same position.
    pub fn set_settings(&mut self, settings: Settings, fonts: &FontContext) -> Result<(), Error> {
        if settings == self.settings {
            return Ok(());
        }
        let position = self.position();
        self.settings = settings;
        self.load(self.document, fonts)?;
        self.page = self
            .aligned(position.and_then(|(steps, offset)| self.page_of(&steps, offset.as_ref())).unwrap_or(0));
        let (width, height) = self.chapter.page_size_px();
        self.renderer = <SkiaImageRenderer as anyrender::ImageRenderer>::new(width, height);
        Ok(())
    }

    fn position(&self) -> Option<(Vec<Step>, Option<Offset>)> {
        let point = self.chapter.page_start(self.page)?;
        generate(&self.chapter.cfi_dom(), point).ok()
    }

    fn page_of(&self, steps: &[Step], offset: Option<&Offset>) -> Option<usize> {
        let point = resolve(&self.chapter.cfi_dom(), steps, offset).ok()?;
        self.chapter.page_of(point)
    }

    fn load(&mut self, document: usize, fonts: &FontContext) -> Result<(), Error> {
        let start = Instant::now();
        self.chapter = Chapter::layout(&self.book, document, &self.settings, fonts)?;
        self.last_layout = start.elapsed();
        self.document = document;
        Ok(())
    }

    /// (document, documents, page, pages), all counted from 1.
    pub fn location(&self) -> (usize, usize, usize, usize) {
        (self.document + 1, self.book.spine().len(), self.page + 1, self.chapter.pages().len())
    }

    /// How many pages are on screen: two in a spread, unless the document
    /// ends on the left page.
    pub fn shown(&self) -> usize {
        if self.spread && self.page + 1 < self.chapter.pages().len() { 2 } else { 1 }
    }

    /// The document on screen, counted from 0.
    pub fn document(&self) -> usize {
        self.document
    }

    /// How far into the book the page is, from 0 to 1, counting documents
    /// as equal parts.
    pub fn progress(&self) -> f32 {
        let documents = self.book.spine().len().max(1) as f32;
        let pages = self.chapter.pages().len().max(1) as f32;
        (self.document as f32 + self.page as f32 / pages) / documents
    }

    /// Paints the page on screen; in a spread, both pages side by side in
    /// one image, the right one blank when the document ends on the left.
    pub fn render(&mut self) -> PageImage {
        let start = Instant::now();
        let (width, height) = self.chapter.page_size_px();
        let mut rgba = Vec::new();
        self.chapter.render_page(self.page, &mut self.renderer, &mut rgba);
        if !self.spread {
            return PageImage { width, height, rgba, paint: start.elapsed() };
        }
        let mut right = Vec::new();
        if self.page + 1 < self.chapter.pages().len() {
            self.chapter.render_page(self.page + 1, &mut self.renderer, &mut right);
        } else {
            let [r, g, b] = self.settings.theme.background;
            right = [r, g, b, 255].repeat(width as usize * height as usize);
        }
        let row = width as usize * 4;
        let mut both = Vec::with_capacity(rgba.len() * 2);
        for (left, right) in rgba.chunks_exact(row).zip(right.chunks_exact(row)) {
            both.extend_from_slice(left);
            both.extend_from_slice(right);
        }
        PageImage { width: width * 2, height, rgba: both, paint: start.elapsed() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A book of the corpus, when it was fetched (`tools/corpus`).
    fn corpus_book() -> Option<std::path::PathBuf> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/standardebooks/jane-austen_pride-and-prejudice.epub");
        path.exists().then_some(path)
    }

    #[test]
    fn folding_ignores_case_and_accents() {
        let (text, _) = folded("Corazón  ÑANDÚ");
        assert_eq!(text.into_iter().collect::<String>(), "corazon nandu");
        assert_eq!(find_all(&folded("a b a b").0, &folded("A B").0), vec![0, 4]);
    }

    #[test]
    fn spreads_turn_two_pages_and_search_finds_its_page() {
        let Some(path) = corpus_book() else { return };
        let fonts = crate::font_context();
        let settings = settings_for(500.0, 760.0, 1.0, 18.0, ReadingTheme::Sepia);
        let mut pages = BookPages::open(&path, settings, &fonts).unwrap();
        pages.go_to(4, None, &fonts).unwrap();
        pages.set_spread(true);
        let first = pages.location();
        assert!(pages.next(&fonts).unwrap());
        let second = pages.location();
        assert_eq!(second.0, first.0, "still in the same document");
        assert_eq!(second.2, first.2 + 2, "a spread turns two pages");
        let image = pages.render();
        assert_eq!(image.width, 1000, "both pages side by side");

        let hits = pages.search("darcy", 50);
        assert_eq!(hits.len(), 50);
        let hit = &hits[10];
        pages.go_to_hit(hit.document, hit.occurrence, "darcy", &fonts).unwrap();
        assert_eq!(pages.document(), hit.document);
        assert!(pages.text().to_lowercase().contains("darcy"), "the page shows the match");
        assert_eq!(pages.location().2 % 2, 1, "a spread starts on a left page");

        let place = pages.place().unwrap();
        assert_eq!(pages.showing(std::slice::from_ref(&place)), Some(0));
        assert!(!pages.contents().is_empty());
        assert!(pages.text_so_far(2000).len() <= 2000);
    }

    #[test]
    fn settings_fit_the_area() {
        let s = settings_for(412.0, 860.0, 2.625, 18.0, ReadingTheme::Sepia);
        assert!(s.page_width + s.margin_left + s.margin_right <= 412.0 + 0.01);
        assert!(s.page_height + s.margin_top + s.margin_bottom <= 860.0 + 0.01);
        assert_eq!(s.theme.background, [0xF4, 0xEC, 0xD8]);
        assert!(s.theme.override_colors);
    }
}
