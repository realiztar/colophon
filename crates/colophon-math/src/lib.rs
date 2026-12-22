//! MathML for Colophon: presentation MathML laid out and drawn as SVG.
//!
//! Blitz, the engine that lays out books, has no MathML layout, so each
//! equation is laid out here instead, with an OpenType math font (Libertinus
//! Math, bundled), the way MathML Core describes: fractions, scripts and
//! limits, radicals, stretchy fences, accents, tables. The drawing is the
//! font's glyph outlines as SVG paths, so it needs no font to show; its size
//! is given in em, so that it can follow the size of the text around it,
//! with how far it reaches below the baseline, to align it there.
//!
//! - [`render`] draws an equation from its markup.
//! - [`xhtml::replace_math`] replaces the equations of a content document
//!   with drawings, before the document is laid out.
//!
//! What is laid out: tokens (`mi`, `mn`, `mo`, `mtext`, `ms`, `mspace`),
//! `mrow`, `mfrac`, `msqrt`, `mroot`, `msub`, `msup`, `msubsup`, `munder`,
//! `mover`, `munderover`, `mmultiscripts`, `mtable` (`mtr`, `mtd`, alignment,
//! spacing, lines), `mstyle`, `mpadded`, `mphantom`, `menclose`, `merror`,
//! and the legacy `mfenced`, `semantics` and `maction`. Other elements
//! (content MathML) show their text. Display equations can wrap at outer operators.

mod entities;
mod font;
mod layout;
mod operators;
mod svg;
mod tree;
mod variants;
pub mod xhtml;

/// Why an equation could not be drawn.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the MathML is not well-formed XML: {0}")]
    Xml(#[from] roxmltree::Error),
    /// The equation uses a character the math font lacks (text in another
    /// script, mostly): drawing it would leave a gap.
    #[error("the math font has no glyph for {0:?}")]
    MissingGlyph(char),
    #[error("the equation draws nothing")]
    Empty,
}

/// How to draw an equation.
#[derive(Debug, Clone, Copy)]
pub struct Options<'a> {
    /// Paint for the equation: an SVG color (`#1a1a1a`, `rgb(26, 26, 26)`),
    /// or `currentColor` for that of the text around an SVG inside HTML.
    pub color: &'a str,
    /// Lay out in display style, as a block of its own, whatever the markup
    /// says (`None`: as its `display` attribute says).
    pub display: Option<bool>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self { color: "currentColor", display: None }
    }
}

/// An equation drawn as SVG.
#[derive(Debug, Clone, PartialEq)]
pub struct Equation {
    /// A standalone `<svg>` element, `width` and `height` in em.
    pub svg: String,
    /// Width, in em of the text it stands in.
    pub width: f32,
    /// Extent above the baseline, in em.
    pub height: f32,
    /// Extent below the baseline, in em: `vertical-align: -{depth}em` puts
    /// its baseline on the text's.
    pub depth: f32,
    /// A display equation (`display="block"`), meant to be centered on a
    /// line of its own.
    pub display: bool,
    drawing: svg::Drawing,
}

impl Equation {
    /// The `<svg>` element with other attributes (`style`, `role`…).
    pub fn svg_with(&self, attributes: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{}" fill="{}" {attributes}>{}</svg>"#,
            self.drawing.view_box, self.drawing.color, self.drawing.body
        )
    }

    /// Size and baseline offset as CSS: `width`, `height`, `vertical-align`.
    pub fn css_size(&self) -> String {
        let d = &self.drawing;
        format!(
            "width: {}; height: {}; vertical-align: {}",
            svg::em(d.width),
            svg::em(d.height + d.depth),
            svg::em(-d.depth)
        )
    }
}

/// Draws the equation of `mathml`, markup with a `<math>` element at its
/// root (or another MathML element), with or without namespace.
pub fn render(mathml: &str, options: &Options<'_>) -> Result<Equation, Error> {
    let text = entities::numeric(mathml);
    let parsing = roxmltree::ParsingOptions { allow_dtd: true, ..roxmltree::ParsingOptions::default() };
    let doc = roxmltree::Document::parse_with_options(&text, parsing)?;
    render_node(doc.root_element(), options)
}

/// Draws the equation of a `<math>` element of a parsed document.
pub fn render_node(node: roxmltree::Node<'_, '_>, options: &Options<'_>) -> Result<Equation, Error> {
    render_at_width(node, options, f32::INFINITY)
}

fn render_at_width(
    node: roxmltree::Node<'_, '_>,
    options: &Options<'_>,
    width: f32,
) -> Result<Equation, Error> {
    let display = options.display.unwrap_or_else(|| {
        node.attribute("display") == Some("block") || node.attribute("mode") == Some("display")
    });
    let root = tree::from_node(node);
    let font = font::font();
    let laid = layout::layout(font, &root, display, width)?;
    if laid.items.is_empty() && laid.width <= 0.0 {
        return Err(Error::Empty);
    }
    let drawing = svg::draw(font, &laid, options.color);
    let em = |thousandths: i32| thousandths as f32 / 1000.0;
    let mut equation = Equation {
        svg: String::new(),
        width: em(drawing.width),
        height: em(drawing.height),
        depth: em(drawing.depth),
        display,
        drawing,
    };
    equation.svg = equation.svg_with(&format!(
        r#"width="{}" height="{}""#,
        svg::em(equation.drawing.width),
        svg::em(equation.drawing.height + equation.drawing.depth),
    ));
    Ok(equation)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MATHML: &str = "http://www.w3.org/1998/Math/MathML";

    fn draw(markup: &str) -> Equation {
        render(markup, &Options { color: "#123456", display: None }).expect("drawn")
    }

    #[test]
    fn narrow_pages_wrap_display_equations_without_splitting_fractions() {
        let text = r#"<math display="block"><mrow><mi>x</mi><mo>=</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>+</mo><mn>1234</mn><mo>+</mo><mi>z</mi></mrow></math>"#;
        let doc = roxmltree::Document::parse(text).unwrap();
        let narrow = render_at_width(doc.root_element(), &Options::default(), 4.0).unwrap();
        let wide = draw(text);
        assert!(narrow.width < wide.width);
        assert!(narrow.depth > wide.depth);
        let inline = Options { display: Some(false), ..Options::default() };
        assert_eq!(
            render_at_width(doc.root_element(), &inline, 2.0).unwrap(),
            render(text, &inline).unwrap()
        );
    }

    #[test]
    fn draws_svg_sized_in_em() {
        let e = draw(&format!(r#"<math xmlns="{MATHML}"><msup><mi>x</mi><mn>2</mn></msup></math>"#));
        assert!(e.svg.starts_with("<svg") && e.svg.ends_with("</svg>"));
        assert!(e.svg.contains(r##"fill="#123456""##) && e.svg.contains("<path d=\"M"));
        assert!(e.width > 0.5 && e.width < 1.5, "{e:?}");
        assert!(e.height > 0.6 && e.height < 1.0 && e.depth < 0.1);
        assert!(!e.display);
        let x = draw("<math><mi>x</mi></math>");
        assert!(e.height > x.height && e.width > x.width);
    }

    #[test]
    fn display_and_baseline() {
        let inline = draw("<math><mfrac><mn>1</mn><mn>2</mn></mfrac></math>");
        let block = draw(
            r#"<m:math xmlns:m="http://www.w3.org/1998/Math/MathML" display="block"><m:mfrac><m:mn>1</m:mn><m:mn>2</m:mn></m:mfrac></m:math>"#,
        );
        assert!(block.display && !inline.display);
        assert!(block.height > inline.height && block.depth > inline.depth);
        assert!(inline.depth > 0.1, "the denominator goes below the baseline: {inline:?}");
        let css = inline.css_size();
        assert!(css.starts_with("width: ") && css.contains("vertical-align: -0."), "{css}");
    }

    #[test]
    fn entities_and_errors() {
        let e = draw("<math><mi>f</mi><mo>&ApplyFunction;</mo><mo>(</mo><mi>x</mi><mo>)</mo></math>");
        assert!(e.width > 1.0);
        assert!(matches!(render("<math><mi>x</math>", &Options::default()), Err(Error::Xml(_))));
        assert!(matches!(render("<math></math>", &Options::default()), Err(Error::Empty)));
        assert!(matches!(
            render("<math><mtext>中文</mtext></math>", &Options::default()),
            Err(Error::MissingGlyph(_))
        ));
    }
}
