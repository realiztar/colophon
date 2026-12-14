//! Book covers: drawn for the invented books, taken from the EPUB for the
//! bundled ones, and kept as JPEG thumbnails on disk, as the real app will
//! keep them. Both test apps read the same thumbnails and decode them away
//! from the UI thread, each in its framework's own way.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use image::{ImageEncoder, RgbaImage};

use crate::catalog::{Book, Rng, Source};

/// Thumbnail size in pixels: sharp at about 120 dp wide on a phone (3
/// columns at 2.625 pixels per dp).
pub const THUMB_WIDTH: u32 = 320;
pub const THUMB_HEIGHT: u32 = 480;

/// A decoded image, RGBA with straight alpha.
#[derive(Debug, Clone)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The cover of an invented book: a background in one hue, a motif and a
/// band where a title would go. About a millisecond at thumbnail size.
pub fn draw_invented(seed: u64, width: u32, height: u32) -> Pixels {
    let mut rng = Rng::new(seed);
    let hue = rng.unit() * 360.0;
    let saturation = 0.35 + rng.unit() * 0.4;
    let value = 0.35 + rng.unit() * 0.45;
    let style = rng.below(4);
    let accent_hue = (hue + 150.0 + rng.unit() * 60.0) % 360.0;
    let base = hsv(hue, saturation, value);
    let deep = hsv(hue, saturation, value * 0.55);
    let accent = hsv(accent_hue, 0.5 + rng.unit() * 0.4, 0.7 + rng.unit() * 0.3);
    let light = hsv(hue, saturation * 0.25, 0.95);
    let (cx, cy) = (0.25 + rng.unit() * 0.5, 0.45 + rng.unit() * 0.35);
    let radius = 0.18 + rng.unit() * 0.2;
    let stripes = 5.0 + (rng.below(9) as f32);
    let band_top = 0.08 + rng.unit() * 0.12;
    let band_bottom = band_top + 0.14 + rng.unit() * 0.08;

    let (w, h) = (width as f32, height as f32);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let v = y as f32 / h;
        for x in 0..width {
            let u = x as f32 / w;
            // Vertical gradient from the base color to its deep shade.
            let mut c = mix(base, deep, v);
            match style {
                0 => {
                    let d = ((u - cx).powi(2) + ((v - cy) * h / w).powi(2)).sqrt();
                    if d < radius {
                        c = mix(accent, c, (d / radius).powi(4));
                    }
                }
                1 => {
                    if ((u + v) * stripes).fract() < 0.35 {
                        c = mix(c, accent, 0.55);
                    }
                }
                2 => {
                    let horizon = cy + 0.05 * (u * 9.0 + cx * 20.0).sin();
                    if v > horizon {
                        c = mix(deep, accent, ((v - horizon) * 2.5).min(1.0) * 0.5);
                    }
                }
                _ => {
                    let (gx, gy) = ((u * stripes).fract() - 0.5, (v * stripes * h / w).fract() - 0.5);
                    if gx * gx + gy * gy < 0.06 {
                        c = mix(c, accent, 0.7);
                    }
                }
            }
            if v > band_top && v < band_bottom && u > 0.08 && u < 0.92 {
                c = mix(c, light, 0.85);
            }
            rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    Pixels { width, height, rgba }
}

/// The cover of a book's file: an EPUB's, a comic's first page. None if it
/// has none or it cannot be read.
pub fn epub_cover(path: &Path) -> Option<Pixels> {
    match crate::catalog::Kind::of(path) {
        crate::catalog::Kind::Epub => {}
        crate::catalog::Kind::Comic => {
            let comic = colophon_comic::Comic::open(path).ok()?;
            let image = comic.cover(1000, 1500).ok()?;
            return Some(Pixels { width: image.width(), height: image.height(), rgba: image.into_raw() });
        }
        crate::catalog::Kind::Pdf => return crate::cover_hooks::pdf_cover(path),
        crate::catalog::Kind::Djvu => return crate::cover_hooks::djvu_cover(path),
        crate::catalog::Kind::Audio => return crate::cover_hooks::audio_cover(path),
    }
    epub_cover_only(path)
}

/// The cover of an EPUB, raster or SVG, as large as the book has it.
fn epub_cover_only(path: &Path) -> Option<Pixels> {
    let book = colophon_epub::Book::open(path).ok()?;
    let cover = book.cover_path()?.to_owned();
    let bytes = book.resource(&cover).ok()?;
    if cover.ends_with(".svg") || bytes.starts_with(b"<?xml") || bytes.starts_with(b"<svg") {
        return render_svg(&bytes, 1400);
    }
    match image::load_from_memory(&bytes) {
        Ok(image) => {
            let image = image.to_rgba8();
            Some(Pixels { width: image.width(), height: image.height(), rgba: image.into_raw() })
        }
        Err(e) => {
            log::warn!("{}: cover {cover}: {e}", path.display());
            None
        }
    }
}

/// Renders an SVG `max_height` pixels tall at most.
fn render_svg(bytes: &[u8], max_height: u32) -> Option<Pixels> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = (max_height as f32 / size.height()).min(1.0);
    let width = (size.width() * scale).round().max(1.0) as u32;
    let height = (size.height() * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // The pixmap is opaque (white background), so premultiplied = straight.
    Some(Pixels { width, height, rgba: pixmap.take() })
}

/// `pixels` scaled to cover `width` × `height` and cut to it, like CSS
/// `object-fit: cover`.
pub fn fit_cover(pixels: &Pixels, width: u32, height: u32) -> Pixels {
    let Some(image) = RgbaImage::from_raw(pixels.width, pixels.height, pixels.rgba.clone()) else {
        return draw_invented(0, width, height);
    };
    let scale = (width as f32 / pixels.width as f32).max(height as f32 / pixels.height as f32);
    let scaled_w = (pixels.width as f32 * scale).ceil().max(width as f32) as u32;
    let scaled_h = (pixels.height as f32 * scale).ceil().max(height as f32) as u32;
    let scaled = image::imageops::thumbnail(&image, scaled_w, scaled_h);
    let x = (scaled_w - width) / 2;
    let y = (scaled_h - height) / 2;
    let cut = image::imageops::crop_imm(&scaled, x, y, width, height).to_image();
    Pixels { width, height, rgba: cut.into_raw() }
}

/// The JPEG thumbnails of a library, in a folder.
///
/// Each book's file is named after its key, so it stays its own when the
/// library changes order. Clones share the names.
#[derive(Debug, Clone)]
pub struct Thumbnails {
    dir: PathBuf,
    /// Each book's key, by its place in the library.
    keys: Arc<RwLock<Vec<String>>>,
}

/// What [`Thumbnails::ensure`] did.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThumbnailReport {
    pub made: usize,
    pub already_there: usize,
    pub failed: usize,
    pub elapsed: Duration,
}

impl Thumbnails {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), keys: Arc::default() }
    }

    /// The library's books, in order, so that `path(id)` finds each one.
    pub fn set_books(&self, books: &[Book]) {
        *self.keys.write().unwrap_or_else(PoisonError::into_inner) =
            books.iter().map(|b| b.key.clone()).collect();
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file of book `id`'s thumbnail.
    pub fn path(&self, id: usize) -> PathBuf {
        let keys = self.keys.read().unwrap_or_else(PoisonError::into_inner);
        match keys.get(id) {
            Some(key) => self.key_path(key),
            None => self.dir.join(format!("cover-{id:04}.jpg")),
        }
    }

    fn key_path(&self, key: &str) -> PathBuf {
        // The test library's keys are numbers: its files keep their names.
        match key.parse::<usize>() {
            Ok(n) => self.dir.join(format!("cover-{n:04}.jpg")),
            Err(_) => self.dir.join(format!("cover-{key}.jpg")),
        }
    }

    /// Deletes the thumbnail of the book with `key`, and its own cover.
    pub fn forget(&self, key: &str) {
        let _ = fs::remove_file(self.key_path(key));
        let _ = fs::remove_file(self.own_path(key));
    }

    /// The picture the reader chose for the book with `key`, as they gave it.
    fn own_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("own-{key}"))
    }

    /// The book with `key` shows `image` (a JPEG, PNG, WebP or GIF file) as
    /// its cover from now on: its thumbnail is made again from it.
    pub fn set_own_cover(&self, book: &Book, image: &Path) -> io::Result<()> {
        let bytes = fs::read(image)?;
        image::load_from_memory(&bytes).map_err(io::Error::other)?;
        fs::create_dir_all(&self.dir)?;
        let own = self.own_path(&book.key);
        fs::write(own.with_extension("part"), &bytes)?;
        fs::rename(own.with_extension("part"), &own)?;
        self.make(book, &self.key_path(&book.key))
    }

    /// The book with `key` shows its own cover again.
    pub fn drop_own_cover(&self, book: &Book) -> io::Result<()> {
        let _ = fs::remove_file(self.own_path(&book.key));
        self.remake(book)
    }

    /// Makes `book`'s thumbnail again: its file changed.
    pub fn remake(&self, book: &Book) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        self.make(book, &self.key_path(&book.key))
    }

    pub fn has_own_cover(&self, key: &str) -> bool {
        self.own_path(key).is_file()
    }

    /// Makes the thumbnails that are missing, on `threads` threads, calling
    /// `progress` with the number done so far after each one.
    pub fn ensure(
        &self,
        books: &[Book],
        threads: usize,
        progress: &(dyn Fn(usize) + Sync),
    ) -> io::Result<ThumbnailReport> {
        fs::create_dir_all(&self.dir)?;
        let start = Instant::now();
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        let made = AtomicUsize::new(0);
        let failed = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..threads.max(1) {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(book) = books.get(i) else { break };
                        let path = self.key_path(&book.key);
                        if !path.exists() {
                            match self.make(book, &path) {
                                Ok(()) => made.fetch_add(1, Ordering::Relaxed),
                                Err(e) => {
                                    log::warn!("thumbnail {}: {e}", path.display());
                                    failed.fetch_add(1, Ordering::Relaxed)
                                }
                            };
                        }
                        progress(done.fetch_add(1, Ordering::Relaxed) + 1);
                    }
                });
            }
        });
        let made = made.into_inner();
        let failed = failed.into_inner();
        Ok(ThumbnailReport {
            made,
            already_there: books.len() - made - failed,
            failed,
            elapsed: start.elapsed(),
        })
    }

    fn make(&self, book: &Book, path: &Path) -> io::Result<()> {
        let own =
            fs::read(self.own_path(&book.key)).ok().and_then(|bytes| image::load_from_memory(&bytes).ok());
        let pixels = if let Some(own) = own {
            let own = own.to_rgba8();
            let own = Pixels { width: own.width(), height: own.height(), rgba: own.into_raw() };
            fit_cover(&own, THUMB_WIDTH, THUMB_HEIGHT)
        } else {
            match &book.source {
                Source::Invented { seed } => draw_invented(*seed, THUMB_WIDTH, THUMB_HEIGHT),
                Source::Epub(epub) => match epub_cover(epub) {
                    Some(cover) => fit_cover(&cover, THUMB_WIDTH, THUMB_HEIGHT),
                    None => draw_invented(book.id as u64, THUMB_WIDTH, THUMB_HEIGHT),
                },
            }
        };
        let rgb: Vec<u8> = pixels.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut jpeg = Vec::with_capacity(32 * 1024);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
            .write_image(&rgb, pixels.width, pixels.height, image::ExtendedColorType::Rgb8)
            .map_err(io::Error::other)?;
        // Written whole or not at all, so a half-made file never counts as done.
        let partial = path.with_extension("part");
        fs::write(&partial, jpeg)?;
        fs::rename(partial, path)
    }

    /// Reads and decodes book `id`'s thumbnail.
    pub fn decode(&self, id: usize) -> io::Result<Pixels> {
        let bytes = fs::read(self.path(id))?;
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
            .map_err(io::Error::other)?
            .to_rgba8();
        Ok(Pixels { width: image.width(), height: image.height(), rgba: image.into_raw() })
    }
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

/// HSV (hue in degrees) to sRGB bytes.
fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [byte(r), byte(g), byte(b)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    #[test]
    fn invented_covers_differ_and_fill_the_size() {
        let a = draw_invented(1, 64, 96);
        let b = draw_invented(2, 64, 96);
        assert_eq!(a.rgba.len(), 64 * 96 * 4);
        assert_ne!(a.rgba, b.rgba);
        assert!(a.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn fit_cover_cuts_to_the_size() {
        let wide = draw_invented(3, 300, 100);
        let fitted = fit_cover(&wide, 60, 90);
        assert_eq!((fitted.width, fitted.height), (60, 90));
        assert_eq!(fitted.rgba.len(), 60 * 90 * 4);
    }

    #[test]
    fn thumbnails_are_made_once_and_decode() {
        let dir = std::env::temp_dir().join(format!("colophon-thumbs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let thumbnails = Thumbnails::new(&dir);
        let books: Vec<_> = (0..6).map(catalog::invented).collect();
        let report = thumbnails.ensure(&books, 3, &|_| {}).unwrap();
        assert_eq!((report.made, report.already_there, report.failed), (6, 0, 0));
        let again = thumbnails.ensure(&books, 3, &|_| {}).unwrap();
        assert_eq!((again.made, again.already_there), (0, 6));
        let cover = thumbnails.decode(4).unwrap();
        assert_eq!((cover.width, cover.height), (THUMB_WIDTH, THUMB_HEIGHT));
        let _ = fs::remove_dir_all(&dir);
    }
}
