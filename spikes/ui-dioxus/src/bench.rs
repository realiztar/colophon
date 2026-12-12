//! The measurements: the same script as the Slint app's. It scrolls the
//! library, opens and closes a book's page with the cover transition, and
//! turns pages, recording every frame.

use std::time::{Duration, Instant};

use colophon_spike_ui::device;
use colophon_spike_ui::frames::FrameSummary;
use dioxus_native::prelude::*;

use crate::app::{Ui, close_book, close_reader, open_book, read, scroll_library, turn_page};
use crate::{timer, with_state};

/// Library scroll: down at this speed for this long, then back up faster.
const SCROLL_SPEED: f64 = 2400.0;
const SCROLL_DOWN: Duration = Duration::from_secs(5);
const SCROLL_UP: Duration = Duration::from_secs(2);
const HERO_ROUNDS: usize = 3;
const TURNS: usize = 20;

pub(crate) fn start(mut ui: Ui) {
    if with_state(|s| std::mem::replace(&mut s.measuring, true)) != Some(false) {
        return;
    }
    ui.measuring.set(true);
    // Owned by the root, not by the screen that asked: the script outlives
    // tab changes.
    ui.spawn(run(ui));
}

async fn run(mut ui: Ui) {
    let started = Instant::now();
    log::info!("measuring");
    let spanish = ui.lang.cloned().is_spanish();
    let mut say = move |es: &str, en: &str| ui.status.set(if spanish { es } else { en }.to_string());

    say("Esperando las portadas…", "Waiting for the covers…");
    let deadline = Instant::now() + Duration::from_secs(120);
    while !ui.covers_ready.cloned() && Instant::now() < deadline {
        timer::sleep(Duration::from_millis(200)).await;
    }

    // The library, from the top.
    if ui.reading.cloned().is_some() {
        close_reader(ui);
    }
    ui.hero.set(None);
    ui.selected.set(None);
    ui.tab.set(0);
    scroll_library(ui, 0.0).await;
    // Slides, even if the user chose otherwise.
    let page_turn = ui.page_turn.cloned();
    let reduce_motion = ui.reduce_motion.cloned();
    ui.page_turn.set(0);
    ui.reduce_motion.set(false);
    timer::sleep(Duration::from_millis(800)).await;

    say("Desplazando la biblioteca…", "Scrolling the library…");
    record(true);
    let distance = ui.layout().grid().max_scroll().min(SCROLL_SPEED * SCROLL_DOWN.as_secs_f64());
    scroll(ui, 0.0, distance, SCROLL_DOWN).await;
    scroll(ui, distance, 0.0, SCROLL_UP).await;
    let scroll_frames = record(false);
    timer::sleep(Duration::from_millis(500)).await;

    say("Abriendo y cerrando una ficha…", "Opening and closing a book page…");
    record(true);
    for _ in 0..HERO_ROUNDS {
        pause_frames();
        open_book(ui, 0);
        timer::sleep(Duration::from_millis(700)).await;
        pause_frames();
        close_book(ui);
        timer::sleep(Duration::from_millis(700)).await;
    }
    let hero_frames = record(false);

    say("Pasando páginas…", "Turning pages…");
    let painted = with_state(|s| s.pages_painted).unwrap_or(0);
    read(ui, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    while with_state(|s| s.pages_painted).unwrap_or(0) == painted && Instant::now() < deadline {
        timer::sleep(Duration::from_millis(50)).await;
    }
    timer::sleep(Duration::from_millis(500)).await;
    record(true);
    for _ in 0..TURNS {
        pause_frames();
        turn_page(ui, true);
        timer::sleep(Duration::from_millis(450)).await;
    }
    let turn_frames = record(false);
    close_reader(ui);
    ui.page_turn.set(page_turn);
    ui.reduce_motion.set(reduce_motion);

    with_state(|s| {
        s.report.scroll = Some(scroll_frames);
        s.report.hero = Some(hero_frames);
        s.report.turns = Some(turn_frames);
        s.report.memory_mb = device::memory_mb();
        s.report.peak_memory_mb = device::peak_memory_mb();
        s.measuring = false;
        s.report.log();
    });
    log::info!("measured in {:?}", started.elapsed());
    *ui.measured.write() += 1;
    ui.measuring.set(false);
    ui.status.set(String::new());
    ui.tab.set(2);

    if let Some(mode) = device::autorun() {
        // The results stay on screen for the smoke test's screenshot.
        timer::sleep(device::RESULTS_SHOWN).await;
        match mode.as_str() {
            "exit" => crate::shell::quit(),
            "ime" => focus_name(ui).await,
            _ => {}
        }
    }
}

/// For the keyboard test: the settings, with the name field focused, which
/// asks the system for its keyboard.
async fn focus_name(mut ui: Ui) {
    ui.tab.set(1);
    timer::sleep(Duration::from_millis(500)).await;
    if let Some(field) = ui.name_field.cloned() {
        match field.set_focus(true).await {
            Ok(()) => log::info!("name field focused"),
            Err(e) => log::error!("name field: {e:?}"),
        }
    }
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
/// position per frame.
async fn scroll(ui: Ui, from: f64, to: f64, duration: Duration) {
    let start = Instant::now();
    loop {
        let t = (start.elapsed().as_secs_f64() / duration.as_secs_f64()).min(1.0);
        scroll_library(ui, from + (to - from) * t).await;
        if t >= 1.0 {
            return;
        }
        timer::next_frame_or(Duration::from_millis(50)).await;
    }
}
