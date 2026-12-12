//! Desktop entry point of the spike reader.
//!
//! colophon-spike-reader [BOOK.epub...]
//! colophon-spike-reader --headless OUT_DIR [--size WIDTHxHEIGHT@SCALE] [BOOK.epub...]
//!
//! Without books it reads the ones in `books/` next to the executable, or
//! those listed in `spikes/reader/books.txt` when run from a checkout. EPUB
//! files dropped on the window open too. `--headless` runs the benchmark and
//! a short scripted reading session with no window, saving PNGs (default
//! size: a 1080×2400 phone at 2.625).

use std::path::{Path, PathBuf};
use std::time::Instant;

use colophon_spike_reader::{BookSource, DeviceInfo};
use winit::event_loop::EventLoop;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let started = Instant::now();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,xml5ever=error")).init();

    let mut args = std::env::args().skip(1);
    let mut headless = None;
    let mut size = (1080, 2400, 2.625_f32);
    let mut paths = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--headless" => headless = Some(PathBuf::from(args.next().ok_or("--headless OUT_DIR")?)),
            "--size" => {
                size = parse_size(&args.next().unwrap_or_default()).ok_or("--size WIDTHxHEIGHT@SCALE")?
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    if paths.is_empty() {
        paths = default_books();
    }
    let books: Vec<BookSource> = paths.iter().filter_map(|path| load(path)).collect();

    if let Some(out) = headless {
        return colophon_spike_reader::headless(&out, books, size.0, size.1, size.2);
    }
    let event_loop = EventLoop::with_user_event().build()?;
    colophon_spike_reader::run(event_loop, books, DeviceInfo::current(), started)?;
    Ok(())
}

/// "1080x2400@2.625".
fn parse_size(text: &str) -> Option<(u32, u32, f32)> {
    let (pixels, scale) = text.split_once('@')?;
    let (width, height) = pixels.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?, scale.parse().ok()?))
}

/// The EPUB files in `books/` next to the executable, else the bundled list.
fn default_books() -> Vec<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("books")));
    if let Some(dir) = beside
        && let Ok(entries) = std::fs::read_dir(&dir)
    {
        let mut books: Vec<PathBuf> = entries
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("epub")))
            .collect();
        books.sort();
        if !books.is_empty() {
            return books;
        }
    }
    include_str!("../books.txt")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(PathBuf::from)
        .filter(|path| path.exists())
        .collect()
}

fn load(path: &Path) -> Option<BookSource> {
    let start = Instant::now();
    match std::fs::read(path) {
        Ok(bytes) => {
            let name = path.file_name()?.to_string_lossy();
            Some(BookSource::new(&name, bytes, start.elapsed().as_secs_f64() * 1000.0))
        }
        Err(e) => {
            log::error!("{}: {e}", path.display());
            None
        }
    }
}
