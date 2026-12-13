//! The reader's tools: the table of contents, bookmarks, search and going
//! anywhere in the book. The page worker answers; this keeps what the
//! panels show.
//!
//! Bookmarks are kept in `bookmarks.txt` in the library's folder, a line
//! each: the book's key, the document, how far into the book, the part's
//! name, a few words of the page and the CFI where it starts, separated by
//! tabs. They stay on the computer.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;

use colophon_spike_ui::pages::{Contents, Hit, Place};
use colophon_spike_ui::worker::{PageCommand, PageEvent, Target};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{App, BookmarkEntry, ContentsEntry, SearchHit};
use crate::with_state;

#[derive(Debug, Clone, PartialEq)]
struct Bookmark {
    key: String,
    place: Place,
    progress: f32,
    chapter: String,
    snippet: String,
}

#[derive(Default)]
struct Reading {
    file: Option<PathBuf>,
    bookmarks: Vec<Bookmark>,
    /// The open book, its contents, and the page on screen.
    key: Option<String>,
    contents: Vec<Contents>,
    document: usize,
    place: Option<Place>,
    progress: f32,
    chapter: String,
    /// Which of the book's bookmarks is on screen.
    marked: Option<usize>,
    hits: Vec<Hit>,
    query: String,
}

thread_local! {
    static READING: RefCell<Reading> = RefCell::new(Reading::default());
}

impl Reading {
    /// The open book's bookmarks, in the order of the book.
    fn marks(&self) -> Vec<&Bookmark> {
        let mut marks: Vec<&Bookmark> =
            self.bookmarks.iter().filter(|b| Some(&b.key) == self.key.as_ref()).collect();
        marks.sort_by(|a, b| a.progress.total_cmp(&b.progress));
        marks
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let mut text = String::from("# Colophon's bookmarks: book, document, progress, part, words, CFI.\n");
        for b in &self.bookmarks {
            let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
            text.push_str(&format!(
                "{}\t{}\t{:.5}\t{}\t{}\t{}\n",
                b.key,
                b.place.document,
                b.progress,
                clean(&b.chapter),
                clean(&b.snippet),
                clean(&b.place.cfi)
            ));
        }
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let partial = file.with_extension("part");
        if let Err(e) = std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, file)) {
            log::warn!("bookmarks: {e}");
        }
    }

    /// The part of the book `document` belongs to.
    fn chapter_of(&self, document: usize) -> String {
        self.contents
            .iter()
            .filter(|c| c.document <= document)
            .max_by_key(|c| c.document)
            .map(|c| c.label.clone())
            .unwrap_or_default()
    }
}

/// Reads the bookmarks in `dir`.
pub fn load(dir: &Path) {
    let file = dir.join("bookmarks.txt");
    let mut bookmarks = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&file) {
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            let [key, document, progress, chapter, snippet, cfi] = fields[..] else { continue };
            let (Ok(document), Ok(progress)) = (document.parse(), progress.parse()) else { continue };
            bookmarks.push(Bookmark {
                key: key.to_string(),
                place: Place { document, cfi: cfi.to_string() },
                progress,
                chapter: chapter.to_string(),
                snippet: snippet.to_string(),
            });
        }
    }
    READING.with(|r| *r.borrow_mut() = Reading { file: Some(file), bookmarks, ..Reading::default() });
}

/// A book opens: its panels start empty, and the worker learns its
/// bookmarks.
pub fn opened(app: &App, key: &str) {
    let places = READING.with(|r| {
        let mut r = r.borrow_mut();
        r.key = Some(key.to_string());
        r.contents.clear();
        r.hits.clear();
        r.query.clear();
        r.marked = None;
        r.place = None;
        r.marks().into_iter().map(|b| b.place.clone()).collect::<Vec<_>>()
    });
    with_state(|s| s.pages.send(PageCommand::Marks(places)));
    app.set_reader_panel(0);
    app.set_reader_chapter("".into());
    app.set_reader_bookmarked(false);
    app.set_reader_contents(ModelRc::default());
    app.set_reader_hits(ModelRc::default());
    app.set_reader_searched("".into());
    app.set_reader_searching(false);
    show_bookmarks(app);
}

/// The reader closed.
pub fn closed() {
    READING.with(|r| {
        let mut r = r.borrow_mut();
        r.key = None;
        r.contents.clear();
        r.hits.clear();
    });
}

/// A page arrived: where it is, and what the panels say about it.
pub fn page_arrived(app: &App, event: &PageEvent) {
    let contents = READING.with(|r| {
        let mut r = r.borrow_mut();
        if let Some(contents) = &event.contents {
            r.contents = contents.clone();
        }
        r.document = event.location.0.saturating_sub(1);
        r.place = event.place.clone();
        r.progress = event.progress;
        r.chapter = event.chapter.clone();
        r.marked = event.marked;
        // The entry being read: the last one of the document, or before it.
        let current = r.contents.iter().rposition(|c| c.document <= r.document);
        r.contents
            .iter()
            .enumerate()
            .map(|(i, c)| ContentsEntry {
                label: c.label.as_str().into(),
                depth: c.depth.min(8) as i32,
                current: Some(i) == current,
            })
            .collect::<Vec<_>>()
    });
    app.set_reader_chapter(event.chapter.as_str().into());
    app.set_reader_bookmarked(event.marked.is_some());
    app.set_reader_contents(ModelRc::new(VecModel::from(contents)));
}

fn show_bookmarks(app: &App) {
    let entries = READING.with(|r| {
        r.borrow()
            .marks()
            .into_iter()
            .map(|b| BookmarkEntry {
                chapter: if b.chapter.is_empty() { "—".into() } else { b.chapter.as_str().into() },
                snippet: b.snippet.as_str().into(),
                r#where: format!("{} %", (b.progress * 100.0).round()).into(),
            })
            .collect::<Vec<_>>()
    });
    app.set_reader_bookmarks(ModelRc::new(VecModel::from(entries)));
}

/// Tells the worker the open book's bookmarks; it paints the page again,
/// with the ribbon if one of them is on it.
fn send_marks() {
    let places =
        READING.with(|r| r.borrow().marks().into_iter().map(|b| b.place.clone()).collect::<Vec<_>>());
    with_state(|s| s.pages.send(PageCommand::Marks(places)));
}

/// The ribbon at the top: keeps the pages on screen, or lets them go.
pub fn toggle_bookmark(app: &App) {
    let marked = READING.with(|r| {
        let mut r = r.borrow_mut();
        let marked = r.marked?;
        let gone = r.marks().get(marked).map(|b| (*b).clone())?;
        r.bookmarks.retain(|b| *b != gone);
        r.save();
        Some(())
    });
    if marked.is_some() {
        show_bookmarks(app);
        send_marks();
        return;
    }
    // A new one, with the first words of the page to know it by.
    let (reply, answer) = channel();
    with_state(|s| s.pages.send(PageCommand::Text { so_far: false, limit: 600, reply }));
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let text = answer.recv().unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let added = READING.with(|r| {
                let mut r = r.borrow_mut();
                let (Some(key), Some(place)) = (r.key.clone(), r.place.clone()) else { return false };
                let snippet: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let snippet: String = snippet.chars().take(140).collect();
                let chapter = r.chapter.clone();
                let progress = r.progress;
                r.bookmarks.push(Bookmark { key, place, progress, chapter, snippet });
                r.save();
                true
            });
            if added {
                show_bookmarks(&app);
                send_marks();
            }
        });
    });
}

pub fn go_to_bookmark(index: usize) {
    let place = READING.with(|r| r.borrow().marks().get(index).map(|b| b.place.clone()));
    if let Some(place) = place {
        go(Target::Place(place));
    }
}

pub fn remove_bookmark(app: &App, index: usize) {
    READING.with(|r| {
        let mut r = r.borrow_mut();
        if let Some(gone) = r.marks().get(index).map(|b| (*b).clone()) {
            r.bookmarks.retain(|b| *b != gone);
            r.save();
        }
    });
    show_bookmarks(app);
    send_marks();
}

/// A book removed from the library takes its bookmarks with it.
pub fn forget(key: &str) {
    READING.with(|r| {
        let mut r = r.borrow_mut();
        let before = r.bookmarks.len();
        r.bookmarks.retain(|b| b.key != key);
        if r.bookmarks.len() != before {
            r.save();
        }
    });
}

pub fn go_to_contents(index: usize) {
    let entry = READING.with(|r| r.borrow().contents.get(index).cloned());
    if let Some(entry) = entry {
        go(Target::Document { document: entry.document, fragment: entry.fragment });
    }
}

pub fn seek(progress: f32) {
    go(Target::Progress(progress));
}

fn go(target: Target) {
    with_state(|s| {
        if s.reading.is_some() {
            s.pages.send(PageCommand::GoTo(target));
        }
    });
}

/// Looks for `query` in the whole book, on the worker; the hits arrive
/// a moment later.
pub fn search(app: &App, query: &str) {
    let query = query.trim().to_string();
    app.set_reader_searched("".into());
    if query.chars().count() < 2 {
        app.set_reader_hits(ModelRc::default());
        return;
    }
    app.set_reader_searching(true);
    let (reply, answer) = channel();
    with_state(|s| s.pages.send(PageCommand::Search { query: query.clone(), reply }));
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let hits = answer.recv().unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let entries = READING.with(|r| {
                let mut r = r.borrow_mut();
                let entries = hits
                    .iter()
                    .map(|h| SearchHit {
                        chapter: r.chapter_of(h.document).into(),
                        before: h.before.as_str().into(),
                        matched: h.matched.as_str().into(),
                        after: h.after.as_str().into(),
                    })
                    .collect::<Vec<_>>();
                r.hits = hits;
                r.query = query.clone();
                entries
            });
            app.set_reader_hits(ModelRc::new(VecModel::from(entries)));
            app.set_reader_searched(query.as_str().into());
            app.set_reader_searching(false);
        });
    });
}

pub fn go_to_hit(index: usize) {
    let target = READING.with(|r| {
        let r = r.borrow();
        let hit = r.hits.get(index)?;
        Some(Target::Hit { document: hit.document, occurrence: hit.occurrence, query: r.query.clone() })
    });
    if let Some(target) = target {
        go(target);
    }
}

/// Connects the reader's tools.
pub fn connect(app: &App) {
    app.on_reader_seek(seek);
    app.on_reader_go_to_contents(|index| go_to_contents(index.max(0) as usize));
    app.on_reader_go_to_bookmark(|index| go_to_bookmark(index.max(0) as usize));
    let weak = app.as_weak();
    app.on_reader_remove_bookmark(move |index| {
        if let Some(app) = weak.upgrade() {
            remove_bookmark(&app, index.max(0) as usize);
        }
    });
    let weak = app.as_weak();
    app.on_reader_toggle_bookmark(move || {
        if let Some(app) = weak.upgrade() {
            toggle_bookmark(&app);
        }
    });
    let weak = app.as_weak();
    app.on_reader_search(move |query| {
        if let Some(app) = weak.upgrade() {
            search(&app, &query);
        }
    });
    app.on_reader_go_to_hit(|index| go_to_hit(index.max(0) as usize));
}
