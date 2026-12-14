//! KF8 (AZW3): the text is cut into flows; flow 0 holds the XHTML files,
//! each stored as a skeleton plus fragments that are put back together
//! here. Other flows are stylesheets and SVG images. Links are positions
//! (`kindle:pos:fid:…:off:…`) and images record numbers (`kindle:embed:…`).

use std::collections::{HashMap, HashSet};

use super::header::{Header, PalmDb, bad, decode, u32_at};
use super::{Images, Resolver, index, nest};
use crate::Result;
use crate::epub::chapter_link;
use crate::formats::html::{self, ClassStyles};
use crate::model::{Book, Chapter, TocEntry};

const POS_LINK: &str = "kindle:pos:fid:";

#[derive(Debug)]
struct Fragment {
    /// Where the fragment goes, as a position in the assembled text.
    insert: usize,
    length: usize,
}

/// An XHTML file and the range of positions it covers.
#[derive(Debug)]
struct Part {
    start: usize,
    end: usize,
    html: Vec<u8>,
}

pub(super) fn convert(
    db: &PalmDb<'_>,
    header: &Header<'_>,
    text: &[u8],
    images: &Images<'_>,
) -> Result<Book> {
    let flows = flows(db, header, text);
    let skeletons = header
        .skeletons
        .and_then(|at| index::read(db, at))
        .ok_or_else(|| bad("the KF8 skeleton table is damaged"))?;
    let fragments: Vec<Fragment> = match header.fragments.and_then(|at| index::read(db, at)) {
        Some(table) => table
            .entries
            .iter()
            .map(|e| Fragment {
                insert: std::str::from_utf8(&e.key).ok().and_then(|k| k.trim().parse().ok()).unwrap_or(0),
                length: e.value(6, 1).unwrap_or(0) as usize,
            })
            .collect(),
        None => Vec::new(),
    };
    let parts = assemble(flows[0], &skeletons, &fragments);
    if parts.is_empty() {
        return Err(bad("the KF8 text has no files"));
    }
    let book_text = Kf8 { parts, fragments };

    // Resolve every position link first: the ids they need must exist when
    // the parts are read.
    let mut links = HashMap::new();
    let mut aids = HashSet::new();
    for part in &book_text.parts {
        for href in position_links(&part.html) {
            if !links.contains_key(&href)
                && let Some((p, fragment)) =
                    parse_position(&href).and_then(|(f, o)| book_text.locate(f, o, &mut aids))
            {
                links.insert(href, chapter_link(p, fragment.as_deref()));
            }
        }
    }
    let toc: Vec<(u32, TocEntry)> = header
        .ncx
        .and_then(|at| index::read(db, at))
        .map(|ncx| {
            ncx.entries
                .iter()
                .filter_map(|entry| {
                    let (part, fragment) = match (entry.value(6, 0), entry.value(6, 1)) {
                        (Some(fid), Some(off)) => book_text.locate(fid as usize, off as usize, &mut aids)?,
                        _ => book_text.locate_pos(entry.value(1, 0)? as usize, &mut aids)?,
                    };
                    let label = entry.value(3, 0).and_then(|o| ncx.string(o)).map(|s| decode(s, header.utf8));
                    let level = entry.value(4, 0).unwrap_or(0);
                    let label = label.unwrap_or_default();
                    Some((level, TocEntry { label, chapter: Some(part), fragment, children: Vec::new() }))
                })
                .collect()
        })
        .unwrap_or_default();

    let mut book = Book::default();
    for (i, part) in book_text.parts.iter().enumerate() {
        let html = decode(&part.html, header.utf8);
        let mut resolver = Resolver {
            images,
            resources: &mut book.resources,
            flows: &flows,
            utf8: header.utf8,
            links: &links,
            linked_aids: &aids,
            part: i,
        };
        let doc = html::read(&html, &mut resolver, ClassStyles::default());
        book.chapters.push(Chapter::new(doc.body));
    }
    book.toc = nest(toc);
    Ok(book)
}

/// The flows the FDST record lists, or the whole text as one flow.
fn flows<'t>(db: &PalmDb<'_>, header: &Header<'_>, text: &'t [u8]) -> Vec<&'t [u8]> {
    let mut flows = Vec::new();
    if let Some(at) = header.fdst {
        let record = db.record(at);
        if record.starts_with(b"FDST") {
            let start = u32_at(record, 4).unwrap_or(0) as usize;
            let count = u32_at(record, 8).unwrap_or(0) as usize;
            for i in 0..count.min(record.len() / 8) {
                let (Some(from), Some(to)) =
                    (u32_at(record, start + i * 8), u32_at(record, start + i * 8 + 4))
                else {
                    break;
                };
                flows.push(text.get(from as usize..to as usize).unwrap_or_default());
            }
        }
    }
    if flows.is_empty() {
        flows.push(text);
    }
    flows
}

/// Puts each skeleton's fragments back into it.
fn assemble(text: &[u8], skeletons: &index::Index, fragments: &[Fragment]) -> Vec<Part> {
    let mut parts = Vec::with_capacity(skeletons.entries.len());
    let mut next = 0;
    for skeleton in &skeletons.entries {
        let count = skeleton.value(1, 0).unwrap_or(0) as usize;
        let start = skeleton.value(6, 0).unwrap_or(0) as usize;
        let length = skeleton.value(6, 1).unwrap_or(0) as usize;
        let mut html = text.get(start..start + length).unwrap_or_default().to_vec();
        let mut base = start + length;
        for fragment in fragments.iter().skip(next).take(count) {
            let piece = text.get(base..base + fragment.length).unwrap_or_default();
            let mut at = fragment.insert.saturating_sub(start).min(html.len());
            // A position inside a tag means the table is off: go past the tag.
            if html[..at].iter().rev().find(|&&b| b == b'<' || b == b'>') == Some(&b'<') {
                at = html[at..].iter().position(|&b| b == b'>').map_or(html.len(), |p| at + p + 1);
            }
            html.splice(at..at, piece.iter().copied());
            base += fragment.length;
        }
        next += count;
        parts.push(Part { start, end: base, html });
    }
    parts
}

struct Kf8 {
    parts: Vec<Part>,
    fragments: Vec<Fragment>,
}

impl Kf8 {
    /// The part and id a `kindle:pos:fid` position points to.
    fn locate(
        &self,
        fid: usize,
        offset: usize,
        aids: &mut HashSet<(usize, String)>,
    ) -> Option<(usize, Option<String>)> {
        let pos = self.fragments.get(fid)?.insert.checked_add(offset)?;
        self.locate_pos(pos, aids)
    }

    fn locate_pos(&self, pos: usize, aids: &mut HashSet<(usize, String)>) -> Option<(usize, Option<String>)> {
        let i = self.parts.partition_point(|p| p.end <= pos);
        let part = self.parts.get(i).filter(|p| p.start <= pos)?;
        let fragment = match id_before(&part.html, pos - part.start) {
            Target::Top => None,
            Target::Id(id) => Some(id),
            Target::Aid(aid) => {
                let id = format!("aid-{aid}");
                aids.insert((i, aid));
                Some(id)
            }
        };
        Some((i, fragment))
    }
}

enum Target {
    Top,
    Id(String),
    Aid(String),
}

/// The nearest element at or before `pos` with an id, a name or an Amazon
/// id; the top of the file when that is the body.
fn id_before(html: &[u8], pos: usize) -> Target {
    let mut end = pos.min(html.len());
    // Inside a tag (or at its start): that tag counts.
    let next_lt = html[end..].iter().position(|&b| b == b'<').map(|p| end + p);
    let next_gt = html[end..].iter().position(|&b| b == b'>').map(|p| end + p);
    if let Some(gt) = next_gt
        && (next_lt == Some(end) || next_lt.is_none_or(|lt| gt < lt))
    {
        end = gt + 1;
    }
    while let Some(gt) = html[..end].iter().rposition(|&b| b == b'>') {
        let Some(lt) = html[..gt].iter().rposition(|&b| b == b'<') else { break };
        let tag = &html[lt..=gt];
        end = lt;
        if tag.len() > 5 && tag[..5].eq_ignore_ascii_case(b"<body") && !tag[5].is_ascii_alphanumeric() {
            return Target::Top;
        }
        if tag.len() > 5 && tag[..5].eq_ignore_ascii_case(b"<meta") {
            continue;
        }
        if let Some(id) = tag_attr(tag, b"id").or_else(|| tag_attr(tag, b"name")) {
            return Target::Id(String::from_utf8_lossy(id).into_owned());
        }
        if let Some(aid) = tag_attr(tag, b"aid") {
            return Target::Aid(String::from_utf8_lossy(aid).into_owned());
        }
    }
    Target::Top
}

/// The quoted value of attribute `name` in a tag.
fn tag_attr<'t>(tag: &'t [u8], name: &[u8]) -> Option<&'t [u8]> {
    let mut i = 1;
    while i + name.len() < tag.len() {
        if tag[i - 1].is_ascii_whitespace() && tag[i..i + name.len()].eq_ignore_ascii_case(name) {
            let mut at = i + name.len();
            while tag.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            if tag.get(at) == Some(&b'=') {
                at += 1;
                while tag.get(at).is_some_and(u8::is_ascii_whitespace) {
                    at += 1;
                }
                if let Some(&quote @ (b'"' | b'\'')) = tag.get(at) {
                    let rest = &tag[at + 1..];
                    let len = rest.iter().position(|&b| b == quote)?;
                    return Some(&rest[..len]).filter(|v| !v.is_empty());
                }
            }
        }
        i += 1;
    }
    None
}

/// The `kindle:pos:fid:…` hrefs in a part.
fn position_links(html: &[u8]) -> Vec<String> {
    let key = POS_LINK.as_bytes();
    let mut links = Vec::new();
    let mut i = 0;
    while let Some(rel) = html[i..].windows(key.len()).position(|w| w == key) {
        let start = i + rel;
        let len = html[start..]
            .iter()
            .position(|&b| matches!(b, b'"' | b'\'' | b'>' | b'<') || b.is_ascii_whitespace());
        let end = start + len.unwrap_or(html.len() - start);
        links.push(String::from_utf8_lossy(&html[start..end]).into_owned());
        i = end;
    }
    links
}

/// Fragment number and offset of `kindle:pos:fid:XXXX:off:YYYYYYYYYY`.
fn parse_position(href: &str) -> Option<(usize, usize)> {
    let rest = href.strip_prefix(POS_LINK)?;
    let (fid, rest) = rest.split_once(':')?;
    let offset = rest.strip_prefix("off:")?;
    let offset = offset.split(['?', '#']).next()?;
    Some((index::base32(fid)?, index::base32(offset)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_before_positions() {
        let html =
            b"<html><body aid=\"0\"><p id=\"one\">a</p><p aid=\"7\">b <span>c</span></p></body></html>";
        let text = String::from_utf8_lossy(html);
        let at = |s: &str| text.find(s).unwrap();
        assert!(matches!(id_before(html, at("a</p>")), Target::Id(id) if id == "one"));
        assert!(matches!(id_before(html, at("c</span>")), Target::Aid(aid) if aid == "7"));
        assert!(matches!(id_before(html, at("<p id")), Target::Id(id) if id == "one"));
        assert!(matches!(id_before(html, 5), Target::Top));
    }

    #[test]
    fn positions() {
        assert_eq!(parse_position("kindle:pos:fid:000A:off:0000000010"), Some((10, 32)));
        assert_eq!(
            position_links(b"<a href=\"kindle:pos:fid:0001:off:0000000000\">"),
            ["kindle:pos:fid:0001:off:0000000000"]
        );
    }
}
