//! Phase 0, experiment B: the test app in Slint, for desktop and Android.
//!
//! The screens are in `ui/*.slint`; this crate feeds them: the library and
//! its covers, the pages of the engine from experiment A, the colors of the
//! system and of the covers (experiment C), and the measurements.

mod assistant;
mod bench;
mod bookpage;
mod connect;
mod curate;
#[cfg(not(target_os = "android"))]
mod curl;
mod discover;
mod djvu;
mod fonts;
mod guide;
mod home;
mod import;
mod library;
mod listen;
mod listening;
mod look;
mod lookup;
mod marks;
mod media;
mod narration;
mod ocr;
mod opds;
mod organize;
mod pdf;
mod pictures;
mod prefs;
mod reading;
mod recognized;
mod secrets;
mod series;
mod shortcuts;
mod tools;

pub use library::data_dir;
#[cfg(not(target_os = "android"))]
mod shelf;
#[cfg(windows)]
mod update;

mod ui {
    #![allow(missing_debug_implementations, unused_qualifications, clippy::all, clippy::pedantic)]
    slint::include_modules!();
}

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use colophon_spike_ui::accent::SystemColors;
use colophon_spike_ui::catalog::{self, Book, Kind};
use colophon_spike_ui::covers::{Pixels, ThumbnailReport, Thumbnails};
use colophon_spike_ui::device;
use colophon_spike_ui::frames::FrameLog;
use colophon_spike_ui::loader::{CoverLoader, CoverWindow};
use colophon_spike_ui::pages::settings_for;
use colophon_spike_ui::report::Report;
use colophon_spike_ui::strings::Lang;
use colophon_spike_ui::theme::{self, Mode, ReadingTheme};
use colophon_spike_ui::worker::{PageCommand, PageEvent, PageWorker};
use slint::{
    ComponentHandle, Image, Model, ModelRc, RenderingState, Rgba8Pixel, SharedPixelBuffer, VecModel,
};

use ui::{Aloud, App, BookItem, Leaf, ResultLine, SettingsSearch, Swatch, Theme, Tools};

/// What the platform hands the app at start.
#[derive(Debug)]
pub struct Launch {
    /// The reader's own library, in this folder; or, with `None`, the test
    /// library: `books` and invented ones, for the measurements.
    pub library: Option<PathBuf>,
    /// Files to add to the library at start: "Open with Colophon".
    pub open: Vec<PathBuf>,
    pub books: Vec<PathBuf>,
    /// Folder for the cover thumbnails and the test library's journal.
    pub cache: PathBuf,
    /// When the app's own code started.
    pub started: Instant,
    pub colors: SystemColors,
    /// "Slint 1.19.1 · Skia" and the like, for the report.
    pub framework: String,
    /// Window size on the desktop, in logical px; the app's own otherwise.
    pub window: Option<(f32, f32)>,
}

struct State {
    /// The reader's own library; `None` for the test library.
    library: Option<library::Library>,
    books: Vec<Book>,
    model: Rc<VecModel<BookItem>>,
    thumbnails: Thumbnails,
    thumbnails_ready: bool,
    covers: CoverWindow,
    loader: CoverLoader,
    pages: PageWorker,
    lang: Lang,
    colors: SystemColors,
    report: Report,
    frames: FrameLog,
    recording: bool,
    started: Instant,
    first_frame_seen: bool,
    /// The book in the reader, and where it is.
    reading: Option<usize>,
    location: Option<(usize, usize, usize, usize)>,
    /// Pages on screen: 2 in a spread.
    shown: usize,
    /// The page on screen is a fixed-layout one: its location counts documents.
    fixed_page: bool,
    /// The reader was told the open book's vertical text is shown
    /// horizontally.
    told_horizontal: bool,
    /// Pages painted since the measurements asked for them.
    pages_painted: usize,
    measuring: bool,
    /// The pages a turn forward and back would show, painted ahead by the
    /// page worker: a turn shows them at once.
    ahead: [Option<SharedPixelBuffer<Rgba8Pixel>>; 2],
    /// A turn shown from a page painted ahead, before the worker confirms
    /// it: true forward.
    echo: Option<bool>,
    /// The page on screen, as painted: scrolling, it moves to the band
    /// before or after the one at the top as the reader scrolls.
    page_buffer: Option<SharedPixelBuffer<Rgba8Pixel>>,
    /// Scrolling: the band at the top of the view, and the bands painted
    /// ahead (as `ahead`), each as (document, page).
    band: Option<(usize, usize)>,
    ahead_bands: [Option<(usize, usize)>; 2],
    /// Where the bands beside each of those start, up and down from it.
    steps: Option<(f32, f32)>,
    ahead_steps: [Option<(f32, f32)>; 2],
    /// Turns sent to the page worker: until its pages say it received as
    /// many, it has some to catch up with.
    turns_sent: u64,
    /// Scrolling: how far down the band at the top the worker has the
    /// view, as last told or sent; a band painted again for it (a mark
    /// moved) leaves the view where the reader took it since.
    rest: Option<f32>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` with the app's state, unless it is in use: callbacks must not
/// call back into Slint code that calls Rust again while they hold it.
pub(crate) fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|state| match state.try_borrow_mut() {
        Ok(mut state) => state.as_mut().map(f),
        Err(_) => {
            log::error!("state already in use");
            None
        }
    })
}

/// Runs the app until its window closes (desktop) or the system destroys the
/// activity (Android).
pub fn run(launch: Launch) -> Result<(), slint::PlatformError> {
    let app = App::new()?;
    if let Some((width, height)) = launch.window {
        app.window().set_size(slint::LogicalSize::new(width, height));
    }

    let library = launch.library.as_ref().map(library::Library::new);
    let mut books = match &library {
        Some(library) => library.books(),
        None => catalog::library(&launch.books),
    };
    let data = library.as_ref().map_or(launch.cache.clone(), |l| l.dir().to_path_buf());
    home::load(&data);
    reading::load(&data);
    marks::load(&data);
    ocr::load(&data);
    listening::load(&data);
    look::load(&data);
    // The test library keeps the defaults, for measurements that compare.
    // The test library keeps Spanish, for measurements that compare.
    let lang = match library {
        Some(_) => prefs::load(&app, &data),
        None => {
            app.set_language(Lang::Es.index() as i32);
            Lang::Es
        }
    };
    app.set_languages(ModelRc::new(VecModel::from(
        Lang::ALL.iter().map(|l| slint::SharedString::from(l.native_name())).collect::<Vec<_>>(),
    )));
    select_language(lang);
    fonts::load(&app, &data);
    for book in &mut books {
        if let Some(progress) = home::progress(&book.key) {
            book.progress = progress;
        }
    }
    curate::load(&data, &mut books);
    series::load(&data);
    let model = Rc::new(VecModel::from(books.iter().map(book_item).collect::<Vec<_>>()));
    app.set_books(ModelRc::from(model.clone()));
    app.set_test_library(library.is_none());
    app.set_library_empty(books.is_empty());
    app.set_covers_loading(!books.is_empty());
    // The measurements start at once: no intro for them.
    app.set_intro_enabled(device::autorun().is_none());
    app.set_library_subtitle(lang.texts().preparing_covers.into());
    app.set_swatch_names(swatch_names(lang));
    app.set_version(version_text(lang).into());
    app.set_data_folder(data.display().to_string().into());
    // Desktops open the folder in their file manager; there is none to
    // open with the test books.
    app.set_can_open_folder(cfg!(any(windows, target_os = "linux")) && library.is_some());
    let folder = data.clone();
    app.on_open_data_folder(move || open_folder(&folder));
    app.global::<SettingsSearch>().on_matches(|text, query| setting_matches(&text, &query));
    app.set_swatches(ModelRc::new(VecModel::from(
        ReadingTheme::ALL
            .iter()
            .map(|t| {
                let c = t.colors();
                Swatch { paper: color(c.background), ink: color(c.text) }
            })
            .collect::<Vec<_>>(),
    )));
    apply_reading_theme(&app);

    let thumbnails = match &library {
        Some(library) => Thumbnails::new(library.dir().join("covers")),
        None => Thumbnails::new(&launch.cache),
    };
    if library.is_some() {
        thumbnails.set_books(&books);
    }
    let loader = {
        let weak = app.as_weak();
        CoverLoader::spawn(thumbnails.clone(), 2, move |id, pixels| {
            let buffer = pixel_buffer(&pixels);
            let _ = weak.upgrade_in_event_loop(move |app| cover_arrived(&app, id, buffer));
        })
    };
    let pages = {
        let weak = app.as_weak();
        PageWorker::spawn(
            move |mut event| {
                let image = std::mem::take(&mut event.image.rgba);
                let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(event.image.width, event.image.height);
                buffer.make_mut_bytes().copy_from_slice(&image);
                let _ = weak.upgrade_in_event_loop(move |app| page_arrived(&app, event, buffer));
            },
            |error| log::error!("pages: {error}"),
        )
    };

    let report = Report {
        framework: launch.framework.clone(),
        device: device::DeviceInfo::current(),
        ..Report::default()
    };
    STATE.with(|state| {
        *state.borrow_mut() = Some(State {
            covers: CoverWindow::new(books.len(), 48),
            library,
            books,
            model,
            thumbnails: thumbnails.clone(),
            thumbnails_ready: false,
            loader,
            pages,
            lang,
            colors: launch.colors,
            report,
            frames: FrameLog::new(),
            recording: false,
            started: launch.started,
            first_frame_seen: false,
            reading: None,
            location: None,
            shown: 1,
            fixed_page: false,
            told_horizontal: false,
            pages_painted: 0,
            measuring: false,
            ahead: [None, None],
            echo: None,
            page_buffer: None,
            band: None,
            ahead_bands: [None, None],
            steps: None,
            ahead_steps: [None, None],
            turns_sent: 0,
            rest: None,
        });
    });
    apply_system_colors(&app, launch.colors);
    home::refresh(&app);
    make_thumbnails(&app, thumbnails);
    connect(&app);
    reading::connect(&app);
    marks::connect(&app);
    look::connect(&app);
    guide::connect(&app);
    pictures::connect(&app);
    ocr::connect(&app);
    listen::connect(&app);
    media::connect(&app);
    listening::connect(&app);
    tools::connect(&app);
    lookup::load(&app, &data);
    lookup::connect(&app);
    assistant::connect(&app);
    discover::connect(&app, launch.cache.join("discover"));
    curate::connect(&app, launch.cache.join("discover"));
    series::connect(&app);
    fonts::connect(&app);
    shortcuts::connect(&app);
    curate::refresh(&app);
    series::scan(&app);
    connect::connect(&app, &data, launch.cache.join("connect"), !app.get_test_library());
    import::connect(&app);
    if !launch.open.is_empty() {
        import::import(&app, launch.open.clone());
    }
    watch_frames(&app);
    show_covers(&app);

    #[cfg(not(target_os = "android"))]
    {
        let weak = app.as_weak();
        colophon_spike_ui::accent::watch(move |colors| {
            let _ = weak.upgrade_in_event_loop(move |app| {
                with_state(|s| s.colors = colors);
                apply_system_colors(&app, colors);
            });
        });
        // Saving battery lays the 3D books flat.
        let weak = app.as_weak();
        colophon_spike_ui::power::watch(move |saving| {
            let _ = weak.upgrade_in_event_loop(move |app| {
                if app.get_battery_saver() != saving {
                    log::info!("battery saver: {}", if saving { "on" } else { "off" });
                    app.set_battery_saver(saving);
                }
            });
        });
    }

    if device::autorun().is_some() {
        let weak = app.as_weak();
        slint::Timer::single_shot(Duration::from_millis(1500), move || {
            if let Some(app) = weak.upgrade() {
                bench::start(&app);
            }
        });
    }

    let result = app.run();
    // An audiobook playing keeps its place.
    listening::stop(&app);
    prefs::save(&app);
    STATE.with(|state| state.borrow_mut().take());
    result
}

/// The system's colors changed (Android: after a configuration change).
pub fn system_colors_changed(colors: SystemColors) {
    let Some(app) = APP.with(|app| app.borrow().upgrade()) else { return };
    with_state(|s| s.colors = colors);
    apply_system_colors(&app, colors);
}

thread_local! {
    static APP: RefCell<slint::Weak<App>> = RefCell::new(slint::Weak::default());
}

fn connect(app: &App) {
    APP.with(|weak| *weak.borrow_mut() = app.as_weak());

    app.on_visible_books(|_, _| {
        if let Some(app) = APP.with(|app| app.borrow().upgrade()) {
            show_covers(&app);
        }
    });

    let weak = app.as_weak();
    app.on_book_opened(move |index| {
        if let Some(app) = weak.upgrade() {
            bookpage::opened(&app, index.max(0) as usize);
            connect::detail_opened(&app, index.max(0) as usize);
        }
        let Some(thumbnails) = with_state(|s| s.thumbnails.clone()) else { return };
        let weak = weak.clone();
        let index = index.max(0) as usize;
        std::thread::spawn(move || {
            let start = Instant::now();
            let Ok(pixels) = thumbnails.decode(index) else { return };
            let seed = theme::seed_from_image(&pixels.rgba, pixels.width as usize, pixels.height as usize)
                .unwrap_or(theme::DEFAULT_SEED);
            let light = theme::Scheme::from_seed(seed, Mode::Light);
            let dark = theme::Scheme::from_seed(seed, Mode::Dark);
            let elapsed = start.elapsed();
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_cover_light(scheme(&light));
                app.set_cover_dark(scheme(&dark));
                app.set_cover_scheme_of(index as i32);
                with_state(|s| s.report.cover_theme.push(ms(elapsed)));
            });
        });
    });

    let weak = app.as_weak();
    app.on_read(move |index| {
        if let Some(app) = weak.upgrade() {
            open_reader(&app, index.max(0) as usize);
        }
    });

    let weak = app.as_weak();
    app.on_reader_closed(move || {
        let book = with_state(|s| {
            s.pages.send(PageCommand::Close);
            reading::closed();
            s.ahead = [None, None];
            s.echo = None;
            s.page_buffer = None;
            s.band = None;
            s.rest = None;
            s.reading.take().and_then(|i| Some((i, s.books.get(i)?.key.clone())))
        })
        .flatten();
        let Some(app) = weak.upgrade() else { return };
        assistant::reset(&app);
        marks::closed(&app);
        listen::stop(&app);
        narration::closed(&app);
        media::closed(&app);
        tools::closed(&app);
        look::closed(&app);
        guide::closed(&app);
        if let Some((book, key)) = book {
            let progress = app.get_reader_progress();
            // A group's reading goes to the group, not to the book's own
            // progress.
            let personal = !connect::group_reading_closed(&app, progress);
            if personal {
                with_state(|s| {
                    if let Some(b) = s.books.get_mut(book) {
                        b.progress = progress;
                    }
                });
            }
            home::stopped(&app, book, &key, (progress > 0.0).then_some(progress), personal);
            if personal {
                connect::reading_closed(&app);
            }
        }
        // A book opened from the 3D shelf closes there.
        #[cfg(not(target_os = "android"))]
        {
            curl::reader_closed(&app);
            shelf::reader_closed(&app);
        }
    });

    let weak = app.as_weak();
    app.on_home_shown(move || {
        if let Some(app) = weak.upgrade() {
            home::refresh(&app);
            connect::feed_wanted(&app);
        }
    });

    let weak = app.as_weak();
    app.on_reader_scrolled(move |step| {
        let Some(app) = weak.upgrade() else { return };
        scrolled(&app, step > 0);
    });

    let weak = app.as_weak();
    app.on_reader_scroll_settled(move |offset| {
        let (reply, answer) = std::sync::mpsc::channel();
        with_state(|s| {
            s.rest = Some(offset);
            s.pages.send(PageCommand::Offset { offset, reply });
        });
        let weak = weak.clone();
        std::thread::spawn(move || {
            if let Ok((Some(place), marked)) = answer.recv() {
                let _ = weak.upgrade_in_event_loop(move |app| {
                    home::placed(place.clone());
                    reading::placed(&app, place, marked);
                });
            }
        });
    });

    let weak = app.as_weak();
    app.on_turn_page(move |step| {
        // A scrolling book moves a screen instead; read aloud, on to the
        // text below the part read.
        if let Some(app) = weak.upgrade()
            && app.get_reader_scrolling()
        {
            if step <= 0 || !app.global::<Aloud>().get_playing() {
                app.invoke_scroll_screen(step);
            } else if app.get_has_next_page() {
                app.invoke_read_on();
            } else {
                // The band below is not painted yet: the worker shows it,
                // from where this one ends, when it is.
                let whole = app.get_page_height();
                with_state(|s| {
                    let Some((_, after)) = s.steps.filter(|(_, after)| *after > 0.0) else { return };
                    s.pages.send(PageCommand::Turn(true));
                    s.turns_sent += 1;
                    let (reply, _) = std::sync::mpsc::channel();
                    s.pages.send(PageCommand::Offset { offset: (whole - after).max(0.0), reply });
                });
            }
            return;
        }
        let forward = step > 0;
        let shown = with_state(|s| {
            s.reading?;
            s.pages.send(PageCommand::Turn(forward));
            s.turns_sent += 1;
            // The page is painted already: it shows now, and the worker's
            // answer only confirms it.
            let page = s.ahead[usize::from(!forward)].take()?;
            s.ahead = [None, None];
            s.echo = Some(forward);
            Some(page)
        })
        .flatten();
        let (Some(page), Some(app)) = (shown, weak.upgrade()) else { return };
        #[cfg(not(target_os = "android"))]
        curl::page_arrived(&app, &page, Some(forward));
        show_ahead(&app, [None, None]);
        app.set_old_page(app.get_page());
        app.set_page(Image::from_rgba8_premultiplied(page));
        app.invoke_start_turn(forward);
    });

    let weak = app.as_weak();
    app.on_page_area(move |_, _| {
        if let Some(app) = weak.upgrade() {
            relayout(&app);
        }
    });

    let weak = app.as_weak();
    app.on_reading_changed(move || {
        if let Some(app) = weak.upgrade() {
            look::changed(&app);
            apply_reading_theme(&app);
            relayout(&app);
        }
    });

    let weak = app.as_weak();
    app.on_language_changed(move |index| {
        let lang = Lang::at(index);
        select_language(lang);
        with_state(|s| s.lang = lang);
        if let Some(app) = weak.upgrade() {
            app.set_swatch_names(swatch_names(lang));
            app.set_version(version_text(lang).into());
            refresh_texts(&app);
            fonts::show(&app);
            shortcuts::show(&app);
            // The series' cards and page say how many issues in words.
            curate::refresh(&app);
            discover::language_changed(&app);
            connect::language_changed(&app);
        }
    });

    let weak = app.as_weak();
    app.on_system_color_changed(move |_| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(colors) = with_state(|s| s.colors) {
            apply_system_colors(&app, colors);
        }
    });

    // Each edit, for the keyboard test, which reads it in the log; the
    // greeting on Home uses the name.
    let weak = app.as_weak();
    app.on_name_edited(move |text| {
        log::info!("name: {text}");
        if let Some(app) = weak.upgrade() {
            home::refresh(&app);
        }
    });

    app.on_open_link(|url| open_link(&url));

    let weak = app.as_weak();
    app.on_remove_book(move |index| {
        if let Some(app) = weak.upgrade() {
            remove_book(&app, index.max(0) as usize);
        }
    });

    let weak = app.as_weak();
    app.on_measure(move || {
        if let Some(app) = weak.upgrade() {
            bench::start(&app);
        }
    });

    #[cfg(not(target_os = "android"))]
    shelf::connect(app);
    #[cfg(windows)]
    update::connect(app);
}

fn select_language(lang: Lang) {
    // English is the language of the sources.
    let tag = if lang == Lang::En { "" } else { lang.tag() };
    if let Err(e) = slint::select_bundled_translation(tag) {
        log::error!("language {tag}: {e}");
    }
}

/// Texts made in Rust, in the current language.
fn refresh_texts(app: &App) {
    let Some((lang, ready, count, location, shown, fixed_page, lines)) = with_state(|s| {
        let lines = s.report.lines(s.lang.is_spanish());
        (s.lang, s.thumbnails_ready, s.books.len(), s.location, s.shown, s.fixed_page, lines)
    }) else {
        return;
    };
    let texts = lang.texts();
    app.set_library_subtitle(
        if ready { texts.books(count) } else { texts.preparing_covers.to_string() }.into(),
    );
    if let Some(location) = location {
        app.set_reader_location(location_text(lang, location, shown, fixed_page).into());
    }
    if app.get_results().row_count() > 0 {
        show_results(app, lines);
    }
    #[cfg(not(target_os = "android"))]
    shelf::update_texts(app);
    home::refresh(app);
}

/// "Page 3 of 12 in this part", or "Pages 3–4 of 12…" in a spread. In a
/// fixed-layout book, where each document is a page, "Page 3 of 40".
fn location_text(
    lang: Lang,
    (document, documents, page, pages): (usize, usize, usize, usize),
    shown: usize,
    fixed: bool,
) -> String {
    if fixed {
        return match (lang.is_spanish(), shown > 1) {
            (true, true) => format!("Págs. {document}–{} de {documents}", document + 1),
            (true, false) => format!("Pág. {document} de {documents}"),
            (false, true) => format!("Pages {document}–{} of {documents}", document + 1),
            (false, false) => format!("Page {document} of {documents}"),
        };
    }
    match (lang.is_spanish(), shown > 1) {
        (true, true) => format!("Págs. {page}–{} de {pages} en esta parte", page + 1),
        (true, false) => format!("Pág. {page} de {pages} en esta parte"),
        (false, true) => format!("Pages {page}–{} of {pages} in this part", page + 1),
        (false, false) => format!("Page {page} of {pages} in this part"),
    }
}

/// The reading themes' names, in their order.
fn swatch_names(lang: Lang) -> ModelRc<slint::SharedString> {
    let names: [&str; 5] = if lang.is_spanish() {
        ["Blanco", "Sepia", "Gris", "Oscuro", "Negro"]
    } else {
        ["White", "Sepia", "Gray", "Dark", "Black"]
    };
    ModelRc::new(VecModel::from(names.map(slint::SharedString::from).to_vec()))
}

pub(crate) fn show_results(app: &App, lines: Vec<(String, String)>) {
    app.set_results(ModelRc::new(VecModel::from(
        lines
            .into_iter()
            .map(|(label, value)| ResultLine { label: label.into(), value: value.into() })
            .collect::<Vec<_>>(),
    )));
}

/// Makes the thumbnails that are missing (the first start), on all cores
/// but one, while the grid shows placeholders.
fn make_thumbnails(app: &App, thumbnails: Thumbnails) {
    let Some(books) = with_state(|s| s.books.clone()) else { return };
    let weak = app.as_weak();
    std::thread::Builder::new()
        .name("thumbnails".into())
        .spawn(move || {
            let threads = device::cores().saturating_sub(1).max(1);
            let shown = std::sync::atomic::AtomicUsize::new(0);
            let progress = |done: usize| {
                // A few updates, not one per cover.
                if done >= shown.load(std::sync::atomic::Ordering::Relaxed) + 50 {
                    shown.store(done, std::sync::atomic::Ordering::Relaxed);
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        if let Some(lang) = with_state(|s| s.lang) {
                            let total = with_state(|s| s.books.len()).unwrap_or_default();
                            let text = format!("{} {done}/{total}", lang.texts().preparing_covers);
                            app.set_library_subtitle(text.into());
                        }
                    });
                }
            };
            let report = thumbnails.ensure(&books, threads, &progress);
            let _ = weak.upgrade_in_event_loop(move |app| thumbnails_made(&app, report));
        })
        .expect("a thread for thumbnails");
}

fn thumbnails_made(app: &App, report: std::io::Result<ThumbnailReport>) {
    match report {
        Ok(report) => {
            log::info!(
                "thumbnails: {} made in {:?}, {} already there, {} failed",
                report.made,
                report.elapsed,
                report.already_there,
                report.failed
            );
            with_state(|s| {
                s.thumbnails_ready = true;
                s.report.thumbnails = Some(report);
                s.covers.forget_requests();
            });
        }
        Err(e) => log::error!("thumbnails: {e}"),
    }
    app.set_covers_loading(false);
    refresh_texts(app);
    show_covers(app);
    #[cfg(not(target_os = "android"))]
    shelf::thumbnails_ready(app);
}

/// Asks for the covers around what the grid shows.
pub(crate) fn show_covers(app: &App) {
    let first = app.get_first_visible().max(0) as usize;
    let last = app.get_last_visible();
    // Before the first layout, a phone screen's worth.
    let last = if last < first as i32 { first + 30 } else { last as usize };
    with_state(|s| {
        let ask = s.covers.show(first, last);
        if !ask.is_empty() {
            s.loader.request(&ask);
        }
    });
}

fn cover_arrived(app: &App, id: usize, buffer: SharedPixelBuffer<Rgba8Pixel>) {
    let Some((model, dropped)) = with_state(|s| (s.model.clone(), s.covers.arrived(id))) else { return };
    let _ = app;
    if let Some(mut item) = model.row_data(id) {
        item.cover = Image::from_rgba8_premultiplied(buffer);
        item.has_cover = true;
        model.set_row_data(id, item);
    }
    for id in dropped {
        if let Some(mut item) = model.row_data(id) {
            item.cover = Image::default();
            item.has_cover = false;
            model.set_row_data(id, item);
        }
    }
}

/// Books came in: show them, make their covers and say what happened.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub(crate) fn books_imported(app: &App, results: Vec<library::Imported>) {
    let (mut added, mut already, mut failed, mut locked) = (0usize, 0usize, Vec::new(), Vec::new());
    let Some((lang, thumbnails)) = with_state(|s| {
        for result in results {
            match result {
                library::Imported::Added(mut book, from) => {
                    book.id = s.books.len();
                    curate::adopt(&mut book, Some(&from));
                    s.model.push(book_item(&book));
                    s.books.push(book);
                    added += 1;
                }
                library::Imported::AlreadyThere => already += 1,
                library::Imported::Locked(path, scheme) => {
                    log::info!("import {}: locked with {scheme}", path.display());
                    locked.push((path, scheme));
                }
                library::Imported::Failed(path, why) => {
                    log::warn!("import {}: {why}", path.display());
                    failed
                        .push(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                }
            }
        }
        s.thumbnails.set_books(&s.books);
        s.covers.resize(s.books.len());
        if added > 0 {
            s.thumbnails_ready = false;
        }
        (s.lang, s.thumbnails.clone())
    }) else {
        return;
    };
    let spanish = lang.is_spanish();
    let mut parts = Vec::new();
    if added > 0 {
        parts.push(match (spanish, added) {
            (true, 1) => "Se agregó 1 libro".to_string(),
            (true, n) => format!("Se agregaron {n} libros"),
            (false, 1) => "Added 1 book".to_string(),
            (false, n) => format!("Added {n} books"),
        });
    }
    if already > 0 {
        parts.push(match (spanish, already) {
            (true, 1) => "1 ya estaba en la biblioteca".to_string(),
            (true, n) => format!("{n} ya estaban en la biblioteca"),
            (false, 1) => "1 was already in the library".to_string(),
            (false, n) => format!("{n} were already in the library"),
        });
    }
    if !failed.is_empty() {
        let names = failed.join(", ");
        parts.push(if spanish {
            format!("No se pudo abrir: {names}")
        } else {
            format!("Couldn't open: {names}")
        });
    }
    if !parts.is_empty() {
        notify(app, parts.join(" · "));
    }
    if !locked.is_empty() {
        let books: Vec<ui::LockedBook> = locked
            .iter()
            .map(|(path, scheme)| ui::LockedBook {
                name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().into(),
                about: locked_about(scheme, spanish).into(),
            })
            .collect();
        app.set_locked_books(std::rc::Rc::new(slint::VecModel::from(books)).into());
        app.set_locked_shown(true);
    }
    if added > 0 {
        app.set_covers_loading(true);
        library_changed(app);
        make_thumbnails(app, thumbnails);
    }
}

/// Takes book `index` out of the library, and its copy off the disk.
pub(crate) fn remove_book(app: &App, index: usize) {
    let Some(Some((library, book))) = with_state(|s| Some((s.library.clone()?, s.books.get(index)?.clone())))
    else {
        return;
    };
    if let Err(e) = library.remove(&book.key) {
        log::error!("remove {}: {e}", book.key);
        return;
    }
    with_state(|s| {
        s.thumbnails.forget(&book.key);
        s.books.remove(index);
        for (id, b) in s.books.iter_mut().enumerate() {
            b.id = id;
        }
        s.model.remove(index);
        for row in index..s.model.row_count() {
            if let Some(mut item) = s.model.row_data(row) {
                item.id = row as i32;
                s.model.set_row_data(row, item);
            }
        }
        s.thumbnails.set_books(&s.books);
        s.covers.resize(s.books.len());
    });
    home::forget(&book.key);
    reading::forget(&book.key);
    curate::forget(&book.key);
    app.invoke_close_detail();
    let spanish = with_state(|s| s.lang.is_spanish()).unwrap_or(false);
    notify(
        app,
        if spanish {
            format!("Se quitó «{}»", book.title)
        } else {
            format!("Removed “{}”", book.title)
        },
    );
    library_changed(app);
}

/// The library has other books now: everything that shows them follows.
pub(crate) fn library_changed(app: &App) {
    app.set_library_empty(with_state(|s| s.books.is_empty()).unwrap_or(true));
    curate::refresh(app);
    series::scan(app);
    refresh_texts(app);
    show_covers(app);
    discover::library_changed(app);
    #[cfg(not(target_os = "android"))]
    shelf::library_changed(app);
}

/// Opens a web page in the system's browser.
pub(crate) fn open_link(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "android")))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "android")]
    let result = colophon_spike_ui::android_bridge::open_link(url)
        .then_some(())
        .ok_or_else(|| std::io::Error::other("no browser available"));
    if let Err(e) = result {
        log::warn!("open {url}: {e}");
    }
}

thread_local! {
    static NOTICE: slint::Timer = slint::Timer::default();
}

/// A short message at the bottom of the window, for a few seconds.
/// Which DRM locks a book, and the authorized app that opens it.
fn locked_about(scheme: &str, spanish: bool) -> String {
    match (scheme, spanish) {
        ("Adobe ADEPT", true) => {
            "DRM de Adobe. Se abre con Adobe Digital Editions o con la app de la tienda donde lo compraste.".into()
        }
        ("Adobe ADEPT", false) => {
            "Adobe DRM. It opens in Adobe Digital Editions, or in the app of the store you bought it from.".into()
        }
        ("Readium LCP", true) => {
            "DRM LCP, de bibliotecas y algunas tiendas. Se abre con Thorium Reader o con la app de tu biblioteca o tienda.".into()
        }
        ("Readium LCP", false) => {
            "LCP DRM, used by libraries and some stores. It opens in Thorium Reader, or in your library's or store's app.".into()
        }
        ("Apple FairPlay", true) => "DRM de Apple. Se abre en Apple Books.".into(),
        ("Apple FairPlay", false) => "Apple DRM. It opens in Apple Books.".into(),
        (_, true) => "Tiene DRM. Se abre con la app de la tienda donde lo compraste.".into(),
        (_, false) => "It has DRM. It opens in the app of the store you bought it from.".into(),
    }
}

pub(crate) fn notify(app: &App, text: String) {
    app.set_notice(text.into());
    app.set_notice_shown(true);
    let weak = app.as_weak();
    NOTICE.with(|timer| {
        timer.start(slint::TimerMode::SingleShot, Duration::from_millis(4500), move || {
            if let Some(app) = weak.upgrade() {
                app.set_notice_shown(false);
            }
        });
    });
}

pub(crate) fn pixel_buffer(pixels: &Pixels) -> SharedPixelBuffer<Rgba8Pixel> {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(pixels.width, pixels.height);
    buffer.make_mut_bytes().copy_from_slice(&pixels.rgba);
    buffer
}

pub(crate) fn open_reader(app: &App, index: usize) {
    open_reader_as(app, index, None);
}

/// Opens the book at `index`: where the reader left it, or with
/// `Some(progress)`, at a group's place in it.
pub(crate) fn open_reader_as(app: &App, index: usize, group: Option<f32>) {
    // Comics, PDFs and DjVu open in the viewer of pages.
    let kind = with_state(|s| s.books.get(index).map(Book::kind)).flatten();
    if matches!(kind, Some(Kind::Comic | Kind::Pdf | Kind::Djvu)) {
        app.set_reading(false);
        series::opened(app, index);
        pictures::open(app, index);
        return;
    }
    // Audiobooks, in the player.
    if kind == Some(Kind::Audio) {
        listening::open(app, index);
        return;
    }
    let Some((path, title, key)) = with_state(|s| {
        let book = s.books.get(index)?;
        Some((book.epub()?.to_path_buf(), book.title.clone(), book.key.clone()))
    })
    .flatten() else {
        return;
    };
    app.set_reading(true);
    app.set_page(Image::default());
    app.set_old_page(Image::default());
    show_ahead(app, [None, None]);
    app.set_reader_title(title.into());
    app.set_reader_location("".into());
    app.set_reader_progress(0.0);
    app.set_reader_rtl(false);
    app.set_reader_fixed(false);
    app.set_reader_fixed_spreads(0);
    // The book's own look, if it has one, before the first layout.
    look::opened(app, &key);
    tools::opened(app);
    let settings = reading_settings(app);
    let path_for_guide = path.clone();
    narration::opened(app, path.clone());
    // Where the book was left, if it was; a group's reading has its own
    // place.
    let at = if group.is_some() { None } else { home::place(&key) };
    let spread = app.get_reader_spread();
    app.set_reader_scrolling(false);
    with_state(|s| {
        s.reading = Some(index);
        s.location = None;
        s.told_horizontal = false;
        s.band = None;
        s.ahead_bands = [None, None];
        s.page_buffer = None;
        s.rest = None;
        // Without a saved place, the saved share of the book will do.
        let progress = match group {
            Some(progress) => Some(progress).filter(|p| *p > 0.0),
            None => home::progress(&key).filter(|p| at.is_none() && *p > 0.0),
        };
        s.pages.send(PageCommand::Open { path, settings, at, spread });
        if let Some(progress) = progress {
            s.pages.send(PageCommand::GoTo(colophon_spike_ui::worker::Target::Progress(progress)));
        }
    });
    reading::opened(app, &key);
    marks::opened(app, &key);
    guide::opened(app, path_for_guide);
    assistant::reset(app);
    home::started(&key, group.is_none());
    if group.is_none() {
        connect::personal_reading();
    }
}

/// The version CI built, like v0.2.42, for Settings.
fn version_text(lang: Lang) -> String {
    match (option_env!("COLOPHON_VERSION"), lang.is_spanish()) {
        (Some(version), _) => format!("v{version}"),
        (None, true) => "Versión de desarrollo".into(),
        (None, false) => "Development build".into(),
    }
}

/// Whether every word of a settings search starts a word of `text`,
/// whatever the case and the accents: "tema" finds "Tema", not "sistema".
fn setting_matches(text: &str, query: &str) -> bool {
    let fold = |s: &str| s.chars().map(colophon_spike_ui::pages::fold).collect::<String>();
    let text = fold(text);
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    fold(query).split_whitespace().all(|asked| words.iter().any(|word| word.starts_with(asked)))
}

/// Opens `dir` in the system's file manager.
fn open_folder(dir: &std::path::Path) {
    #[cfg(windows)]
    let program = "explorer";
    #[cfg(not(windows))]
    let program = "xdg-open";
    if let Err(e) = std::process::Command::new(program).arg(dir).spawn() {
        log::warn!("could not open {}: {e}", dir.display());
    }
}

/// The reader's typography for its page area, in the current settings.
pub(crate) fn reading_settings(app: &App) -> colophon_spike_ui::Settings {
    let width = app.get_page_width().max(200.0);
    let height = app.get_page_height().max(200.0);
    let theme = ReadingTheme::ALL[app.get_reading_theme().clamp(0, 4) as usize];
    // Each page of a spread gets half the area.
    let width = if app.get_reader_spread() { width / 2.0 } else { width };
    let mut settings = settings_for(width, height, app.window().scale_factor(), app.get_font_size(), theme);
    // The part and the time left have lines of their own above and below
    // the page: little margin there.
    settings.margin_top = 10.0;
    settings.margin_bottom = 14.0;
    settings.page_height = (height - settings.margin_top - settings.margin_bottom).max(160.0);
    settings.line_height = [1.35, 1.55, 1.8][app.get_line_spacing().clamp(0, 2) as usize];
    settings.font_family = match app.get_reading_font() {
        1 => Some(colophon_spike_ui::READING_FONTS[0].to_string()),
        2 => Some(colophon_spike_ui::READING_FONTS[1].to_string()),
        // One the reader brought.
        3 => Some(app.global::<ui::Fonts>().get_chosen().to_string()).filter(|f| !f.is_empty()),
        _ => None,
    };
    settings.justify = app.get_justify();
    settings.hyphenate = app.get_justify();
    let tools = app.global::<Tools>();
    settings.indent = [None, Some(0.0), Some(1.0), Some(2.0)][tools.get_indent().clamp(0, 3) as usize];
    settings.paragraph_spacing =
        [None, Some(0.0), Some(0.5), Some(1.0)][tools.get_paragraph().clamp(0, 3) as usize];
    settings.letter_spacing = [0.0, 0.03, 0.06][tools.get_letters().clamp(0, 2) as usize];
    settings.word_spacing = [0.0, 0.1, 0.25][tools.get_words().clamp(0, 2) as usize];
    settings.scroll = app.get_reading_scroll();
    settings
}

/// The page area or the typography changed: lay out again, in place.
pub(crate) fn relayout(app: &App) {
    if with_state(|s| s.reading.is_some()) != Some(true) {
        return;
    }
    let settings = reading_settings(app);
    let spread = app.get_reader_spread();
    with_state(|s| {
        s.pages.send(PageCommand::Spread(spread));
        s.pages.send(PageCommand::Settings(settings));
    });
}

pub(crate) fn apply_reading_theme(app: &App) {
    let theme = ReadingTheme::ALL[app.get_reading_theme().clamp(0, 4) as usize];
    let colors = theme.colors();
    app.set_paper(color(colors.background));
    app.set_ink(color(colors.text));
    // The reader's cards and panels in the page's colors.
    let leaf = app.global::<Leaf>();
    leaf.set_paper(color(colors.background));
    leaf.set_ink(color(colors.text));
    let [r, g, b] = [colors.background.r, colors.background.g, colors.background.b].map(f32::from);
    leaf.set_dark(0.2126 * r + 0.7152 * g + 0.0722 * b < 128.0);
}

fn page_arrived(app: &App, event: PageEvent, buffer: SharedPixelBuffer<Rgba8Pixel>) {
    // A page painted ahead waits beside the one on screen.
    if let Some(forward) = event.ahead {
        let Some(ahead) = with_state(|s| {
            s.reading?;
            // Scrolling, only a band beside the one at the top of the view.
            if event.scroll.is_some() && (event.turns != s.turns_sent || s.band != Some(event.view)) {
                return None;
            }
            s.ahead[usize::from(!forward)] = Some(buffer);
            s.ahead_bands[usize::from(!forward)] = Some(event.band);
            s.ahead_steps[usize::from(!forward)] = event.steps;
            Some(s.ahead.clone())
        })
        .flatten() else {
            return;
        };
        show_ahead(app, ahead);
        return;
    }
    // A page for a book closed since is of no use.
    let Some((lang, reading, echo, tell_horizontal, kept, repainted)) = with_state(|s| {
        s.location = Some(event.location);
        s.shown = event.shown;
        s.fixed_page = event.fixed_page;
        let tell_horizontal = event.horizontal && !s.told_horizontal;
        s.told_horizontal |= event.horizontal;
        s.pages_painted += 1;
        if s.measuring {
            s.report.page_latency.push(ms(event.latency));
        }
        // Scrolling, the view moves on before the worker: the band it sends
        // for a turn shows already, and while it has turns to catch up
        // with, its band is behind the view.
        let kept = event.scroll.is_some()
            && (event.turns < s.turns_sent || (event.forward.is_some() && s.band == Some(event.band)));
        // The band at the top painted again, where the worker had it: the
        // new picture, and the view stays.
        let repainted = !kept
            && event.scroll.is_some()
            && event.forward.is_none()
            && event.turns == s.turns_sent
            && s.band == Some(event.band)
            && event.scroll == s.rest;
        if repainted {
            s.page_buffer = Some(buffer.clone());
        } else if !kept {
            // What was painted ahead was for the page before.
            s.ahead = [None, None];
            s.ahead_bands = [None, None];
            s.ahead_steps = [None, None];
            s.band = Some(event.band);
            s.steps = event.steps;
            s.page_buffer = Some(buffer.clone());
            s.rest = event.scroll;
        }
        (s.lang, s.reading.is_some(), s.echo.take(), tell_horizontal, kept, repainted)
    }) else {
        return;
    };
    if !reading {
        return;
    }
    if tell_horizontal {
        notify(
            app,
            match lang.is_spanish() {
                true => "Este libro está escrito en vertical. Por ahora, Colophon lo muestra en horizontal.",
                false => "This book is written vertically. Colophon shows it horizontally for now.",
            }
            .to_string(),
        );
    }
    if !kept && !repainted {
        show_ahead(app, [None, None]);
    }
    home::turned(event.place.clone());
    reading::page_arrived(app, &event);
    marks::page_changed(app);
    listen::page_shown(app, event.location);
    let image = Image::from_rgba8_premultiplied(buffer.clone());
    app.set_reader_scrolling(event.scroll.is_some());
    if let Some(offset) = event.scroll {
        // A band of the column: at the top of the view, scrolled as the
        // worker says (to the start of a part, a bookmark, a match).
        app.set_reader_pixel_ratio(app.window().scale_factor());
        if repainted {
            app.set_page(image);
        } else if !kept {
            app.set_page(image);
            show_steps(app, event.steps);
            app.set_reader_scroll_y(-offset);
        }
    } else if event.forward.is_some() && event.forward == echo {
        // The turn showed this page already: no second turn. (Several
        // quick turns paint only the last page, which then just shows.)
        app.set_page(image);
    } else {
        #[cfg(not(target_os = "android"))]
        curl::page_arrived(app, &buffer, event.forward);
        app.set_old_page(app.get_page());
        app.set_page(image);
        if let Some(forward) = event.forward {
            app.invoke_start_turn(forward);
        }
    }
    app.set_reader_title(connect::reader_title(event.title).into());
    app.set_reader_fixed(event.fixed.is_some());
    app.set_reader_fixed_spreads(match event.fixed {
        Some(colophon_epub::rendition::Spreads::Both) => 2,
        Some(colophon_epub::rendition::Spreads::Landscape) => 1,
        _ => 0,
    });
    app.set_reader_location(location_text(lang, event.location, event.shown, event.fixed_page).into());
    app.set_reader_progress(event.progress);
    app.set_reader_rtl(event.rtl);
}

/// Scrolling, the band at the top of the view left it (`forward`), or the
/// one before came down to it: the images move along at once, and the page
/// worker follows.
fn scrolled(app: &App, forward: bool) {
    let moved = with_state(|s| {
        s.reading?;
        let side = usize::from(!forward);
        let incoming = s.ahead[side].take()?;
        let band = s.ahead_bands[side].take();
        // The band that was at the top is beside the new one, on the
        // other side.
        s.ahead[1 - side] = s.page_buffer.replace(incoming.clone());
        s.ahead_bands[1 - side] = std::mem::replace(&mut s.band, band);
        let steps = s.ahead_steps[side].take();
        s.ahead_steps[1 - side] = std::mem::replace(&mut s.steps, steps);
        s.turns_sent += 1;
        s.pages.send(PageCommand::Turn(forward));
        // A turn takes the worker to the top of the band.
        s.rest = Some(0.0);
        Some((incoming, s.ahead.clone(), steps))
    })
    .flatten();
    let Some((page, ahead, steps)) = moved else { return };
    app.set_page(Image::from_rgba8_premultiplied(page));
    show_steps(app, steps);
    show_ahead(app, ahead);
}

/// Scrolling: where the bands beside the one at the top of the view start.
fn show_steps(app: &App, steps: Option<(f32, f32)>) {
    let whole = app.get_page_height();
    let (before, after) = steps.unwrap_or((whole, whole));
    app.set_reader_previous_at(before);
    app.set_reader_next_at(after);
}

/// The pages painted ahead, for the reader to drag in: forward, then back.
fn show_ahead(app: &App, ahead: [Option<SharedPixelBuffer<Rgba8Pixel>>; 2]) {
    let [next, previous] = ahead;
    app.set_has_next_page(next.is_some());
    app.set_has_previous_page(previous.is_some());
    app.set_next_page(next.map(Image::from_rgba8_premultiplied).unwrap_or_default());
    app.set_previous_page(previous.map(Image::from_rgba8_premultiplied).unwrap_or_default());
}

fn apply_system_colors(app: &App, colors: SystemColors) {
    let seed = match colors.accent {
        Some(accent) if app.get_system_color() => accent,
        _ => theme::DEFAULT_SEED,
    };
    let theme = app.global::<Theme>();
    theme.set_system_accent(app.get_system_color() && colors.accent.is_some());
    theme.set_light(scheme(&theme::Scheme::from_seed(seed, Mode::Light)));
    theme.set_dark_scheme(scheme(&theme::Scheme::from_seed(seed, Mode::Dark)));
    theme.set_portal_scheme(match colors.prefers_dark {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    });
}

/// Records frames for the measurements, and the first one for the start;
/// on the desktop it also draws the 3D books, with Slint's own device.
fn watch_frames(app: &App) {
    let draw_start = Cell::new(None::<Instant>);
    #[cfg(not(target_os = "android"))]
    let weak = app.as_weak();
    let result = app.window().set_rendering_notifier(move |state, graphics_api| match state {
        RenderingState::RenderingSetup => {
            // The Skia surface Slint picked: wgpu first (Vulkan, or
            // Direct3D 12 on Windows), then OpenGL. On the desktop the app
            // asks for wgpu, and Slint lends its device.
            let api = match graphics_api {
                slint::GraphicsAPI::NativeOpenGL { .. } => "OpenGL".to_string(),
                #[cfg(not(target_os = "android"))]
                slint::GraphicsAPI::WGPU30 { device, queue, .. } => {
                    curl::setup(device.clone(), queue.clone());
                    shelf::setup(device.clone(), queue.clone())
                }
                _ if cfg!(windows) => "wgpu, Direct3D 12".to_string(),
                _ => "wgpu, Vulkan".to_string(),
            };
            log::info!("renderer: Skia on {api}");
            #[cfg(not(target_os = "android"))]
            if let Some(app) = weak.upgrade() {
                pace::log_refresh_rate(&app);
            }
            with_state(|s| s.report.framework = format!("Slint 1.19.1 · Skia ({api})"));
            #[cfg(not(target_os = "android"))]
            if let Some(app) = weak.upgrade() {
                // With a device the books can stand in 3D.
                shelf::update_style(&app);
                shelf::update_texts(&app);
                app.set_curl_available(curl::available());
            }
        }
        RenderingState::BeforeRendering => {
            draw_start.set(Some(Instant::now()));
            #[cfg(not(target_os = "android"))]
            if let Some(app) = weak.upgrade() {
                shelf::before_rendering(&app);
                curl::before_rendering(&app);
            }
        }
        RenderingState::RenderingTeardown => {
            #[cfg(not(target_os = "android"))]
            {
                shelf::teardown();
                curl::teardown();
            }
        }
        RenderingState::AfterRendering => {
            let now = Instant::now();
            let draw = draw_start.take().map_or(Duration::ZERO, |start| now - start);
            with_state(|s| {
                if !s.first_frame_seen {
                    s.first_frame_seen = true;
                    s.report.since_main = Some(s.started.elapsed());
                    s.report.since_process = device::since_process_start();
                    log::info!(
                        "first frame: {:?} since the app's code started, {:?} since the process started",
                        s.report.since_main,
                        s.report.since_process
                    );
                }
                if s.recording {
                    s.frames.record(now, draw);
                }
            });
            #[cfg(not(target_os = "android"))]
            if let Some(app) = weak.upgrade()
                && app.window().has_active_animations()
            {
                app.window().request_redraw();
                pace::next_frame(&app);
            }
        }
        _ => {}
    });
    if let Err(e) = result {
        log::error!("no frame timing: {e}");
    }
}

/// Slint paces an animation's frames with a timer at the display's refresh
/// rate. Windows reports some displays at 1 Hz, the value its documentation
/// gives for "the hardware's default" (virtual machines, basic display
/// drivers; GitHub's Windows machines among them), and Slint then drew one
/// frame a second: an animation showed its first frame and its last. So while
/// something moves, the app asks winit for the next frame itself, at 60 Hz.
#[cfg(not(target_os = "android"))]
mod pace {
    use super::App;
    use slint::ComponentHandle;
    use slint::winit_030::WinitWindowAccessor;
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    /// A little longer than a frame at 60 Hz, so that where Slint paces
    /// well its frame comes first, and this one is skipped.
    const WAIT: Duration = Duration::from_millis(18);
    const RECENT: Duration = Duration::from_millis(12);

    thread_local! {
        static NEXT: slint::Timer = slint::Timer::default();
        static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    /// Called after each frame drawn while something moves.
    pub fn next_frame(app: &App) {
        LAST.with(|last| last.set(Some(Instant::now())));
        NEXT.with(|timer| {
            if timer.running() {
                return;
            }
            let weak = app.as_weak();
            timer.start(slint::TimerMode::SingleShot, WAIT, move || {
                let recent = LAST.with(Cell::get).is_some_and(|at| at.elapsed() < RECENT);
                if !recent && let Some(app) = weak.upgrade() {
                    app.window().with_winit_window(|window| window.request_redraw());
                }
            });
        });
    }

    pub fn log_refresh_rate(app: &App) {
        let rate = app
            .window()
            .with_winit_window(|window| window.current_monitor().and_then(|m| m.refresh_rate_millihertz()))
            .flatten();
        match rate {
            Some(millihertz) => log::info!("display refresh rate: {:.1} Hz", f64::from(millihertz) / 1000.0),
            None => log::info!("display refresh rate: unknown"),
        }
    }
}

fn book_item(book: &Book) -> BookItem {
    BookItem {
        id: book.id as i32,
        title: book.title.as_str().into(),
        author: book.author.as_str().into(),
        year: i32::from(book.year),
        progress: book.progress,
        cover: Image::default(),
        has_cover: false,
        placeholder: placeholder(book),
        real: book.is_real(),
    }
}

/// A muted color per book, while its cover loads.
fn placeholder(book: &Book) -> slint::Color {
    let (r, g, b) = book.placeholder();
    slint::Color::from_rgb_u8(r, g, b)
}

fn color(c: theme::Color) -> slint::Color {
    slint::Color::from_rgb_u8(c.r, c.g, c.b)
}

fn scheme(s: &theme::Scheme) -> ui::Scheme {
    ui::Scheme {
        primary: color(s.primary),
        on_primary: color(s.on_primary),
        primary_container: color(s.primary_container),
        on_primary_container: color(s.on_primary_container),
        secondary_container: color(s.secondary_container),
        on_secondary_container: color(s.on_secondary_container),
        tertiary_container: color(s.tertiary_container),
        on_tertiary_container: color(s.on_tertiary_container),
        surface: color(s.surface),
        on_surface: color(s.on_surface),
        on_surface_variant: color(s.on_surface_variant),
        surface_container_low: color(s.surface_container_low),
        surface_container: color(s.surface_container),
        surface_container_high: color(s.surface_container_high),
        surface_container_highest: color(s.surface_container_highest),
        outline: color(s.outline),
        outline_variant: color(s.outline_variant),
        inverse_surface: color(s.inverse_surface),
        inverse_on_surface: color(s.inverse_on_surface),
        scrim: color(s.scrim),
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)] // `no_mangle`: the glue looks this symbol up by name.
#[unsafe(no_mangle)]
fn android_main(android: slint::android::AndroidApp) {
    use slint::android::android_activity::{MainEvent, PollEvent};

    let started = Instant::now();
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("colophon")
            .with_filter(
                android_logger::FilterBuilder::new().parse("info,xml5ever=error,i_slint_core=debug").build(),
            ),
    );
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
    // Before Slint: the system's picker, "Open with", brightness and the
    // like, through the app's own Java helper.
    colophon_spike_ui::android_bridge::init(&android);

    let books = device::android::bundled_books(&android);
    let cache = device::android::cache_dir(&android);
    let accent = colophon_spike_ui::accent::android::accent(&android);
    log::info!("{} bundled books; system accent {accent:?}", books.len());
    // The reader's own library, in the app's private storage.
    let library = android.internal_data_path().map(|dir| dir.join("colophon"));
    if library.is_none() {
        log::error!("no private storage: the test library instead");
    }
    let listener_app = android.clone();
    let init = slint::android::init_with_event_listener(android, move |event| {
        // Android can reclaim a paused process without closing the reader.
        // Persist the current page before returning control to the system.
        if matches!(event, PollEvent::Main(MainEvent::Pause | MainEvent::Resume { .. }))
            && let Some(app) = APP.with(|weak| weak.borrow().upgrade())
        {
            if matches!(event, PollEvent::Main(MainEvent::Pause)) {
                prefs::save(&app);
                let key = with_state(|s| s.books.get(s.reading?).map(|b| b.key.clone())).flatten();
                home::pause(key.as_deref(), app.get_reader_progress());
            } else {
                home::resume();
                connect::sync(&app);
            }
        }
        // A new wallpaper changes the palette; the manifest keeps the
        // activity through it, so read the accent again.
        if let PollEvent::Main(MainEvent::ConfigChanged { .. }) = event {
            let accent = colophon_spike_ui::accent::android::accent(&listener_app);
            system_colors_changed(SystemColors { accent, prefers_dark: None });
        }
    });
    if let Err(e) = init {
        log::error!("Slint on Android: {e}");
        device::android::exit();
    }
    // Books the app was opened with: copied on a thread of their own, so a
    // large file does not hold the start.
    std::thread::spawn(|| {
        let paths = colophon_spike_ui::android_bridge::opened_with();
        if !paths.is_empty() {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = APP.with(|weak| weak.borrow().upgrade()) {
                    import::import_copies(&app, paths);
                }
            });
        }
    });
    let launch = Launch {
        library,
        open: Vec::new(),
        books,
        cache,
        started,
        colors: SystemColors { accent, prefers_dark: None },
        framework: "Slint 1.19.1 · Skia".into(),
        window: None,
    };
    if let Err(e) = run(launch) {
        log::error!("{e}");
    }
    // The system destroyed the activity: leave, as the reader of
    // experiment A does, so that the next start gets a fresh process.
    log::info!("leaving");
    device::android::exit();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_search_matches_word_starts() {
        assert!(setting_matches("Color de página", "pagina"));
        assert!(setting_matches("Tema de lectura", "TEMA lect"));
        assert!(!setting_matches("Color del sistema", "tema"));
        assert!(setting_matches("Anything", ""));
    }
}
