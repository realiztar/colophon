//! The measurements: a script that scrolls the library, opens and closes a
//! book's page with the cover transition, and turns pages, recording every
//! frame. The Dioxus app runs the same script. On the desktop the Slint app
//! goes on with experiment D: pages turning with a curl, and the books in
//! 3D and lying flat.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use colophon_spike_ui::device;
use colophon_spike_ui::frames::FrameSummary;
#[cfg(not(target_os = "android"))]
use colophon_spike_ui::report::Automatic;
use slint::ComponentHandle;

use crate::ui::{App, Theme};
use crate::{open_reader, show_results, with_state};

/// Library scroll: down at this speed for this long, then back up faster.
const SCROLL_SPEED: f32 = 2400.0;
const SCROLL_DOWN: Duration = Duration::from_secs(5);
const SCROLL_UP: Duration = Duration::from_secs(2);
const HERO_ROUNDS: usize = 3;
const TURNS: usize = 20;
/// Between two turns with a curl: the turn, and the next page's painting.
#[cfg(not(target_os = "android"))]
const CURL_TURN_GAP: Duration = Duration::from_millis(900);
/// The pointer's sweep over each number of books, in 3D and flat.
#[cfg(not(target_os = "android"))]
const BOOKS_SWEEP: Duration = Duration::from_secs(4);
/// Over flat books the pointer goes to another book this often: shorter
/// than the rise, so something always moves.
#[cfg(not(target_os = "android"))]
const FLAT_HOP: Duration = Duration::from_millis(90);

pub fn start(app: &App) {
    if with_state(|s| std::mem::replace(&mut s.measuring, true)) != Some(false) {
        return;
    }
    app.set_measuring(true);
    let weak = app.as_weak();
    if let Err(e) = slint::spawn_local(run(weak)) {
        log::error!("measurements: {e}");
    }
}

async fn run(weak: slint::Weak<App>) {
    let started = Instant::now();
    log::info!("measuring");
    // Skia draws on the CPU when no GPU will do (a virtual machine, a
    // missing driver): Slint then tells nothing of its frames.
    if with_state(|s| s.first_frame_seen) == Some(false) {
        log::warn!("renderer: no frame notices, so Skia draws on the CPU; frame times can't be measured");
        with_state(|s| s.report.framework = "Slint 1.19.1 · Skia (CPU)".into());
    }
    let spanish = with_state(|s| s.lang.is_spanish()).unwrap_or(true);
    let say = |es: &str, en: &str| {
        if let Some(app) = weak.upgrade() {
            app.set_measure_status(if spanish { es } else { en }.into());
        }
    };

    say("Esperando las portadas…", "Waiting for the covers…");
    let deadline = Instant::now() + Duration::from_secs(120);
    while with_state(|s| s.thumbnails_ready) == Some(false) && Instant::now() < deadline {
        sleep(Duration::from_millis(200)).await;
    }

    // The library, from the top.
    let Some(app) = weak.upgrade() else { return };
    if app.get_reading() {
        app.set_reading(false);
        app.invoke_reader_closed();
    }
    app.invoke_close_detail();
    app.set_tab(0);
    app.invoke_scroll_library(0.0);
    // Slides, even if the user chose otherwise; Slint still honors a
    // system request for less motion.
    let page_turn = app.get_page_turn();
    let reduce_motion = app.global::<Theme>().get_reduce_motion();
    app.set_page_turn(0);
    app.global::<Theme>().set_reduce_motion(false);
    drop(app);
    sleep(Duration::from_millis(800)).await;

    say("Desplazando la biblioteca…", "Scrolling the library…");
    record(true);
    let max = weak.upgrade().map_or(0.0, |app| app.invoke_library_max_scroll());
    let distance = max.min(SCROLL_SPEED * SCROLL_DOWN.as_secs_f32());
    scroll(&weak, 0.0, distance, SCROLL_DOWN).await;
    scroll(&weak, distance, 0.0, SCROLL_UP).await;
    let scroll_frames = record(false);
    sleep(Duration::from_millis(500)).await;

    say("Abriendo y cerrando una ficha…", "Opening and closing a book page…");
    record(true);
    for _ in 0..HERO_ROUNDS {
        pause_frames();
        if let Some(app) = weak.upgrade() {
            app.invoke_open_book(0);
        }
        sleep(Duration::from_millis(700)).await;
        pause_frames();
        if let Some(app) = weak.upgrade() {
            app.invoke_close_detail();
        }
        sleep(Duration::from_millis(700)).await;
    }
    let hero_frames = record(false);

    say("Pasando páginas…", "Turning pages…");
    let painted = with_state(|s| s.pages_painted).unwrap_or(0);
    if let Some(app) = weak.upgrade() {
        open_reader(&app, 0);
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while with_state(|s| s.pages_painted).unwrap_or(0) == painted && Instant::now() < deadline {
        sleep(Duration::from_millis(50)).await;
    }
    sleep(Duration::from_millis(500)).await;
    record(true);
    for _ in 0..TURNS {
        pause_frames();
        if let Some(app) = weak.upgrade() {
            app.invoke_turn_page(1);
        }
        sleep(Duration::from_millis(450)).await;
    }
    let turn_frames = record(false);

    // The same with a curl, where the app can draw it.
    #[cfg(not(target_os = "android"))]
    let curl_frames = if crate::curl::available() {
        say("Pasando páginas con curva…", "Turning pages with a curl…");
        if let Some(app) = weak.upgrade() {
            app.set_page_turn(crate::curl::PAGE_TURN_CURL);
        }
        sleep(Duration::from_millis(300)).await;
        record(true);
        for _ in 0..TURNS {
            pause_frames();
            if let Some(app) = weak.upgrade() {
                app.invoke_turn_page(1);
            }
            sleep(CURL_TURN_GAP).await;
        }
        Some(record(false))
    } else {
        None
    };
    if let Some(app) = weak.upgrade() {
        app.set_reading(false);
        app.invoke_reader_closed();
    }

    #[cfg(not(target_os = "android"))]
    let books = books(&weak, spanish).await;
    if let Some(app) = weak.upgrade() {
        app.set_page_turn(page_turn);
        app.global::<Theme>().set_reduce_motion(reduce_motion);
    }

    let lines = with_state(|s| {
        s.report.scroll = Some(scroll_frames);
        s.report.hero = Some(hero_frames);
        s.report.turns = Some(turn_frames);
        #[cfg(not(target_os = "android"))]
        {
            s.report.curl_turns = curl_frames;
        }
        #[cfg(not(target_os = "android"))]
        if let Some(b) = books {
            s.report.books_automatic = b.automatic();
            s.report.books3d = b.runs;
            s.report.books3d_open = b.open;
            s.report.books3d_gpu_mb = b.gpu_mb;
            s.report.books3d_gpu = b.gpu;
            s.report.books2d = b.flat;
        }
        s.report.memory_mb = device::memory_mb();
        s.report.peak_memory_mb = device::peak_memory_mb();
        s.measuring = false;
        s.report.log();
        s.report.lines(s.lang.is_spanish())
    });
    log::info!("measured in {:?}", started.elapsed());
    if let Some(app) = weak.upgrade() {
        if let Some(lines) = lines {
            show_results(&app, lines);
        }
        app.set_measuring(false);
        app.set_measure_status("".into());
        app.set_tab(2);
    }
    if let Some(mode) = device::autorun() {
        // The results stay on screen for the smoke test's screenshot.
        sleep(device::RESULTS_SHOWN).await;
        match mode.as_str() {
            "exit" => {
                let _ = slint::quit_event_loop();
            }
            "ime" => {
                if let Some(app) = weak.upgrade() {
                    app.invoke_focus_name();
                    log::info!("name field focused");
                }
            }
            _ => {}
        }
    }
}

/// What the books measured, in 3D and flat.
#[cfg(not(target_os = "android"))]
struct Books {
    /// In 3D, for each number of books.
    runs: Vec<(usize, FrameSummary)>,
    open: Option<FrameSummary>,
    gpu_mb: Option<f64>,
    gpu: Option<String>,
    flat: Vec<(usize, FrameSummary)>,
}

#[cfg(not(target_os = "android"))]
impl Books {
    /// The automatic setting's verdict, from the run with the most books.
    fn automatic(&self) -> Option<Automatic> {
        let (books, s) = self.runs.iter().max_by_key(|(count, _)| *count)?;
        (s.frames > 1 && s.interval_p50 > 0.0).then(|| Automatic {
            books: *books,
            fps: 1000.0 / s.interval_p50,
            limit_fps: 1000.0 / crate::shelf::SLOW_INTERVAL_MS,
            flat: crate::shelf::too_slow(s.interval_p50),
        })
    }
}

/// The books: for each number of them, the pointer sweeps over them in 3D
/// for a few seconds, then goes from book to book with them lying flat;
/// then a 3D book opens and closes twice. 3D needs Slint's wgpu device;
/// flat, frame notices.
#[cfg(not(target_os = "android"))]
async fn books(weak: &slint::Weak<App>, spanish: bool) -> Option<Books> {
    use crate::shelf;

    let in_3d = shelf::available();
    if !in_3d {
        log::info!("3D books: not measured, Slint lent no wgpu device");
    }
    let say = |es: String, en: String| {
        if let Some(app) = weak.upgrade() {
            app.set_measure_status(if spanish { es } else { en }.into());
        }
    };
    let app = weak.upgrade()?;
    // What the screen showed, to leave it so.
    let shown_count = app.get_shelf_count();
    let parallax = app.get_shelf_parallax();
    app.set_tab(3);
    shelf::set_parallax(&app, true);
    drop(app);

    let mut books =
        Books { runs: Vec::new(), open: None, gpu_mb: None, gpu: shelf::adapter(), flat: Vec::new() };
    for (index, &count) in shelf::COUNTS.iter().enumerate() {
        if let Some(app) = weak.upgrade() {
            shelf::measure_as(&app, Some(!in_3d));
            shelf::set_count(&app, index);
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        while !shelf::covers_in() && Instant::now() < deadline {
            sleep(Duration::from_millis(100)).await;
        }
        // The books drop in; then the pointer moves over them.
        sleep(Duration::from_millis(1500)).await;

        if in_3d {
            say(format!("Libros 3D: {count}…"), format!("3D books: {count}…"));
            pause_frames();
            record(true);
            let start = Instant::now();
            while start.elapsed() < BOOKS_SWEEP {
                let t = start.elapsed().as_secs_f32();
                if let Some(app) = weak.upgrade() {
                    shelf::point_at(&app, 0.5 + 0.42 * (t * 2.2).sin(), 0.5 + 0.38 * (t * 1.45 + 0.6).sin());
                }
                sleep(Duration::from_millis(4)).await;
            }
            let summary = record(false);
            log::info!("3D books: {count}: {}", summary.line(false));
            books.runs.push((count, summary));
            if let Some(app) = weak.upgrade() {
                shelf::pointer_away(&app);
                shelf::measure_as(&app, Some(true));
            }
            sleep(Duration::from_millis(600)).await;
        }

        say(format!("Libros planos: {count}…"), format!("Flat books: {count}…"));
        pause_frames();
        record(true);
        let start = Instant::now();
        // Book after book, all over the shelf: 7 shares no factor with
        // any number of books.
        let mut book = 0;
        while start.elapsed() < BOOKS_SWEEP {
            if let Some(app) = weak.upgrade() {
                shelf::hover_flat(&app, Some(book));
            }
            book = (book + 7) % count;
            sleep(FLAT_HOP).await;
        }
        let summary = record(false);
        log::info!("flat books: {count}: {}", summary.line(false));
        books.flat.push((count, summary));
        if let Some(app) = weak.upgrade() {
            shelf::hover_flat(&app, None);
        }
        sleep(Duration::from_millis(600)).await;
    }

    if in_3d {
        // A made-up book, so the reader stays shut.
        say("Abriendo un libro 3D…".into(), "Opening a 3D book…".into());
        if let Some(app) = weak.upgrade() {
            shelf::measure_as(&app, Some(false));
        }
        sleep(Duration::from_millis(300)).await;
        let book = with_state(|s| s.books.iter().take(shelf::COUNTS[2]).position(|b| !b.is_real()))
            .flatten()
            .unwrap_or(0);
        record(true);
        for _ in 0..2 {
            for open in [Some(book), None] {
                pause_frames();
                if let Some(app) = weak.upgrade() {
                    shelf::toggle(&app, open);
                }
                sleep(Duration::from_millis(1600)).await;
            }
        }
        books.open = Some(record(false));
        books.gpu_mb = shelf::gpu_memory_mb();
    }
    if let Some(app) = weak.upgrade() {
        shelf::measure_as(&app, None);
        shelf::set_parallax(&app, parallax);
        shelf::set_count(&app, shown_count.clamp(0, shelf::COUNTS.len() as i32 - 1) as usize);
    }
    Some(books)
}

/// Starts or ends recording frames; at the end, their numbers.
fn record(on: bool) -> FrameSummary {
    with_state(|s| {
        s.recording = on;
        if on {
            s.frames.clear();
        }
        s.frames.summary()
    })
    .unwrap_or_default()
}

/// The next frame starts a new animation: the idle time before it is not
/// a frame interval.
fn pause_frames() {
    with_state(|s| s.frames.pause());
}

/// Scrolls the library from `from` to `to` px at constant speed, one
/// position per event loop turn.
async fn scroll(weak: &slint::Weak<App>, from: f32, to: f32, duration: Duration) {
    let start = Instant::now();
    loop {
        let t = (start.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.0);
        let Some(app) = weak.upgrade() else { return };
        app.invoke_scroll_library(from + (to - from) * t);
        drop(app);
        if t >= 1.0 {
            return;
        }
        sleep(Duration::from_millis(4)).await;
    }
}

/// A future that completes after `duration`, on Slint's event loop.
fn sleep(duration: Duration) -> Sleep {
    let shared = Rc::new(RefCell::new(SleepState::default()));
    let timer = Rc::clone(&shared);
    slint::Timer::single_shot(duration, move || {
        let mut state = timer.borrow_mut();
        state.done = true;
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
    });
    Sleep(shared)
}

#[derive(Default)]
struct SleepState {
    done: bool,
    waker: Option<Waker>,
}

struct Sleep(Rc<RefCell<SleepState>>);

impl Future for Sleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut state = self.0.borrow_mut();
        if state.done {
            Poll::Ready(())
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}
