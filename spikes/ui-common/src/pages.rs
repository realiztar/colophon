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
    page: usize,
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
        if self.page + 1 < self.chapter.pages().len() {
            self.page += 1;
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
            self.page -= 1;
        } else if self.document > 0 {
            self.load(self.document - 1, fonts)?;
            self.page = self.chapter.pages().len().saturating_sub(1);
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
        self.page = position.and_then(|(steps, offset)| self.page_of(&steps, offset.as_ref())).unwrap_or(0);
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

    /// How far into the book the page is, from 0 to 1, counting documents
    /// as equal parts.
    pub fn progress(&self) -> f32 {
        let documents = self.book.spine().len().max(1) as f32;
        let pages = self.chapter.pages().len().max(1) as f32;
        (self.document as f32 + self.page as f32 / pages) / documents
    }

    /// Paints the page on screen.
    pub fn render(&mut self) -> PageImage {
        let start = Instant::now();
        let (width, height) = self.chapter.page_size_px();
        let mut rgba = Vec::new();
        self.chapter.render_page(self.page, &mut self.renderer, &mut rgba);
        PageImage { width, height, rgba, paint: start.elapsed() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_fit_the_area() {
        let s = settings_for(412.0, 860.0, 2.625, 18.0, ReadingTheme::Sepia);
        assert!(s.page_width + s.margin_left + s.margin_right <= 412.0 + 0.01);
        assert!(s.page_height + s.margin_top + s.margin_bottom <= 860.0 + 0.01);
        assert_eq!(s.theme.background, [0xF4, 0xEC, 0xD8]);
        assert!(s.theme.override_colors);
    }
}
