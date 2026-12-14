//! PDFs, as pages for the viewer: painted, searched, their text selected.

use std::path::Path;

use crate::pictures::Pages;

/// Opens the PDF at `path`.
pub fn open(_path: &Path) -> Result<Box<dyn Pages>, String> {
    Err("PDF".into())
}
