//! A book open at a page: turns pages across documents, and keeps the
//! reading position (as an EPUB CFI) when the typography or the screen
//! changes.

use std::sync::Arc;

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::FontContext;
use colophon_epub::Book;
use colophon_epub::cfi::dom::{generate, resolve};
use colophon_epub::cfi::{Cfi, CfiPath, Offset, Step};
use colophon_layout::{Chapter, Error, Settings};

pub struct Reader {
    book: Arc<Book>,
    pub title: String,
    settings: Settings,
    /// Document of the spine on screen, and its layout.
    document: usize,
    chapter: Chapter,
    page: usize,
    renderer: VelloCpuImageRenderer,
    /// The page painted in `pixels`, if still current.
    painted: Option<usize>,
    pixels: Vec<u8>,
}

impl Reader {
    pub fn open(book: Arc<Book>, settings: Settings, fonts: &FontContext) -> Result<Self, Error> {
        let chapter = Chapter::layout(&book, 0, &settings, fonts)?;
        let (width, height) = chapter.page_size_px();
        let title = book.metadata().title.clone().unwrap_or_default();
        Ok(Self {
            book,
            title,
            settings,
            document: 0,
            chapter,
            page: 0,
            renderer: VelloCpuImageRenderer::new(width, height),
            painted: None,
            pixels: Vec::new(),
        })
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
        self.painted = None;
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
        self.painted = None;
        Ok(true)
    }

    /// Lays the book out again with new settings, at the same position.
    pub fn set_settings(&mut self, settings: Settings, fonts: &FontContext) -> Result<(), Error> {
        let position = self.position();
        self.settings = settings;
        self.load(self.document, fonts)?;
        self.page = position.and_then(|(steps, offset)| self.page_of(&steps, offset.as_ref())).unwrap_or(0);
        let (width, height) = self.chapter.page_size_px();
        self.renderer = VelloCpuImageRenderer::new(width, height);
        self.painted = None;
        Ok(())
    }

    /// The position at the start of the page, within its document.
    fn position(&self) -> Option<(Vec<Step>, Option<Offset>)> {
        let point = self.chapter.page_start(self.page)?;
        generate(&self.chapter.cfi_dom(), point).ok()
    }

    fn page_of(&self, steps: &[Step], offset: Option<&Offset>) -> Option<usize> {
        let point = resolve(&self.chapter.cfi_dom(), steps, offset).ok()?;
        self.chapter.page_of(point)
    }

    /// The full `epubcfi(...)` of the start of the page.
    pub fn cfi(&self) -> Option<String> {
        let (steps, offset) = self.position()?;
        let path = CfiPath::new(vec![self.book.cfi_spine_steps(self.document), steps], offset);
        Some(Cfi::position(path).to_string())
    }

    /// "documento 3 de 61 · página 5 de 12".
    pub fn location(&self) -> String {
        format!(
            "documento {} de {} · página {} de {}",
            self.document + 1,
            self.book.spine().len(),
            self.page + 1,
            self.chapter.pages().len()
        )
    }

    fn load(&mut self, document: usize, fonts: &FontContext) -> Result<(), Error> {
        self.chapter = Chapter::layout(&self.book, document, &self.settings, fonts)?;
        self.document = document;
        Ok(())
    }

    /// The page on screen, RGBA, as large as the screen.
    pub fn pixels(&mut self) -> &[u8] {
        if self.painted != Some(self.page) {
            self.chapter.render_page(self.page, &mut self.renderer, &mut self.pixels);
            self.painted = Some(self.page);
        }
        &self.pixels
    }
}
