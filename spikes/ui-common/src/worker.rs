//! The thread that lays out and paints pages, so the interface never waits
//! for the engine. It owns the fonts and the open book; the apps send it
//! commands and get painted pages back through a callback, on its thread.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use colophon_layout::Settings;

use crate::pages::{BookPages, Contents, Hit, PageImage, Place};

#[derive(Debug)]
pub enum PageCommand {
    /// At `at`, else at the first page.
    Open {
        path: PathBuf,
        settings: Settings,
        at: Option<Place>,
        spread: bool,
    },
    /// True forward, false back.
    Turn(bool),
    /// Somewhere else in the book.
    GoTo(Target),
    /// Two pages side by side, or one.
    Spread(bool),
    /// The bookmarks of the open book, to say which shows.
    Marks(Vec<Place>),
    /// Matches of a query in the book, sent back.
    Search {
        query: String,
        reply: Sender<Vec<Hit>>,
    },
    /// The text of the pages on screen, or with `so_far`, of the book up
    /// to them (at most `limit` bytes): sent back, without painting.
    Text {
        so_far: bool,
        limit: usize,
        reply: Sender<String>,
    },
    /// New typography or page size, keeping the position.
    Settings(Settings),
    Close,
}

/// Where to go in the book.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A document of the reading order, at an element in it.
    Document { document: usize, fragment: Option<String> },
    /// This far through the book, 0 to 1.
    Progress(f32),
    /// A place saved before, a bookmark.
    Place(Place),
    /// A match of a search.
    Hit { document: usize, occurrence: usize, query: String },
}

#[derive(Debug, Clone)]
pub struct PageEvent {
    pub image: PageImage,
    pub title: String,
    /// (document, documents, page, pages), counted from 1.
    pub location: (usize, usize, usize, usize),
    /// Pages in the image: 2 for a spread.
    pub shown: usize,
    /// The table of contents entry being read.
    pub chapter: String,
    /// The table of contents, when the book was just opened.
    pub contents: Option<Vec<Contents>>,
    /// The bookmark on these pages, of those `Marks` gave.
    pub marked: Option<usize>,
    pub progress: f32,
    /// Where the page starts, to come back to it.
    pub place: Option<Place>,
    /// The turn that brought this page, if any: true forward.
    pub forward: Option<bool>,
    /// Layout of the document on screen, when this command laid it out.
    pub layout: Option<Duration>,
    /// From receiving the command to the painted page.
    pub latency: Duration,
}

#[derive(Debug)]
pub struct PageWorker {
    commands: Sender<PageCommand>,
    thread: Option<JoinHandle<()>>,
}

impl PageWorker {
    /// Starts the thread. `on_page` gets each page painted; `on_error`
    /// what failed.
    pub fn spawn(
        on_page: impl Fn(PageEvent) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Self {
        let (commands, receiver) = channel();
        let thread = std::thread::Builder::new()
            .name("pages".into())
            .spawn(move || run(&receiver, &on_page, &on_error))
            .expect("a thread for pages");
        Self { commands, thread: Some(thread) }
    }

    pub fn send(&self, command: PageCommand) {
        // The thread only ends when this handle drops.
        let _ = self.commands.send(command);
    }
}

impl Drop for PageWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(PageCommand::Close);
        // Not joined: the app may be leaving, and a page in progress takes
        // a few ms at most.
        drop(self.thread.take());
    }
}

fn run(receiver: &Receiver<PageCommand>, on_page: &dyn Fn(PageEvent), on_error: &dyn Fn(String)) {
    let fonts = crate::font_context();
    let mut book: Option<BookPages> = None;
    let mut marks: Vec<Place> = Vec::new();
    while let Ok(first) = receiver.recv() {
        let start = Instant::now();
        // Apply everything queued before painting: several turns or
        // settings in a row paint only the last page.
        let mut next = Some(first);
        let mut forward = None;
        let mut laid_out = None;
        let mut close = false;
        let mut opened = false;
        // Only text was asked for: nothing to paint.
        let mut paint = false;
        while let Some(command) = next.take() {
            paint |= !matches!(command, PageCommand::Text { .. } | PageCommand::Search { .. });
            match command {
                PageCommand::Open { path, settings, at, spread } => match match &at {
                    Some(place) => BookPages::open_at(&path, settings, &fonts, place),
                    None => BookPages::open(&path, settings, &fonts),
                } {
                    Ok(mut pages) => {
                        pages.set_spread(spread);
                        laid_out = Some(pages.last_layout);
                        forward = None;
                        opened = true;
                        book = Some(pages);
                    }
                    Err(e) => {
                        book = None;
                        on_error(format!("{}: {e}", path.display()));
                    }
                },
                PageCommand::Turn(ahead) => {
                    if let Some(pages) = &mut book {
                        let moved = if ahead { pages.next(&fonts) } else { pages.previous(&fonts) };
                        match moved {
                            // Animate the last turn that moved.
                            Ok(true) => forward = Some(ahead),
                            Ok(false) => {}
                            Err(e) => on_error(e.to_string()),
                        }
                    }
                }
                PageCommand::GoTo(target) => {
                    if let Some(pages) = &mut book {
                        let started = Instant::now();
                        let went = match &target {
                            Target::Document { document, fragment } => {
                                pages.go_to(*document, fragment.as_deref(), &fonts)
                            }
                            Target::Progress(progress) => pages.go_to_progress(*progress, &fonts),
                            Target::Place(place) => pages.go_to_place(place, &fonts),
                            Target::Hit { document, occurrence, query } => {
                                pages.go_to_hit(*document, *occurrence, query, &fonts)
                            }
                        };
                        if let Err(e) = went {
                            on_error(e.to_string());
                        }
                        laid_out = Some(started.elapsed());
                        forward = None;
                    }
                }
                PageCommand::Spread(spread) => {
                    if let Some(pages) = &mut book {
                        pages.set_spread(spread);
                    }
                }
                PageCommand::Marks(places) => marks = places,
                PageCommand::Search { query, reply } => {
                    let hits = book.as_ref().map(|pages| pages.search(&query, 300)).unwrap_or_default();
                    let _ = reply.send(hits);
                }
                PageCommand::Text { so_far, limit, reply } => {
                    let text = match &book {
                        Some(pages) if so_far => pages.text_so_far(limit),
                        Some(pages) => {
                            let mut text = pages.text();
                            text.truncate(floor_char_boundary(&text, limit));
                            text
                        }
                        None => String::new(),
                    };
                    let _ = reply.send(text);
                }
                PageCommand::Settings(settings) => {
                    if let Some(pages) = &mut book
                        && pages.settings() != &settings
                    {
                        let started = Instant::now();
                        if let Err(e) = pages.set_settings(settings, &fonts) {
                            on_error(e.to_string());
                        }
                        laid_out = Some(started.elapsed());
                    }
                }
                PageCommand::Close => {
                    book = None;
                    marks.clear();
                    close = true;
                }
            }
            next = match receiver.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            };
        }
        if (close && book.is_none()) || !paint {
            continue;
        }
        if let Some(pages) = &mut book {
            let image = pages.render();
            on_page(PageEvent {
                image,
                title: pages.title.clone(),
                location: pages.location(),
                shown: pages.shown(),
                chapter: pages.chapter_title(),
                contents: opened.then(|| pages.contents()),
                marked: pages.showing(&marks),
                progress: pages.progress(),
                place: pages.place(),
                forward,
                layout: laid_out,
                latency: start.elapsed(),
            });
        }
    }
}

/// The largest index up to `at` that starts a character of `text`.
fn floor_char_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}
