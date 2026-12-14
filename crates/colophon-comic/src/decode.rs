//! Page decoding and scaling.

use std::io::Cursor;

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, RgbaImage};

/// Decodes JPEG, PNG, WebP, GIF (first frame) or BMP bytes to RGBA, scaled
/// down to fit in `max_width` x `max_height` with the aspect ratio kept.
/// Never scales up; 0 means no limit on that side.
pub fn decode_image(bytes: &[u8], max_width: u32, max_height: u32) -> Result<RgbaImage, String> {
    let reader =
        image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let image = reader.decode().map_err(|e| e.to_string())?;
    Ok(fit(image, max_width, max_height).into_rgba8())
}

/// Scales down to fit, in the image's own color type (grayscale manga stays
/// one channel until the end, which is several times cheaper).
fn fit(image: DynamicImage, max_width: u32, max_height: u32) -> DynamicImage {
    let (w, h) = (image.width(), image.height());
    let (tw, th) = fit_size(w, h, max_width, max_height);
    if (tw, th) == (w, h) {
        return image;
    }
    let mut out = DynamicImage::new(tw, th, image.color());
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    match Resizer::new().resize(&image, &mut out, &options) {
        Ok(()) => out,
        // Pixel layouts the fast resizer doesn't take.
        Err(_) => image.resize_exact(tw, th, image::imageops::FilterType::Lanczos3),
    }
}

/// The largest size with the same aspect ratio within the bounds.
pub(crate) fn fit_size(w: u32, h: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let max_width = if max_width == 0 { w } else { max_width.min(w) };
    let max_height = if max_height == 0 { h } else { max_height.min(h) };
    if w == 0 || h == 0 || (w <= max_width && h <= max_height) {
        return (w, h);
    }
    let scale = f64::min(max_width as f64 / w as f64, max_height as f64 / h as f64);
    let tw = ((w as f64 * scale).round() as u32).clamp(1, max_width);
    let th = ((h as f64 * scale).round() as u32).clamp(1, max_height);
    (tw, th)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_sizes() {
        assert_eq!(fit_size(2000, 3000, 1000, 1000), (667, 1000));
        assert_eq!(fit_size(2000, 3000, 1000, 0), (1000, 1500));
        assert_eq!(fit_size(800, 600, 1920, 1080), (800, 600));
        assert_eq!(fit_size(800, 600, 0, 0), (800, 600));
        assert_eq!(fit_size(4000, 10, 100, 100), (100, 1));
    }
}
