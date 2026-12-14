//! The fixtures and DjVuLibre's renders of them come from
//! tests/fixtures/make.sh; see there for what each page holds.

use std::path::{Path, PathBuf};

use colophon_djvu::{Djvu, Error, Info, OutlineItem, Rect, RenderOptions, RgbaImage, SearchOptions, Size};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn book() -> Djvu {
    Djvu::open(fixture("book.djvu")).unwrap()
}

/// How far a render is from DjVuLibre's: the mean difference of the color
/// channels, and the share of channels off by more than 48.
fn difference(image: &RgbaImage, reference: &str) -> (f64, f64) {
    let reference = image::open(fixture(reference)).unwrap().to_rgb8();
    assert_eq!(image.dimensions(), reference.dimensions(), "{reference:?}");
    let (mut sum, mut far, mut n) = (0u64, 0u64, 0u64);
    for (p, q) in image.pixels().zip(reference.pixels()) {
        for c in 0..3 {
            let d = (i32::from(p[c]) - i32::from(q[c])).unsigned_abs();
            sum += u64::from(d);
            far += u64::from(d > 48);
            n += 1;
        }
    }
    (sum as f64 / n as f64, far as f64 / n as f64)
}

fn rgb(image: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let p = image.get_pixel(x, y).0;
    [p[0], p[1], p[2]]
}

fn near(color: [u8; 3], expected: [u8; 3], tolerance: u8) -> bool {
    color.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= tolerance)
}

#[test]
fn djvu_is_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<Djvu>();
}

#[test]
fn page_count_sizes_and_resolution() {
    let book = book();
    assert_eq!(book.page_count(), 4);
    for page in 0..4 {
        assert_eq!(book.page_size(page).unwrap(), (600.0, 800.0));
        assert_eq!(book.page_dpi(page).unwrap(), 300);
    }
    assert!(matches!(book.page_size(4), Err(Error::PageOutOfRange { index: 4, count: 4 })));
    // Turned a quarter, the page is wider than tall.
    let rotated = Djvu::open(fixture("rotated.djvu")).unwrap();
    assert_eq!(rotated.page_size(0).unwrap(), (800.0, 600.0));
}

#[test]
fn metadata() {
    let info = book().metadata();
    assert_eq!(
        info,
        Info {
            title: Some("A Tiny DjVu Book".into()),
            author: Some("Colophon Tests".into()),
            ..Info::default()
        }
    );
    // A page alone says nothing.
    assert_eq!(Djvu::open(fixture("rotated.djvu")).unwrap().metadata(), Info::default());
}

#[test]
fn renders_like_djvulibre() {
    let book = book();
    // Every page at a quarter of its size: the color and gray wavelet
    // pictures differ a little at sharp edges; pages with text (a JB2 mask)
    // match.
    for (page, mean) in [(0, 4.0), (1, 0.5), (2, 0.5), (3, 2.0)] {
        let image = book.render(page, &RenderOptions::fit(150, 200)).unwrap();
        let (diff, far) = difference(&image, &format!("ref-book-{}.png", page + 1));
        assert!(diff < mean && far < 0.002, "page {}: {diff} {far}", page + 1);
    }
    // At full size, the bilevel and the compound pages are the same.
    for page in [1, 2] {
        let image = book.render(page, &RenderOptions::scale(1.0)).unwrap();
        let (diff, far) = difference(&image, &format!("ref-book-{}-full.png", page + 1));
        assert!(diff < 0.01 && far == 0.0, "page {}: {diff} {far}", page + 1);
    }
    // A page turned a quarter is drawn turned.
    let rotated = Djvu::open(fixture("rotated.djvu")).unwrap();
    let image = rotated.render(0, &RenderOptions::fit(200, 200)).unwrap();
    assert_eq!(image.dimensions(), (200, 150));
    let (diff, far) = difference(&image, "ref-rotated.png");
    assert!(diff < 0.5 && far == 0.0, "{diff} {far}");
}

#[test]
fn renders_known_colors() {
    let book = book();
    let full = RenderOptions::scale(1.0);
    let color = book.render(0, &full).unwrap();
    assert!(near(rgb(&color, 200, 175), [200, 40, 40], 24), "{:?}", rgb(&color, 200, 175));
    assert!(near(rgb(&color, 400, 500), [40, 160, 60], 24), "{:?}", rgb(&color, 400, 500));
    assert!(near(rgb(&color, 150, 600), [40, 60, 200], 24), "{:?}", rgb(&color, 150, 600));
    let bilevel = book.render(1, &full).unwrap();
    assert_eq!(rgb(&bilevel, 100, 120), [0, 0, 0]);
    assert_eq!(rgb(&bilevel, 100, 160), [255, 255, 255]);
    // The mask in the foreground's dark red, over the pale green background.
    let compound = book.render(2, &full).unwrap();
    assert!(near(rgb(&compound, 90, 140), [150, 20, 20], 24), "{:?}", rgb(&compound, 90, 140));
    assert!(near(rgb(&compound, 300, 500), [225, 240, 220], 12), "{:?}", rgb(&compound, 300, 500));
    let gray = book.render(3, &full).unwrap();
    assert!(near(rgb(&gray, 300, 400), [40, 40, 40], 12), "{:?}", rgb(&gray, 300, 400));
    assert!(near(rgb(&gray, 50, 50), [224, 224, 224], 12), "{:?}", rgb(&gray, 50, 50));
}

#[test]
fn render_sizes() {
    let book = book();
    let size = |options: RenderOptions| book.render(1, &options).unwrap().dimensions();
    assert_eq!(size(RenderOptions::fit(300, 300)), (225, 300));
    assert_eq!(size(RenderOptions::width(120)), (120, 160));
    assert_eq!(size(RenderOptions { size: Size::Scale(2.0) }), (1200, 1600));
    let geo = book.render_geometry(1, &RenderOptions::fit(300, 300)).unwrap();
    assert_eq!((geo.width, geo.height, geo.scale), (225, 300, 0.375));
}

#[test]
fn small_text_is_smooth() {
    // Shown small, a bar's edges fall inside pixels: they come out gray,
    // shaded by how much of each pixel the bar covers, not black or white.
    let image = book().render(1, &RenderOptions::fit(130, 174)).unwrap();
    let grays = image.pixels().filter(|p| p[0] > 40 && p[0] < 215).count();
    assert!(grays > 20, "{grays} gray pixels");
    // Inside a bar it is black.
    assert_eq!(rgb(&image, 30, 26), [0, 0, 0]);
}

#[test]
fn text_lines_words_and_characters() {
    let book = book();
    assert!(book.has_text());
    assert!(book.text(0).unwrap().is_empty());
    let runs = book.text(1).unwrap();
    let lines: Vec<_> = runs.iter().map(|r| (r.text.as_str(), r.line)).collect();
    assert_eq!(
        lines,
        [("Colophon reads DjVu", 0), ("hidden text layers,", 1), ("exam-", 2), ("ple search", 3)]
    );
    let first = &runs[0];
    assert_eq!(first.chars.len(), first.text.chars().count());
    assert_eq!(first.rect, Rect::new(60.0, 100.0, 480.0, 40.0));
    // Words without character zones share out their box; the space fills
    // the gap between words.
    assert_eq!(first.chars[0], Rect::new(60.0, 100.0, 20.0, 40.0));
    assert_eq!(first.chars[8], Rect::new(220.0, 100.0, 30.0, 40.0));
    assert_eq!(first.char_at(255.0, 120.0), Some(9));
    assert_eq!(book.page_text(1).unwrap(), "Colophon reads DjVu\nhidden text layers,\nexam-\nple search");

    // Character zones keep their own boxes; text need not be ASCII.
    let runs = book.text(2).unwrap();
    assert_eq!(runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["Ink on paper", "Niño"]);
    assert_eq!(runs[0].chars[1], Rect::new(105.0, 120.0, 30.0, 50.0));
    assert_eq!(runs[0].range_rect(4..6), Some(Rect::new(200.0, 120.0, 60.0, 50.0)));
    assert_eq!(runs[1].chars[2], Rect::new(140.0, 220.0, 30.0, 40.0));
}

#[test]
fn text_turns_with_the_page() {
    // The page is turned a quarter counterclockwise: its first line runs
    // up the left side.
    let rotated = Djvu::open(fixture("rotated.djvu")).unwrap();
    let runs = rotated.text(0).unwrap();
    assert_eq!(runs[0].text, "Colophon reads DjVu");
    assert_eq!(runs[0].rect, Rect::new(100.0, 60.0, 40.0, 480.0));
    assert_eq!(runs[0].chars[0], Rect::new(100.0, 520.0, 40.0, 20.0));
    // And that is where it is drawn.
    let image = rotated.render(0, &RenderOptions::scale(1.0)).unwrap();
    assert_eq!(rgb(&image, 120, 530), [0, 0, 0]);
    assert_eq!(rgb(&image, 120, 50), [255, 255, 255]);
}

#[test]
fn selects_text_between_two_points() {
    let book = book();
    let selection = book.select(1, (70.0, 120.0), (280.0, 200.0)).unwrap();
    assert_eq!(selection.text, "Colophon reads DjVu\nhidden text");
    assert_eq!(selection.rects, [Rect::new(60.0, 100.0, 480.0, 40.0), Rect::new(60.0, 180.0, 230.0, 40.0)]);
    assert_eq!(book.select(0, (0.0, 0.0), (600.0, 800.0)).unwrap().text, "");
}

#[test]
fn search_with_boxes() {
    let book = book();
    let any = SearchOptions::default();
    let hits = book.search("djvu", &any);
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].page, hits[0].matched.as_str()), (1, "DjVu"));
    assert_eq!(hits[0].rects, [Rect::new(360.0, 100.0, 180.0, 40.0)]);
    assert_eq!(hits[0].before, "Colophon reads ");

    // Across words, and across a hyphenated line break.
    let hits = book.search("hidden text", &any);
    assert_eq!(hits[0].rects, [Rect::new(60.0, 180.0, 230.0, 40.0)]);
    let hits = book.search("example", &any);
    assert_eq!((hits.len(), hits[0].matched.as_str(), hits[0].rects.len()), (1, "example", 2));

    let hits = book.search("niño", &any);
    assert_eq!((hits[0].page, hits[0].rects[0]), (2, Rect::new(80.0, 220.0, 120.0, 40.0)));
    assert!(book.search("ink", &SearchOptions { whole_word: true, ..any }).len() == 1);
    assert!(book.search("DJVU", &SearchOptions { match_case: true, ..any }).is_empty());
    assert!(book.search("nowhere", &any).is_empty());
    let page = book.search_page(2, "paper", &any).unwrap();
    assert_eq!(page[0].rects, [Rect::new(290.0, 120.0, 146.0, 50.0)]);
}

#[test]
fn outline() {
    let item = |title: &str, page, level| OutlineItem { title: title.into(), page, level };
    let expected = [
        item("Colors", Some(0), 0),
        item("Words", Some(1), 0),
        // Named by the page's file.
        item("Ink on paper", Some(2), 1),
        item("Gray", Some(3), 1),
        // A web link goes nowhere in the book.
        item("Elsewhere", None, 0),
    ];
    assert_eq!(book().outline(), expected);
    assert!(Djvu::open(fixture("rotated.djvu")).unwrap().outline().is_empty());
}

#[test]
fn indirect_documents() {
    let index = fixture("indirect/index.djvu");
    let indirect = Djvu::open(&index).unwrap();
    let book = book();
    assert_eq!(indirect.page_count(), 4);
    assert_eq!(indirect.metadata(), book.metadata());
    assert_eq!(indirect.outline(), book.outline());
    assert_eq!(indirect.text(2).unwrap(), book.text(2).unwrap());
    let options = RenderOptions::fit(150, 200);
    assert_eq!(indirect.render(2, &options).unwrap(), book.render(2, &options).unwrap());

    // Its index alone has no pages.
    let bytes = std::fs::read(&index).unwrap();
    assert!(matches!(Djvu::from_bytes(&bytes), Err(Error::Indirect(_))));
    // Bundled, it opens on its own.
    let bundled = colophon_djvu::bundle(&index).unwrap();
    let bundled = Djvu::from_bytes(&bundled).unwrap();
    assert_eq!(bundled.page_count(), 4);
    assert_eq!(bundled.outline(), book.outline());
    assert_eq!(bundled.render(0, &options).unwrap(), book.render(0, &options).unwrap());
    // Any other DjVu is bundled as it is.
    assert_eq!(
        colophon_djvu::bundle(fixture("book.djvu")).unwrap(),
        std::fs::read(fixture("book.djvu")).unwrap()
    );

    // Its page files, beside it.
    let pages: Vec<_> = (1..=4).map(|n| fixture(&format!("indirect/p{n}.djvu"))).collect();
    assert_eq!(colophon_djvu::indirect_pages(&index).unwrap(), pages);
    assert!(colophon_djvu::indirect_pages(fixture("book.djvu")).unwrap().is_empty());
    assert!(colophon_djvu::indirect_pages(&pages[0]).unwrap().is_empty());
}

#[test]
fn a_page_alone() {
    // A page of the indirect document, opened by itself: no text.
    let page = Djvu::open(fixture("indirect/p1.djvu")).unwrap();
    assert_eq!((page.page_count(), page.has_text()), (1, false));
    assert_eq!(page.render(0, &RenderOptions::fit(150, 200)).unwrap().dimensions(), (150, 200));
}

#[test]
fn errors() {
    assert!(matches!(Djvu::from_bytes(b"not a djvu file at all"), Err(Error::Invalid(_))));
    assert!(matches!(Djvu::open(fixture("missing.djvu")), Err(Error::Io(_))));
    assert!(matches!(book().render(9, &RenderOptions::fit(10, 10)), Err(Error::PageOutOfRange { .. })));
    assert!(matches!(book().text(9), Err(Error::PageOutOfRange { .. })));
}
