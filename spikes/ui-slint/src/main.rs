//! Desktop entry point of the Slint test app.
//!
//! It reads the books in `books/` next to the executable, or those listed
//! in `spikes/ui-slint/books.txt` when run from a checkout.
//! `COLOPHON_WINDOW=WxH` sets the window's size, 960×720 otherwise.

use std::path::Path;
use std::time::Instant;

use colophon_spike_ui::{accent, device};

fn main() -> Result<(), slint::PlatformError> {
    let started = Instant::now();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,xml5ever=error")).init();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let books = device::desktop_books(include_str!("../books.txt"), &repo);
    log::info!("{} books", books.len());
    colophon_spike_slint::run(colophon_spike_slint::Launch {
        books,
        cache: device::cache_dir("colophon-spike-slint"),
        started,
        colors: accent::system_colors(),
        framework: "Slint 1.19.1 · Skia".into(),
        window: window_size(),
    })
}

fn window_size() -> Option<(f32, f32)> {
    let value = std::env::var("COLOPHON_WINDOW").ok()?;
    let (width, height) = value.split_once('x')?;
    Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
}
