//! DjVu documents as pages, from colophon-djvu: painted for the viewer,
//! searched in their hidden text, and that text picked out where the
//! reader drags. Pages without hidden text can have it recognized (see
//! `recognized`).

use std::path::{Path, PathBuf};

use colophon_djvu::{Djvu, Rect, RenderOptions, SearchOptions};
use colophon_spike_ui::catalog::Kind;
use image::RgbaImage;

use crate::pictures::{Pages, Text};

/// A DjVu document, open.
struct DjvuPages(Djvu);

/// Opens the DjVu document at `path` for the viewer.
pub fn open(path: &Path) -> Result<Box<dyn Pages>, String> {
    match Djvu::open(path) {
        Ok(djvu) if djvu.page_count() > 0 => Ok(Box::new(DjvuPages(djvu))),
        Ok(_) => Err("the DjVu document has no pages".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// The document at `path`, whose file is `bytes`, as the library keeps it:
/// one file, once it opens. An indirect document's pages, files of their
/// own beside its index, are put together with it.
pub fn one_file(path: &Path, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let bytes = match Djvu::from_bytes(&bytes) {
        Ok(djvu) if djvu.page_count() > 0 => return Ok(bytes),
        Ok(_) => return Err("no pages".into()),
        Err(colophon_djvu::Error::Indirect(_)) => colophon_djvu::bundle(path).map_err(|e| e.to_string())?,
        Err(e) => return Err(e.to_string()),
    };
    match Djvu::from_bytes(&bytes) {
        Ok(djvu) if djvu.page_count() > 0 => Ok(bytes),
        Ok(_) => Err("no pages".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Leaves out of `files` the page files of the indirect DjVu documents
/// among them: each comes in with its index, as one book.
pub fn drop_page_files(files: &mut Vec<PathBuf>) {
    let mut pages = Vec::new();
    for file in files.iter().filter(|f| Kind::of(f) == Kind::Djvu) {
        match colophon_djvu::indirect_pages(file) {
            Ok(found) => pages.extend(found),
            Err(e) => log::warn!("DjVu {}: {e}", file.display()),
        }
    }
    files.retain(|f| !pages.contains(f));
}

impl Pages for DjvuPages {
    fn count(&self) -> usize {
        self.0.page_count()
    }

    fn size(&self, index: usize) -> (u32, u32) {
        // In the scan's own pixels: only the shape matters.
        let (w, h) = self.0.page_size(index).unwrap_or((2550.0, 3300.0));
        (w as u32, h as u32)
    }

    fn paint(&self, index: usize, width: u32, height: u32) -> Option<RgbaImage> {
        match self.0.render(index, &RenderOptions::fit(width.max(1), height.max(1))) {
            Ok(image) => Some(image),
            Err(e) => {
                log::warn!("DjVu page {index}: {e}");
                None
            }
        }
    }

    fn text(&self) -> Option<&dyn Text> {
        Some(self)
    }
}

impl Text for DjvuPages {
    fn search(&self, query: &str, limit: usize) -> Vec<(usize, String)> {
        let options = SearchOptions { max_hits: limit, ..SearchOptions::default() };
        self.0
            .search(query, &options)
            .into_iter()
            .map(|hit| {
                let words = format!("{}{}{}", hit.before, hit.matched, hit.after);
                let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
                (hit.page, format!("…{words}…"))
            })
            .collect()
    }

    fn boxes(&self, index: usize, query: &str) -> Vec<[f32; 4]> {
        let Ok(size) = self.0.page_size(index) else { return Vec::new() };
        let Ok(hits) = self.0.search_page(index, query, &SearchOptions::default()) else {
            return Vec::new();
        };
        hits.iter().flat_map(|hit| hit.rects.iter()).map(|r| fraction(r, size)).collect()
    }

    fn select(&self, index: usize, from: (f32, f32), to: (f32, f32)) -> (String, Vec<[f32; 4]>) {
        let Ok((w, h)) = self.0.page_size(index) else { return Default::default() };
        let at = |(x, y): (f32, f32)| (x * w, y * h);
        match self.0.select(index, at(from), at(to)) {
            Ok(selection) => (selection.text, selection.rects.iter().map(|r| fraction(r, (w, h))).collect()),
            Err(e) => {
                log::warn!("DjVu page {index}: {e}");
                Default::default()
            }
        }
    }

    /// A page without hidden text has none to search: its text can be
    /// recognized. A page whose text can't be read is left alone.
    fn has_text(&self, index: usize) -> bool {
        if !self.0.has_text() {
            return false;
        }
        match self.0.text(index) {
            Ok(runs) => runs.iter().flat_map(|r| r.text.chars()).any(|c| !c.is_whitespace()),
            Err(_) => true,
        }
    }
}

/// A rectangle in page pixels as fractions of the page.
fn fraction(r: &Rect, (w, h): (f32, f32)) -> [f32; 4] {
    [r.x / w, r.y / h, r.width / w, r.height / h]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The four-page book colophon-djvu tests with: its second page has
    /// hidden text, the third has letters with boxes of their own.
    fn book() -> Box<dyn Pages> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/colophon-djvu/tests/fixtures/book.djvu");
        open(&path).expect("the test book opens")
    }

    #[test]
    fn pages_keep_their_shape() {
        let pages = book();
        assert_eq!(pages.count(), 4);
        assert_eq!(pages.size(0), (600, 800));
        let image = pages.paint(0, 300, 300).expect("the page paints");
        assert_eq!(image.dimensions(), (225, 300));
    }

    #[test]
    fn searches_and_selects_the_hidden_text() {
        let pages = book();
        let text = pages.text().expect("DjVu has text");
        let found = text.search("hidden", 10);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, 1);
        assert!(found[0].1.contains("hidden text"), "{:?}", found[0].1);

        let boxes = text.boxes(1, "hidden");
        assert_eq!(boxes.len(), 1);
        let [x, y, w, h] = boxes[0];
        assert!(x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x + w <= 1.0 && y + h <= 1.0, "{boxes:?}");

        // From the first letter of the page to the middle of "hidden".
        let (picked, rects) = text.select(1, (0.0, 0.0), (x + w / 2.0, y + h / 2.0));
        assert!(picked.starts_with("Colophon reads DjVu\nhid"), "{picked:?}");
        assert_eq!(rects.len(), 2);

        // Nothing to find where there is no text: that page can have its
        // text recognized.
        assert!(text.boxes(0, "hidden").is_empty());
        assert!(!text.has_text(0) && text.has_text(1) && text.has_text(2));
    }

    #[test]
    fn the_library_keeps_one_file() {
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/colophon-djvu/tests/fixtures");
        let book = fixtures.join("book.djvu");
        let bytes = std::fs::read(&book).unwrap();
        assert_eq!(one_file(&book, bytes.clone()).unwrap(), bytes);

        // An indirect document, put together.
        let index = fixtures.join("indirect/index.djvu");
        let bundled = one_file(&index, std::fs::read(&index).unwrap()).unwrap();
        assert_eq!(Djvu::from_bytes(&bundled).unwrap().page_count(), 4);
        assert!(one_file(&book, b"not a djvu".to_vec()).is_err());

        // A folder of it is one book.
        let mut files: Vec<PathBuf> = ["index.djvu", "p1.djvu", "p2.djvu", "p3.djvu", "p4.djvu"]
            .iter()
            .map(|name| fixtures.join("indirect").join(name))
            .collect();
        files.push(book.clone());
        drop_page_files(&mut files);
        assert_eq!(files, [index, book]);
    }
}
