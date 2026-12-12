//! Renders one spine document whole (no pages) for comparison with a browser.
//!
//!     cargo run --release -p colophon-layout --example fidelity -- BOOK.epub OUT_DIR [SPINE_INDEX]
//!
//! Writes OUT_DIR/blitz.png (the document at 2× scale, as wide as a phone
//! page), OUT_DIR/blitz.json (the box of every `section` with an id, in CSS px)
//! and OUT_DIR/reader.css (the reader stylesheet, for the browser to apply too).
//! Hyphenation is off: browsers do not hyphenate the same words.
//! `tools/fidelity/compare.sh` runs the whole comparison.

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use colophon_epub::Book;
use colophon_layout::{Chapter, Settings};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [book, out, rest @ ..] = args.as_slice() else {
        return Err("usage: fidelity BOOK.epub OUT_DIR [SPINE_INDEX]".into());
    };
    let index: usize = rest.first().map(|s| s.parse()).transpose()?.unwrap_or(0);
    let out = Path::new(out);
    fs::create_dir_all(out)?;

    let book = Arc::new(Book::open(book)?);
    let settings = Settings { scale: 2.0, hyphenate: false, ..Settings::default() };
    let fonts = colophon_layout::font_context();
    let mut chapter = Chapter::layout(&book, index, &settings, &fonts)?;

    let width = (settings.page_width * settings.scale).round() as u32;
    let height = (chapter.document_height() * settings.scale).ceil() as u32;
    let mut renderer = VelloCpuImageRenderer::new(width, height);
    let mut buffer = Vec::new();
    chapter.render_region(0.0, (width, height), &mut renderer, &mut buffer);
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(out.join("blitz.png"))?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&buffer)?;

    let doc = chapter.document();
    let mut sections = Vec::new();
    let ids = doc.query_selector_all("section[id]").map_err(|e| format!("{e:?}"))?;
    for id in ids {
        let node = doc.get_node(id).ok_or("missing node")?;
        let name = node.attr(blitz_dom::local_name!("id")).unwrap_or_default();
        let top = node.absolute_position(0.0, 0.0).y;
        let height = node.final_layout().size.height;
        sections.push(format!(r#"{{"id":"{name}","top":{top:.2},"height":{height:.2}}}"#));
    }
    fs::write(out.join("blitz.json"), format!("[{}]\n", sections.join(",\n")))?;
    fs::write(out.join("reader.css"), settings.reader_css())?;
    println!("{} sections, {width}×{height} px → {}", sections.len(), out.display());
    Ok(())
}
