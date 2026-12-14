//! MOBI 6 and KF8 files built here, record by record.

use super::*;
use crate::Format;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\nIDATx\x9cc\0\x01\0\0\x05\0\x01\r\n-\xb4\0\0\0\0IEND\xaeB`\x82";
const NULL: u32 = u32::MAX;

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

fn palmdb(name: &str, kind: &[u8; 8], records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0u8; 78];
    out[..name.len()].copy_from_slice(name.as_bytes());
    out[60..68].copy_from_slice(kind);
    out[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
    let mut offset = 78 + 8 * records.len() + 2;
    for (i, record) in records.iter().enumerate() {
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(2 * i as u32).to_be_bytes());
        offset += record.len();
    }
    out.extend_from_slice(&[0, 0]);
    for record in records {
        out.extend_from_slice(record);
    }
    out
}

struct Record0 {
    compression: u16,
    text_length: usize,
    text_records: u16,
    encryption: u16,
    version: u32,
    first_image: u32,
    extra_flags: u16,
    ncx: u32,
    fdst: u32,
    fdst_count: u32,
    fragments: u32,
    skeletons: u32,
    exth: Vec<(u32, Vec<u8>)>,
    name: &'static str,
}

impl Default for Record0 {
    fn default() -> Self {
        Self {
            compression: 1,
            text_length: 0,
            text_records: 1,
            encryption: 0,
            version: 6,
            first_image: NULL,
            extra_flags: 0,
            ncx: NULL,
            fdst: NULL,
            fdst_count: 0,
            fragments: NULL,
            skeletons: NULL,
            exth: Vec::new(),
            name: "Full Name",
        }
    }
}

impl Record0 {
    fn build(&self) -> Vec<u8> {
        const LENGTH: usize = 248;
        let mut r = vec![0u8; 16 + LENGTH];
        r[0..2].copy_from_slice(&self.compression.to_be_bytes());
        put(&mut r, 4, self.text_length as u32);
        r[8..10].copy_from_slice(&self.text_records.to_be_bytes());
        r[10..12].copy_from_slice(&4096u16.to_be_bytes());
        r[12..14].copy_from_slice(&self.encryption.to_be_bytes());
        r[16..20].copy_from_slice(b"MOBI");
        put(&mut r, 20, LENGTH as u32);
        put(&mut r, 24, 2);
        put(&mut r, 28, 65001);
        put(&mut r, 36, self.version);
        put(&mut r, 92, 0x09);
        put(&mut r, 108, self.first_image);
        put(&mut r, 0x80, 0x40);
        put(&mut r, 0xC0, self.fdst);
        put(&mut r, 0xC4, self.fdst_count);
        put(&mut r, 0xF0, u32::from(self.extra_flags));
        put(&mut r, 0xF4, self.ncx);
        put(&mut r, 0xF8, self.fragments);
        put(&mut r, 0xFC, self.skeletons);
        let mut exth = b"EXTH".to_vec();
        let body: Vec<u8> = self
            .exth
            .iter()
            .flat_map(|(kind, data)| {
                let mut rec = kind.to_be_bytes().to_vec();
                rec.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
                rec.extend_from_slice(data);
                rec
            })
            .collect();
        exth.extend_from_slice(&(body.len() as u32 + 12).to_be_bytes());
        exth.extend_from_slice(&(self.exth.len() as u32).to_be_bytes());
        exth.extend_from_slice(&body);
        while !exth.len().is_multiple_of(4) {
            exth.push(0);
        }
        r.extend_from_slice(&exth);
        let name_at = r.len();
        put(&mut r, 84, name_at as u32);
        put(&mut r, 88, self.name.len() as u32);
        r.extend_from_slice(self.name.as_bytes());
        r.extend_from_slice(&[0, 0]);
        r
    }
}

fn varint(mut v: u32) -> Vec<u8> {
    let mut bytes = vec![(v & 0x7F) as u8 | 0x80];
    v >>= 7;
    while v > 0 {
        bytes.insert(0, (v & 0x7F) as u8);
        v >>= 7;
    }
    bytes
}

/// CNCX record and the offset of each string.
fn cncx(strings: &[&str]) -> (Vec<u8>, Vec<u32>) {
    let mut record = Vec::new();
    let mut offsets = Vec::new();
    for s in strings {
        offsets.push(record.len() as u32);
        record.extend(varint(s.len() as u32));
        record.extend_from_slice(s.as_bytes());
    }
    (record, offsets)
}

type IndexEntry = (String, Vec<(u8, Vec<u32>)>);

/// An index: main record, one data record, then the CNCX record if any.
/// `tags` are (tag, values per entry); each gets a one-bit mask.
fn indx(tags: &[(u8, u8)], entries: &[IndexEntry], strings: Option<Vec<u8>>) -> Vec<Vec<u8>> {
    let mut main = vec![0u8; 192];
    main[0..4].copy_from_slice(b"INDX");
    put(&mut main, 4, 192);
    put(&mut main, 24, 1);
    put(&mut main, 36, entries.len() as u32);
    put(&mut main, 52, u32::from(strings.is_some()));
    main.extend_from_slice(b"TAGX");
    main.extend_from_slice(&(12 + 4 * (tags.len() as u32 + 1)).to_be_bytes());
    main.extend_from_slice(&1u32.to_be_bytes());
    for (i, (tag, per_entry)) in tags.iter().enumerate() {
        main.extend_from_slice(&[*tag, *per_entry, 1 << i, 0]);
    }
    main.extend_from_slice(&[0, 0, 0, 1]);

    let mut data = vec![0u8; 192];
    data[0..4].copy_from_slice(b"INDX");
    put(&mut data, 4, 192);
    let mut starts = Vec::new();
    for (key, values) in entries {
        starts.push(data.len() as u16);
        data.push(key.len() as u8);
        data.extend_from_slice(key.as_bytes());
        let mut control = 0u8;
        let mut payload = Vec::new();
        for (i, (tag, _)) in tags.iter().enumerate() {
            if let Some((_, vs)) = values.iter().find(|(t, _)| t == tag) {
                control |= 1 << i;
                for v in vs {
                    payload.extend(varint(*v));
                }
            }
        }
        data.push(control);
        data.extend(payload);
    }
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    let idxt = data.len();
    put(&mut data, 20, idxt as u32);
    put(&mut data, 24, entries.len() as u32);
    data.extend_from_slice(b"IDXT");
    for start in starts {
        data.extend_from_slice(&start.to_be_bytes());
    }
    let mut records = vec![main, data];
    records.extend(strings);
    records
}

/// PalmDOC compression with literals only, enough for the decoder.
fn palmdoc_literals(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in text.chunks(8) {
        if chunk.iter().all(|b| matches!(b, 0x09..=0x7F)) {
            out.extend_from_slice(chunk);
        } else {
            out.push(chunk.len() as u8);
            out.extend_from_slice(chunk);
        }
    }
    out
}

fn mobi6_book() -> Vec<u8> {
    let template = "<html><head><guide><reference type=\"toc\" title=\"Contents\" filepos=0000000000 /></guide>\
        </head><body><h2>Chapter One</h2><p>First <b>bold</b> text, café. \
        <a filepos=XXXXXXXXXX>Go to two</a></p><p><img recindex=\"00001\" /></p><mbp:pagebreak/>\
        <h2>Chapter Two</h2><p>Second text.</p></body></html>";
    let one = template.find("<h2>Chapter One").unwrap();
    let two = template.find("<h2>Chapter Two").unwrap();
    let text = template.replace("XXXXXXXXXX", &format!("{two:010}"));
    let text = text.as_bytes();
    // Text records of 64 bytes, each with a multibyte trailing entry.
    let records: Vec<Vec<u8>> = text
        .chunks(64)
        .map(|chunk| {
            let mut r = palmdoc_literals(chunk);
            r.push(0);
            r
        })
        .collect();
    let (strings, offsets) = cncx(&["Chapter One", "Chapter Two"]);
    let ncx_entries = vec![
        ("0".to_string(), vec![(1, vec![one as u32]), (3, vec![offsets[0]]), (4, vec![0])]),
        ("1".to_string(), vec![(1, vec![two as u32]), (3, vec![offsets[1]]), (4, vec![0])]),
    ];
    let first_image = 1 + records.len();
    let ncx = first_image + 1;
    let header = Record0 {
        compression: 2,
        text_length: text.len(),
        text_records: records.len() as u16,
        first_image: first_image as u32,
        extra_flags: 1,
        ncx: ncx as u32,
        exth: vec![
            (100, b"Ann Author".to_vec()),
            (503, b"The MOBI Book".to_vec()),
            (524, b"en".to_vec()),
            (201, 0u32.to_be_bytes().to_vec()),
        ],
        ..Record0::default()
    };
    let mut all = vec![header.build()];
    all.extend(records);
    all.push(PNG.to_vec());
    all.extend(indx(&[(1, 1), (3, 1), (4, 1)], &ncx_entries, Some(strings)));
    all.push(b"\xe9\x8e\r\n".to_vec());
    palmdb("The_MOBI_Book", b"BOOKMOBI", &all)
}

fn kf8_book() -> Vec<u8> {
    let skel0 = "<html><head><link href=\"kindle:flow:0001?mime=text/css\" rel=\"stylesheet\" type=\"text/css\"/>\
        </head><body aid=\"0\"></body></html>";
    let frag0 = "<h1 id=\"c1\">Chapter One</h1><p class=\"it\">See <a href=\"kindle:pos:fid:0001:off:0000000000\">\
        two</a>.</p><p><img src=\"kindle:embed:0001?mime=image/png\"/></p>";
    let skel1 = "<html><head></head><body aid=\"1\"></body></html>";
    let frag1 = "<div aid=\"2\"><h1>Chapter Two</h1><p>Second text.</p></div>";
    let css = ".it { font-style: italic }";
    let flow0 = format!("{skel0}{frag0}{skel1}{frag1}");
    let text = format!("{flow0}{css}");
    let insert0 = skel0.find("</body>").unwrap();
    let skel1_start = skel0.len() + frag0.len();
    let insert1 = skel1_start + skel1.find("</body>").unwrap();

    let mut fdst = b"FDST".to_vec();
    fdst.extend_from_slice(&12u32.to_be_bytes());
    fdst.extend_from_slice(&2u32.to_be_bytes());
    for (from, to) in [(0, flow0.len()), (flow0.len(), text.len())] {
        fdst.extend_from_slice(&(from as u32).to_be_bytes());
        fdst.extend_from_slice(&(to as u32).to_be_bytes());
    }
    let skeletons = indx(
        &[(1, 1), (6, 2)],
        &[
            ("SKEL0000000".into(), vec![(1, vec![1]), (6, vec![0, skel0.len() as u32])]),
            ("SKEL0000001".into(), vec![(1, vec![1]), (6, vec![skel1_start as u32, skel1.len() as u32])]),
        ],
        None,
    );
    let (frag_strings, frag_offsets) = cncx(&["P-//*[@aid='0']", "P-//*[@aid='1']"]);
    let fragments = indx(
        &[(2, 1), (3, 1), (4, 1), (6, 2)],
        &[
            (
                format!("{insert0:010}"),
                vec![
                    (2, vec![frag_offsets[0]]),
                    (3, vec![0]),
                    (4, vec![0]),
                    (6, vec![0, frag0.len() as u32]),
                ],
            ),
            (
                format!("{insert1:010}"),
                vec![
                    (2, vec![frag_offsets[1]]),
                    (3, vec![1]),
                    (4, vec![1]),
                    (6, vec![0, frag1.len() as u32]),
                ],
            ),
        ],
        Some(frag_strings),
    );
    let (ncx_strings, ncx_offsets) = cncx(&["One", "Two"]);
    let ncx = indx(
        &[(3, 1), (4, 1), (6, 2)],
        &[
            ("0".into(), vec![(3, vec![ncx_offsets[0]]), (4, vec![0]), (6, vec![0, 0])]),
            ("1".into(), vec![(3, vec![ncx_offsets[1]]), (4, vec![0]), (6, vec![1, 0])]),
        ],
        Some(ncx_strings),
    );

    let first_image = 2;
    let fdst_at = first_image + 1;
    let skel_at = fdst_at + 1;
    let frag_at = skel_at + skeletons.len();
    let ncx_at = frag_at + fragments.len();
    let header = Record0 {
        text_length: text.len(),
        version: 8,
        first_image: first_image as u32,
        fdst: fdst_at as u32,
        fdst_count: 2,
        skeletons: skel_at as u32,
        fragments: frag_at as u32,
        ncx: ncx_at as u32,
        exth: vec![(100, b"Kay Eff".to_vec()), (503, b"The KF8 Book".to_vec())],
        ..Record0::default()
    };
    let mut all = vec![header.build(), text.into_bytes(), PNG.to_vec(), fdst];
    all.extend(skeletons);
    all.extend(fragments);
    all.extend(ncx);
    palmdb("The_KF8_Book", b"BOOKMOBI", &all)
}

fn epub_of(bytes: &[u8]) -> (crate::Converted, colophon_epub::Book) {
    let converted = crate::convert_bytes(Format::Mobi, "book.azw3", bytes).expect("converts");
    let book = colophon_epub::Book::from_bytes(converted.epub.clone()).expect("opens");
    (converted, book)
}

#[test]
fn mobi6_book_converts() {
    let bytes = mobi6_book();
    assert_eq!(crate::format_of_bytes("book.bin", &bytes), Some(Format::Mobi));
    let book = convert(&bytes).unwrap();
    assert_eq!(book.title.as_deref(), Some("The MOBI Book"));
    assert_eq!(book.authors, ["Ann Author"]);
    assert_eq!(book.chapters.len(), 2);
    assert_eq!(book.toc.len(), 2);
    assert!(book.cover.is_some());

    let (converted, epub) = epub_of(&bytes);
    assert_eq!(converted.title, "The MOBI Book");
    assert_eq!(converted.language.as_deref(), Some("en"));
    assert_eq!(epub.spine().len(), 2);
    let first = epub.document(0).unwrap();
    assert!(first.contains("<b>bold</b>"), "{first}");
    assert!(first.contains("café"), "{first}");
    assert!(first.contains("href=\"ch0002.xhtml#filepos"), "{first}");
    assert!(first.contains("<img src=\"images/image00001.png\""), "{first}");
    let second = epub.document(1).unwrap();
    assert!(second.contains("Second text."), "{second}");
    let toc: Vec<&str> = epub.toc().iter().map(|e| e.label.as_str()).collect();
    assert_eq!(toc, ["Chapter One", "Chapter Two"]);
    assert_eq!(epub.toc()[1].spine_index, Some(1));
}

#[test]
fn kf8_book_converts() {
    let bytes = kf8_book();
    let book = convert(&bytes).unwrap();
    assert_eq!(book.chapters.len(), 2);
    let (converted, epub) = epub_of(&bytes);
    assert_eq!(converted.title, "The KF8 Book");
    assert_eq!(converted.authors, ["Kay Eff"]);
    assert_eq!(epub.spine().len(), 2);
    let first = epub.document(0).unwrap();
    assert!(first.contains("<h1 id=\"c1\">Chapter One</h1>"), "{first}");
    assert!(first.contains("font-style: italic"), "{first}");
    assert!(first.contains("href=\"ch0002.xhtml#aid-2\""), "{first}");
    assert!(first.contains("images/image00001.png"), "{first}");
    let second = epub.document(1).unwrap();
    assert!(second.contains("id=\"aid-2\""), "{second}");
    assert!(second.contains("Second text."), "{second}");
    let toc: Vec<(&str, Option<&str>)> =
        epub.toc().iter().map(|e| (e.label.as_str(), e.fragment.as_deref())).collect();
    assert_eq!(toc, [("One", Some("c1")), ("Two", Some("aid-2"))]);
}

#[test]
fn encrypted_books_are_refused() {
    let header = Record0 { encryption: 2, ..Record0::default() };
    let bytes = palmdb("Locked", b"BOOKMOBI", &[header.build(), b"secret".to_vec()]);
    assert!(matches!(convert(&bytes), Err(Error::DrmProtected { .. })));
    let mut kfx = KFX_DRM_MAGIC.to_vec();
    kfx.extend_from_slice(&[0; 64]);
    assert!(matches!(convert(&kfx), Err(Error::DrmProtected { .. })));
    let mut container = b"CONT\x00\x02".to_vec();
    container.extend_from_slice(&kfx);
    assert!(matches!(convert(&container), Err(Error::DrmProtected { .. })));
    assert!(matches!(convert(b"CONT\x00\x02 plain"), Err(Error::Unsupported(_))));
    assert!(matches!(convert(b"TPZ0\x05dkey"), Err(Error::DrmProtected { .. })));
}

#[test]
fn palmdoc_text() {
    let mut record0 = vec![0u8; 16];
    record0[0..2].copy_from_slice(&1u16.to_be_bytes());
    record0[8..10].copy_from_slice(&1u16.to_be_bytes());
    let bytes = palmdb("Plain_Notes", b"TEXtREAd", &[record0, b"Hello there.\n\nSecond paragraph.".to_vec()]);
    let book = convert(&bytes).unwrap();
    assert_eq!(book.title.as_deref(), Some("Plain Notes"));
    assert!(crate::model::plain_text(&book.chapters[0].body).contains("Second paragraph."));
}

#[test]
fn toc_nesting() {
    let entry =
        |label: &str| TocEntry { label: label.into(), chapter: None, fragment: None, children: Vec::new() };
    let nested = nest(vec![(0, entry("a")), (1, entry("a1")), (1, entry("a2")), (0, entry("b"))]);
    assert_eq!(nested.len(), 2);
    assert_eq!(nested[0].children.len(), 2);
}

#[test]
fn damaged_books_do_not_panic() {
    for bytes in [mobi6_book(), kf8_book()] {
        for len in (0..bytes.len()).step_by(7) {
            let _ = convert(&bytes[..len]);
        }
        for at in 0..bytes.len() {
            for value in [0x00, 0xFF, 0x80, 0x7F] {
                let mut damaged = bytes.clone();
                damaged[at] = value;
                let _ = convert(&damaged);
            }
        }
    }
}
