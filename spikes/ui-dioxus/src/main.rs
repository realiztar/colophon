//! Desktop entry point of the Dioxus Native test app.
//!
//! It reads the books in `books/` next to the executable, or those listed
//! in `spikes/ui-dioxus/books.txt` when run from a checkout.
//! `COLOPHON_WINDOW=WxH` sets the window's size, 960×720 otherwise.

use std::path::Path;
use std::time::Instant;

use colophon_spike_ui::{accent, device};

fn main() {
    let started = Instant::now();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,xml5ever=error")).init();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let books = device::desktop_books(include_str!("../books.txt"), &repo);
    log::info!("{} books", books.len());
    colophon_spike_dioxus::run(colophon_spike_dioxus::Launch {
        books,
        cache: device::cache_dir("colophon-spike-dioxus"),
        started,
        colors: accent::system_colors(),
        framework: "Dioxus Native 0.8 · Blitz · Skia".into(),
        window: window_size().unwrap_or((960.0, 720.0)),
    });
}

fn window_size() -> Option<(f64, f64)> {
    let value = std::env::var("COLOPHON_WINDOW").ok()?;
    let (width, height) = value.split_once('x')?;
    Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
}
