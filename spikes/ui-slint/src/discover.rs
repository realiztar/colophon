//! Discover: rows of books from Open Library's catalog, a grid with all of
//! a row's books or a search's, and a book's page with where to get it.
//!
//! Nothing is asked of Open Library until the reader opens Discover (or
//! with Discover off in Settings, ever). Answers and covers are kept on
//! disk for a while, so that it opens at once the next time.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use colophon_spike_ui::discover::{self as found, Cache, Filters, Shelf, Taste, Work};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use crate::ui::{App, DiscoverRow, Finds, FoundBook, StoreLink};

/// Books in a row, and in each page of the grid.
const ROW: usize = 16;
const PAGE: usize = 40;
/// Covers are decoded this tall: sharp at twice the size of a card.
const COVER_HEIGHT: u32 = 300;
/// Covers kept decoded; the disk keeps the rest.
const COVERS_KEPT: usize = 220;
/// Rows asked for ahead of the one on screen, so that scrolling finds them
/// there. Their covers wait until they show.
const ROWS_AHEAD: usize = 2;
/// How long an answer is good for: lists change, a book's page hardly.
const LISTS_FRESH: Duration = Duration::from_secs(12 * 3600);
const DETAILS_FRESH: Duration = Duration::from_secs(7 * 24 * 3600);

thread_local! {
    static FOUND: RefCell<Option<Found>> = const { RefCell::new(None) };
}

struct Found {
    cache: Cache,
    spanish: bool,
    filters: Filters,
    rows: Vec<Row>,
    rows_model: Rc<VecModel<DiscoverRow>>,
    list: Option<List>,
    covers: HashMap<String, Image>,
    kept: VecDeque<String>,
    asked: HashSet<String>,
    /// The library's books by title and author, to tell which it has.
    owned: HashMap<String, usize>,
    /// The book whose page is open.
    detail: Option<Work>,
    /// Signed in to Connect: the first row is picked for the reader.
    signed: bool,
    /// Changes when the rows or the grid are made anew, so that answers
    /// to old questions are dropped.
    generation: u64,
    lists: Pool,
    /// Covers from the network, the last asked first: those on screen.
    pictures: Stack,
    /// Covers on the disk already, which should not wait behind those.
    disk: Stack,
}

struct Row {
    shelf: Shelf,
    works: Vec<Work>,
    model: Rc<VecModel<FoundBook>>,
    asked: bool,
    /// It has been on screen: its covers are wanted.
    shown: bool,
}

struct List {
    shelf: Shelf,
    works: Vec<Work>,
    model: Rc<VecModel<FoundBook>>,
    found: Option<usize>,
    loading: bool,
    /// The last page was full: there may be more.
    more: bool,
    generation: u64,
}

/// A few threads that run what they are sent, in order.
struct Pool(Sender<Box<dyn FnOnce() + Send>>);

impl Pool {
    fn new(threads: usize, name: &str) -> Self {
        let (send, receive) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let receive = Arc::new(Mutex::new(receive));
        for i in 0..threads {
            let receive = receive.clone();
            let spawned = std::thread::Builder::new().name(format!("{name}-{i}")).spawn(move || {
                loop {
                    let job = match receive.lock() {
                        Ok(r) => r.recv(),
                        Err(_) => return,
                    };
                    match job {
                        Ok(job) => job(),
                        Err(_) => return,
                    }
                }
            });
            if let Err(e) = spawned {
                log::error!("discover: {e}");
            }
        }
        Self(send)
    }

    fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.0.send(Box::new(job));
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// A few threads that run the last job sent first.
struct Stack(Arc<(Mutex<Vec<Job>>, Condvar)>);

impl Stack {
    fn new(threads: usize, name: &str) -> Self {
        let shared: Arc<(Mutex<Vec<Job>>, Condvar)> = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        for i in 0..threads {
            let shared = shared.clone();
            let spawned = std::thread::Builder::new().name(format!("{name}-{i}")).spawn(move || {
                loop {
                    let (jobs, ready) = &*shared;
                    let job = {
                        let Ok(mut jobs) = jobs.lock() else { return };
                        loop {
                            if let Some(job) = jobs.pop() {
                                break job;
                            }
                            jobs = match ready.wait(jobs) {
                                Ok(jobs) => jobs,
                                Err(_) => return,
                            };
                        }
                    };
                    job();
                }
            });
            if let Err(e) = spawned {
                log::error!("discover: {e}");
            }
        }
        Self(shared)
    }

    fn run(&self, job: impl FnOnce() + Send + 'static) {
        let (jobs, ready) = &*self.0;
        if let Ok(mut jobs) = jobs.lock() {
            jobs.push(Box::new(job));
            ready.notify_one();
        }
    }
}

fn with<R>(f: impl FnOnce(&mut Found) -> R) -> Option<R> {
    FOUND.with(|found| match found.try_borrow_mut() {
        Ok(mut found) => found.as_mut().map(f),
        Err(_) => {
            log::error!("discover: state already in use");
            None
        }
    })
}

pub fn connect(app: &App, cache: PathBuf) {
    let finds = app.global::<Finds>();

    let weak = app.as_weak();
    let cache = RefCell::new(Some(cache));
    app.on_discover_shown(move |shown| {
        let Some(app) = weak.upgrade() else { return };
        if !shown {
            return;
        }
        // The first time it opens, and not before.
        if let Some(dir) = cache.borrow_mut().take() {
            start(&app, dir);
        }
        let spanish = crate::with_state(|s| s.lang.is_spanish()).unwrap_or(true);
        if with(|f| f.spanish != spanish).unwrap_or(false) {
            language_changed(&app);
        }
        update_owned(&app);
    });

    let weak = app.as_weak();
    finds.on_row_shown(move |row| {
        if let Some(app) = weak.upgrade() {
            row_shown(&app, row.max(0) as usize);
        }
    });

    let weak = app.as_weak();
    finds.on_retry(move |row| {
        let Some(app) = weak.upgrade() else { return };
        if row < 0 {
            ask_page(&app);
        } else {
            with(|f| {
                if let Some(r) = f.rows.get_mut(row as usize) {
                    r.asked = false;
                }
            });
            ask_row(&app, row as usize);
        }
    });

    let weak = app.as_weak();
    finds.on_see_all(move |row| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(shelf) = with(|f| f.rows.get(row.max(0) as usize).map(|r| r.shelf.clone())).flatten() {
            open_list(&app, shelf);
        }
    });

    let weak = app.as_weak();
    finds.on_catalog(move |address| {
        let Some(app) = weak.upgrade() else { return };
        let finds = app.global::<Finds>();
        if finds.get_catalog_busy() {
            return;
        }
        finds.set_catalog_busy(true);
        finds.set_catalog_failed(false);
        let address = address.to_string();
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let answer = crate::opds::fetch(&address);
            let _ = weak.upgrade_in_event_loop(move |app| {
                let finds = app.global::<Finds>();
                finds.set_catalog_busy(false);
                let Some(items) = answer else {
                    finds.set_catalog_failed(true);
                    return;
                };
                let rows = items
                    .into_iter()
                    .map(|item| StoreLink {
                        name: item.title.into(),
                        note: item.format.into(),
                        url: item.url.into(),
                        free: true,
                    })
                    .collect::<Vec<_>>();
                finds.set_catalog_url(address.into());
                finds.set_catalog_rows(ModelRc::new(VecModel::from(rows)));
                finds.set_catalog_loaded(true);
            });
        });
    });
    let weak = app.as_weak();
    finds.on_search(move |text| {
        let Some(app) = weak.upgrade() else { return };
        let text = text.trim().to_string();
        if !text.is_empty() {
            open_list(&app, Shelf::Search(text));
        }
    });

    let weak = app.as_weak();
    finds.on_close_list(move || {
        let Some(app) = weak.upgrade() else { return };
        with(|f| f.list = None);
        let finds = app.global::<Finds>();
        finds.set_list_open(false);
        finds.set_list_loading(false);
        finds.set_list_failed(false);
    });

    let weak = app.as_weak();
    finds.on_filters_changed(move || {
        let Some(app) = weak.upgrade() else { return };
        let filters = filters(&app);
        let (rows, list) = with(|f| {
            let old = std::mem::replace(&mut f.filters, filters);
            // The order is the lists' alone.
            let rows = Filters { sort: 0, ..old } != Filters { sort: 0, ..filters };
            (rows, f.list.as_ref().map(|l| l.shelf.clone()))
        })
        .unwrap_or((false, None));
        if rows {
            make_rows(&app);
        }
        if let Some(shelf) = list {
            open_list(&app, shelf);
        }
    });

    let weak = app.as_weak();
    finds.on_visible(move |first, last| {
        if let Some(app) = weak.upgrade() {
            list_scrolled(&app, first.max(0) as usize, last.max(0) as usize);
        }
    });

    let weak = app.as_weak();
    finds.on_open(move |row, index| {
        if let Some(app) = weak.upgrade() {
            open_detail(&app, row, index.max(0) as usize);
        }
    });

    let weak = app.as_weak();
    finds.on_close_detail(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<Finds>().set_detail_open(false);
            with(|f| f.detail = None);
        }
    });

    let weak = app.as_weak();
    finds.on_read_owned(move || {
        let Some(app) = weak.upgrade() else { return };
        let index = with(|f| f.detail.as_ref().and_then(|w| owned_index(&f.owned, w))).flatten();
        if let Some(index) = index {
            app.global::<Finds>().set_detail_open(false);
            app.set_reading(true);
            crate::open_reader(&app, index);
        }
    });

    finds.on_open_link(|url| crate::open_link(&url));
}

/// Opens Discover for the first time: the rows, and the threads that ask
/// for them.
fn start(app: &App, dir: PathBuf) {
    let cache = Cache::new(dir);
    let trim = cache.clone();
    std::thread::spawn(move || trim.trim(Duration::from_secs(30 * 24 * 3600)));
    let spanish = crate::with_state(|s| s.lang.is_spanish()).unwrap_or(true);
    let rows_model = Rc::new(VecModel::default());
    app.global::<Finds>().set_rows(ModelRc::from(rows_model.clone()));
    FOUND.with(|f| {
        *f.borrow_mut() = Some(Found {
            cache,
            spanish,
            filters: filters(app),
            rows: Vec::new(),
            rows_model,
            list: None,
            covers: HashMap::new(),
            kept: VecDeque::new(),
            asked: HashSet::new(),
            owned: HashMap::new(),
            detail: None,
            signed: app.global::<Finds>().get_signed_in(),
            generation: 0,
            lists: Pool::new(4, "discover"),
            pictures: Stack::new(6, "discover-covers"),
            disk: Stack::new(2, "discover-disk"),
        });
    });
    make_rows(app);
}

/// What the reader narrowed Discover to.
fn filters(app: &App) -> Filters {
    let finds = app.global::<Finds>();
    let index = |i: i32| i.max(0) as usize;
    Filters {
        free: finds.get_free(),
        language: index(finds.get_language()),
        era: index(finds.get_era()),
        length: index(finds.get_length()),
        sort: index(finds.get_sort()),
    }
}

/// The app's language changed: the rows' titles, and the editions they
/// pick, are another language's.
pub fn language_changed(app: &App) {
    let spanish = crate::with_state(|s| s.lang.is_spanish()).unwrap_or(true);
    let changed = with(|f| std::mem::replace(&mut f.spanish, spanish) != spanish).unwrap_or(false);
    if changed {
        make_rows(app);
        let shelf = with(|f| f.list.as_ref().map(|l| l.shelf.clone())).flatten();
        if let Some(shelf) = shelf {
            open_list(app, shelf);
        }
    }
}

/// The rows anew, empty: each asks for its books once it is on screen.
fn make_rows(app: &App) {
    with(|f| {
        f.generation += 1;
        // Books picked for the reader first, unless the reader narrowed
        // what to see.
        let for_you = (!f.filters.narrows()).then_some(Shelf::ForYou);
        f.rows = for_you
            .into_iter()
            .chain(Shelf::rows(f.spanish, &f.filters))
            .map(|shelf| Row {
                shelf,
                works: Vec::new(),
                model: Rc::new(VecModel::default()),
                asked: false,
                shown: false,
            })
            .collect();
        let signed = f.signed;
        let rows: Vec<DiscoverRow> = f
            .rows
            .iter()
            .map(|r| DiscoverRow {
                title: r.shelf.title(f.spanish).into(),
                // Signed out, the invitation to Connect.
                kind: if r.shelf == Shelf::ForYou && !signed { 1 } else { 0 },
                books: ModelRc::from(r.model.clone()),
                loading: true,
                failed: false,
            })
            .collect();
        f.rows_model.set_vec(rows);
    });
    let _ = app;
}

/// A row came on screen: its covers, its books if they are not there
/// yet, and the next rows' books.
fn row_shown(app: &App, index: usize) {
    let urls = with(|f| {
        let row = f.rows.get_mut(index)?;
        row.shown = true;
        Some(row.works.iter().filter_map(Work::cover_url).collect::<Vec<_>>())
    })
    .flatten()
    .unwrap_or_default();
    ask_covers(app, urls);
    for i in index..=index + ROWS_AHEAD {
        ask_row(app, i);
    }
}

fn ask_row(app: &App, index: usize) {
    if with(|f| f.rows.get(index).is_some_and(|r| r.shelf == Shelf::ForYou)).unwrap_or(false) {
        ask_for_you(app, index);
        return;
    }
    let Some((url, generation, cache, code)) = with(|f| {
        let row = f.rows.get_mut(index)?;
        if row.asked {
            return None;
        }
        row.asked = true;
        let filters = Filters { sort: 0, ..f.filters };
        let url = row.shelf.url(f.spanish, &filters, 0, ROW, this_year());
        Some((url, f.generation, f.cache.clone(), filters.reads_in(f.spanish).0))
    })
    .flatten() else {
        return;
    };
    set_row_state(index, true, false);
    let weak = app.as_weak();
    let job = move || {
        // What the disk has shows at once, however old; a newer answer
        // is asked for after, for the next time.
        let answer = cache.text_quick(&url, LISTS_FRESH);
        let stale = answer.as_ref().is_ok_and(|(_, stale)| *stale);
        let answer = answer.and_then(|(text, _)| found::parse_list_in(&text, code));
        let _ = weak.upgrade_in_event_loop(move |app| row_arrived(&app, index, generation, answer));
        if stale {
            cache.refresh(&url);
        }
    };
    with(|f| f.lists.run(job));
}

/// The row picked for the reader: what Connect knows of their taste and
/// their friends', and Open Library's books like those.
fn ask_for_you(app: &App, index: usize) {
    let Some((generation, cache, spanish)) = with(|f| {
        let row = f.rows.get_mut(index)?;
        if row.asked || !f.signed {
            return None;
        }
        row.asked = true;
        Some((f.generation, f.cache.clone(), f.spanish))
    })
    .flatten() else {
        return;
    };
    set_row_state(index, true, false);
    crate::connect::signals(app, move |app, signals| {
        let Some(signals) = signals else {
            with(|f| {
                if let Some(r) = f.rows.get_mut(index) {
                    r.asked = false;
                }
            });
            set_row_state(index, false, true);
            return;
        };
        let taste = |list: &[colophon_connect_api::Signal]| -> Vec<Taste> {
            list.iter()
                .map(|s| Taste {
                    title: s.book.title.clone(),
                    author: s.book.author.clone(),
                    weight: s.weight,
                })
                .collect()
        };
        let (mine, friends) = (taste(&signals.mine), taste(&signals.friends));
        if mine.is_empty() && friends.is_empty() {
            show_taste_hint(index);
            return;
        }
        // Not what the reader knows, nor what the library has.
        let mut skip: HashSet<String> =
            signals.known.iter().map(|k| k.trim_start_matches("m:").to_string()).collect();
        skip.extend(with(|f| f.owned.keys().cloned().collect::<Vec<_>>()).unwrap_or_default());
        let weak = app.as_weak();
        let job = move || {
            let answer =
                found::for_you(&cache, spanish, &mine, &friends, &skip, LISTS_FRESH).map(|w| (w, None));
            let _ = weak.upgrade_in_event_loop(move |app| {
                let empty = answer.as_ref().is_ok_and(|(w, _)| w.is_empty());
                if empty {
                    show_taste_hint(index);
                } else {
                    row_arrived(&app, index, generation, answer);
                }
            });
        };
        with(|f| f.lists.run(job));
    });
}

/// Nothing to pick from yet: the row says how to teach it.
fn show_taste_hint(index: usize) {
    with(|f| {
        if let Some(mut row) = f.rows_model.row_data(index) {
            row.kind = 2;
            row.loading = false;
            row.failed = false;
            f.rows_model.set_row_data(index, row);
        }
    });
}

/// Signed in or out of Connect: the first row changes.
pub fn signed_in_changed(app: &App) {
    let signed = app.global::<Finds>().get_signed_in();
    let changed = with(|f| std::mem::replace(&mut f.signed, signed) != signed).unwrap_or(false);
    if changed {
        make_rows(app);
    }
}

/// Connect learned something of the reader's taste: the picks again.
pub fn taste_changed(app: &App) {
    let row = with(|f| f.rows.iter().position(|r| r.shelf == Shelf::ForYou)).flatten();
    if let Some(index) = row {
        with(|f| {
            if let Some(r) = f.rows.get_mut(index) {
                r.asked = false;
            }
            if let Some(mut line) = f.rows_model.row_data(index) {
                line.kind = 0;
                f.rows_model.set_row_data(index, line);
            }
        });
        ask_row(app, index);
    }
}

/// The book whose page is open in Discover.
pub fn detail_work() -> Option<Work> {
    with(|f| f.detail.clone()).flatten()
}

fn set_row_state(index: usize, loading: bool, failed: bool) {
    with(|f| {
        if let Some(mut row) = f.rows_model.row_data(index) {
            row.loading = loading;
            row.failed = failed;
            f.rows_model.set_row_data(index, row);
        }
    });
}

fn row_arrived(app: &App, index: usize, generation: u64, answer: Result<(Vec<Work>, Option<usize>), String>) {
    let works = match answer {
        Ok((works, _)) => works,
        Err(e) => {
            log::warn!("discover row {index}: {e}");
            if with(|f| f.generation == generation).unwrap_or(false) {
                with(|f| {
                    if let Some(r) = f.rows.get_mut(index) {
                        r.asked = false;
                    }
                });
                set_row_state(index, false, true);
            }
            return;
        }
    };
    let placed = with(|f| {
        if f.generation != generation {
            return false;
        }
        let items: Vec<FoundBook> = works.iter().map(|w| f.item(w)).collect();
        let Some(row) = f.rows.get_mut(index) else { return false };
        row.works = works;
        row.model.set_vec(items);
        true
    })
    .unwrap_or(false);
    if placed {
        set_row_state(index, false, false);
        let urls = with(|f| {
            let row = &f.rows[index];
            if row.shown { row.works.iter().filter_map(Work::cover_url).collect() } else { Vec::new() }
        })
        .unwrap_or_default();
        ask_covers(app, urls);
    }
}

/// A row's books or a search, all of them, in the grid.
fn open_list(app: &App, shelf: Shelf) {
    let Some(spanish) = with(|f| {
        f.generation += 1;
        f.list = Some(List {
            shelf: shelf.clone(),
            works: Vec::new(),
            model: Rc::new(VecModel::default()),
            found: None,
            loading: false,
            more: true,
            generation: f.generation,
        });
        f.spanish
    }) else {
        return;
    };
    let finds = app.global::<Finds>();
    if let Some(model) = with(|f| f.list.as_ref().map(|l| l.model.clone())).flatten() {
        finds.set_list(ModelRc::from(model));
    }
    finds.set_list_title(shelf.title(spanish).into());
    finds.set_list_count(SharedString::default());
    finds.set_list_failed(false);
    finds.set_list_open(true);
    if shelf == Shelf::ForYou {
        // Its books are the row's: there are no more pages.
        let count = with(|f| {
            let works = f.rows.iter().find(|r| r.shelf == Shelf::ForYou)?.works.clone();
            let items: Vec<FoundBook> = works.iter().map(|w| f.item(w)).collect();
            let list = f.list.as_mut()?;
            list.more = false;
            list.found = Some(works.len());
            list.works = works;
            list.model.set_vec(items);
            Some(count_text(list.found, list.works.len(), f.spanish))
        })
        .flatten();
        finds.set_list_count(count.unwrap_or_default().into());
        let (first, last) = (app.get_discover_first_visible(), app.get_discover_last_visible());
        list_scrolled(app, first.max(0) as usize, last.max(0) as usize);
        return;
    }
    ask_page(app);
}

fn ask_page(app: &App) {
    let Some((url, generation, cache, code)) = with(|f| {
        let list = f.list.as_mut()?;
        if list.loading || !list.more {
            return None;
        }
        list.loading = true;
        let url = list.shelf.url(f.spanish, &f.filters, list.works.len(), PAGE, this_year());
        Some((url, list.generation, f.cache.clone(), f.filters.reads_in(f.spanish).0))
    })
    .flatten() else {
        return;
    };
    let finds = app.global::<Finds>();
    finds.set_list_loading(true);
    finds.set_list_failed(false);
    let weak = app.as_weak();
    let job = move || {
        let answer = cache.text_quick(&url, LISTS_FRESH);
        let stale = answer.as_ref().is_ok_and(|(_, stale)| *stale);
        let answer = answer.and_then(|(text, _)| found::parse_list_in(&text, code));
        let _ = weak.upgrade_in_event_loop(move |app| page_arrived(&app, generation, answer));
        if stale {
            cache.refresh(&url);
        }
    };
    with(|f| f.lists.run(job));
}

fn page_arrived(app: &App, generation: u64, answer: Result<(Vec<Work>, Option<usize>), String>) {
    let current = with(|f| f.list.as_ref().is_some_and(|l| l.generation == generation)).unwrap_or(false);
    if !current {
        return;
    }
    let finds = app.global::<Finds>();
    finds.set_list_loading(false);
    let (works, total) = match answer {
        Ok(answer) => answer,
        Err(e) => {
            log::warn!("discover list: {e}");
            with(|f| {
                if let Some(list) = f.list.as_mut() {
                    list.loading = false;
                }
            });
            finds.set_list_failed(true);
            return;
        }
    };
    let count = with(|f| {
        let spanish = f.spanish;
        let items: Vec<FoundBook> = works.iter().map(|w| f.item(w)).collect();
        let list = f.list.as_mut()?;
        list.loading = false;
        list.more = works.len() >= PAGE && total.is_none_or(|t| list.works.len() + works.len() < t);
        list.found = total.or(list.found);
        // The trending list repeats itself past its end.
        let known: HashSet<String> = list.works.iter().map(|w| w.key.clone()).collect();
        for (work, item) in works.into_iter().zip(items) {
            if !known.contains(&work.key) {
                list.works.push(work);
                list.model.push(item);
            }
        }
        Some(count_text(list.found, list.works.len(), spanish))
    })
    .flatten();
    if let Some(count) = count {
        finds.set_list_count(count.into());
    }
    let (first, last) = (app.get_discover_first_visible(), app.get_discover_last_visible());
    list_scrolled(app, first.max(0) as usize, last.max(0) as usize);
}

/// The grid scrolled: covers for what shows and a little beyond, and the
/// next page as the end nears.
fn list_scrolled(app: &App, first: usize, last: usize) {
    let Some((urls, near_end)) = with(|f| {
        let list = f.list.as_ref()?;
        let end = (last + 24).min(list.works.len());
        let start = first.saturating_sub(8).min(end);
        let urls: Vec<String> = list.works[start..end].iter().filter_map(Work::cover_url).collect();
        Some((urls, last + 16 >= list.works.len()))
    })
    .flatten() else {
        return;
    };
    ask_covers(app, urls);
    if near_end {
        ask_page(app);
    }
}

/// Asks for the covers at `urls`, the first first: they run the last
/// asked first, so that those on screen come before those scrolled past.
fn ask_covers(app: &App, urls: Vec<String>) {
    with(|f| {
        for url in urls.into_iter().rev() {
            if f.covers.contains_key(&url) || !f.asked.insert(url.clone()) {
                continue;
            }
            let cache = f.cache.clone();
            let weak = app.as_weak();
            let pool = if cache.has_cover(&url) { &f.disk } else { &f.pictures };
            pool.run(move || match cache.cover(&url, COVER_HEIGHT) {
                Ok(pixels) => {
                    let buffer = crate::pixel_buffer(&pixels);
                    let _ =
                        weak.upgrade_in_event_loop(move |_| cover_arrived(url, Image::from_rgba8(buffer)));
                }
                Err(e) => log::debug!("discover cover {url}: {e}"),
            });
        }
    });
}

fn cover_arrived(url: String, image: Image) {
    with(|f| {
        f.covers.insert(url.clone(), image.clone());
        f.kept.push_back(url.clone());
        while f.kept.len() > COVERS_KEPT {
            if let Some(old) = f.kept.pop_front() {
                f.covers.remove(&old);
                f.asked.remove(&old);
            }
        }
        let show = |works: &[Work], model: &VecModel<FoundBook>| {
            for (i, work) in works.iter().enumerate() {
                if work.cover_url().as_deref() == Some(url.as_str())
                    && let Some(mut item) = model.row_data(i)
                {
                    item.art = image.clone();
                    item.has_art = true;
                    model.set_row_data(i, item);
                }
            }
        };
        for row in &f.rows {
            show(&row.works, &row.model);
        }
        if let Some(list) = &f.list {
            show(&list.works, &list.model);
        }
    });
    if let Some(app) = crate::APP.with(|app| app.borrow().upgrade()) {
        let shown = with(|f| f.detail.as_ref().and_then(Work::cover_url)).flatten();
        if shown.as_deref() == Some(url.as_str()) {
            let finds = app.global::<Finds>();
            let mut detail = finds.get_detail();
            detail.art = image;
            detail.has_art = true;
            finds.set_detail(detail);
        }
    }
}

/// A book's page: what is known at once, then its description.
fn open_detail(app: &App, row: i32, index: usize) {
    let Some((work, item, spanish, cache)) = with(|f| {
        let work = if row < 0 {
            f.list.as_ref()?.works.get(index)?.clone()
        } else {
            f.rows.get(row as usize)?.works.get(index)?.clone()
        };
        let item = f.item(&work);
        f.detail = Some(work.clone());
        Some((work, item, f.spanish, f.cache.clone()))
    })
    .flatten() else {
        return;
    };
    let finds = app.global::<Finds>();
    finds.set_detail(item);
    finds.set_detail_original(work.original_title.clone().into());
    finds.set_detail_rating(work.rating.unwrap_or(0.0));
    finds.set_detail_ratings(ratings_text(&work, spanish).into());
    finds.set_detail_description(SharedString::default());
    finds.set_detail_opening(SharedString::default());
    finds.set_detail_more(false);
    finds.set_detail_subjects(SharedString::default());
    finds.set_detail_loading(true);
    let stores: Vec<StoreLink> = found::stores(&work, spanish)
        .into_iter()
        .map(|s| StoreLink { name: s.name.into(), note: s.note.into(), url: s.url.into(), free: s.free })
        .collect();
    finds.set_detail_stores(ModelRc::new(VecModel::from(stores)));
    crate::connect::found_opened(app, &work);
    finds.set_detail_open(true);
    if let Some(url) = work.cover_url() {
        ask_covers(app, vec![url]);
    }

    let weak = app.as_weak();
    let key = work.key.clone();
    let job = move || {
        let details =
            cache.text(&found::work_url(&key), DETAILS_FRESH).and_then(|t| found::parse_details(&t));
        let _ = weak.upgrade_in_event_loop(move |app| {
            let current = with(|f| f.detail.as_ref().is_some_and(|w| w.key == key)).unwrap_or(false);
            if !current {
                return;
            }
            let finds = app.global::<Finds>();
            finds.set_detail_loading(false);
            match details {
                Ok(details) => {
                    finds.set_detail_opening(found::opening(&details.description, 420).into());
                    finds.set_detail_description(details.description.into());
                    finds.set_detail_subjects(details.subjects.join(" · ").into());
                }
                Err(e) => log::warn!("discover {key}: {e}"),
            }
        });
    };
    with(|f| f.lists.run(job));
}

/// Which of Discover's books the library has, by title and author.
fn update_owned(app: &App) {
    // A book counts by the title it shows and by the one Connect knows.
    let shown = crate::with_state(|s| {
        s.books.iter().map(|b| (b.key.clone(), found::match_key(&b.title, &b.author))).collect::<Vec<_>>()
    })
    .unwrap_or_default();
    let mut books = HashMap::new();
    for (i, (key, matched)) in shown.into_iter().enumerate() {
        books.entry(matched).or_insert(i);
        if let Some((title, author, _, _)) = crate::curate::identity(&key) {
            books.entry(found::match_key(&title, &author)).or_insert(i);
        }
    }
    let changed = with(|f| {
        if f.owned == books {
            return false;
        }
        f.owned = books;
        let mark = |works: &[Work], model: &VecModel<FoundBook>, owned: &HashMap<String, usize>| {
            for (i, work) in works.iter().enumerate() {
                let has = owned_index(owned, work).is_some();
                if let Some(mut item) = model.row_data(i)
                    && item.owned != has
                {
                    item.owned = has;
                    model.set_row_data(i, item);
                }
            }
        };
        for row in &f.rows {
            mark(&row.works, &row.model, &f.owned);
        }
        if let Some(list) = &f.list {
            mark(&list.works, &list.model, &f.owned);
        }
        true
    })
    .unwrap_or(false);
    let _ = (app, changed);
}

/// The library changed: books added or removed.
pub fn library_changed(app: &App) {
    if with(|_| ()).is_some() {
        update_owned(app);
    }
}

fn owned_index(owned: &HashMap<String, usize>, work: &Work) -> Option<usize> {
    work.match_keys().iter().find_map(|k| owned.get(k).copied())
}

impl Found {
    fn item(&self, work: &Work) -> FoundBook {
        let art = work.cover_url().and_then(|u| self.covers.get(&u).cloned());
        let [r, g, b] = found::placeholder(&work.key);
        FoundBook {
            title: work.title.clone().into(),
            author: work.author().into(),
            meta: meta_text(work, self.spanish).into(),
            has_art: art.is_some(),
            art: art.unwrap_or_default(),
            placeholder: slint::Color::from_rgb_u8(r, g, b),
            free: work.free(),
            owned: owned_index(&self.owned, work).is_some(),
        }
    }
}

/// "★ 4,5 · 2021", or what of it is known.
fn meta_text(work: &Work, spanish: bool) -> String {
    let rating = work.rating.filter(|_| work.ratings >= 3).map(|r| format!("★ {}", decimal(r, spanish)));
    let year = work.year.map(|y| y.to_string());
    [rating, year].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn ratings_text(work: &Work, spanish: bool) -> String {
    let Some(rating) = work.rating else { return String::new() };
    let n = thousands(work.ratings as usize, spanish);
    match (spanish, work.ratings == 1) {
        (true, true) => format!("{} · 1 valoración en Open Library", decimal(rating, true)),
        (true, false) => format!("{} · {n} valoraciones en Open Library", decimal(rating, true)),
        (false, true) => format!("{} · 1 rating on Open Library", decimal(rating, false)),
        (false, false) => format!("{} · {n} ratings on Open Library", decimal(rating, false)),
    }
}

fn count_text(found: Option<usize>, have: usize, spanish: bool) -> String {
    match (found, spanish) {
        (Some(1), true) => "1 libro".into(),
        (Some(1), false) => "1 book".into(),
        (Some(n), true) => format!("{} libros", thousands(n, true)),
        (Some(n), false) => format!("{} books", thousands(n, false)),
        (None, true) => format!("Los {have} más leídos esta semana en Open Library"),
        (None, false) => format!("The {have} most read this week on Open Library"),
    }
}

fn decimal(value: f32, spanish: bool) -> String {
    let text = format!("{value:.1}");
    if spanish { text.replace('.', ",") } else { text }
}

fn thousands(n: usize, spanish: bool) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(if spanish { '.' } else { ',' });
        }
        out.push(c);
    }
    out
}

fn this_year() -> i32 {
    use chrono::Datelike;
    chrono::Local::now().year()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_each_language_writes_them() {
        assert_eq!(thousands(63276, true), "63.276");
        assert_eq!(thousands(1_000_224, false), "1,000,224");
        assert_eq!(thousands(999, true), "999");
        assert_eq!(decimal(4.46, true), "4,5");
        let work = Work { rating: Some(4.3), ratings: 120, year: Some(2021), ..Work::default() };
        assert_eq!(meta_text(&work, true), "★ 4,3 · 2021");
        assert_eq!(count_text(Some(2), 2, true), "2 libros");
    }
}
