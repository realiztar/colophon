//! Covers of the books that are not EPUBs or comics: a PDF's first page,
//! an audiobook's embedded picture.

use std::path::Path;

use crate::covers::Pixels;

/// A PDF's first page, as its cover.
pub fn pdf_cover(_path: &Path) -> Option<Pixels> {
    None
}

/// The picture an audiobook carries.
pub fn audio_cover(_path: &Path) -> Option<Pixels> {
    None
}
