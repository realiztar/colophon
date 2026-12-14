//! Comics and manga for Colophon.
//!
//! - [`Comic`]: CBZ (ZIP), CB7 (7z), CBT (tar), CBR (RAR, with the `cbr`
//!   feature) or a folder of images; pages in natural order, sizes from the
//!   image headers, decoding scaled to the screen.
//! - [`Info`]: `ComicInfo.xml`, completed from the file name.
//! - [`content_bounds`]: auto-crop of uniform page borders.
//! - [`panels`]: panel detection for the guided view.

mod archive;
mod comic;
mod crop;
mod decode;
mod error;
mod info;
mod natural;
mod panels;

pub use comic::Comic;
pub use crop::{Rect, content_bounds};
pub use decode::decode_image;
pub use error::{Error, Result};
pub use image::RgbaImage;
pub use info::{Direction, Info, Manga, PageInfo, PageKind};
pub use panels::panels;
