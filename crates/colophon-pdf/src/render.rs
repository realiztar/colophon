//! Rendering pages to bitmaps, and finding the content inside the margins.

use hayro::hayro_interpret::util::TransformExt;
use hayro::vello_cpu::color::{AlphaColor, Srgb};
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings};
use image::RgbaImage;

use crate::document::{Pdf, interpreter_settings};
use crate::error::Result;
use crate::geom::Rect;
use crate::geom::kurbo::Affine;

/// Largest bitmap side, in pixels.
pub const MAX_SIDE: u32 = 8192;
/// Largest bitmap, in pixels (128 MB of RGBA).
pub const MAX_PIXELS: u64 = 32 * 1024 * 1024;

/// How big to render a page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    /// Pixels per point: 1.0 is 72 dpi, 2.0 is 144 dpi.
    Scale(f32),
    /// The largest size that fits in the box, keeping the aspect ratio.
    Fit { width: u32, height: u32 },
    /// This many pixels wide.
    Width(u32),
}

/// What to render and how.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderOptions {
    pub size: Size,
    /// Extra clockwise rotation in degrees, on top of the page's own
    /// `/Rotate`: 0, 90, 180 or 270 (other values round down to one).
    pub rotation: u16,
    /// The paper color. Transparent pages are drawn on it.
    pub background: [u8; 3],
    /// Part of the page to render, in page points (from
    /// [`Pdf::content_bounds`], say, or a tile when zoomed in). `None`
    /// renders the whole page.
    pub region: Option<Rect>,
    /// Draw annotations: highlights, stamps, filled-in form fields.
    pub annotations: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            size: Size::Scale(1.0),
            rotation: 0,
            background: [255, 255, 255],
            region: None,
            annotations: true,
        }
    }
}

impl RenderOptions {
    pub fn scale(scale: f32) -> RenderOptions {
        RenderOptions { size: Size::Scale(scale), ..RenderOptions::default() }
    }

    pub fn fit(width: u32, height: u32) -> RenderOptions {
        RenderOptions { size: Size::Fit { width, height }, ..RenderOptions::default() }
    }

    pub fn width(width: u32) -> RenderOptions {
        RenderOptions { size: Size::Width(width), ..RenderOptions::default() }
    }
}

/// Where a render lands: the bitmap size and the pixels per point used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderGeometry {
    pub width: u32,
    pub height: u32,
    /// Pixels per page point.
    pub scale: f32,
    /// The part of the page rendered, in page points.
    pub region: Rect,
    /// Clockwise quarter turns added (0 to 3).
    pub quarter_turns: u8,
}

impl RenderGeometry {
    /// Maps a rectangle in page points (a text or search hit box) to bitmap
    /// pixels.
    pub fn page_to_pixels(&self, rect: &Rect) -> Rect {
        let r = Rect::new(rect.x - self.region.x, rect.y - self.region.y, rect.width, rect.height)
            .scale(self.scale);
        let (w, h) = (self.region.width * self.scale, self.region.height * self.scale);
        match self.quarter_turns {
            1 => Rect::new(h - r.bottom(), r.x, r.height, r.width),
            2 => Rect::new(w - r.right(), h - r.bottom(), r.width, r.height),
            3 => Rect::new(r.y, w - r.right(), r.height, r.width),
            _ => r,
        }
    }

    /// Maps a bitmap pixel back to page points (for taps and selection).
    pub fn pixels_to_page(&self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = (self.region.width * self.scale, self.region.height * self.scale);
        let (ux, uy) = match self.quarter_turns {
            1 => (y, h - x),
            2 => (w - x, h - y),
            3 => (w - y, x),
            _ => (x, y),
        };
        (ux / self.scale + self.region.x, uy / self.scale + self.region.y)
    }
}

impl Pdf {
    /// The bitmap size and scale [`Pdf::render`] would use.
    pub fn render_geometry(&self, index: usize, options: &RenderOptions) -> Result<RenderGeometry> {
        let (pw, ph) = self.page_size(index)?;
        let full = Rect::new(0.0, 0.0, pw, ph);
        let region = options.region.map(|r| r.intersect(&full)).filter(|r| !r.is_empty()).unwrap_or(full);
        let quarter_turns = ((options.rotation / 90) % 4) as u8;
        let (rw, rh) = if quarter_turns % 2 == 1 {
            (region.height, region.width)
        } else {
            (region.width, region.height)
        };
        let mut scale = match options.size {
            Size::Scale(s) => s,
            Size::Fit { width, height } => (width as f32 / rw).min(height as f32 / rh),
            Size::Width(width) => width as f32 / rw,
        };
        if !scale.is_finite() || scale <= 0.0 {
            scale = 1.0 / rw.max(rh);
        }
        // Stay within the bitmap limits.
        let max = MAX_SIDE as f32;
        scale = scale.min(max / rw).min(max / rh).min((MAX_PIXELS as f32 / (rw * rh)).sqrt());
        let width = ((rw * scale).round() as u32).clamp(1, MAX_SIDE);
        let height = ((rh * scale).round() as u32).clamp(1, MAX_SIDE);
        Ok(RenderGeometry { width, height, scale, region, quarter_turns })
    }

    /// Renders a page to an RGBA bitmap (opaque, on `options.background`).
    ///
    /// Takes about as long as the page is complex: tens of milliseconds for a
    /// text page at phone size in release builds. Call it from a worker
    /// thread.
    pub fn render(&self, index: usize, options: &RenderOptions) -> Result<RgbaImage> {
        Ok(self.render_with_geometry(index, options)?.0)
    }

    /// [`Pdf::render`], also returning where the page landed in the bitmap.
    pub fn render_with_geometry(
        &self,
        index: usize,
        options: &RenderOptions,
    ) -> Result<(RgbaImage, RenderGeometry)> {
        let page = self.page(index)?;
        let geo = self.render_geometry(index, options)?;
        let region = geo.region;
        let (w0, h0) = (f64::from(region.width * geo.scale), f64::from(region.height * geo.scale));
        let turn = match geo.quarter_turns {
            1 => Affine::new([0.0, 1.0, -1.0, 0.0, h0, 0.0]),
            2 => Affine::new([-1.0, 0.0, 0.0, -1.0, w0, h0]),
            3 => Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, w0]),
            _ => Affine::IDENTITY,
        };
        let transform = turn
            * Affine::scale(f64::from(geo.scale))
            * Affine::translate((-f64::from(region.x), -f64::from(region.y)))
            * page.initial_transform(true).to_kurbo();

        let (w, h) = (geo.width as u16, geo.height as u16);
        let cache = RenderCache::new();
        let settings = interpreter_settings(options.annotations);
        let mut ctx = RenderContext::new(w, h);
        hayro::render_into(page, &cache, &settings, &RenderSettings::default(), &mut ctx, transform);
        ctx.flush();

        let [r, g, b] = options.background;
        let mut pixmap = Pixmap::new(w, h);
        ctx.render_with(
            &mut pixmap,
            &mut Resources::default(),
            RasterizerSettings {
                target_init: TargetInit::Clear(AlphaColor::<Srgb>::from_rgb8(r, g, b)),
                ..RasterizerSettings::default()
            },
        );
        // The background is opaque, so premultiplied and straight alpha agree.
        let data = pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied);
        let image = RgbaImage::from_raw(geo.width, geo.height, data)
            .expect("the pixmap has width * height RGBA pixels");
        Ok((image, geo))
    }

    /// The part of the page that has content, in page points, for cropping
    /// margins. Found on a small render (400 px), so it is accurate to
    /// about 1/400 of the page, plus a few points of slack. The whole page
    /// if it is blank.
    pub fn content_bounds(&self, index: usize) -> Result<Rect> {
        let options = RenderOptions { annotations: false, ..RenderOptions::fit(400, 400) };
        let (image, geo) = self.render_with_geometry(index, &options)?;
        let (pw, ph) = self.page_size(index)?;
        let full = Rect::new(0.0, 0.0, pw, ph);
        let Some((x0, y0, x1, y1)) = ink_bounds(&image) else {
            return Ok(full);
        };
        let px = Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
        let bounds = px.scale(1.0 / geo.scale).inflate(1.0 / geo.scale + CROP_SLACK);
        Ok(bounds.intersect(&full))
    }
}

/// Points left around the content when cropping.
const CROP_SLACK: f32 = 3.0;

/// Channel difference still counted as background (paper grain, scan
/// noise, anti-aliasing fringes).
const TOLERANCE: i32 = 40;

/// The pixel box (x0, y0, x1, y1), end exclusive, of everything that
/// differs from the background, which is taken from the image border.
/// Rows and columns with only a speck or two of ink don't count.
fn ink_bounds(image: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = image.dimensions();
    let bg = border_color(image);
    let mut rows = vec![0u32; h as usize];
    let mut cols = vec![0u32; w as usize];
    for (x, y, p) in image.enumerate_pixels() {
        let ink = (0..3).any(|c| (i32::from(p[c]) - i32::from(bg[c])).abs() > TOLERANCE);
        if ink {
            rows[y as usize] += 1;
            cols[x as usize] += 1;
        }
    }
    let span = |counts: &[u32], len: u32| {
        let noise = len / 300;
        let first = counts.iter().position(|&n| n > noise)?;
        let last = counts.iter().rposition(|&n| n > noise)?;
        Some((first as u32, last as u32 + 1))
    };
    let (y0, y1) = span(&rows, w)?;
    let (x0, x1) = span(&cols, h)?;
    Some((x0, y0, x1, y1))
}

/// The median color of the outermost pixels.
fn border_color(image: &RgbaImage) -> [u8; 3] {
    let (w, h) = image.dimensions();
    let mut samples: [Vec<u8>; 3] = Default::default();
    let mut add = |x: u32, y: u32| {
        let p = image.get_pixel(x, y);
        for (c, s) in samples.iter_mut().enumerate() {
            s.push(p[c]);
        }
    };
    for x in 0..w {
        add(x, 0);
        add(x, h - 1);
    }
    for y in 0..h {
        add(0, y);
        add(w - 1, y);
    }
    samples.map(|mut s| {
        s.sort_unstable();
        s[s.len() / 2]
    })
}
