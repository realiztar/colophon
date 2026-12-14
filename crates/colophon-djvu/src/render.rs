//! Rendering pages to bitmaps.
//!
//! djvu-rs decodes the wavelet layers only as finely as the bitmap needs
//! (half, a quarter or an eighth of the scan's resolution), so a big page
//! shown small costs little memory. Its compositor has one shortcut this
//! module works around: below about 0.43 of the scan's size it reads the
//! text (the JB2 mask) from a copy a quarter the size where a pixel is
//! black if any of the 16 it stands for is, which makes small text bold
//! and jagged ("e" turns into "c"). Pages with a mask shown that small are
//! rendered a whole number of times larger, above that threshold, where
//! each pixel is shaded by how much ink falls in it, then shrunk by
//! averaging: gray, smooth text, as DjVuLibre draws it. The larger page is
//! drawn a band at a time, so it never sits whole in memory.

use djvu_rs::DjVuPage;
use djvu_rs::djvu_render::{RenderOptions as DjvuOptions, RenderRect, RenderRequest};
use image::RgbaImage;

use crate::document::{Djvu, quarter_turned};
use crate::error::{Error, Result};

/// Largest bitmap side, in pixels.
pub const MAX_SIDE: u32 = 8192;
/// Largest bitmap, in pixels (128 MB of RGBA).
pub const MAX_PIXELS: u64 = 32 * 1024 * 1024;
/// Bytes of decoded layers kept for a document's recent pages.
pub const CACHE_BUDGET: usize = 48 * 1024 * 1024;

/// Just above 3/7 of the scan's size: from there up, djvu-rs shades each
/// pixel of the mask by how much ink falls in it instead of reading the
/// quarter-size copy.
const SMOOTH_SCALE: f32 = 0.44;
/// At most this many times larger: a smaller bitmap (a thumbnail) is drawn
/// at its size directly, bold text and all, as more would take too long.
const MAX_FACTOR: u32 = 4;
/// Rows of the final bitmap drawn at a time when drawing larger.
const BAND_ROWS: u32 = 64;

/// How big to render a page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    /// Bitmap pixels per page pixel: 1.0 is the scan's own resolution.
    Scale(f32),
    /// The largest size that fits in the box, keeping the aspect ratio.
    Fit { width: u32, height: u32 },
    /// This many pixels wide.
    Width(u32),
}

/// What to render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderOptions {
    pub size: Size,
}

impl RenderOptions {
    pub fn scale(scale: f32) -> RenderOptions {
        RenderOptions { size: Size::Scale(scale) }
    }

    pub fn fit(width: u32, height: u32) -> RenderOptions {
        RenderOptions { size: Size::Fit { width, height } }
    }

    pub fn width(width: u32) -> RenderOptions {
        RenderOptions { size: Size::Width(width) }
    }
}

/// The bitmap a render makes: its size, and bitmap pixels per page pixel
/// (multiply a [`Rect`](crate::Rect) by it to place a text or search box).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderGeometry {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl Djvu {
    /// The bitmap size and scale [`Djvu::render`] would use.
    pub fn render_geometry(&self, index: usize, options: &RenderOptions) -> Result<RenderGeometry> {
        let (pw, ph) = self.page_size(index)?;
        let mut scale = match options.size {
            Size::Scale(s) => s,
            Size::Fit { width, height } => (width as f32 / pw).min(height as f32 / ph),
            Size::Width(width) => width as f32 / pw,
        };
        if !scale.is_finite() || scale <= 0.0 {
            scale = 1.0 / pw.max(ph);
        }
        // Stay within the bitmap limits.
        let max = MAX_SIDE as f32;
        scale = scale.min(max / pw).min(max / ph).min((MAX_PIXELS as f32 / (pw * ph)).sqrt());
        let width = ((pw * scale).round() as u32).clamp(1, MAX_SIDE);
        let height = ((ph * scale).round() as u32).clamp(1, MAX_SIDE);
        Ok(RenderGeometry { width, height, scale })
    }

    /// Renders a page to an opaque RGBA bitmap.
    ///
    /// The first render of a page decodes it: tens of milliseconds for a
    /// page of text, a few hundred for a large color page, in release
    /// builds. Rendering it again at another size reuses what was decoded.
    /// Call it from a worker thread.
    pub fn render(&self, index: usize, options: &RenderOptions) -> Result<RgbaImage> {
        let page = self.page(index)?;
        let geo = self.render_geometry(index, options)?;
        let has_mask = page.find_chunk(b"Sjbz").is_some() || page.find_chunk(b"Smmr").is_some();
        let factor = if has_mask { larger_factor(geo) } else { 1 };
        let drawn = draw_page(page, geo, factor, false).or_else(|e| {
            // A page with a damaged layer shows what could be read. djvu-rs
            // decodes such a page again on every render, so this is only
            // the way out.
            log::warn!("djvu: page {}: {e}", index + 1);
            draw_page(page, geo, 1, true)
        });
        // Keep the decoded layers of recent pages, this one first.
        self.doc().enforce_cache_budget(CACHE_BUDGET, &[index]);
        let raw = drawn.map_err(|reason| Error::Render { index, reason })?;
        Ok(RgbaImage::from_raw(geo.width, geo.height, raw).expect("width * height RGBA pixels"))
    }
}

/// The RGBA pixels of the page at `geo`, drawn `factor` times larger a
/// band at a time and shrunk. With `permissive`, layers that fail to
/// decode are left out instead of failing the page.
fn draw_page(page: &DjVuPage, geo: RenderGeometry, factor: u32, permissive: bool) -> Result<Vec<u8>, String> {
    let (width, height) = (geo.width * factor, geo.height * factor);
    // djvu-rs takes the size before the page's own rotation.
    let (native_w, native_h) = if quarter_turned(page) { (height, width) } else { (width, height) };
    let opts = DjvuOptions::new(native_w, native_h)
        .with_permissive(permissive)
        // Smooth text edges when zoomed in past the scan's resolution.
        .with_mask_aa(true);
    if factor == 1 {
        return draw(page, &opts, RenderRect { x: 0, y: 0, width, height }, false);
    }
    let mut raw = Vec::with_capacity(geo.width as usize * geo.height as usize * 4);
    let band = BAND_ROWS * factor;
    for y in (0..height).step_by(band as usize) {
        let rows = band.min(height - y);
        let pixels = draw(page, &opts, RenderRect { x: 0, y, width, height: rows }, true)?;
        shrink(&pixels, width as usize, factor as usize, &mut raw);
    }
    Ok(raw)
}

/// The RGBA pixels of `area` of the page, in bitmap pixels after its
/// rotation: the whole page, or with `band`, rows of it.
fn draw(page: &DjVuPage, opts: &DjvuOptions, area: RenderRect, band: bool) -> Result<Vec<u8>, String> {
    let request = RenderRequest::new(opts.clone());
    let request = if band { request.region(area) } else { request };
    let pixmap = request.pixmap(page).map_err(|e| e.to_string())?;
    let size = area.width as usize * area.height as usize * 4;
    if (pixmap.width, pixmap.height) != (area.width, area.height) || pixmap.data.len() != size {
        return Err(format!("a bitmap of {}x{}", pixmap.width, pixmap.height));
    }
    Ok(pixmap.data)
}

/// How many times larger to render a page with text before shrinking it:
/// enough to reach [`SMOOTH_SCALE`], up to [`MAX_FACTOR`].
fn larger_factor(geo: RenderGeometry) -> u32 {
    if geo.scale >= SMOOTH_SCALE {
        return 1;
    }
    let factor = (SMOOTH_SCALE / geo.scale).ceil() as u32;
    if factor <= MAX_FACTOR && geo.width * factor <= MAX_SIDE && geo.height * factor <= MAX_SIDE {
        factor
    } else {
        1
    }
}

/// Appends to `out` the RGBA rows of `band` (`width` pixels wide) `factor`
/// times smaller, each pixel the average of the `factor` × `factor` it
/// stands for.
fn shrink(band: &[u8], width: usize, factor: usize, out: &mut Vec<u8>) {
    let area = (factor * factor) as u32;
    let mut sums = vec![[0u32; 4]; width / factor];
    for rows in band.chunks_exact(width * 4 * factor) {
        sums.fill([0; 4]);
        for row in rows.chunks_exact(width * 4) {
            for (sum, block) in sums.iter_mut().zip(row.chunks_exact(4 * factor)) {
                for pixel in block.as_chunks::<4>().0 {
                    for (s, &c) in sum.iter_mut().zip(pixel) {
                        *s += u32::from(c);
                    }
                }
            }
        }
        out.extend(sums.iter().flatten().map(|&s| ((s + area / 2) / area) as u8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_by_averaging() {
        // Two rows of four pixels: black and white columns, and the last
        // column red.
        let mut band = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                let v = if x % 2 == 0 { 0 } else { 255 };
                band.extend_from_slice(&if x == 3 { [255, 0, 0, 255] } else { [v, v, 100, 255] });
            }
        }
        let mut out = vec![1, 2, 3, 4];
        shrink(&band, 4, 2, &mut out);
        assert_eq!(out, [1, 2, 3, 4, 128, 128, 100, 255, 128, 0, 50, 255]);
    }

    #[test]
    fn renders_larger_only_below_the_smooth_scale() {
        let geo = |scale: f32, width: u32, height: u32| RenderGeometry { width, height, scale };
        assert_eq!(larger_factor(geo(0.5, 1000, 1500)), 1);
        assert_eq!(larger_factor(geo(0.15, 540, 810)), 3);
        assert_eq!(larger_factor(geo(0.25, 150, 200)), 2);
        // Thumbnails are drawn directly.
        assert_eq!(larger_factor(geo(0.05, 180, 270)), 1);
    }
}
