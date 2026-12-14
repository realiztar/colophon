//! EPUB reading for Colophon.
//!
//! - [`Book`]: package metadata, spine, table of contents and resources, with
//!   embedded-font deobfuscation and detection of DRM-protected files (which
//!   Colophon does not open).
//! - [`navigation`]: landmarks and the print page list.
//! - [`figures`]: an index of illustrations, tables, equations, audio and video.
//! - [`features`]: what a book uses (fixed layout, vertical writing, MathML…).
//! - [`rendition`]: fixed-layout pages, their size and their side of a spread.
//! - [`overlay`]: EPUB 3 Media Overlays, for read-aloud.
//! - [`lcp`]: Readium LCP licenses, to explain a protected book, and the
//!   public basic test profile.
//! - [`cfi`]: EPUB CFI model, parser and DOM mapping, used for every stored
//!   position (reading progress, bookmarks, highlights).
//! - [`text`]: plain-text extraction, used for progress positions and search.
//! - [`lang`]: book language from metadata or detection.
//! - [`watermark`]: the traces of social DRM (a shop's watermark), to tell
//!   the reader; never removed.

pub mod book;
pub mod cfi;
mod encryption;
mod entities;
mod error;
pub mod features;
pub mod figures;
pub mod lang;
pub mod lcp;
pub mod navigation;
pub mod overlay;
pub mod rendition;
#[cfg(test)]
mod testing;
pub mod text;
pub mod watermark;

pub use book::{Book, Creator, Metadata, SpineItem, TocEntry};
pub use error::{Error, Result};
pub use features::Features;
pub use figures::{Figure, FigureKind};
pub use lcp::{LcpLicense, lcp_license, lcp_license_from_bytes};
pub use navigation::{Landmark, PageTarget};
pub use overlay::Clip;
pub use rendition::{PageSpread, Spreads};
pub use watermark::Watermark;
