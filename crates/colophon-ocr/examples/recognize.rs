//! Recognizes the text in images and says how long it took.
//!
//! ```text
//! cargo run --release -p colophon-ocr --example recognize -- MODELS_DIR IMAGE... [--runs N]
//!     [--batch LINES] [--beam WIDTH] [--download]
//! ```
//!
//! `--batch` and `--beam` set the [`Options`]. With `--download`, fetches
//! the models into `MODELS_DIR` first if they are missing. Prints each image's text, the time per image (the first run
//! is often slower: buffers being allocated) and, on Linux, the peak memory
//! of the process.

use std::path::PathBuf;
use std::time::Instant;

use colophon_ocr::{Ocr, Options, download_models, models_present};

/// Prints the crate's debug log (the time of each step) to stderr.
struct Logger;

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target().starts_with("colophon_ocr")
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("  {}", record.args());
        }
    }

    fn flush(&self) {}
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let models = PathBuf::from(args.next().ok_or("usage: recognize MODELS_DIR IMAGE... [--runs N]")?);
    let (mut images, mut runs, mut download) = (Vec::new(), 1, false);
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => runs = args.next().ok_or("--runs needs a number")?.parse()?,
            "--batch" => options.lines_per_batch = args.next().ok_or("--batch needs a number")?.parse()?,
            "--beam" => options.beam_width = args.next().ok_or("--beam needs a number")?.parse()?,
            "--download" => download = true,
            _ => images.push(PathBuf::from(arg)),
        }
    }
    log::set_logger(&Logger).map_err(|e| e.to_string())?;
    log::set_max_level(log::LevelFilter::Debug);

    if download && !models_present(&models) {
        download_models(&models, |p| {
            eprint!("\rdownloading the models: {:3.0}%", p.fraction() * 100.0);
            true
        })?;
        eprintln!();
    }

    let start = Instant::now();
    let ocr = Ocr::load_with(&models, options)?;
    eprintln!("models loaded in {} ms", start.elapsed().as_millis());

    for path in &images {
        let image = image::open(path)?.into_rgba8();
        let mut page = None;
        for run in 1..=runs {
            let start = Instant::now();
            page = Some(ocr.recognize(&image)?);
            eprintln!(
                "{}: {}x{} px, run {run}: {} ms",
                path.display(),
                image.width(),
                image.height(),
                start.elapsed().as_millis()
            );
        }
        if let Some(page) = page {
            eprintln!("{} lines, {} words", page.lines.len(), page.words().count());
            println!("{}", page.text());
        }
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines().filter(|l| l.starts_with("VmHWM") || l.starts_with("VmRSS")) {
            eprintln!("{line}");
        }
    }
    Ok(())
}
