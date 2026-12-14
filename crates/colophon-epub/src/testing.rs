//! Small EPUBs built in memory for the unit tests.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;

const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

/// A package document (`OEBPS/content.opf`): extra `<metadata>` children, the
/// `<manifest>` items, and the `<spine>` with whatever follows it (a `<guide>`).
pub(crate) fn package(version: &str, metadata: &str, manifest: &str, spine: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="{version}" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:identifier id="uid">urn:uuid:0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9</dc:identifier>
    <dc:title>Test</dc:title>
    <dc:language>en</dc:language>
    {metadata}
  </metadata>
  <manifest>{manifest}</manifest>
  {spine}
</package>"#
    )
}

/// An XHTML content document with `body` inside `<body>`.
pub(crate) fn xhtml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>T</title></head>
<body>{body}</body></html>"#
    )
}

/// An EPUB container: the mimetype, `META-INF/container.xml` and `files`.
pub(crate) fn epub(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/epub+zip").unwrap();
    zip.start_file("META-INF/container.xml", SimpleFileOptions::default()).unwrap();
    zip.write_all(CONTAINER.as_bytes()).unwrap();
    for (name, data) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
