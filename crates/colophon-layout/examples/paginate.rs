//! Paginates books and renders pages to PNG, with timings and CFI checks.
//!
//! cargo run --release -p colophon-layout --example paginate -- [--out DIR] [--render N] [--all-pages]
//!     [--pages DOC:FROM-TO] [--no-hyphens] [--theme paper|sepia|night] BOOK.epub...
//!
//! For every content document: layout and pagination times, page count, and a
//! check that the CFI of each page start resolves back to that page, both on
//! Blitz's DOM and on an independent parse (roxmltree) of the same document.
//! Renders the first N pages of the book (default 6) on the CPU, or the pages
//! FROM to TO (inclusive) of spine item DOC. With `SHOW_NO_START` set, lists
//! the pages without a start position.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::FontContext;
use colophon_epub::Book;
use colophon_epub::cfi::dom::{CfiDom, DomPoint, generate, resolve};
use colophon_epub::cfi::{Cfi, CfiPath, roxml};
use colophon_layout::{Chapter, Settings, Theme};

struct Options {
    out: PathBuf,
    render: usize,
    all_pages: bool,
    /// Spine index and inclusive page range to render instead of the first pages.
    only: Option<(usize, usize, usize)>,
    hyphenate: bool,
    theme: Theme,
    books: Vec<String>,
}

fn options() -> Options {
    let mut args = std::env::args().skip(1);
    let mut o = Options {
        out: PathBuf::from("out/pages"),
        render: 6,
        all_pages: false,
        only: None,
        hyphenate: true,
        theme: Theme::PAPER,
        books: Vec::new(),
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => o.out = PathBuf::from(args.next().expect("--out DIR")),
            "--render" => o.render = args.next().and_then(|n| n.parse().ok()).expect("--render N"),
            "--all-pages" => o.all_pages = true,
            "--no-hyphens" => o.hyphenate = false,
            "--theme" => {
                o.theme = match args.next().as_deref() {
                    Some("paper") => Theme::PAPER,
                    Some("sepia") => Theme::SEPIA,
                    Some("night") => Theme::NIGHT,
                    _ => panic!("--theme paper|sepia|night"),
                }
            }
            "--pages" => {
                let spec = args.next().expect("--pages DOC:FROM-TO");
                let parse = || -> Option<(usize, usize, usize)> {
                    let (doc, range) = spec.split_once(':')?;
                    let (from, to) = range.split_once('-').unwrap_or((range, range));
                    Some((doc.parse().ok()?, from.parse().ok()?, to.parse().ok()?))
                };
                o.only = Some(parse().expect("--pages DOC:FROM-TO"));
            }
            _ => o.books.push(arg),
        }
    }
    o
}

fn main() {
    let o = options();
    let start = Instant::now();
    let mut fonts = colophon_layout::font_context();
    // Discovery is lazy: force it, to time it apart.
    let _ = fonts.collection.family_names().count();
    println!("font discovery: {:.1?}", start.elapsed());
    for path in &o.books {
        if let Err(e) = run(path, &o, &fonts) {
            println!("ERROR {path}: {e}");
        }
    }
    println!("peak memory (VmHWM): {}", peak_memory().unwrap_or_else(|| "?".into()));
}

fn run(path: &str, o: &Options, fonts: &FontContext) -> Result<(), Box<dyn std::error::Error>> {
    let book = Arc::new(Book::open(path)?);
    let settings = Settings { hyphenate: o.hyphenate, theme: o.theme, ..Settings::default() };
    let name = Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let out_dir = o.out.join(&name);
    std::fs::create_dir_all(&out_dir)?;
    println!("== {} ({})", book.metadata().title.as_deref().unwrap_or("?"), name);

    let mut renderer: Option<VelloCpuImageRenderer> = None;
    let mut buffer = Vec::new();
    let (mut total_pages, mut rendered) = (0usize, 0usize);
    let (mut layout_time, mut render_time) = (Duration::ZERO, Duration::ZERO);
    let (mut cfi_ok, mut cfi_fail, mut cfi_dom_mismatch) = (0usize, 0usize, 0usize);
    let mut slowest = (Duration::ZERO, 0usize);

    for index in 0..book.spine().len() {
        let start = Instant::now();
        let mut chapter = Chapter::layout(&book, index, &settings, fonts)?;
        let elapsed = start.elapsed();
        layout_time += elapsed;
        if elapsed > slowest.0 {
            slowest = (elapsed, index);
        }
        let t = chapter.timings();
        let pages = chapter.pages().len();
        println!(
            "   doc {index:>3}: {pages:>4} pages  parse {:>7.1?}  hyphenate {:>7.1?}  style+layout {:>8.1?}  paginate {:>7.1?}",
            t.parse, t.hyphenate, t.layout, t.paginate
        );

        // CFI of each page start → back to the same page.
        let source = book.document(index)?;
        let source = roxml::xml_compatible(&source);
        let parsed = roxml::parse(&source).ok();
        for page in 0..pages {
            let Some(point) = chapter.page_start(page) else {
                if std::env::var_os("SHOW_NO_START").is_some() {
                    println!("      page {page}: no start {:?}", chapter.pages()[page]);
                }
                continue;
            };
            let dom = chapter.cfi_dom();
            let ok = (|| {
                let (steps, offset) = generate(&dom, point).ok()?;
                let cfi = Cfi::position(CfiPath::new(vec![book.cfi_spine_steps(index), steps], offset));
                let back: Cfi = cfi.to_string().parse().ok()?;
                let resolved = resolve(&dom, &back.path.segments[1], back.path.offset.as_ref()).ok()?;
                if let Some(doc) = &parsed {
                    let other = resolve(doc, &back.path.segments[1], back.path.offset.as_ref()).ok()?;
                    if text_after(&dom, resolved) != text_after(doc, other) {
                        cfi_dom_mismatch += 1;
                        if cfi_dom_mismatch <= 3 {
                            println!(
                                "      DOM mismatch at {cfi}: {:?} vs {:?}",
                                text_after(&dom, resolved),
                                text_after(doc, other)
                            );
                        }
                    }
                }
                (chapter.page_of(resolved)? == page).then_some(())
            })();
            match ok {
                Some(()) => cfi_ok += 1,
                None => {
                    cfi_fail += 1;
                    if cfi_fail <= 5 {
                        let dom = chapter.cfi_dom();
                        let cfi = generate(&dom, point).ok().map(|(steps, offset)| {
                            CfiPath::new(vec![book.cfi_spine_steps(index), steps], offset).to_string()
                        });
                        let resolved = cfi.as_ref().and_then(|c| {
                            let back: Cfi = format!("epubcfi({c})").parse().ok()?;
                            resolve(&dom, &back.path.segments[1], back.path.offset.as_ref()).ok()
                        });
                        println!(
                            "      page {page}: start {point:?} {:?} -> {cfi:?} -> {resolved:?}; page_of(start) = {:?}, page_of(resolved) = {:?}; text {:?}",
                            chapter.pages()[page],
                            chapter.page_of(point),
                            resolved.and_then(|r| chapter.page_of(r)),
                            text_after(&dom, point)
                        );
                    }
                }
            }
        }

        // Render the first pages of the book (or all of them).
        for page in 0..pages {
            let wanted = match o.only {
                Some((doc, from, to)) => doc == index && (from..=to).contains(&page),
                None => o.all_pages || rendered < o.render,
            };
            if !wanted {
                continue;
            }
            let (w, h) = chapter.page_size_px();
            let r = renderer.get_or_insert_with(|| VelloCpuImageRenderer::new(w, h));
            let start = Instant::now();
            chapter.render_page(page, r, &mut buffer);
            render_time += start.elapsed();
            write_png(&out_dir.join(format!("{index:03}-{page:03}.png")), w, h, &buffer)?;
            rendered += 1;
        }
        total_pages += pages;
    }

    println!(
        "   total: {total_pages} pages; layout {:.2?} (slowest doc {} {:.1?}); render {rendered} pages {:.2?} ({:.1?}/page)",
        layout_time,
        slowest.1,
        slowest.0,
        render_time,
        render_time / rendered.max(1) as u32
    );
    println!("   cfi page starts: {cfi_ok} ok, {cfi_fail} failed, {cfi_dom_mismatch} differ between DOMs");
    Ok(())
}

/// The next characters of text after a position, to compare two DOMs.
fn text_after<D: CfiDom>(dom: &D, point: DomPoint<D::Node>) -> String {
    match point {
        DomPoint::Text { node, offset } => dom.text(node)[offset..].chars().take(16).collect(),
        DomPoint::Element(node) => format!("<{}>", dom.id(node).unwrap_or("element")),
    }
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}

fn peak_memory() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find(|l| l.starts_with("VmHWM")).map(|l| l.trim_start_matches("VmHWM:").trim().to_string())
}
