//! Comics built in the test from generated images: archives, folders,
//! ComicInfo, decoding, auto-crop and panels.

use std::io::{Cursor, Write};
use std::path::Path;

use colophon_comic::{Comic, Direction, Error, Manga, PageKind, Rect, content_bounds, panels};
use image::{ImageFormat, Rgba, RgbaImage};
use zip::write::SimpleFileOptions;

const WHITE: [u8; 4] = [255, 255, 255, 255];
const INK: [u8; 4] = [20, 20, 60, 255];

/// A page of `w` x `h` with the given background and rectangles of ink.
fn draw(w: u32, h: u32, bg: [u8; 4], rects: &[Rect]) -> RgbaImage {
    let mut image = RgbaImage::from_pixel(w, h, Rgba(bg));
    for r in rects {
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                image.put_pixel(x, y, Rgba(INK));
            }
        }
    }
    image
}

fn encode(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    match format {
        ImageFormat::Jpeg => {
            image::DynamicImage::ImageRgba8(image.clone()).into_rgb8().write_to(&mut out, format)
        }
        _ => image.write_to(&mut out, format),
    }
    .unwrap();
    out.into_inner()
}

fn page(w: u32, h: u32, format: ImageFormat) -> Vec<u8> {
    encode(&draw(w, h, WHITE, &[Rect::new(w / 4, h / 4, w / 2, h / 2)]), format)
}

/// Files of a sample comic, in archive order (not reading order), with junk.
fn sample_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("10.jpg", page(300, 150, ImageFormat::Jpeg)),
        ("2.png", page(110, 150, ImageFormat::Png)),
        ("1.png", page(100, 150, ImageFormat::Png)),
        ("__MACOSX/._1.png", b"resource fork".to_vec()),
        (".DS_Store", b"junk".to_vec()),
        ("Thumbs.db", b"junk".to_vec()),
        ("Extra/20.webp", page(120, 150, ImageFormat::WebP)),
        ("notes.txt", b"not a page".to_vec()),
    ]
}

/// Names and sizes of [`sample_files`] in reading order.
const SAMPLE_ORDER: [(&str, (u32, u32)); 4] =
    [("1.png", (100, 150)), ("2.png", (110, 150)), ("10.jpg", (300, 150)), ("Extra/20.webp", (120, 150))];

fn write_zip(path: &Path, files: &[(&str, Vec<u8>)]) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

fn write_tar(path: &Path, files: &[(&str, Vec<u8>)]) {
    let mut tar = tar::Builder::new(std::fs::File::create(path).unwrap());
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, bytes.as_slice()).unwrap();
    }
    tar.finish().unwrap();
}

fn write_7z(path: &Path, files: &[(&str, Vec<u8>)], solid: bool) {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};
    let mut writer = ArchiveWriter::new(std::fs::File::create(path).unwrap()).unwrap();
    if solid {
        let entries = files.iter().map(|(name, _)| ArchiveEntry::new_file(name)).collect();
        let readers = files.iter().map(|(_, bytes)| SourceReader::new(bytes.as_slice())).collect();
        writer.push_archive_entries(entries, readers).unwrap();
    } else {
        for (name, bytes) in files {
            writer.push_archive_entry(ArchiveEntry::new_file(name), Some(bytes.as_slice())).unwrap();
        }
    }
    writer.finish().unwrap();
}

fn write_folder(dir: &Path, files: &[(&str, Vec<u8>)]) {
    for (name, bytes) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}

fn check_sample(comic: &Comic) {
    let files = sample_files();
    assert_eq!(comic.page_count(), SAMPLE_ORDER.len());
    for (i, (name, size)) in SAMPLE_ORDER.iter().enumerate() {
        assert_eq!(comic.page_name(i).unwrap(), *name);
        assert_eq!(comic.page_size(i).unwrap(), *size, "size of {name}");
        let stored = &files.iter().find(|(n, _)| n == name).unwrap().1;
        assert_eq!(&comic.page_bytes(i).unwrap(), stored, "bytes of {name}");
    }
    assert!(!comic.is_double(0).unwrap());
    assert!(comic.is_double(2).unwrap());
    assert!(matches!(comic.page_size(4), Err(Error::PageOutOfRange { index: 4, count: 4 })));
}

#[test]
fn cbz_pages_in_natural_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Some Series v03 c012.cbz");
    write_zip(&path, &sample_files());
    let comic = Comic::open(&path).unwrap();
    check_sample(&comic);
    // No ComicInfo: the file name fills the details.
    let info = comic.info();
    assert_eq!(info.series.as_deref(), Some("Some Series"));
    assert_eq!(info.volume, Some(3));
    assert_eq!(info.number.as_deref(), Some("12"));
    assert_eq!(info.reading_direction, Direction::Ltr);
    assert_eq!(comic.cover_index(), 0);
}

#[test]
fn cbt_pages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("comic.cbt");
    write_tar(&path, &sample_files());
    check_sample(&Comic::open(&path).unwrap());
}

#[test]
fn cb7_pages_plain_and_solid() {
    let dir = tempfile::tempdir().unwrap();
    for solid in [false, true] {
        let path = dir.path().join(format!("comic-{solid}.cb7"));
        write_7z(&path, &sample_files(), solid);
        let comic = Comic::open(&path).unwrap();
        check_sample(&comic);
        // Backwards too, which decodes a solid block again.
        for i in (0..comic.page_count()).rev() {
            assert!(!comic.page_bytes(i).unwrap().is_empty());
        }
    }
}

#[test]
fn folder_pages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Series - Vol. 2 #5");
    write_folder(&root, &sample_files());
    let comic = Comic::open(&root).unwrap();
    check_sample(&comic);
    assert_eq!(comic.info().series.as_deref(), Some("Series"));
    assert_eq!(comic.info().volume, Some(2));
    assert_eq!(comic.info().number.as_deref(), Some("5"));
}

#[test]
fn format_comes_from_content_not_extension() {
    let dir = tempfile::tempdir().unwrap();
    // A ZIP named .cbr, as found in the wild.
    let path = dir.path().join("mislabeled.cbr");
    write_zip(&path, &sample_files());
    check_sample(&Comic::open(&path).unwrap());
}

#[test]
fn comic_info_is_read() {
    let xml = r#"<?xml version="1.0"?>
<ComicInfo>
  <Series>Manga Example</Series>
  <Number>7</Number>
  <Year>2019</Year>
  <LanguageISO>ja</LanguageISO>
  <Manga>YesAndRightToLeft</Manga>
  <Pages>
    <Page Image="0" Type="Story" />
    <Page Image="1" Type="FrontCover" />
    <Page Image="3" DoublePage="true" />
  </Pages>
</ComicInfo>"#;
    let mut files = sample_files();
    files.push(("ComicInfo.xml", xml.as_bytes().to_vec()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Other Name 099.cbz");
    write_zip(&path, &files);
    let comic = Comic::open(&path).unwrap();
    assert_eq!(comic.page_count(), 4);
    let info = comic.info();
    assert_eq!(info.series.as_deref(), Some("Manga Example"));
    assert_eq!(info.number.as_deref(), Some("7"));
    assert_eq!(info.year, Some(2019));
    assert_eq!(info.language_iso.as_deref(), Some("ja"));
    assert_eq!(info.manga, Manga::YesAndRightToLeft);
    assert_eq!(info.reading_direction, Direction::Rtl);
    assert_eq!(info.pages[1].kind, PageKind::FrontCover);
    assert_eq!(comic.cover_index(), 1);
    // Page 3 is portrait but marked as a spread.
    assert!(comic.is_double(3).unwrap());
    assert_eq!(comic.cover(50, 50).unwrap().dimensions(), (37, 50));
}

#[test]
fn decode_scales_down_keeping_aspect() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.cbz");
    write_zip(&path, &sample_files());
    let comic = Comic::open(&path).unwrap();
    let full = comic.decode(2, 0, 0).unwrap();
    assert_eq!(full.dimensions(), (300, 150));
    let small = comic.decode(2, 100, 100).unwrap();
    assert_eq!(small.dimensions(), (100, 50));
    // Never scaled up.
    assert_eq!(comic.decode(0, 1000, 1000).unwrap().dimensions(), (100, 150));
    // The ink square stays in the middle.
    assert!(small.get_pixel(50, 25)[0] < 100);
    assert!(small.get_pixel(5, 5)[0] > 200);
    // A big reduction.
    let big = encode(&draw(2000, 3000, WHITE, &[Rect::new(500, 750, 1000, 1500)]), ImageFormat::Png);
    let image = colophon_comic::decode_image(&big, 200, 200).unwrap();
    assert_eq!(image.dimensions(), (133, 200));
    assert!(image.get_pixel(66, 100)[0] < 100);
}

#[test]
fn rejects_what_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let unknown = dir.path().join("x.pdf");
    std::fs::write(&unknown, b"%PDF-1.7").unwrap();
    assert!(matches!(Comic::open(&unknown), Err(Error::Unsupported(_))));

    let empty = dir.path().join("empty.cbz");
    write_zip(&empty, &[("readme.txt", b"no pages".to_vec())]);
    assert!(matches!(Comic::open(&empty), Err(Error::NoPages)));

    let broken = dir.path().join("broken.cbz");
    std::fs::write(&broken, b"PK\x03\x04 not really a zip").unwrap();
    assert!(Comic::open(&broken).is_err());

    let corrupt_page = dir.path().join("corrupt.cbz");
    write_zip(&corrupt_page, &[("1.jpg", b"\xFF\xD8\xFF garbage".to_vec())]);
    let comic = Comic::open(&corrupt_page).unwrap();
    assert!(matches!(comic.decode(0, 0, 0), Err(Error::Decode { index: 0, .. })));
}

#[test]
fn comic_is_shareable_between_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Comic>();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.cb7");
    write_7z(&path, &sample_files(), true);
    let comic = std::sync::Arc::new(Comic::open(&path).unwrap());
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let comic = comic.clone();
            std::thread::spawn(move || comic.decode(i, 64, 64).unwrap().dimensions())
        })
        .collect();
    for h in handles {
        let (w, h) = h.join().unwrap();
        assert!(w <= 64 && h <= 64);
    }
}

// Auto-crop and panels.

#[test]
fn crop_finds_the_content() {
    let content = Rect::new(40, 30, 200, 340);
    let mut image = draw(280, 400, WHITE, &[content]);
    // Specks and JPEG-like noise in the margin.
    image.put_pixel(10, 10, Rgba([0, 0, 0, 255]));
    image.put_pixel(270, 390, Rgba([235, 240, 230, 255]));
    assert_eq!(content_bounds(&image), content);
    // Through a lossy round trip as well.
    let jpeg = encode(&image, ImageFormat::Jpeg);
    let decoded = colophon_comic::decode_image(&jpeg, 0, 0).unwrap();
    let bounds = content_bounds(&decoded);
    let near = |a: u32, b: u32| a.abs_diff(b) <= 2;
    assert!(near(bounds.x, 40) && near(bounds.y, 30), "{bounds:?}");
    assert!(near(bounds.width, 200) && near(bounds.height, 340), "{bounds:?}");
}

/// A 2x2 grid of bordered panels with white gutters and a little art inside.
fn grid_page() -> (RgbaImage, [Rect; 4]) {
    let (w, h) = (600, 900);
    let tl = Rect::new(30, 30, 255, 400);
    let tr = Rect::new(315, 30, 255, 400);
    let bl = Rect::new(30, 470, 255, 400);
    let br = Rect::new(315, 470, 255, 400);
    let mut image = RgbaImage::from_pixel(w, h, Rgba(WHITE));
    for r in [tl, tr, bl, br] {
        // A 3 px border and a blob of art with white space inside.
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let border = x < r.x + 3 || x >= r.right() - 3 || y < r.y + 3 || y >= r.bottom() - 3;
                let art = (x - r.x) % 90 < 40 && (y - r.y) % 120 < 50 && x > r.x + 20 && y > r.y + 20;
                if border || art {
                    image.put_pixel(x, y, Rgba(INK));
                }
            }
        }
    }
    (image, [tl, tr, bl, br])
}

#[test]
fn panels_of_a_grid_in_both_directions() {
    let (image, [tl, tr, bl, br]) = grid_page();
    assert_eq!(panels(&image, Direction::Ltr), [tl, tr, bl, br]);
    assert_eq!(panels(&image, Direction::Rtl), [tr, tl, br, bl]);
    // Scanned: the same page through JPEG, a little off.
    let jpeg = colophon_comic::decode_image(&encode(&image, ImageFormat::Jpeg), 0, 0).unwrap();
    let found = panels(&jpeg, Direction::Rtl);
    let close = |a: &Rect, b: &Rect| {
        a.x.abs_diff(b.x) <= 2
            && a.y.abs_diff(b.y) <= 2
            && a.right().abs_diff(b.right()) <= 2
            && a.bottom().abs_diff(b.bottom()) <= 2
    };
    assert_eq!(found.len(), 4, "{found:?}");
    for (f, e) in found.iter().zip(&[tr, tl, br, bl]) {
        assert!(close(f, e), "found {f:?}, expected {e:?}");
    }
}

#[test]
fn panels_of_a_tall_panel_layout() {
    // One tall panel on the left, two stacked on the right, on black.
    let left = Rect::new(20, 20, 280, 860);
    let top = Rect::new(330, 20, 250, 410);
    let bottom = Rect::new(330, 470, 250, 410);
    let mut image = RgbaImage::from_pixel(600, 900, Rgba([0, 0, 0, 255]));
    for r in [left, top, bottom] {
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                image.put_pixel(x, y, Rgba([240, 230, 200, 255]));
            }
        }
    }
    assert_eq!(panels(&image, Direction::Ltr), [left, top, bottom]);
    assert_eq!(panels(&image, Direction::Rtl), [top, bottom, left]);
}

#[test]
fn page_without_gutters_is_one_panel() {
    let image = RgbaImage::from_fn(300, 400, |x, y| Rgba([(x % 256) as u8, (y % 256) as u8, 90, 255]));
    assert_eq!(panels(&image, Direction::Ltr), [Rect::new(0, 0, 300, 400)]);
    let blank = RgbaImage::from_pixel(300, 400, Rgba(WHITE));
    assert_eq!(panels(&blank, Direction::Rtl), [Rect::new(0, 0, 300, 400)]);
}

#[test]
fn tiny_pieces_merge_into_panels() {
    // Two panels and a small caption floating in the gutter below the first.
    let a = Rect::new(20, 20, 560, 400);
    let caption = Rect::new(250, 435, 60, 8);
    let b = Rect::new(20, 470, 560, 410);
    let image = draw(600, 900, WHITE, &[a, caption, b]);
    let found = panels(&image, Direction::Ltr);
    assert_eq!(found, [a.union(&caption), b]);
}

// RAR comics, built by hand with stored (uncompressed) files.

#[cfg(feature = "cbr")]
mod rar {
    use super::*;

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    fn vint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }

    /// One RAR 5 block: CRC, size, then `body` (type, flags...).
    fn rar5_block(body: &[u8], out: &mut Vec<u8>) {
        let mut sized = Vec::new();
        vint(body.len() as u64, &mut sized);
        sized.extend_from_slice(body);
        out.extend(crc32(&sized).to_le_bytes());
        out.extend(sized);
    }

    pub fn rar5(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut out = b"Rar!\x1A\x07\x01\x00".to_vec();
        rar5_block(&[1, 0, 0], &mut out); // main header: no flags
        for (name, data) in files {
            let mut body = Vec::new();
            vint(2, &mut body); // file header
            vint(0x0002, &mut body); // data area present
            vint(data.len() as u64, &mut body);
            vint(0x0004, &mut body); // CRC32 present
            vint(data.len() as u64, &mut body);
            vint(0o644, &mut body);
            body.extend(crc32(data).to_le_bytes());
            vint(0, &mut body); // version 0, stored
            vint(1, &mut body); // Unix
            vint(name.len() as u64, &mut body);
            body.extend_from_slice(name.as_bytes());
            rar5_block(&body, &mut out);
            out.extend_from_slice(data);
        }
        rar5_block(&[5, 0, 0], &mut out); // end of archive
        out
    }

    pub fn rar4(files: &[(&str, Vec<u8>)], solid: bool) -> Vec<u8> {
        let mut out = b"Rar!\x1A\x07\x00".to_vec();
        let block = |head: Vec<u8>, out: &mut Vec<u8>| {
            out.extend(((crc32(&head) & 0xffff) as u16).to_le_bytes());
            out.extend(head);
        };
        let mut main = vec![0x73];
        main.extend((if solid { 0x0008u16 } else { 0 }).to_le_bytes());
        main.extend(13u16.to_le_bytes());
        main.extend([0; 6]);
        block(main, &mut out);
        for (i, (name, data)) in files.iter().enumerate() {
            let mut head = vec![0x74];
            let flags: u16 = 0x8000 | if solid && i > 0 { 0x0010 } else { 0 };
            head.extend(flags.to_le_bytes());
            head.extend((32 + name.len() as u16).to_le_bytes());
            head.extend((data.len() as u32).to_le_bytes()); // packed
            head.extend((data.len() as u32).to_le_bytes()); // unpacked
            head.push(3); // Unix
            head.extend(crc32(data).to_le_bytes());
            head.extend(0x5021_0000u32.to_le_bytes()); // 2020-01-01, DOS time
            head.push(29);
            head.push(0x30); // stored
            head.extend((name.len() as u16).to_le_bytes());
            head.extend(0o100644u32.to_le_bytes());
            head.extend_from_slice(name.as_bytes());
            block(head, &mut out);
            out.extend_from_slice(data);
        }
        block(vec![0x7b, 0x00, 0x40, 7, 0], &mut out);
        out
    }

    fn pages() -> Vec<(&'static str, Vec<u8>)> {
        sample_files().into_iter().filter(|(n, _)| !n.starts_with("__") && !n.starts_with('.')).collect()
    }

    #[test]
    fn cbr_rar5_and_rar4() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [("five.cbr", rar5(&pages())), ("four.cbr", rar4(&pages(), false))] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let comic = Comic::open(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(comic.page_count(), 4);
            for (i, (page, size)) in SAMPLE_ORDER.iter().enumerate() {
                assert_eq!(comic.page_name(i).unwrap(), *page);
                assert_eq!(comic.page_size(i).unwrap(), *size);
            }
            assert_eq!(comic.decode(2, 0, 0).unwrap().dimensions(), (300, 150));
        }
    }

    #[test]
    fn solid_rar4_is_refused_clearly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solid.cbr");
        std::fs::write(&path, rar4(&pages(), true)).unwrap();
        match Comic::open(&path) {
            Err(Error::Unsupported(message)) => assert!(message.contains("solid RAR 4"), "{message}"),
            other => panic!("expected Unsupported, got {other:?}"),
        }
    }
}
