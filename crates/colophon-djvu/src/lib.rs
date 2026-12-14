//! DjVu for Colophon, in pure Rust on top of
//! [djvu-rs](https://github.com/matyushkin/djvu-rs).
//!
//! - [`Djvu`]: open a file (a single page, a bundled document, or an
//!   indirect document's index next to its page files), page count, sizes
//!   and resolution, document [`Info`]; [`bundle`] puts an indirect
//!   document in one file.
//! - [`Djvu::render`]: a page to an RGBA bitmap at any size.
//! - [`Djvu::text`], [`Djvu::page_text`]: the hidden text layer (what OCR
//!   read) with character boxes, for selection and highlights;
//!   [`Djvu::select`] the text between two points; [`Djvu::search`] with
//!   match boxes.
//! - [`Djvu::outline`]: the table of contents.
//!
//! Positions are in page pixels (the scan's own, at [`Djvu::page_dpi`])
//! with the origin at the top left of the page as shown (after its
//! rotation), the same space as [`Djvu::page_size`];
//! [`RenderGeometry::scale`] maps them to bitmap pixels.

mod document;
mod error;
mod geom;
mod outline;
mod render;
mod search;
mod text;

pub use document::{Djvu, Info, bundle, indirect_pages};
pub use error::{Error, Result};
pub use geom::Rect;
pub use image::RgbaImage;
pub use outline::OutlineItem;
pub use render::{CACHE_BUDGET, MAX_PIXELS, MAX_SIDE, RenderGeometry, RenderOptions, Size};
pub use search::{Hit, SearchOptions};
pub use text::{Selection, TextRun};
