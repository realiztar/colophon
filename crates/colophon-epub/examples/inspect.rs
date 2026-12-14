//! Opens EPUBs and prints what Colophon reads from them, with timings.
//!
//! `cargo run --release -p colophon-epub --example inspect -- corpus/*.epub`
//!
//! Also checks, on every document, that a CFI generated for every text position
//! resolves back to the same position (`--no-cfi` skips it).

use std::time::Instant;

use colophon_epub::Book;
use colophon_epub::cfi::dom::{CfiDom, DomPoint, NodeKind, generate, resolve};
use colophon_epub::cfi::{Cfi, CfiPath, roxml};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let check_cfi = !args.iter().any(|a| a == "--no-cfi");
    for path in args.iter().filter(|a| !a.starts_with("--")) {
        println!("== {path}");
        if let Err(e) = inspect(path, check_cfi) {
            println!("   ERROR: {e}");
        }
    }
}

fn inspect(path: &str, check_cfi: bool) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let book = Book::open(path)?;
    let opened = start.elapsed();

    let meta = book.metadata();
    let creators: Vec<String> =
        meta.creators.iter().map(|c| format!("{} ({})", c.name, c.roles.join(","))).collect();
    println!("   title:      {}", meta.title.as_deref().unwrap_or("?"));
    println!("   creators:   {}", creators.join("; "));
    println!("   published:  {}", meta.published.as_deref().unwrap_or("?"));
    if let Some(series) = &meta.series {
        println!("   series:     {} #{:?}", series.name, series.position);
    }
    let start = Instant::now();
    let detected = book.detect_language();
    let detect_time = start.elapsed();
    println!(
        "   language:   {:?} (declared {:?}, detected {:?}, {:.0?})",
        book.language(),
        meta.languages,
        detected.map(|d| format!(
            "{} {:.2}{}",
            d.code,
            d.confidence,
            if d.reliable { "" } else { " unreliable" }
        )),
        detect_time
    );
    let toc_len: usize = count_toc(book.toc());
    let toc_unmapped = unmapped_toc(book.toc());
    println!(
        "   spine:      {} items ({} non-linear); toc {} entries ({} outside spine); cover {:?}",
        book.spine().len(),
        book.spine().iter().filter(|s| !s.linear).count(),
        toc_len,
        toc_unmapped,
        book.cover_path()
    );
    println!("   cfi prefix: {}", CfiPath::new(vec![book.cfi_spine_steps(0)], None));
    let landmarks: Vec<String> = book.landmarks().into_iter().map(|l| l.kind).collect();
    let pages = book.page_list();
    println!(
        "   epub {}:   landmarks [{}]; page list {} pages ({}…)",
        book.version(),
        landmarks.join(", "),
        pages.len(),
        pages.iter().take(3).map(|p| p.label.as_str()).collect::<Vec<_>>().join(", ")
    );
    let start = Instant::now();
    let features = book.features();
    let features_time = start.elapsed();
    println!("   features:   {features:?} ({features_time:.1?})");
    let start = Instant::now();
    let figures = book.figures();
    let figures_time = start.elapsed();
    let mut kinds: Vec<(colophon_epub::FigureKind, usize)> = Vec::new();
    for figure in &figures {
        match kinds.iter_mut().find(|(k, _)| *k == figure.kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((figure.kind, 1)),
        }
    }
    println!("   figures:    {} {kinds:?} ({figures_time:.1?})", figures.len());
    for figure in figures.iter().take(5) {
        println!("      {:?} {:?} in {} at {}", figure.kind, figure.label, figure.spine_index, figure.cfi);
    }

    let start = Instant::now();
    let stats = book.text_stats();
    let text_time = start.elapsed();
    let total = stats.iter().copied().fold(Default::default(), |a: colophon_epub::text::TextStats, b| a + b);
    println!(
        "   text:       {} chars, {} words; open {:.1?}, all text {:.1?}",
        total.chars, total.words, opened, text_time
    );

    if check_cfi {
        let start = Instant::now();
        let (mut points, mut failures, mut unparsed) = (0usize, 0usize, 0usize);
        for index in 0..book.spine().len() {
            let source = book.document(index)?;
            let source = roxml::xml_compatible(&source);
            let Ok(doc) = roxml::parse(&source) else {
                unparsed += 1;
                continue;
            };
            let prefix = book.cfi_spine_steps(index);
            let (p, f) = round_trip_document(&doc, &prefix);
            points += p;
            failures += f;
        }
        println!(
            "   cfi:        {points} positions round-tripped, {failures} failures, {unparsed} unparseable documents ({:.1?})",
            start.elapsed()
        );
    }
    Ok(())
}

/// Generates a CFI for every character boundary of every text node, prints it,
/// parses it back and resolves it; returns (positions, failures).
fn round_trip_document(doc: &roxmltree::Document<'_>, prefix: &[colophon_epub::cfi::Step]) -> (usize, usize) {
    let (mut points, mut failures) = (0, 0);
    for node in doc.descendants().filter(|n| n.is_text()) {
        let id = node.id();
        if doc.kind(id) != NodeKind::Text {
            continue;
        }
        let text = doc.text(id);
        if text.trim().is_empty() {
            continue;
        }
        let offsets = text.char_indices().map(|(i, _)| i).chain([text.len()]);
        for offset in offsets {
            points += 1;
            let point = DomPoint::Text { node: id, offset };
            let ok = (|| {
                let (steps, off) = generate(doc, point).ok()?;
                let cfi = Cfi::position(CfiPath::new(vec![prefix.to_vec(), steps], off));
                let parsed: Cfi = cfi.to_string().parse().ok()?;
                let back = resolve(doc, &parsed.path.segments[1], parsed.path.offset.as_ref()).ok()?;
                same_position(doc, back, point).then_some(())
            })();
            if ok.is_none() {
                failures += 1;
                if failures <= 3 {
                    println!(
                        "      round-trip failure at {point:?} in {:?}",
                        &text[..offset.min(text.len())]
                    );
                }
            }
        }
    }
    (points, failures)
}

/// Positions are equal, or both sit at the same boundary between adjacent text
/// nodes of one run (CFI can't tell those apart).
fn same_position(
    doc: &roxmltree::Document<'_>,
    a: DomPoint<roxmltree::NodeId>,
    b: DomPoint<roxmltree::NodeId>,
) -> bool {
    a == b
        || matches!((a, b), (DomPoint::Text { node: na, offset: oa }, DomPoint::Text { node: nb, offset: ob })
            if doc.text(na).len() == oa && ob == 0 || doc.text(nb).len() == ob && oa == 0)
}

fn count_toc(entries: &[colophon_epub::TocEntry]) -> usize {
    entries.iter().map(|e| 1 + count_toc(&e.children)).sum()
}

fn unmapped_toc(entries: &[colophon_epub::TocEntry]) -> usize {
    entries.iter().map(|e| usize::from(e.spine_index.is_none()) + unmapped_toc(&e.children)).sum()
}
