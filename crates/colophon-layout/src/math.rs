//! Equations. Blitz has no MathML layout, so before it parses a chapter
//! each `<math>` is replaced by its drawing, an inline `<svg>` made by
//! colophon-math. The drawing is painted with `currentColor`, which Blitz
//! resolves from the CSS `color` around it: equations take the reading
//! theme's text color like the words next to them. It is sized in em and
//! lowered by its depth, so it follows the font size and sits on the
//! baseline; a display equation is a centered block. An `<svg>` is one
//! unbreakable box for pagination, like a picture.

use std::borrow::Cow;

/// `source`, with its equations drawn; unchanged when it has none.
pub(crate) fn draw_equations(source: Cow<'_, str>, width: f32) -> Cow<'_, str> {
    match colophon_math::xhtml::replace_math_at_width(&source, width) {
        Some(drawn) => Cow::Owned(drawn),
        None => source,
    }
}

#[cfg(test)]
mod tests {
    use blitz_dom::Node;

    use crate::selection::tests::book_of;
    use crate::{Chapter, Settings, Theme};

    fn chapter(body: &str, theme: Theme) -> Chapter {
        let book = book_of(body);
        let settings = Settings { hyphenate: false, justify: false, theme, ..Settings::default() };
        Chapter::layout(&book, 0, &settings, &crate::font_context()).expect("layout")
    }

    /// Page `index` painted, as RGBA rows of `width` pixels.
    fn render(chapter: &mut Chapter, index: usize) -> (Vec<u8>, usize) {
        let (width, height) = chapter.page_size_px();
        let mut renderer =
            <anyrender_vello_cpu::VelloCpuImageRenderer as anyrender::ImageRenderer>::new(width, height);
        let mut buffer = Vec::new();
        chapter.render_page(index, &mut renderer, &mut buffer);
        (buffer, width as usize)
    }

    /// The box of the element with `id` on page 0, in CSS px from the page's
    /// corner (margins included): x, y, width, height.
    fn page_box(chapter: &Chapter, id: &str) -> (f32, f32, f32, f32) {
        let doc = chapter.document();
        let node: &Node = doc.get_element_by_id(id).and_then(|n| doc.get_node(n)).expect("the element");
        assert_eq!(crate::chapter::local_name(node), Some("svg"), "#{id} is drawn");
        let position = node.absolute_position(0.0, 0.0);
        let size = node.final_layout().size;
        let s = &chapter.settings;
        let top = chapter.pages()[0].top;
        (position.x + s.margin_left, position.y - top + s.margin_top, size.width, size.height)
    }

    /// Rows and columns (device pixels) of a region that differ from the
    /// background: the bounds of the ink there, if any.
    fn ink(
        pixels: &[u8],
        width: usize,
        background: [u8; 3],
        (x0, y0, x1, y1): (usize, usize, usize, usize),
    ) -> Option<(usize, usize, usize, usize)> {
        let mut bounds: Option<(usize, usize, usize, usize)> = None;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * width + x) * 4;
                let far = (0..3).any(|c| pixels[i + c].abs_diff(background[c]) > 60);
                if far {
                    let b = bounds.get_or_insert((x, y, x, y));
                    *b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
                }
            }
        }
        bounds
    }

    /// Device pixels of a CSS px box.
    fn device(chapter: &Chapter, (x, y, w, h): (f32, f32, f32, f32)) -> (usize, usize, usize, usize) {
        let k = chapter.settings.scale;
        ((x * k) as usize, (y * k) as usize, ((x + w) * k).ceil() as usize, ((y + h) * k).ceil() as usize)
    }

    #[test]
    fn equations_are_drawn_in_the_text() {
        let mut chapter = chapter(
            concat!(
                "<p>Take <math id='inline' alttext='a over b'><mfrac><mi>a</mi><mi>b</mi></mfrac></math>",
                " of it.</p>",
                "<math id='display' display='block'><msqrt><mi>x</mi><mo>+</mo><mn>1</mn></msqrt></math>",
                "<p id='after'>Then more words.</p>",
            ),
            Theme::PAPER,
        );
        let s = chapter.settings.clone();
        let (pixels, width) = render(&mut chapter, 0);
        let background = s.theme.background;

        // The inline fraction: drawn, and the size the text gives it.
        let inline = page_box(&chapter, "inline");
        assert!(inline.2 > 0.3 * s.font_size && inline.2 < 1.5 * s.font_size, "{inline:?}");
        assert!(inline.3 > s.font_size, "taller than a letter: {inline:?}");
        let (x0, y0, x1, y1) = device(&chapter, inline);
        let fraction = ink(&pixels, width, background, (x0, y0, x1, y1)).expect("the fraction is drawn");

        // Words on its line on either side of it, the fraction reaching above
        // and below them: it is lowered by its depth, not set on the baseline.
        let before = ink(&pixels, width, background, ((s.margin_left * s.scale) as usize, y0, x0 - 2, y1))
            .expect("text before the equation");
        let after = ink(&pixels, width, background, (x1 + 2, y0, x1 + 200, y1)).expect("text after it");
        assert!(fraction.1 < before.1 && fraction.3 > before.3, "{fraction:?} around {before:?}");
        assert!((before.3 as i32 - after.3 as i32).abs() <= 2, "one baseline: {before:?} {after:?}");

        // The display equation: on a line of its own, centered, before the
        // next paragraph.
        let display = page_box(&chapter, "display");
        assert!(display.1 >= inline.1 + inline.3, "{display:?} below {inline:?}");
        let middle = display.0 + display.2 / 2.0;
        let center = s.margin_left + s.page_width / 2.0;
        assert!((middle - center).abs() < 1.0, "centered: {middle} vs {center}");
        assert!(ink(&pixels, width, background, device(&chapter, display)).is_some(), "the root is drawn");
        let text = chapter.page_text(0);
        assert!(text.contains("Then more words."), "{text}");
        let doc = chapter.document();
        let next = doc.get_element_by_id("after").and_then(|n| doc.get_node(n)).expect("the paragraph");
        assert!(next.absolute_position(0.0, 0.0).y - chapter.pages()[0].top + s.margin_top > display.1);
    }

    #[test]
    fn unbreakable_equations_shrink_to_the_page() {
        // Adjacent terms give the line breaker no outer operator to split at.
        let terms: Vec<String> = (1..=60).map(|i| format!("<msub><mi>x</mi><mn>{i}</mn></msub>")).collect();
        let math = format!("<math id='wide' display='block'>{}</math>", terms.concat());
        let chapter = chapter(&format!("<p>Long:</p>{math}<p>After.</p>"), Theme::PAPER);
        let s = &chapter.settings;
        let equation = colophon_math::render(&math, &colophon_math::Options::default()).expect("drawn");
        assert!(equation.width * s.font_size > 2.0 * s.page_width, "{}", equation.width);
        let (_, _, width, height) = page_box(&chapter, "wide");
        assert!((width - s.page_width).abs() <= 1.0, "{width} for {}", s.page_width);
        let expected = width * (equation.height + equation.depth) / equation.width;
        assert!((height - expected).abs() <= 1.0, "{height} vs {expected}: proportions kept");
    }

    #[test]
    fn equations_take_the_theme_color() {
        let mut chapter =
            chapter("<p>Dark <math id='x'><msup><mi>x</mi><mn>2</mn></msup></math> page.</p>", Theme::NIGHT);
        let (pixels, width) = render(&mut chapter, 0);
        let (x0, y0, x1, y1) = device(&chapter, page_box(&chapter, "x"));
        let mut lightest = [0u8; 3];
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * width + x) * 4;
                if pixels[i] > lightest[0] {
                    lightest = [pixels[i], pixels[i + 1], pixels[i + 2]];
                }
            }
        }
        // Light ink on the dark page: the theme's text color, not black.
        let text = Theme::NIGHT.text;
        assert!((0..3).all(|c| lightest[c].abs_diff(text[c]) < 24), "{lightest:?} vs {text:?}");
    }

    /// A page of the usual equations, every one drawn. With
    /// `COLOPHON_MATH_PNG=path`, the page is written there to look at.
    #[test]
    fn a_page_of_equations() {
        let equations = [
            // The quadratic formula.
            "<math id='e1' display='block'><mi>x</mi><mo>=</mo><mfrac><mrow><mo>−</mo><mi>b</mi>\
             <mo>±</mo><msqrt><msup><mi>b</mi><mn>2</mn></msup><mo>−</mo><mn>4</mn><mi>a</mi><mi>c</mi>\
             </msqrt></mrow><mrow><mn>2</mn><mi>a</mi></mrow></mfrac></math>",
            // An integral with limits.
            "<math id='e2' display='block'><msubsup><mo>∫</mo><mn>0</mn><mi>∞</mi></msubsup>\
             <msup><mi>e</mi><mrow><mo>−</mo><msup><mi>x</mi><mn>2</mn></msup></mrow></msup>\
             <mspace width='0.167em'/><mi>d</mi><mi>x</mi><mo>=</mo>\
             <mfrac><msqrt><mi>π</mi></msqrt><mn>2</mn></mfrac></math>",
            // A matrix.
            "<math id='e3' display='block'><mi>A</mi><mo>=</mo><mrow><mo>(</mo><mtable>\
             <mtr><mtd><mn>1</mn></mtd><mtd><mn>0</mn></mtd><mtd><msub><mi>a</mi><mn>13</mn></msub></mtd></mtr>\
             <mtr><mtd><mn>0</mn></mtd><mtd><mi>λ</mi></mtd><mtd><mn>2</mn></mtd></mtr>\
             <mtr><mtd><mo>−</mo><mn>1</mn></mtd><mtd><mn>3</mn></mtd><mtd><mfrac><mn>1</mn><mn>2</mn></mfrac></mtd></mtr>\
             </mtable><mo>)</mo></mrow></math>",
            // A sum.
            "<math id='e4' display='block'><munderover><mo>∑</mo><mrow><mi>k</mi><mo>=</mo><mn>1</mn></mrow>\
             <mi>n</mi></munderover><msup><mi>k</mi><mn>2</mn></msup><mo>=</mo><mfrac><mrow><mi>n</mi>\
             <mo>(</mo><mi>n</mi><mo>+</mo><mn>1</mn><mo>)</mo><mo>(</mo><mn>2</mn><mi>n</mi><mo>+</mo>\
             <mn>1</mn><mo>)</mo></mrow><mn>6</mn></mfrac></math>",
            // Nested fractions.
            "<math id='e5' display='block'><mi>φ</mi><mo>=</mo><mn>1</mn><mo>+</mo><mfrac><mn>1</mn>\
             <mrow><mn>1</mn><mo>+</mo><mfrac><mn>1</mn><mrow><mn>1</mn><mo>+</mo><mfrac><mn>1</mn>\
             <mrow><mn>1</mn><mo>+</mo><mo>⋯</mo></mrow></mfrac></mrow></mfrac></mrow></mfrac></math>",
            // Square and cube roots.
            "<math id='e6' display='block'><msqrt><mn>2</mn></msqrt><mo>≈</mo><mn>1.414</mn><mo>,</mo>\
             <mspace width='1em'/><mroot><mrow><mi>x</mi><mo>+</mo><mn>1</mn></mrow><mn>3</mn></mroot>\
             <mo>≤</mo><mroot><mfrac><mi>a</mi><mi>b</mi></mfrac><mi>n</mi></mroot></math>",
        ];
        let body = format!(
            "<p>The roots of <math id='i1'><mi>a</mi><msup><mi>x</mi><mn>2</mn></msup><mo>+</mo><mi>b</mi>\
             <mi>x</mi><mo>+</mo><mi>c</mi><mo>=</mo><mn>0</mn></math>, where \
             <math id='i2'><mi>a</mi><mo>≠</mo><mn>0</mn></math>, are</p>{}\
             <p>Inline, a sum <math id='i3'><msubsup><mo>∑</mo><mrow><mi>k</mi><mo>=</mo><mn>1</mn></mrow>\
             <mi>n</mi></msubsup><mi>k</mi></math> keeps its limits at the side, and \
             <math id='i4'><msup><mi>e</mi><mrow><mi>i</mi><mi>π</mi></mrow></msup><mo>+</mo><mn>1</mn>\
             <mo>=</mo><mn>0</mn></math> sits on the line.</p>{}",
            equations[0],
            equations[1..].join("")
        );
        let mut chapter = chapter(&body, Theme::PAPER);
        assert_eq!(chapter.pages().len(), 1, "one page");
        let (pixels, width) = render(&mut chapter, 0);
        let background = chapter.settings.theme.background;
        let ids = ["i1", "i2", "i3", "i4", "e1", "e2", "e3", "e4", "e5", "e6"];
        let mut bottom = 0.0;
        for id in ids {
            let b = page_box(&chapter, id);
            assert!(ink(&pixels, width, background, device(&chapter, b)).is_some(), "#{id} is drawn");
            if id.starts_with('e') {
                assert!(b.1 >= bottom - 0.5, "#{id} below the one before");
                bottom = b.1 + b.3;
            }
        }
        if let Some(path) = std::env::var_os("COLOPHON_MATH_PNG") {
            let (w, h) = chapter.page_size_px();
            let file = std::io::BufWriter::new(std::fs::File::create(path).expect("PNG file"));
            let mut encoder = png::Encoder::new(file, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().and_then(|mut w| w.write_image_data(&pixels)).expect("PNG written");
        }
    }
}
