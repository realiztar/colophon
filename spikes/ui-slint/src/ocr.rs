//! Recognizing the text of pages that are pictures (OCR), when the reader
//! asks: the page shown, or every page in the background. Never on its own.
//!
//! The reading models (colophon-ocr's, trained by the ocrs project) don't
//! come with the app. The first time, the viewer says what they are, how
//! big, where they come from, what they can't read and whose they are, and
//! downloads them only if the reader agrees, into `ocr-models` in the
//! library's folder (the app's private storage on Android), where they
//! stay. Recognizing runs on a thread of its own, with one engine loaded
//! while the book is open; the painting thread paints each page for it.
//! What it finds goes into the book's `ocr/<key>.json` (see `recognized`)
//! and at once into the search, selection and highlights of the viewer.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::pictures::{ForOcr, PageSource};
use crate::recognized::{self, Shared};
use crate::ui::{App, Viewer};
use crate::with_state;

/// How often the progress of a download or a recognition is shown.
const TICK: Duration = Duration::from_millis(150);

/// How often the text recognized is written down while every page is
/// being recognized (and always when it stops).
const SAVE_EVERY: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    /// The library's folder.
    dir: Option<PathBuf>,
    /// The download under way: set to stop it.
    download: Option<Arc<AtomicBool>>,
    /// The book open in the viewer, when it has text (a PDF, a DjVu
    /// document).
    book: Option<Book>,
}

struct Book {
    key: String,
    count: usize,
    source: PageSource,
    shared: Shared,
    /// Each book opened gets a number: what comes late from an earlier
    /// one is dropped.
    serial: u64,
    worker: Option<Worker>,
}

/// The thread that recognizes the open book's pages.
struct Worker {
    jobs: Sender<(u64, Job)>,
    flags: Arc<Flags>,
}

#[derive(Default)]
struct Flags {
    /// The book closed: stop at once.
    closed: AtomicBool,
    /// Jobs asked for before this count were stopped.
    stopped: AtomicU64,
}

enum Job {
    /// These pages, before anything else.
    Pages(Vec<usize>),
    /// Every page without text, from the first.
    All,
}

/// What the thread that recognizes says.
enum Report {
    /// Page `index`, this far (0 to 1); in the run through every page.
    Progress {
        index: usize,
        fraction: f32,
        all: bool,
    },
    Recognized {
        index: usize,
        words: usize,
        all: bool,
    },
    /// The page asked for has text already.
    HasText(usize),
    /// Page `index` couldn't be painted or read.
    Failed(usize, String),
    /// The models wouldn't load.
    NoModels(String),
    /// Every page done, or the run through them stopped.
    AllDone {
        stopped: bool,
    },
    /// Nothing more to do.
    Idle,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

static SERIAL: AtomicU64 = AtomicU64::new(0);

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

fn tr(es: &str, en: &str) -> String {
    if spanish() { es } else { en }.to_string()
}

/// Megabytes as the app shows sizes: "11.6 MB", "11,6 MB".
fn megabytes(bytes: u64) -> String {
    let text = format!("{:.1}", bytes as f64 / 1_048_576.0);
    if spanish() { text.replace('.', ",") } else { text }
}

/// Where the library keeps its things: the models and the text found go
/// there.
pub fn load(dir: &Path) {
    STATE.with(|s| s.borrow_mut().dir = Some(dir.to_path_buf()));
}

fn models_dir() -> Option<PathBuf> {
    STATE.with(|s| s.borrow().dir.as_ref().map(|d| d.join("ocr-models")))
}

fn models_ready() -> bool {
    #[cfg(not(target_os = "android"))]
    if colophon_ocr::Tesseract::configured().is_some() {
        return true;
    }
    models_dir().is_some_and(|dir| colophon_ocr::models_present(&dir))
}

/// The file that keeps the text recognized in the book with `key`.
pub fn results_file(key: &str) -> Option<PathBuf> {
    if key.is_empty() {
        return None;
    }
    STATE.with(|s| s.borrow().dir.as_ref().map(|d| d.join("ocr").join(format!("{key}.json"))))
}

/// A book of pages with text opened in the viewer: its pages can be
/// recognized, painted by `source`, their text put in `shared`.
pub fn opened(app: &App, key: &str, count: usize, source: PageSource, shared: Shared) {
    stop_worker();
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed) + 1;
    STATE.with(|s| {
        s.borrow_mut().book =
            Some(Book { key: key.to_string(), count, source, shared, serial, worker: None });
    });
    let viewer = app.global::<Viewer>();
    viewer.set_ocr_busy(false);
    viewer.set_ocr_all(false);
    viewer.set_ocr_progress(0.0);
    viewer.set_ocr_status("".into());
    viewer.set_ocr_error("".into());
    viewer.set_ocr_size(format!("{} MB", megabytes(colophon_ocr::DOWNLOAD_SIZE)).into());
    viewer.set_ocr_credit(colophon_ocr::MODELS_ATTRIBUTION.into());
    viewer.set_ocr_ready(models_ready());
}

/// The viewer closed, or opened a book without text: recognizing stops,
/// and the engine goes with its thread.
pub fn closed(app: &App) {
    stop_worker();
    STATE.with(|s| s.borrow_mut().book = None);
    let viewer = app.global::<Viewer>();
    viewer.set_ocr_busy(false);
    viewer.set_ocr_all(false);
}

fn stop_worker() {
    let worker = STATE.with(|s| s.borrow_mut().book.as_mut().and_then(|b| b.worker.take()));
    if let Some(worker) = worker {
        worker.flags.closed.store(true, Ordering::Relaxed);
    }
}

/// The sheet opened: whether the models are there, as they are now.
pub fn sheet_opened(app: &App) {
    app.global::<Viewer>().set_ocr_ready(models_ready());
}

/// Asks the thread that recognizes (started if need be) to do `job`;
/// whether it could.
fn ask(app: &App, job: Job) -> bool {
    let viewer = app.global::<Viewer>();
    if !models_ready() {
        viewer.set_ocr_ready(false);
        return false;
    }
    let Some(models) = models_dir() else { return false };
    let Some(key) = STATE.with(|s| s.borrow().book.as_ref().map(|b| b.key.clone())) else { return false };
    let file = results_file(&key);
    let sent = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let book = s.book.as_mut()?;
        if book.worker.is_none() {
            let (jobs, inbox) = channel();
            let flags = Arc::new(Flags::default());
            let context = Context {
                count: book.count,
                source: book.source.clone(),
                shared: book.shared.clone(),
                file,
                models,
                flags: flags.clone(),
                serial: book.serial,
                weak: app.as_weak(),
            };
            std::thread::Builder::new().name("ocr".into()).spawn(move || work(context, inbox)).ok()?;
            book.worker = Some(Worker { jobs, flags });
        }
        let worker = book.worker.as_ref()?;
        let at = worker.flags.stopped.load(Ordering::Relaxed);
        worker.jobs.send((at, job)).ok()
    });
    if sent.is_none() {
        return false;
    }
    viewer.set_ocr_error("".into());
    if !viewer.get_ocr_busy() {
        viewer.set_ocr_busy(true);
        viewer.set_ocr_progress(0.0);
        viewer.set_ocr_status(tr("Preparando…", "Getting ready…").into());
    }
    true
}

/// Stops what is being recognized and what was asked for.
fn stop(app: &App) {
    STATE.with(|s| {
        if let Some(worker) = s.borrow().book.as_ref().and_then(|b| b.worker.as_ref()) {
            worker.flags.stopped.fetch_add(1, Ordering::Relaxed);
        }
    });
    let viewer = app.global::<Viewer>();
    viewer.set_ocr_status(tr("Deteniendo…", "Stopping…").into());
}

/// What the thread that recognizes works with.
struct Context {
    count: usize,
    source: PageSource,
    shared: Shared,
    /// Where the text found is kept; `None` for the test library.
    file: Option<PathBuf>,
    models: PathBuf,
    flags: Arc<Flags>,
    serial: u64,
    weak: slint::Weak<App>,
}

impl Context {
    fn report(&self, report: Report) {
        let serial = self.serial;
        let _ = self.weak.upgrade_in_event_loop(move |app| reported(&app, serial, report));
    }

    fn closed(&self) -> bool {
        self.flags.closed.load(Ordering::Relaxed)
    }

    /// Whether a job asked for at `at` was stopped since.
    fn stopped(&self, at: u64) -> bool {
        at < self.flags.stopped.load(Ordering::Relaxed)
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        if let Err(e) = recognized::read(&self.shared).save(file) {
            log::error!("could not keep the text recognized in {}: {e}", file.display());
        }
    }
}

/// The thread that recognizes: pages asked for first, then the run through
/// every page, until the book closes.
fn work(context: Context, inbox: Receiver<(u64, Job)>) {
    let mut engine: Option<colophon_ocr::Ocr> = None;
    let mut wanted: VecDeque<(u64, usize)> = VecDeque::new();
    // The run through every page: when it was asked for, and the next page.
    let mut all: Option<(u64, usize)> = None;
    let mut unsaved = false;
    let mut saved = Instant::now();
    let mut busy = false;
    // When the run through every page last said where it is.
    let mut told = Instant::now();
    loop {
        if wanted.is_empty() && all.is_none() {
            if unsaved {
                context.save();
                unsaved = false;
            }
            if busy {
                context.report(Report::Idle);
            }
            match inbox.recv() {
                Ok(job) => take(job, &mut wanted, &mut all),
                Err(_) => break,
            }
        }
        for job in inbox.try_iter() {
            take(job, &mut wanted, &mut all);
        }
        if context.closed() {
            break;
        }
        busy = true;
        wanted.retain(|(at, _)| !context.stopped(*at));
        if let Some((at, _)) = all
            && context.stopped(at)
        {
            all = None;
            context.report(Report::AllDone { stopped: true });
            continue;
        }
        let (at, index, in_all) = if let Some((at, index)) = wanted.pop_front() {
            (at, index, false)
        } else if let Some((at, next)) = all {
            if next >= context.count {
                all = None;
                context.report(Report::AllDone { stopped: false });
                continue;
            }
            all = Some((at, next + 1));
            (at, next, true)
        } else {
            continue;
        };
        // Pages with text are passed over; the run through every page
        // says where it is now and then.
        let mut skip = || {
            if in_all && told.elapsed() >= TICK {
                told = Instant::now();
                context.report(Report::Progress { index, fraction: 1.0, all: true });
            }
        };
        if recognized::read(&context.shared).pages.contains_key(&index) {
            skip();
            continue;
        }
        let picture = match context.source.picture(index) {
            None => break,
            Some(ForOcr::Picture(picture)) => picture,
            Some(ForOcr::HasText) => {
                skip();
                if !in_all {
                    context.report(Report::HasText(index));
                }
                continue;
            }
            Some(ForOcr::Failed) => {
                context.report(Report::Failed(index, String::new()));
                continue;
            }
        };
        #[cfg(not(target_os = "android"))]
        let external = colophon_ocr::Tesseract::configured().map(|ocr| ocr.recognize(&picture));
        #[cfg(target_os = "android")]
        let external: Option<colophon_ocr::Result<colophon_ocr::Page>> = None;
        let result = if let Some(result) = external {
            if context.closed() || context.stopped(at) {
                continue;
            }
            result
        } else {
            if engine.is_none() {
                match colophon_ocr::Ocr::load(&context.models) {
                    Ok(loaded) => engine = Some(loaded),
                    Err(e) => {
                        log::error!("ocr: {e}");
                        context.report(Report::NoModels(e.to_string()));
                        wanted.clear();
                        all = None;
                        continue;
                    }
                }
            }
            let Some(ocr) = &engine else { continue };
            context.report(Report::Progress { index, fraction: 0.0, all: in_all });
            let mut shown = Instant::now();
            ocr.recognize_with(&picture, |fraction| {
                if shown.elapsed() >= TICK {
                    shown = Instant::now();
                    context.report(Report::Progress { index, fraction, all: in_all });
                }
                !context.closed() && !context.stopped(at)
            })
        };
        drop(picture);
        match result {
            Ok(found) => {
                let page = recognized::Page::from_ocr(&found);
                let words = page.word_count();
                recognized::write(&context.shared).pages.insert(index, page);
                unsaved = true;
                if !in_all || saved.elapsed() >= SAVE_EVERY {
                    context.save();
                    unsaved = false;
                    saved = Instant::now();
                }
                context.report(Report::Recognized { index, words, all: in_all });
            }
            Err(colophon_ocr::Error::Cancelled) => {}
            Err(e) => {
                log::warn!("ocr: page {index}: {e}");
                context.report(Report::Failed(index, e.to_string()));
            }
        }
    }
    if unsaved {
        context.save();
    }
    log::debug!("ocr: done with the book");
}

fn take((at, job): (u64, Job), wanted: &mut VecDeque<(u64, usize)>, all: &mut Option<(u64, usize)>) {
    match job {
        Job::Pages(pages) => {
            for index in pages.into_iter().rev() {
                wanted.retain(|(_, i)| *i != index);
                wanted.push_front((at, index));
            }
        }
        Job::All => {
            if all.is_none() {
                *all = Some((at, 0));
            }
        }
    }
}

/// A report from the thread that recognizes, on the UI's thread.
fn reported(app: &App, serial: u64, report: Report) {
    let count = STATE.with(|s| s.borrow().book.as_ref().filter(|b| b.serial == serial).map(|b| b.count));
    let Some(count) = count else { return };
    let viewer = app.global::<Viewer>();
    match report {
        Report::Progress { index, fraction, all } => {
            viewer.set_ocr_busy(true);
            if all {
                viewer.set_ocr_all(true);
                let done = (index as f32 + fraction) / count.max(1) as f32;
                viewer.set_ocr_progress(done.clamp(0.0, 1.0));
                let text = if spanish() {
                    format!("Reconociendo la página {} de {count}", index + 1)
                } else {
                    format!("Recognizing page {} of {count}", index + 1)
                };
                viewer.set_ocr_status(text.into());
            } else {
                viewer.set_ocr_progress(fraction.clamp(0.0, 1.0));
                let text = if spanish() {
                    format!("Reconociendo la página {}…", index + 1)
                } else {
                    format!("Recognizing page {}…", index + 1)
                };
                viewer.set_ocr_status(text.into());
            }
        }
        Report::Recognized { index, words, all } => {
            crate::pictures::recognized(app, index);
            if !all {
                let text = match (words, spanish()) {
                    (0, true) => format!("No se encontró texto en la página {}.", index + 1),
                    (0, false) => format!("No text found on page {}.", index + 1),
                    (1, true) => format!("Página {}: 1 palabra reconocida.", index + 1),
                    (1, false) => format!("Page {}: 1 word recognized.", index + 1),
                    (n, true) => format!("Página {}: {n} palabras reconocidas.", index + 1),
                    (n, false) => format!("Page {}: {n} words recognized.", index + 1),
                };
                crate::notify(app, text);
            }
        }
        Report::HasText(index) => {
            let text = if spanish() {
                format!("La página {} ya tiene texto.", index + 1)
            } else {
                format!("Page {} has text already.", index + 1)
            };
            crate::notify(app, text);
        }
        Report::Failed(index, why) => {
            let mut text = if spanish() {
                format!("No se pudo leer la página {}.", index + 1)
            } else {
                format!("Page {} couldn't be read.", index + 1)
            };
            if !why.is_empty() {
                text = format!("{text} {why}");
            }
            viewer.set_ocr_error(text.as_str().into());
            crate::notify(app, text);
        }
        Report::NoModels(why) => {
            let text = tr("No se pudieron cargar los modelos de lectura", "The reading models wouldn't load");
            viewer.set_ocr_error(format!("{text}: {why}").into());
            viewer.set_ocr_ready(models_ready());
        }
        Report::AllDone { stopped } => {
            viewer.set_ocr_all(false);
            if !stopped {
                let text = tr("Listo: todas las páginas tienen texto.", "Done: every page has text now.");
                crate::notify(app, text);
            }
        }
        Report::Idle => {
            viewer.set_ocr_busy(false);
            viewer.set_ocr_all(false);
            viewer.set_ocr_progress(0.0);
            viewer.set_ocr_status("".into());
        }
    }
}

/// Downloads the reading models, which the reader agreed to: on a thread,
/// with its progress, until done or cancelled.
fn download(app: &App) {
    let Some(dir) = models_dir() else { return };
    let cancel = Arc::new(AtomicBool::new(false));
    let started = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.download.is_some() {
            return false;
        }
        s.download = Some(cancel.clone());
        true
    });
    if !started {
        return;
    }
    let viewer = app.global::<Viewer>();
    viewer.set_ocr_error("".into());
    viewer.set_ocr_downloading(true);
    fetched(app, colophon_ocr::Progress { done: 0, total: colophon_ocr::DOWNLOAD_SIZE });
    let weak = app.as_weak();
    let spawned = std::thread::Builder::new().name("ocr-models".into()).spawn(move || {
        let mut shown = Instant::now();
        let result = colophon_ocr::download_models(&dir, |progress| {
            if shown.elapsed() >= TICK {
                shown = Instant::now();
                let _ = weak.upgrade_in_event_loop(move |app| fetched(&app, progress));
            }
            !cancel.load(Ordering::Relaxed)
        });
        let _ = weak.upgrade_in_event_loop(move |app| downloaded(&app, result));
    });
    if spawned.is_err() {
        STATE.with(|s| s.borrow_mut().download = None);
        viewer.set_ocr_downloading(false);
    }
}

fn fetched(app: &App, progress: colophon_ocr::Progress) {
    let viewer = app.global::<Viewer>();
    viewer.set_ocr_fetched(progress.fraction());
    let text = if spanish() {
        format!("{} de {} MB", megabytes(progress.done), megabytes(progress.total))
    } else {
        format!("{} of {} MB", megabytes(progress.done), megabytes(progress.total))
    };
    viewer.set_ocr_fetched_text(text.into());
}

fn downloaded(app: &App, result: colophon_ocr::Result<()>) {
    STATE.with(|s| s.borrow_mut().download = None);
    let viewer = app.global::<Viewer>();
    viewer.set_ocr_downloading(false);
    match result {
        Ok(()) => log::info!("ocr: the reading models are downloaded"),
        Err(colophon_ocr::Error::Cancelled) => {}
        Err(e) => {
            log::warn!("ocr: download: {e}");
            let text = tr("No se pudieron descargar los modelos", "The models couldn't be downloaded");
            viewer.set_ocr_error(format!("{text}: {e}").into());
        }
    }
    viewer.set_ocr_ready(models_ready());
}

fn cancel_download() {
    STATE.with(|s| {
        if let Some(cancel) = &s.borrow().download {
            cancel.store(true, Ordering::Relaxed);
        }
    });
}

pub fn connect(app: &App) {
    let viewer = app.global::<Viewer>();
    let weak = app.as_weak();
    viewer.on_ocr_download(move || {
        if let Some(app) = weak.upgrade() {
            download(&app);
        }
    });
    viewer.on_ocr_cancel(cancel_download);
    let weak = app.as_weak();
    viewer.on_ocr_page(move || {
        if let Some(app) = weak.upgrade() {
            let (pages, _) = crate::pictures::shown();
            ask(&app, Job::Pages(pages));
        }
    });
    let weak = app.as_weak();
    viewer.on_ocr_every(move || {
        if let Some(app) = weak.upgrade()
            && ask(&app, Job::All)
        {
            app.global::<Viewer>().set_ocr_all(true);
        }
    });
    let weak = app.as_weak();
    viewer.on_ocr_stop(move || {
        if let Some(app) = weak.upgrade() {
            stop(&app);
        }
    });
}
