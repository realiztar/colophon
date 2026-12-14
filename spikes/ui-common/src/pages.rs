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
use colophon_layout::{Chapter, Error, Highlight, Settings, TextPos, Theme};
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
    /// The book's pages run right to left (`page-progression-direction`):
    /// in a spread, the first page is the right one.
    rtl: bool,
    renderer: SkiaImageRenderer,
    /// Time the last layout took.
    pub last_layout: Duration,
    /// Documents laid out before they are needed: those beside the one on
    /// screen, so that turning into them waits for nothing.
    prepared: Vec<(usize, Chapter)>,
    /// Pages painted before they are needed, and the one on screen: by
    /// (document, first page, spread), the most recent last.
    painted: Vec<((usize, usize, bool), PageImage)>,
    /// Bytes of each document of the reading order, for the progress.
    sizes: Vec<u64>,
    /// Characters of each document's text, measured while the reader reads,
    /// for the time left.
    chars: Vec<Option<usize>>,
    /// The reader's highlights in this book, painted on the pages.
    marks: Vec<Mark>,
}

/// A highlight of the reader's, as the pages paint it: from one place of a
/// document to another, each an EPUB CFI as [`Place`] has.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub id: u64,
    pub document: usize,
    pub start: String,
    pub end: String,
    pub color: [u8; 3],
    pub underline: bool,
}

/// A sentence of the pages on screen, to read aloud: its text, and where it
/// is as CFIs inside its document, to mark it while it is read.
#[derive(Debug, Clone, PartialEq)]
pub struct Spoken {
    pub text: String,
    pub document: usize,
    pub start: String,
    pub end: String,
}

/// Text selected on the pages on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Selected {
    pub document: usize,
    /// Where it starts and ends, as CFIs inside the document.
    pub start: String,
    pub end: String,
    pub text: String,
    /// Where it shows: x, y, width and height, fractions of the page image
    /// (both pages in a spread).
    pub rects: Vec<[f32; 4]>,
}

/// How a search matches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Capitals and accents must match too.
    pub exact: bool,
    /// Only whole words: "art" does not find "party".
    pub whole_word: bool,
}

/// What a tap on a page found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tapped {
    /// No link there: the tap turns the page or shows the bars.
    Nothing,
    /// A place of the book.
    Place { document: usize, fragment: Option<String> },
    /// A note: its text, shown over the page, and where it is.
    Note { text: String, document: usize, fragment: Option<String> },
    /// A page on the web.
    Web(String),
    /// A highlight of the reader's, by its id.
    Mark(u64),
    /// A picture of the book: its path in the book.
    Image(String),
}

/// How much text there is around the page on screen, in characters: to
/// tell the time left from the reader's own speed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Amounts {
    /// On screen.
    pub here: usize,
    /// After the page on screen, to the end of its document.
    pub chapter_left: usize,
    /// After the page on screen, to the end of the book.
    pub book_left: usize,
    /// Views (pages, or spreads) left in the document after this one.
    pub views_left: usize,
}

/// Pages kept painted: the one on screen and the ones on either side.
const PAINTED: usize = 3;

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

#[cfg(test)]
fn folded(text: &str) -> (Vec<char>, Vec<usize>) {
    folded_as(text, false)
}

/// Text folded for search (see [`fold`]), with the byte where each folded
/// char came from, and runs of white space made one. `exact` keeps
/// capitals and accents, and only makes white space one.
fn folded_as(text: &str, exact: bool) -> (Vec<char>, Vec<usize>) {
    let mut chars = Vec::with_capacity(text.len());
    let mut origin = Vec::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let c = if exact {
            match c {
                c if c.is_whitespace() => ' ',
                c => c,
            }
        } else {
            fold(c)
        };
        if c == ' ' && chars.last() == Some(&' ') {
            continue;
        }
        chars.push(c);
        origin.push(at);
    }
    (chars, origin)
}

/// Where `query` (folded) starts in `text` (folded), each time.
#[cfg(test)]
fn find_all(text: &[char], query: &[char]) -> Vec<usize> {
    find_matches(text, query, false)
}

/// Where `query` starts in `text`, each time; with `whole_word`, only where
/// no letter or digit touches it on either side.
fn find_matches(text: &[char], query: &[char], whole_word: bool) -> Vec<usize> {
    if query.is_empty() || query.len() > text.len() {
        return Vec::new();
    }
    let word = |i: usize| text.get(i).is_some_and(|c| c.is_alphanumeric());
    (0..=text.len() - query.len())
        .filter(|&i| text[i..i + query.len()] == *query)
        .filter(|&i| !whole_word || (!(i > 0 && word(i - 1)) && !word(i + query.len())))
        .collect()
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
        let rtl = book.metadata().rtl;
        let documents = book.spine().len();
        let sizes = (0..documents)
            .map(|d| book.document(d).map(|text| text.len() as u64).unwrap_or(0).max(1))
            .collect();
        Ok(Self {
            book,
            title,
            settings,
            document: 0,
            chapter,
            page: 0,
            spread: false,
            rtl,
            renderer: <SkiaImageRenderer as anyrender::ImageRenderer>::new(width, height),
            last_layout,
            prepared: Vec::new(),
            painted: Vec::new(),
            chars: vec![None; documents],
            sizes,
            marks: Vec::new(),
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

    /// Whether the book's pages run right to left: the next page is to the
    /// left, and a spread shows its first page on the right.
    pub fn rtl(&self) -> bool {
        self.rtl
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
        let total: u64 = self.sizes.iter().sum();
        let target = f64::from(progress.clamp(0.0, 1.0)) * total as f64;
        let (mut document, mut before) = (0, 0u64);
        while document + 1 < documents && (before + self.sizes[document]) as f64 <= target {
            before += self.sizes[document];
            document += 1;
        }
        let within = ((target - before as f64) / self.sizes[document].max(1) as f64).clamp(0.0, 1.0);
        if document != self.document {
            self.load(document, fonts)?;
        }
        let pages = self.chapter.pages().len();
        let page = (within * pages as f64).floor() as usize;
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
        self.search_with(query, limit, SearchOptions::default())
    }

    /// The matches of `query` as [`search`](Self::search) finds them, matched
    /// as `options` say.
    pub fn search_with(&self, query: &str, limit: usize, options: SearchOptions) -> Vec<Hit> {
        let (query, _) = folded_as(query.trim(), options.exact);
        let mut hits = Vec::new();
        if query.len() < 2 {
            return hits;
        }
        for document in 0..self.book.spine().len() {
            let Ok(text) = self.book.text(document) else { continue };
            let (chars, origin) = folded_as(&text, options.exact);
            for (occurrence, start) in
                find_matches(&chars, &query, options.whole_word).into_iter().enumerate()
            {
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
        self.go_to_hit_with(document, occurrence, query, SearchOptions::default(), fonts)
    }

    /// Opens the page with a match [`search_with`](Self::search_with) found.
    pub fn go_to_hit_with(
        &mut self,
        document: usize,
        occurrence: usize,
        query: &str,
        options: SearchOptions,
        fonts: &FontContext,
    ) -> Result<(), Error> {
        self.go_to(document, None, fonts)?;
        let (query, _) = folded_as(query.trim(), options.exact);
        let mut seen = 0;
        for page in 0..self.chapter.pages().len() {
            let (chars, _) = folded_as(&self.chapter.page_text(page), options.exact);
            seen += find_matches(&chars, &query, options.whole_word).len();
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
        // What was laid out and painted ahead has the old look.
        self.prepared.clear();
        self.painted.clear();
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
        let chapter = match self.prepared.iter().position(|(d, _)| *d == document) {
            Some(at) => self.prepared.swap_remove(at).1,
            None => Chapter::layout(&self.book, document, &self.settings, fonts)?,
        };
        let left = std::mem::replace(&mut self.chapter, chapter);
        // The document left stays ready while it is next door.
        if self.document.abs_diff(document) == 1 {
            self.prepared.push((self.document, left));
        }
        self.prepared.retain(|(d, _)| d.abs_diff(document) == 1);
        self.last_layout = start.elapsed();
        self.document = document;
        Ok(())
    }

    /// The chapter of `document` if it is laid out: on screen or prepared.
    fn chapter_of(&self, document: usize) -> Option<&Chapter> {
        if document == self.document {
            return Some(&self.chapter);
        }
        self.prepared.iter().find(|(d, _)| *d == document).map(|(_, c)| c)
    }

    /// The view a turn forward from (`document`, `page`) shows, if the
    /// document it is in is laid out; `Err` with the document to lay out
    /// if not; `Ok(None)` at the end of the book.
    fn view_after(&self, document: usize, page: usize) -> Result<Option<(usize, usize)>, usize> {
        let pages = self.chapter_of(document).map_or(0, |c| c.pages().len());
        if page + self.step() < pages {
            return Ok(Some((document, page + self.step())));
        }
        if document + 1 >= self.book.spine().len() {
            return Ok(None);
        }
        match self.chapter_of(document + 1) {
            Some(_) => Ok(Some((document + 1, 0))),
            None => Err(document + 1),
        }
    }

    /// The view a turn back from (`document`, `page`) shows, as
    /// [`view_after`](Self::view_after).
    fn view_before(&self, document: usize, page: usize) -> Result<Option<(usize, usize)>, usize> {
        if page > 0 {
            return Ok(Some((document, self.aligned(page.saturating_sub(self.step())))));
        }
        if document == 0 {
            return Ok(None);
        }
        match self.chapter_of(document - 1) {
            Some(c) => Ok(Some((document - 1, self.aligned(c.pages().len().saturating_sub(1))))),
            None => Err(document - 1),
        }
    }

    /// Does one piece of the work the next turns will need, while the
    /// reader reads: paints the page after the one on screen, lays out
    /// the next document when the end of this one is near, then the same
    /// backward. False when there is nothing left to do.
    pub fn prepare(&mut self, fonts: &FontContext) -> bool {
        let (document, page) = (self.document, self.page);
        let pages = self.chapter.pages().len();
        let near_end = page + 3 * self.step() >= pages;
        let near_start = page < 3 * self.step();
        for forward in [true, false] {
            let view =
                if forward { self.view_after(document, page) } else { self.view_before(document, page) };
            match view {
                Ok(Some(view)) => {
                    if !self.painted.iter().any(|(key, _)| *key == (view.0, view.1, self.spread)) {
                        let image = self.paint(view.0, view.1);
                        self.keep(view, image);
                        return true;
                    }
                }
                Ok(None) => {}
                Err(next) => {
                    if (forward && near_end) || (!forward && near_start) {
                        match Chapter::layout(&self.book, next, &self.settings, fonts) {
                            Ok(chapter) => self.prepared.push((next, chapter)),
                            Err(e) => {
                                log::warn!("laying out document {next} ahead: {e}");
                                return false;
                            }
                        }
                        return true;
                    }
                }
            }
        }
        // Then the text of the book, a document at a time, from here on.
        let count = self.chars.len();
        if let Some(document) = (0..count).map(|i| (document + i) % count).find(|&d| self.chars[d].is_none())
        {
            let chars = self.book.text(document).map(|t| t.chars().filter(|c| !c.is_whitespace()).count());
            self.chars[document] = Some(chars.unwrap_or(0));
            return true;
        }
        false
    }

    /// Characters of document `document`: measured, or guessed from its
    /// size as the measured ones go.
    fn chars_of(&self, document: usize) -> usize {
        if let Some(Some(chars)) = self.chars.get(document) {
            return *chars;
        }
        let (mut chars, mut bytes) = (0usize, 0u64);
        for (measured, size) in self.chars.iter().zip(&self.sizes) {
            if let Some(c) = measured {
                chars += c;
                bytes += size;
            }
        }
        let ratio = if bytes > 1000 { chars as f64 / bytes as f64 } else { 0.55 };
        (self.sizes.get(document).copied().unwrap_or(0) as f64 * ratio) as usize
    }

    /// The text around the page on screen, in characters.
    pub fn amounts(&self) -> Amounts {
        let pages = self.chapter.pages().len().max(1);
        let here_chars = self.chars_of(self.document);
        let per_page = here_chars as f64 / pages as f64;
        let after = pages.saturating_sub(self.page + self.shown());
        let chapter_left = (per_page * after as f64) as usize;
        let later: usize = (self.document + 1..self.sizes.len()).map(|d| self.chars_of(d)).sum();
        Amounts {
            here: (per_page * self.shown() as f64) as usize,
            chapter_left,
            book_left: chapter_left + later,
            views_left: after.div_ceil(self.step()),
        }
    }

    /// Where each part of the table of contents' top level starts, 0 to 1,
    /// and its name: marks along the progress bar.
    pub fn parts(&self) -> Vec<(f32, String)> {
        let total: u64 = self.sizes.iter().sum::<u64>().max(1);
        self.contents()
            .into_iter()
            .filter(|c| c.depth == 0)
            .map(|c| {
                let start = self.sizes[..c.document.min(self.sizes.len())].iter().sum::<u64>();
                (start as f32 / total as f32, c.label)
            })
            .collect()
    }

    /// Whether the page on screen may have links, so that a tap there asks
    /// [`tap`](Self::tap) before turning.
    pub fn has_links(&self) -> bool {
        let here = |page: usize| {
            self.chapter.has_links(page)
                || self.chapter.has_images(page)
                || !self.highlights(self.document, page).is_empty()
        };
        here(self.page) || (self.shown() > 1 && here(self.page + 1))
    }

    /// What is under a tap at (`x`, `y`), fractions of the page image (both
    /// pages in a spread).
    pub fn tap(&self, x: f32, y: f32) -> Tapped {
        let (page, x, y) = self.on_page(x, y);
        let Some(link) = self.chapter.link_at(page, x, y) else {
            if let Some(id) = self.mark_at(page, x, y) {
                return Tapped::Mark(id);
            }
            if let Some(src) = self.chapter.image_at(page, x, y) {
                let base = &self.book.spine()[self.document].path;
                if let Some((path, _)) = colophon_epub::book::resolve_href(base, &src) {
                    return Tapped::Image(path);
                }
            }
            return Tapped::Nothing;
        };
        let href = link.href.trim();
        if href.starts_with("https://") || href.starts_with("http://") {
            return Tapped::Web(href.to_string());
        }
        let base = &self.book.spine()[self.document].path;
        let Some((path, fragment)) = colophon_epub::book::resolve_href(base, href) else {
            return Tapped::Nothing;
        };
        let Some(document) = self.book.spine_index_of(&path) else { return Tapped::Nothing };
        // A note: marked as one, or a link like "12", "[3]" or "*".
        let looks_like_note = link.text.chars().count() <= 5
            && !link.text.is_empty()
            && link.text.chars().all(|c| !c.is_alphabetic() || (c.is_lowercase() && link.text.len() == 1));
        if (link.note || looks_like_note)
            && let Some(id) = &fragment
            && let Ok(Some(text)) = self.book.text_of_id(document, id)
            && text.len() < 4000
        {
            return Tapped::Note { text, document, fragment };
        }
        Tapped::Place { document, fragment }
    }

    /// A point given in fractions of the page image as the page it is on
    /// and CSS px on that page, margins included.
    fn on_page(&self, x: f32, y: f32) -> (usize, f32, f32) {
        let (mut page, mut x) = (self.page, x);
        if self.shown() > 1 || self.spread {
            let side = spread_side(x, self.rtl);
            page += side;
            x = (x - spread_offset(side, self.rtl)) * 2.0;
        }
        let (width, height) = self.page_css();
        (page, x.clamp(0.0, 1.0) * width, y.clamp(0.0, 1.0) * height)
    }

    /// A page's size in CSS px, margins included.
    fn page_css(&self) -> (f32, f32) {
        let s = &self.settings;
        (s.page_width + s.margin_left + s.margin_right, s.page_height + s.margin_top + s.margin_bottom)
    }

    /// The highlight under a point of `page` (CSS px), if any.
    fn mark_at(&self, page: usize, x: f32, y: f32) -> Option<u64> {
        let slop = 2.0;
        self.marks.iter().filter(|m| m.document == self.document).find_map(|mark| {
            let (start, end) = self.mark_range(&self.chapter, mark)?;
            self.chapter
                .range_rects(page, start, end)
                .iter()
                .any(|r| {
                    x >= r.x - slop
                        && x <= r.x + r.width + slop
                        && y >= r.y - slop
                        && y <= r.y + r.height + slop
                })
                .then_some(mark.id)
        })
    }

    /// Where a highlight is in a laid-out document.
    fn mark_range(&self, chapter: &Chapter, mark: &Mark) -> Option<(TextPos, TextPos)> {
        let point = |cfi: &str| {
            let cfi = cfi.parse::<Cfi>().ok()?;
            let steps = cfi.path.segments.first()?;
            let point = resolve(&chapter.cfi_dom(), steps, cfi.path.offset.as_ref()).ok()?;
            chapter.text_pos(point)
        };
        Some((point(&mark.start)?, point(&mark.end)?))
    }

    /// The highlights to paint on `page` of `document`, if it is laid out.
    fn highlights(&self, document: usize, page: usize) -> Vec<Highlight> {
        let Some(chapter) = self.chapter_of(document) else { return Vec::new() };
        self.marks
            .iter()
            .filter(|m| m.document == document)
            .filter_map(|mark| {
                let (start, end) = self.mark_range(chapter, mark)?;
                let rects = chapter.range_rects(page, start, end);
                (!rects.is_empty()).then_some(Highlight {
                    rects,
                    color: mark.color,
                    underline: mark.underline,
                })
            })
            .collect()
    }

    /// Replaces the highlights painted on the pages. The pages painted
    /// ahead are painted again.
    pub fn set_marks(&mut self, marks: Vec<Mark>) {
        if marks != self.marks {
            self.marks = marks;
            self.painted.clear();
        }
    }

    /// The text from one point of the pages on screen to another, both in
    /// fractions of the page image; with `words`, whole words.
    pub fn select(&self, from: (f32, f32), to: (f32, f32), words: bool) -> Option<Selected> {
        let a = self.on_page(from.0, from.1);
        let b = self.on_page(to.0, to.1);
        let chapter = &self.chapter;
        let (start, end) = if words {
            let a = chapter.word_at(a.0, a.1, a.2).or_else(|| {
                let p = chapter.text_at(a.0, a.1, a.2)?;
                Some((p, p))
            })?;
            let b = chapter.word_at(b.0, b.1, b.2).unwrap_or(a);
            let (start, _) = chapter.ordered(a.0, b.0);
            let (_, end) = chapter.ordered(a.1, b.1);
            (start, end)
        } else {
            chapter.ordered(chapter.text_at(a.0, a.1, a.2)?, chapter.text_at(b.0, b.1, b.2)?)
        };
        let text = chapter.range_text(start, end);
        if text.trim().is_empty() {
            return None;
        }
        let cfi = |pos: TextPos, end: bool| -> Option<String> {
            let (steps, offset) = generate(&chapter.cfi_dom(), chapter.dom_point(pos, end)?).ok()?;
            Some(Cfi::position(CfiPath::new(vec![steps], offset)).to_string())
        };
        let (width, height) = self.page_css();
        let pages = self.shown().max(if self.spread { 2 } else { 1 });
        let mut rects = Vec::new();
        for side in 0..self.shown() {
            for r in chapter.range_rects(self.page + side, start, end) {
                let (x, w) = (r.x / width, r.width / width);
                let (x, w) =
                    if pages > 1 { (x / 2.0 + spread_offset(side, self.rtl), w / 2.0) } else { (x, w) };
                rects.push([x, r.y / height, w, r.height / height]);
            }
        }
        Some(Selected {
            document: self.document,
            start: cfi(start, false)?,
            end: cfi(end, true)?,
            text,
            rects,
        })
    }

    /// The sentences that start on the pages on screen, in reading order,
    /// each whole: one that runs on onto the next page ends where it ends.
    pub fn sentences(&self) -> Vec<Spoken> {
        let chapter = &self.chapter;
        let cfi = |pos: TextPos, end: bool| -> Option<String> {
            let (steps, offset) = generate(&chapter.cfi_dom(), chapter.dom_point(pos, end)?).ok()?;
            Some(Cfi::position(CfiPath::new(vec![steps], offset)).to_string())
        };
        let mut seen = Vec::new();
        let mut spoken = Vec::new();
        for side in 0..self.shown() {
            for block in chapter.page_blocks(self.page + side) {
                for (range, text) in colophon_audio::speech::sentences(&block.text) {
                    if !block.on_page.contains(&range.start) || seen.contains(&(block.root, range.start)) {
                        continue;
                    }
                    seen.push((block.root, range.start));
                    let text: String = text.chars().filter(|&c| c != '\u{AD}' && c != '\u{FFFC}').collect();
                    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !text.chars().any(char::is_alphanumeric) {
                        continue;
                    }
                    let start = TextPos { root: block.root, offset: range.start };
                    let end = TextPos { root: block.root, offset: range.end };
                    if let (Some(start), Some(end)) = (cfi(start, false), cfi(end, true)) {
                        spoken.push(Spoken { text, document: self.document, start, end });
                    }
                }
            }
        }
        spoken
    }

    /// A resource of the book (a picture, say) by its path in the book.
    pub fn resource(&self, path: &str) -> Option<Vec<u8>> {
        self.book.resource(path).ok()
    }

    /// The view a turn would show, if it is painted already: forward, or
    /// back. The apps keep it, to show it the moment the reader turns.
    pub fn ahead(&self, forward: bool) -> Option<PageImage> {
        let view = if forward {
            self.view_after(self.document, self.page)
        } else {
            self.view_before(self.document, self.page)
        };
        let (document, page) = view.ok().flatten()?;
        self.painted
            .iter()
            .find(|(key, _)| *key == (document, page, self.spread))
            .map(|(_, image)| image.clone())
    }

    /// The view on screen, to tell whether a page sent ahead is still the
    /// one beside it.
    pub fn view(&self) -> (usize, usize, bool) {
        (self.document, self.page, self.spread)
    }

    /// Keeps a painted view, dropping one beyond [`PAINTED`]: the oldest
    /// that is neither on screen nor next to it. (Dropping a neighbour
    /// would only have it painted again, and again.)
    fn keep(&mut self, (document, page): (usize, usize), image: PageImage) {
        let key = (document, page, self.spread);
        self.painted.retain(|(k, _)| *k != key);
        self.painted.push((key, image));
        if self.painted.len() > PAINTED {
            let (here, spread) = ((self.document, self.page), self.spread);
            let wanted = [
                Some(here),
                self.view_after(here.0, here.1).ok().flatten(),
                self.view_before(here.0, here.1).ok().flatten(),
            ];
            let unwanted = self
                .painted
                .iter()
                .position(|((d, p, s), _)| *s != spread || !wanted.contains(&Some((*d, *p))));
            self.painted.remove(unwanted.unwrap_or(0));
        }
    }

    /// Paints the view starting at `page` of `document`, which must be laid
    /// out: in a spread, both pages side by side in one image, the second
    /// one blank when the document ends on the first (the second is the
    /// left one in a right-to-left book).
    fn paint(&mut self, document: usize, page: usize) -> PageImage {
        let start = Instant::now();
        let spread = self.spread;
        let background = self.settings.theme.background;
        let left_marks = self.highlights(document, page);
        let right_marks = if spread { self.highlights(document, page + 1) } else { Vec::new() };
        let chapter = if document == self.document {
            &mut self.chapter
        } else {
            match self.prepared.iter_mut().find(|(d, _)| *d == document) {
                Some((_, c)) => c,
                None => &mut self.chapter,
            }
        };
        let (width, height) = chapter.page_size_px();
        let mut rgba = Vec::new();
        chapter.render_page_marked(
            page.min(chapter.pages().len().saturating_sub(1)),
            &mut self.renderer,
            &mut rgba,
            &left_marks,
        );
        if !spread {
            return PageImage { width, height, rgba, paint: start.elapsed() };
        }
        let mut right = Vec::new();
        if page + 1 < chapter.pages().len() {
            chapter.render_page_marked(page + 1, &mut self.renderer, &mut right, &right_marks);
        } else {
            let [r, g, b] = background;
            right = [r, g, b, 255].repeat(width as usize * height as usize);
        }
        // Right to left, the first page of the spread is the right one.
        let (rgba, right) = if self.rtl { (right, rgba) } else { (rgba, right) };
        let row = width as usize * 4;
        let mut both = Vec::with_capacity(rgba.len() * 2);
        for (left, right) in rgba.chunks_exact(row).zip(right.chunks_exact(row)) {
            both.extend_from_slice(left);
            both.extend_from_slice(right);
        }
        PageImage { width: width * 2, height, rgba: both, paint: start.elapsed() }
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
        let pages = self.chapter.pages().len().max(1) as f64;
        let total: u64 = self.sizes.iter().sum();
        let before: u64 = self.sizes[..self.document.min(self.sizes.len())].iter().sum();
        let here = self.sizes.get(self.document).copied().unwrap_or(0) as f64 * self.page as f64 / pages;
        ((before as f64 + here) / total.max(1) as f64) as f32
    }

    /// The page on screen, painted: at once when [`prepare`](Self::prepare)
    /// painted it ahead. In a spread, both pages side by side in one image.
    pub fn render(&mut self) -> PageImage {
        let key = (self.document, self.page, self.spread);
        if let Some(at) = self.painted.iter().position(|(k, _)| *k == key) {
            let (key, image) = self.painted.remove(at);
            self.painted.push((key, image.clone()));
            return PageImage { paint: Duration::ZERO, ..image };
        }
        let image = self.paint(self.document, self.page);
        self.keep((self.document, self.page), image.clone());
        image
    }
}

/// Which page of a spread a point at `x` (a fraction of the spread's width)
/// is on: 0 for the first page in reading order, 1 for the second. Right
/// to left, the first page is the right one.
fn spread_side(x: f32, rtl: bool) -> usize {
    usize::from((x >= 0.5) != rtl)
}

/// Where page `side` (0 the first in reading order) of a spread starts,
/// as a fraction of the spread's width.
fn spread_offset(side: usize, rtl: bool) -> f32 {
    if (side == 1) != rtl { 0.5 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreads_put_the_first_page_where_the_book_reads_from() {
        // Left to right: the first page on the left.
        assert_eq!(spread_side(0.2, false), 0);
        assert_eq!(spread_side(0.7, false), 1);
        assert_eq!(spread_offset(0, false), 0.0);
        assert_eq!(spread_offset(1, false), 0.5);
        // Right to left: the first page on the right.
        assert_eq!(spread_side(0.7, true), 0);
        assert_eq!(spread_side(0.2, true), 1);
        assert_eq!(spread_offset(0, true), 0.5);
        assert_eq!(spread_offset(1, true), 0.0);
        // A point maps back into its page.
        for rtl in [false, true] {
            for x in [0.1f32, 0.4, 0.6, 0.9] {
                let side = spread_side(x, rtl);
                let within = (x - spread_offset(side, rtl)) * 2.0;
                assert!((0.0..=1.0).contains(&within), "{x} {rtl} {within}");
            }
        }
    }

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
    fn prepared_turns_wait_for_nothing() {
        let Some(path) = corpus_book() else { return };
        let fonts = crate::font_context();
        let settings = settings_for(500.0, 760.0, 1.0, 18.0, ReadingTheme::Sepia);
        let mut pages = BookPages::open(&path, settings, &fonts).unwrap();
        pages.go_to(4, None, &fonts).unwrap();
        pages.render();
        // To the last page of the document, preparing as a reader would.
        let last = pages.chapter.pages().len() - 1;
        while pages.page < last {
            while pages.prepare(&fonts) {}
            assert!(pages.next(&fonts).unwrap());
            assert_eq!(pages.render().paint, Duration::ZERO, "page {} was painted ahead", pages.page);
        }
        while pages.prepare(&fonts) {}
        assert!(pages.prepared.iter().any(|(d, _)| *d == 5), "the next document is laid out");
        assert!(pages.next(&fonts).unwrap());
        assert_eq!(pages.location().0, 6);
        assert_eq!(pages.render().paint, Duration::ZERO, "its first page too");
        // Back again: the document left stays ready.
        assert!(pages.previous(&fonts).unwrap());
        assert_eq!(pages.location().0, 5);
        assert!(pages.painted.len() <= PAINTED);
    }

    #[test]
    fn progress_follows_the_text_and_leads_back() {
        let Some(path) = corpus_book() else { return };
        let fonts = crate::font_context();
        let settings = settings_for(500.0, 760.0, 1.0, 18.0, ReadingTheme::Sepia);
        let mut pages = BookPages::open(&path, settings, &fonts).unwrap();
        let mut last = -1.0;
        for document in 0..pages.book.spine().len() {
            pages.go_to(document, None, &fonts).unwrap();
            let progress = pages.progress();
            assert!(progress > last, "progress grows through the book");
            last = progress;
        }
        assert!(last < 1.0);
        for target in [0.1f32, 0.37, 0.5, 0.82] {
            pages.go_to_progress(target, &fonts).unwrap();
            assert!((pages.progress() - target).abs() < 0.02, "{target} led to {}", pages.progress());
        }
    }

    #[test]
    fn a_tap_on_a_note_reference_finds_the_note() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/standardebooks/herman-melville_moby-dick.epub");
        if !path.exists() {
            return;
        }
        let fonts = crate::font_context();
        let settings = settings_for(500.0, 760.0, 1.0, 18.0, ReadingTheme::Sepia);
        let mut pages = BookPages::open(&path, settings, &fonts).unwrap();
        // Chapter 24 has the book's first note reference: a tap on it.
        let document =
            pages.book.spine().iter().position(|item| item.path.ends_with("chapter-24.xhtml")).unwrap();
        {
            pages.go_to(document, None, &fonts).unwrap();
            for page in 0..pages.chapter.pages().len() {
                pages.page = page;
                if !pages.has_links() {
                    continue;
                }
                for row in 0..190 {
                    for column in 0..125 {
                        let (x, y) = (column as f32 / 125.0, row as f32 / 190.0);
                        if let Tapped::Note { text, document: at, .. } = pages.tap(x, y) {
                            assert!(text.len() > 5, "the note's text: {text}");
                            assert_ne!(at, document, "the notes are at the end of the book");
                            return;
                        }
                    }
                }
            }
        }
        panic!("no note reference found in Moby Dick");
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

#[cfg(test)]
mod timing {
    use super::*;

    /// Times layout and painting over the corpus: `cargo test --release -p
    /// colophon-spike-ui timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn time_layout_and_paint() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
        let fonts = crate::font_context();
        for sub in ["standardebooks", "gutenberg"] {
            let Ok(entries) = std::fs::read_dir(dir.join(sub)) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                let settings = settings_for(720.0, 980.0, 1.5, 18.0, ReadingTheme::Sepia);
                let start = Instant::now();
                let Ok(mut pages) = BookPages::open(&path, settings, &fonts) else { continue };
                let open = start.elapsed();
                let docs = pages.book.spine().len();
                let (mut worst_layout, mut total_layout, mut paints, mut worst_paint, mut total_paint, mut n) =
                    (Duration::ZERO, Duration::ZERO, 0usize, Duration::ZERO, Duration::ZERO, 0usize);
                for d in 0..docs {
                    if pages.go_to(d, None, &fonts).is_err() {
                        continue;
                    }
                    worst_layout = worst_layout.max(pages.last_layout);
                    total_layout += pages.last_layout;
                    n += pages.chapter.pages().len();
                    for p in (0..pages.chapter.pages().len()).step_by(7).take(4) {
                        pages.page = p;
                        let image = pages.render();
                        paints += 1;
                        worst_paint = worst_paint.max(image.paint);
                        total_paint += image.paint;
                    }
                }
                println!(
                    "{:60} open {:>5.0?} docs {docs:>3} pages {n:>5} layout total {:>6.0?} worst {:>5.0?} paint avg {:>5.1?} worst {:>5.0?}",
                    path.file_name().unwrap().to_string_lossy(),
                    open,
                    total_layout,
                    worst_layout,
                    total_paint / paints.max(1) as u32,
                    worst_paint
                );
            }
        }
    }
}
