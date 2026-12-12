//! Desktop entry point of the Slint test app.
//!
//! It reads the books in `books/` next to the executable, or those listed
//! in `spikes/ui-slint/books.txt` when run from a checkout.
//! `COLOPHON_WINDOW=WxH` sets the window's size, 960×720 otherwise.
//!
//! A Windows release build opens no console window, so its log goes to
//! `colophon.log` next to the executable (or in the temporary folder when
//! that one is read-only).

// Without this line Windows opens a console window beside the app's.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::Path;
use std::time::Instant;

use colophon_spike_ui::{accent, device};

fn main() -> Result<(), slint::PlatformError> {
    let started = Instant::now();
    // First of all: Setup.exe and the updates run the program to install
    // it, update it or remove it, and it quits on its own then.
    #[cfg(windows)]
    velopack::VelopackApp::build().run();
    init_log();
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
    // Logged too: with no console Windows would show nothing.
    .inspect_err(|e| log::error!("{e}"))
}

fn init_log() {
    // zbus tells of each D-Bus proxy it starts: noise.
    let mut logger = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,xml5ever=error,i_slint_core=debug,zbus=warn"),
    );
    let to_file =
        cfg!(all(windows, not(debug_assertions))).then(|| device::log_file("colophon.log")).flatten();
    let path = to_file.map(|(path, file)| {
        logger.target(env_logger::Target::Pipe(Box::new(file)));
        path
    });
    logger.init();
    if let Some(path) = path {
        log::info!("log: {}", path.display());
    }
    // With no console a panic's message would be lost: log it too.
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("{info}");
        print(info);
    }));
}

fn window_size() -> Option<(f32, f32)> {
    let value = std::env::var("COLOPHON_WINDOW").ok()?;
    let (width, height) = value.split_once('x')?;
    Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
}
