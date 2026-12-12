//! The seed color of each book's cover, the time it takes, and the scheme
//! it gives.
//!
//! cargo run --release -p colophon-theme --example cover_seed -- corpus/*/*.epub

use std::time::Instant;

use colophon_theme::{Mode, Scheme, seed_from_image};

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: cover_seed BOOK.epub...");
        std::process::exit(2);
    }
    let mut times = Vec::new();
    for path in paths {
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        let book = match colophon_epub::Book::open(&path) {
            Ok(book) => book,
            Err(e) => {
                println!("{name}: {e}");
                continue;
            }
        };
        let Some(cover) = book.cover_path().map(str::to_owned) else {
            println!("{name}: no cover");
            continue;
        };
        let bytes = match book.resource(&cover) {
            Ok(bytes) => bytes,
            Err(e) => {
                println!("{name}: {e}");
                continue;
            }
        };
        let start = Instant::now();
        let image = match image::load_from_memory(&bytes) {
            Ok(image) => image.to_rgba8(),
            Err(e) => {
                println!("{name}: {cover}: {e}");
                continue;
            }
        };
        let decoded = start.elapsed();
        let start = Instant::now();
        let seed = seed_from_image(image.as_raw(), image.width() as usize, image.height() as usize);
        let elapsed = start.elapsed();
        times.push(elapsed.as_secs_f64() * 1000.0);
        let Some(seed) = seed else {
            println!("{name}: no color");
            continue;
        };
        let light = Scheme::from_seed(seed, Mode::Light);
        let dark = Scheme::from_seed(seed, Mode::Dark);
        println!(
            "{name}: {}×{} cover, decoded in {:.1} ms; seed {} in {:.1} ms; primary {} (light) {} (dark)",
            image.width(),
            image.height(),
            decoded.as_secs_f64() * 1000.0,
            seed.css(),
            elapsed.as_secs_f64() * 1000.0,
            light.primary.css(),
            dark.primary.css(),
        );
    }
    if !times.is_empty() {
        times.sort_by(f64::total_cmp);
        println!(
            "seed time over {} covers: median {:.1} ms, slowest {:.1} ms",
            times.len(),
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}
