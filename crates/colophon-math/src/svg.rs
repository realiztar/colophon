//! A laid out equation as SVG: glyph outlines and rules in one filled path,
//! lines as strokes, so the drawing needs no font.
//!
//! User units are thousandths of an em, y down, with the baseline at 0: the
//! `viewBox` runs from the top of the ink to the bottom, and from the left
//! edge (or the ink, where it sticks out) to the right.

use std::fmt::Write;

use crate::font::{Bounds, MathFont, Segment};
use crate::layout::{Item, MathBox};

/// The parts of an `<svg>` element, and its extent in thousandths of an em.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drawing {
    pub view_box: String,
    /// The paint of fills and strokes.
    pub color: String,
    /// The content of the `<svg>`: a filled path, and strokes.
    pub body: String,
    pub width: i32,
    pub height: i32,
    pub depth: i32,
}

pub(crate) fn draw(font: &MathFont, b: &MathBox, color: &str) -> Drawing {
    let mut bounds = Bounds { x0: 0.0, y0: -b.descent, x1: b.width, y1: b.ascent };
    for item in &b.items {
        if let Some(ink) = item.bounds(font) {
            bounds = bounds.union(ink);
        }
    }
    let left = (bounds.x0 * 1000.0).floor() as i32;
    let right = (bounds.x1 * 1000.0).ceil() as i32;
    let height = (bounds.y1 * 1000.0).ceil() as i32;
    let depth = (-bounds.y0 * 1000.0).ceil() as i32;

    let mut fill = String::new();
    let mut strokes = String::new();
    for item in &b.items {
        match *item {
            Item::Glyph { glyph, x, y, size } => {
                let glyph = font.glyph(glyph);
                let point = |out: &mut String, px: f32, py: f32| {
                    number(out, (x + px * size) * 1000.0);
                    out.push(' ');
                    number(out, -(y + py * size) * 1000.0);
                };
                for segment in &glyph.outline {
                    match *segment {
                        Segment::Move(px, py) => {
                            fill.push('M');
                            point(&mut fill, px, py);
                        }
                        Segment::Line(px, py) => {
                            fill.push('L');
                            point(&mut fill, px, py);
                        }
                        Segment::Quad(cx, cy, px, py) => {
                            fill.push('Q');
                            point(&mut fill, cx, cy);
                            fill.push(' ');
                            point(&mut fill, px, py);
                        }
                        Segment::Cubic(cx0, cy0, cx1, cy1, px, py) => {
                            fill.push('C');
                            point(&mut fill, cx0, cy0);
                            fill.push(' ');
                            point(&mut fill, cx1, cy1);
                            fill.push(' ');
                            point(&mut fill, px, py);
                        }
                        Segment::Close => fill.push('Z'),
                    }
                }
            }
            Item::Rect { x, y, width, height } => {
                fill.push('M');
                number(&mut fill, x * 1000.0);
                fill.push(' ');
                number(&mut fill, -(y + height) * 1000.0);
                fill.push('h');
                number(&mut fill, width * 1000.0);
                fill.push('v');
                number(&mut fill, height * 1000.0);
                fill.push('h');
                number(&mut fill, -width * 1000.0);
                fill.push('Z');
            }
            Item::Line { x0, y0, x1, y1, thickness } => {
                let _ = write!(strokes, r#"<path stroke-width="{}" d="M"#, fmt(thickness * 1000.0));
                number(&mut strokes, x0 * 1000.0);
                strokes.push(' ');
                number(&mut strokes, -y0 * 1000.0);
                strokes.push('L');
                number(&mut strokes, x1 * 1000.0);
                strokes.push(' ');
                number(&mut strokes, -y1 * 1000.0);
                strokes.push_str("\"/>");
            }
            Item::RoundRect { x, y, width, height, radius, thickness } => {
                let _ = write!(
                    strokes,
                    r#"<rect stroke-width="{}" x="{}" y="{}" width="{}" height="{}" rx="{}"/>"#,
                    fmt(thickness * 1000.0),
                    fmt(x * 1000.0),
                    fmt(-(y + height) * 1000.0),
                    fmt(width * 1000.0),
                    fmt(height * 1000.0),
                    fmt(radius * 1000.0),
                );
            }
            Item::Ellipse { cx, cy, rx, ry, thickness } => {
                let _ = write!(
                    strokes,
                    r#"<ellipse stroke-width="{}" cx="{}" cy="{}" rx="{}" ry="{}"/>"#,
                    fmt(thickness * 1000.0),
                    fmt(cx * 1000.0),
                    fmt(-cy * 1000.0),
                    fmt(rx * 1000.0),
                    fmt(ry * 1000.0),
                );
            }
        }
    }

    let mut body = String::new();
    if !fill.is_empty() {
        let _ = write!(body, r#"<path d="{fill}"/>"#);
    }
    if !strokes.is_empty() {
        let _ = write!(body, r#"<g fill="none" stroke="{color}">{strokes}</g>"#);
    }
    Drawing {
        view_box: format!("{left} {} {} {}", -height, right - left, height + depth),
        color: color.to_string(),
        body,
        width: right - left,
        height,
        depth,
    }
}

/// A coordinate, to a tenth of a unit (a ten-thousandth of an em).
fn number(out: &mut String, value: f32) {
    out.push_str(&fmt(value));
}

fn fmt(value: f32) -> String {
    let tenths = (value * 10.0).round() as i64;
    if tenths % 10 == 0 {
        format!("{}", tenths / 10)
    } else {
        let sign = if tenths < 0 { "-" } else { "" };
        format!("{sign}{}.{}", tenths.abs() / 10, tenths.abs() % 10)
    }
}

/// Thousandths of an em as a CSS length in em: `1234` is `1.234em`.
pub(crate) fn em(thousandths: i32) -> String {
    let sign = if thousandths < 0 { "-" } else { "" };
    let n = thousandths.unsigned_abs();
    let fraction = format!("{:03}", n % 1000);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        format!("{sign}{}em", n / 1000)
    } else {
        format!("{sign}{}.{fraction}em", n / 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(fmt(12.0), "12");
        assert_eq!(fmt(-3.04), "-3");
        assert_eq!(fmt(-0.04), "0");
        assert_eq!(fmt(-0.25), "-0.3");
        assert_eq!(fmt(7.25), "7.3");
        assert_eq!(em(1234), "1.234em");
        assert_eq!(em(1200), "1.2em");
        assert_eq!(em(-250), "-0.25em");
        assert_eq!(em(0), "0em");
    }
}
