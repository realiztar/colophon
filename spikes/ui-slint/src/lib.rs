//! Phase 0, experiment B: the test app in Slint, for desktop and Android.
//!
//! The screens are in `ui/*.slint`; this crate feeds them: the library and
//! its covers, the pages of the engine from experiment A, the colors of the
//! system and of the covers (experiment C), and the measurements.

mod bench;
#[cfg(not(target_os = "android"))]
mod curl;
mod home;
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
use colophon_spike_ui::catalog::{self, Book};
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

use ui::{App, BookItem, ResultLine, Swatch, Theme};

/// What the platform hands the app at start.
#[derive(Debug)]
pub struct Launch {
    pub books: Vec<PathBuf>,
    /// Folder for the cover thumbnails.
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
    /// Pages painted since the measurements asked for them.
    pages_painted: usize,
    measuring: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` with the app's state, unless it is in use: callbacks must not
/// call back into Slint code that calls Rust again while they hold it.
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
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
    select_language(Lang::Es);

    let books = catalog::library(&launch.books);
    let model = Rc::new(VecModel::from(books.iter().map(book_item).collect::<Vec<_>>()));
    home::load(&launch.cache, &model);
    app.set_books(ModelRc::from(model.clone()));
    app.set_covers_loading(true);
    // The measurements start at once: no intro for them.
    app.set_intro_enabled(device::autorun().is_none());
    app.set_library_subtitle(Lang::Es.texts().preparing_covers.into());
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

    let thumbnails = Thumbnails::new(&launch.cache);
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
            books,
            model,
            thumbnails: thumbnails.clone(),
            thumbnails_ready: false,
            loader,
            pages,
            lang: Lang::Es,
            colors: launch.colors,
            report,
            frames: FrameLog::new(),
            recording: false,
            started: launch.started,
            first_frame_seen: false,
            reading: None,
            location: None,
            pages_painted: 0,
            measuring: false,
        });
    });
    apply_system_colors(&app, launch.colors);
    home::refresh(&app);
    make_thumbnails(&app, thumbnails);
    connect(&app);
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
            s.reading.take()
        })
        .flatten();
        let Some(app) = weak.upgrade() else { return };
        if let Some(book) = book {
            let progress = app.get_reader_progress();
            home::stopped(&app, book, (progress > 0.0).then_some(progress));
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
        }
    });

    app.on_turn_page(|step| {
        with_state(|s| {
            if s.reading.is_some() {
                s.pages.send(PageCommand::Turn(step > 0));
            }
        });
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
            apply_reading_theme(&app);
            relayout(&app);
        }
    });

    let weak = app.as_weak();
    app.on_language_changed(move |index| {
        let lang = if index == 0 { Lang::Es } else { Lang::En };
        select_language(lang);
        with_state(|s| s.lang = lang);
        if let Some(app) = weak.upgrade() {
            refresh_texts(&app);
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
    let tag = if lang == Lang::Es { "es" } else { "" };
    if let Err(e) = slint::select_bundled_translation(tag) {
        log::error!("language {tag}: {e}");
    }
}

/// Texts made in Rust, in the current language.
fn refresh_texts(app: &App) {
    let Some((lang, ready, count, location, lines)) = with_state(|s| {
        (s.lang, s.thumbnails_ready, s.books.len(), s.location, s.report.lines(s.lang.is_spanish()))
    }) else {
        return;
    };
    let texts = lang.texts();
    app.set_library_subtitle(
        if ready { texts.books(count) } else { texts.preparing_covers.to_string() }.into(),
    );
    if let Some(location) = location {
        app.set_reader_location(location_text(lang, location).into());
    }
    if app.get_results().row_count() > 0 {
        show_results(app, lines);
    }
    #[cfg(not(target_os = "android"))]
    shelf::update_texts(app);
    home::refresh(app);
}

fn location_text(lang: Lang, (document, documents, page, pages): (usize, usize, usize, usize)) -> String {
    let part = if lang.is_spanish() { "parte" } else { "part" };
    format!("{} · {part} {document}/{documents}", lang.texts().page(page, pages))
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
                            let text =
                                format!("{} {done}/{}", lang.texts().preparing_covers, catalog::LIBRARY_SIZE);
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
fn show_covers(app: &App) {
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

pub(crate) fn pixel_buffer(pixels: &Pixels) -> SharedPixelBuffer<Rgba8Pixel> {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(pixels.width, pixels.height);
    buffer.make_mut_bytes().copy_from_slice(&pixels.rgba);
    buffer
}

pub(crate) fn open_reader(app: &App, index: usize) {
    let Some((path, title)) = with_state(|s| {
        let book = s.books.get(index)?;
        Some((book.epub()?.to_path_buf(), book.title.clone()))
    })
    .flatten() else {
        return;
    };
    app.set_reading(true);
    app.set_page(Image::default());
    app.set_old_page(Image::default());
    app.set_reader_title(title.into());
    app.set_reader_location("".into());
    app.set_reader_progress(0.0);
    let settings = reading_settings(app);
    // Where the book was left, if it was.
    let at = home::place(index);
    with_state(|s| {
        s.reading = Some(index);
        s.location = None;
        s.pages.send(PageCommand::Open { path, settings, at });
    });
    home::started(index);
}

/// The reader's typography for its page area, in the current settings.
fn reading_settings(app: &App) -> colophon_spike_ui::Settings {
    let width = app.get_page_width().max(200.0);
    let height = app.get_page_height().max(200.0);
    let theme = ReadingTheme::ALL[app.get_reading_theme().clamp(0, 4) as usize];
    settings_for(width, height, app.window().scale_factor(), app.get_font_size(), theme)
}

/// The page area or the typography changed: lay out again, in place.
fn relayout(app: &App) {
    if with_state(|s| s.reading.is_some()) != Some(true) {
        return;
    }
    let settings = reading_settings(app);
    with_state(|s| s.pages.send(PageCommand::Settings(settings)));
}

fn apply_reading_theme(app: &App) {
    let theme = ReadingTheme::ALL[app.get_reading_theme().clamp(0, 4) as usize];
    let colors = theme.colors();
    app.set_paper(color(colors.background));
    app.set_ink(color(colors.text));
}

fn page_arrived(app: &App, event: PageEvent, buffer: SharedPixelBuffer<Rgba8Pixel>) {
    // A page for a book closed since is of no use.
    let Some((lang, reading)) = with_state(|s| {
        s.location = Some(event.location);
        s.pages_painted += 1;
        if s.measuring {
            s.report.page_latency.push(ms(event.latency));
        }
        (s.lang, s.reading.is_some())
    }) else {
        return;
    };
    if !reading {
        return;
    }
    home::turned(event.place.clone());
    #[cfg(not(target_os = "android"))]
    curl::page_arrived(app, &buffer, event.forward);
    let image = Image::from_rgba8_premultiplied(buffer);
    app.set_old_page(app.get_page());
    app.set_page(image);
    app.set_reader_title(event.title.into());
    app.set_reader_location(location_text(lang, event.location).into());
    app.set_reader_progress(event.progress);
    if let Some(forward) = event.forward {
        app.invoke_start_turn(forward);
    }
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

    let books = device::android::bundled_books(&android);
    let cache = device::android::cache_dir(&android);
    let accent = colophon_spike_ui::accent::android::accent(&android);
    log::info!("{} bundled books; system accent {accent:?}", books.len());
    let listener_app = android.clone();
    let init = slint::android::init_with_event_listener(android, move |event| {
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
    let launch = Launch {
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
