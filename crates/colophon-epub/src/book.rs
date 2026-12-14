//! An opened EPUB: metadata, reading order (spine), table of contents and resources.
//!
//! Paths: every resource is identified by its absolute, percent-*decoded* path inside
//! the container, e.g. `/OEBPS/Text/capítulo 1.xhtml`. Relative links found in content
//! documents are resolved with [`resolve_href`].

use std::fmt;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use rbook::Epub;

use crate::cfi::Step;
use crate::encryption::{Encryption, percent_decode};
use crate::error::{Error, Result};
use crate::features::Features;
use crate::figures::Figure;
use crate::navigation::PageTarget;

/// Book-level metadata, as declared by the publisher in the package document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub title: Option<String>,
    pub creators: Vec<Creator>,
    /// Languages declared in `dc:language`, as written (BCP 47 tags such as `es-AR`).
    pub languages: Vec<String>,
    /// The package's unique identifier (ISBN, UUID, URL…).
    pub identifier: Option<String>,
    pub publisher: Option<String>,
    /// Publication date as written in the metadata (`1605`, `2004-01-21`…).
    pub published: Option<String>,
    pub description: Option<String>,
    pub subjects: Vec<String>,
    /// Series name and position, from EPUB 3 collections or Calibre metadata.
    pub series: Option<Series>,
    /// Right-to-left page progression (spine `page-progression-direction`).
    pub rtl: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Creator {
    pub name: String,
    /// Sort form ("Cervantes Saavedra, Miguel de"), if the publisher gave one.
    pub file_as: Option<String>,
    /// MARC relator codes (`aut`, `trl`, `ill`…), possibly several, possibly none.
    pub roles: Vec<String>,
}

impl Creator {
    /// Whether this creator is an author: declared as one, or with no role given
    /// (as in most EPUB 2 books).
    pub fn is_author(&self) -> bool {
        self.roles.is_empty() || self.roles.iter().any(|r| r == "aut")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub position: Option<f32>,
}

/// One document of the reading order.
#[derive(Debug, Clone, PartialEq)]
pub struct SpineItem {
    pub index: usize,
    /// Manifest id of the document.
    pub idref: String,
    /// `id` of the `itemref`, used as the assertion of its CFI step.
    pub itemref_id: Option<String>,
    pub path: String,
    pub media_type: String,
    /// Non-linear items (pop-up notes, answer keys…) are skipped by sequential reading.
    pub linear: bool,
    /// The `itemref`'s properties, as written: `page-spread-left`,
    /// `rendition:layout-pre-paginated`…
    pub properties: Vec<String>,
}

/// A table of contents entry.
#[derive(Debug, Clone, PartialEq)]
pub struct TocEntry {
    pub label: String,
    pub path: Option<String>,
    pub fragment: Option<String>,
    /// Spine position of `path`, if it is in the reading order.
    pub spine_index: Option<usize>,
    pub children: Vec<TocEntry>,
}

/// An opened, DRM-free EPUB.
pub struct Book {
    epub: Epub,
    /// For a Readium LCP book: a copy of the package with its navigation
    /// documents decrypted, which rbook parsed (see [`navigation_copy`]).
    navigation: Option<Epub>,
    metadata: Metadata,
    spine: Vec<SpineItem>,
    toc: Vec<TocEntry>,
    encryption: Encryption,
    cover: Option<String>,
    /// CFI step of `<spine>` inside `<package>` (`/6` in most books).
    spine_step: u32,
    /// Where the container is, to list its files.
    source: Option<Source>,
    // Read on first use: each needs a pass over the book's documents.
    pub(crate) page_list: OnceLock<Vec<PageTarget>>,
    pub(crate) figures: OnceLock<Vec<Figure>>,
    pub(crate) features: OnceLock<Features>,
}

impl fmt::Debug for Book {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Book")
            .field("title", &self.metadata.title)
            .field("spine_len", &self.spine.len())
            .finish_non_exhaustive()
    }
}

/// An EPUB held in memory, which can be opened more than once without a copy.
#[derive(Clone)]
pub(crate) struct SharedBytes(Arc<Vec<u8>>);

impl SharedBytes {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        Self(Arc::new(bytes))
    }
}

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// Where an opened book's container is.
#[derive(Clone)]
enum Source {
    /// A `.epub` file, or a directory with an unzipped EPUB.
    Path(PathBuf),
    Bytes(SharedBytes),
}

impl Book {
    /// Opens an `.epub` file (or a directory with an unzipped EPUB).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        match Epub::options().open(path) {
            Ok(epub) => {
                Self::build(epub, None).map(|book| book.with_source(Source::Path(path.to_path_buf())))
            }
            Err(e) => Err(encrypted_or_invalid(Epub::options().skip_toc(true).open(path), e)),
        }
    }

    /// Opens an EPUB held in memory (e.g. read through an Android content URI).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::from_shared_bytes(SharedBytes::new(bytes))
    }

    pub(crate) fn from_shared_bytes(bytes: SharedBytes) -> Result<Self> {
        match Epub::options().read(Cursor::new(bytes.clone())) {
            Ok(epub) => Self::build(epub, None).map(|book| book.with_source(Source::Bytes(bytes))),
            Err(e) => Err(encrypted_or_invalid(Epub::options().skip_toc(true).read(Cursor::new(bytes)), e)),
        }
    }

    fn with_source(mut self, source: Source) -> Self {
        self.source = Some(source);
        self
    }

    /// The names of every file in the container, as the ZIP lists them
    /// (`META-INF/container.xml`, `OEBPS/content.opf`…). Empty when the
    /// container can't be listed again.
    pub(crate) fn container_names(&self) -> Vec<String> {
        match &self.source {
            Some(Source::Path(path)) if path.is_dir() => {
                let mut names = Vec::new();
                list_dir(path, path, &mut names);
                names
            }
            Some(Source::Path(path)) => match std::fs::File::open(path) {
                Ok(file) => zip_names(file),
                Err(e) => {
                    log::warn!("{}: {e}", path.display());
                    Vec::new()
                }
            },
            Some(Source::Bytes(bytes)) => zip_names(Cursor::new(bytes.clone())),
            None => Vec::new(),
        }
    }

    /// Builds the book from what rbook read. With `lcp_key`, the content key of
    /// a Readium LCP book, `epub` was opened without its navigation documents
    /// (they are encrypted): they are read from a decrypted copy.
    pub(crate) fn build(epub: Epub, lcp_key: Option<[u8; 32]>) -> Result<Self> {
        let metadata = read_metadata(&epub);
        let encryption = read_encryption(&epub, &metadata, lcp_key)?;

        let spine: Vec<SpineItem> = epub
            .spine()
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let item = entry.manifest_entry()?;
                Some(SpineItem {
                    index,
                    idref: entry.idref().to_string(),
                    itemref_id: entry.id().map(str::to_string),
                    path: item.href().path().decode().into_owned(),
                    media_type: item.media_type().to_string(),
                    linear: entry.is_linear(),
                    properties: entry.properties().iter().map(str::to_string).collect(),
                })
            })
            .collect();
        if spine.is_empty() {
            return Err(Error::Invalid("the reading order (spine) is empty".into()));
        }

        let navigation = match lcp_key {
            Some(_) => Some(navigation_copy(&epub, &encryption)?),
            None => None,
        };
        let toc = navigation
            .as_ref()
            .unwrap_or(&epub)
            .toc()
            .contents()
            .map(|root| root.iter().map(|e| toc_entry(&e, &spine)).collect())
            .unwrap_or_default();
        let cover = epub.manifest().cover_image().map(|c| c.href().path().decode().into_owned());
        let spine_step = spine_step(&epub)?;

        Ok(Self {
            epub,
            navigation,
            metadata,
            spine,
            toc,
            encryption,
            cover,
            spine_step,
            source: None,
            page_list: OnceLock::new(),
            figures: OnceLock::new(),
            features: OnceLock::new(),
        })
    }

    /// The package as rbook read it.
    pub(crate) fn epub(&self) -> &Epub {
        &self.epub
    }

    /// The package whose navigation documents (nav, NCX, guide) rbook parsed:
    /// the book itself, or a decrypted copy for an LCP book.
    pub(crate) fn navigation_epub(&self) -> &Epub {
        self.navigation.as_ref().unwrap_or(&self.epub)
    }

    /// The EPUB version the package declares: `2.0`, `3.0`, `3.3`…
    pub fn version(&self) -> String {
        self.epub.package().version_str().trim().to_string()
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    pub fn spine(&self) -> &[SpineItem] {
        &self.spine
    }

    pub fn toc(&self) -> &[TocEntry] {
        &self.toc
    }

    /// Path of the cover image, if the book declares one.
    pub fn cover_path(&self) -> Option<&str> {
        self.cover.as_deref()
    }

    /// Spine position of a content document.
    pub fn spine_index_of(&self, path: &str) -> Option<usize> {
        self.spine.iter().position(|item| item.path == path)
    }

    /// Reads a resource by absolute decoded path. Obfuscated fonts are returned
    /// usable (and resources of an LCP book opened with its passphrase, decrypted).
    pub fn resource(&self, path: &str) -> Result<Vec<u8>> {
        let bytes = self
            .epub
            .read_resource_bytes(encode_for_rbook(path).as_str())
            .map_err(|_| Error::MissingResource(path.to_string()))?;
        self.encryption.decode(path, bytes)
    }

    /// Source of a content document of the spine, as text.
    pub fn document(&self, spine_index: usize) -> Result<String> {
        let item = self
            .spine
            .get(spine_index)
            .ok_or_else(|| Error::MissingResource(format!("spine item {spine_index}")))?;
        Ok(decode_text(self.resource(&item.path)?))
    }

    /// The first CFI steps of every position in spine item `index`: the `<spine>`
    /// step and the `<itemref>` step, e.g. `/6/4[chap01ref]`. The indirection `!`
    /// into the content document follows.
    pub fn cfi_spine_steps(&self, index: usize) -> Vec<Step> {
        let itemref_step = 2 * (index as u32 + 1);
        let itemref = match self.spine.get(index).and_then(|i| i.itemref_id.as_deref()) {
            Some(id) => Step::with_assertion(itemref_step, id),
            None => Step::new(itemref_step),
        };
        vec![Step::new(self.spine_step), itemref]
    }

    /// The spine item a CFI's first segment points to. The itemref `id` assertion
    /// wins over the index, as the CFI spec asks.
    pub fn spine_index_for_cfi(&self, first_segment: &[Step]) -> Option<usize> {
        let itemref = first_segment.get(1)?;
        if let Some(id) = itemref.assertion.as_deref()
            && let Some(i) = self.spine.iter().position(|s| s.itemref_id.as_deref() == Some(id))
        {
            return Some(i);
        }
        let index = (itemref.index / 2).checked_sub(1)? as usize;
        (itemref.is_element() && index < self.spine.len()).then_some(index)
    }
}

fn zip_names(reader: impl std::io::Read + std::io::Seek) -> Vec<String> {
    match zip::ZipArchive::new(reader) {
        Ok(archive) => archive.file_names().filter_map(Result::ok).map(String::from).collect(),
        Err(e) => {
            log::warn!("unreadable container: {e}");
            Vec::new()
        }
    }
}

/// The files under `dir`, by their path from `root` with `/` between parts.
fn list_dir(root: &Path, dir: &Path, names: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            list_dir(root, &path, names);
        } else if let Ok(relative) = path.strip_prefix(root) {
            let parts: Vec<String> = relative.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            names.push(parts.join("/"));
        }
    }
}

/// Resolves `href` (as found in a document at `base_path`) to an absolute decoded
/// path, and splits off the fragment. `None` for external links (`https:`, `mailto:`…).
pub fn resolve_href(base_path: &str, href: &str) -> Option<(String, Option<String>)> {
    let (path, fragment) = match href.split_once('#') {
        Some((p, f)) => (p, Some(percent_decode(f))),
        None => (href, None),
    };
    let path = path.split('?').next().unwrap_or_default();
    if has_scheme(path) {
        return None;
    }
    let decoded = percent_decode(path);
    let joined = if decoded.is_empty() {
        base_path.to_string()
    } else if decoded.starts_with('/') {
        decoded
    } else {
        let dir = base_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        format!("{dir}/{decoded}")
    };
    Some((normalize_path(&joined), fragment))
}

fn has_scheme(href: &str) -> bool {
    match href.split_once(':') {
        Some((scheme, _)) => {
            !scheme.is_empty()
                && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        None => false,
    }
}

/// Removes `.` and `..` segments. Always returns an absolute path.
fn normalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}

/// rbook percent-decodes the paths it receives and cuts them at `#` and `?`, so
/// characters that are literal in a decoded path must be escaped again.
fn encode_for_rbook(path: &str) -> String {
    path.replace('%', "%25").replace('#', "%23").replace('?', "%3F")
}

/// Content documents must be UTF-8 or UTF-16 (OCF); tolerate stray bytes.
pub(crate) fn decode_text(bytes: Vec<u8>) -> String {
    match bytes.as_slice() {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
    }
}

fn utf16(bytes: &[u8], from: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&unit| from(unit)).collect();
    String::from_utf16_lossy(&units)
}

pub(crate) fn invalid(error: impl fmt::Display) -> Error {
    Error::Invalid(error.to_string())
}

/// rbook parses the navigation documents while opening, and fails on encrypted
/// ones: a book that fails that way is reported as DRM-protected, not as
/// malformed. `without_toc` is the same book opened without them.
fn encrypted_or_invalid<E>(without_toc: std::result::Result<Epub, E>, error: impl fmt::Display) -> Error {
    if let Ok(epub) = without_toc
        && let Err(drm @ Error::DrmProtected { .. }) = read_encryption(&epub, &read_metadata(&epub), None)
    {
        return drm;
    }
    invalid(error)
}

pub(crate) fn non_empty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// Whitespace runs collapsed to one space, trimmed.
pub(crate) fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn read_metadata(epub: &Epub) -> Metadata {
    let meta = epub.metadata();
    let creators = meta
        .creators()
        .filter_map(|c| {
            Some(Creator {
                name: non_empty(c.value())?,
                file_as: c.file_as().and_then(non_empty),
                roles: c.roles().map(|r| r.code().to_string()).collect(),
            })
        })
        .collect();
    Metadata {
        title: meta.title().and_then(|t| non_empty(t.value())),
        creators,
        languages: meta.languages().filter_map(|l| non_empty(l.value())).collect(),
        identifier: meta.identifier().and_then(|i| non_empty(i.value())),
        publisher: meta.publishers().find_map(|p| non_empty(p.value())),
        published: meta.published_entry().and_then(|d| non_empty(d.value())),
        description: meta.description().and_then(|d| non_empty(d.value())),
        subjects: meta.tags().filter_map(|t| non_empty(t.value())).collect(),
        series: read_series(epub),
        rtl: epub.spine().page_direction().is_rtl(),
    }
}

fn read_series(epub: &Epub) -> Option<Series> {
    let meta = epub.metadata();
    // EPUB 3: <meta property="belongs-to-collection"> refined as a series.
    for collection in meta.by_property("belongs-to-collection") {
        let refinements = collection.refinements();
        let kind = refinements.by_property("collection-type").next();
        if kind.is_some_and(|k| k.value() != "series") {
            continue;
        }
        let position =
            refinements.by_property("group-position").next().and_then(|p| p.value().trim().parse().ok());
        if let Some(name) = non_empty(collection.value()) {
            return Some(Series { name, position });
        }
    }
    // Calibre (common in EPUB 2): <meta name="calibre:series" content="…"/>.
    let name = meta.by_property("calibre:series").find_map(|m| non_empty(m.value()))?;
    let position = meta.by_property("calibre:series_index").find_map(|m| m.value().trim().parse().ok());
    Some(Series { name, position })
}

/// Container files that only DRM schemes use, with the scheme's name.
const DRM_MARKERS: &[(&str, &str)] = &[
    ("/META-INF/license.lcpl", "Readium LCP"),
    ("/META-INF/rights.xml", "Adobe ADEPT"),
    ("/META-INF/sinf.xml", "Apple FairPlay"),
];

fn read_encryption(epub: &Epub, metadata: &Metadata, lcp_key: Option<[u8; 32]>) -> Result<Encryption> {
    let marker = DRM_MARKERS.iter().find(|(path, _)| epub.contains_resource(*path));
    let path = "/META-INF/encryption.xml";
    if !epub.contains_resource(path) {
        // A marker without encrypted resources (rare) leaves the book readable.
        return Ok(Encryption::default());
    }
    let xml = decode_text(epub.read_resource_bytes(path).map_err(invalid)?);
    let identifiers: Vec<String> = epub.metadata().identifiers().map(|i| i.value().to_string()).collect();
    Encryption::parse(&xml, metadata.identifier.as_deref(), &identifiers, lcp_key).map_err(|e| {
        match (e, marker) {
            (Error::DrmProtected { .. }, Some((_, scheme))) => {
                Error::DrmProtected { scheme: scheme.to_string() }
            }
            (e, _) => e,
        }
    })
}

const NAV_PROPERTY: &str = "nav";
pub(crate) const NCX_MEDIA_TYPE: &str = "application/x-dtbncx+xml";

/// rbook reads the navigation documents (nav, NCX) itself while opening, and
/// can't decrypt them. For an LCP book it parses them from this: a small
/// in-memory copy of the container, the package document and those documents,
/// decrypted.
fn navigation_copy(epub: &Epub, encryption: &Encryption) -> Result<Epub> {
    let mut paths =
        vec!["/META-INF/container.xml".to_string(), epub.package().location().decode().into_owned()];
    paths.extend(
        epub.manifest()
            .iter()
            .filter(|e| e.properties().has_property(NAV_PROPERTY) || e.media_type() == NCX_MEDIA_TYPE)
            .map(|e| e.href().path().decode().into_owned()),
    );
    let mut files = Vec::new();
    for path in paths {
        // A missing navigation document leaves the book without that navigation.
        let Ok(bytes) = epub.read_resource_bytes(encode_for_rbook(&path).as_str()) else { continue };
        files.push((path.trim_start_matches('/').to_string(), encryption.decode(&path, bytes)?));
    }
    let zip = stored_zip(&files).map_err(invalid)?;
    Epub::options().read(Cursor::new(zip)).map_err(invalid)
}

/// An EPUB container with `files` stored uncompressed.
fn stored_zip(files: &[(String, Vec<u8>)]) -> zip::result::ZipResult<Vec<u8>> {
    use zip::write::{SimpleFileOptions, ZipWriter};
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("mimetype", options)?;
    zip.write_all(b"application/epub+zip")?;
    for (name, data) in files {
        zip.start_file(name.as_str(), options)?;
        zip.write_all(data)?;
    }
    Ok(zip.finish()?.into_inner())
}

fn toc_entry(entry: &rbook::epub::toc::EpubTocEntry<'_>, spine: &[SpineItem]) -> TocEntry {
    let href = entry.href();
    let path = href.map(|h| h.path().decode().into_owned());
    TocEntry {
        label: collapse_whitespace(entry.label()),
        fragment: href.and_then(|h| h.fragment()).map(percent_decode),
        spine_index: path.as_deref().and_then(|p| spine.iter().position(|s| s.path == p)),
        path,
        children: entry.iter().map(|child| toc_entry(&child, spine)).collect(),
    }
}

/// Finds the even CFI index of `<spine>` among the element children of `<package>`.
fn spine_step(epub: &Epub) -> Result<u32> {
    let location = epub.package().location();
    let opf_path = location.decode().into_owned();
    let xml = decode_text(epub.read_resource_bytes(location.as_str()).map_err(invalid)?);
    let doc = roxmltree::Document::parse_with_options(&xml, crate::cfi::roxml::parsing_options())
        .map_err(|e| Error::Xml { path: opf_path.clone(), message: e.to_string() })?;
    let position = doc
        .root_element()
        .children()
        .filter(|n| n.is_element())
        .position(|n| n.tag_name().name() == "spine")
        .ok_or_else(|| Error::Invalid("the package document has no <spine>".into()))?;
    Ok(2 * (position as u32 + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{epub, package, xhtml};

    #[test]
    fn resolves_relative_links() {
        let base = "/OEBPS/Text/ch01.xhtml";
        assert_eq!(
            resolve_href(base, "ch02.xhtml#p3"),
            Some(("/OEBPS/Text/ch02.xhtml".into(), Some("p3".into())))
        );
        assert_eq!(
            resolve_href(base, "../Images/mapa%201.png"),
            Some(("/OEBPS/Images/mapa 1.png".into(), None))
        );
        assert_eq!(resolve_href(base, "#nota-1"), Some((base.into(), Some("nota-1".into()))));
        assert_eq!(resolve_href(base, "./../../x.css"), Some(("/x.css".into(), None)));
        assert_eq!(resolve_href(base, "https://example.org/"), None);
        assert_eq!(resolve_href(base, "mailto:a@b.c"), None);
    }

    #[test]
    fn decodes_utf16_documents() {
        let text = "¿Qué?";
        let mut le = vec![0xFF, 0xFE];
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode_text(le), text);
        let mut bom8 = vec![0xEF, 0xBB, 0xBF];
        bom8.extend(text.as_bytes());
        assert_eq!(decode_text(bom8), text);
    }

    #[test]
    fn escapes_literal_characters_for_rbook() {
        assert_eq!(encode_for_rbook("/a/100% #1?.xhtml"), "/a/100%25 %231%3F.xhtml");
    }

    #[test]
    fn book_can_be_shared_between_threads() {
        fn shareable<T: Send + Sync>() {}
        shareable::<Book>();
    }

    const NCX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <head><meta name="dtb:uid" content="x"/></head><docTitle><text>T</text></docTitle>
  <navMap><navPoint id="n1" playOrder="1"><navLabel><text>Uno</text></navLabel><content src="c1.xhtml"/></navPoint></navMap>
</ncx>"#;

    const NAV: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>N</title></head>
<body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Uno</a></li></ol></nav></body></html>"#;

    fn open(version: &str, metadata: &str, ncx_only: bool) -> Book {
        let (manifest, spine, nav_file) = if ncx_only {
            (
                r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>"#,
                r#"<spine toc="ncx"><itemref idref="c1"/></spine>"#,
                ("OEBPS/toc.ncx", NCX),
            )
        } else {
            (
                r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>"#,
                r#"<spine><itemref idref="c1"/></spine>"#,
                ("OEBPS/nav.xhtml", NAV),
            )
        };
        let opf = package(version, metadata, manifest, spine);
        let chapter = xhtml("<p>Texto</p>");
        let files = [
            ("OEBPS/content.opf", opf.as_bytes()),
            (nav_file.0, nav_file.1.as_bytes()),
            ("OEBPS/c1.xhtml", chapter.as_bytes()),
        ];
        Book::from_bytes(epub(&files)).unwrap()
    }

    #[test]
    fn opens_epub2_with_only_an_ncx() {
        let book = open("2.0", "", true);
        assert_eq!(book.version(), "2.0");
        assert_eq!(book.toc()[0].label, "Uno");
        assert_eq!(book.toc()[0].spine_index, Some(0));
        assert_eq!(book.text(0).unwrap(), "Texto");
    }

    #[test]
    fn opens_epub_3_3() {
        let book = open("3.3", "", false);
        assert_eq!(book.version(), "3.3");
        assert_eq!(book.toc()[0].label, "Uno");
        assert!(!book.features().fixed_layout);
    }

    #[test]
    fn opens_fixed_layout_books() {
        let metadata = r#"<meta property="rendition:layout">pre-paginated</meta>
    <meta property="rendition:orientation">landscape</meta>"#;
        let book = open("3.0", metadata, false);
        assert_eq!(book.version(), "3.0");
        assert_eq!(book.text(0).unwrap(), "Texto");
        assert!(book.features().fixed_layout);
        // EPUB 2 fixed layout (Kobo, Amazon).
        let book = open("2.0", r#"<meta name="fixed-layout" content="true"/>"#, true);
        assert!(book.features().fixed_layout);
    }
}
