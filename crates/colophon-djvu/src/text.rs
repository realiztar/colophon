//! The hidden text layer: what an OCR program read on the page, with the
//! box of every line and word (and, in some files, every character).
//!
//! DjVu keeps the text as a tree of zones (page, column, region,
//! paragraph, line, word, character) in reading order. Each line becomes a
//! [`TextRun`]: its words joined by spaces, each character with a box.
//! Characters get their own zone's box when the file has character zones,
//! and an equal share of their word's box otherwise.

use std::ops::Range;
use std::sync::Arc;

use djvu_rs::{Rotation, TextLayer, TextZone, TextZoneKind};

use crate::document::Djvu;
use crate::error::{Error, Result};
use crate::geom::{Rect, union_all};

/// The text of one line, with the box of every character.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub text: String,
    /// Bounds of the whole run.
    pub rect: Rect,
    /// One box per `char` of `text`, in order (`text.chars().count()`
    /// boxes); a space's box is the gap between its words.
    pub chars: Vec<Rect>,
    /// The line, counting from 0 in reading order.
    pub line: usize,
}

impl TextRun {
    /// The character whose box holds the point, as a char index.
    pub fn char_at(&self, x: f32, y: f32) -> Option<usize> {
        self.chars.iter().position(|r| r.contains(x, y))
    }

    /// The bounds of a range of characters (char indices), for highlights.
    pub fn range_rect(&self, chars: Range<usize>) -> Option<Rect> {
        union_all(self.chars.get(chars.start..chars.end.min(self.chars.len()))?)
    }

    /// The byte offset in `text` of a char index (the text length past the
    /// end), for slicing `text`.
    pub fn byte_offset(&self, char_index: usize) -> usize {
        self.text.char_indices().nth(char_index).map_or(self.text.len(), |(i, _)| i)
    }
}

/// Text picked out between two points of a page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    /// Lines separated by newlines.
    pub text: String,
    /// The boxes to highlight, one per line.
    pub rects: Vec<Rect>,
}

/// One character of the page text in reading order: a run's character, or
/// a newline put between runs (no box, no run).
#[derive(Debug, Clone, Copy)]
pub(crate) struct FlatChar {
    pub ch: char,
    pub rect: Option<Rect>,
    pub run: Option<usize>,
}

/// The text of the page, lines separated by newlines.
pub(crate) fn flat(runs: &[TextRun]) -> Vec<FlatChar> {
    let mut out = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        if i > 0 {
            out.push(FlatChar { ch: '\n', rect: None, run: None });
        }
        for (ch, rect) in run.text.chars().zip(&run.chars) {
            out.push(FlatChar { ch, rect: Some(*rect), run: Some(i) });
        }
    }
    out
}

impl Djvu {
    /// The text of a page as one run per line, in reading order, with
    /// character boxes. Empty when the page has no text layer.
    pub fn text(&self, index: usize) -> Result<Vec<TextRun>> {
        let page = self.page(index)?;
        let Some(layer) = self.text_layer(index)? else { return Ok(Vec::new()) };
        let (w, h) = (f32::from(page.width()), f32::from(page.height()));
        let mut runs = build_runs(&layer);
        for run in &mut runs {
            run.rect = turn(&run.rect, page.rotation(), w, h);
            for r in &mut run.chars {
                *r = turn(r, page.rotation(), w, h);
            }
        }
        Ok(runs)
    }

    /// The plain text of a page, lines separated by newlines.
    pub fn page_text(&self, index: usize) -> Result<String> {
        let runs = self.text(index)?;
        Ok(runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join("\n"))
    }

    /// The text from the character nearest `from` to the character nearest
    /// `to` (in page pixels), in reading order, as a reader drags across
    /// the page. A character on the line of the point is nearer than one
    /// just above or below it.
    pub fn select(&self, index: usize, from: (f32, f32), to: (f32, f32)) -> Result<Selection> {
        Ok(select(&self.text(index)?, from, to))
    }

    /// The page's text layer, with its boxes in the page as scanned (before
    /// its rotation).
    fn text_layer(&self, index: usize) -> Result<Option<Arc<TextLayer>>> {
        self.page(index)?
            .text_layer_shared()
            .map_err(|e| Error::Invalid(format!("the text of page {}: {e}", index + 1)))
    }
}

/// A rectangle of the page as scanned (`w` × `h`), as shown after its
/// rotation.
fn turn(r: &Rect, rotation: Rotation, w: f32, h: f32) -> Rect {
    match rotation {
        Rotation::None => *r,
        // The top of the scan goes to the left.
        Rotation::Ccw90 => Rect::new(r.y, w - r.right(), r.height, r.width),
        Rotation::Rot180 => Rect::new(w - r.right(), h - r.bottom(), r.width, r.height),
        // The top of the scan goes to the right.
        Rotation::Cw90 => Rect::new(h - r.bottom(), r.x, r.height, r.width),
    }
}

/// A word: its characters and their boxes.
#[derive(Debug, Default)]
struct Word {
    text: String,
    chars: Vec<Rect>,
}

impl Word {
    fn rect(&self) -> Option<Rect> {
        union_all(&self.chars)
    }
}

/// A line being gathered.
struct Line {
    words: Vec<Word>,
    /// Made of words found outside any line zone.
    loose: bool,
}

fn build_runs(layer: &TextLayer) -> Vec<TextRun> {
    let mut lines = Vec::new();
    for zone in &layer.zones {
        gather(zone, &mut lines);
    }
    lines
        .into_iter()
        .filter(|line| !line.words.is_empty())
        .enumerate()
        .filter_map(|(index, line)| run(line.words, index))
        .collect()
}

/// Collects the lines of `zone` and the zones inside it, in order.
fn gather(zone: &TextZone, lines: &mut Vec<Line>) {
    match zone.kind {
        TextZoneKind::Line => {
            let words: Vec<Word> = if zone.children.iter().any(|c| c.kind == TextZoneKind::Word) {
                zone.children.iter().filter_map(word).collect()
            } else {
                word(zone).into_iter().collect()
            };
            lines.push(Line { words, loose: false });
        }
        TextZoneKind::Word | TextZoneKind::Character => {
            // A word outside any line: it joins the loose line before it
            // when the two sit side by side.
            let Some(word) = word(zone) else { return };
            let rect = word.rect();
            if let Some(line) = lines.last_mut().filter(|l| l.loose)
                && let (Some(a), Some(b)) = (line.words.last().and_then(Word::rect), rect)
                && b.y < a.bottom()
                && a.y < b.bottom()
            {
                line.words.push(word);
            } else {
                lines.push(Line { words: vec![word], loose: true });
            }
        }
        _ if zone.children.is_empty() => {
            // A page or paragraph with text but no lines inside.
            if let Some(word) = word(zone) {
                lines.push(Line { words: vec![word], loose: false });
            }
        }
        _ => {
            for child in &zone.children {
                gather(child, lines);
            }
        }
    }
}

/// A word zone (or any zone taken as one): its characters from its
/// character zones, or its text with an equal share of its box each.
fn word(zone: &TextZone) -> Option<Word> {
    let mut word = Word::default();
    if zone.children.is_empty() {
        add_text(&mut word, &zone.text, rect(zone));
    } else {
        for child in &zone.children {
            add_text(&mut word, &child.text, rect(child));
        }
    }
    (!word.text.is_empty()).then_some(word)
}

/// Adds the characters of `text` to `word`, sharing `rect` among them.
/// The separators zones carry after their text (a space, a new line, the
/// DjVu column and paragraph marks) are left out.
fn add_text(word: &mut Word, text: &str, rect: Rect) {
    let clean: String =
        text.chars().filter(|c| !c.is_control()).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    let clean = clean.trim();
    let share = rect.width / clean.chars().count().max(1) as f32;
    for (i, c) in clean.chars().enumerate() {
        word.chars.push(Rect::new(rect.x + share * i as f32, rect.y, share, rect.height));
        word.text.push(c);
    }
}

fn rect(zone: &TextZone) -> Rect {
    let r = &zone.rect;
    Rect::new(r.x as f32, r.y as f32, r.width as f32, r.height as f32)
}

/// A line of words as a run: words joined by spaces, each space boxed in
/// the gap between its words.
fn run(words: Vec<Word>, line: usize) -> Option<TextRun> {
    let mut text = String::new();
    let mut chars: Vec<Rect> = Vec::new();
    for word in words {
        if let (Some(last), Some(first)) = (chars.last(), word.chars.first()) {
            let x = last.right();
            let y = last.y.min(first.y);
            let bottom = last.bottom().max(first.bottom());
            chars.push(Rect::new(x, y, (first.x - x).max(0.0), bottom - y));
            text.push(' ');
        }
        text.push_str(&word.text);
        chars.extend(word.chars);
    }
    Some(TextRun { rect: union_all(&chars)?, text, chars, line })
}

/// The text between the characters nearest two points, in reading order,
/// and its boxes, one per run.
fn select(runs: &[TextRun], from: (f32, f32), to: (f32, f32)) -> Selection {
    // Every character, in reading order: its run and its place in it.
    let letters: Vec<(usize, usize)> =
        runs.iter().enumerate().flat_map(|(r, run)| (0..run.chars.len()).map(move |c| (r, c))).collect();
    if letters.is_empty() {
        return Selection::default();
    }
    let nearest = |(x, y): (f32, f32)| -> usize {
        let mut best = (0, f32::MAX);
        for (at, &(r, c)) in letters.iter().enumerate() {
            let (dx, dy) = runs[r].chars[c].distance(x, y);
            // A character on the same line wins over one just above or below.
            let d = dx * dx + (dy * 4.0) * (dy * 4.0);
            if d < best.1 {
                best = (at, d);
            }
        }
        best.0
    };
    let (a, b) = (nearest(from), nearest(to));
    let (first, last) = (a.min(b), a.max(b));
    let mut selection = Selection::default();
    let mut at = first;
    while at <= last {
        let (r, start) = letters[at];
        let run = &runs[r];
        // This run's characters within the selection.
        let end = (start + (last - at) + 1).min(run.chars.len());
        if at > first {
            selection.text.push('\n');
        }
        selection.text.push_str(&run.text[run.byte_offset(start)..run.byte_offset(end)]);
        if let Some(rect) = run.range_rect(start..end) {
            selection.rects.push(rect);
        }
        at += end - start;
    }
    selection
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(kind: TextZoneKind, (x, y, width, height): (u32, u32, u32, u32), text: &str) -> TextZone {
        TextZone {
            kind,
            rect: djvu_rs::text::Rect { x, y, width, height },
            text: text.into(),
            children: vec![],
        }
    }

    fn with(mut parent: TextZone, children: Vec<TextZone>) -> TextZone {
        parent.children = children;
        parent
    }

    #[test]
    fn lines_of_words_and_characters() {
        use TextZoneKind::*;
        let line = with(
            zone(Line, (10, 10, 100, 20), "ab cd\n"),
            vec![
                with(
                    zone(Word, (10, 10, 20, 20), "ab "),
                    vec![zone(Character, (10, 10, 8, 20), "a"), zone(Character, (20, 10, 10, 20), "b")],
                ),
                zone(Word, (50, 12, 40, 18), "cd\u{1f}"),
            ],
        );
        let layer = TextLayer {
            text: "ab cd\n".into(),
            zones: vec![with(zone(Page, (0, 0, 200, 200), "ab cd\n"), vec![line])],
        };
        let runs = build_runs(&layer);
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        assert_eq!(run.text, "ab cd");
        assert_eq!(run.chars.len(), 5);
        // Character zones keep their boxes; the space fills the gap; a
        // word without characters is shared out.
        assert_eq!(run.chars[1], Rect::new(20.0, 10.0, 10.0, 20.0));
        assert_eq!(run.chars[2], Rect::new(30.0, 10.0, 20.0, 20.0));
        assert_eq!(run.chars[4], Rect::new(70.0, 12.0, 20.0, 18.0));
        assert_eq!(run.rect, Rect::new(10.0, 10.0, 80.0, 20.0));
    }

    #[test]
    fn loose_words_make_lines() {
        use TextZoneKind::*;
        let page = with(
            zone(Page, (0, 0, 200, 200), ""),
            vec![
                zone(Word, (10, 10, 20, 10), "one"),
                zone(Word, (40, 11, 20, 10), "two"),
                zone(Word, (10, 40, 20, 10), "three"),
            ],
        );
        let runs = build_runs(&TextLayer { text: String::new(), zones: vec![page] });
        let texts: Vec<_> = runs.iter().map(|r| (r.text.as_str(), r.line)).collect();
        assert_eq!(texts, [("one two", 0), ("three", 1)]);
    }

    #[test]
    fn turns_boxes_with_the_page() {
        let r = Rect::new(60.0, 100.0, 160.0, 40.0);
        assert_eq!(turn(&r, Rotation::None, 600.0, 800.0), r);
        assert_eq!(turn(&r, Rotation::Ccw90, 600.0, 800.0), Rect::new(100.0, 380.0, 40.0, 160.0));
        assert_eq!(turn(&r, Rotation::Rot180, 600.0, 800.0), Rect::new(380.0, 660.0, 160.0, 40.0));
        assert_eq!(turn(&r, Rotation::Cw90, 600.0, 800.0), Rect::new(660.0, 60.0, 40.0, 160.0));
    }

    fn run_at(text: &str, x: f32, y: f32, line: usize) -> TextRun {
        let chars =
            text.chars().enumerate().map(|(i, _)| Rect::new(x + i as f32 * 10.0, y, 10.0, 12.0)).collect();
        let width = text.chars().count() as f32 * 10.0;
        TextRun { text: text.into(), rect: Rect::new(x, y, width, 12.0), chars, line }
    }

    #[test]
    fn selects_across_lines_in_reading_order() {
        let runs = [run_at("Hello world", 0.0, 0.0, 0), run_at("second line", 0.0, 20.0, 1)];
        // From the "d" of "second" back to the "w" of "world".
        let selection = select(&runs, (55.0, 25.0), (65.0, 5.0));
        assert_eq!(selection.text, "world\nsecond");
        assert_eq!(selection.rects, [Rect::new(60.0, 0.0, 50.0, 12.0), Rect::new(0.0, 20.0, 60.0, 12.0)]);
        // A click picks one character.
        assert_eq!(select(&runs, (15.0, 5.0), (15.0, 5.0)).text, "e");
        assert_eq!(select(&[], (0.0, 0.0), (1.0, 1.0)), Selection::default());
    }
}
