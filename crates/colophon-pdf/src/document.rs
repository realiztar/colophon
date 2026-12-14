//! Opening a PDF and reading its pages and document information.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{InterpreterSettings, RenderContent};
use hayro::hayro_syntax::object::{Dict, Object, ObjectIdentifier};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError};

use crate::error::{Error, Result};
use crate::geom::kurbo::{Affine, Point};
use crate::labels;
use crate::security::encryption_error;
use crate::strings::decode_text;

/// An open PDF document.
///
/// The whole file is kept in memory, and so is the decoded content of each
/// page once it has been rendered or read (hayro caches it); open the file
/// again to let that go. `Pdf` is `Send + Sync`: it can move to a worker
/// thread, and several threads may render or extract different pages at the
/// same time through a shared reference (an `Arc<Pdf>`).
pub struct Pdf {
    inner: hayro::hayro_syntax::Pdf,
    /// Page dictionaries' object ids, for links and outline entries.
    page_ids: HashMap<ObjectIdentifier, usize>,
}

impl std::fmt::Debug for Pdf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pdf").field("pages", &self.page_count()).finish_non_exhaustive()
    }
}

/// Document information.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    /// The application that made the original document.
    pub creator: Option<String>,
    /// The application that wrote the PDF.
    pub producer: Option<String>,
    /// The label of every page ("i", "ii", "1", "A-1"...), empty when the
    /// PDF defines none (then pages are simply numbered from 1).
    pub page_labels: Vec<String>,
}

impl Pdf {
    /// Opens a PDF file. Files encrypted with an empty user password (most
    /// "protected" PDFs: no copying or printing) open normally.
    pub fn open(path: impl AsRef<Path>) -> Result<Pdf> {
        Pdf::from_bytes(std::fs::read(path)?)
    }

    /// Opens a PDF that needs a password (the user or the owner password).
    pub fn open_with_password(path: impl AsRef<Path>, password: &str) -> Result<Pdf> {
        Pdf::from_bytes_with_password(std::fs::read(path)?, password)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Pdf> {
        Pdf::load(data, "")
    }

    pub fn from_bytes_with_password(data: Vec<u8>, password: &str) -> Result<Pdf> {
        Pdf::load(data, password)
    }

    fn load(data: Vec<u8>, password: &str) -> Result<Pdf> {
        let data = Arc::new(data);
        let inner = match hayro::hayro_syntax::Pdf::new_with_password(data.clone(), password) {
            Ok(inner) => inner,
            Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => {
                return Err(if password.is_empty() { Error::PasswordRequired } else { Error::WrongPassword });
            }
            Err(LoadPdfError::Decryption(e)) => {
                return Err(encryption_error(&data).unwrap_or_else(|| Error::Invalid(e.to_string())));
            }
            Err(LoadPdfError::Invalid) => {
                return Err(encryption_error(&data)
                    .unwrap_or_else(|| Error::Invalid("not a PDF, or too damaged to read".to_string())));
            }
        };
        let page_ids = inner
            .pages()
            .iter()
            .enumerate()
            .filter_map(|(i, page)| Some((page.raw().obj_id()?, i)))
            .collect();
        Ok(Pdf { inner, page_ids })
    }

    pub fn page_count(&self) -> usize {
        self.inner.pages().len()
    }

    /// Width and height in points, after the page's `/Rotate`.
    pub fn page_size(&self, index: usize) -> Result<(f32, f32)> {
        Ok(self.page(index)?.render_dimensions())
    }

    pub fn metadata(&self) -> Info {
        let meta = self.inner.metadata();
        let text = |field: &Option<Box<[u8]>>| field.as_deref().map(decode_text).filter(|s| !s.is_empty());
        Info {
            title: text(&meta.title),
            author: text(&meta.author),
            subject: text(&meta.subject),
            keywords: text(&meta.keywords),
            creator: text(&meta.creator),
            producer: text(&meta.producer),
            page_labels: self.page_labels(),
        }
    }

    /// The label of every page, empty when the PDF defines none.
    pub fn page_labels(&self) -> Vec<String> {
        match self.catalog().and_then(|c| c.get::<Dict<'_>>(b"PageLabels")) {
            Some(tree) => labels::page_labels(&tree, self.page_count()),
            None => Vec::new(),
        }
    }

    pub(crate) fn page(&self, index: usize) -> Result<&Page<'_>> {
        let pages = self.inner.pages();
        pages.get(index).ok_or(Error::PageOutOfRange { index, count: pages.len() })
    }

    pub(crate) fn catalog(&self) -> Option<Dict<'_>> {
        let xref = self.inner.xref();
        xref.get::<Dict<'_>>(xref.root_id())
    }

    /// The page a page dictionary reference points to.
    pub(crate) fn page_index(&self, id: ObjectIdentifier) -> Option<usize> {
        self.page_ids.get(&id).copied()
    }

    /// Resolves a destination (an explicit array, a named destination or a
    /// dictionary holding `/D`) to a page and, when given, the y of the top
    /// of the view in page space.
    pub(crate) fn resolve_dest(&self, dest: &Object<'_>, depth: u32) -> Option<(usize, Option<f32>)> {
        if depth > 4 {
            return None;
        }
        match dest {
            Object::Array(array) => self.explicit_dest(array),
            Object::Name(name) => {
                let named = self.catalog()?.get::<Dict<'_>>(b"Dests")?.get::<Object<'_>>(name.as_ref())?;
                self.resolve_dest(&named, depth + 1)
            }
            Object::String(name) => {
                let tree = self.catalog()?.get::<Dict<'_>>(b"Names")?.get::<Dict<'_>>(b"Dests")?;
                let named = name_tree_lookup(&tree, name.as_bytes(), 0)?;
                self.resolve_dest(&named, depth + 1)
            }
            Object::Dict(dict) => self.resolve_dest(&dict.get::<Object<'_>>(b"D")?, depth + 1),
            _ => None,
        }
    }

    fn explicit_dest(&self, array: &hayro::hayro_syntax::object::Array<'_>) -> Option<(usize, Option<f32>)> {
        use hayro::hayro_syntax::object::MaybeRef;
        let mut items = array.raw_iter();
        let page = match items.next()? {
            MaybeRef::Ref(r) => self.page_index(r.into())?,
            // Some writers use a page number.
            MaybeRef::NotRef(Object::Number(n)) => usize::try_from(n.as_i64()).ok()?,
            MaybeRef::NotRef(Object::Dict(d)) => self.page_index(d.obj_id()?)?,
            MaybeRef::NotRef(_) => return None,
        };
        if page >= self.page_count() {
            return None;
        }
        let params: Vec<Option<f32>> = array
            .iter::<Object<'_>>()
            .skip(2)
            .map(|o| match o {
                Object::Number(n) => Some(n.as_f32()),
                _ => None,
            })
            .collect();
        let kind = array.iter::<Object<'_>>().nth(1).and_then(|o| match o {
            Object::Name(n) => Some(n.as_ref().to_vec()),
            _ => None,
        });
        let (left, top) = match kind.as_deref() {
            Some(b"XYZ") => (params.first().copied().flatten(), params.get(1).copied().flatten()),
            Some(b"FitH" | b"FitBH") => (None, params.first().copied().flatten()),
            Some(b"FitR") => (params.first().copied().flatten(), params.get(3).copied().flatten()),
            _ => (None, None),
        };
        let top = top.map(|top| {
            let page_ref = &self.inner.pages()[page];
            let crop = page_ref.intersected_crop_box();
            let user = Point::new(left.map_or(crop.x0, f64::from), f64::from(top));
            let to_page: Affine = page_ref.initial_transform(true).to_kurbo();
            let (_, height) = page_ref.render_dimensions();
            ((to_page * user).y as f32).clamp(0.0, height)
        });
        Some((page, top))
    }
}

/// Settings for interpreting a page: page content, and annotations when
/// asked. Interpreter warnings go to the log.
pub(crate) fn interpreter_settings(annotations: bool) -> InterpreterSettings {
    let mut content = RenderContent::PAGE;
    if annotations {
        content |= RenderContent::ANNOTATIONS;
    }
    InterpreterSettings {
        render_content: content,
        warning_sink: Arc::new(|warning| log::debug!("pdf: {warning:?}")),
        ..InterpreterSettings::default()
    }
}

/// Finds `key` in a name tree (`/Names` leaves, `/Kids` with `/Limits`).
fn name_tree_lookup<'a>(node: &Dict<'a>, key: &[u8], depth: u32) -> Option<Object<'a>> {
    use hayro::hayro_syntax::object::{Array, String as PdfString};
    if depth > 32 {
        return None;
    }
    if let Some(names) = node.get::<Array<'a>>(b"Names") {
        let mut items = names.iter::<Object<'a>>();
        while let (Some(k), Some(v)) = (items.next(), items.next()) {
            if let Object::String(k) = k
                && k.as_bytes() == key
            {
                return Some(v);
            }
        }
    }
    for kid in node.get::<Array<'a>>(b"Kids")?.iter::<Dict<'a>>() {
        if let Some(limits) = kid.get::<Array<'a>>(b"Limits") {
            let mut bounds = limits.iter::<PdfString<'a>>();
            if let (Some(lo), Some(hi)) = (bounds.next(), bounds.next())
                && (key < lo.as_bytes() || key > hi.as_bytes())
            {
                continue;
            }
        }
        if let Some(found) = name_tree_lookup(&kid, key, depth + 1) {
            return Some(found);
        }
    }
    None
}
