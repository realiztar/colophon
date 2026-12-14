//! Text with positions, from the glyphs hayro's interpreter shows.
//!
//! Every glyph comes with its Unicode text (from `/ToUnicode`, the font's
//! encoding or glyph names), its advance width and the transform that
//! places it on the page. Glyphs are grouped into lines in content order;
//! a glyph shown out of order (fallback fonts, late accents) goes back into
//! the line it sits in. Lines split into runs at wide gaps (table cells).
//! Spaces the PDF leaves out (most generators just move to the next word)
//! are added where the gap between glyphs is wide enough. Upright CJK
//! glyphs stacked one under another read as a vertical line.

use std::ops::Range;

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
    SoftMask, interpret_page,
};

use crate::document::{Pdf, interpreter_settings};
use crate::error::Result;
use crate::geom::kurbo::{self, Affine, BezPath, Point, Vec2};
use crate::geom::{Rect, union_all};
use crate::strings::is_cjk;

/// A piece of text on one line, with the box of every character.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub text: String,
    /// Bounds of the whole run.
    pub rect: Rect,
    /// One box per `char` of `text`, in order (`text.chars().count()`
    /// boxes). Boxes go from the descender to the ascender.
    pub chars: Vec<Rect>,
    /// The font size on the page, in points.
    pub font_size: f32,
    /// The line the run belongs to, counting from 0 in reading order. Runs
    /// on one line (table cells, say) share it.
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

/// Everything learned from interpreting a page once.
#[derive(Debug, Clone)]
pub(crate) struct PageText {
    pub runs: Vec<TextRun>,
    /// Share of the page covered by images (0 to 1, overlaps counted twice).
    pub image_coverage: f32,
    /// Share of the page covered by visible or invisible text boxes.
    pub text_coverage: f32,
}

/// One character of the page text in reading order: a run's character, or
/// a space or newline put between runs (no box, no run).
#[derive(Debug, Clone, Copy)]
pub(crate) struct FlatChar {
    pub ch: char,
    pub rect: Option<Rect>,
    pub run: Option<usize>,
}

impl PageText {
    /// The text of the page, runs on a line separated by spaces, lines by
    /// newlines.
    pub fn flat(&self) -> Vec<FlatChar> {
        let mut out = Vec::new();
        for (i, run) in self.runs.iter().enumerate() {
            if i > 0 {
                let prev = &self.runs[i - 1];
                if run.line != prev.line {
                    out.push(FlatChar { ch: '\n', rect: None, run: None });
                } else if !prev.text.ends_with(' ') && !run.text.starts_with(' ') {
                    out.push(FlatChar { ch: ' ', rect: None, run: None });
                }
            }
            for (ch, rect) in run.text.chars().zip(&run.chars) {
                out.push(FlatChar { ch, rect: Some(*rect), run: Some(i) });
            }
        }
        out
    }

    pub fn to_text(&self) -> String {
        let text: String = self.flat().iter().map(|c| c.ch).collect();
        let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
        lines.join("\n")
    }
}

impl Pdf {
    /// The text of a page as runs with character boxes, in reading order.
    ///
    /// Lines come in the order they start in the page's content, which is
    /// the reading order for nearly all PDFs made from documents (Word,
    /// LaTeX, InDesign...), columns included.
    pub fn text(&self, index: usize) -> Result<Vec<TextRun>> {
        Ok(self.page_text_layer(index)?.runs)
    }

    /// The plain text of a page: runs on a line joined by spaces, lines by
    /// newlines.
    pub fn page_text(&self, index: usize) -> Result<String> {
        Ok(self.page_text_layer(index)?.to_text())
    }

    /// Whether the page is a picture of text with no text layer: it is
    /// mostly covered by images and has (almost) no text. Such pages would
    /// need OCR before text can be selected or searched. False for pages
    /// that can't be read.
    pub fn is_scanned(&self, index: usize) -> bool {
        let Ok(page) = self.page_text_layer(index) else {
            return false;
        };
        let chars: usize =
            page.runs.iter().map(|r| r.text.chars().filter(|c| !c.is_whitespace()).count()).sum();
        page.image_coverage >= 0.5 && (chars < 32 || page.text_coverage < 0.01)
    }

    pub(crate) fn page_text_layer(&self, index: usize) -> Result<PageText> {
        let page = self.page(index)?;
        let (w, h) = page.render_dimensions();
        let page_box = kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
        let cache = InterpreterCache::new();
        let settings = interpreter_settings(false);
        let mut ctx =
            Context::new(page.initial_transform(true).to_kurbo(), page_box, &cache, page.xref(), settings);
        let mut device = TextDevice::new(page_box);
        interpret_page(page, &mut ctx, &mut device);

        let page_area = page_box.area().max(1.0);
        let runs = build_runs(&device.glyphs);
        let text_area: f64 = runs
            .iter()
            .map(|r| r.rect.intersect(&Rect::from_kurbo(page_box)))
            .map(|r| f64::from(r.width) * f64::from(r.height))
            .sum();
        Ok(PageText {
            runs,
            image_coverage: (device.image_area / page_area).min(1.0) as f32,
            text_coverage: (text_area / page_area).min(1.0) as f32,
        })
    }
}

/// Glyph box in glyph space (1/1000 em): from the descender to the
/// ascender. Fonts differ a little; these are typical.
const DESCENT: f64 = -200.0;
const ASCENT: f64 = 800.0;

/// A gap wider than this (in em) between glyphs is a word space.
const SPACE_GAP: f64 = 0.15;
/// A gap wider than this (in em) starts a new run on the same line.
const RUN_GAP: f64 = 3.0;
/// Moving back more than this (in em) starts a new run.
const BACK_GAP: f64 = 0.5;
/// Baselines closer than this (in em) are one line.
const LINE_SHIFT: f64 = 0.5;

/// A glyph placed on the page, as a parallelogram: `corner` + s·`along` +
/// t·`across` for s, t in 0..1.
#[derive(Debug, Clone)]
struct PlacedGlyph {
    text: String,
    /// Start and end of the glyph on the line of text (the baseline for
    /// horizontal text, the middle for vertical text).
    start: Point,
    end: Point,
    corner: Point,
    along: Vec2,
    across: Vec2,
    /// The em size on the page.
    em: f64,
    vertical: bool,
}

impl PlacedGlyph {
    fn dir(&self) -> Vec2 {
        let len = self.along.hypot();
        if len > 1e-9 { self.along / len } else { Vec2::new(1.0, 0.0) }
    }

    /// Box of the part of the glyph from `from` to `to` (0..1) along it.
    fn part_rect(&self, from: f64, to: f64) -> Rect {
        let a = self.corner + self.along * from;
        let b = self.corner + self.along * to;
        bbox(&[a, b, a + self.across, b + self.across])
    }
}

fn bbox(points: &[Point]) -> Rect {
    let mut r = kurbo::Rect::from_points(points[0], points[0]);
    for p in &points[1..] {
        r = r.union_pt(*p);
    }
    Rect::from_kurbo(r)
}

/// Collects glyphs and image areas; draws nothing.
struct TextDevice {
    glyphs: Vec<PlacedGlyph>,
    image_area: f64,
    page_box: kurbo::Rect,
}

impl TextDevice {
    fn new(page_box: kurbo::Rect) -> TextDevice {
        TextDevice { glyphs: Vec::new(), image_area: 0.0, page_box }
    }

    fn add_run(&mut self, run: &GlyphRun<'_, '_>, transform: Affine) {
        let vertical = run.writing_mode() == WritingMode::Vertical;
        for glyph in run.glyphs() {
            let Some(text) = glyph.as_unicode().and_then(clean_text) else { continue };
            let advance = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            }
            .filter(|a| a.is_finite() && *a > 0.0)
            .map_or(500.0, f64::from);
            let t = transform * glyph.transform();
            let origin = t * Point::ZERO;
            let x_axis = t * Point::new(1000.0, 0.0) - origin;
            let y_axis = t * Point::new(0.0, 1000.0) - origin;
            let em = y_axis.hypot();
            if !(em.is_finite() && em > 1e-6) {
                continue;
            }
            let placed = if vertical {
                // Flowing down the page; the box spans the glyph's width.
                let corner = t * Point::new(0.0, ASCENT);
                let along = -y_axis;
                let across = x_axis * (advance / 1000.0);
                PlacedGlyph {
                    start: corner + across * 0.5,
                    end: corner + along + across * 0.5,
                    corner,
                    along,
                    across,
                    em,
                    vertical,
                    text,
                }
            } else {
                let along = x_axis * (advance / 1000.0);
                let corner = t * Point::new(0.0, DESCENT);
                PlacedGlyph {
                    start: origin,
                    end: origin + along,
                    corner,
                    along,
                    across: y_axis * ((ASCENT - DESCENT) / 1000.0),
                    em,
                    vertical,
                    text,
                }
            };
            self.push(placed);
        }
    }

    /// Adds a glyph unless it repeats one just shown at the same spot: fake
    /// bold (the same text drawn twice, a hair apart) and fill-then-stroke
    /// text would otherwise come out doubled.
    fn push(&mut self, placed: PlacedGlyph) {
        let doubled = self
            .glyphs
            .iter()
            .rev()
            .take(64)
            .any(|g| g.text == placed.text && (g.start - placed.start).hypot() < 0.1 * placed.em);
        if !doubled {
            self.glyphs.push(placed);
        }
    }
}

impl<'a> Device<'a> for TextDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        // Invisible text counts too: it is the OCR layer of scanned PDFs.
        self.add_run(run, props.transform);
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let pixels = kurbo::Rect::new(0.0, 0.0, f64::from(image.width()), f64::from(image.height()));
        let placed = props.transform.transform_rect_bbox(pixels).intersect(self.page_box);
        if placed.width() > 0.0 && placed.height() > 0.0 {
            self.image_area += placed.area();
        }
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// The text a glyph stands for, cleaned for reading and search: control
/// characters dropped, no-break spaces made plain, ligatures spelled out.
fn clean_text(s: BfString) -> Option<String> {
    let raw = match s {
        BfString::Char(c) => c.to_string(),
        BfString::String(s) => s,
    };
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\u{A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{3000}' => out.push(' '),
            '\u{AD}' => out.push('-'),
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            '\u{FEFF}' | '\u{200B}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A run being built.
struct RunBuf {
    text: String,
    chars: Vec<Rect>,
    line: usize,
    font_size: f64,
    last: PlacedGlyph,
}

impl RunBuf {
    fn push_glyph(&mut self, g: &PlacedGlyph) {
        let n = g.text.chars().count();
        for i in 0..n {
            self.chars.push(g.part_rect(i as f64 / n as f64, (i + 1) as f64 / n as f64));
        }
        self.text.push_str(&g.text);
        self.font_size = self.font_size.max(g.em);
        self.last = g.clone();
    }

    fn finish(self) -> Option<TextRun> {
        // Runs of only spaces carry nothing.
        if self.text.trim().is_empty() {
            return None;
        }
        Some(TextRun {
            rect: union_all(&self.chars)?,
            text: self.text,
            chars: self.chars,
            font_size: self.font_size as f32,
            line: self.line,
        })
    }
}

/// How a glyph stands relative to the one before it, in em.
struct Step {
    same_dir: bool,
    /// Distance along the line from the end of the previous glyph.
    gap: f64,
    /// Distance across the line (baseline shift).
    shift: f64,
    /// Upright CJK glyphs set one under the other: vertical text drawn with
    /// a horizontal font.
    stacked: bool,
}

impl Step {
    fn between(prev: &PlacedGlyph, g: &PlacedGlyph) -> Step {
        let dir = prev.dir();
        let em = prev.em.max(g.em);
        let offset = g.start - prev.end;
        let same_dir = prev.vertical == g.vertical && dir.dot(g.dir()) > 0.98;
        let from_start = g.start - prev.start;
        // Page y grows down, so this is "below" for upright text.
        let down = Vec2::new(-dir.y, dir.x);
        let stacked = same_dir
            && !g.vertical
            && prev.text.chars().all(is_cjk)
            && g.text.chars().all(is_cjk)
            && (from_start.dot(dir) / em).abs() < 0.35
            && (0.6..1.8).contains(&(from_start.dot(down) / em));
        Step { same_dir, gap: offset.dot(dir) / em, shift: offset.cross(dir).abs() / em, stacked }
    }

    fn on_line(&self) -> bool {
        self.same_dir && self.shift < LINE_SHIFT && self.gap > -BACK_GAP
    }
}

/// The glyphs of one line, in reading order.
struct LineBuf {
    glyphs: Vec<PlacedGlyph>,
    origin: Point,
    dir: Vec2,
    /// Extent along the line, from `origin`.
    lo: f64,
    hi: f64,
}

impl LineBuf {
    fn new(g: &PlacedGlyph) -> LineBuf {
        let dir = g.dir();
        let hi = (g.end - g.start).dot(dir);
        LineBuf { glyphs: vec![g.clone()], origin: g.start, dir, lo: 0.0, hi }
    }

    fn along(&self, p: Point) -> f64 {
        (p - self.origin).dot(self.dir)
    }

    fn push(&mut self, g: &PlacedGlyph) {
        self.lo = self.lo.min(self.along(g.start));
        self.hi = self.hi.max(self.along(g.end));
        self.glyphs.push(g.clone());
    }

    /// Whether `g` sits inside this line: shown out of order, as fallback
    /// fonts, accents or superscripts often are.
    fn holds(&self, g: &PlacedGlyph) -> bool {
        let first = &self.glyphs[0];
        let em = first.em.max(g.em);
        let pos = self.along(g.start);
        first.vertical == g.vertical
            && self.dir.dot(g.dir()) > 0.98
            && (g.start - self.origin).cross(self.dir).abs() / em < LINE_SHIFT
            && pos > self.lo - BACK_GAP * em
            && pos < self.hi + BACK_GAP * em
    }

    /// Puts `g` where it belongs along the line.
    fn insert(&mut self, g: &PlacedGlyph) {
        let pos = self.along(g.start);
        let at = self.glyphs.iter().position(|h| self.along(h.start) > pos).unwrap_or(self.glyphs.len());
        self.lo = self.lo.min(pos);
        self.hi = self.hi.max(self.along(g.end));
        self.glyphs.insert(at, g.clone());
    }
}

/// Earlier lines searched for a place for a glyph shown out of order.
const LOOKBACK: usize = 64;

/// Groups glyphs into lines (in the order lines start in the content) and
/// lines into runs.
fn build_runs(glyphs: &[PlacedGlyph]) -> Vec<TextRun> {
    let mut lines: Vec<LineBuf> = Vec::new();
    for g in glyphs {
        if let Some(line) = lines.last_mut()
            && let Some(prev) = line.glyphs.last()
            && let step = Step::between(prev, g)
            && (step.on_line() || step.stacked)
        {
            line.push(g);
            continue;
        }
        if let Some(line) = lines.iter_mut().rev().take(LOOKBACK).find(|l| l.holds(g)) {
            line.insert(g);
            continue;
        }
        lines.push(LineBuf::new(g));
    }

    let mut runs = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let mut current: Option<RunBuf> = None;
        for g in &line.glyphs {
            if let Some(run) = current.as_mut() {
                let step = Step::between(&run.last, g);
                if (step.on_line() && step.gap < RUN_GAP) || step.stacked {
                    let spaced = run.text.ends_with(' ') || g.text.starts_with(' ');
                    if step.gap > SPACE_GAP && !spaced && !g.vertical && !step.stacked {
                        // The space the PDF left out, boxed between the glyphs.
                        let a = run.last.corner + run.last.along;
                        let b = g.corner;
                        run.chars.push(bbox(&[a, a + run.last.across, b, b + g.across]));
                        run.text.push(' ');
                    }
                    run.push_glyph(g);
                    continue;
                }
            }
            if let Some(done) = current.take().and_then(RunBuf::finish) {
                runs.push(done);
            }
            current = Some(new_run(g, index));
        }
        if let Some(done) = current.and_then(RunBuf::finish) {
            runs.push(done);
        }
    }
    renumber_lines(&mut runs);
    runs
}

fn new_run(g: &PlacedGlyph, line: usize) -> RunBuf {
    let mut run = RunBuf { text: String::new(), chars: Vec::new(), line, font_size: g.em, last: g.clone() };
    run.push_glyph(g);
    run
}

/// Line numbers without the gaps left by dropped blank runs.
fn renumber_lines(runs: &mut [TextRun]) {
    let mut last = None;
    let mut line = 0;
    for run in runs.iter_mut() {
        if last.is_some_and(|l| l != run.line) {
            line += 1;
        }
        last = Some(run.line);
        run.line = line;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(text: &str, x: f64, baseline: f64, size: f64) -> PlacedGlyph {
        let advance = 0.5 * size * text.chars().count() as f64;
        PlacedGlyph {
            text: text.to_string(),
            start: Point::new(x, baseline),
            end: Point::new(x + advance, baseline),
            corner: Point::new(x, baseline + 0.2 * size),
            along: Vec2::new(advance, 0.0),
            across: Vec2::new(0.0, -size),
            em: size,
            vertical: false,
        }
    }

    #[test]
    fn adds_missing_spaces_and_splits_lines() {
        let glyphs = [
            glyph("He", 10.0, 100.0, 10.0),
            glyph("y", 20.0, 100.0, 10.0),
            glyph("you", 28.0, 100.0, 10.0),
            glyph("far", 200.0, 100.0, 10.0),
            glyph("next", 10.0, 112.0, 10.0),
        ];
        let runs = build_runs(&glyphs);
        let texts: Vec<_> = runs.iter().map(|r| (r.text.as_str(), r.line)).collect();
        assert_eq!(texts, [("Hey you", 0), ("far", 0), ("next", 1)]);
        assert_eq!(runs[0].chars.len(), 7);
        // The added space sits between "y" and "you".
        let space = runs[0].chars[3];
        assert!((space.x - 25.0).abs() < 0.01 && (space.right() - 28.0).abs() < 0.01, "{space:?}");
        let page = PageText { runs, image_coverage: 0.0, text_coverage: 0.0 };
        assert_eq!(page.to_text(), "Hey you far\nnext");
    }

    #[test]
    fn puts_late_glyphs_back_in_their_line() {
        // "fi" drawn after the rest of the paragraph, as with fallback fonts.
        let glyphs = [
            glyph("so", 10.0, 100.0, 10.0),
            glyph("nds", 34.0, 100.0, 10.0),
            glyph("next line", 10.0, 112.0, 10.0),
            glyph("fi", 24.0, 100.0, 10.0),
        ];
        let page = PageText { runs: build_runs(&glyphs), image_coverage: 0.0, text_coverage: 0.0 };
        assert_eq!(page.to_text(), "so finds\nnext line");
    }

    #[test]
    fn reads_stacked_cjk_as_columns() {
        // Upright glyphs one under the other, columns right to left.
        let mut glyphs = Vec::new();
        for (col, text) in ["\u{543E}\u{8F29}\u{306F}", "\u{732B}\u{3067}"].iter().enumerate() {
            for (row, ch) in text.chars().enumerate() {
                let mut g =
                    glyph(&ch.to_string(), 200.0 - 14.0 * col as f64, 100.0 + 12.0 * row as f64, 12.0);
                g.end = g.start + Vec2::new(12.0, 0.0);
                g.along = Vec2::new(12.0, 0.0);
                glyphs.push(g);
            }
        }
        let page = PageText { runs: build_runs(&glyphs), image_coverage: 0.0, text_coverage: 0.0 };
        assert_eq!(page.to_text(), "\u{543E}\u{8F29}\u{306F}\n\u{732B}\u{3067}");
        // Latin set the same way stays one letter per line (a column of
        // table cells, say).
        let digits = [glyph("1", 10.0, 100.0, 10.0), glyph("2", 10.0, 112.0, 10.0)];
        assert_eq!(build_runs(&digits).len(), 2);
    }

    #[test]
    fn drops_doubled_glyphs() {
        let mut device = TextDevice::new(kurbo::Rect::new(0.0, 0.0, 100.0, 100.0));
        device.push(glyph("A", 10.0, 50.0, 10.0));
        device.push(glyph("A", 10.3, 50.0, 10.0));
        device.push(glyph("A", 15.0, 50.0, 10.0));
        assert_eq!(device.glyphs.len(), 2);
    }

    #[test]
    fn cleans_glyph_text() {
        assert_eq!(clean_text(BfString::Char('\u{FB01}')).as_deref(), Some("fi"));
        assert_eq!(clean_text(BfString::Char('\u{0}')), None);
        assert_eq!(clean_text(BfString::String("a\u{A0}b".into())).as_deref(), Some("a b"));
    }
}
