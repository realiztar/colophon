mod support;

use colophon_pdf::{Error, LinkTarget, Pdf, Rect, RenderOptions, RgbaImage, SearchOptions, Size, TextRun};
use support::{Builder, Encryption, simple_doc, simple_pdf, utf16};

const HELLO: &str = "BT /F1 12 Tf 72 700 Td (Hello World) Tj ET";

fn near(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

fn dark(image: &RgbaImage, x: u32, y: u32) -> bool {
    let p = image.get_pixel(x, y);
    p[0] < 100 && p[1] < 100 && p[2] < 100
}

fn ink_in(image: &RgbaImage, area: Rect) -> usize {
    let mut n = 0;
    for y in area.y as u32..area.bottom() as u32 {
        for x in area.x as u32..area.right() as u32 {
            if image.get_pixel(x, y).0[..3].iter().any(|&c| c < 160) {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn pdf_is_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<Pdf>();
}

#[test]
fn page_count_and_sizes() {
    let mut b = Builder::new();
    let catalog = b.reserve();
    let pages = b.reserve();
    let content = b.add_stream("<< >>", b"");
    let letter = b.add(&format!("<< /Type /Page /Parent {pages} 0 R /Contents {content} 0 R >>"));
    let a4 = b.add(&format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 595 842] >>"));
    let rotated = b.add(&format!("<< /Type /Page /Parent {pages} 0 R /Rotate 90 >>"));
    let cropped =
        b.add(&format!("<< /Type /Page /Parent {pages} 0 R /CropBox [50 50 550 750] /Rotate -90 >>"));
    b.set(
        pages,
        &format!(
            "<< /Type /Pages /Kids [{letter} 0 R {a4} 0 R {rotated} 0 R {cropped} 0 R] /Count 4 \
             /MediaBox [0 0 612 792] >>"
        ),
    );
    b.set(catalog, &format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let pdf = Pdf::from_bytes(b.finish(&format!("/Root {catalog} 0 R"))).unwrap();

    assert_eq!(pdf.page_count(), 4);
    assert_eq!(pdf.page_size(0).unwrap(), (612.0, 792.0));
    assert_eq!(pdf.page_size(1).unwrap(), (595.0, 842.0));
    assert_eq!(pdf.page_size(2).unwrap(), (792.0, 612.0));
    assert_eq!(pdf.page_size(3).unwrap(), (700.0, 500.0));
    assert!(matches!(pdf.page_size(4), Err(Error::PageOutOfRange { index: 4, count: 4 })));
}

#[test]
fn not_a_pdf() {
    assert!(matches!(Pdf::from_bytes(b"hello, I am not a PDF".to_vec()), Err(Error::Invalid(_))));
    assert!(matches!(Pdf::open("/nonexistent/file.pdf"), Err(Error::Io(_))));
}

#[test]
fn renders_shapes_and_text_where_drawn() {
    // A black box (x 100..300, y 92..192 from the top) and a line of text.
    let content = format!("0 0 0 rg 100 600 200 100 re f {HELLO}");
    let pdf = Pdf::from_bytes(simple_pdf(&[&content])).unwrap();

    let image = pdf.render(0, &RenderOptions::default()).unwrap();
    assert_eq!(image.dimensions(), (612, 792));
    assert!(dark(&image, 200, 142));
    assert!(!dark(&image, 50, 50) && !dark(&image, 400, 400));
    // Text baseline at y 92, x from 72: the glyphs sit just above it.
    assert!(ink_in(&image, Rect::new(72.0, 82.0, 60.0, 10.0)) > 50);
    assert_eq!(ink_in(&image, Rect::new(72.0, 300.0, 300.0, 300.0)), 0);

    // Twice the size, fitted to a box, on a sepia background.
    let options = RenderOptions { background: [240, 230, 210], ..RenderOptions::fit(1224, 3000) };
    let image = pdf.render(0, &options).unwrap();
    assert_eq!(image.dimensions(), (1224, 1584));
    assert!(dark(&image, 400, 284));
    assert_eq!(image.get_pixel(10, 1500).0, [240, 230, 210, 255]);
}

#[test]
fn renders_rotated_pages() {
    // A box at the bottom left of the unrotated page.
    let mut b = Builder::new();
    let catalog = b.reserve();
    let pages = b.reserve();
    let content = b.add_stream("<< >>", b"0 0 0 rg 0 0 100 100 re f");
    let page = b.add(&format!(
        "<< /Type /Page /Parent {pages} 0 R /Contents {content} 0 R /MediaBox [0 0 612 792] /Rotate 90 >>"
    ));
    b.set(pages, &format!("<< /Type /Pages /Kids [{page} 0 R] /Count 1 >>"));
    b.set(catalog, &format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let pdf = Pdf::from_bytes(b.finish(&format!("/Root {catalog} 0 R"))).unwrap();

    // Turned a quarter clockwise, the bottom left corner is the top left.
    let image = pdf.render(0, &RenderOptions::default()).unwrap();
    assert_eq!(image.dimensions(), (792, 612));
    assert!(dark(&image, 50, 50));
    assert!(!dark(&image, 742, 50) && !dark(&image, 50, 562));

    // Another quarter turn on top: the top right.
    let options = RenderOptions { rotation: 90, ..RenderOptions::default() };
    let (image, geo) = pdf.render_with_geometry(0, &options).unwrap();
    assert_eq!(image.dimensions(), (612, 792));
    assert!(dark(&image, 562, 50));
    assert!(!dark(&image, 50, 50));
    // Geometry maps page points to those pixels and back.
    let mapped = geo.page_to_pixels(&Rect::new(0.0, 0.0, 100.0, 100.0));
    assert_eq!(mapped, Rect::new(512.0, 0.0, 100.0, 100.0));
    let (x, y) = geo.pixels_to_page(562.0, 50.0);
    assert!(near(x, 50.0, 0.01) && near(y, 50.0, 0.01));
}

#[test]
fn renders_a_region() {
    let pdf = Pdf::from_bytes(simple_pdf(&["0 0 0 rg 100 600 200 100 re f"])).unwrap();
    let options =
        RenderOptions { region: Some(Rect::new(100.0, 92.0, 200.0, 100.0)), ..RenderOptions::width(400) };
    let image = pdf.render(0, &options).unwrap();
    assert_eq!(image.dimensions(), (400, 200));
    // All of it is the black box.
    assert!(dark(&image, 2, 2) && dark(&image, 397, 197) && dark(&image, 200, 100));
}

#[test]
fn text_runs_sit_where_drawn() {
    let pdf = Pdf::from_bytes(simple_pdf(&[HELLO])).unwrap();
    let runs = pdf.text(0).unwrap();
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    assert_eq!(run.text, "Hello World");
    assert_eq!(run.chars.len(), 11);
    assert!(near(run.font_size, 12.0, 0.01));
    // Helvetica "Hello World" is 62 pt wide at 12 pt; baseline at y 92.
    assert!(near(run.rect.x, 72.0, 0.5) && near(run.rect.right(), 134.0, 1.5), "{:?}", run.rect);
    assert!(near(run.rect.y, 92.0 - 9.6, 0.5) && near(run.rect.bottom(), 92.0 + 2.4, 0.5));
    // "W" starts after "Hello " (H e l l o space = 2556 units).
    let w = run.chars[6];
    assert!(near(w.x, 72.0 + 2.556 * 12.0, 0.5), "{w:?}");
    assert!(near(w.width, 0.944 * 12.0, 0.5));
    // Selecting part of the run.
    assert_eq!(run.char_at(w.x + 1.0, 90.0), Some(6));
    let world = run.range_rect(6..11).unwrap();
    assert!(near(world.right(), run.rect.right(), 0.01));
    assert_eq!(&run.text[run.byte_offset(6)..], "World");
}

#[test]
fn spaces_and_lines() {
    // Words placed one by one with no space glyphs, a second line, a
    // second column far right, and a hyphen at a line end.
    let content = "BT /F1 12 Tf 72 700 Td (Words) Tj 40 0 Td (placed) Tj 40 0 Td (apart) Tj ET \
                   BT /F1 12 Tf 400 700 Td (far) Tj ET \
                   BT /F1 12 Tf 72 686 Td (second line) Tj ET \
                   BT /F2 10 Tf 72 600 Td (exam-) Tj 0 -12 Td (ple text) Tj ET";
    let pdf = Pdf::from_bytes(simple_pdf(&[content])).unwrap();
    let runs = pdf.text(0).unwrap();
    let summary: Vec<(&str, usize)> = runs.iter().map(|r| (r.text.as_str(), r.line)).collect();
    assert_eq!(
        summary,
        [("Words placed apart", 0), ("far", 0), ("second line", 1), ("exam-", 2), ("ple text", 3)]
    );
    assert_eq!(pdf.page_text(0).unwrap(), "Words placed apart far\nsecond line\nexam-\nple text");
    // The added space spans the gap between the words.
    let run: &TextRun = &runs[0];
    let space = run.chars[5];
    assert!(space.x >= run.chars[4].right() - 0.01 && space.right() <= run.chars[6].x + 0.01);
}

#[test]
fn search_with_case_and_whole_words() {
    let pdf = Pdf::from_bytes(simple_pdf(&[
        HELLO,
        "BT /F1 12 Tf 72 700 Td (The cat sat on the Category.) Tj 0 -14 Td (An exam-) Tj 0 -14 Td (ple here.) Tj ET",
        "BT /F1 12 Tf 72 700 Td (No felines, CAT aside.) Tj ET",
    ]))
    .unwrap();
    let any = SearchOptions::default();

    let hits = pdf.search("cat", &any);
    let found: Vec<(usize, &str)> = hits.iter().map(|h| (h.page, h.matched.as_str())).collect();
    assert_eq!(found, [(1, "cat"), (1, "Cat"), (2, "CAT")]);

    let hits = pdf.search("cat", &SearchOptions { whole_word: true, ..any });
    assert_eq!(hits.iter().map(|h| h.page).collect::<Vec<_>>(), [1, 2]);
    let hits = pdf.search("Cat", &SearchOptions { match_case: true, ..any });
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].before.as_str(), hits[0].after.as_str()),
        ("The cat sat on the ", "egory. An example here.")
    );

    // The box of "cat" in "The cat": after "The " (2001 units at 12 pt).
    let hit = &pdf.search("cat", &SearchOptions { whole_word: true, ..any })[0];
    assert_eq!(hit.rects.len(), 1);
    let r = hit.rects[0];
    assert!(near(r.x, 72.0 + 2.001 * 12.0, 0.5) && near(r.y, 82.4, 0.5), "{r:?}");

    // Hyphenated across lines: one hit, two boxes.
    let hits = pdf.search("example", &any);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].matched, "example");
    assert_eq!(hits[0].rects.len(), 2);

    assert!(pdf.search("dog", &any).is_empty());
    assert!(pdf.search("  ", &any).is_empty());
    assert_eq!(pdf.search_page(1, "the", &any).unwrap().len(), 2);
}

#[test]
fn outline_with_nested_items() {
    let (mut b, ids, catalog) = simple_doc(&[HELLO, HELLO, HELLO]);
    let root = b.reserve();
    let ch1 = b.reserve();
    let s11 = b.reserve();
    let s12 = b.reserve();
    let deep = b.reserve();
    let web = b.reserve();
    let (p0, p1, p2) = (ids[0], ids[1], ids[2]);
    b.set(root, &format!("<< /Type /Outlines /First {ch1} 0 R /Last {web} 0 R /Count 5 >>"));
    b.set(
        ch1,
        &format!(
            "<< /Title {} /Parent {root} 0 R /Next {web} 0 R /First {s11} 0 R /Last {s12} 0 R \
             /Dest [{p0} 0 R /XYZ 0 700 0] >>",
            utf16("Chapitre \u{E9}t\u{E9}")
        ),
    );
    b.set(
        s11,
        &format!("<< /Title (Section 1.1) /Parent {ch1} 0 R /Next {s12} 0 R /A << /S /GoTo /D [{p1} 0 R /Fit] >> >>"),
    );
    b.set(
        s12,
        &format!(
            "<< /Title (Section 1.2) /Parent {ch1} 0 R /Prev {s11} 0 R /First {deep} 0 R /Dest (sec12) >>"
        ),
    );
    b.set(deep, &format!("<< /Title (Deep) /Parent {s12} 0 R /Dest /deep >>"));
    b.set(web, &format!("<< /Title (Web) /Parent {root} 0 R /Prev {ch1} 0 R /A << /S /URI /URI (https://example.org) >> >>"));
    let names = b.add(&format!("<< /Kids [<< /Limits [(sec00) (sec99)] /Names [(sec11) [{p1} 0 R /Fit] (sec12) [{p2} 0 R /FitH 500]] >>] >>"));
    let catalog_body = format!(
        "<< /Type /Catalog /Pages 2 0 R /Outlines {root} 0 R /Names << /Dests {names} 0 R >> \
         /Dests << /deep [{p1} 0 R /XYZ null null null] >> >>"
    );
    b.set(catalog, &catalog_body);
    let pdf = Pdf::from_bytes(b.finish(&format!("/Root {catalog} 0 R"))).unwrap();

    let outline = pdf.outline();
    let summary: Vec<(&str, Option<usize>, usize)> =
        outline.iter().map(|i| (i.title.as_str(), i.page, i.level)).collect();
    assert_eq!(
        summary,
        [
            ("Chapitre \u{E9}t\u{E9}", Some(0), 0),
            ("Section 1.1", Some(1), 1),
            ("Section 1.2", Some(2), 1),
            ("Deep", Some(1), 2),
            ("Web", None, 0),
        ]
    );
    assert_eq!(outline[0].top, Some(92.0));
    assert_eq!(outline[2].top, Some(292.0));
    assert_eq!(outline[1].top, None);
}

#[test]
fn links_and_metadata() {
    let (mut b, ids, catalog) = simple_doc(&[HELLO, HELLO, HELLO]);
    let annots = format!(
        "[<< /Type /Annot /Subtype /Link /Rect [72 690 134 710] /Dest [{} 0 R /XYZ 0 792 0] >> \
          << /Type /Annot /Subtype /Link /Rect [72 600 200 620] /A << /S /URI /URI (https://example.org/x) >> >> \
          << /Type /Annot /Subtype /Text /Rect [0 0 10 10] /Contents (note) >>]",
        ids[2]
    );
    let page = b.add_stream("<< >>", HELLO.as_bytes());
    let first = ids[0];
    b.set(
        first,
        &format!("<< /Type /Page /Parent 2 0 R /Contents {page} 0 R /Annots {annots} /Resources << /Font << /F1 3 0 R >> >> >>"),
    );
    let info = b.add(&format!(
        "<< /Title {} /Author (Ana \\(ed.\\)) /Subject (Tests) /Keywords (pdf, rust) /Producer (by hand) >>",
        utf16("\u{C9}t\u{E9} \u{2014} \u{1F4D6}")
    ));
    b.set(
        catalog,
        "<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [0 << /S /r >> 2 << /S /D /P (Ch-) /St 5 >>] >> >>",
    );
    let pdf = Pdf::from_bytes(b.finish(&format!("/Root {catalog} 0 R /Info {info} 0 R"))).unwrap();

    let links = pdf.links(0).unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].target, LinkTarget::Page { page: 2, top: Some(0.0) });
    assert_eq!(links[0].rect, Rect::new(72.0, 82.0, 62.0, 20.0));
    assert_eq!(links[1].target, LinkTarget::Uri("https://example.org/x".to_string()));
    assert!(pdf.links(1).unwrap().is_empty());

    let info = pdf.metadata();
    assert_eq!(info.title.as_deref(), Some("\u{C9}t\u{E9} \u{2014} \u{1F4D6}"));
    assert_eq!(info.author.as_deref(), Some("Ana (ed.)"));
    assert_eq!(info.subject.as_deref(), Some("Tests"));
    assert_eq!(info.keywords.as_deref(), Some("pdf, rust"));
    assert_eq!(info.producer.as_deref(), Some("by hand"));
    assert_eq!(info.creator, None);
    assert_eq!(info.page_labels, ["i", "ii", "Ch-5"]);
}

#[test]
fn empty_user_password_opens() {
    let (b, _, catalog) = simple_doc(&[HELLO]);
    let enc = Encryption { user: String::new(), owner: "owner secret".to_string() };
    let data = b.finish_encrypted(&format!("/Root {catalog} 0 R"), Some(&enc));
    let pdf = Pdf::from_bytes(data).unwrap();
    assert_eq!(pdf.page_text(0).unwrap(), "Hello World");
    let image = pdf.render(0, &RenderOptions::default()).unwrap();
    assert!(ink_in(&image, Rect::new(72.0, 82.0, 60.0, 10.0)) > 50);
}

#[test]
fn password_required_then_opens() {
    let (b, _, catalog) = simple_doc(&[HELLO]);
    let enc = Encryption { user: "letmein".to_string(), owner: "owner secret".to_string() };
    let data = b.finish_encrypted(&format!("/Root {catalog} 0 R"), Some(&enc));

    assert!(matches!(Pdf::from_bytes(data.clone()), Err(Error::PasswordRequired)));
    assert!(matches!(Pdf::from_bytes_with_password(data.clone(), "guess"), Err(Error::WrongPassword)));
    let pdf = Pdf::from_bytes_with_password(data.clone(), "letmein").unwrap();
    assert_eq!(pdf.page_text(0).unwrap(), "Hello World");
    // The owner password opens it too.
    let pdf = Pdf::from_bytes_with_password(data.clone(), "owner secret").unwrap();
    assert_eq!(pdf.page_count(), 1);

    let dir = std::env::temp_dir().join(format!("colophon-pdf-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("locked.pdf");
    std::fs::write(&path, &data).unwrap();
    assert!(matches!(Pdf::open(&path), Err(Error::PasswordRequired)));
    assert!(Pdf::open_with_password(&path, "letmein").is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn drm_is_refused() {
    for (filter, expect) in [("EBX_HANDLER", "ADEPT"), ("Adobe.APS", "LiveCycle"), ("FOPN_foweb", "FileOpen")]
    {
        let (mut b, _, catalog) = simple_doc(&[HELLO]);
        let encrypt = b.add(&format!("<< /Filter /{filter} /V 2 /Length 128 >>"));
        let data = b.finish(&format!("/Root {catalog} 0 R /Encrypt {encrypt} 0 R /ID [<00> <00>]"));
        match Pdf::from_bytes(data) {
            Err(Error::Unsupported(message)) => {
                assert!(message.contains("DRM") && message.contains(expect), "{message}")
            }
            other => panic!("{filter}: expected Unsupported, got {other:?}"),
        }
    }
    let lcp = b"PK\x03\x04....META-INF/license.lcpl....publication.pdf".to_vec();
    assert!(matches!(Pdf::from_bytes(lcp), Err(Error::Unsupported(m)) if m.contains("LCP")));
}

#[test]
fn content_bounds_crop_wide_margins() {
    // Content only in x 150..450, y 192..592 (from the top).
    let content = "0 0 0 rg 150 200 300 10 re f 150 590 10 10 re f 440 300 10 10 re f \
                   BT /F1 12 Tf 160 400 Td (Some text in the middle) Tj ET";
    let pdf = Pdf::from_bytes(simple_pdf(&[content, ""])).unwrap();
    let bounds = pdf.content_bounds(0).unwrap();
    let ok = near(bounds.x, 150.0, 8.0)
        && near(bounds.y, 192.0, 8.0)
        && near(bounds.right(), 450.0, 8.0)
        && near(bounds.bottom(), 592.0, 8.0);
    assert!(ok, "{bounds:?}");
    assert!(bounds.x < 150.0 && bounds.right() > 450.0, "never cuts into content: {bounds:?}");
    // A blank page keeps its full size.
    assert_eq!(pdf.content_bounds(1).unwrap(), Rect::new(0.0, 0.0, 612.0, 792.0));
}

#[test]
fn scanned_pages() {
    let mut b = Builder::new();
    let catalog = b.reserve();
    let pages = b.reserve();
    let font = b.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let scan = b.add_stream(
        "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8 >>",
        &[200, 40, 40, 200],
    );
    let resources = format!("<< /XObject << /Im1 {scan} 0 R >> /Font << /F1 {font} 0 R >> >>");
    let draw_scan = "q 612 0 0 792 0 0 cm /Im1 Do Q";
    // A page of recognized text, drawn invisibly over the scan.
    let mut ocr =
        "BT 3 Tr /F1 11 Tf 72 700 Td (An invisible OCR layer with plenty of words on it) Tj".to_string();
    for line in 1..40 {
        ocr.push_str(&format!(" 0 -14 Td (and more recognized text on the scanned page, line {line}) Tj"));
    }
    ocr.push_str(" ET");
    let mut kids = Vec::new();
    for content in [draw_scan.to_string(), format!("{draw_scan} {ocr}"), HELLO.to_string()] {
        let stream = b.add_stream("<< >>", content.as_bytes());
        kids.push(b.add(&format!(
            "<< /Type /Page /Parent {pages} 0 R /Contents {stream} 0 R /Resources {resources} >>"
        )));
    }
    let kids_list: String = kids.iter().map(|k| format!("{k} 0 R ")).collect();
    b.set(pages, &format!("<< /Type /Pages /Kids [{kids_list}] /Count 3 /MediaBox [0 0 612 792] >>"));
    b.set(catalog, &format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let pdf = Pdf::from_bytes(b.finish(&format!("/Root {catalog} 0 R"))).unwrap();

    assert!(pdf.is_scanned(0));
    // The OCR text is there to select and search, though not drawn.
    assert!(!pdf.is_scanned(1));
    assert_eq!(pdf.search("plenty of words", &SearchOptions::default()).len(), 1);
    assert!(!pdf.is_scanned(2));
    assert!(!pdf.is_scanned(9));
    // The scan renders: dark at the top right quarter (row 0 of the image is the top).
    let image = pdf.render(0, &RenderOptions { size: Size::Scale(0.5), ..RenderOptions::default() }).unwrap();
    assert!(image.get_pixel(230, 50)[0] < 100);
}

#[test]
fn renders_from_several_threads() {
    let pages: Vec<String> = (0..8).map(|i| format!("BT /F1 24 Tf 72 700 Td (Page {i}) Tj ET")).collect();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    let pdf = std::sync::Arc::new(Pdf::from_bytes(simple_pdf(&pages)).unwrap());
    let handles: Vec<_> = (0..4)
        .map(|t| {
            let pdf = pdf.clone();
            std::thread::spawn(move || {
                (0..8)
                    .filter(|p| p % 4 == t)
                    .map(|p| {
                        let image = pdf.render(p, &RenderOptions::scale(0.5)).unwrap();
                        (p, pdf.page_text(p).unwrap(), ink_in(&image, Rect::new(36.0, 34.0, 60.0, 14.0)))
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    for handle in handles {
        for (page, text, ink) in handle.join().unwrap() {
            assert_eq!(text, format!("Page {page}"));
            assert!(ink > 20);
        }
    }
}
