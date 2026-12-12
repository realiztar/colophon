//! EPUB reading for Colophon.
//!
//! - [`Book`]: package metadata, spine, table of contents and resources, with
//!   embedded-font deobfuscation and detection of DRM-protected files (which
//!   Colophon does not open).
//! - [`cfi`]: EPUB CFI model, parser and DOM mapping, used for every stored
//!   position (reading progress, bookmarks, highlights).
//! - [`text`]: plain-text extraction, used for progress positions and search.
//! - [`lang`]: book language from metadata or detection.

pub mod book;
pub mod cfi;
mod encryption;
mod entities;
mod error;
pub mod lang;
pub mod text;

pub use book::{Book, Creator, Metadata, SpineItem, TocEntry};
pub use error::{Error, Result};
