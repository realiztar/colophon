//! Auto-crop of uniform page borders.

use image::RgbaImage;

/// A rectangle in image pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect { x, y, width, height }
    }

    pub fn right(&self) -> u32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> u32 {
        self.y + self.height
    }

    pub fn area(&self) -> u64 {
        self.width as u64 * self.height as u64
    }

    /// The smallest rectangle holding both.
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(x, y, self.right().max(other.right()) - x, self.bottom().max(other.bottom()) - y)
    }
}

/// Largest share of the width or height cropped from one side.
const MAX_CROP: f32 = 0.2;

/// Channel difference still counted as the background color (paper grain,
/// JPEG ringing).
pub(crate) const TOLERANCE: i32 = 40;

/// The page without its uniform borders (white, black or any flat color).
/// A row or column counts as border when nearly all its pixels are close to
/// the background color, so specks and JPEG noise don't stop the crop. At
/// most 20% is cropped from each side.
pub fn content_bounds(image: &RgbaImage) -> Rect {
    let (w, h) = image.dimensions();
    let full = Rect::new(0, 0, w, h);
    if w < 8 || h < 8 {
        return full;
    }
    let bg = background(image);
    let max_x = (w as f32 * MAX_CROP) as u32;
    let max_y = (h as f32 * MAX_CROP) as u32;

    let row_is_bg = |y: u32, x0: u32, x1: u32| {
        let ink = (x0..x1).filter(|&x| !is_bg(image.get_pixel(x, y).0, bg)).count() as u32;
        ink <= noise_allowance(x1 - x0)
    };
    let col_is_bg = |x: u32, y0: u32, y1: u32| {
        let ink = (y0..y1).filter(|&y| !is_bg(image.get_pixel(x, y).0, bg)).count() as u32;
        ink <= noise_allowance(y1 - y0)
    };

    let mut top = 0;
    while top < max_y && row_is_bg(top, 0, w) {
        top += 1;
    }
    let mut bottom = 0;
    while bottom < max_y && row_is_bg(h - 1 - bottom, 0, w) {
        bottom += 1;
    }
    let (y0, y1) = (top, h - bottom);
    let mut left = 0;
    while left < max_x && col_is_bg(left, y0, y1) {
        left += 1;
    }
    let mut right = 0;
    while right < max_x && col_is_bg(w - 1 - right, y0, y1) {
        right += 1;
    }
    Rect::new(left, top, w - left - right, h - top - bottom)
}

/// Non-background pixels tolerated in a line of `len` pixels.
pub(crate) fn noise_allowance(len: u32) -> u32 {
    (len / 100).max(1)
}

pub(crate) fn is_bg(pixel: [u8; 4], bg: [u8; 3]) -> bool {
    if pixel[3] < 128 {
        return true;
    }
    (0..3).all(|c| (pixel[c] as i32 - bg[c] as i32).abs() <= TOLERANCE)
}

/// The page's background: the most common color (in coarse bins) along a
/// thin frame at the edges, averaged within its bin.
pub(crate) fn background(image: &RgbaImage) -> [u8; 3] {
    let (w, h) = image.dimensions();
    let mut count = vec![0u32; 4096];
    let mut sum = vec![[0u64; 3]; 4096];
    let mut add = |x: u32, y: u32| {
        let p = image.get_pixel(x, y).0;
        let bin = ((p[0] as usize >> 4) << 8) | ((p[1] as usize >> 4) << 4) | (p[2] as usize >> 4);
        count[bin] += 1;
        for c in 0..3 {
            sum[bin][c] += p[c] as u64;
        }
    };
    let frame = 2.min(w).min(h);
    for y in 0..frame {
        for x in 0..w {
            add(x, y);
            add(x, h - 1 - y);
        }
    }
    for x in 0..frame {
        for y in 0..h {
            add(x, y);
            add(w - 1 - x, y);
        }
    }
    let (bin, &n) = count.iter().enumerate().max_by_key(|&(_, n)| *n).unwrap_or((0, &0));
    if n == 0 {
        return [255, 255, 255];
    }
    let avg = |c: usize| (sum[bin][c] / n as u64) as u8;
    [avg(0), avg(1), avg(2)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn page(w: u32, h: u32, bg: [u8; 3], content: Rect, ink: [u8; 3]) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let inside = x >= content.x && x < content.right() && y >= content.y && y < content.bottom();
            let c = if inside { ink } else { bg };
            Rgba([c[0], c[1], c[2], 255])
        })
    }

    #[test]
    fn crops_white_and_black_borders() {
        let content = Rect::new(20, 30, 150, 200);
        assert_eq!(content_bounds(&page(200, 260, [255; 3], content, [10, 20, 30])), content);
        assert_eq!(content_bounds(&page(200, 260, [0; 3], content, [200, 180, 90])), content);
        // A colored border, slightly noisy.
        let mut image = page(200, 260, [30, 90, 200], content, [250; 3]);
        image.put_pixel(5, 5, Rgba([0, 0, 0, 255]));
        image.put_pixel(195, 100, Rgba([255, 255, 0, 255]));
        image.put_pixel(100, 250, Rgba([40, 100, 215, 255]));
        assert_eq!(content_bounds(&image), content);
    }

    #[test]
    fn never_crops_more_than_a_fifth() {
        let image = page(100, 100, [255; 3], Rect::new(45, 45, 10, 10), [0; 3]);
        assert_eq!(content_bounds(&image), Rect::new(20, 20, 60, 60));
        let blank = page(100, 50, [255; 3], Rect::default(), [0; 3]);
        assert_eq!(content_bounds(&blank), Rect::new(20, 10, 60, 30));
    }

    #[test]
    fn full_bleed_is_untouched() {
        let image = RgbaImage::from_fn(120, 90, |x, y| Rgba([(x * 2) as u8, (y * 2) as u8, 128, 255]));
        assert_eq!(content_bounds(&image), Rect::new(0, 0, 120, 90));
    }
}
