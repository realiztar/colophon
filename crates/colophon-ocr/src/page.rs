//! What recognition finds on a page: lines of words with their boxes.
//!
//! ocrs gives each line as a sequence of characters, spaces included, each
//! with an approximate box. Here they become words (split at spaces), lines
//! with their text, and boxes both in pixels and as fractions of the image,
//! so that the app can place them on the page at any zoom.

use std::ops::Range;

/// A rectangle with the origin at the top left of the image and y growing
/// down. In pixels of the image recognized, or in fractions of its width
/// and height (0 to 1), depending on the field.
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

    /// The overlap of both, empty (zero size) if they don't overlap.
    pub fn intersect(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let w = (self.right().min(other.right()) - x).max(0.0);
        let h = (self.bottom().min(other.bottom()) - y).max(0.0);
        Rect::new(x, y, w, h)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    fn area(&self) -> f32 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    /// x and widths multiplied by `sx`, y and heights by `sy`: pixels of
    /// the image to points of a PDF page, say, or to pixels at another zoom.
    pub fn scale(&self, sx: f32, sy: f32) -> Rect {
        Rect::new(self.x * sx, self.y * sy, self.width * sx, self.height * sy)
    }
}

/// The union of all rectangles, `None` if there are none.
fn union_all<'a>(rects: impl IntoIterator<Item = &'a Rect>) -> Option<Rect> {
    rects.into_iter().fold(None, |acc: Option<Rect>, r| Some(acc.map_or(*r, |a| a.union(r))))
}

/// A word: the characters between two spaces.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// Its box in pixels of the image recognized. It spans the height of
    /// the line where the word sits, not just its letters.
    pub rect: Rect,
    /// The same box as fractions of the image's width and height (0 to 1).
    /// When the image is a whole page rendered without extra rotation,
    /// multiplying by the page size in points gives page points.
    pub frac: Rect,
    /// One box per `char` of `text`, in pixels, for selecting part of a
    /// word. Approximate: recognition says where each character starts
    /// along the line, so each box runs from there to where the next one
    /// starts, over the line's height.
    pub chars: Vec<Rect>,
    /// Where the word is in [`Page::text`], in bytes.
    pub range: Range<usize>,
}

/// A line of text, in reading order on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The words joined by single spaces.
    pub text: String,
    /// The union of the words' boxes, in pixels.
    pub rect: Rect,
    /// The same box as fractions of the image's width and height.
    pub frac: Rect,
    /// Left to right; never empty.
    pub words: Vec<Word>,
}

/// The text recognized on one image.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// The image's size in pixels; fractions are relative to it.
    pub width: u32,
    pub height: u32,
    /// In reading order: top to bottom, column by column.
    pub lines: Vec<Line>,
    text: String,
}

impl Page {
    /// The plain text: words joined by spaces, lines by newlines. Each
    /// [`Word::range`] points into it, so a match found here maps back to
    /// the boxes of its words.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether nothing was recognized (a picture with no text, a blank
    /// page).
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// All the words, in reading order.
    pub fn words(&self) -> impl Iterator<Item = &Word> {
        self.lines.iter().flat_map(|line| &line.words)
    }

    /// The word whose box holds the point (in pixels), for a tap.
    pub fn word_at(&self, x: f32, y: f32) -> Option<&Word> {
        self.words().find(|w| w.rect.contains(x, y))
    }

    /// The words that overlap a byte range of [`Page::text`] (a search
    /// hit, say), in order.
    pub fn words_in(&self, range: Range<usize>) -> impl Iterator<Item = &Word> {
        self.words().filter(move |w| w.range.start < range.end && range.start < w.range.end)
    }

    /// A box in pixels as fractions of the image's width and height.
    pub fn fraction(&self, rect: &Rect) -> Rect {
        fraction(rect, self.width, self.height)
    }
}

fn fraction(rect: &Rect, width: u32, height: u32) -> Rect {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let x = (rect.x / w).clamp(0.0, 1.0);
    let y = (rect.y / h).clamp(0.0, 1.0);
    let right = (rect.right() / w).clamp(0.0, 1.0);
    let bottom = (rect.bottom() / h).clamp(0.0, 1.0);
    Rect::new(x, y, right - x, bottom - y)
}

/// A character as recognition gives it: a line is a sequence of these,
/// spaces included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RawChar {
    pub ch: char,
    /// In pixels of the image.
    pub rect: Rect,
}

/// Builds a page from recognized lines, already in reading order.
///
/// Words are the runs of characters between spaces. Boxes are clipped to
/// the image. Two kinds of lines are dropped, nearly always specks taken
/// for text, with nothing in them to search or select:
///
/// - lines with no letter or digit (a lone "." or "|", a rule, an
///   ornament);
/// - lines lying mostly inside a bigger line: a piece of it (the start of
///   a word, a descender) that detection found a second time, read as a
///   stray "6" under the real line.
pub(crate) fn build_page(width: u32, height: u32, raw_lines: &[Vec<RawChar>]) -> Page {
    let bounds = Rect::new(0.0, 0.0, width as f32, height as f32);
    let line_boxes: Vec<Rect> = raw_lines
        .iter()
        .map(|line| {
            let chars = line.iter().filter(|c| !c.ch.is_whitespace()).map(|c| clip(&c.rect, &bounds));
            chars.reduce(|a, b| a.union(&b)).unwrap_or_default()
        })
        .collect();
    let mut text = String::new();
    let mut lines = Vec::new();
    for (i, raw) in raw_lines.iter().enumerate() {
        let words = split_words(raw);
        if !words.iter().any(|w| w.iter().any(|c| c.ch.is_alphanumeric())) || is_fragment(i, &line_boxes) {
            continue;
        }
        if !lines.is_empty() {
            text.push('\n');
        }
        let line_start = text.len();
        let mut line_words = Vec::with_capacity(words.len());
        for (i, chars) in words.iter().enumerate() {
            if i > 0 {
                text.push(' ');
            }
            let start = text.len();
            text.extend(chars.iter().map(|c| c.ch));
            let boxes: Vec<Rect> = chars.iter().map(|c| clip(&c.rect, &bounds)).collect();
            let rect = union_all(&boxes).unwrap_or_default();
            line_words.push(Word {
                text: text[start..].to_string(),
                rect,
                frac: fraction(&rect, width, height),
                chars: boxes,
                range: start..text.len(),
            });
        }
        let rect = union_all(line_words.iter().map(|w| &w.rect)).unwrap_or_default();
        lines.push(Line {
            text: text[line_start..].to_string(),
            rect,
            frac: fraction(&rect, width, height),
            words: line_words,
        });
    }
    Page { width, height, lines, text }
}

/// Whether line `i` lies mostly (half its area or more) inside a bigger
/// line.
fn is_fragment(i: usize, boxes: &[Rect]) -> bool {
    let line = &boxes[i];
    let area = line.area();
    boxes
        .iter()
        .enumerate()
        .any(|(j, other)| j != i && other.area() > area && line.intersect(other).area() >= 0.5 * area)
}

/// The words of a line: runs of non-space characters, in order.
fn split_words(line: &[RawChar]) -> Vec<&[RawChar]> {
    line.split(|c| c.ch.is_whitespace()).filter(|w| !w.is_empty()).collect()
}

/// The part of `rect` inside `bounds`, empty (zero size, at the nearest
/// edge) if they don't overlap.
fn clip(rect: &Rect, bounds: &Rect) -> Rect {
    let x = rect.x.clamp(bounds.x, bounds.right());
    let y = rect.y.clamp(bounds.y, bounds.bottom());
    let right = rect.right().clamp(x, bounds.right());
    let bottom = rect.bottom().clamp(y, bounds.bottom());
    Rect::new(x, y, right - x, bottom - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of text as recognition would give it: characters 10 px wide
    /// from `x`, the line `y` to `y + 20`.
    fn raw_line(text: &str, x: f32, y: f32) -> Vec<RawChar> {
        text.chars()
            .enumerate()
            .map(|(i, ch)| RawChar { ch, rect: Rect::new(x + 10.0 * i as f32, y, 10.0, 20.0) })
            .collect()
    }

    fn close(a: &Rect, b: &Rect) -> bool {
        [(a.x, b.x), (a.y, b.y), (a.width, b.width), (a.height, b.height)]
            .iter()
            .all(|(p, q)| (p - q).abs() < 1e-5)
    }

    #[test]
    fn union_and_contains() {
        let a = Rect::new(10.0, 10.0, 20.0, 10.0);
        let b = Rect::new(25.0, 5.0, 10.0, 10.0);
        assert_eq!(a.union(&b), Rect::new(10.0, 5.0, 25.0, 15.0));
        assert!(a.contains(10.0, 20.0));
        assert!(!a.contains(31.0, 15.0));
        assert!(Rect::new(1.0, 1.0, 0.0, 5.0).is_empty());
        assert_eq!(union_all(&[]), None);
        assert_eq!(a.scale(0.5, 2.0), Rect::new(5.0, 20.0, 10.0, 20.0));
        assert_eq!(a.intersect(&b), Rect::new(25.0, 10.0, 5.0, 5.0));
        assert!(a.intersect(&Rect::new(50.0, 50.0, 5.0, 5.0)).is_empty());
    }

    #[test]
    fn clipping_to_the_image() {
        let bounds = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(clip(&Rect::new(-5.0, 40.0, 20.0, 20.0), &bounds), Rect::new(0.0, 40.0, 15.0, 10.0));
        assert_eq!(clip(&Rect::new(10.0, 10.0, 5.0, 5.0), &bounds), Rect::new(10.0, 10.0, 5.0, 5.0));
        let outside = clip(&Rect::new(120.0, 10.0, 5.0, 5.0), &bounds);
        assert!(outside.is_empty());
        assert_eq!(outside.x, 100.0);
    }

    #[test]
    fn fractions_of_the_image() {
        let r = fraction(&Rect::new(50.0, 25.0, 100.0, 50.0), 200, 100);
        assert_eq!(r, Rect::new(0.25, 0.25, 0.5, 0.5));
        // Clamped to 0..1, so a box hanging off the edge stays on the page.
        let r = fraction(&Rect::new(-20.0, 90.0, 60.0, 30.0), 200, 100);
        assert!(close(&r, &Rect::new(0.0, 0.9, 0.2, 0.1)));
        // An empty image gives no division by zero.
        let r = fraction(&Rect::new(0.0, 0.0, 1.0, 1.0), 0, 0);
        assert!(r.x.is_finite() && r.width.is_finite());
    }

    #[test]
    fn words_split_at_spaces() {
        let page = build_page(400, 100, &[raw_line("  Call me  Ishmael. ", 0.0, 10.0)]);
        let line = &page.lines[0];
        let words: Vec<&str> = line.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(words, ["Call", "me", "Ishmael."]);
        // The line text has single spaces, whatever recognition put.
        assert_eq!(line.text, "Call me Ishmael.");
        // "Call" is characters 2 to 5 of the raw line: x from 20 to 60.
        assert_eq!(line.words[0].rect, Rect::new(20.0, 10.0, 40.0, 20.0));
        assert_eq!(line.words[0].chars.len(), 4);
        assert_eq!(line.words[0].chars[1], Rect::new(30.0, 10.0, 10.0, 20.0));
        // "Ishmael." starts after two spaces, at character 11.
        assert_eq!(line.words[2].rect.x, 110.0);
        assert_eq!(line.rect, Rect::new(20.0, 10.0, 170.0, 20.0));
    }

    #[test]
    fn lines_keep_their_order_and_text_offsets_match() {
        let raw = [
            raw_line("It was the best", 0.0, 0.0),
            raw_line(".", 50.0, 25.0),
            raw_line("of times,", 0.0, 50.0),
            raw_line("", 0.0, 70.0),
            raw_line("7", 90.0, 80.0),
        ];
        let page = build_page(200, 100, &raw);
        assert_eq!(page.text(), "It was the best\nof times,\n7");
        let lines: Vec<&str> = page.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(lines, ["It was the best", "of times,", "7"]);
        for word in page.words() {
            assert_eq!(&page.text()[word.range.clone()], word.text);
            assert_eq!(word.chars.len(), word.text.chars().count());
        }
        let hit = page.text().find("best\nof").unwrap();
        let found: Vec<&str> = page.words_in(hit..hit + 7).map(|w| w.text.as_str()).collect();
        assert_eq!(found, ["best", "of"]);
    }

    #[test]
    fn pieces_of_a_line_found_twice_are_dropped() {
        let mut fragment = raw_line("6", 2.0, 5.0);
        fragment[0].rect.height = 8.0;
        let raw = [
            raw_line("in my purse,", 0.0, 0.0),
            fragment,
            // Lines set tight overlap a little: both stay.
            raw_line("I thought I would", 0.0, 16.0),
            // A page number, alone at the foot of the page, stays.
            raw_line("7", 60.0, 80.0),
        ];
        let page = build_page(200, 100, &raw);
        assert_eq!(page.text(), "in my purse,\nI thought I would\n7");
    }

    #[test]
    fn word_boxes_as_fractions() {
        let page = build_page(200, 100, &[raw_line("ab cd", 100.0, 50.0)]);
        let word = &page.lines[0].words[1];
        assert_eq!(word.rect, Rect::new(130.0, 50.0, 20.0, 20.0));
        assert!(close(&word.frac, &Rect::new(0.65, 0.5, 0.1, 0.2)));
        assert!(close(&page.lines[0].frac, &Rect::new(0.5, 0.5, 0.25, 0.2)));
        assert_eq!(page.word_at(135.0, 60.0).map(|w| w.text.as_str()), Some("cd"));
        assert_eq!(page.word_at(10.0, 10.0), None);
        assert!(close(&page.fraction(&word.rect), &word.frac));
    }

    #[test]
    fn non_ascii_text_keeps_byte_ranges_right() {
        // The models only produce ASCII today, but nothing here assumes it.
        let page = build_page(300, 40, &[raw_line("niño über", 0.0, 0.0)]);
        let words: Vec<_> = page.words().collect();
        assert_eq!(&page.text()[words[1].range.clone()], "über");
        assert_eq!(words[0].chars.len(), 4);
    }

    #[test]
    fn nothing_recognized() {
        let page = build_page(100, 100, &[]);
        assert!(page.is_empty());
        assert_eq!(page.text(), "");
        assert_eq!(page.words().count(), 0);
    }
}
