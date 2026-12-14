//! Rectangles in page space.

/// A rectangle in page pixels: the scan's own pixels, at the page's
/// resolution ([`Djvu::page_dpi`](crate::Djvu::page_dpi)). The origin is
/// the top-left corner of the page as shown, after its rotation; y grows
/// down. At a render scale of `s`, multiply by `s` to get bitmap pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect { x, y, width, height }
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn is_empty(&self) -> bool {
        !(self.width > 0.0 && self.height > 0.0)
    }

    /// The smallest rectangle holding both.
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(x, y, self.right().max(other.right()) - x, self.bottom().max(other.bottom()) - y)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    /// Every coordinate multiplied by `factor` (page pixels to bitmap
    /// pixels, say).
    pub fn scale(&self, factor: f32) -> Rect {
        Rect::new(self.x * factor, self.y * factor, self.width * factor, self.height * factor)
    }

    /// How far the point is from the rectangle, 0 inside it.
    pub(crate) fn distance(&self, x: f32, y: f32) -> (f32, f32) {
        ((self.x - x).max(x - self.right()).max(0.0), (self.y - y).max(y - self.bottom()).max(0.0))
    }
}

/// The union of all rectangles, `None` if there are none.
pub(crate) fn union_all<'a>(rects: impl IntoIterator<Item = &'a Rect>) -> Option<Rect> {
    rects.into_iter().fold(None, |acc: Option<Rect>, r| Some(acc.map_or(*r, |a| a.union(r))))
}
