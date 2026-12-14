//! Each format end to end: a small book built here is converted, checked as
//! a zip and as XML, and opened with the reader's EPUB engine.

use std::io::{Cursor, Read, Write};
use std::path::PathBuf;

use colophon_convert::{Converted, Error, Format, convert, convert_bytes, format_of, format_of_bytes};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\nIDATx\x9cc\0\x01\0\0\x05\0\x01\r\n-\xb4\0\0\0\0IEND\xaeB`\x82";

/// A converted book, checked and opened.
struct Opened {
    converted: Converted,
    book: colophon_epub::Book,
    /// Every chapter's XHTML, in spine order.
    documents: Vec<String>,
}

impl Opened {
    fn all(&self) -> String {
        self.documents.concat()
    }
}

fn open(converted: Converted) -> Opened {
    check_container(&converted.epub);
    let book = colophon_epub::Book::from_bytes(converted.epub.clone()).expect("the EPUB opens");
    let documents = (0..book.spine().len()).map(|i| book.document(i).expect("chapter")).collect();
    Opened { converted, book, documents }
}

/// The mimetype comes first and stored; every XML file parses.
fn check_container(epub: &[u8]) {
    let mut zip = zip::ZipArchive::new(Cursor::new(epub)).expect("a zip");
    {
        let mut first = zip.by_index(0).unwrap();
        assert_eq!(first.name().unwrap(), "mimetype");
        assert_eq!(first.compression(), zip::CompressionMethod::Stored);
        let mut text = String::new();
        first.read_to_string(&mut text).unwrap();
        assert_eq!(text, "application/epub+zip");
    }
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap().to_string();
        if [".xhtml", ".opf", ".ncx", ".xml"].iter().any(|ext| name.ends_with(ext)) {
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
            if let Err(e) = roxmltree::Document::parse_with_options(&text, options) {
                panic!("{name} is not well-formed: {e}\n{text}");
            }
        }
    }
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        let method = if *name == "mimetype" {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        zip.start_file(*name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, &b)| acc | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A fresh folder for files a test writes.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("colophon-convert-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn toc_labels(book: &colophon_epub::Book) -> Vec<String> {
    fn collect(entries: &[colophon_epub::TocEntry], out: &mut Vec<String>) {
        for e in entries {
            out.push(e.label.clone());
            collect(&e.children, out);
        }
    }
    let mut out = Vec::new();
    collect(book.toc(), &mut out);
    out
}

fn has_image(opened: &Opened) -> bool {
    opened.documents.iter().any(|d| d.contains("<img src=\"images/"))
}

fn has_footnote(opened: &Opened, text: &str) -> bool {
    let all = opened.all();
    all.contains("epub:type=\"noteref\"")
        && all
            .split("<aside")
            .skip(1)
            .any(|aside| aside.contains("epub:type=\"footnote\"") && aside.contains(text))
}

#[test]
fn plain_text() {
    let text = "Chapter 1\n\nIt was a dark night.\nThe rain fell.\n\nChapter 2\n\nMorning came, at last.\n";
    let opened = open(convert_bytes(Format::Txt, "my_story.txt", text.as_bytes()).unwrap());
    assert_eq!(opened.converted.title, "my story");
    assert_eq!(opened.book.spine().len(), 2);
    assert!(opened.documents[0].contains("It was a dark night."));
    assert!(opened.documents[1].contains("Morning came"));
    assert_eq!(toc_labels(&opened.book), ["Chapter 1", "Chapter 2"]);
    assert_eq!(opened.converted.language.as_deref(), Some("en"));
    let id = opened.book.metadata().identifier.clone().unwrap_or_default();
    assert!(id.starts_with("urn:colophon:sha1:"), "{id}");
}

#[test]
fn windows_1252_text() {
    let opened = open(convert_bytes(Format::Txt, "notes.txt", b"Caf\xe9 cr\xe8me, \x93quoted\x94.").unwrap());
    assert!(opened.all().contains("Café crème, “quoted”."));
}

#[test]
fn markdown_with_local_image_and_footnote() {
    let dir = scratch("markdown");
    std::fs::write(dir.join("dot.png"), PNG).unwrap();
    let source = "---\ntitle: Markdown Book\nauthor: Mark Down\n---\n\n# One\n\nText with a note[^1] and \
        ![dot](dot.png) and ![remote](https://example.com/x.png).\n\n# Two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n\
        [^1]: The note.\n";
    let path = dir.join("book.md");
    std::fs::write(&path, source).unwrap();
    assert_eq!(format_of(&path), Some(Format::Markdown));
    let opened = open(convert(&path).unwrap());
    assert_eq!(opened.converted.title, "Markdown Book");
    assert_eq!(opened.converted.authors, ["Mark Down"]);
    assert_eq!(opened.book.spine().len(), 2);
    assert!(has_image(&opened));
    assert!(!opened.all().contains("example.com"));
    assert!(has_footnote(&opened, "The note."));
    assert!(opened.documents[1].contains("<table>"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn html_is_cleaned() {
    let dir = scratch("html");
    std::fs::write(dir.join("pic.png"), PNG).unwrap();
    let source = "<!DOCTYPE html><html lang=\"fr\"><head><meta charset=\"utf-8\"><title>Web Book</title>\
        <meta name=\"author\" content=\"Hugo Html\"><script>alert(1)</script><style>.c{font-style:italic}</style>\
        </head><body><h1>Part A</h1><p class=\"c\" onclick=\"x()\">Italic para<br>next</p>\
        <img src=\"pic.png\" alt=\"pic\"><img src=\"https://example.com/x.png\"><form><input name=q></form>\
        <iframe src=\"https://example.com\"></iframe><h1>Part B</h1><p>End &amp; done.</p></body></html>";
    let path = dir.join("page.html");
    std::fs::write(&path, source).unwrap();
    let opened = open(convert(&path).unwrap());
    assert_eq!(opened.converted.title, "Web Book");
    assert_eq!(opened.converted.authors, ["Hugo Html"]);
    assert_eq!(opened.converted.language.as_deref(), Some("fr"));
    let all = opened.all();
    for gone in ["alert", "onclick", "example.com", "<input", "<iframe", "<form"] {
        assert!(!all.contains(gone), "{gone} in {all}");
    }
    assert!(all.contains("font-style: italic"), "{all}");
    assert!(all.contains("End &amp; done."));
    assert!(has_image(&opened));
    assert_eq!(toc_labels(&opened.book), ["Part A", "Part B"]);
    let _ = std::fs::remove_dir_all(dir);
}

fn fb2_source() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <FictionBook xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\" xmlns:l=\"http://www.w3.org/1999/xlink\">\
        <description><title-info><genre>prose</genre><author><first-name>Fyodor</first-name>\
        <last-name>Writer</last-name></author><book-title>Fiction Book</book-title>\
        <coverpage><image l:href=\"#cover.png\"/></coverpage><lang>en</lang></title-info></description>\
        <body><section><title><p>One</p></title><p>Text with a note<a l:href=\"#n1\" type=\"note\">[1]</a>.</p>\
        <p><strong>Strong</strong> and <emphasis>soft</emphasis>.</p><poem><stanza><v>A verse</v></stanza></poem>\
        </section><section><title><p>Two</p></title><p>Second.</p><image l:href=\"#cover.png\"/></section></body>\
        <body name=\"notes\"><section id=\"n1\"><title><p>1</p></title><p>The note text.</p></section></body>\
        <binary id=\"cover.png\" content-type=\"image/png\">{}</binary></FictionBook>",
        base64(PNG)
    )
}

#[test]
fn fictionbook() {
    let source = fb2_source();
    assert_eq!(format_of_bytes("x", source.as_bytes()), Some(Format::Fb2));
    let opened = open(convert_bytes(Format::Fb2, "book.fb2", source.as_bytes()).unwrap());
    assert_eq!(opened.converted.title, "Fiction Book");
    assert_eq!(opened.converted.authors, ["Fyodor Writer"]);
    assert_eq!(opened.book.spine().len(), 3, "cover page and two chapters");
    assert!(opened.book.cover_path().is_some());
    assert!(has_footnote(&opened, "The note text."));
    assert!(has_image(&opened));
    assert!(opened.all().contains("<strong>Strong</strong>"));
    assert_eq!(toc_labels(&opened.book), ["One", "Two"]);

    let zipped = zip_of(&[("book.fb2", source.as_bytes())]);
    assert_eq!(format_of_bytes("book.fb2.zip", &zipped), Some(Format::Fb2));
    let opened = open(convert_bytes(Format::Fb2, "book.fb2.zip", &zipped).unwrap());
    assert_eq!(opened.converted.title, "Fiction Book");
}

const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
    xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
    xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
    xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";

fn docx() -> Vec<u8> {
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:document {W}><w:body>\
        <w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>First Chapter</w:t></w:r></w:p>\
        <w:p><w:r><w:t xml:space=\"preserve\">Plain and </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r>\
        <w:r><w:t xml:space=\"preserve\"> text.</w:t></w:r><w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr>\
        <w:footnoteReference w:id=\"2\"/></w:r></w:p>\
        <w:p><w:r><w:drawing><wp:inline><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"A dot\"/><a:graphic>\
        <a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:blipFill>\
        <a:blip r:embed=\"rId5\"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>\
        </w:r></w:p>\
        <w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t>Item</w:t></w:r></w:p>\
        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>\
        <w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Second Chapter</w:t></w:r></w:p>\
        <w:p><w:hyperlink r:id=\"rId6\"><w:r><w:t>A link</w:t></w:r></w:hyperlink></w:p>\
        <w:sectPr/></w:body></w:document>"
    );
    let styles = format!(
        "<w:styles {W}><w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/></w:style></w:styles>"
    );
    let numbering = format!(
        "<w:numbering {W}><w:abstractNum w:abstractNumId=\"0\"><w:lvl w:ilvl=\"0\"><w:numFmt w:val=\"bullet\"/></w:lvl>\
        </w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>"
    );
    let footnotes = format!(
        "<w:footnotes {W}><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>\
        <w:footnote w:id=\"2\"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> A footnote.</w:t>\
        </w:r></w:p></w:footnote></w:footnotes>"
    );
    let rels = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId5\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" \
        Target=\"media/image1.png\"/><Relationship Id=\"rId6\" \
        Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" \
        Target=\"https://example.org/\" TargetMode=\"External\"/></Relationships>";
    let core = "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
        xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>Word Book</dc:title><dc:creator>Wendy Writer</dc:creator>\
        <dc:language>en-GB</dc:language></cp:coreProperties>";
    zip_of(&[
        (
            "[Content_Types].xml",
            b"<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"/>",
        ),
        ("word/document.xml", document.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/footnotes.xml", footnotes.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/media/image1.png", PNG),
        ("docProps/core.xml", core.as_bytes()),
    ])
}

#[test]
fn word_document() {
    let bytes = docx();
    assert_eq!(format_of_bytes("upload.bin", &bytes), Some(Format::Docx));
    let opened = open(convert_bytes(Format::Docx, "file.docx", &bytes).unwrap());
    assert_eq!(opened.converted.title, "Word Book");
    assert_eq!(opened.converted.authors, ["Wendy Writer"]);
    assert_eq!(opened.converted.language.as_deref(), Some("en-GB"));
    assert_eq!(opened.book.spine().len(), 2);
    let first = &opened.documents[0];
    assert!(first.contains("Plain and <strong>bold</strong> text."), "{first}");
    assert!(first.contains("<ul>") && first.contains("Item"), "{first}");
    assert!(first.contains("<td>") && first.contains("Cell"), "{first}");
    assert!(has_image(&opened));
    assert!(has_footnote(&opened, "A footnote."));
    assert!(opened.documents[1].contains("href=\"https://example.org/\""));
    assert_eq!(toc_labels(&opened.book), ["First Chapter", "Second Chapter"]);
}

fn odt() -> Vec<u8> {
    let ns = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
        xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
        xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
        xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
        xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
        xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
        xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
        xmlns:meta=\"urn:oasis:names:tc:opendocument:xmlns:meta:1.0\"";
    let content = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><office:document-content {ns} office:version=\"1.3\">\
        <office:automatic-styles><style:style style:name=\"T1\" style:family=\"text\">\
        <style:text-properties fo:font-weight=\"bold\"/></style:style>\
        <style:style style:name=\"P1\" style:family=\"paragraph\"><style:paragraph-properties fo:text-align=\"center\"/>\
        </style:style></office:automatic-styles><office:body><office:text>\
        <text:h text:outline-level=\"1\">Opening</text:h>\
        <text:p>Some <text:span text:style-name=\"T1\">strong</text:span> words.<text:note text:id=\"ftn1\" \
        text:note-class=\"footnote\"><text:note-citation>1</text:note-citation><text:note-body>\
        <text:p>The ODT note.</text:p></text:note-body></text:note></text:p>\
        <text:p text:style-name=\"P1\">Centered<text:line-break/>line</text:p>\
        <text:p><draw:frame draw:name=\"img\"><draw:image xlink:href=\"Pictures/dot.png\"/></draw:frame></text:p>\
        <text:list><text:list-item><text:p>Item one</text:p></text:list-item></text:list>\
        <table:table><table:table-row><table:table-cell><text:p>Cell</text:p></table:table-cell></table:table-row>\
        </table:table>\
        <text:h text:outline-level=\"1\">Closing</text:h><text:p>The end.</text:p>\
        </office:text></office:body></office:document-content>"
    );
    let meta = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><office:document-meta {ns}><office:meta>\
        <dc:title>Open Book</dc:title><meta:initial-creator>Otto Odt</meta:initial-creator>\
        <dc:language>de</dc:language></office:meta></office:document-meta>"
    );
    zip_of(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("meta.xml", meta.as_bytes()),
        ("Pictures/dot.png", PNG),
    ])
}

#[test]
fn opendocument_text() {
    let bytes = odt();
    assert_eq!(format_of_bytes("upload", &bytes), Some(Format::Odt));
    let opened = open(convert_bytes(Format::Odt, "file.odt", &bytes).unwrap());
    assert_eq!(opened.converted.title, "Open Book");
    assert_eq!(opened.converted.authors, ["Otto Odt"]);
    assert_eq!(opened.converted.language.as_deref(), Some("de"));
    assert_eq!(opened.book.spine().len(), 2);
    let first = &opened.documents[0];
    assert!(first.contains("Some <strong>strong</strong> words."), "{first}");
    assert!(first.contains("text-align: center") && first.contains("Centered<br/>line"), "{first}");
    assert!(first.contains("<li>") && first.contains("Item one"), "{first}");
    assert!(first.contains("<td>") && first.contains("Cell"), "{first}");
    assert!(has_image(&opened));
    assert!(has_footnote(&opened, "The ODT note."));
    assert_eq!(toc_labels(&opened.book), ["Opening", "Closing"]);
}

#[test]
fn rich_text() {
    let source =
        br"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0 Times;}}{\info{\title Rich Book}{\author Rita Rich}}
\pard Caf\'e9 au {\b lait}.\par
\pard Second {\i italic} line{\super\chftn}{\footnote\pard\plain{\super\chftn} A rich note.}.\par}";
    assert_eq!(format_of_bytes("x", source), Some(Format::Rtf));
    let opened = open(convert_bytes(Format::Rtf, "file.rtf", source).unwrap());
    assert_eq!(opened.converted.title, "Rich Book");
    assert_eq!(opened.converted.authors, ["Rita Rich"]);
    let all = opened.all();
    assert!(all.contains("Café au <strong>lait</strong>."), "{all}");
    assert!(all.contains("<em>italic</em>"), "{all}");
    assert!(all.contains("</a></sup>.</p>"), "{all}");
    assert!(has_footnote(&opened, "A rich note."));
}

/// A MOBI file whose header says it is encrypted.
fn encrypted_mobi() -> Vec<u8> {
    let mut record0 = vec![0u8; 16 + 232];
    record0[0..2].copy_from_slice(&2u16.to_be_bytes());
    record0[8..10].copy_from_slice(&1u16.to_be_bytes());
    record0[12..14].copy_from_slice(&2u16.to_be_bytes());
    record0[16..20].copy_from_slice(b"MOBI");
    record0[20..24].copy_from_slice(&232u32.to_be_bytes());
    let records = [record0, b"encrypted text".to_vec()];
    let mut out = vec![0u8; 78];
    out[..6].copy_from_slice(b"Locked");
    out[60..68].copy_from_slice(b"BOOKMOBI");
    out[76..78].copy_from_slice(&2u16.to_be_bytes());
    let mut offset = 78 + 16 + 2;
    for (i, r) in records.iter().enumerate() {
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(i as u32).to_be_bytes());
        offset += r.len();
    }
    out.extend_from_slice(&[0, 0]);
    for r in &records {
        out.extend_from_slice(r);
    }
    out
}

#[test]
fn drm_is_refused() {
    let bytes = encrypted_mobi();
    assert_eq!(format_of_bytes("book.azw", &bytes), Some(Format::Mobi));
    match convert_bytes(Format::Mobi, "book.azw", &bytes) {
        Err(Error::DrmProtected { scheme }) => assert!(scheme.contains("Mobipocket"), "{scheme}"),
        other => panic!("expected DrmProtected, got {other:?}"),
    }
}

#[test]
fn unknown_and_broken_files() {
    assert_eq!(format_of_bytes("book.epub", b"PK\x03\x04"), None);
    assert_eq!(format_of_bytes("photo.jpg", b"\xff\xd8\xff"), None);
    assert!(matches!(convert_bytes(Format::Docx, "a.docx", b"not a zip"), Err(Error::Unreadable { .. })));
    assert!(matches!(convert_bytes(Format::Mobi, "a.mobi", b"short"), Err(Error::Unreadable { .. })));
    assert!(matches!(convert_bytes(Format::Txt, "empty.txt", b"  \n "), Err(Error::Unreadable { .. })));
    let dir = scratch("unknown");
    let path = dir.join("book.xyz");
    std::fs::write(&path, b"whatever").unwrap();
    assert!(matches!(convert(&path), Err(Error::Unsupported(_))));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn damaged_files_do_not_panic() {
    let rtf: &[u8] = br"{\rtf1\ansi{\info{\title T}}\pard A {\b b}\'e9\u233?{\footnote\pard n}\par}";
    let samples: Vec<(Format, Vec<u8>)> = vec![
        (Format::Rtf, rtf.to_vec()),
        (Format::Fb2, fb2_source().into_bytes()),
        (
            Format::Html,
            b"<html><head><title>T</title></head><body><h1>A</h1><p>x<b>y</p><a href='#z'>z</a>".to_vec(),
        ),
        (Format::Markdown, b"# A\n\ntext[^1] *em* `code`\n\n[^1]: note\n\n| a |\n|---|\n| b |\n".to_vec()),
        (Format::Docx, docx()),
        (Format::Odt, odt()),
    ];
    for (format, bytes) in samples {
        for len in (0..bytes.len()).step_by(5) {
            let _ = convert_bytes(format, "damaged", &bytes[..len]);
        }
        let step = if matches!(format, Format::Docx | Format::Odt) { 13 } else { 1 };
        for at in (0..bytes.len()).step_by(step) {
            for value in [b'<', b'}', b'\\', 0xFF] {
                let mut damaged = bytes.clone();
                damaged[at] = value;
                let _ = convert_bytes(format, "damaged", &damaged);
            }
        }
    }
}
