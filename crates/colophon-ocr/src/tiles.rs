//! Cutting large or oddly shaped images into tiles for text detection.
//!
//! The detection network takes one fixed size (600 by 800 pixels) and ocrs
//! stretches every image to it. A page rendered about 1600 pixels tall
//! shrinks by half, which works well. Shrunk much more (a two-page spread
//! scanned as one page, a tall strip, a page rendered very large), the word
//! boxes get coarse and cut off what hangs below the line: "y" reads as
//! "v". Such images are detected in overlapping tiles, each shrunk at most
//! [`MAX_SHRINK`] times; the lines are then read from the whole image.
//!
//! Each tile answers for a core, and the cores split the image without
//! overlap: a word belongs to the tile whose core holds its center. A tile
//! reaches an eighth of its core past each inner edge, so a word up to a
//! quarter of a core wide (or tall) lies whole in the tile that keeps it.

/// The most the detector's input may shrink an image or a tile, on either
/// axis. A page 1600 pixels tall shrinks 2 times and reads well; at 2.8
/// times across, "y" already read as "v".
const MAX_SHRINK: f32 = 2.5;

/// How far a tile reaches past its core, as a share of the core.
const MARGIN: f32 = 1.0 / 8.0;

/// A part of the image to detect words in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Tile {
    /// What the detector sees, in pixels of the image.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// The core, as `[left, top, right, bottom]`, open past the image's
    /// edges (infinite) so that the cores split the whole plane.
    core: [f32; 4],
}

impl Tile {
    /// Whether a word centered at this point, in pixels of the image,
    /// belongs to this tile.
    pub fn owns(&self, x: f32, y: f32) -> bool {
        let [left, top, right, bottom] = self.core;
        x >= left && x < right && y >= top && y < bottom
    }
}

/// The tiles for an image of this size, given the detector's input size.
/// A single tile, the whole image, when it doesn't shrink too much.
pub(crate) fn tiles(width: u32, height: u32, detector: (u32, u32)) -> Vec<Tile> {
    // Enough pieces along a side that each tile, margins included, stays
    // within the limit.
    let count = |size: u32, input: u32| {
        let limit = input.max(1) as f32 * MAX_SHRINK;
        if size as f32 <= limit { 1 } else { (size as f32 * (1.0 + 2.0 * MARGIN) / limit).ceil() as u32 }
    };
    let (nx, ny) = (count(width, detector.0), count(height, detector.1));
    let mut out = Vec::with_capacity((nx * ny) as usize);
    for j in 0..ny {
        let (top, bottom, y0, y1) = span(height, j, ny);
        for i in 0..nx {
            let (left, right, x0, x1) = span(width, i, nx);
            out.push(Tile {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
                core: [left, top, right, bottom],
            });
        }
    }
    out
}

/// Piece `i` of `n` along a side of `size` pixels: its core (open at the
/// ends of the side) and the tile's extent, the core plus [`MARGIN`] on
/// each side that has a neighbour.
fn span(size: u32, i: u32, n: u32) -> (f32, f32, u32, u32) {
    let at = |k: u32| (size as u64 * k as u64 / n as u64) as u32;
    let (start, end) = (at(i), at(i + 1));
    let margin = if n > 1 { ((end - start) as f32 * MARGIN) as u32 } else { 0 };
    let core_start = if i == 0 { f32::NEG_INFINITY } else { start as f32 };
    let core_end = if i + 1 == n { f32::INFINITY } else { end as f32 };
    (core_start, core_end, start.saturating_sub(margin), (end + margin).min(size))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETECTOR: (u32, u32) = (600, 800);

    /// Every point of the image belongs to exactly one tile, and that tile
    /// holds the point with room around it.
    fn check_partition(width: u32, height: u32) {
        let tiles = tiles(width, height, DETECTOR);
        for tile in &tiles {
            assert!(tile.x + tile.width <= width && tile.y + tile.height <= height, "{tile:?}");
            assert!(tile.width > 0 && tile.height > 0);
        }
        let step = 7.3;
        let mut y = 0.0;
        while y < height as f32 {
            let mut x = 0.0;
            while x < width as f32 {
                let owners: Vec<_> = tiles.iter().filter(|t| t.owns(x, y)).collect();
                assert_eq!(owners.len(), 1, "({x}, {y}) in {width}x{height}");
                let t = owners[0];
                assert!(x >= t.x as f32 && x <= (t.x + t.width) as f32);
                assert!(y >= t.y as f32 && y <= (t.y + t.height) as f32);
                x += step;
            }
            y += step;
        }
    }

    #[test]
    fn a_page_rendered_for_reading_is_one_tile() {
        for (w, h) in [(1138, 1602), (1240, 1754), (600, 800), (300, 200), (1, 1)] {
            let tiles = tiles(w, h, DETECTOR);
            assert_eq!(tiles.len(), 1, "{w}x{h}");
            assert_eq!((tiles[0].x, tiles[0].y, tiles[0].width, tiles[0].height), (0, 0, w, h));
            // Words may poke past the image's edges: they still belong.
            assert!(tiles[0].owns(-3.0, h as f32 + 2.0));
        }
    }

    #[test]
    fn a_spread_is_cut_down_the_middle_with_overlap() {
        let tiles = tiles(2276, 1602, DETECTOR);
        assert_eq!(tiles.len(), 2);
        let (left, right) = (tiles[0], tiles[1]);
        assert_eq!((left.x, left.width), (0, 1138 + 1138 / 8));
        assert_eq!((right.x, right.width), (1138 - 1138 / 8, 1138 + 1138 / 8));
        assert_eq!(left.height, 1602);
        assert!(left.owns(1137.9, 10.0) && !left.owns(1138.0, 10.0) && right.owns(1138.0, 10.0));
        check_partition(2276, 1602);
    }

    #[test]
    fn tall_and_large_images_are_cut_in_rows_and_grids() {
        assert_eq!(tiles(1138, 3100, DETECTOR).len(), 2);
        assert_eq!(tiles(2267, 3164, DETECTOR).len(), 4);
        // Each tile, margins included, shrinks at most MAX_SHRINK times.
        for (w, h) in [(5000, 7000), (2864, 174), (1501, 2001), (1138, 3204)] {
            for tile in tiles(w, h, DETECTOR) {
                assert!(tile.width as f32 <= 600.0 * MAX_SHRINK, "{w}x{h}: {tile:?}");
                assert!(tile.height as f32 <= 800.0 * MAX_SHRINK, "{w}x{h}: {tile:?}");
            }
        }
        check_partition(1138, 3204);
        check_partition(2267, 3164);
        check_partition(4001, 299);
    }
}
