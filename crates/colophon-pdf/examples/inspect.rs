//! Prints what colophon-pdf reads from a PDF and how long it takes.
//!
//! cargo run --release -p colophon-pdf --example inspect -- FILE.pdf [PAGE] [OUT.png]

use std::time::Instant;

use colophon_pdf::{Pdf, RenderOptions, SearchOptions};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: inspect FILE.pdf [PAGE] [OUT.png]");
        std::process::exit(2);
    };
    let page: usize = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(0);

    let t = Instant::now();
    let pdf = match Pdf::open(path) {
        Ok(pdf) => pdf,
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
    };
    println!("open: {:.1} ms, {} pages", ms(t), pdf.page_count());
    println!("{:?}", pdf.metadata());
    let outline = pdf.outline();
    println!("outline: {} entries", outline.len());
    for item in outline.iter().take(8) {
        println!("  {}{} -> {:?}", "  ".repeat(item.level), item.title, item.page);
    }
    let (w, h) = pdf.page_size(page).unwrap();
    println!("page {page}: {w} x {h} pt, scanned: {}", pdf.is_scanned(page));

    // Warm up, then time.
    let _ = pdf.render(page, &RenderOptions::fit(300, 300));
    for (name, options) in
        [("phone 1080x1600", RenderOptions::fit(1080, 1600)), ("thumb 300", RenderOptions::fit(300, 300))]
    {
        let runs = 5;
        let t = Instant::now();
        let mut size = (0, 0);
        for _ in 0..runs {
            size = pdf.render(page, &options).unwrap().dimensions();
        }
        println!("render {name}: {:?} {:.1} ms", size, ms(t) / runs as f64);
    }
    let t = Instant::now();
    let runs = pdf.text(page).unwrap();
    println!("text: {} runs in {:.1} ms", runs.len(), ms(t));
    let t = Instant::now();
    let bounds = pdf.content_bounds(page).unwrap();
    println!("content bounds: {bounds:?} in {:.1} ms", ms(t));
    let text = pdf.page_text(page).unwrap();
    println!("--- text ---\n{text}\n---");

    if let Some(word) = text.split_whitespace().find(|w| w.len() > 6) {
        let t = Instant::now();
        let hits = pdf.search(word, &SearchOptions::default());
        println!("search {word:?}: {} hits in all pages, {:.1} ms", hits.len(), ms(t));
        if let Some(hit) = hits.first() {
            println!(
                "  first: page {} {:?} [{}|{}|{}]",
                hit.page, hit.rects, hit.before, hit.matched, hit.after
            );
        }
    }

    if let Some(out) = args.get(3) {
        let image = pdf.render(page, &RenderOptions::fit(1080, 1600)).unwrap();
        image.save(out).unwrap();
        println!("wrote {out}");
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
