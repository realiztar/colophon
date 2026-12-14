//! One module per source format. Each reads the file into a [`Book`].

mod docx;
mod fb2;
mod headings;
pub(crate) mod html;
mod markdown;
mod mobi;
mod odt;
mod rtf;
mod runs;
mod txt;
mod xmldoc;
mod zipfile;

use crate::model::Book;
use crate::{Converted, Format, Result, epub};

/// Reads files a document links to (images, stylesheets), by relative href.
pub(crate) type Loader<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// The format of a file from its first bytes, when they tell.
pub(crate) fn sniff(bytes: &[u8]) -> Option<Format> {
    if bytes.len() >= 68 && matches!(&bytes[60..68], b"BOOKMOBI" | b"TEXtREAd") {
        return Some(Format::Mobi);
    }
    if bytes.starts_with(mobi::KFX_DRM_MAGIC) || bytes.starts_with(b"TPZ0") || bytes.starts_with(b"TPZ1") {
        return Some(Format::Mobi);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return zipfile::sniff(bytes);
    }
    let start = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let start = &start[start.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(start.len())..];
    if start.starts_with(b"{\\rtf") {
        return Some(Format::Rtf);
    }
    let head = String::from_utf8_lossy(&start[..start.len().min(1024)]).to_ascii_lowercase();
    if start.starts_with(b"<") {
        if head.contains("<fictionbook") {
            return Some(Format::Fb2);
        }
        if head.starts_with("<!doctype html") || head.starts_with("<html") || head.contains("<html") {
            return Some(Format::Html);
        }
    }
    None
}

pub(crate) fn convert(format: Format, name: &str, bytes: &[u8], load: Loader<'_>) -> Result<Converted> {
    let book: Book = match format {
        Format::Txt => txt::convert(bytes),
        Format::Markdown => markdown::convert(bytes, load),
        Format::Html => html::convert(bytes, load),
        Format::Fb2 => fb2::convert(bytes)?,
        Format::Docx => docx::convert(bytes)?,
        Format::Odt => odt::convert(bytes)?,
        Format::Rtf => rtf::convert(bytes)?,
        Format::Mobi => mobi::convert(bytes)?,
    };
    epub::write(book, format.name(), bytes, name)
}
