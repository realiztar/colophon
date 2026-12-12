//! Opens small EPUBs built in memory to cover cases the public-domain corpus
//! doesn't: obfuscated fonts, DRM, unusual package layouts.

use std::io::{Cursor, Write};

use colophon_epub::{Book, Error};
use sha1::{Digest, Sha1};
use zip::write::SimpleFileOptions;

const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

const UID: &str = "urn:uuid:12345678-90ab-cdef-1234-567890abcdef";

fn opf(extra_package_children: &str) -> String {
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">{UID}</dc:identifier>
    <dc:title>Prueba</dc:title>
    <dc:language>es-AR</dc:language>
    <dc:creator id="a1">Autora de Prueba</dc:creator>
    <meta refines="#a1" property="role" scheme="marc:relators">aut</meta>
    <meta property="dcterms:modified">2026-12-12T00:00:00Z</meta>
  </metadata>
  {extra_package_children}
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="Text/capítulo%201.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="Text/c2.xhtml" media-type="application/xhtml+xml"/>
    <item id="font" href="Fonts/serif.otf" media-type="font/otf"/>
  </manifest>
  <spine>
    <itemref idref="c1" id="c1ref"/>
    <itemref idref="c2" id="c2ref" linear="no"/>
  </spine>
</package>"##
    )
}

const NAV: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Índice</title></head>
<body><nav epub:type="toc"><ol>
  <li><a href="Text/cap%C3%ADtulo%201.xhtml">Capítulo   1</a>
    <ol><li><a href="Text/cap%C3%ADtulo%201.xhtml#s2">Sección 2</a></li></ol></li>
  <li><a href="Text/c2.xhtml">Notas</a></li>
</ol></nav></body></html>"#;

const CHAPTER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>1</title></head>
<body><h1>Capítulo 1</h1><p id="s2">¿Qué&nbsp;tal? ¡Ñandú!</p></body></html>"#;

/// A fake font: what matters is that its first bytes come back intact.
fn font() -> Vec<u8> {
    (0..2048u32).map(|i| (i * 7 % 256) as u8).collect()
}

fn idpf_obfuscate(mut data: Vec<u8>) -> Vec<u8> {
    let key: [u8; 20] = Sha1::digest(UID.as_bytes()).into();
    for (i, b) in data.iter_mut().take(1040).enumerate() {
        *b ^= key[i % 20];
    }
    data
}

fn encryption_xml(algorithm: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  <enc:EncryptedData>
    <enc:EncryptionMethod Algorithm="{algorithm}"/>
    <enc:CipherData><enc:CipherReference URI="OEBPS/Fonts/serif.otf"/></enc:CipherData>
  </enc:EncryptedData>
</encryption>"#
    )
}

fn build(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/epub+zip").unwrap();
    for (name, data) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn base_files(opf: String) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("META-INF/container.xml", CONTAINER.into()),
        ("OEBPS/content.opf", opf.into_bytes()),
        ("OEBPS/nav.xhtml", NAV.into()),
        ("OEBPS/Text/capítulo 1.xhtml", CHAPTER.into()),
        ("OEBPS/Text/c2.xhtml", CHAPTER.into()),
    ]
}

#[test]
fn reads_metadata_spine_and_toc() {
    let mut files = base_files(opf(""));
    files.push(("OEBPS/Fonts/serif.otf", font()));
    let book = Book::from_bytes(build(&files)).unwrap();

    let meta = book.metadata();
    assert_eq!(meta.title.as_deref(), Some("Prueba"));
    assert_eq!(meta.languages, ["es-AR"]);
    assert_eq!(book.language().as_deref(), Some("es"));
    assert!(meta.creators[0].is_author());

    let spine = book.spine();
    assert_eq!(spine.len(), 2);
    assert_eq!(spine[0].path, "/OEBPS/Text/capítulo 1.xhtml");
    assert!(!spine[1].linear);

    let toc = book.toc();
    assert_eq!(toc.len(), 2);
    assert_eq!(toc[0].label, "Capítulo 1");
    assert_eq!(toc[0].spine_index, Some(0));
    assert_eq!(toc[0].children[0].fragment.as_deref(), Some("s2"));
    assert_eq!(toc[1].spine_index, Some(1));

    assert_eq!(book.text(0).unwrap(), "Capítulo 1\n¿Qué\u{a0}tal? ¡Ñandú!");
    assert_eq!(book.resource("/OEBPS/Fonts/serif.otf").unwrap(), font());
}

#[test]
fn cfi_spine_step_follows_the_package_layout() {
    // EPUB 2 books may have a <guide> and, rarely, other children before <spine>.
    let package = opf("").replace("<spine>", "<bindings/><spine>");
    let book = Book::from_bytes(build(&base_files(package))).unwrap();
    let steps = book.cfi_spine_steps(1);
    let path = colophon_epub::cfi::CfiPath::new(vec![steps.clone()], None);
    assert_eq!(path.to_string(), "/8/4[c2ref]");
    assert_eq!(book.spine_index_for_cfi(&steps), Some(1));
}

#[test]
fn deobfuscates_idpf_fonts() {
    let mut files = base_files(opf(""));
    files.push(("OEBPS/Fonts/serif.otf", idpf_obfuscate(font())));
    files
        .push(("META-INF/encryption.xml", encryption_xml("http://www.idpf.org/2008/embedding").into_bytes()));
    let book = Book::from_bytes(build(&files)).unwrap();
    assert_eq!(book.resource("/OEBPS/Fonts/serif.otf").unwrap(), font());
}

#[test]
fn refuses_drm_protected_books() {
    for (marker, scheme) in [("META-INF/rights.xml", "Adobe ADEPT"), ("META-INF/license.lcpl", "Readium LCP")]
    {
        let mut files = base_files(opf(""));
        files.push(("OEBPS/Fonts/serif.otf", font()));
        files.push((
            "META-INF/encryption.xml",
            encryption_xml("http://www.w3.org/2001/04/xmlenc#aes128-cbc").into_bytes(),
        ));
        files.push((marker, b"<license/>".to_vec()));
        match Book::from_bytes(build(&files)) {
            Err(Error::DrmProtected { scheme: found }) => assert_eq!(found, scheme),
            other => panic!("expected DRM error, got {other:?}"),
        }
    }
}
