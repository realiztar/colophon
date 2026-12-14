//! MOBI 6: one HTML document whose links are byte offsets (`filepos`),
//! whose images are record numbers (`recindex`) and whose chapters end in
//! `<mbp:pagebreak/>`.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::header::{Header, PalmDb, decode};
use super::{Images, Resolver, index, nest};
use crate::formats::html::{self, ClassStyles};
use crate::model::{Book, PAGE_BREAK, TocEntry};
use crate::split::{self, Level};

/// Without page breaks, documents shorter than this stay one chapter.
const SPLIT_ABOVE: usize = 20_000;

pub(super) fn convert(db: &PalmDb<'_>, header: &Header<'_>, text: Vec<u8>, images: &Images<'_>) -> Book {
    let toc = header
        .ncx
        .and_then(|at| index::read(db, at))
        .map(|ncx| toc_entries(&ncx, header.utf8))
        .unwrap_or_default();
    let mut targets = filepos_targets(&text);
    targets.extend(toc.iter().map(|(_, _, pos)| *pos));
    let html = decode(&insert_anchors(&text, &targets, header.utf8), header.utf8);
    drop(text);

    let mut book = Book::default();
    let (links, aids) = (HashMap::new(), HashSet::new());
    let mut resolver = Resolver {
        images,
        resources: &mut book.resources,
        flows: &[],
        utf8: header.utf8,
        links: &links,
        linked_aids: &aids,
        part: 0,
    };
    let doc = html::read(&html, &mut resolver, ClassStyles::default());
    let mut breaks = false;
    crate::model::walk(&doc.body, &mut |e| breaks |= e.name == PAGE_BREAK);
    book.chapters = if breaks {
        split::at_page_breaks(doc.body)
    } else {
        split::at_headings(doc.body, Level::Top, SPLIT_ABOVE)
    };
    book.toc = nest(
        toc.into_iter()
            .map(|(level, label, pos)| {
                let entry = TocEntry {
                    label,
                    chapter: None,
                    fragment: Some(format!("filepos{pos}")),
                    children: Vec::new(),
                };
                (level, entry)
            })
            .collect(),
    );
    book
}

/// NCX entries: depth, label and file position.
fn toc_entries(ncx: &index::Index, utf8: bool) -> Vec<(u32, String, usize)> {
    ncx.entries
        .iter()
        .filter_map(|entry| {
            let pos = entry.value(1, 0)? as usize;
            let label = entry.value(3, 0).and_then(|offset| ncx.string(offset)).map(|s| decode(s, utf8));
            Some((entry.value(4, 0).unwrap_or(0), label.unwrap_or_default(), pos))
        })
        .collect()
}

/// The offsets `filepos="…"` attributes point to.
fn filepos_targets(text: &[u8]) -> BTreeSet<usize> {
    const KEY: &[u8] = b"filepos=";
    let mut targets = BTreeSet::new();
    let mut i = 0;
    while i + KEY.len() <= text.len() {
        if !text[i..i + KEY.len()].eq_ignore_ascii_case(KEY) {
            i += 1;
            continue;
        }
        let mut at = i + KEY.len();
        while matches!(text.get(at), Some(b'"' | b'\'')) {
            at += 1;
        }
        let digits = text[at..].iter().take_while(|b| b.is_ascii_digit()).count();
        if let Some(n) = std::str::from_utf8(&text[at..at + digits]).ok().and_then(|d| d.parse().ok()) {
            targets.insert(n);
        }
        i = at + digits;
    }
    targets
}

/// Puts `<a id="fileposN"></a>` at each target offset, moved out of tags,
/// entities and multi-byte characters, and into the body.
fn insert_anchors(text: &[u8], targets: &BTreeSet<usize>, utf8: bool) -> Vec<u8> {
    let body = body_start(text);
    let mut out = Vec::with_capacity(text.len() + targets.len() * 28);
    let mut copied = 0;
    for &target in targets {
        if target > text.len() {
            break;
        }
        let mut at = target.max(body);
        if let Some(b'<') = text[..at].iter().rev().find(|&&b| b == b'<' || b == b'>') {
            at = text[at..].iter().position(|&b| b == b'>').map_or(text.len(), |p| at + p + 1);
        }
        let back = &text[at.saturating_sub(10)..at];
        if let Some(amp) = back.iter().rposition(|&b| b == b'&')
            && back[amp + 1..].iter().all(u8::is_ascii_alphanumeric)
            && let Some(semi) = text[at..text.len().min(at + 10)].iter().position(|&b| b == b';')
        {
            at += semi + 1;
        }
        if utf8 {
            while at < text.len() && text[at] & 0xC0 == 0x80 {
                at += 1;
            }
        }
        let at = at.max(copied);
        out.extend_from_slice(&text[copied..at]);
        out.extend_from_slice(format!("<a id=\"filepos{target}\"></a>").as_bytes());
        copied = at;
    }
    out.extend_from_slice(&text[copied..]);
    out
}

/// The offset just after the `<body …>` tag, or 0.
fn body_start(text: &[u8]) -> usize {
    let head = &text[..text.len().min(1 << 20)];
    let found = head.windows(5).position(|w| w.eq_ignore_ascii_case(b"<body"));
    found.and_then(|at| head[at..].iter().position(|&b| b == b'>').map(|p| at + p + 1)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_avoid_tags_and_entities() {
        let text = b"<html><head></head><body><p class=\"x\">caf&eacute; bar</p></body></html>";
        let inside_tag = 28; // within `<p class="x">`
        let inside_entity = 42; // within `&eacute;`
        let targets: BTreeSet<usize> = [0, inside_tag, inside_entity].into_iter().collect();
        let out = String::from_utf8(insert_anchors(text, &targets, true)).unwrap();
        assert_eq!(
            out,
            "<html><head></head><body><a id=\"filepos0\"></a><p class=\"x\"><a id=\"filepos28\"></a>caf&eacute;\
             <a id=\"filepos42\"></a> bar</p></body></html>"
        );
    }

    #[test]
    fn finds_filepos_links() {
        let text = b"<a filepos=0000000123>x</a><a FILEPOS='45'>y</a>";
        assert_eq!(filepos_targets(text).into_iter().collect::<Vec<_>>(), vec![45, 123]);
    }
}
