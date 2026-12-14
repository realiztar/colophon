//! Prints what colophon-djvu reads from a DjVu file and how long it takes.
//!
//! cargo run --release -p colophon-djvu --example inspect -- FILE.djvu [PAGE] [OUT.png]

use std::time::Instant;

use colophon_djvu::{Djvu, RenderOptions, SearchOptions};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: inspect FILE.djvu [PAGE] [OUT.png]");
        std::process::exit(2);
    };
    let page: usize = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(0);

    let t = Instant::now();
    let djvu = match Djvu::open(path) {
        Ok(djvu) => djvu,
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
    };
    println!("open: {:.1} ms, {} pages, text: {}", ms(t), djvu.page_count(), djvu.has_text());
    println!("{:?}", djvu.metadata());
    let outline = djvu.outline();
    println!("outline: {} entries", outline.len());
    for item in outline.iter().take(8) {
        println!("  {}{} -> {:?}", "  ".repeat(item.level), item.title, item.page);
    }
    let (w, h) = djvu.page_size(page).unwrap();
    println!("page {page}: {w} x {h} px at {} dpi", djvu.page_dpi(page).unwrap());

    // The first render decodes the page; the next ones reuse it.
    for (name, options) in [
        ("phone 1080x1600", RenderOptions::fit(1080, 1600)),
        ("phone 1080x1600", RenderOptions::fit(1080, 1600)),
        ("tablet 1600x2400", RenderOptions::fit(1600, 2400)),
        ("thumb 300", RenderOptions::fit(300, 300)),
    ] {
        let t = Instant::now();
        let size = djvu.render(page, &options).unwrap().dimensions();
        println!("render {name}: {size:?} {:.1} ms", ms(t));
    }
    let t = Instant::now();
    let runs = djvu.text(page).unwrap();
    println!("text: {} lines in {:.1} ms", runs.len(), ms(t));
    let text = djvu.page_text(page).unwrap();
    println!("--- text ---\n{text}\n---");

    if let Some(word) = text.split_whitespace().find(|w| w.len() > 6) {
        let t = Instant::now();
        let hits = djvu.search(word, &SearchOptions::default());
        println!("search {word:?}: {} hits in all pages, {:.1} ms", hits.len(), ms(t));
        if let Some(hit) = hits.first() {
            println!(
                "  first: page {} {:?} [{}|{}|{}]",
                hit.page, hit.rects, hit.before, hit.matched, hit.after
            );
        }
    }

    if let Some(out) = args.get(3) {
        let image = djvu.render(page, &RenderOptions::fit(1080, 1600)).unwrap();
        image.save(out).unwrap();
        println!("wrote {out}");
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
