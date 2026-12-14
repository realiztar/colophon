//! Opens small EPUBs built in memory to cover cases the public-domain corpus
//! doesn't: obfuscated fonts, DRM, unusual package layouts.

use std::io::{Cursor, Write};

use colophon_epub::{Book, Error, FigureKind};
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

/// A long book: `chapters` chapters of about 1000 words; every fourth one has
/// a captioned figure, a table and a displayed equation, and every chapter ends
/// with the same ornament.
fn long_book(chapters: usize) -> Vec<u8> {
    const WORDS: &[&str] = &[
        "en",
        "un",
        "lugar",
        "de",
        "la",
        "Mancha",
        "cuyo",
        "nombre",
        "no",
        "quiero",
        "acordarme",
        "hidalgo",
        "lanza",
        "astillero",
        "adarga",
        "antigua",
        "rocín",
        "flaco",
        "galgo",
        "corredor",
    ];
    let mut manifest = String::from(
        r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="css" href="style.css" media-type="text/css"/>"#,
    );
    let mut spine = String::new();
    let mut toc = String::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for c in 0..chapters {
        manifest.push_str(&format!(
            r#"<item id="c{c}" href="Text/c{c}.xhtml" media-type="application/xhtml+xml" properties="mathml"/>"#
        ));
        spine.push_str(&format!(r#"<itemref idref="c{c}"/>"#));
        toc.push_str(&format!(r#"<li><a href="Text/c{c}.xhtml">Capítulo {c}</a></li>"#));
        let mut body = format!("<section id=\"ch{c}\"><h1>Capítulo {c}</h1>");
        for p in 0..20 {
            body.push_str(&format!("<p id=\"c{c}p{p}\">"));
            for w in 0..50 {
                body.push_str(WORDS[(c * 7 + p * 13 + w) % WORDS.len()]);
                body.push(' ');
            }
            body.push_str("</p>\n");
            if c % 4 == 0 && p == 10 {
                body.push_str(&format!(
                    r#"<figure id="f{c}"><img src="../Images/i{c}.png" alt="Lámina {c}"/><figcaption>Lámina {c}. El hidalgo</figcaption></figure>
<table><caption>Tabla {c}</caption><tr><th>a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table>
<math xmlns="http://www.w3.org/1998/Math/MathML" display="block" alttext="x^{c}"><mi>x</mi></math>"#
                ));
            }
        }
        body.push_str(r#"<p class="center"><img src="../Images/ornament.png" alt=""/></p></section>"#);
        let chapter = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="es"><head><title>{c}</title><link rel="stylesheet" href="../style.css"/></head>
<body>{body}</body></html>"#
        );
        files.push((format!("OEBPS/Text/c{c}.xhtml"), chapter.into_bytes()));
    }
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">{UID}</dc:identifier><dc:title>Largo</dc:title><dc:language>es</dc:language>
  </metadata>
  <manifest>{manifest}</manifest>
  <spine>{spine}</spine>
</package>"#
    );
    let nav = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Índice</title></head>
<body><nav epub:type="toc"><ol>{toc}</ol></nav></body></html>"#
    );
    files.push(("OEBPS/content.opf".into(), opf.into_bytes()));
    files.push(("OEBPS/nav.xhtml".into(), nav.into_bytes()));
    files.push(("OEBPS/style.css".into(), b"p { text-indent: 1em } .center { text-align: center }".to_vec()));
    let files: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
    let mut all = vec![("META-INF/container.xml", CONTAINER.as_bytes().to_vec())];
    all.extend(files);
    build(&all)
}

fn check_long_book(book: &Book, chapters: usize) {
    let illustrated = chapters.div_ceil(4);
    let features = book.features();
    assert!(features.has_mathml && !features.has_svg && !features.fixed_layout);
    assert_eq!(features.languages, ["es"]);
    let figures = book.figures();
    assert_eq!(figures.len(), 3 * illustrated, "figure, table and equation; the ornament is left out");
    assert_eq!(book.figures_of(FigureKind::Figure).len(), illustrated);
    assert_eq!(figures[0].label, "Lámina 0. El hidalgo");
    assert_eq!(figures[0].id.as_deref(), Some("f0"));
}

#[test]
fn indexes_a_long_book() {
    let book = Book::from_bytes(long_book(24)).unwrap();
    check_long_book(&book, 24);
}

/// `cargo test --release -p colophon-epub --test fixtures -- --ignored --nocapture`
#[test]
#[ignore = "timing; run in release"]
fn measures_figures_and_features_on_a_1000_page_book() {
    use std::time::Instant;
    let bytes = long_book(300);
    let (size, start) = (bytes.len(), Instant::now());
    let book = Book::from_bytes(bytes).unwrap();
    let open = start.elapsed();
    let words: usize = book.text_stats().iter().map(|s| s.words).sum();
    let xhtml: usize = (0..book.spine().len()).map(|i| book.document(i).unwrap().len()).sum();
    let start = Instant::now();
    let features = book.features();
    let features_time = start.elapsed();
    let start = Instant::now();
    let figures = book.figures();
    let figures_time = start.elapsed();
    let start = Instant::now();
    let tables = book.figures_of(FigureKind::Table);
    let cached = start.elapsed();
    println!(
        "{} chapters, {words} words (~{} pages), {xhtml} bytes of XHTML, {size} zipped: open {open:.1?}, features {features_time:.1?}, \
         figures {figures_time:.1?} ({} found), figures_of(Table) cached {cached:.1?} ({} tables); {features:?}",
        book.spine().len(),
        words / 300,
        figures.len(),
        tables.len(),
    );
    check_long_book(&book, 300);
}
