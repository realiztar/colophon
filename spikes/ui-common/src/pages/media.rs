//! Read-along and media on the pages: following a book's narration from
//! page to page, the narrated element under a finger, and the audio and
//! video elements on screen, for the app to put its player over them.

use std::sync::mpsc::Sender;

use blitz_dom::FontContext;
use colophon_layout::Error;
pub use colophon_layout::MediaKind;

use super::{BookPages, Cfi, Mark, band_at, resolve, spread_offset};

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
                let mark = Mark { id: 0, document, start, end, color: [0; 3], underline: false };
                let moved = self.follow(document, &fragment, &mark, fonts)?;
                // Scrolling, the view has moved to the element already.
                let share = if self.document == document && !self.scrolling() {
                    self.share_shown(&mark)
                } else {
                    None
                };
                let (document, _, page, _) = self.location();
                let _ = reply.send(Followed { at: (document, page), moved, share });
                Ok(moved)
            }
            MediaCommand::FirstShown { ids, reply } => {
                let _ = reply.send(self.first_shown(&ids));
                Ok(None)
            }
            MediaCommand::At { x, y, ids, reply } => {
                let found = self.on_page(x, y).filter(|(document, ..)| *document == self.document).and_then(
                    |(_, page, x, y)| self.chapter.id_at(page, x, y, &|id| ids.iter().any(|i| i == id)),
                );
                let _ = reply.send(found.and_then(|id| ids.iter().position(|i| *i == id)));
                Ok(None)
            }
        }
    }

    /// The pages of the document on screen that show: the first and the
    /// one past the last. Scrolling, the bands the view reaches.
    fn view_pages(&self) -> std::ops::Range<usize> {
        if self.scrolling() {
            let (mut end, mut top) =
                (self.page + 1, self.step_after(self.document, self.page).unwrap_or(0.0));
            while top < self.offset + self.whole() && end < self.chapter.pages().len() {
                top += self.step_after(self.document, end).unwrap_or(f32::MAX);
                end += 1;
            }
            return self.page..end;
        }
        let pages = self.slots().into_iter().flatten().filter(|(d, _)| *d == self.document).map(|(_, p)| p);
        let (first, last) = pages.fold((usize::MAX, 0), |(a, b), p| (a.min(p), b.max(p)));
        if first == usize::MAX { self.page..self.page + 1 } else { first..last + 1 }
    }

    /// Where element `id` of the document on screen starts against what
    /// shows: before it, on it or after it.
    fn against_view(&self, id: &str) -> Option<std::cmp::Ordering> {
        use std::cmp::Ordering;
        if let Some((top, _)) = self.view_span() {
            let y = self.chapter.top_of_id(id)?;
            return Some(if y < top {
                Ordering::Less
            } else if y < top + self.whole() {
                Ordering::Equal
            } else {
                Ordering::Greater
            });
        }
        let page = self.chapter.page_of_id(id)?;
        let view = self.view_pages();
        Some(if page < view.start {
            Ordering::Less
        } else if view.contains(&page) {
            Ordering::Equal
        } else {
            Ordering::Greater
        })
    }

    /// Turns to element `fragment` of `document` unless it starts on
    /// screen. Scrolling, the view moves to it unless it shows whole.
    fn follow(
        &mut self,
        document: usize,
        fragment: &str,
        mark: &Mark,
        fonts: &FontContext,
    ) -> Result<Option<bool>, Error> {
        if document >= self.book.spine().len() {
            return Ok(None);
        }
        if document != self.document {
            // The other page of a spread of fixed-layout pages is on screen.
            let before = self.slots();
            let forward = document > self.document;
            self.go_to(document, Some(fragment), fonts)?;
            return Ok((self.slots() != before || self.scrolling()).then_some(forward));
        }
        if let Some((top, _)) = self.view_span() {
            let Some(y) = self.chapter.top_of_id(fragment) else { return Ok(None) };
            let bottom = self.line_of(&mark.end).map_or(y, |(_, below)| below);
            if (y >= top && bottom <= top + self.whole()) || (y - top).abs() < 1.0 {
                return Ok(None);
            }
            let forward = y > top;
            self.show(band_at(self.chapter.pages(), y));
            return Ok(Some(forward));
        }
        let Some(page) = self.chapter.page_of_id(fragment) else { return Ok(None) };
        if self.view_pages().contains(&page) {
            return Ok(None);
        }
        let forward = page > self.page;
        self.show((page, 0.0));
        Ok(Some(forward))
    }

    /// The top and bottom of the line a CFI of the document on screen is
    /// on, in CSS px down the document.
    fn line_of(&self, cfi: &str) -> Option<(f32, f32)> {
        let cfi = cfi.parse::<Cfi>().ok()?;
        let steps = cfi.path.segments.first()?;
        let point = resolve(&self.chapter.cfi_dom(), steps, cfi.path.offset.as_ref()).ok()?;
        self.chapter.extent_of(point)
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
        use std::cmp::Ordering;
        let mut before = None;
        for (index, id) in ids.iter().enumerate() {
            match self.against_view(id) {
                Some(Ordering::Equal) => return Some(index),
                Some(Ordering::Less) => before = Some(index),
                _ => {}
            }
        }
        before
    }

    /// The audio and video on screen. Scrolling, down from the top of the
    /// band at the top of the view, in fractions of the page area (beyond
    /// 1 on the bands below), as the reader places what it draws over the
    /// text.
    fn media_elements(&self) -> Vec<MediaElement> {
        let mut found = Vec::new();
        let mut add = |document: usize, page: usize, place: &dyn Fn([f32; 4]) -> [f32; 4]| {
            let Some(chapter) = self.chapter_of(document) else { return };
            let base = &self.book.spine()[document].path;
            // A file of the book: never one on the web.
            let in_book = |href: &str| {
                let (path, _) = colophon_epub::book::resolve_href(base, href)?;
                self.book.has_resource(&path).then_some(path)
            };
            let (width, height) = chapter.page_size_css();
            for media in chapter.media_on_page(page) {
                let r = media.rect;
                found.push(MediaElement {
                    kind: media.kind,
                    document,
                    rect: place([r.x / width, r.y / height, r.width / width, r.height / height]),
                    src: media.src.as_deref().and_then(in_book),
                    poster: media.poster.as_deref().and_then(in_book),
                    title: media.title,
                });
            }
        };
        if self.scrolling() {
            let whole = self.whole();
            let (mut document, mut page, mut top) = (self.document, self.page, 0.0);
            while top < self.offset + whole {
                let down = top / whole;
                add(document, page, &|[x, y, w, h]| [x, y + down, w, h]);
                top += self.step_after(document, page).unwrap_or(whole);
                match self.view_after(document, page) {
                    Ok(Some(next)) => (document, page) = next,
                    _ => break,
                }
            }
            return found;
        }
        for (side, slot) in self.slots().into_iter().enumerate() {
            let Some((document, page)) = slot else { continue };
            if self.spread {
                let left = spread_offset(side, self.rtl);
                add(document, page, &|[x, y, w, h]| [x / 2.0 + left, y, w / 2.0, h]);
            } else {
                add(document, page, &|rect| rect);
            }
        }
        found
    }
}
