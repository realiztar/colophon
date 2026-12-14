//! MOBI, AZW, AZW3 and PRC (Kindle and Mobipocket) books without DRM: the
//! MOBI 6 markup, KF8, and plain PalmDOC text. Encrypted books are refused,
//! never decrypted.

mod compression;
mod header;
mod index;
mod kf8;
mod mobi6;

use std::collections::{HashMap, HashSet};

use compression::Huffman;
use header::{HUFFMAN, Header, PalmDb, bad, exth};

use super::html::{self, Attrs};
use crate::model::{Book, Resources, TocEntry, collapse_whitespace};
use crate::{Error, Result};

pub(crate) const KFX_DRM_MAGIC: &[u8] = b"\xEADRMION\xEE";

/// Uncompressed text longer than this is not a book.
const MAX_TEXT: usize = 512 << 20;

pub(crate) fn convert(bytes: &[u8]) -> Result<Book> {
    refuse_other_kindle_formats(bytes)?;
    let db = PalmDb::parse(bytes)?;
    let palmdoc = &db.kind == b"TEXtREAd";
    if !palmdoc && &db.kind != b"BOOKMOBI" {
        if db.kind.iter().all(u8::is_ascii_graphic) {
            let kind = String::from_utf8_lossy(&db.kind);
            return Err(Error::Unsupported(format!("Palm database books of type {kind}")));
        }
        return Err(bad("not a MOBI or PalmDOC book"));
    }
    let header = Header::parse(db.record(0), 0, palmdoc)?;
    refuse_drm(&header)?;
    if palmdoc {
        let mut book = super::txt::convert(&text(&db, &header, 0)?);
        book.title = palm_name(&db);
        return Ok(book);
    }

    let images = Images { db: &db, first: header.first_image };
    // KF8: the whole book, or the second half of a joint MOBI 6 + KF8 file.
    let kf8_at = if header.version >= 8 {
        Some(0)
    } else {
        header
            .exth
            .number(exth::KF8_BOUNDARY)
            .map(|n| n as usize)
            .filter(|&at| at > 0 && db.record(at - 1).starts_with(b"BOUNDARY"))
    };
    let joint = match kf8_at {
        Some(at) if at > 0 => Some(Header::parse(db.record(at), at, false)?),
        _ => None,
    };
    let kf8 = if kf8_at == Some(0) { Some(&header) } else { joint.as_ref() };
    let mut book = match (kf8, kf8_at) {
        (Some(kf8), Some(at)) if kf8.skeletons.is_some() => {
            refuse_drm(kf8)?;
            match text(&db, kf8, at).and_then(|text| kf8::convert(&db, kf8, &text, &images)) {
                Ok(book) => book,
                Err(e) if at > 0 => {
                    log::warn!("could not read the KF8 part of a MOBI file, using the MOBI 6 part: {e}");
                    mobi6::convert(&db, &header, text(&db, &header, 0)?, &images)
                }
                Err(e) => return Err(e),
            }
        }
        _ => mobi6::convert(&db, &header, text(&db, &header, 0)?, &images),
    };
    metadata(&mut book, &header, &db, &images);
    Ok(book)
}

/// KFX and Topaz books are not converted; with DRM they are refused as such.
fn refuse_other_kindle_formats(bytes: &[u8]) -> Result<()> {
    let drm = |scheme: &str| Err(Error::DrmProtected { scheme: scheme.into() });
    let kfx_drm = |data: &[u8]| data.windows(KFX_DRM_MAGIC.len()).any(|w| w == KFX_DRM_MAGIC);
    if bytes.starts_with(KFX_DRM_MAGIC) {
        return drm("Kindle KFX");
    }
    if bytes.starts_with(b"CONT") {
        return if kfx_drm(bytes) {
            drm("Kindle KFX")
        } else {
            Err(Error::Unsupported("Kindle KFX books".into()))
        };
    }
    if bytes.starts_with(b"PK\x03\x04") {
        if let Ok(mut archive) = super::zipfile::Archive::open(bytes, "KFX") {
            let names = archive.names().to_vec();
            if names.iter().any(|name| archive.read(name).is_some_and(|data| kfx_drm(&data))) {
                return drm("Kindle KFX");
            }
        }
        return Err(Error::Unsupported("Kindle KFX-ZIP books".into()));
    }
    if bytes.starts_with(b"TPZ") {
        // Topaz books carry their key in a "dkey" record when encrypted.
        if bytes[..bytes.len().min(64 << 10)].windows(4).any(|w| w == b"dkey") {
            return drm("Kindle Topaz");
        }
        return Err(Error::Unsupported("Kindle Topaz books".into()));
    }
    Ok(())
}

fn refuse_drm(header: &Header<'_>) -> Result<()> {
    let scheme = match header.encryption {
        0 => return Ok(()),
        1 => "Mobipocket (old)".to_string(),
        2 => "Mobipocket/Kindle".to_string(),
        n => format!("Mobipocket type {n}"),
    };
    Err(Error::DrmProtected { scheme })
}

/// The text of the records after the header record `at`, uncompressed.
fn text(db: &PalmDb<'_>, header: &Header<'_>, at: usize) -> Result<Vec<u8>> {
    let mut huffman = match header.compression {
        1 | 2 => None,
        HUFFMAN => {
            let (first, count) = header.huffman.ok_or_else(|| bad("the Huffman tables are missing"))?;
            let cdics: Vec<&[u8]> = (first + 1..first + count.min(db.len())).map(|i| db.record(i)).collect();
            Some(Huffman::new(db.record(first), &cdics)?)
        }
        other => return Err(Error::Unsupported(format!("MOBI compression type {other}"))),
    };
    let mut out = Vec::with_capacity(header.text_length.min(MAX_TEXT));
    for i in at + 1..=(at + header.text_records).min(db.len().saturating_sub(1)) {
        let record = compression::strip_trailing(db.record(i), header.extra_flags);
        match &mut huffman {
            Some(huffman) => huffman.unpack(record, &mut out)?,
            None if header.compression == 2 => compression::palmdoc(record, &mut out),
            None => out.extend_from_slice(record),
        }
        if out.len() > MAX_TEXT {
            return Err(bad("the text is too long"));
        }
    }
    if header.text_length > 0 && header.text_length < out.len() {
        out.truncate(header.text_length);
    }
    Ok(out)
}

fn palm_name(db: &PalmDb<'_>) -> Option<String> {
    let name = if db.name.contains(' ') { db.name.clone() } else { db.name.replace('_', " ") };
    Some(collapse_whitespace(&name)).filter(|n| !n.is_empty())
}

fn metadata(book: &mut Book, header: &Header<'_>, db: &PalmDb<'_>, images: &Images<'_>) {
    let exth = &header.exth;
    book.title = exth.string(exth::TITLE).or_else(|| header.full_name.clone()).or_else(|| palm_name(db));
    book.authors = exth
        .strings(exth::AUTHOR)
        .flat_map(|a| a.split(';').map(|s| s.trim().to_string()).collect::<Vec<_>>())
        .filter(|a| !a.is_empty())
        .collect();
    book.publisher = exth.string(exth::PUBLISHER);
    book.description = exth.string(exth::DESCRIPTION).map(|d| {
        let text = if d.contains('<') { html::dom::parse(&d).text() } else { d };
        collapse_whitespace(&text)
    });
    book.date = exth.string(exth::DATE);
    book.language =
        exth.string(exth::LANGUAGE).or_else(|| header::locale_language(header.locale).map(str::to_string));
    let cover = exth.number(exth::COVER).map(|n| n as usize + 1).or_else(|| {
        let uri = exth.string(exth::KF8_COVER)?;
        embed_number(&uri)
    });
    if let Some(n) = cover {
        book.cover = images.add(&mut book.resources, n).or(book.cover.take());
    }
}

/// Image records, numbered from 1 as `recindex` and `kindle:embed` count them.
#[derive(Debug)]
struct Images<'a> {
    db: &'a PalmDb<'a>,
    first: Option<usize>,
}

impl Images<'_> {
    fn add(&self, resources: &mut Resources, n: usize) -> Option<String> {
        let record = self.first?.checked_add(n.checked_sub(1)?)?;
        let data = self.db.record(record);
        resources.add_image_with(&format!("image{n:05}"), || Some(data.to_vec()))
    }
}

/// The number in `kindle:embed:XXXX?mime=…`.
fn embed_number(uri: &str) -> Option<usize> {
    let rest = uri.trim().strip_prefix("kindle:embed:")?;
    index::base32(rest.split(['?', '#']).next()?)
}

/// The number in `kindle:flow:XXXX?mime=…`.
fn flow_number(uri: &str) -> Option<usize> {
    let rest = uri.trim().strip_prefix("kindle:flow:")?;
    index::base32(rest.split(['?', '#']).next()?)
}

/// Resolves images, stylesheets and links for both MOBI 6 and KF8 markup.
struct Resolver<'a> {
    images: &'a Images<'a>,
    resources: &'a mut Resources,
    /// KF8 flows (stylesheets, SVG images); empty for MOBI 6.
    flows: &'a [&'a [u8]],
    utf8: bool,
    /// KF8 position links and where they point.
    links: &'a HashMap<String, String>,
    /// Amazon ids (`aid`) that links point to, by part.
    linked_aids: &'a HashSet<(usize, String)>,
    part: usize,
}

impl html::Resolver for Resolver<'_> {
    fn image(&mut self, attrs: &Attrs) -> Option<String> {
        let record = ["recindex", "hirecindex", "lorecindex"]
            .iter()
            .find_map(|name| attrs.get(name)?.trim().parse::<usize>().ok());
        if let Some(n) = record {
            return self.images.add(self.resources, n);
        }
        let src = attrs.get("src")?;
        if let Some(n) = embed_number(src) {
            return self.images.add(self.resources, n);
        }
        let n = flow_number(src)?;
        let flow = *self.flows.get(n)?;
        // An SVG that shows a raster image: keep that image.
        let text = String::from_utf8_lossy(flow);
        if let Some(at) = text.find("kindle:embed:") {
            return embed_number(&text[at..]).and_then(|n| self.images.add(self.resources, n));
        }
        self.resources.add_image(&format!("flow{n:04}"), flow.to_vec())
    }

    fn stylesheet(&mut self, href: &str) -> Option<String> {
        let flow = self.flows.get(flow_number(href)?)?;
        Some(header::decode(flow, self.utf8))
    }

    fn link(&mut self, href: &str) -> Option<String> {
        match self.links.get(href.trim()) {
            Some(link) => Some(link.clone()),
            None if href.trim_start().starts_with("kindle:") => None,
            None => html::default_link(href),
        }
    }

    fn extra_id(&mut self, attrs: &Attrs) -> Option<String> {
        let aid = attrs.get("aid")?;
        self.linked_aids.contains(&(self.part, aid.to_string())).then(|| format!("aid-{aid}"))
    }
}

/// Nests table of contents entries by their depth (0 = top level).
fn nest(flat: Vec<(u32, TocEntry)>) -> Vec<TocEntry> {
    fn attach(stack: &mut [(u32, TocEntry)], roots: &mut Vec<TocEntry>, entry: TocEntry) {
        match stack.last_mut() {
            Some((_, parent)) => parent.children.push(entry),
            None => roots.push(entry),
        }
    }
    let mut roots = Vec::new();
    let mut stack: Vec<(u32, TocEntry)> = Vec::new();
    for (level, entry) in flat {
        let level = level.min(8);
        while stack.last().is_some_and(|(top, _)| *top >= level) {
            let (_, done) = stack.pop().expect("checked");
            attach(&mut stack, &mut roots, done);
        }
        stack.push((level, entry));
    }
    while let Some((_, done)) = stack.pop() {
        attach(&mut stack, &mut roots, done);
    }
    roots
}

#[cfg(test)]
mod tests;
