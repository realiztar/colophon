//! Home: the book to continue, the others started, and the week's reading.
//!
//! The app keeps a small journal of its own in the cache folder: minutes
//! read per day, how far each book of the corpus is and where it was
//! left (a CFI, so it survives new typography), and the last one read.
//! It never leaves the device. Time counts while the reader is open and
//! pages turn; a pause longer than `IDLE` counts as `IDLE`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, Timelike};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use colophon_spike_ui::pages::Place;

use crate::ui::{App, BookItem, HomePage, ShelfCard};
use crate::{pixel_buffer, with_state};

/// Longer without turning a page is reading no more.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// Books in each of Home's rows.
const OTHERS: usize = 12;
/// Covers on a collection's card.
const SHELF_COVERS: usize = 3;
/// From here on, a book counts as read: the last page is rarely 100 %.
pub const FINISHED: f32 = 0.99;

#[derive(Default)]
struct Journal {
    path: PathBuf,
    /// Seconds read each day.
    days: BTreeMap<NaiveDate, u64>,
    /// How far each book is, by its key.
    progress: BTreeMap<String, f32>,
    /// When each book's progress last changed, in seconds since 1970: the
    /// newer of this device's and Connect's wins.
    stamps: BTreeMap<String, i64>,
    last: Option<String>,
    /// Where each book was left: a document and a CFI inside it.
    places: BTreeMap<String, Place>,
    /// The page on screen now, while the reader is open.
    place: Option<Place>,
    /// While the reader is open: since when time counts.
    mark: Option<Instant>,
    #[cfg(target_os = "android")]
    paused: bool,
    /// The book the hero's color was taken from.
    seed_of: Option<usize>,
    /// Where the hero book is: its key, the document, that chapter's name,
    /// and the book's letters.
    hero_place: Option<(String, Option<usize>, String, u64)>,
}

thread_local! {
    static JOURNAL: RefCell<Journal> = RefCell::new(Journal::default());
}

impl Journal {
    fn read(path: PathBuf) -> Self {
        let mut journal = Journal { path, ..Journal::default() };
        let Ok(text) = std::fs::read_to_string(&journal.path) else { return journal };
        for line in text.lines() {
            let mut words = line.split_whitespace();
            match (words.next(), words.next(), words.next()) {
                (Some("day"), Some(day), Some(seconds)) => {
                    if let (Ok(day), Ok(seconds)) = (day.parse(), seconds.parse()) {
                        journal.days.insert(day, seconds);
                    }
                }
                (Some("progress"), Some(book), Some(progress)) => {
                    if let Ok(progress) = progress.parse::<f32>() {
                        journal.progress.insert(book.to_string(), progress.clamp(0.0, 1.0));
                    }
                }
                (Some("stamp"), Some(book), Some(at)) => {
                    if let Ok(at) = at.parse::<i64>() {
                        journal.stamps.insert(book.to_string(), at);
                    }
                }
                (Some("last"), Some(book), None) => journal.last = Some(book.to_string()),
                (Some("place"), Some(book), Some(document)) => {
                    // The CFI is the rest of the line: its text assertions
                    // may hold spaces.
                    let cfi = line.splitn(4, ' ').nth(3).unwrap_or_default().trim();
                    if let Ok(document) = document.parse()
                        && !cfi.is_empty()
                    {
                        journal.places.insert(book.to_string(), Place { document, cfi: cfi.to_string() });
                    }
                }
                _ => {}
            }
        }
        journal
    }

    fn write(&self) {
        let mut text =
            String::from("# Colophon's reading journal: minutes per day and where each book is.\n");
        for (day, seconds) in &self.days {
            text.push_str(&format!("day {day} {seconds}\n"));
        }
        for (book, progress) in &self.progress {
            text.push_str(&format!("progress {book} {progress:.4}\n"));
        }
        for (book, at) in &self.stamps {
            text.push_str(&format!("stamp {book} {at}\n"));
        }
        for (book, place) in &self.places {
            text.push_str(&format!("place {book} {} {}\n", place.document, place.cfi));
        }
        if let Some(last) = &self.last {
            text.push_str(&format!("last {last}\n"));
        }
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&self.path, text) {
            log::warn!("journal: {e}");
        }
    }

    /// Adds the time since the mark to today, and moves the mark.
    fn count(&mut self) {
        let Some(mark) = self.mark else { return };
        let now = Instant::now();
        let seconds = now.duration_since(mark).min(IDLE).as_secs();
        *self.days.entry(Local::now().date_naive()).or_default() += seconds;
        self.mark = Some(now);
    }

    fn minutes(&self, day: NaiveDate) -> u64 {
        self.days.get(&day).copied().unwrap_or(0) / 60
    }
}

/// Reads the journal in `dir`.
pub fn load(dir: &Path) {
    let journal = Journal::read(dir.join("reading-journal.txt"));
    JOURNAL.with(|j| *j.borrow_mut() = journal);
}

/// How far the book with `key` is, from the journal.
pub fn progress(key: &str) -> Option<f32> {
    JOURNAL.with(|j| j.borrow().progress.get(key).copied())
}

/// Forgets the book with `key`: it left the library.
pub fn forget(key: &str) {
    JOURNAL.with(|j| {
        let mut j = j.borrow_mut();
        j.progress.remove(key);
        j.stamps.remove(key);
        j.places.remove(key);
        if j.last.as_deref() == Some(key) {
            j.last = None;
        }
        j.seed_of = None;
        j.write();
    });
}

/// The book read last, by its key.
pub fn last() -> Option<String> {
    JOURNAL.with(|j| j.borrow().last.clone())
}

/// The reader starts the book with `key` again: back at the first page,
/// and newer than any other device's progress, so Connect doesn't bring
/// the old one back.
pub fn reset(key: &str) {
    JOURNAL.with(|j| {
        let mut j = j.borrow_mut();
        j.progress.insert(key.to_string(), 0.0);
        j.stamps.insert(key.to_string(), chrono::Utc::now().timestamp());
        j.places.remove(key);
        if j.last.as_deref() == Some(key) {
            j.last = None;
        }
        j.seed_of = None;
        j.write();
    });
}

/// The book with `key` reads from another file: the old file's place in it
/// doesn't fit; its progress stays.
// Files are replaced and exported on the desktop alone.
#[cfg(not(target_os = "android"))]
pub fn forget_place(key: &str) {
    JOURNAL.with(|j| {
        let mut j = j.borrow_mut();
        if j.places.remove(key).is_some() {
            j.write();
        }
    });
}

/// Where the book with `key` was left, to open it there.
pub fn place(key: &str) -> Option<Place> {
    JOURNAL.with(|j| j.borrow().places.get(key).cloned())
}

/// The reader opened the book with `key`: for the reader's own reading,
/// or a group's (time counts, the book's place stays).
pub fn started(key: &str, personal: bool) {
    JOURNAL.with(|j| {
        let mut j = j.borrow_mut();
        if personal {
            j.last = Some(key.to_string());
        }
        j.place = None;
        j.mark = Some(Instant::now());
    });
}

/// Scrolling came to rest at `place`: the book opens there again.
pub fn placed(place: Place) {
    JOURNAL.with(|j| j.borrow_mut().place = Some(place));
}

/// A page is on screen: the reading goes on, from there.
pub fn turned(place: Option<Place>) {
    JOURNAL.with(|j| {
        let mut j = j.borrow_mut();
        j.count();
        if place.is_some() {
            j.place = place;
        }
    });
}

#[cfg(target_os = "android")]
pub fn pause(key: Option<&str>, progress: f32) {
    JOURNAL.with(|journal| {
        let mut j = journal.borrow_mut();
        j.count();
        j.paused |= j.mark.is_some();
        j.mark = None;
        if let Some(key) = key.filter(|k| j.last.as_deref() == Some(*k))
            && progress > 0.0
        {
            if j.progress.get(key) != Some(&progress) {
                j.progress.insert(key.to_string(), progress.clamp(0.0, 1.0));
                j.stamps.insert(key.to_string(), chrono::Utc::now().timestamp());
            }
            if let Some(place) = j.place.clone() {
                j.places.insert(key.to_string(), place);
            }
        }
        j.write();
    });
}

#[cfg(target_os = "android")]
pub fn resume() {
    JOURNAL.with(|journal| {
        let mut j = journal.borrow_mut();
        if std::mem::take(&mut j.paused) {
            j.mark = Some(Instant::now());
        }
    });
}

/// The reader closed `book` (its place in the library, and its key) at
/// `progress`. A group's reading counts the time and leaves the book's own
/// progress and place alone.
pub fn stopped(app: &App, book: usize, key: &str, progress: Option<f32>, personal: bool) {
    let progress = progress.filter(|_| personal);
    JOURNAL.with(|j| {
        let mut j = j.borrow_mut();
        j.count();
        j.mark = None;
        if let Some(progress) = progress {
            let progress = progress.clamp(0.0, 1.0);
            if j.progress.get(key) != Some(&progress) {
                j.stamps.insert(key.to_string(), chrono::Utc::now().timestamp());
            }
            j.progress.insert(key.to_string(), progress);
        }
        let place = j.place.take();
        if let Some(place) = place.filter(|_| personal) {
            j.places.insert(key.to_string(), place);
        }
        j.write();
    });
    if let Some(progress) = progress
        && let Some(model) = with_state(|s| s.model.clone())
        && let Some(mut item) = model.row_data(book)
    {
        item.progress = progress;
        model.set_row_data(book, item);
    }
    refresh(app);
    crate::series::stopped(app, key);
}

/// How far the book with `key` is, and since when (0: before Connect).
pub fn progress_stamped(key: &str) -> Option<(f32, i64)> {
    JOURNAL.with(|j| {
        let j = j.borrow();
        j.progress.get(key).map(|p| (*p, j.stamps.get(key).copied().unwrap_or(0)))
    })
}

/// Another device read further, later: its progress replaces this one's,
/// and the saved place goes, so the book opens there.
pub fn adopt(key: &str, progress: f32, at: i64) {
    JOURNAL.with(|j| {
        let mut j = j.borrow_mut();
        j.progress.insert(key.to_string(), progress.clamp(0.0, 1.0));
        j.stamps.insert(key.to_string(), at);
        j.places.remove(key);
        j.write();
    });
}

/// Seconds read each day.
pub fn days() -> Vec<(NaiveDate, u64)> {
    JOURNAL.with(|j| j.borrow().days.iter().map(|(d, s)| (*d, *s)).collect())
}

/// Days read on other devices: each day keeps the most.
pub fn merge_days(days: &[(NaiveDate, u64)]) {
    JOURNAL.with(|j| {
        let mut j = j.borrow_mut();
        let mut changed = false;
        for (day, seconds) in days {
            let mine = j.days.entry(*day).or_default();
            if *seconds > *mine {
                *mine = *seconds;
                changed = true;
            }
        }
        if changed {
            j.write();
        }
    });
}

/// Everything Home shows, from the library and the journal.
pub fn refresh(app: &App) {
    let Some((model, spanish, thumbnails, keys)) = with_state(|s| {
        let keys: Vec<String> = s.books.iter().map(|b| b.key.clone()).collect();
        (s.model.clone(), s.lang.is_spanish(), s.thumbnails.clone(), keys)
    }) else {
        return;
    };
    let books: Vec<BookItem> = model.iter().collect();
    let last = JOURNAL.with(|j| j.borrow().last.clone()).and_then(|key| keys.iter().position(|k| *k == key));

    // The one to continue: the last read, else a book of the corpus
    // already started, else the first of the corpus.
    let hero = last
        .filter(|&b| books.get(b).is_some_and(|b| b.real))
        .or_else(|| books.iter().position(|b| b.real && b.progress > 0.0 && b.progress < 1.0))
        .or_else(|| books.iter().position(|b| b.real));
    let stamp = |i: usize| progress_stamped(&keys[i]).map_or(0, |(_, at)| at);
    let mut others: Vec<usize> = books
        .iter()
        .enumerate()
        .filter(|&(i, b)| Some(i) != hero && b.progress > 0.0 && b.progress < FINISHED)
        .map(|(i, _)| i)
        .collect();
    // The corpus first: those open in the reader; the last read first.
    others.sort_by_key(|&i| (!books[i].real, std::cmp::Reverse(stamp(i))));
    others.truncate(OTHERS);

    // The rows under it: what came in last, the collections, the
    // favorites and the finished.
    let id_of: std::collections::HashMap<&str, usize> =
        keys.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
    let (favorite_keys, collections) = crate::curate::home_lists();
    let recent: Vec<usize> =
        (0..books.len()).rev().filter(|&i| Some(i) != hero && books[i].real).take(OTHERS).collect();
    let mut favorites: Vec<usize> =
        favorite_keys.iter().filter_map(|k| id_of.get(k.as_str()).copied()).collect();
    favorites.sort_unstable_by(|a, b| b.cmp(a));
    favorites.truncate(OTHERS);
    let mut finished: Vec<usize> = (0..books.len()).filter(|&i| books[i].progress >= FINISHED).collect();
    finished.sort_by_key(|&i| std::cmp::Reverse(stamp(i)));
    finished.truncate(OTHERS);
    let shelves: Vec<(usize, String, Vec<usize>)> = collections
        .into_iter()
        .enumerate()
        .map(|(index, (name, keys))| {
            (index, name, keys.iter().filter_map(|k| id_of.get(k.as_str()).copied()).collect::<Vec<_>>())
        })
        .collect();

    let started = books.iter().filter(|b| b.progress > 0.0 && b.progress < FINISHED).count();
    app.set_books_started(started as i32);
    app.set_books_finished(books.iter().filter(|b| b.progress >= FINISHED).count() as i32);
    app.set_library_count(books.len().to_string().into());
    app.set_greeting(greeting(spanish, Local::now().hour(), app.get_name().trim()).into());
    app.set_summary(summary(spanish, started).into());

    let pick = |i: usize| books[i].clone();
    app.set_home_has_hero(hero.is_some());
    if let Some(hero) = hero {
        app.set_home_hero(pick(hero));
    }
    app.set_home_others(ModelRc::new(VecModel::from(others.iter().map(|&i| pick(i)).collect::<Vec<_>>())));
    let row = |ids: &[usize]| ModelRc::new(VecModel::from(ids.iter().map(|&i| pick(i)).collect::<Vec<_>>()));
    let page = app.global::<HomePage>();
    page.set_date(date_text(spanish).into());
    page.set_library_total(books.len() as i32);
    page.set_recent(row(&recent));
    page.set_favorites(row(&favorites));
    page.set_finished(row(&finished));
    page.set_shelves(ModelRc::new(VecModel::from(
        shelves
            .iter()
            .map(|(index, name, ids)| ShelfCard {
                index: *index as i32,
                name: name.as_str().into(),
                count: ids.len() as i32,
                covers: row(&ids[..ids.len().min(SHELF_COVERS)]),
            })
            .collect::<Vec<_>>(),
    )));
    if let Some(h) = hero {
        hero_place(app, h, &keys[h], books[h].progress, spanish);
    }
    app.set_reading_now(ModelRc::new(VecModel::from(
        // Only books opened in the reader.
        hero.into_iter()
            .chain(others.iter().copied().take(3))
            .filter(|&i| books[i].progress > 0.0 || Some(i) == last)
            .map(pick)
            .collect::<Vec<_>>(),
    )));
    week(app, spanish);

    // Home holds its own covers: the grid lets go of those far from view.
    let mut wanted: Vec<usize> = hero
        .into_iter()
        .chain(others.iter().copied())
        .chain(recent.iter().copied())
        .chain(favorites.iter().copied())
        .chain(finished.iter().copied())
        .chain(shelves.iter().flat_map(|(_, _, ids)| ids.iter().take(SHELF_COVERS).copied()))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    let missing: Vec<usize> = wanted.iter().copied().filter(|&i| !books[i].has_cover).collect();
    let seed_for = hero.filter(|&h| JOURNAL.with(|j| j.borrow().seed_of) != Some(h));
    if missing.is_empty() && seed_for.is_none() {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let mut covers = Vec::new();
        let mut seed = None;
        for &i in &missing {
            if let Ok(pixels) = thumbnails.decode(i) {
                if Some(i) == seed_for {
                    seed = Some((seed_color(&pixels), backdrop(&pixels)));
                }
                covers.push((i, pixel_buffer(&pixels)));
            }
        }
        if let Some(h) = seed_for
            && seed.is_none()
            && let Ok(pixels) = thumbnails.decode(h)
        {
            seed = Some((seed_color(&pixels), backdrop(&pixels)));
        }
        let _ = weak.upgrade_in_event_loop(move |app| {
            if let Some(model) = with_state(|s| s.model.clone()) {
                for (i, buffer) in covers {
                    if let Some(mut item) = model.row_data(i)
                        && !item.has_cover
                    {
                        item.cover = Image::from_rgba8_premultiplied(buffer);
                        item.has_cover = true;
                        model.set_row_data(i, item);
                    }
                }
            }
            if let (Some(h), Some((seed, backdrop))) = (seed_for, seed) {
                JOURNAL.with(|j| j.borrow_mut().seed_of = Some(h));
                app.set_hero_seed(seed);
                let page = app.global::<HomePage>();
                page.set_backdrop(Image::from_rgba8(backdrop));
                page.set_has_backdrop(true);
            }
            // Again, now with the covers in the library's model.
            refresh_pinned(&app);
        });
    });
}

/// Home's books again from the model, without decoding anything.
fn refresh_pinned(app: &App) {
    let Some(model) = with_state(|s| s.model.clone()) else { return };
    let update = |item: BookItem| model.row_data(item.id as usize).unwrap_or(item);
    if app.get_home_has_hero() {
        app.set_home_hero(update(app.get_home_hero()));
    }
    let others: Vec<BookItem> = app.get_home_others().iter().map(update).collect();
    app.set_home_others(ModelRc::new(VecModel::from(others)));
    let now: Vec<BookItem> = app.get_reading_now().iter().map(update).collect();
    app.set_reading_now(ModelRc::new(VecModel::from(now)));
    let page = app.global::<HomePage>();
    let again =
        |row: ModelRc<BookItem>| ModelRc::new(VecModel::from(row.iter().map(update).collect::<Vec<_>>()));
    page.set_recent(again(page.get_recent()));
    page.set_favorites(again(page.get_favorites()));
    page.set_finished(again(page.get_finished()));
    let shelves: Vec<ShelfCard> = page
        .get_shelves()
        .iter()
        .map(|card| ShelfCard { covers: again(card.covers.clone()), ..card })
        .collect();
    page.set_shelves(ModelRc::new(VecModel::from(shelves)));
}

/// The cover, a few pixels across: drawn large, the colors blur.
fn backdrop(pixels: &colophon_spike_ui::covers::Pixels) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    const W: u32 = 6;
    const H: u32 = 9;
    let mut out = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(W, H);
    let (sw, sh) = (pixels.width.max(1), pixels.height.max(1));
    let bytes = out.make_mut_bytes();
    for y in 0..H {
        for x in 0..W {
            let (x0, x1) = (x * sw / W, ((x + 1) * sw / W).max(x * sw / W + 1).min(sw));
            let (y0, y1) = (y * sh / H, ((y + 1) * sh / H).max(y * sh / H + 1).min(sh));
            let mut sum = [0u64; 3];
            let mut n = 0u64;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let at = ((sy * sw + sx) * 4) as usize;
                    if let Some(p) = pixels.rgba.get(at..at + 3) {
                        sum[0] += u64::from(p[0]);
                        sum[1] += u64::from(p[1]);
                        sum[2] += u64::from(p[2]);
                        n += 1;
                    }
                }
            }
            let at = ((y * W + x) * 4) as usize;
            for c in 0..3 {
                bytes[at + c] = (sum[c] / n.max(1)) as u8;
            }
            bytes[at + 3] = 255;
        }
    }
    out
}

/// "Sunday, 13 December" / "domingo 13 de diciembre".
fn date_text(spanish: bool) -> String {
    let today = Local::now().date_naive();
    let weekday = today.weekday().num_days_from_monday() as usize;
    let month = today.month0() as usize;
    if spanish {
        const DAYS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
        const MONTHS: [&str; 12] = [
            "enero",
            "febrero",
            "marzo",
            "abril",
            "mayo",
            "junio",
            "julio",
            "agosto",
            "septiembre",
            "octubre",
            "noviembre",
            "diciembre",
        ];
        let day = DAYS[weekday];
        let mut first = day.chars();
        let day = first.next().map(|c| c.to_uppercase().chain(first).collect::<String>()).unwrap_or_default();
        format!("{day} {} de {}", today.day(), MONTHS[month])
    } else {
        const DAYS: [&str; 7] =
            ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        format!("{}, {} {}", DAYS[weekday], today.day(), MONTHS[month])
    }
}

/// The chapter the hero book was left in, and how long is left of it: its
/// EPUB is read once for each place, on another thread.
fn hero_place(app: &App, id: usize, key: &str, progress: f32, spanish: bool) {
    let document = JOURNAL.with(|j| j.borrow().places.get(key).map(|p| p.document));
    let known = JOURNAL.with(|j| {
        j.borrow()
            .hero_place
            .as_ref()
            .filter(|(k, d, _, _)| k == key && *d == document)
            .map(|(_, _, chapter, letters)| (chapter.clone(), *letters))
    });
    let hero_key = key.to_string();
    let show = move |app: &App, chapter: &str, letters: u64| {
        let page = app.global::<HomePage>();
        page.set_chapter(chapter.into());
        page.set_left(crate::bookpage::time_text(letters, progress, spanish).into());
        page.set_last_read(crate::bookpage::last_read(&hero_key, progress, spanish).into());
    };
    if let Some((chapter, letters)) = known {
        show(app, &chapter, letters);
        return;
    }
    show(app, "", 0);
    let Some(path) = with_state(|s| s.books.get(id).and_then(|b| b.epub().map(Path::to_path_buf))).flatten()
    else {
        return;
    };
    let key = key.to_string();
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Ok(book) = colophon_epub::Book::open(&path) else { return };
        let letters: u64 = (0..book.spine().len())
            .filter_map(|i| book.document(i).ok())
            .map(|html| crate::bookpage::letters(&html))
            .sum();
        let chapter = document.and_then(|d| chapter_at(book.toc(), d)).unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |app| {
            JOURNAL.with(|j| {
                j.borrow_mut().hero_place = Some((key.clone(), document, chapter.clone(), letters))
            });
            // Still the hero?
            if app.get_home_has_hero() && app.get_home_hero().id as usize == id {
                show(&app, &chapter, letters);
            }
        });
    });
}

/// The name of the last entry of the contents that starts at or before
/// document `document`; a short one ("III") with its parent's name.
fn chapter_at(toc: &[colophon_epub::TocEntry], document: usize) -> Option<String> {
    fn walk(
        entries: &[colophon_epub::TocEntry],
        document: usize,
        path: &mut Vec<String>,
        best: &mut Option<(usize, Vec<String>)>,
    ) {
        for e in entries {
            path.push(e.label.trim().to_string());
            if let Some(at) = e.spine_index
                && at <= document
                && best.as_ref().is_none_or(|(b, _)| at >= *b)
            {
                *best = Some((at, path.clone()));
            }
            walk(&e.children, document, path, best);
            path.pop();
        }
    }
    let mut best = None;
    walk(toc, document, &mut Vec::new(), &mut best);
    let (_, path) = best?;
    let last = path.last().filter(|l| !l.is_empty())?;
    match path.len() {
        2.. if last.chars().count() <= 6 => Some(format!("{} · {last}", path[path.len() - 2])),
        _ => Some(last.clone()),
    }
}

/// The cover's main color, a little calmer.
fn seed_color(pixels: &colophon_spike_ui::covers::Pixels) -> slint::Color {
    use colophon_spike_ui::theme;
    let seed = theme::seed_from_image(&pixels.rgba, pixels.width as usize, pixels.height as usize)
        .unwrap_or(theme::DEFAULT_SEED);
    let c = theme::Scheme::from_seed(seed, theme::Mode::Dark).primary_container;
    slint::Color::from_rgb_u8(c.r, c.g, c.b)
}

/// This week, Monday first, against the last one, and the streak.
fn week(app: &App, spanish: bool) {
    let today = Local::now().date_naive();
    let monday = today - chrono::Days::new(u64::from(today.weekday().num_days_from_monday()));
    let (minutes, this_week, last_week, streak) = JOURNAL.with(|j| {
        let j = j.borrow();
        let minutes: Vec<i32> = (0..7).map(|d| j.minutes(monday + chrono::Days::new(d)) as i32).collect();
        let this_week: u64 = (0..=today.weekday().num_days_from_monday())
            .map(|d| j.minutes(monday + chrono::Days::new(u64::from(d))))
            .sum();
        let last_week: u64 = (1..=7).map(|d| j.minutes(monday - chrono::Days::new(d))).sum();
        // Days in a row with a minute or more, up to today; today may
        // still be to come.
        let mut day = if j.minutes(today) > 0 { today } else { today - chrono::Days::new(1) };
        let mut streak = 0;
        while j.minutes(day) > 0 {
            streak += 1;
            day = day - chrono::Days::new(1);
        }
        (minutes, this_week, last_week, streak)
    });
    #[cfg(target_os = "android")]
    if !app.get_test_library() {
        let label = if spanish { "Esta semana" } else { "This week" };
        colophon_spike_ui::android_bridge::reading_week(
            &today.to_string(),
            &format!("{label} · {}", duration_text(this_week)),
            &streak_text(spanish, streak),
            if spanish { "Abrir biblioteca" } else { "Open library" },
        );
    }
    app.set_week(ModelRc::new(VecModel::from(minutes)));
    app.set_today(today.weekday().num_days_from_monday() as i32);
    let letters: [&str; 7] =
        if spanish { ["L", "M", "M", "J", "V", "S", "D"] } else { ["M", "T", "W", "T", "F", "S", "S"] };
    app.set_day_letters(ModelRc::new(VecModel::from(
        letters.iter().map(|&l| slint::SharedString::from(l)).collect::<Vec<_>>(),
    )));
    app.set_week_note(week_note(spanish, this_week, last_week).into());
    app.set_streak(streak);
    app.set_streak_text(streak_text(spanish, streak).into());
}

fn greeting(spanish: bool, hour: u32, name: &str) -> String {
    let part = match (spanish, hour) {
        (true, 5..=11) => "Buenos días",
        (true, 12..=19) => "Buenas tardes",
        (true, _) => "Buenas noches",
        (false, 5..=11) => "Good morning",
        (false, 12..=17) => "Good afternoon",
        (false, _) => "Good evening",
    };
    if name.is_empty() { part.to_string() } else { format!("{part}, {name}") }
}

fn summary(spanish: bool, started: usize) -> String {
    match (spanish, started) {
        (true, 0) => "Todavía no empezaste ningún libro.".into(),
        (true, 1) => "Tenés un libro empezado.".into(),
        (true, n) => format!("Tenés {n} libros empezados."),
        (false, 0) => "You have not started a book yet.".into(),
        (false, 1) => "You have one book in progress.".into(),
        (false, n) => format!("You have {n} books in progress."),
    }
}

pub(crate) fn duration_text(minutes: u64) -> String {
    if minutes >= 60 { format!("{} h {} min", minutes / 60, minutes % 60) } else { format!("{minutes} min") }
}

pub(crate) fn week_note(spanish: bool, this_week: u64, last_week: u64) -> String {
    let diff = duration_text(this_week.abs_diff(last_week));
    match (spanish, this_week.cmp(&last_week)) {
        (true, _) if this_week == 0 && last_week == 0 => "Leé un rato y aparece acá.".into(),
        (true, std::cmp::Ordering::Greater) => format!("{diff} más que la semana pasada"),
        (true, std::cmp::Ordering::Less) => format!("{diff} menos que la semana pasada"),
        (true, std::cmp::Ordering::Equal) => "Lo mismo que la semana pasada".into(),
        (false, _) if this_week == 0 && last_week == 0 => "Read a little and it shows up here.".into(),
        (false, std::cmp::Ordering::Greater) => format!("{diff} more than last week"),
        (false, std::cmp::Ordering::Less) => format!("{diff} less than last week"),
        (false, std::cmp::Ordering::Equal) => "The same as last week".into(),
    }
}

pub(crate) fn streak_text(spanish: bool, streak: i32) -> String {
    match (spanish, streak) {
        (true, 0) => "Empezá una racha hoy".into(),
        (true, 1) => "Racha: 1 día".into(),
        (true, n) => format!("Racha: {n} días"),
        (false, 0) => "Start a streak today".into(),
        (false, 1) => "Streak: 1 day".into(),
        (false, n) => format!("Streak: {n} days"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chapter_is_the_last_one_begun() {
        let entry = |label: &str, at: Option<usize>, children: Vec<colophon_epub::TocEntry>| {
            colophon_epub::TocEntry {
                label: label.into(),
                path: None,
                fragment: None,
                spine_index: at,
                children,
            }
        };
        let toc = [
            entry("Cover", Some(0), vec![]),
            entry(
                "A Scandal in Bohemia",
                Some(1),
                vec![
                    entry("I", Some(1), vec![]),
                    entry("II", Some(2), vec![]),
                    entry("III", Some(3), vec![]),
                ],
            ),
            entry("The Red-Headed League", Some(5), vec![]),
        ];
        // A short name says which part it is of.
        assert_eq!(chapter_at(&toc, 4).as_deref(), Some("A Scandal in Bohemia · III"));
        assert_eq!(chapter_at(&toc, 6).as_deref(), Some("The Red-Headed League"));
        assert_eq!(chapter_at(&toc, 0).as_deref(), Some("Cover"));
        assert_eq!(chapter_at(&[], 3), None);
    }

    #[test]
    fn journal_round_trip() {
        let dir = std::env::temp_dir().join(format!("colophon-journal-{}", std::process::id()));
        let path = dir.join("j.txt");
        let mut j = Journal { path: path.clone(), ..Journal::default() };
        j.days.insert(NaiveDate::from_ymd_opt(2026, 12, 13).unwrap(), 1500);
        j.progress.insert("0".into(), 0.38);
        j.last = Some("ab12".into());
        j.places
            .insert("ab12".into(), Place { document: 7, cfi: "epubcfi(/4/2[c1]/10/1:42[a b,c d])".into() });
        j.write();
        let back = Journal::read(path);
        assert_eq!(back.days.values().copied().collect::<Vec<_>>(), [1500]);
        assert!((back.progress["0"] - 0.38).abs() < 1e-4);
        assert_eq!(back.last, Some("ab12".into()));
        assert_eq!(
            back.places["ab12"],
            Place { document: 7, cfi: "epubcfi(/4/2[c1]/10/1:42[a b,c d])".into() }
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn texts() {
        assert_eq!(greeting(true, 15, "Ana"), "Buenas tardes, Ana");
        assert_eq!(greeting(false, 8, ""), "Good morning");
        assert_eq!(week_note(true, 205, 165), "40 min más que la semana pasada");
        assert_eq!(week_note(true, 0, 70), "1 h 10 min menos que la semana pasada");
        assert_eq!(streak_text(true, 6), "Racha: 6 días");
        assert_eq!(summary(true, 1), "Tenés un libro empezado.");
    }
}
