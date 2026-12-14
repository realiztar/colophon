//! Covers of the books that are not EPUBs or comics: a PDF's first page,
//! an audiobook's embedded picture.

use std::path::Path;

use crate::covers::Pixels;

/// A PDF's first page, as its cover.
pub fn pdf_cover(path: &Path) -> Option<Pixels> {
    let pdf = colophon_pdf::Pdf::open(path).ok()?;
    let image = pdf.render(0, &colophon_pdf::RenderOptions::fit(1000, 1500)).ok()?;
    Some(Pixels { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

/// The picture an audiobook carries (or its folder's cover image).
pub fn audio_cover(path: &Path) -> Option<Pixels> {
    let cover = colophon_audio::audiobook::open(path).ok()?.cover?;
    match image::load_from_memory(&cover.data) {
        Ok(image) => {
            let image = image.to_rgba8();
            Some(Pixels { width: image.width(), height: image.height(), rgba: image.into_raw() })
        }
        Err(e) => {
            log::warn!("{}: cover: {e}", path.display());
            None
        }
    }
}
