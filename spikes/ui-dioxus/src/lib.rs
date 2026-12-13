//! Phase 0, experiment B: the test app in Dioxus Native, for desktop and
//! Android.
//!
//! The same app as `spikes/ui-slint`, written the way Dioxus is: components
//! in `rsx!` with HTML and CSS, laid out and painted by Blitz, the engine
//! the reader already uses (experiment A). This crate opens the window
//! itself (`shell`) to time frames and serve the covers, and draws the
//! reader's pages with a custom Blitz widget (`page`).

mod app;
mod bench;
mod page;
mod screens;
mod shell;
mod timer;

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use colophon_spike_ui::accent::SystemColors;
use colophon_spike_ui::catalog::{self, Book};
use colophon_spike_ui::covers::{ThumbnailReport, Thumbnails};
use colophon_spike_ui::device;
use colophon_spike_ui::frames::FrameLog;
use colophon_spike_ui::report::Report;
use colophon_spike_ui::theme::{self, Mode};
use colophon_spike_ui::worker::{PageEvent, PageWorker};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// What the platform hands the app at start.
#[derive(Debug)]
pub struct Launch {
    pub books: Vec<PathBuf>,
    /// Folder for the cover thumbnails.
    pub cache: PathBuf,
    /// When the app's own code started.
    pub started: Instant,
    pub colors: SystemColors,
    /// "Dioxus Native 0.8 · Skia" and the like, for the report.
    pub framework: String,
    /// Window size on the desktop, in CSS px.
    pub window: (f64, f64),
}

/// News for the interface from other threads.
#[derive(Debug)]
pub(crate) enum Message {
    /// Thumbnails made so far, on the first start.
    Thumbnails(usize),
    ThumbnailsMade(std::io::Result<ThumbnailReport>),
    Page(PageEvent),
    PageError(String),
    /// A cover's schemes, light and dark, and the time they took.
    CoverScheme {
        book: usize,
        light: theme::Scheme,
        dark: theme::Scheme,
        elapsed: Duration,
    },
    /// The desktop's colors changed. Android reads them again on each
    /// configuration change instead.
    #[cfg_attr(target_os = "android", allow(dead_code))]
    SystemColors(SystemColors),
}

/// The app's state that the screens do not show: the books, the threads
/// that work for it and the measurements. The screens' state is in
/// `app::Ui`, in Dioxus signals.
pub(crate) struct State {
    pub thumbnails: Thumbnails,
    pub pages: PageWorker,
    pub messages: UnboundedSender<Message>,
    pub report: Report,
    pub frames: FrameLog,
    pub recording: bool,
    pub started: Instant,
    pub first_frame_seen: bool,
    /// The settings of the pages being shown, to lay out again only when
    /// they change.
    pub page_settings: Option<colophon_spike_ui::Settings>,
    /// Pages painted since the start, which the measurements wait for.
    pub pages_painted: usize,
    pub measuring: bool,
    pub launch_colors: SystemColors,
    pub window: (f64, f64),
}

/// The library, the same for the whole run.
static BOOKS: std::sync::OnceLock<Vec<Book>> = std::sync::OnceLock::new();

pub(crate) fn books() -> &'static [Book] {
    BOOKS.get().map_or(&[], Vec::as_slice)
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static MESSAGES: RefCell<Option<UnboundedReceiver<Message>>> = const { RefCell::new(None) };
}

/// Runs `f` with the app's state, unless it is in use (a reentrant call,
/// logged) or gone.
pub(crate) fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|state| match state.try_borrow_mut() {
        Ok(mut state) => state.as_mut().map(f),
        Err(_) => {
            log::error!("state already in use");
            None
        }
    })
}

/// The receiving end of the messages, for the root component, once.
pub(crate) fn take_messages() -> Option<UnboundedReceiver<Message>> {
    MESSAGES.with_borrow_mut(Option::take)
}

/// Runs the app until its window closes.
pub fn run(launch: Launch) {
    let books = catalog::library(&launch.books);
    let _ = BOOKS.set(books.clone());
    let thumbnails = Thumbnails::new(&launch.cache);
    let (messages, receiver) = unbounded();
    let pages = {
        let on_page = messages.clone();
        let on_error = messages.clone();
        PageWorker::spawn(
            move |event| {
                // This app shows pages as they come; it keeps none ahead.
                if event.ahead.is_none() {
                    let _ = on_page.unbounded_send(Message::Page(event));
                }
            },
            move |error| {
                let _ = on_error.unbounded_send(Message::PageError(error));
            },
        )
    };
    let report = Report {
        framework: launch.framework.clone(),
        device: device::DeviceInfo::current(),
        ..Report::default()
    };
    MESSAGES.with_borrow_mut(|slot| *slot = Some(receiver));
    STATE.with(|state| {
        *state.borrow_mut() = Some(State {
            thumbnails: thumbnails.clone(),
            pages,
            messages: messages.clone(),
            report,
            frames: FrameLog::new(),
            recording: false,
            started: launch.started,
            first_frame_seen: false,
            page_settings: None,
            pages_painted: 0,
            measuring: false,
            launch_colors: launch.colors,
            window: launch.window,
        });
    });
    make_thumbnails(books, thumbnails.clone(), messages.clone());

    #[cfg(not(target_os = "android"))]
    {
        let messages = messages.clone();
        colophon_spike_ui::accent::watch(move |colors| {
            let _ = messages.unbounded_send(Message::SystemColors(colors));
        });
    }

    let attributes = shell_attributes(launch.window);
    shell::launch(app::root, attributes, thumbnails);
    STATE.with(|state| state.borrow_mut().take());
}

fn shell_attributes(window: (f64, f64)) -> dioxus_native::WindowAttributes {
    dioxus_native::WindowAttributes::default()
        .with_title("Colophon · Dioxus")
        .with_surface_size(dioxus_native::LogicalSize::new(window.0, window.1))
        .with_min_surface_size(dioxus_native::LogicalSize::new(320.0, 480.0))
}

/// Makes the thumbnails that are missing (the first start), on all cores
/// but one, while the grid shows placeholders.
fn make_thumbnails(books: Vec<Book>, thumbnails: Thumbnails, messages: UnboundedSender<Message>) {
    let spawned = std::thread::Builder::new().name("thumbnails".into()).spawn(move || {
        let threads = device::cores().saturating_sub(1).max(1);
        let shown = std::sync::atomic::AtomicUsize::new(0);
        let progress = |done: usize| {
            // A few updates, not one per cover.
            if done >= shown.load(std::sync::atomic::Ordering::Relaxed) + 50 {
                shown.store(done, std::sync::atomic::Ordering::Relaxed);
                let _ = messages.unbounded_send(Message::Thumbnails(done));
            }
        };
        let report = thumbnails.ensure(&books, threads, &progress);
        let _ = messages.unbounded_send(Message::ThumbnailsMade(report));
    });
    if let Err(e) = spawned {
        log::error!("no thread for thumbnails: {e}");
    }
}

/// The window drew a frame, from `start` to `end`: for the measurements,
/// the start of the app, and those waiting for a frame.
pub(crate) fn frame_drawn(start: Instant, end: Instant) {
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
            s.frames.record(end, end - start);
        }
    });
    timer::frame_drawn();
}

/// A cover's light and dark schemes, made on another thread from its
/// thumbnail, timed for the report.
pub(crate) fn cover_scheme(book: usize) {
    let Some((thumbnails, messages)) = with_state(|s| (s.thumbnails.clone(), s.messages.clone())) else {
        return;
    };
    std::thread::spawn(move || {
        let start = Instant::now();
        let Ok(pixels) = thumbnails.decode(book) else { return };
        let seed = theme::seed_from_image(&pixels.rgba, pixels.width as usize, pixels.height as usize)
            .unwrap_or(theme::DEFAULT_SEED);
        let light = theme::Scheme::from_seed(seed, Mode::Light);
        let dark = theme::Scheme::from_seed(seed, Mode::Dark);
        let elapsed = start.elapsed();
        let _ = messages.unbounded_send(Message::CoverScheme { book, light, dark, elapsed });
    });
}

/// Back on the app's first screen: Android closes the app, the desktop
/// does nothing.
pub(crate) fn leave() {
    #[cfg(target_os = "android")]
    {
        log::info!("back on the first screen: closing the activity");
        android::finish();
    }
}

#[cfg(target_os = "android")]
mod android {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use colophon_spike_ui::accent::{self, SystemColors};
    use colophon_spike_ui::device;
    use dioxus_native::AndroidApp;

    static APP: OnceLock<AndroidApp> = OnceLock::new();

    pub fn app() -> Option<&'static AndroidApp> {
        APP.get()
    }

    pub fn finish() {
        if let Some(app) = app() {
            device::android::finish(app);
        }
    }

    /// The system's dark theme.
    pub fn night() -> bool {
        use dioxus_native::winit::platform::android::activity::ndk::configuration::UiModeNight;
        app().is_some_and(|app| app.config().ui_mode_night() == UiModeNight::Yes)
    }

    /// The system bars' insets in pixels: left, top, right and bottom.
    /// winit leaves them to the app, and the window draws under the
    /// translucent bars. The activity's content area is the fallback before
    /// the first layout, but it covers the whole window, bars included.
    pub fn insets(width: u32, height: u32) -> [u32; 4] {
        let Some(app) = app() else { return [0; 4] };
        if let Some(insets) = device::android::system_bar_insets(app) {
            return insets;
        }
        let rect = app.content_rect();
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return [0; 4];
        }
        let clamp = |v: i32| v.max(0) as u32;
        [
            clamp(rect.left),
            clamp(rect.top),
            width.saturating_sub(clamp(rect.right)),
            height.saturating_sub(clamp(rect.bottom)),
        ]
    }

    pub fn colors() -> SystemColors {
        SystemColors { accent: app().and_then(accent::android::accent), prefers_dark: Some(night()) }
    }

    pub fn animations_off() -> bool {
        app().is_some_and(device::android::animations_off)
    }

    /// winit 0.31 does not pass `onDestroy` on (a "TODO" in its source), and
    /// the activity waits in it until `android_main` returns. A watchman ends
    /// the process once the system destroyed the activity.
    fn watch_destroy(app: AndroidApp) {
        let spawned = std::thread::Builder::new().name("watchman".into()).spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(250));
                if device::android::activity_destroyed(&app) {
                    log::info!("activity destroyed: ending the process");
                    device::android::exit();
                }
            }
        });
        if let Err(e) = spawned {
            log::error!("no watchman thread: {e}");
        }
    }

    #[allow(unsafe_code)] // `no_mangle`: the glue looks this symbol up by name.
    #[unsafe(no_mangle)]
    fn android_main(android: AndroidApp) {
        let started = Instant::now();
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("colophon")
                .with_filter(android_logger::FilterBuilder::new().parse("info,xml5ever=error").build()),
        );
        std::panic::set_hook(Box::new(|info| log::error!("{info}")));

        let books = device::android::bundled_books(&android);
        let cache = device::android::cache_dir(&android);
        let _ = APP.set(android.clone());
        let colors = colors();
        log::info!("{} bundled books; system colors {colors:?}", books.len());
        dioxus_native::set_android_app(android.clone());
        watch_destroy(android);
        super::run(super::Launch {
            books,
            cache,
            started,
            colors,
            framework: "Dioxus Native 0.8 · Blitz · Skia (GL)".into(),
            window: (0.0, 0.0),
        });
        log::info!("event loop ended");
        device::android::exit();
    }
}
