//! PDF for Colophon, in pure Rust on top of [hayro](https://github.com/LaurenzV/hayro).
//!
//! - [`Pdf`]: open a file (with a password if needed), page count and
//!   sizes, document [`Info`] and page labels.
//! - [`Pdf::render`]: a page, or part of it, to an RGBA bitmap at any size
//!   and rotation.
//! - [`Pdf::text`], [`Pdf::page_text`]: text with character boxes, for
//!   selection and highlights; [`Pdf::search`] with match boxes.
//! - [`Pdf::outline`], [`Pdf::links`]: table of contents and links.
//! - [`Pdf::content_bounds`]: margins to crop; [`Pdf::is_scanned`]: pages
//!   that are pictures of text and would need OCR.
//!
//! Positions are in page points with the origin at the top left of the page
//! as shown (after its `/Rotate`), the same space as [`Pdf::page_size`];
//! [`RenderGeometry`] maps them to bitmap pixels.
//!
//! PDFs encrypted with the standard security handler open with an empty
//! password (most "protected" PDFs) or the reader's password. DRM (Adobe
//! ADEPT, LiveCycle, FileOpen, LCP...) is refused with
//! [`Error::Unsupported`].

mod document;
mod error;
mod geom;
mod labels;
mod outline;
mod render;
mod search;
mod security;
mod strings;
mod text;

pub use document::{Info, Pdf};
pub use error::{Error, Result};
pub use geom::Rect;
pub use image::RgbaImage;
pub use outline::{Link, LinkTarget, OutlineItem};
pub use render::{MAX_PIXELS, MAX_SIDE, RenderGeometry, RenderOptions, Size};
pub use search::{Hit, SearchOptions};
pub use text::TextRun;
