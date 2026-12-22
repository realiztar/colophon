//! The whole path: download the models, load them, read a picture of text.
//!
//! It goes on the network (about 12 MB the first time), so it is ignored by
//! default. Run it with
//!
//! ```text
//! cargo test -p colophon-ocr --test end_to_end -- --ignored --nocapture
//! ```
//!
//! The models are kept in `COLOPHON_OCR_MODELS` if set, else in `ocr-models`
//! under the target directory, so later runs only check them.

use std::path::PathBuf;

use colophon_ocr::{DOWNLOAD_SIZE, Ocr, Rect, RgbaImage, download_models, models_present};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ishmael.png");

fn models_dir() -> PathBuf {
    std::env::var_os("COLOPHON_OCR_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ocr-models"))
}

/// The models, downloaded if they aren't there yet.
fn ocr() -> Ocr {
    let dir = models_dir();
    download_models(&dir, |_| true).expect("download the models");
    Ocr::load(&dir).expect("load the models")
}

fn fixture() -> RgbaImage {
    image::open(FIXTURE).expect("read the fixture").into_rgba8()
}

fn inside_unit_square(r: &Rect) -> bool {
    r.x >= 0.0 && r.y >= 0.0 && r.right() <= 1.0 && r.bottom() <= 1.0 && !r.is_empty()
}

#[test]
#[ignore = "downloads the OCR models; run with --ignored"]
fn downloads_the_models_and_reads_a_picture_of_text() {
    let dir = models_dir();
    let mut last = None;
    download_models(&dir, |progress| {
        last = Some(progress);
        true
    })
    .expect("download the models");
    assert!(models_present(&dir));
    assert_eq!(last.map(|p| p.done), Some(DOWNLOAD_SIZE));

    let ocr = Ocr::load(&dir).expect("load the models");
    let image = fixture();
    let page = ocr.recognize(&image).expect("recognize");
    println!("{}", page.text());

    // Three lines of P052 (a Palatino clone), 30 px, set by ImageMagick.
    assert_eq!((page.width, page.height), image.dimensions());
    assert_eq!(page.lines.len(), 3, "{:#?}", page.lines);
    let text = page.text();
    for word in ["Ishmael.", "years", "precisely,", "money", "purse,", "thought", "sail", "about."] {
        assert!(text.contains(word), "{word:?} not in {text:?}");
    }
    assert!(page.lines[0].text.starts_with("Call me Ishmael."), "{:?}", page.lines[0].text);

    // Lines go down the page, words go right along their line.
    assert!(page.lines.windows(2).all(|l| l[0].rect.bottom() <= l[1].rect.y + 5.0));
    for line in &page.lines {
        assert!(line.words.windows(2).all(|w| w[0].rect.x < w[1].rect.x));
        assert!(inside_unit_square(&line.frac));
        for word in &line.words {
            assert!(inside_unit_square(&word.frac), "{word:?}");
            assert_eq!(&text[word.range.clone()], word.text);
            assert_eq!(word.chars.len(), word.text.chars().count());
        }
    }

    // "Ishmael." is the third word of the first line, which starts below
    // the 30 px margin; the next line starts about 40 px lower.
    let ishmael = &page.lines[0].words[2];
    assert_eq!(ishmael.text, "Ishmael.");
    assert!(ishmael.rect.x > 100.0 && ishmael.rect.right() < 300.0, "{ishmael:?}");
    assert!(ishmael.rect.y >= 20.0 && ishmael.rect.bottom() <= 70.0, "{ishmael:?}");
    assert!(ishmael.rect.height >= 15.0, "{ishmael:?}");
    let tapped = page.word_at(ishmael.rect.x + 10.0, ishmael.rect.y + ishmael.rect.height / 2.0);
    assert_eq!(tapped.map(|w| w.text.as_str()), Some("Ishmael."));
}

/// Four copies of the text side by side make an image too wide for one
/// pass of detection: it goes in two tiles, and the seam between them cuts
/// through the second copy's words. Each word must come out once.
#[test]
#[ignore = "downloads the OCR models; run with --ignored"]
fn wide_images_are_detected_in_tiles_without_losing_or_doubling_words() {
    let ocr = ocr();
    let text = fixture();
    let mut wide = RgbaImage::from_pixel(200 + 4 * text.width(), text.height(), image::Rgba([255; 4]));
    for i in 0..4 {
        image::imageops::overlay(&mut wide, &text, 200 + i * text.width() as i64, 0);
    }
    let page = ocr.recognize(&wide).expect("recognize");
    println!("{}", page.text());

    let count = |word: &str| page.words().filter(|w| w.text == word).count();
    for word in ["Ishmael.", "years", "precisely,", "money", "purse,", "thought", "sail", "about."] {
        assert_eq!(count(word), 4, "{word:?} in {:?}", page.text());
    }
    assert!((96..=104).contains(&page.words().count()), "{}", page.words().count());
    // Three lines a copy, and no stray piece of a line read twice.
    assert_eq!(page.lines.len(), 12, "{:?}", page.text());
}

#[cfg(not(target_os = "android"))]
#[test]
#[ignore = "needs COLOPHON_TESSERACT, Spanish language data and COLOPHON_SPANISH_FIXTURE"]
fn spanish_accents() {
    let engine = colophon_ocr::Tesseract::configured().unwrap();
    let picture = image::open(std::env::var_os("COLOPHON_SPANISH_FIXTURE").unwrap()).unwrap().into_rgba8();
    let page = engine.recognize(&picture).unwrap();
    assert!(page.text().contains("canción"), "{}", page.text());
    assert!(page.text().contains("niño"), "{}", page.text());
}
