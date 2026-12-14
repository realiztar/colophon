//! Panel detection for the guided view: a recursive XY-cut along gutters.
//!
//! The page is reduced to a coarse ink mask (anything not the background
//! color). Bands of empty rows split it into strips, read top to bottom;
//! strips without such bands are split by empty columns, read in the page's
//! direction. Each piece is split again the same way until nothing splits.

use image::RgbaImage;

use crate::crop::{Rect, background, is_bg, noise_allowance};
use crate::info::Direction;

/// Longest side of the ink mask; gutters survive at this size.
const MASK_SIZE: u32 = 800;

/// Recursion limit; real pages need three or four levels.
const MAX_DEPTH: usize = 12;

/// Pieces smaller than this share of the page are merged into a neighbor
/// (captions, sound effects, stray marks).
const MIN_AREA: f64 = 0.015;
const MIN_SIDE: f64 = 0.06;

/// Panels in reading order: rows top to bottom, and within a row left to
/// right (`Ltr`) or right to left (`Rtl`). The whole page when no gutters are
/// found.
pub fn panels(image: &RgbaImage, direction: Direction) -> Vec<Rect> {
    let (w, h) = image.dimensions();
    let full = Rect::new(0, 0, w, h);
    if w < 16 || h < 16 {
        return vec![full];
    }
    let mask = Mask::new(image);
    let min_gap = (w.min(h) / 200).max(3).div_ceil(mask.scale).max(1);
    let mut found = Vec::new();
    split(&mask, Rect::new(0, 0, mask.w, mask.h), direction, min_gap, 0, &mut found);

    let mut rects: Vec<Rect> = found.iter().map(|r| refine(image, &mask, mask.to_image(r, w, h))).collect();
    merge_small(&mut rects, w, h);
    if rects.len() <= 1 { vec![full] } else { rects }
}

/// Coarse ink mask: a cell is ink when any of its pixels is not background.
struct Mask {
    w: u32,
    h: u32,
    scale: u32,
    bg: [u8; 3],
    ink: Vec<bool>,
}

impl Mask {
    fn new(image: &RgbaImage) -> Mask {
        let (iw, ih) = image.dimensions();
        let scale = iw.max(ih).div_ceil(MASK_SIZE).max(1);
        let (w, h) = (iw.div_ceil(scale), ih.div_ceil(scale));
        let bg = background(image);
        let mut ink = vec![false; (w * h) as usize];
        for (x, y, p) in image.enumerate_pixels() {
            if !is_bg(p.0, bg) {
                ink[((y / scale) * w + x / scale) as usize] = true;
            }
        }
        Mask { w, h, scale, bg, ink }
    }

    fn at(&self, x: u32, y: u32) -> bool {
        self.ink[(y * self.w + x) as usize]
    }

    fn row_ink(&self, y: u32, r: &Rect) -> u32 {
        (r.x..r.right()).filter(|&x| self.at(x, y)).count() as u32
    }

    fn col_ink(&self, x: u32, r: &Rect) -> u32 {
        (r.y..r.bottom()).filter(|&y| self.at(x, y)).count() as u32
    }

    fn to_image(&self, r: &Rect, w: u32, h: u32) -> Rect {
        let x = (r.x * self.scale).min(w);
        let y = (r.y * self.scale).min(h);
        let right = (r.right() * self.scale).min(w);
        let bottom = (r.bottom() * self.scale).min(h);
        Rect::new(x, y, right - x, bottom - y)
    }
}

/// Moves the edges of a rectangle found on the mask onto the ink, at most
/// one mask cell per side.
fn refine(image: &RgbaImage, mask: &Mask, mut r: Rect) -> Rect {
    let ink = |x: u32, y: u32| !is_bg(image.get_pixel(x, y).0, mask.bg);
    let row_empty =
        |y: u32, r: &Rect| (r.x..r.right()).filter(|&x| ink(x, y)).count() as u32 <= noise_allowance(r.width);
    let col_empty = |x: u32, r: &Rect| {
        (r.y..r.bottom()).filter(|&y| ink(x, y)).count() as u32 <= noise_allowance(r.height)
    };
    for _ in 1..mask.scale {
        if r.height > 1 && row_empty(r.y, &r) {
            r.y += 1;
            r.height -= 1;
        }
        if r.height > 1 && row_empty(r.bottom() - 1, &r) {
            r.height -= 1;
        }
        if r.width > 1 && col_empty(r.x, &r) {
            r.x += 1;
            r.width -= 1;
        }
        if r.width > 1 && col_empty(r.right() - 1, &r) {
            r.width -= 1;
        }
    }
    r
}

fn split(mask: &Mask, region: Rect, direction: Direction, min_gap: u32, depth: usize, out: &mut Vec<Rect>) {
    let Some(region) = trim(mask, region) else {
        return;
    };
    if depth >= MAX_DEPTH {
        out.push(region);
        return;
    }
    let allow_row = noise_allowance(region.width);
    let rows: Vec<bool> =
        (region.y..region.bottom()).map(|y| mask.row_ink(y, &region) <= allow_row).collect();
    let row_bands = bands(&rows, min_gap);
    if row_bands.len() > 1 {
        for (start, end) in row_bands {
            let band = Rect::new(region.x, region.y + start, region.width, end - start);
            split(mask, band, direction, min_gap, depth + 1, out);
        }
        return;
    }
    let allow_col = noise_allowance(region.height);
    let cols: Vec<bool> = (region.x..region.right()).map(|x| mask.col_ink(x, &region) <= allow_col).collect();
    let mut col_bands = bands(&cols, min_gap);
    if col_bands.len() > 1 {
        if direction == Direction::Rtl {
            col_bands.reverse();
        }
        for (start, end) in col_bands {
            let band = Rect::new(region.x + start, region.y, end - start, region.height);
            split(mask, band, direction, min_gap, depth + 1, out);
        }
        return;
    }
    out.push(region);
}

/// Shrinks a region to its ink, ignoring nearly empty edge lines.
fn trim(mask: &Mask, mut r: Rect) -> Option<Rect> {
    let allow_row = noise_allowance(r.width);
    while r.height > 0 && mask.row_ink(r.y, &r) <= allow_row {
        r.y += 1;
        r.height -= 1;
    }
    while r.height > 0 && mask.row_ink(r.bottom() - 1, &r) <= allow_row {
        r.height -= 1;
    }
    let allow_col = noise_allowance(r.height);
    while r.width > 0 && mask.col_ink(r.x, &r) <= allow_col {
        r.x += 1;
        r.width -= 1;
    }
    while r.width > 0 && mask.col_ink(r.right() - 1, &r) <= allow_col {
        r.width -= 1;
    }
    (r.width > 0 && r.height > 0).then_some(r)
}

/// Runs of non-empty lines separated by at least `min_gap` empty lines, as
/// `(start, end)` offsets. Shorter gaps don't split.
fn bands(empty: &[bool], min_gap: u32) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut start = None;
    // One past the last ink line seen.
    let mut end = 0;
    for (i, &is_empty) in empty.iter().enumerate() {
        if is_empty {
            continue;
        }
        let i = i as u32;
        match start {
            None => start = Some(i),
            Some(s) if i - end >= min_gap => {
                out.push((s, end));
                start = Some(i);
            }
            Some(_) => {}
        }
        end = i + 1;
    }
    if let Some(s) = start {
        out.push((s, end));
    }
    out
}

/// Merges pieces too small to be panels into the nearest neighbor in reading
/// order.
fn merge_small(rects: &mut Vec<Rect>, w: u32, h: u32) {
    let page_area = w as f64 * h as f64;
    let is_small = |r: &Rect| {
        (r.area() as f64) < page_area * MIN_AREA
            || (r.width as f64) < w as f64 * MIN_SIDE
            || (r.height as f64) < h as f64 * MIN_SIDE
    };
    while rects.len() > 1 {
        let Some(i) = rects.iter().position(is_small) else {
            break;
        };
        let small = rects[i];
        let before = i.checked_sub(1).map(|j| (j, distance(&small, &rects[j])));
        let after = rects.get(i + 1).map(|r| (i + 1, distance(&small, r)));
        let target = match (before, after) {
            (Some(b), Some(a)) => {
                if a.1 < b.1 {
                    a.0
                } else {
                    b.0
                }
            }
            (Some(b), None) => b.0,
            (None, Some(a)) => a.0,
            (None, None) => break,
        };
        rects[target] = rects[target].union(&small);
        rects.remove(i);
    }
}

/// Gap between two rectangles (0 when they touch or overlap).
fn distance(a: &Rect, b: &Rect) -> u32 {
    let dx = b.x.saturating_sub(a.right()).max(a.x.saturating_sub(b.right()));
    let dy = b.y.saturating_sub(a.bottom()).max(a.y.saturating_sub(b.bottom()));
    dx.max(dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_split_on_wide_gaps() {
        let e = |s: &str| s.chars().map(|c| c == '.').collect::<Vec<_>>();
        assert_eq!(bands(&e("xxx...xx"), 3), [(0, 3), (6, 8)]);
        assert_eq!(bands(&e("xxx..xx"), 3), [(0, 7)]);
        assert_eq!(bands(&e("x...x...x"), 2), [(0, 1), (4, 5), (8, 9)]);
        assert_eq!(bands(&e("xx.."), 2), [(0, 2)]);
    }

    #[test]
    fn small_pieces_merge() {
        let mut rects =
            vec![Rect::new(0, 0, 100, 100), Rect::new(0, 110, 100, 3), Rect::new(0, 200, 100, 100)];
        merge_small(&mut rects, 100, 300);
        assert_eq!(rects, [Rect::new(0, 0, 100, 113), Rect::new(0, 200, 100, 100)]);
    }
}
