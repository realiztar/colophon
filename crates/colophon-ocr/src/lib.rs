//! OCR for Colophon: the text of scanned pages, in pure Rust on top of
//! [ocrs](https://github.com/robertknight/ocrs) and its inference engine
//! [RTen](https://github.com/robertknight/rten).
//!
//! - [`download_models`]: fetches the two neural networks ocrs needs
//!   ([`DOWNLOAD_SIZE`], about 12 MB) into a folder of the app's. This is
//!   the only thing here that touches the network, and only when called:
//!   the app asks the reader first. [`models_present`] says whether they
//!   are there.
//! - [`Ocr::load`], then [`Ocr::recognize`]: an RGBA image (a page from
//!   `colophon-pdf`'s renderer) to a [`Page`] of [`Line`]s and [`Word`]s,
//!   each with its box in pixels and as fractions of the image, and the
//!   page's plain text, [`Page::text`], for search.
//!
//! ```no_run
//! use std::path::Path;
//!
//! use colophon_ocr::{Ocr, download_models, models_present};
//!
//! # fn main() -> colophon_ocr::Result<()> {
//! # let image = colophon_ocr::RgbaImage::new(1, 1);
//! let dir = Path::new("/data/colophon/ocr-models");
//! if !models_present(dir) {
//!     // Only once the reader has agreed.
//!     download_models(dir, |p| {
//!         println!("{:.0}%", p.fraction() * 100.0);
//!         true
//!     })?;
//! }
//! let ocr = Ocr::load(dir)?;
//! let page = ocr.recognize(&image)?;
//! for word in page.words() {
//!     println!("{} at {:?}", word.text, word.frac);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # From a PDF page
//!
//! Render the whole page with no extra rotation, about 1200 to 1600 pixels
//! tall. A word's [`Word::frac`] times the page size in points is then its
//! box in page points, the space of `colophon-pdf`'s text runs and search
//! hits. Rendering larger doesn't read better and costs memory; down to
//! about 800 pixels tall, a book page still read nearly as well. The text
//! must be upright: if a page was scanned on its side with no `/Rotate` to
//! set it straight, render it turned and map the boxes back with
//! `RenderGeometry::pixels_to_page`.
//!
//! # What it reads
//!
//! Printed text in the Latin alphabet, as the ocrs models know it: the
//! unaccented letters A to Z and a to z, digits and ASCII punctuation. So
//! English reads well; Spanish, French, German, Portuguese, Italian and
//! the like lose their accents and special letters: á, ñ, ç, ü, ß... most
//! often come out as `?`, sometimes as the plain letter or a wrong one
//! ("rocín" reads "roc?n"), and now and then a plain letter comes out as
//! `?` too. A search that ignores accents and lets `?` stand for any
//! letter still finds most words. No other script (Greek,
//! Cyrillic, CJK, Arabic, Hebrew...), no vertical text, no handwriting.
//! The euro sign comes out as "E" (ocrs's alphabet has an "E" in its
//! place). Text should be upright; a slight skew is fine. Typical slips are
//! case in short words ("Or"), "I" and "a" merged with a neighbour, and
//! quotes.
//!
//! On a synthetic book page (40 lines, 617 words of 25 pt text, 1138 by
//! 1602 px), 99% of the characters and 94% of the words came out exactly
//! right; with a scan's blur, noise, JPEG and a 0.8° skew, 97% and 84%.
//!
//! # Time and memory
//!
//! That page takes about 1.6 seconds on 4 cores of a 2.1 GHz Xeon (release
//! build, other work running): 0.2 s to find the words, the rest to read
//! the lines. Reading takes about the same time whatever the render size,
//! since each line is scaled to a fixed height: what counts is how much
//! text there is. Phones will be slower; [`Ocr::recognize_with`] reports
//! progress and can stop. The process peaked at about 385 MB with the
//! default [`Options`] (680 MB reading all the lines at once), of which 30
//! MB are the models, the program and the image.
//!
//! Detection sees the image at a fixed 600 by 800 pixels. Images that
//! would shrink more than 2.5 times on a side (a two-page spread, a page
//! rendered very large, a wide strip) are detected in overlapping tiles,
//! about 0.2 s each, so that the boxes stay precise.
//!
//! The work runs on RTen's thread pool: one thread per physical core. The
//! `RTEN_NUM_THREADS` environment variable sets another count; it is read
//! once, when the pool starts. Build `ocrs` and the `rten` crates with
//! optimizations even in debug builds (the workspace does, for all
//! dependencies): unoptimized they are many times slower.
//!
//! # Licenses
//!
//! ocrs and RTen are MIT or Apache-2.0. The models were trained by the
//! ocrs project on Google's HierText dataset and inherit its CC BY-SA 4.0.
//! That sits well with GPL-3.0: they are data the program loads, fetched
//! apart from it, and Creative Commons lists GPLv3 as a compatible license
//! for adaptations of BY-SA 4.0 works. Colophon doesn't ship them; if it
//! ever hosts a copy, it must credit them ([`MODELS_ATTRIBUTION`]) and keep
//! their license.

mod engine;
mod error;
mod models;
mod page;
#[cfg(not(target_os = "android"))]
mod tesseract;
mod tiles;
#[cfg(not(target_os = "android"))]
pub use tesseract::Tesseract;

pub use engine::{Ocr, Options};
pub use error::{Error, Result};
pub use image::RgbaImage;
pub use models::{
    DETECTION_MODEL, DOWNLOAD_SIZE, MODELS, MODELS_ATTRIBUTION, ModelFile, Progress, RECOGNITION_MODEL,
    download_models, models_present,
};
pub use page::{Line, Page, Rect, Word};
