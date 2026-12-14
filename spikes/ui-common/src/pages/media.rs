//! Read-along and media on the pages: following a book's narration from
//! page to page, the narrated element under a finger, and the audio and
//! video elements on screen, for the app to put its player over them.

use std::sync::mpsc::Sender;

use blitz_dom::FontContext;
use colophon_layout::Error;
pub use colophon_layout::MediaKind;

use super::{BookPages, Mark};

/// What the app asks of the pages about narration and media.
#[derive(Debug)]
pub enum MediaCommand {
    /// The audio and video elements on screen: sent back.
    Elements { reply: Sender<Vec<MediaElement>> },
    /// Shows the narrated element with id `fragment` of `document`, whose
    /// text goes from CFI `start` to `end` (as a [`Mark`] has them): turns
    /// to the page where it starts unless that page is on screen. Sends
    /// back where the pages are then.
    Follow { document: usize, fragment: String, start: String, end: String, reply: Sender<Followed> },
    /// Of the elements with these ids in the document on screen, the first
    /// that starts on screen; if none does, the last that started before
    /// (and runs on here). Its index in `ids` is sent back.
    FirstShown { ids: Vec<String>, reply: Sender<Option<usize>> },
    /// Of the elements with these ids in the document on screen, the
    /// innermost under a point (fractions of the page image): its index in
    /// `ids`, sent back. None off the text.
    At { x: f32, y: f32, ids: Vec<String>, reply: Sender<Option<usize>> },
}

/// Where a [`MediaCommand::Follow`] left the pages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Followed {
    /// The document and page on screen, counted from 1, as `location()`
    /// gives them.
    pub at: (usize, usize),
    /// The pages moved: true forward.
    pub moved: Option<bool>,
    /// When the element's text runs on past the pages on screen: the share
    /// of its lines they hold, 0 to 1, for the app to turn the page that
    /// far into it.
    pub share: Option<f32>,
}

/// An `<audio>` or `<video>` on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaElement {
    pub kind: MediaKind,
    pub document: usize,
    /// Where it shows: x, y, width and height, fractions of the page image
    /// (both pages in a spread).
    pub rect: [f32; 4],
    /// Its file: a path in the book. None when it names none, or one
    /// outside the book (never fetched).
    pub src: Option<String>,
    /// A video's picture, a path in the book.
    pub poster: Option<String>,
    pub title: Option<String>,
}

impl BookPages {
    /// Answers `command`. Whether the pages moved, and which way (true
    /// forward), to paint them.
    pub fn media(&mut self, command: MediaCommand, fonts: &FontContext) -> Result<Option<bool>, Error> {
        match command {
            MediaCommand::Elements { reply } => {
                let _ = reply.send(self.media_elements());
                Ok(None)
            }
            MediaCommand::Follow { document, fragment, start, end, reply } => {
                let moved = self.follow(document, &fragment, fonts)?;
                let mark = Mark { id: 0, document, start, end, color: [0; 3], underline: false };
                let share = if self.document == document { self.share_shown(&mark) } else { None };
                let (document, _, page, _) = self.location();
                let _ = reply.send(Followed { at: (document, page), moved, share });
                Ok(moved)
            }
            MediaCommand::FirstShown { ids, reply } => {
                let _ = reply.send(self.first_shown(&ids));
                Ok(None)
            }
            MediaCommand::At { x, y, ids, reply } => {
                let (page, x, y) = self.on_page(x, y);
                let found = self.chapter.id_at(page, x, y, &|id| ids.iter().any(|i| i == id));
                let _ = reply.send(found.and_then(|id| ids.iter().position(|i| *i == id)));
                Ok(None)
            }
        }
    }

    /// The pages on screen: the first and the one past the last.
    fn view_pages(&self) -> std::ops::Range<usize> {
        self.page..self.page + self.shown().max(1)
    }

    /// Turns to element `fragment` of `document` unless it starts on screen.
    fn follow(
        &mut self,
        document: usize,
        fragment: &str,
        fonts: &FontContext,
    ) -> Result<Option<bool>, Error> {
        if document >= self.book.spine().len() {
            return Ok(None);
        }
        if document != self.document {
            let forward = document > self.document;
            self.go_to(document, Some(fragment), fonts)?;
            return Ok(Some(forward));
        }
        let Some(page) = self.chapter.page_of_id(fragment) else { return Ok(None) };
        if self.view_pages().contains(&page) {
            return Ok(None);
        }
        let forward = page > self.page;
        self.page = self.aligned(page);
        Ok(Some(forward))
    }

    /// The share of `mark`'s lines on the pages on screen, when it runs on
    /// past them.
    fn share_shown(&self, mark: &Mark) -> Option<f32> {
        let chapter = &self.chapter;
        let (start, end) = self.mark_range(chapter, mark)?;
        let first = chapter.page_of_pos(start)?;
        let last = chapter.page_of_pos(end)?;
        let view = self.view_pages();
        if last < view.end || first >= view.end {
            return None;
        }
        let lines = |page: usize| chapter.range_rects(page, start, end).len();
        let total: usize = (first..=last).map(lines).sum();
        let shown: usize = (first..view.end).map(lines).sum();
        (total > 0).then(|| shown as f32 / total as f32)
    }

    fn first_shown(&self, ids: &[String]) -> Option<usize> {
        let view = self.view_pages();
        let mut before = None;
        for (index, id) in ids.iter().enumerate() {
            let Some(page) = self.chapter.page_of_id(id) else { continue };
            if view.contains(&page) {
                return Some(index);
            }
            if page < view.start {
                before = Some(index);
            }
        }
        before
    }

    fn media_elements(&self) -> Vec<MediaElement> {
        let (width, height) = self.page_css();
        let pages = self.shown().max(if self.spread { 2 } else { 1 });
        let base = &self.book.spine()[self.document].path;
        // A file of the book: never one on the web.
        let in_book = |href: &str| {
            let (path, _) = colophon_epub::book::resolve_href(base, href)?;
            self.book.has_resource(&path).then_some(path)
        };
        let mut found = Vec::new();
        for side in 0..self.shown() {
            for media in self.chapter.media_on_page(self.page + side) {
                let r = media.rect;
                let (x, w) = (r.x / width, r.width / width);
                let (x, w) = if pages > 1 { (x / 2.0 + side as f32 * 0.5, w / 2.0) } else { (x, w) };
                found.push(MediaElement {
                    kind: media.kind,
                    document: self.document,
                    rect: [x, r.y / height, w, r.height / height],
                    src: media.src.as_deref().and_then(in_book),
                    poster: media.poster.as_deref().and_then(in_book),
                    title: media.title,
                });
            }
        }
        found
    }
}
