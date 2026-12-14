//! Import for Colophon: converts other book formats to EPUB 3, so the reader
//! opens them with its EPUB engine.
//!
//! - [`convert`]: a file on disk. HTML and Markdown also bring the local
//!   images they show.
//! - [`convert_bytes`]: a file held in memory (e.g. read through an Android
//!   content URI). Images outside the file are not available.
//!
//! Formats: plain text, Markdown, HTML/XHTML, FictionBook (FB2, also zipped),
//! Word (DOCX), OpenDocument text (ODT), RTF and Mobipocket/Kindle (MOBI,
//! PRC, AZW, AZW3). Files with DRM are refused with [`Error::DrmProtected`].

mod base64;
mod epub;
mod error;
mod formats;
mod model;
mod split;
mod text;
mod xml;

use std::fmt;
use std::path::{Component, Path, PathBuf};

pub use error::{Error, Result};

/// A format [`convert`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Txt,
    Markdown,
    Html,
    /// FictionBook 2, plain or zipped (`.fb2.zip`).
    Fb2,
    Docx,
    Odt,
    Rtf,
    /// Mobipocket and Kindle: MOBI, PRC, AZW, AZW3 (KF8). Also PalmDOC text.
    Mobi,
}

impl Format {
    /// The format of a file extension (without the dot), any case.
    pub fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "txt" | "text" => Self::Txt,
            "md" | "markdown" | "mdown" | "mkd" | "mkdn" => Self::Markdown,
            "html" | "htm" | "xhtml" | "xht" | "shtml" => Self::Html,
            "fb2" => Self::Fb2,
            "docx" => Self::Docx,
            "odt" => Self::Odt,
            "rtf" => Self::Rtf,
            "mobi" | "prc" | "azw" | "azw3" | "kf8" | "pdb" => Self::Mobi,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Txt => "text",
            Self::Markdown => "Markdown",
            Self::Html => "HTML",
            Self::Fb2 => "FB2",
            Self::Docx => "DOCX",
            Self::Odt => "ODT",
            Self::Rtf => "RTF",
            Self::Mobi => "MOBI",
        }
    }
}

/// A book converted to EPUB, with the metadata the library shows.
#[derive(Clone)]
pub struct Converted {
    /// The EPUB file.
    pub epub: Vec<u8>,
    /// From the metadata, else the first heading, else the file name.
    pub title: String,
    pub authors: Vec<String>,
    /// BCP 47 tag as the source declares it, or the detected language.
    pub language: Option<String>,
}

impl fmt::Debug for Converted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Converted")
            .field("epub_len", &self.epub.len())
            .field("title", &self.title)
            .field("authors", &self.authors)
            .field("language", &self.language)
            .finish()
    }
}

/// The format of a file: by its first bytes when they tell, else by its
/// extension. `None` for formats Colophon doesn't convert (EPUB included).
pub fn format_of(path: &Path) -> Option<Format> {
    let mut head = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        use std::io::Read;
        let _ = file.take(4096).read_to_end(&mut head);
    }
    let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    // A zip's directory is at its end: read it all only when the head says zip.
    if head.starts_with(b"PK\x03\x04")
        && let Ok(bytes) = std::fs::read(path)
    {
        return format_of_bytes(&name, &bytes);
    }
    format_of_bytes(&name, &head)
}

/// Like [`format_of`], for a file in memory (`bytes` may be just its start,
/// except for zip-based formats).
pub fn format_of_bytes(name: &str, bytes: &[u8]) -> Option<Format> {
    formats::sniff(bytes).or_else(|| {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".fb2.zip") {
            return Some(Format::Fb2);
        }
        let ext = lower.rsplit_once('.')?.1;
        Format::from_extension(ext)
    })
}

/// Converts a file to EPUB. HTML and Markdown bring the images they show
/// from the file's folder (and the one above); remote images are dropped.
pub fn convert(path: &Path) -> Result<Converted> {
    let bytes = std::fs::read(path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let format = format_of_bytes(&name, &bytes)
        .ok_or_else(|| Error::Unsupported(format!("the format of {name} is not one Colophon converts")))?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let load = |href: &str| load_local(&dir, href);
    formats::convert(format, &name, &bytes, &load)
}

/// Converts a file held in memory. `name` is its file name, used for the title
/// when the book has none. Images outside the file are not available.
pub fn convert_bytes(format: Format, name: &str, bytes: &[u8]) -> Result<Converted> {
    formats::convert(format, name, bytes, &|_| None)
}

/// Largest local file an HTML or Markdown book may bring in.
const MAX_LOCAL_FILE: u64 = 64 << 20;

/// Reads a file an HTML or Markdown document links to, relative to its folder.
/// Only relative paths that stay within the folder or its parent are read.
fn load_local(dir: &Path, href: &str) -> Option<Vec<u8>> {
    let href = href.split(['#', '?']).next()?;
    let href = href.strip_prefix("file://").map_or(href, |_| "");
    if href.is_empty() || href.contains(':') || href.starts_with('/') || href.starts_with('\\') {
        return None;
    }
    let decoded = text::percent_decode(href);
    let mut path = PathBuf::new();
    let mut depth: i32 = 0;
    for component in Path::new(&decoded).components() {
        match component {
            Component::Normal(part) => {
                path.push(part);
                depth += 1;
            }
            Component::ParentDir => {
                depth -= 1;
                if depth < -1 {
                    return None;
                }
                if !path.pop() {
                    path.push("..");
                }
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let full = dir.join(path);
    let meta = std::fs::metadata(&full).ok()?;
    (meta.is_file() && meta.len() <= MAX_LOCAL_FILE).then(|| std::fs::read(&full).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_by_extension() {
        assert_eq!(format_of_bytes("a.TXT", b"hello"), Some(Format::Txt));
        assert_eq!(format_of_bytes("a.markdown", b"# x"), Some(Format::Markdown));
        assert_eq!(format_of_bytes("a.xhtml", b""), Some(Format::Html));
        assert_eq!(format_of_bytes("book.fb2.zip", b""), Some(Format::Fb2));
        assert_eq!(format_of_bytes("book.azw3", b""), Some(Format::Mobi));
        assert_eq!(format_of_bytes("book.epub", b""), None);
        assert_eq!(format_of_bytes("noext", b"plain"), None);
    }

    #[test]
    fn formats_by_content() {
        assert_eq!(format_of_bytes("letter.doc", b"{\\rtf1\\ansi hi}"), Some(Format::Rtf));
        let fb2 =
            b"<?xml version=\"1.0\"?>\n<FictionBook xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\">";
        assert_eq!(format_of_bytes("book", fb2), Some(Format::Fb2));
        let mut mobi = vec![0u8; 78];
        mobi[60..68].copy_from_slice(b"BOOKMOBI");
        assert_eq!(format_of_bytes("book.bin", &mobi), Some(Format::Mobi));
    }

    #[test]
    fn local_files_stay_near_the_document() {
        let dir = std::env::temp_dir().join(format!("colophon-convert-load-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("pic.png"), b"png").unwrap();
        let sub = dir.join("sub");
        assert_eq!(load_local(&dir, "pic.png").as_deref(), Some(&b"png"[..]));
        assert_eq!(load_local(&sub, "../pic.png").as_deref(), Some(&b"png"[..]));
        assert_eq!(load_local(&sub, "../../etc/passwd"), None);
        assert_eq!(load_local(&dir, "/etc/passwd"), None);
        assert_eq!(load_local(&dir, "https://example.org/pic.png"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
