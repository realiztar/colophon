//! The equations of an XHTML content document, drawn.
//!
//! Each `<math>` becomes an inline `<svg>` painted with `currentColor`, the
//! color of the text around it (Blitz, like browsers, resolves it from the
//! element's CSS `color`, which the reading theme sets). It is sized in em,
//! so it follows the text size, and lowered by its depth, so its baseline is
//! the text's. A display equation is a centered block of its own. The `id`
//! of the `<math>` stays, so links to an equation still lead to it, and its
//! text alternative (`alttext`, or its text) becomes the `aria-label`.
//!
//! An equation that cannot be drawn (it uses a character the font lacks)
//! shows its `altimg` image instead, if it has one, and stays as it is
//! otherwise.
//!
//! One element replaces another, so the paths of EPUB CFIs to everything
//! around an equation stay the same.

use roxmltree::{Document, Node, ParsingOptions};

use crate::Options;

const MATHML: &str = "http://www.w3.org/1998/Math/MathML";
const XHTML: &str = "http://www.w3.org/1999/xhtml";

/// `xhtml` with its equations drawn as SVG, or `None` when it has none (or
/// is not well-formed XML). Named HTML entities must already be numeric
/// references (colophon-epub's `xml_compatible`); MathML's are handled here.
pub fn replace_math(xhtml: &str) -> Option<String> {
    replace_math_at_width(xhtml, f32::INFINITY)
}

/// Like [`replace_math`], with the available width for display math in em.
pub fn replace_math_at_width(xhtml: &str, width: f32) -> Option<String> {
    // `<math>`, or `<m:math>` and the like: most chapters have none.
    if !xhtml.contains("<math") && !xhtml.contains(":math") {
        return None;
    }
    let text = crate::entities::numeric(xhtml);
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    let doc = match Document::parse_with_options(&text, options) {
        Ok(doc) => doc,
        Err(e) => {
            log::warn!("equations not drawn, the document is not well-formed: {e}");
            return None;
        }
    };
    let equations: Vec<Node<'_, '_>> =
        doc.descendants().filter(is_math).filter(|n| !n.ancestors().skip(1).any(|a| is_math(&a))).collect();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for node in equations {
        let Some(markup) = replacement(node, width) else { continue };
        let range = node.range();
        out.push_str(&text[last..range.start]);
        out.push_str(&markup);
        last = range.end;
    }
    if last == 0 {
        return None;
    }
    out.push_str(&text[last..]);
    Some(out)
}

fn is_math(node: &Node<'_, '_>) -> bool {
    node.is_element()
        && node.tag_name().name() == "math"
        && matches!(node.tag_name().namespace(), None | Some(MATHML) | Some(XHTML))
}

/// The markup that stands for `math`, if any.
fn replacement(math: Node<'_, '_>, width: f32) -> Option<String> {
    let alt = escape(&alt_text(math));
    let id = math.attribute("id").map(|id| format!(r#" id="{}""#, escape(id))).unwrap_or_default();
    match crate::render_at_width(math, &Options { color: "currentColor", display: None }, width) {
        Ok(equation) => {
            // Layout rounds the box to whole pixels, and fitting the drawing
            // into it with its proportions kept would shrink it by up to a
            // pixel and leave gaps at its sides: it fills the box instead.
            // The height follows the width, so a box narrowed to the page
            // keeps the proportions all the same.
            let d = &equation.drawing;
            let size = format!("width: {}; height: auto; object-fit: fill", crate::svg::em(d.width));
            let style = if equation.display {
                // Centered on a line of its own; the baseline does not matter.
                format!("display: block; margin: 0.5em auto; {size}")
            } else {
                format!("{size}; vertical-align: {}", crate::svg::em(-d.depth))
            };
            Some(equation.svg_with(&format!(
                r#"role="img" aria-label="{alt}"{id} preserveAspectRatio="none" style="{style}""#
            )))
        }
        Err(e) => {
            log::info!("equation not drawn ({e}): {}", math_preview(math));
            let src = math.attribute("altimg")?;
            let mut style = String::new();
            for (attribute, property) in
                [("altimg-width", "width"), ("altimg-height", "height"), ("altimg-valign", "vertical-align")]
            {
                if let Some(value) = math.attribute(attribute).map(css_value).filter(|v| !v.is_empty()) {
                    style.push_str(&format!("{property}: {value}; "));
                }
            }
            if math.attribute("display") == Some("block") {
                style.push_str("display: block; margin: 0.5em auto;");
            }
            Some(format!(r#"<img src="{}" alt="{alt}"{id} style="{}"/>"#, escape(src), style.trim_end()))
        }
    }
}

/// `alttext`, `aria-label`, or the text of an equation.
fn alt_text(math: Node<'_, '_>) -> String {
    if let Some(alt) = math.attribute("alttext").or_else(|| math.attribute("aria-label")) {
        return alt.trim().to_string();
    }
    let text: String = math
        .descendants()
        .filter(|n| n.is_text())
        .filter(|n| !n.ancestors().any(|a| a.is_element() && a.tag_name().name().starts_with("annotation")))
        .filter_map(|n| n.text())
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn math_preview(math: Node<'_, '_>) -> String {
    alt_text(math).chars().take(40).collect()
}

/// A length for CSS, with nothing that could end the declaration.
fn css_value(value: &str) -> String {
    value.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '%')).collect()
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?><!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml" xmlns:m="{MATHML}"><head><title>t</title></head><body>{body}</body></html>"#
        )
    }

    #[test]
    fn equations_become_svg() {
        let source = page(&format!(
            r#"<p>Let <math xmlns="{MATHML}" id="e1"><msup><mi>x</mi><mn>2</mn></msup></math> be &#xA0;given.</p>
               <m:math display="block" alttext="a over b"><m:mfrac><m:mi>a</m:mi><m:mi>b</m:mi></m:mfrac></m:math>"#
        ));
        let out = replace_math(&source).expect("two equations");
        assert!(!out.contains("<math") && !out.contains("<m:math"), "{out}");
        assert_eq!(out.matches("<svg").count(), 2);
        assert!(out.contains(r#"<p>Let <svg xmlns="http://www.w3.org/2000/svg""#));
        assert!(out.contains(r#"id="e1""#) && out.contains(r#"aria-label="x2""#));
        assert!(out.contains(r#"aria-label="a over b""#));
        assert!(out.contains(r#"fill="currentColor""#));
        assert!(
            out.contains("vertical-align: -") && out.contains("display: block; margin: 0.5em auto; width: ")
        );
        assert!(out.contains(" be &#xA0;given.</p>"), "the text around stays as it was");
        // Still XML.
        roxmltree::Document::parse_with_options(
            &out,
            ParsingOptions { allow_dtd: true, ..Default::default() },
        )
        .expect("well-formed");
    }

    #[test]
    fn documents_without_math_are_left_alone() {
        assert_eq!(replace_math(&page("<p>No equations.</p>")), None);
        assert_eq!(replace_math(&page("<p>mathematics</p>")), None);
        assert_eq!(replace_math("<p><math><mi>x</mi> <b>not closed</p>"), None);
    }

    #[test]
    fn undrawable_equations_fall_back() {
        let kept = page(&format!(r#"<p><math xmlns="{MATHML}"><mtext>中文</mtext></math></p>"#));
        assert_eq!(replace_math(&kept), None);
        let image = page(&format!(
            r#"<p><math xmlns="{MATHML}" altimg="eq.png" altimg-width="40px" altimg-valign="-3px" alttext="z"><mtext>中文</mtext></math></p>"#
        ));
        let out = replace_math(&image).expect("the image");
        assert!(
            out.contains(r#"<img src="eq.png" alt="z" style="width: 40px; vertical-align: -3px;"/>"#),
            "{out}"
        );
    }

    #[test]
    fn mathml_entities_are_understood() {
        let source = page(&format!(
            r#"<p><math xmlns="{MATHML}"><mi>f</mi><mo>&ApplyFunction;</mo><mi>x</mi></math></p>"#
        ));
        assert!(replace_math(&source).is_some_and(|out| out.contains("<svg")));
    }
}
