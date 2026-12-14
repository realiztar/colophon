//! Reading the zip containers of DOCX, ODT and zipped FB2.

use std::io::{Cursor, Read};

use zip::ZipArchive;

use crate::{Error, Format, Result};

/// Largest entry read from a container, against zip bombs.
const MAX_ENTRY: u64 = 256 << 20;

pub(crate) struct Archive<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    names: Vec<String>,
}

impl<'a> Archive<'a> {
    pub fn open(bytes: &'a [u8], format: &'static str) -> Result<Self> {
        let zip =
            ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::unreadable(format, e.to_string()))?;
        let names = zip.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect();
        Ok(Self { zip, names })
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// An entry's bytes. Names match exactly, else ignoring case and a
    /// leading `/` (some tools write them differently than they link them).
    pub fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        let name = name.trim_start_matches('/');
        let actual = if self.names.iter().any(|n| n == name) {
            name.to_string()
        } else {
            self.names.iter().find(|n| n.trim_start_matches('/').eq_ignore_ascii_case(name))?.clone()
        };
        let file = self.zip.by_name(&actual).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_ENTRY).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    /// An XML entry as text.
    pub fn read_text(&mut self, name: &str) -> Option<String> {
        let bytes = self.read(name)?;
        let label = crate::text::xml_declared_encoding(&bytes);
        Some(crate::text::decode_as(&bytes, label.as_deref()))
    }
}

/// What a zip holds: an OpenDocument text, a Word document, or a FictionBook.
pub(crate) fn sniff(bytes: &[u8]) -> Option<Format> {
    let mut archive = Archive::open(bytes, "zip").ok()?;
    if archive.names().iter().any(|n| n == "word/document.xml") {
        return Some(Format::Docx);
    }
    if archive.names().iter().any(|n| n == "content.xml")
        && archive.read("mimetype").is_some_and(|m| m.starts_with(b"application/vnd.oasis.opendocument.text"))
    {
        return Some(Format::Odt);
    }
    if archive.names().iter().any(|n| n.to_ascii_lowercase().ends_with(".fb2")) {
        return Some(Format::Fb2);
    }
    None
}
