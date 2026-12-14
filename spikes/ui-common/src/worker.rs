//! The thread that lays out and paints pages, so the interface never waits
//! for the engine. It owns the fonts and the open book; the apps send it
//! commands and get painted pages back through a callback, on its thread.
//! Between commands it paints the pages on either side of the one shown and
//! lays out the next document near the end of one, so turns are instant.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use colophon_epub::rendition::Spreads;
use colophon_layout::Settings;

use crate::pages::{
    Amounts, BookPages, Contents, Hit, Mark, MediaCommand, PageImage, Place, SearchOptions, Selected, Spoken,
    Tapped,
};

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
    /// The reader's highlights, painted on the pages.
    Highlights(Vec<Mark>),
    /// Matches of a query in the book, sent back.
    Search {
        query: String,
        options: SearchOptions,
        reply: Sender<Vec<Hit>>,
    },
    /// The text between two points of the pages on screen (fractions of
    /// the page image), whole words or not: sent back, without painting.
    Select {
        from: (f32, f32),
        to: (f32, f32),
        words: bool,
        reply: Sender<Option<Selected>>,
    },
    /// A resource of the book by its path (a picture to zoom): sent back.
    Resource {
        path: String,
        reply: Sender<Option<Vec<u8>>>,
    },
    /// The text of the pages on screen, or with `so_far`, of the book up
    /// to them (at most `limit` bytes): sent back, without painting.
    Text {
        so_far: bool,
        limit: usize,
        reply: Sender<String>,
    },
    /// The sentences of the pages on screen, to read aloud: sent back.
    Sentences {
        reply: Sender<Vec<Spoken>>,
    },
    /// What is under a tap, at fractions of the page image: sent back.
    Tap {
        x: f32,
        y: f32,
        reply: Sender<Tapped>,
    },
    /// Read-along and media: following a narration, the narrated text
    /// under a finger, the audio and video on screen.
    Media(MediaCommand),
    /// New typography or page size, keeping the position.
    Settings(Settings),
    /// In continuous scrolling, the view came to rest `offset` CSS px down
    /// the band on screen: the place there is sent back, with the bookmark
    /// that shows now (see [`PageEvent::marked`]), without painting.
    Offset {
        offset: f32,
        reply: Sender<(Option<Place>, Option<usize>)>,
    },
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
    Hit { document: usize, occurrence: usize, query: String, options: SearchOptions },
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
    /// Not the page on screen: the one a turn forward (true) or back
    /// (false) would show, painted ahead for the app to keep until then.
    pub ahead: Option<bool>,
    /// The text around the page, for the time left.
    pub amounts: Amounts,
    /// The page may have links: a tap asks with `Tap` before turning.
    pub links: bool,
    /// Where each top-level part starts, 0 to 1, when the book was just
    /// opened.
    pub parts: Option<Vec<(f32, String)>>,
    /// The book's pages run right to left: the next page is to the left.
    pub rtl: bool,
    /// A fixed-layout book (each document one page, laid out by the
    /// publisher), and when it wants two pages side by side.
    pub fixed: Option<Spreads>,
    /// The page on screen is a page of a fixed-layout book, a document of
    /// its own: its location counts documents.
    pub fixed_page: bool,
    /// The document on screen is written vertically and shown horizontally,
    /// as Colophon cannot lay out vertical text yet.
    pub horizontal: bool,
    /// In continuous scrolling, how far down the band on screen the view
    /// starts, in CSS px; `None` when pages turn.
    pub scroll: Option<f32>,
    /// What the image shows: (document, page) of the view, from 0. For a
    /// page painted ahead, the view beside the one on screen.
    pub band: (usize, usize),
    /// The view on screen, (document, page) from 0.
    pub view: (usize, usize),
    /// In continuous scrolling, where the bands beside the image's start,
    /// up from its top and down from it, in CSS px.
    pub steps: Option<(f32, f32)>,
    /// How many `Turn` commands the worker had received: an app that sent
    /// more knows the worker has yet to catch up.
    pub turns: u64,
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
    // The view the pages ahead were sent for, and which were sent.
    let mut sent = (None, [false, false]);
    let mut turns = 0;
    loop {
        // While nothing is asked, paint and lay out what the next turns
        // need, a piece at a time, so that a turn only shows a page; the
        // pages on either side go to the app as soon as they are painted.
        let first = loop {
            match receiver.try_recv() {
                Ok(command) => break command,
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => {
                    let Some(pages) = book.as_mut() else {
                        match receiver.recv() {
                            Ok(command) => break command,
                            Err(_) => return,
                        }
                    };
                    let view = Some(pages.view());
                    if sent.0 != view {
                        sent = (view, [false, false]);
                    }
                    for (side, forward) in [(0, true), (1, false)] {
                        if !sent.1[side]
                            && let Some(image) = pages.ahead(forward)
                        {
                            sent.1[side] = true;
                            on_page(ahead_event(pages, image, forward, turns));
                        }
                    }
                    if !pages.prepare(&fonts) {
                        match receiver.recv() {
                            Ok(command) => break command,
                            Err(_) => return,
                        }
                    }
                }
            }
        };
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
            paint |= !matches!(
                command,
                PageCommand::Text { .. }
                    | PageCommand::Sentences { .. }
                    | PageCommand::Search { .. }
                    | PageCommand::Tap { .. }
                    | PageCommand::Select { .. }
                    | PageCommand::Resource { .. }
                    | PageCommand::Media(_)
                    | PageCommand::Offset { .. }
            );
            match command {
                PageCommand::Open { path, settings, at, spread } => match match &at {
                    Some(place) => BookPages::open_at(&path, settings, &fonts, place),
                    None => BookPages::open(&path, settings, &fonts),
                } {
                    Ok(mut pages) => {
                        if let Err(e) = pages.set_spread(spread, &fonts) {
                            on_error(e.to_string());
                        }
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
                    turns += 1;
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
                            Target::Hit { document, occurrence, query, options } => {
                                pages.go_to_hit_with(*document, *occurrence, query, *options, &fonts)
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
                    if let Some(pages) = &mut book
                        && let Err(e) = pages.set_spread(spread, &fonts)
                    {
                        on_error(e.to_string());
                    }
                }
                PageCommand::Marks(places) => marks = places,
                PageCommand::Highlights(highlights) => {
                    if let Some(pages) = &mut book {
                        pages.set_marks(highlights);
                    }
                }
                PageCommand::Search { query, options, reply } => {
                    let hits = book
                        .as_ref()
                        .map(|pages| pages.search_with(&query, 300, options))
                        .unwrap_or_default();
                    let _ = reply.send(hits);
                }
                PageCommand::Select { from, to, words, reply } => {
                    let _ = reply.send(book.as_ref().and_then(|pages| pages.select(from, to, words)));
                }
                PageCommand::Resource { path, reply } => {
                    let _ = reply.send(book.as_ref().and_then(|pages| pages.resource(&path)));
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
                PageCommand::Sentences { reply } => {
                    let _ = reply.send(book.as_ref().map(BookPages::sentences).unwrap_or_default());
                }
                PageCommand::Tap { x, y, reply } => {
                    let tapped = book.as_ref().map_or(Tapped::Nothing, |pages| pages.tap(x, y));
                    let _ = reply.send(tapped);
                }
                PageCommand::Media(command) => {
                    if let Some(pages) = &mut book {
                        match pages.media(command, &fonts) {
                            Ok(Some(ahead)) => {
                                paint = true;
                                forward = Some(ahead);
                            }
                            Ok(None) => {}
                            Err(e) => on_error(e.to_string()),
                        }
                    }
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
                PageCommand::Offset { offset, reply } => {
                    let rest = book.as_mut().map_or((None, None), |pages| {
                        pages.set_offset(offset);
                        (pages.place(), pages.showing(&marks))
                    });
                    let _ = reply.send(rest);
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
                ahead: None,
                amounts: pages.amounts(),
                links: pages.has_links(),
                parts: opened.then(|| pages.parts()),
                rtl: pages.rtl(),
                fixed: pages.fixed_layout(),
                fixed_page: pages.fixed_page(),
                horizontal: pages.shown_horizontally(),
                scroll: pages.scroll(),
                band: view_of(pages),
                view: view_of(pages),
                steps: pages.steps(view_of(pages)),
                turns,
            });
            // Scrolling, an app drops the bands beside when the band at the
            // top comes again, unless it only had a mark move: they go again.
            if pages.scrolling() {
                sent = (None, [false, false]);
            }
        }
    }
}

/// The view on screen, as (document, page).
fn view_of(pages: &BookPages) -> (usize, usize) {
    let (document, page, _) = pages.view();
    (document, page)
}

/// A page painted ahead, beside the one on screen.
fn ahead_event(pages: &BookPages, image: PageImage, forward: bool, turns: u64) -> PageEvent {
    PageEvent {
        image,
        title: pages.title.clone(),
        location: pages.location(),
        shown: pages.shown(),
        chapter: String::new(),
        contents: None,
        marked: None,
        progress: pages.progress(),
        place: None,
        forward: None,
        layout: None,
        latency: Duration::ZERO,
        ahead: Some(forward),
        amounts: Amounts::default(),
        links: false,
        parts: None,
        rtl: pages.rtl(),
        fixed: pages.fixed_layout(),
        fixed_page: pages.fixed_page(),
        horizontal: false,
        scroll: pages.scroll(),
        band: pages.view_ahead(forward).unwrap_or_default(),
        view: view_of(pages),
        steps: pages.view_ahead(forward).and_then(|band| pages.steps(band)),
        turns,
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
