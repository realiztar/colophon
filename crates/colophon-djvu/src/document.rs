//! Opening a DjVu document and reading its pages and metadata.

use std::path::{Component, Path, PathBuf};

use djvu_rs::{DjVuDocument, DjVuPage, DocError, Rotation};

use crate::error::{Error, Result};

/// An open DjVu document: a single page, a bundled document (every page in
/// one file), or an indirect one (an index file next to one file per page).
///
/// The document's parts are kept in memory, about the size of the file.
/// Decoded layers (the wavelet background, the JB2 mask, the text layer)
/// are kept for the pages rendered most recently, within
/// [`CACHE_BUDGET`](crate::CACHE_BUDGET) bytes, so turning back to a page or
/// zooming into it does not decode it again.
///
/// `Djvu` is `Send + Sync`: it can move to a worker thread, and several
/// threads may render or read different pages at the same time through a
/// shared reference (an `Arc<Djvu>`).
pub struct Djvu {
    doc: DjVuDocument,
    /// Whether any page has a hidden text layer.
    has_text: bool,
}

impl std::fmt::Debug for Djvu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Djvu").field("pages", &self.page_count()).finish_non_exhaustive()
    }
}

/// Document information, from the metadata DjVuLibre's `djvused set-meta`
/// writes (or the older `METa`/`METz` chunks). Most scanned books have
/// none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub publisher: Option<String>,
    pub year: Option<String>,
    pub keywords: Option<String>,
}

impl Djvu {
    /// Opens a DjVu file. An indirect document's index finds its page files
    /// in its own folder.
    pub fn open(path: impl AsRef<Path>) -> Result<Djvu> {
        let path = path.as_ref();
        let data = std::fs::read(path)?;
        if is_indirect(&data) {
            let folder = path.parent().unwrap_or(Path::new("."));
            let doc = DjVuDocument::parse_with_resolver(&data, Some(page_files(folder)))
                .map_err(|e| Error::Indirect(e.to_string()))?;
            return Ok(Djvu::new(doc));
        }
        Djvu::from_bytes(&data)
    }

    /// Opens a single-page or bundled DjVu held in memory. An indirect
    /// document's index can't open this way: its pages are other files.
    pub fn from_bytes(data: &[u8]) -> Result<Djvu> {
        if is_indirect(data) {
            return Err(Error::Indirect("its pages are separate files: open it from its folder".into()));
        }
        let doc = DjVuDocument::parse(data).map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(Djvu::new(doc))
    }

    fn new(doc: DjVuDocument) -> Djvu {
        let has_text = (0..doc.page_count()).filter_map(|i| doc.page(i).ok()).any(|page| {
            page.find_chunk(b"TXTz").is_some_and(|c| !c.is_empty())
                || page.find_chunk(b"TXTa").is_some_and(|c| !c.is_empty())
        });
        Djvu { doc, has_text }
    }

    /// Whether any page has a hidden text layer, the text an OCR program
    /// put under the picture: without one, there is nothing to search or
    /// select.
    pub fn has_text(&self) -> bool {
        self.has_text
    }

    pub fn page_count(&self) -> usize {
        self.doc().page_count()
    }

    /// Width and height in page pixels, after the page's rotation.
    pub fn page_size(&self, index: usize) -> Result<(f32, f32)> {
        let page = self.page(index)?;
        let (w, h) = (f32::from(page.width()), f32::from(page.height()));
        Ok(if quarter_turned(page) { (h, w) } else { (w, h) })
    }

    /// The page's resolution in dots per inch: page pixels per inch of paper.
    pub fn page_dpi(&self, index: usize) -> Result<u16> {
        Ok(self.page(index)?.dpi())
    }

    /// The document's metadata; empty when it has none or it can't be read.
    pub fn metadata(&self) -> Info {
        let meta = match self.doc().metadata() {
            Ok(Some(meta)) => meta,
            Ok(None) => return Info::default(),
            Err(e) => {
                log::debug!("djvu: metadata: {e}");
                return Info::default();
            }
        };
        let text = |field: Option<String>| field.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        Info {
            title: text(meta.title),
            author: text(meta.author),
            subject: text(meta.subject),
            publisher: text(meta.publisher),
            year: text(meta.year),
            keywords: text(meta.keywords),
        }
    }

    pub(crate) fn doc(&self) -> &DjVuDocument {
        &self.doc
    }

    pub(crate) fn page(&self, index: usize) -> Result<&DjVuPage> {
        let count = self.page_count();
        if index >= count {
            return Err(Error::PageOutOfRange { index, count });
        }
        self.doc().page(index).map_err(|e| Error::Invalid(e.to_string()))
    }
}

/// The DjVu file at `path` as one file: an indirect document's index and
/// page files put together in a bundled document, any other DjVu as it is.
/// For keeping a copy of the document that opens on its own.
pub fn bundle(path: impl AsRef<Path>) -> Result<Vec<u8>> {
    let path = path.as_ref();
    let data = std::fs::read(path)?;
    if !is_indirect(&data) {
        return Ok(data);
    }
    let folder = path.parent().unwrap_or(Path::new("."));
    let failed = |e: &dyn std::fmt::Display| Error::Indirect(e.to_string());
    let mut bundled = djvu_rs::djvu_mut::DjVuDocumentMut::from_indirect_resolved(&data, page_files(folder))
        .map_err(|e| failed(&e))?;
    // djvu-rs leaves the index's outline behind: put it back.
    let doc = DjVuDocument::parse_with_resolver(&data, Some(page_files(folder))).map_err(|e| failed(&e))?;
    if !doc.bookmarks().is_empty() {
        bundled.set_bookmarks(doc.bookmarks()).map_err(|e| failed(&e))?;
    }
    bundled.try_into_bytes().map_err(|e| failed(&e))
}

/// The page files of the indirect document whose index is at `path`, in
/// the index's folder; none for a DjVu in one file, of which only the first
/// bytes are read. For leaving them out when a whole folder is opened: they
/// belong to the index.
pub fn indirect_pages(path: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
    use std::io::Read;
    let path = path.as_ref();
    let mut head = Vec::new();
    std::fs::File::open(path)?.take(32).read_to_end(&mut head)?;
    if !indirect_head(&head) {
        return Ok(Vec::new());
    }
    let data = std::fs::read(path)?;
    let folder = path.parent().unwrap_or(Path::new("."));
    let doc = DjVuDocument::parse_with_resolver(&data, Some(page_files(folder)))
        .map_err(|e| Error::Indirect(e.to_string()))?;
    let directory = doc.component_directory().map_err(|e| Error::Invalid(e.to_string()))?;
    Ok(directory.into_iter().filter(|c| c.kind == 'P').map(|c| folder.join(c.id)).collect())
}

/// Whether the page is turned a quarter, so its width and height swap.
pub(crate) fn quarter_turned(page: &DjVuPage) -> bool {
    matches!(page.rotation(), Rotation::Cw90 | Rotation::Ccw90)
}

/// Whether the bytes are an indirect document's index: a multi-page
/// document whose directory says the pages are not inside it.
fn is_indirect(data: &[u8]) -> bool {
    let Ok(form) = djvu_rs::iff::parse_form(data) else { return false };
    if &form.form_type != b"DJVM" {
        return false;
    }
    // The first byte of the directory: its high bit is set when bundled.
    form.chunks.iter().find(|c| &c.id == b"DIRM").and_then(|c| c.data.first()).is_some_and(|f| f & 0x80 == 0)
}

/// Whether a file that starts with `head` is an indirect document's index,
/// told by the directory that comes first in a multi-page document.
fn indirect_head(head: &[u8]) -> bool {
    let head = head.strip_prefix(b"AT&T").unwrap_or(head);
    head.len() > 20
        && head.starts_with(b"FORM")
        && &head[8..16] == b"DJVMDIRM"
        // The directory's first byte: its high bit is set when bundled.
        && head[20] & 0x80 == 0
}

/// Reads the page files of an indirect document from `folder`. A name that
/// would leave the folder (an absolute path, "..") is refused: the index
/// comes from the file, and must not reach other files on the device.
fn page_files(folder: &Path) -> impl Fn(&str) -> Result<Vec<u8>, DocError> + use<> {
    let folder: PathBuf = folder.to_path_buf();
    move |name: &str| {
        let relative = Path::new(name);
        let fails =
            |source: DocError| DocError::IndirectResolve { name: name.to_string(), source: Box::new(source) };
        if name.is_empty() || !relative.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(fails(DocError::Malformed("page file name outside the document's folder")));
        }
        std::fs::read(folder.join(relative)).map_err(|e| fails(DocError::Io(e)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_files_stay_in_their_folder() {
        let folder = std::env::temp_dir().join(format!("colophon-djvu-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("pages")).unwrap();
        std::fs::write(folder.join("pages/p1.djvu"), b"page").unwrap();
        let read = page_files(&folder);
        assert_eq!(read("pages/p1.djvu").unwrap(), b"page");
        for outside in ["../p1.djvu", "pages/../../p1.djvu", "/etc/passwd", ""] {
            assert!(read(outside).is_err(), "{outside}");
        }
        assert!(read("p2.djvu").is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn tells_indirect_documents() {
        assert!(!is_indirect(b"AT&TFORM\0\0\0\x04DJVU"));
        assert!(!is_indirect(b"garbage"));
        let directory = |flags: u8| {
            let mut head = b"AT&TFORM\0\0\x01\0DJVMDIRM\0\0\0\x10".to_vec();
            head.push(flags);
            head
        };
        assert!(indirect_head(&directory(0x01)));
        assert!(indirect_head(&directory(0x01)[4..]));
        assert!(!indirect_head(&directory(0x81)));
        assert!(!indirect_head(b"AT&TFORM\0\0\0\x04DJVU"));
        assert!(!indirect_head(b""));
    }
}
