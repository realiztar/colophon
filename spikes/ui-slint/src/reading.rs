//! The reader's tools: the table of contents, bookmarks, search and going
//! anywhere in the book. The page worker answers; this keeps what the
//! panels show.
//!
//! Bookmarks are kept in `bookmarks.txt` in the library's folder, a line
//! each: the book's key, the document, how far into the book, the part's
//! name, a few words of the page and the CFI where it starts, separated by
//! tabs. They stay on the computer.
//!
//! It also learns how fast the reader reads, in letters a minute, from the
//! time spent on each page turned forward (a glance of under five seconds
//! says nothing, and a page left open longer than two minutes counts two
//! minutes), and tells the time left in the part and in the book from it.
//! That pace is kept in `pace.txt`, beside the bookmarks.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use colophon_spike_ui::pages::{Amounts, Contents, Hit, Place, SearchOptions, Tapped};
use colophon_spike_ui::worker::{PageCommand, PageEvent, Target};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{App, BookmarkEntry, ContentsEntry, Finder, SearchHit};
use crate::with_state;
use colophon_spike_ui::strings::Lang;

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
    /// How the hits were looked for.
    options: SearchOptions,
    /// Where each top-level part starts, and its name.
    parts: Vec<(f32, String)>,
    /// Where the reader was before each jump, the latest last, and the
    /// turns since the last one.
    history: Vec<Place>,
    turns_since_jump: usize,
    /// Where the open note is in the book.
    note: Option<(usize, Option<String>)>,
    pace: Pace,
}

/// How fast the reader reads: letters, and the seconds they took.
#[derive(Default)]
struct Pace {
    file: Option<PathBuf>,
    chars: f64,
    seconds: f64,
    /// The page on screen since when, and its letters.
    since: Option<Instant>,
    here: usize,
    /// Pages counted since the pace was written.
    unsaved: usize,
}

impl Pace {
    /// Letters a second, once there is enough to go by.
    fn speed(&self) -> Option<f64> {
        (self.seconds >= 90.0 && self.chars >= 2000.0).then(|| self.chars / self.seconds)
    }

    /// A page turned forward: the one left counts, if it was read.
    fn turned(&mut self, forward: Option<bool>, here: usize) {
        let now = Instant::now();
        if let (Some(true), Some(since)) = (forward, self.since) {
            let spent = now.duration_since(since);
            if spent >= Duration::from_secs(5) && spent <= Duration::from_secs(30 * 60) && self.here > 0 {
                self.chars += self.here as f64;
                self.seconds += spent.min(Duration::from_secs(120)).as_secs_f64();
                // The last few hours weigh the most: a pace that changes
                // shows soon.
                if self.seconds > 4.0 * 3600.0 {
                    self.chars /= 2.0;
                    self.seconds /= 2.0;
                }
                self.unsaved += 1;
                if self.unsaved >= 10 {
                    self.save();
                }
            }
        }
        self.since = Some(now);
        self.here = here;
    }

    fn load(&mut self, file: PathBuf) {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let numbers: Vec<f64> = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .flat_map(|l| l.split_whitespace())
            .filter_map(|w| w.parse().ok())
            .collect();
        if let [chars, seconds] = numbers[..]
            && chars.is_finite()
            && seconds.is_finite()
            && chars >= 0.0
            && seconds >= 0.0
        {
            self.chars = chars;
            self.seconds = seconds;
        }
        self.file = Some(file);
    }

    fn save(&mut self) {
        self.unsaved = 0;
        let Some(file) = &self.file else { return };
        let text = format!(
            "# Colophon's reading pace: letters read, and the seconds they took.\n{:.0} {:.0}\n",
            self.chars, self.seconds
        );
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(file, text) {
            log::warn!("pace: {e}");
        }
    }
}

/// "12 min", "1 h 5 min", or "less than a minute".
fn duration_text(lang: Lang, seconds: f64) -> String {
    let minutes = (seconds / 60.0).round() as u64;
    match (minutes, lang.is_spanish()) {
        (0, true) => "menos de 1 min".into(),
        (0, false) => "under 1 min".into(),
        (m, _) if m < 60 => format!("{m} min"),
        (m, _) if m % 60 == 0 => format!("{} h", m / 60),
        (m, _) => format!("{} h {} min", m / 60, m % 60),
    }
}

/// The time left in the part and in the book, at the reader's pace.
fn time_left(lang: Lang, pace: &Pace, amounts: &Amounts) -> (String, String) {
    let Some(speed) = pace.speed() else {
        let learning =
            if lang.is_spanish() { "Aprendiendo tu ritmo de lectura" } else { "Learning your reading pace" };
        return (String::new(), learning.into());
    };
    let chapter = duration_text(lang, (amounts.chapter_left + amounts.here / 2) as f64 / speed);
    let book = duration_text(lang, (amounts.book_left + amounts.here / 2) as f64 / speed);
    if lang.is_spanish() {
        (format!("{chapter} para terminar el capítulo"), format!("{book} para terminar el libro"))
    } else {
        (format!("{chapter} left in chapter"), format!("{book} left in book"))
    }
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

/// An average reader's letters a second, before the reader's own pace is
/// known.
const AVERAGE_SPEED: f64 = 1400.0 / 60.0;

/// Letters a second the reader reads at: their own pace once it is known.
pub fn speed() -> f64 {
    READING.with(|r| r.borrow().pace.speed()).unwrap_or(AVERAGE_SPEED)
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
    let mut pace = Pace::default();
    pace.load(dir.join("pace.txt"));
    READING.with(|r| *r.borrow_mut() = Reading { file: Some(file), bookmarks, pace, ..Reading::default() });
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
        r.parts.clear();
        r.history.clear();
        r.note = None;
        r.pace.since = None;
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
    app.set_reader_parts(ModelRc::default());
    app.set_reader_links(false);
    app.set_reader_note_shown(false);
    app.set_reader_jump_shown(false);
    app.set_reader_time_chapter("".into());
    app.set_reader_time_book("".into());
    // The tools show at first, to find them; they go with the first turn.
    app.set_reader_chrome(true);
    show_bookmarks(app);
}

/// The reader closed.
pub fn closed() {
    READING.with(|r| {
        let mut r = r.borrow_mut();
        r.key = None;
        r.contents.clear();
        r.hits.clear();
        r.history.clear();
        r.note = None;
        r.pace.since = None;
        if r.pace.unsaved > 0 {
            r.pace.save();
        }
    });
}

/// Scrolling came to rest at `place`, with bookmark `marked` in view:
/// where a bookmark added now goes, and the ribbon.
pub fn placed(app: &App, place: Place, marked: Option<usize>) {
    READING.with(|r| {
        let mut r = r.borrow_mut();
        r.place = Some(place);
        r.marked = marked;
    });
    app.set_reader_bookmarked(marked.is_some());
}

/// A page arrived: where it is, and what the panels say about it.
pub fn page_arrived(app: &App, event: &PageEvent) {
    let lang = with_state(|s| s.lang).unwrap_or(Lang::En);
    let (contents, parts, times, jump_gone) = READING.with(|r| {
        let mut r = r.borrow_mut();
        if let Some(contents) = &event.contents {
            r.contents = contents.clone();
        }
        let parts = event.parts.clone().map(|parts| {
            r.parts = parts;
            let mut starts: Vec<f32> =
                r.parts.iter().map(|(start, _)| *start).filter(|s| *s > 0.001).collect();
            starts.dedup();
            starts
        });
        r.pace.turned(event.forward, event.amounts.here);
        let times = time_left(lang, &r.pace, &event.amounts);
        // The way back shows a while after a jump, then steps aside; the
        // places stay, for the back key.
        let mut jump_gone = false;
        if event.forward.is_some() && !r.history.is_empty() {
            r.turns_since_jump += 1;
            if r.turns_since_jump == 8 {
                jump_gone = true;
            }
        }
        r.document = event.location.0.saturating_sub(1);
        r.place = event.place.clone();
        r.progress = event.progress;
        r.chapter = event.chapter.clone();
        r.marked = event.marked;
        // The entry being read: the last one of the document, or before it.
        let current = r.contents.iter().rposition(|c| c.document <= r.document);
        let contents = r
            .contents
            .iter()
            .enumerate()
            .map(|(i, c)| ContentsEntry {
                label: c.label.as_str().into(),
                depth: c.depth.min(8) as i32,
                current: Some(i) == current,
            })
            .collect::<Vec<_>>();
        (contents, parts, times, jump_gone)
    });
    if let Some(parts) = parts {
        app.set_reader_parts(ModelRc::new(VecModel::from(parts)));
    }
    if jump_gone {
        app.set_reader_jump_shown(false);
    }
    app.set_reader_time_chapter(times.0.into());
    app.set_reader_time_book(times.1.into());
    app.set_reader_links(event.links);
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

pub fn go_to_bookmark(app: &App, index: usize) {
    let place = READING.with(|r| r.borrow().marks().get(index).map(|b| b.place.clone()));
    if let Some(place) = place {
        jump(app, Target::Place(place));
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

pub fn go_to_contents(app: &App, index: usize) {
    let entry = READING.with(|r| r.borrow().contents.get(index).cloned());
    if let Some(entry) = entry {
        jump(app, Target::Document { document: entry.document, fragment: entry.fragment });
    }
}

pub fn seek(app: &App, progress: f32) {
    jump(app, Target::Progress(progress));
}

/// Goes elsewhere in the book, and keeps the way back to here.
pub(crate) fn jump(app: &App, target: Target) {
    let kept = READING.with(|r| {
        let mut r = r.borrow_mut();
        let here = r.place.clone()?;
        // Jumps one after another, without reading in between, keep only
        // the place the reader was reading.
        if (r.history.is_empty() || r.turns_since_jump > 0) && r.history.last() != Some(&here) {
            r.history.push(here);
            if r.history.len() > 50 {
                r.history.remove(0);
            }
        }
        r.turns_since_jump = 0;
        Some(r.history.len())
    });
    if let Some(count) = kept {
        show_way_back(app, count);
    }
    go(target);
}

fn show_way_back(app: &App, count: usize) {
    let spanish = with_state(|s| s.lang).unwrap_or(Lang::En).is_spanish();
    let label = match (count, spanish) {
        (0, _) => {
            app.set_reader_jump_shown(false);
            return;
        }
        (1, true) => "Volver a donde estabas".to_string(),
        (1, false) => "Back to where you were".to_string(),
        (n, true) => format!("Volver ({n} lugares)"),
        (n, false) => format!("Back ({n} places)"),
    };
    app.set_reader_jump_label(label.into());
    app.set_reader_jump_shown(true);
}

/// The open book's key, and the part and share of the book on screen.
pub(crate) fn here() -> Option<(String, String, f32)> {
    READING.with(|r| {
        let r = r.borrow();
        Some((r.key.clone()?, r.chapter.clone(), r.progress))
    })
}

/// The name of document `document`'s part, from the contents.
pub(crate) fn chapter_of(document: usize) -> String {
    READING.with(|r| r.borrow().chapter_of(document))
}

/// Back to where the reader was before the last jump; again, to the jump
/// before.
pub fn jump_back(app: &App) {
    let (place, left) = READING.with(|r| {
        let mut r = r.borrow_mut();
        r.turns_since_jump = 0;
        (r.history.pop(), r.history.len())
    });
    show_way_back(app, left);
    if let Some(place) = place {
        go(Target::Place(place));
    }
}

/// What a tap on the page found: a link to follow, a note to show, or
/// nothing, and then the tap does what a tap there does.
pub fn tapped(app: &App, x: f32, y: f32, side: i32) {
    let (reply, answer) = channel();
    with_state(|s| s.pages.send(PageCommand::Tap { x, y, reply }));
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let tapped = match answer.recv().unwrap_or(Tapped::Nothing) {
            // The sentence read aloud is marked, but is no highlight.
            Tapped::Mark(crate::listen::MARK_ID) => Tapped::Nothing,
            tapped => tapped,
        };
        let _ = weak.upgrade_in_event_loop(move |app| match tapped {
            // The middle shows the tools; the sides turn pages, or with 2,
            // where the reader turned their taps off, do nothing.
            Tapped::Nothing => match side {
                // While the book's narration reads, a tap on its text goes
                // on from there.
                0 if crate::narration::tapped(&app, x, y) => {}
                0 => app.set_reader_chrome(!app.get_reader_chrome()),
                -1 | 1 => {
                    app.set_reader_chrome(false);
                    app.invoke_turn_page(side);
                }
                _ => {}
            },
            Tapped::Place { document, fragment } => jump(&app, Target::Document { document, fragment }),
            Tapped::Note { text, document, fragment } => {
                READING.with(|r| r.borrow_mut().note = Some((document, fragment)));
                app.set_reader_note(text.into());
                app.set_reader_note_shown(true);
            }
            Tapped::Web(url) => crate::open_link(&url),
            Tapped::Mark(id) => crate::marks::tapped(&app, id, x, y, side),
            Tapped::Image(path) => crate::marks::show_image(&app, &path),
        });
    });
}

/// From an open note to where it is in the book.
pub fn go_to_note(app: &App) {
    let note = READING.with(|r| r.borrow_mut().note.take());
    if let Some((document, fragment)) = note {
        jump(app, Target::Document { document, fragment });
    }
}

/// The name of the part at `progress`, for the progress line.
pub fn part_at(progress: f32) -> String {
    READING
        .with(|r| {
            r.borrow()
                .parts
                .iter()
                .rev()
                .find(|(start, _)| *start <= progress + 0.0005)
                .map(|(_, name)| name.clone())
        })
        .unwrap_or_default()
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
    let finder = app.global::<Finder>();
    let options = SearchOptions { exact: finder.get_exact(), whole_word: finder.get_whole_word() };
    let (reply, answer) = channel();
    with_state(|s| s.pages.send(PageCommand::Search { query: query.clone(), options, reply }));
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
                r.options = options;
                entries
            });
            app.set_reader_hits(ModelRc::new(VecModel::from(entries)));
            app.set_reader_searched(query.as_str().into());
            app.set_reader_searching(false);
        });
    });
}

pub fn go_to_hit(app: &App, index: usize) {
    let target = READING.with(|r| {
        let r = r.borrow();
        let hit = r.hits.get(index)?;
        Some(Target::Hit {
            document: hit.document,
            occurrence: hit.occurrence,
            query: r.query.clone(),
            options: r.options,
        })
    });
    if let Some(target) = target {
        jump(app, target);
    }
}

/// Connects the reader's tools.
pub fn connect(app: &App) {
    let weak = app.as_weak();
    app.on_reader_seek(move |progress| {
        if let Some(app) = weak.upgrade() {
            seek(&app, progress);
        }
    });
    let weak = app.as_weak();
    app.on_reader_go_to_contents(move |index| {
        if let Some(app) = weak.upgrade() {
            go_to_contents(&app, index.max(0) as usize);
        }
    });
    let weak = app.as_weak();
    app.on_reader_go_to_bookmark(move |index| {
        if let Some(app) = weak.upgrade() {
            go_to_bookmark(&app, index.max(0) as usize);
        }
    });
    let weak = app.as_weak();
    app.on_reader_tapped(move |x, y, side| {
        if let Some(app) = weak.upgrade() {
            tapped(&app, x, y, side);
        }
    });
    let weak = app.as_weak();
    app.on_reader_go_to_note(move || {
        if let Some(app) = weak.upgrade() {
            go_to_note(&app);
        }
    });
    let weak = app.as_weak();
    app.on_reader_jump_back(move || {
        if let Some(app) = weak.upgrade() {
            jump_back(&app);
        }
    });
    app.on_reader_part_at(|progress| part_at(progress).into());
    let weak = app.as_weak();
    app.on_toggle_full_screen(move || {
        if let Some(app) = weak.upgrade() {
            let window = app.window();
            let on = !window.is_fullscreen();
            window.set_fullscreen(on);
            crate::tools::full_screen_toggled(&app, on);
        }
    });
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
    let weak = app.as_weak();
    app.on_reader_go_to_hit(move |index| {
        if let Some(app) = weak.upgrade() {
            go_to_hit(&app, index.max(0) as usize);
        }
    });
}
