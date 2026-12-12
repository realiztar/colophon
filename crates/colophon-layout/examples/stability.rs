//! Position stability across typography: a position saved as an EPUB CFI
//! under one configuration must show the same text under any other.
//!
//! cargo run --release -p colophon-layout --example stability -- [--pages N] [--chars N] [--seed S] BOOK.epub...
//!
//! Every content document is laid out under several configurations (font
//! size, line height, page size, margins, justification, hyphenation). Then:
//!
//! - Reading positions: up to N page starts (default 25) per document and
//!   configuration, saved as CFIs. Each must lead back to its own page, and
//!   its text must be visible on the page `page_of` gives under every other
//!   configuration.
//! - Random positions (highlights, bookmarks): N random characters (default
//!   40) per document, visible on their page under every configuration.
//! - Pagination: pages without content, and lines cut by a page edge (only
//!   expected inside blocks taller than a page, like a two-column table).
//!   `SHOW_HIDDEN` and `SHOW_CUT` list the positions and lines behind those
//!   counts.
//!
//! A position is "visible" on a page when its whole line lies inside the page.

use std::sync::Arc;
use std::time::Instant;

use blitz_dom::FontContext;
use colophon_epub::Book;
use colophon_epub::cfi::dom::{CfiDom, DomPoint, NodeKind, generate, resolve};
use colophon_epub::cfi::{Cfi, CfiPath};
use colophon_layout::{Chapter, Settings, Theme};

struct Options {
    pages: usize,
    chars: usize,
    seed: u64,
    books: Vec<String>,
}

fn options() -> Options {
    let mut args = std::env::args().skip(1);
    let mut o = Options { pages: 25, chars: 40, seed: 0xC0105, books: Vec::new() };
    while let Some(arg) = args.next() {
        let mut number = || args.next().and_then(|n| n.parse().ok()).expect("a number");
        match arg.as_str() {
            "--pages" => o.pages = number() as usize,
            "--chars" => o.chars = number() as usize,
            "--seed" => o.seed = number(),
            _ => o.books.push(arg),
        }
    }
    o
}

/// The typographic configurations compared.
fn configs() -> Vec<(&'static str, Settings)> {
    let phone = Settings::default();
    vec![
        ("phone", phone.clone()),
        (
            "phone-small",
            Settings {
                font_size: 15.0,
                line_height: 1.35,
                margin_left: 16.0,
                margin_right: 16.0,
                page_width: 412.0 - 32.0,
                ..phone.clone()
            },
        ),
        (
            "phone-large",
            Settings { font_size: 24.0, line_height: 1.7, justify: false, hyphenate: false, ..phone.clone() },
        ),
        (
            "tablet",
            Settings { page_width: 680.0, page_height: 960.0, font_size: 20.0, scale: 2.0, ..phone.clone() },
        ),
        ("landscape", Settings { page_width: 820.0, page_height: 300.0, font_size: 18.0, ..phone.clone() }),
        (
            "desktop-night",
            Settings {
                page_width: 600.0,
                page_height: 860.0,
                scale: 1.0,
                hyphenate: false,
                theme: Theme::NIGHT,
                ..phone
            },
        ),
    ]
}

#[derive(Default)]
struct Tally {
    /// Positions checked (each under every configuration).
    checks: usize,
    ok: usize,
    /// Whole line not inside the page: cut by its edge (inside a block taller than a page).
    cut: usize,
    /// Text that is not laid out (`display: none`).
    hidden: usize,
    failed: usize,
    roundtrips: usize,
    roundtrip_failed: usize,
    pages: usize,
    empty_pages: usize,
    cut_lines: usize,
    examples: Vec<String>,
}

impl Tally {
    fn fail(&mut self, message: String) {
        self.failed += 1;
        if self.examples.len() < 12 {
            self.examples.push(message);
        }
    }
}

/// xorshift64*: deterministic and dependency-free.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    /// Up to `k` distinct indices below `n`, ascending.
    fn sample(&mut self, n: usize, k: usize) -> Vec<usize> {
        if n <= k {
            return (0..n).collect();
        }
        let mut picked: Vec<usize> = Vec::with_capacity(k);
        while picked.len() < k {
            let i = self.below(n);
            if !picked.contains(&i) {
                picked.push(i);
            }
        }
        picked.sort_unstable();
        picked
    }
}

fn main() {
    let o = options();
    let fonts = colophon_layout::font_context();
    let configs = configs();
    println!("configurations: {}", configs.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "));
    let mut total = Tally::default();
    let start = Instant::now();
    for path in &o.books {
        match run(path, &o, &fonts, &configs) {
            Ok(t) => {
                print_tally(path, &t);
                merge(&mut total, t);
            }
            Err(e) => println!("ERROR {path}: {e}"),
        }
    }
    print_tally("TOTAL", &total);
    println!("time: {:.1?}", start.elapsed());
}

fn print_tally(name: &str, t: &Tally) {
    println!(
        "{name}: {} positions × {} configs: {} ok, {} in cut lines, {} hidden, {} FAILED; \
         {} round trips, {} FAILED; {} pages, {} empty, {} lines cut by a page edge",
        t.checks,
        configs().len(),
        t.ok,
        t.cut,
        t.hidden,
        t.failed,
        t.roundtrips,
        t.roundtrip_failed,
        t.pages,
        t.empty_pages,
        t.cut_lines
    );
    for e in &t.examples {
        println!("   {e}");
    }
}

fn merge(total: &mut Tally, t: Tally) {
    total.checks += t.checks;
    total.ok += t.ok;
    total.cut += t.cut;
    total.hidden += t.hidden;
    total.failed += t.failed;
    total.roundtrips += t.roundtrips;
    total.roundtrip_failed += t.roundtrip_failed;
    total.pages += t.pages;
    total.empty_pages += t.empty_pages;
    total.cut_lines += t.cut_lines;
}

fn run(
    path: &str,
    o: &Options,
    fonts: &FontContext,
    configs: &[(&str, Settings)],
) -> Result<Tally, Box<dyn std::error::Error>> {
    let book = Arc::new(Book::open(path)?);
    let mut rng = Rng(o.seed ^ path.len() as u64);
    let mut t = Tally::default();
    for index in 0..book.spine().len() {
        let chapters = configs
            .iter()
            .map(|(_, settings)| Chapter::layout(&book, index, settings, fonts))
            .collect::<Result<Vec<_>, _>>()?;
        let prefix = book.cfi_spine_steps(index);
        let cfi_text =
            |steps, offset| Cfi::position(CfiPath::new(vec![prefix.clone(), steps], offset)).to_string();

        // Reading positions: page starts under each configuration.
        let mut positions = Vec::new();
        for (c, chapter) in chapters.iter().enumerate() {
            for page in rng.sample(chapter.pages().len(), o.pages) {
                let Some(point) = chapter.page_start(page) else { continue };
                let (steps, offset) = match generate(&chapter.cfi_dom(), point) {
                    Ok(cfi) => cfi,
                    Err(e) => {
                        t.fail(format!(
                            "doc {index} {}: no CFI for the start of page {page} ({point:?}): {e}",
                            configs[c].0
                        ));
                        continue;
                    }
                };
                // Back to the same page under the same configuration.
                t.roundtrips += 1;
                let back = resolve(&chapter.cfi_dom(), &steps, offset.as_ref()).ok();
                if back.and_then(|p| chapter.page_of(p)) != Some(page) {
                    t.roundtrip_failed += 1;
                    t.fail(format!(
                        "doc {index} {}: {} does not lead back to page {page}",
                        configs[c].0,
                        cfi_text(steps.clone(), offset.clone())
                    ));
                }
                positions.push((steps, offset));
            }
        }

        // Random characters, from the book's text.
        let dom = chapters[0].cfi_dom();
        let texts = text_nodes(&dom);
        let weights: usize = texts.iter().map(|&(_, len)| len).sum();
        for _ in 0..o.chars.min(weights) {
            let mut target = rng.below(weights);
            let Some(&(node, _)) = texts.iter().find(|&&(_, len)| {
                if target < len {
                    return true;
                }
                target -= len;
                false
            }) else {
                continue;
            };
            let text = dom.text(node);
            let visible: Vec<usize> =
                text.char_indices().filter(|(_, c)| !c.is_whitespace()).map(|(i, _)| i).collect();
            let offset = visible[rng.below(visible.len())];
            if let Ok(cfi) = generate(&dom, DomPoint::Text { node, offset }) {
                positions.push(cfi);
            }
        }

        // Every position under every configuration.
        for (steps, offset) in &positions {
            t.checks += 1;
            for (c, chapter) in chapters.iter().enumerate() {
                let dom = chapter.cfi_dom();
                let Ok(point) = resolve(&dom, steps, offset.as_ref()) else {
                    t.fail(format!(
                        "doc {index} {}: {} does not resolve",
                        configs[c].0,
                        cfi_text(steps.clone(), offset.clone())
                    ));
                    continue;
                };
                if let DomPoint::Text { node, .. } = point
                    && chapter.document().get_node(node).and_then(|n| n.inline_root_ancestor()).is_none()
                {
                    t.hidden += 1;
                    if std::env::var_os("SHOW_HIDDEN").is_some() {
                        eprintln!(
                            "hidden: doc {index} {}: {} {:?}",
                            configs[c].0,
                            cfi_text(steps.clone(), offset.clone()),
                            chapter.cfi_dom().text(match point {
                                DomPoint::Text { node, .. } => node,
                                DomPoint::Element(node) => node,
                            })
                        );
                    }
                    continue;
                }
                let (Some(page), Some((top, bottom))) = (chapter.page_of(point), chapter.extent_of(point))
                else {
                    t.fail(format!(
                        "doc {index} {}: no page for {}",
                        configs[c].0,
                        cfi_text(steps.clone(), offset.clone())
                    ));
                    continue;
                };
                let pages = chapter.pages();
                let p = pages[page];
                // An empty element in the gap a natural break leaves between
                // two pages shows nothing: it belongs to the page after it.
                let in_gap_before =
                    bottom - top < 0.01 && top < p.top && page > 0 && top >= pages[page - 1].bottom - 0.5;
                if (top >= p.top - 0.5 && bottom <= p.bottom + 0.5) || in_gap_before {
                    t.ok += 1;
                } else if top >= p.top - 0.5 && top < p.bottom {
                    t.cut += 1;
                    if t.examples.len() < 12 {
                        t.examples.push(format!(
                            "cut: doc {index} {}: {} on page {page} ({:.1}–{:.1}), line at {top:.1}–{bottom:.1}",
                            configs[c].0,
                            cfi_text(steps.clone(), offset.clone()),
                            p.top,
                            p.bottom
                        ));
                    }
                } else {
                    t.fail(format!(
                        "doc {index} {}: {} on page {page} ({:.1}–{:.1}) but its line is at {top:.1}–{bottom:.1}",
                        configs[c].0,
                        cfi_text(steps.clone(), offset.clone()),
                        p.top,
                        p.bottom
                    ));
                }
            }
        }

        // Pagination quality.
        for (c, chapter) in chapters.iter().enumerate() {
            let pages = chapter.pages();
            t.pages += pages.len();
            let atoms = chapter.atoms();
            for p in pages {
                if !atoms.iter().any(|a| a.bottom > p.top + 0.5 && a.top < p.bottom - 0.5)
                    && !atoms.is_empty()
                {
                    t.empty_pages += 1;
                }
            }
            for w in pages.windows(2) {
                let edge = w[0].bottom;
                for a in atoms.iter().filter(|a| a.top < edge - 0.5 && a.bottom > edge + 0.5) {
                    t.cut_lines += 1;
                    if std::env::var_os("SHOW_CUT").is_some() {
                        eprintln!(
                            "cut by a page edge: doc {index} {}: atom {:.1}–{:.1} ({:.1} tall), edge at {edge:.1}",
                            configs[c].0,
                            a.top,
                            a.bottom,
                            a.bottom - a.top
                        );
                    }
                }
            }
        }
    }
    Ok(t)
}

/// Text nodes with visible characters, in document order, with their length.
fn text_nodes<D: CfiDom>(dom: &D) -> Vec<(D::Node, usize)> {
    let mut out = Vec::new();
    let Some(root) = dom.root_element() else { return out };
    // The first element of <html> is <head> (XHTML requires one): nothing in it is laid out.
    let mut stack: Vec<D::Node> =
        dom.children(root).into_iter().filter(|&n| dom.kind(n) == NodeKind::Element).skip(1).collect();
    stack.reverse();
    while let Some(node) = stack.pop() {
        match dom.kind(node) {
            NodeKind::Text => {
                let len = dom.text(node).chars().filter(|c| !c.is_whitespace()).count();
                if len > 0 {
                    out.push((node, len));
                }
            }
            NodeKind::Element => stack.extend(dom.children(node).into_iter().rev()),
            NodeKind::Other => {}
        }
    }
    out
}
