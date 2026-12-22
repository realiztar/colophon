//! Layout of MathML elements into boxes of glyphs and rules.
//!
//! The rules are those of MathML Core, which take their measures from the
//! font's MATH table: where scripts, numerators and limits go, how thick a
//! fraction bar is, how far a radical clears its content. A box has its
//! origin on the baseline at its left edge; lengths are in em of the
//! surrounding text, y pointing up.
//!
//! Operators carry their spacing and properties (stretchy, large…) up to
//! the row they stand in, which adds the spaces and stretches fences to the
//! height of their neighbors. An operator inside a script or an underscript
//! (`<msub><mo>∑</mo>…`) is "embellished" and takes its row's spacing for
//! the whole construct.

use std::cell::RefCell;

use skrifa::GlyphId;
use skrifa::raw::tables::math::MathConstant as C;

use crate::Error;
use crate::font::{Axis, Bounds, Construction, MathFont, Part};
use crate::operators::{self, ACCENT, FENCE, Form, LARGEOP, MOVABLELIMITS, SEPARATOR, STRETCHY, SYMMETRIC};
use crate::tree::Element;
use crate::variants::{self, Variant};

/// Something drawn, placed in its box.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Item {
    /// A glyph with its origin at (`x`, `y`), at a font size of `size` em.
    Glyph { glyph: GlyphId, x: f32, y: f32, size: f32 },
    /// A filled rectangle (fraction bar, radical overbar), from its bottom left.
    Rect { x: f32, y: f32, width: f32, height: f32 },
    /// A stroked line (table rules, strikes, sides of an enclosure).
    Line { x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32 },
    /// A stroked rectangle with round corners (a rounded box), from its bottom left.
    RoundRect { x: f32, y: f32, width: f32, height: f32, radius: f32, thickness: f32 },
    /// A stroked ellipse (a circle around content).
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32, thickness: f32 },
}

impl Item {
    fn moved(self, dx: f32, dy: f32) -> Item {
        match self {
            Item::Glyph { glyph, x, y, size } => Item::Glyph { glyph, x: x + dx, y: y + dy, size },
            Item::Rect { x, y, width, height } => Item::Rect { x: x + dx, y: y + dy, width, height },
            Item::Line { x0, y0, x1, y1, thickness } => {
                Item::Line { x0: x0 + dx, y0: y0 + dy, x1: x1 + dx, y1: y1 + dy, thickness }
            }
            Item::RoundRect { x, y, width, height, radius, thickness } => {
                Item::RoundRect { x: x + dx, y: y + dy, width, height, radius, thickness }
            }
            Item::Ellipse { cx, cy, rx, ry, thickness } => {
                Item::Ellipse { cx: cx + dx, cy: cy + dy, rx, ry, thickness }
            }
        }
    }

    /// What the item covers when drawn.
    pub fn bounds(&self, font: &MathFont) -> Option<Bounds> {
        Some(match *self {
            Item::Glyph { glyph, x, y, size } => font.glyph(glyph).ink?.placed(x, y, size),
            Item::Rect { x, y, width, height } => Bounds { x0: x, y0: y, x1: x + width, y1: y + height },
            Item::Line { x0, y0, x1, y1, thickness } => {
                let h = thickness / 2.0;
                Bounds { x0: x0.min(x1) - h, y0: y0.min(y1) - h, x1: x0.max(x1) + h, y1: y0.max(y1) + h }
            }
            Item::RoundRect { x, y, width, height, thickness, .. } => {
                let h = thickness / 2.0;
                Bounds { x0: x - h, y0: y - h, x1: x + width + h, y1: y + height + h }
            }
            Item::Ellipse { cx, cy, rx, ry, thickness } => {
                let h = thickness / 2.0;
                Bounds { x0: cx - rx - h, y0: cy - ry - h, x1: cx + rx + h, y1: cy + ry + h }
            }
        })
    }
}

/// Spacing and properties of the operator a box is or embellishes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Operator {
    pub lspace: f32,
    pub rspace: f32,
    pub flags: u8,
}

impl Operator {
    fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// A laid out element: its extent around its origin, and what it draws.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct MathBox {
    pub width: f32,
    /// Extent above the baseline (below it if negative, as for an accent).
    pub ascent: f32,
    /// Extent below the baseline.
    pub descent: f32,
    pub items: Vec<Item>,
    /// Italic correction of the last glyph, which moves a superscript right.
    pub italic: f32,
    /// Where an accent above centers, when not in the middle.
    pub top_accent: Option<f32>,
    /// The operator this box is, or embellishes.
    pub operator: Option<Operator>,
    /// A combining accent, drawn at the height its design gives it above
    /// lowercase letters.
    pub combining: bool,
}

impl MathBox {
    fn add(&mut self, child: MathBox, x: f32, y: f32) {
        self.items.extend(child.items.into_iter().map(|i| i.moved(x, y)));
    }

    fn height(&self) -> f32 {
        self.ascent + self.descent
    }
}

/// The style an element is laid out in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Style {
    /// Display style: large operators, limits above and below, roomy fractions.
    pub display: bool,
    /// Script level: 0 for the equation, 1 in its scripts, 2 in theirs.
    pub level: i32,
    /// Font size, in em of the surrounding text.
    pub size: f32,
    /// Superscripts stay lower (in denominators, subscripts, radicals).
    pub cramped: bool,
    /// `mathvariant` set by an `<mstyle>`.
    pub variant: Option<Variant>,
}

impl Style {
    pub fn root(display: bool) -> Self {
        Style { display, level: 0, size: 1.0, cramped: false, variant: None }
    }

    fn at_level(self, font: &MathFont, level: i32) -> Style {
        let size = self.size * level_size(font, level) / level_size(font, self.level);
        Style { level, size, ..self }
    }

    /// Style of scripts: one level down, not display.
    fn script(self, font: &MathFont) -> Style {
        Style { display: false, ..self.at_level(font, self.level + 1) }
    }

    fn cramped(self) -> Style {
        Style { cramped: true, ..self }
    }

    fn inline(self) -> Style {
        Style { display: false, ..self }
    }
}

/// The font size at a script level, relative to level 0: the MATH table's
/// percentages for levels 1 and 2, then 0.71 a level (as MathML Core).
fn level_size(font: &MathFont, level: i32) -> f32 {
    let script = font.constant(C::ScriptPercentScaleDown);
    let script_script = font.constant(C::ScriptScriptPercentScaleDown);
    match level {
        i32::MIN..=-1 => 0.71f32.powi(level),
        0 => 1.0,
        1 => script,
        _ => script_script * 0.71f32.powi(level - 2),
    }
}

/// What a row asks of an operator it holds (directly or embellished).
#[derive(Debug, Clone, Copy, Default)]
struct Request {
    /// Its form, from its place in the row.
    form: Option<Form>,
    stretch: Option<Stretch>,
    /// Drawn as an accent above or below a base.
    accent: bool,
}

#[derive(Debug, Clone, Copy)]
enum Stretch {
    /// Cover this extent above and below the baseline.
    Vertical { ascent: f32, descent: f32 },
    /// Be this wide.
    Horizontal { width: f32 },
}

/// Glyphs of a stretched operator, at a font size of 1.
struct Stretched {
    pieces: Vec<(GlyphId, f32, f32)>,
    advance: f32,
    ink: Bounds,
    italic: f32,
}

/// Lays out `root` (a `<math>` element, or any MathML element).
pub(crate) fn layout(font: &MathFont, root: &Element, display: bool, width: f32) -> Result<MathBox, Error> {
    let layout = Layout { font, error: RefCell::new(None) };
    let style = Style::root(display);
    let b = if root.name == "math" {
        let st = layout.styled(root, style);
        let single = layout.row(&root.children, st, Request::default());
        if display && width > 0.0 && single.width > width {
            let mut row = root;
            while row.children.len() == 1 && row.children[0].name == "mrow" {
                row = &row.children[0];
            }
            layout.wrap(&row.children, st, width).unwrap_or(single)
        } else {
            single
        }
    } else {
        layout.node(root, style, Request::default())
    };
    match layout.error.into_inner() {
        Some(e) => Err(e),
        None => Ok(b),
    }
}

struct Layout<'f> {
    font: &'f MathFont,
    /// The first error met; layout goes on to the end regardless.
    error: RefCell<Option<Error>>,
}

impl Layout<'_> {
    fn fail(&self, error: Error) {
        self.error.borrow_mut().get_or_insert(error);
    }

    fn c(&self, constant: C, st: Style) -> f32 {
        self.font.constant(constant) * st.size
    }

    /// Thickness of the lines of tables and enclosures.
    fn rule(&self, st: Style) -> f32 {
        self.c(C::OverbarRuleThickness, st)
    }

    fn node(&self, e: &Element, st: Style, req: Request) -> MathBox {
        match e.name.as_str() {
            "mi" | "mn" | "mtext" | "ms" => self.token(e, st),
            "mo" => self.operator(e, st, req),
            "mspace" => self.space(e, st),
            "mrow" | "math" | "mtr" | "mlabeledtr" | "mtd" => self.row(&e.children, st, req),
            "mstyle" => self.row(&e.children, self.styled(e, st), req),
            "mphantom" => {
                let mut b = self.row(&e.children, st, req);
                b.items.clear();
                b
            }
            "mpadded" => self.padded(e, st, req),
            "menclose" => {
                let content = self.row(&e.children, st, Request::default());
                let notation = e.attr("notation").unwrap_or("longdiv");
                let notations: Vec<&str> = notation
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|n| !n.is_empty())
                    .collect();
                self.enclosed(content, &notations, st)
            }
            "merror" => {
                let content = self.row(&e.children, st, Request::default());
                self.enclosed(content, &["box"], st)
            }
            "msqrt" => {
                let base = self.row(&e.children, st.cramped(), Request::default());
                self.radical(base, None, st)
            }
            "mroot" => {
                let base = self.node(&e.child(0), st.cramped(), Request::default());
                let index_style = st.inline().at_level(self.font, st.level + 2);
                let index = self.node(&e.child(1), index_style, Request::default());
                self.radical(base, Some(index), st)
            }
            "mfrac" => self.fraction(e, st, req),
            "msub" | "msup" | "msubsup" => self.scripts(e, st, req),
            "munder" | "mover" | "munderover" => self.under_over(e, st, req),
            "mmultiscripts" => self.multiscripts(e, st, req),
            "mtable" => self.table(e, st),
            "none" | "mprescripts" => MathBox::default(),
            _ => self.token(e, st),
        }
    }

    /// The style set by the attributes of `<mstyle>` (or `<math>`).
    fn styled(&self, e: &Element, st: Style) -> Style {
        let mut st = st;
        if let Some(level) = e.attr("scriptlevel") {
            let level = match level.strip_prefix('+') {
                Some(n) => n.trim().parse::<i32>().ok().map(|n| st.level + n),
                None if level.starts_with('-') => level.parse::<i32>().ok().map(|n| st.level + n),
                None => level.parse::<i32>().ok(),
            };
            if let Some(level) = level {
                st = st.at_level(self.font, level.clamp(-4, 8));
            }
        }
        if let Some(display) = e.attr("displaystyle") {
            st.display = display == "true";
        }
        if let Some(variant) = e.attr("mathvariant").and_then(Variant::parse) {
            st.variant = Some(variant);
        }
        self.sized(e, st)
    }

    /// The style with the font size of a `mathsize` attribute.
    fn sized(&self, e: &Element, st: Style) -> Style {
        let factor = match e.attr("mathsize") {
            None => return st,
            Some("small") => 0.71,
            Some("normal") => 1.0,
            Some("big") => 1.41,
            Some(value) => match self.length(value, Style { size: 1.0, ..st }, Some(1.0)) {
                Some(f) if f > 0.0 => f,
                _ => return st,
            },
        };
        Style { size: st.size * factor, ..st }
    }

    /// A MathML length in em: `2em`, `0.5ex`, `3pt`, `thinmathspace`…
    /// A number without unit, or a percentage, is a multiple of `default`.
    fn length(&self, value: &str, st: Style, default: Option<f32>) -> Option<f32> {
        let value = value.trim();
        let named = [
            ("veryverythinmathspace", 1.0),
            ("verythinmathspace", 2.0),
            ("thinmathspace", 3.0),
            ("mediummathspace", 4.0),
            ("thickmathspace", 5.0),
            ("verythickmathspace", 6.0),
            ("veryverythickmathspace", 7.0),
        ];
        for (name, eighteenths) in named {
            if value == name {
                return Some(eighteenths / 18.0 * st.size);
            }
            if value.strip_prefix("negative") == Some(name) {
                return Some(-eighteenths / 18.0 * st.size);
            }
        }
        let split = value
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
            .unwrap_or(value.len());
        let (number, unit) = value.split_at(split);
        let n: f32 = number.parse().ok()?;
        let em = match unit.trim() {
            "em" => n * st.size,
            "ex" => n * self.font.x_height() * st.size,
            "mu" => n / 18.0 * st.size,
            // Absolute units, against a 16 px text (the CSS default size).
            "px" => n / 16.0,
            "pt" => n / 12.0,
            "pc" => n,
            "in" => n * 6.0,
            "cm" => n * 6.0 / 2.54,
            "mm" => n * 0.6 / 2.54,
            "%" => n / 100.0 * default?,
            "" => n * default?,
            _ => return None,
        };
        em.is_finite().then_some(em)
    }

    fn token(&self, e: &Element, st: Style) -> MathBox {
        let st = self.sized(e, st);
        let mut text = collapse(&e.text);
        if e.name == "ms" {
            let open = e.attr("lquote").unwrap_or("\"");
            let close = e.attr("rquote").unwrap_or("\"");
            text = format!("{open}{text}{close}");
        }
        let single = text.chars().count() == 1;
        let variant = e
            .attr("mathvariant")
            .and_then(Variant::parse)
            .or(st.variant)
            .or_else(|| (e.name == "mi" && single).then_some(Variant::Italic));
        let mut b = self.text(&text, variant, st);
        if single && e.name == "mi" {
            // A slanted letter keeps its overhang clear of what follows.
            b.width += b.italic;
        }
        b
    }

    /// A run of glyphs, without shaping: math tokens are short and set
    /// glyph by glyph.
    fn text(&self, text: &str, variant: Option<Variant>, st: Style) -> MathBox {
        let mut b = MathBox::default();
        let (mut ascent, mut descent) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut ink: Option<Bounds> = None;
        let mut x = 0.0;
        let mut last = None;
        let mut glyphs = 0;
        for c in text.chars() {
            let styled = variant.map_or(c, |v| variants::apply(c, v));
            let Some(mut id) = self.font.glyph_id(styled).or_else(|| self.font.glyph_id(c)) else {
                if let Some(width) = space_width(c) {
                    x += width * st.size;
                } else if !is_invisible(c) {
                    self.fail(Error::MissingGlyph(c));
                }
                continue;
            };
            if st.level > 0 {
                id = self.font.script_form(id);
            }
            let glyph = self.font.glyph(id);
            b.items.push(Item::Glyph { glyph: id, x, y: 0.0, size: st.size });
            if let Some(g) = glyph.ink {
                let placed = g.placed(x, 0.0, st.size);
                ascent = ascent.max(placed.y1);
                descent = descent.max(-placed.y0);
                ink = Some(ink.map_or(placed, |i| i.union(placed)));
            }
            x += glyph.advance * st.size;
            glyphs += 1;
            last = Some(glyph);
        }
        b.width = x;
        (b.ascent, b.descent) = if ascent.is_finite() { (ascent, descent) } else { (0.0, 0.0) };
        if let Some(glyph) = &last {
            b.italic = glyph.italic * st.size;
            if glyphs == 1 {
                b.top_accent = glyph.top_accent.map(|t| t * st.size);
            }
        }
        // A combining mark has no advance and its ink to the left of its
        // origin: give it a box around its ink.
        if let Some(ink) = ink
            && b.width <= 0.0
        {
            b = shift_box(b, -ink.x0);
            b.width = ink.x1 - ink.x0;
        }
        b
    }

    fn space(&self, e: &Element, st: Style) -> MathBox {
        let get = |name: &str| e.attr(name).and_then(|v| self.length(v, st, Some(0.0))).unwrap_or(0.0);
        MathBox { width: get("width"), ascent: get("height"), descent: get("depth"), ..MathBox::default() }
    }

    /// The spacing and properties of `<mo>` `e` in `form`.
    fn operator_properties(&self, e: &Element, form: Form, st: Style) -> Operator {
        let st = self.sized(e, st);
        let form = e.attr("form").and_then(Form::parse).unwrap_or(form);
        let text = operator_text(e);
        let (mut lspace, mut rspace, mut flags) = match operators::lookup(&text, form) {
            Some(entry) => (f32::from(entry.lspace), f32::from(entry.rspace), entry.flags),
            None => (5.0, 5.0, 0),
        };
        if st.level > 0 {
            // In scripts only thin spaces remain, as in TeX.
            lspace = if lspace > 3.0 { 0.0 } else { lspace };
            rspace = if rspace > 3.0 { 0.0 } else { rspace };
        }
        let mut lspace = lspace / 18.0 * st.size;
        let mut rspace = rspace / 18.0 * st.size;
        if let Some(l) = e.attr("lspace").and_then(|v| self.length(v, st, Some(lspace))) {
            lspace = l;
        }
        if let Some(r) = e.attr("rspace").and_then(|v| self.length(v, st, Some(rspace))) {
            rspace = r;
        }
        for (name, flag) in [
            ("stretchy", STRETCHY),
            ("symmetric", SYMMETRIC),
            ("fence", FENCE),
            ("largeop", LARGEOP),
            ("movablelimits", MOVABLELIMITS),
            ("accent", ACCENT),
            ("separator", SEPARATOR),
        ] {
            match e.attr(name) {
                Some("true") => flags |= flag,
                Some("false") => flags &= !flag,
                _ => {}
            }
        }
        Operator { lspace, rspace, flags }
    }

    fn operator(&self, e: &Element, st: Style, req: Request) -> MathBox {
        let props = self.operator_properties(e, req.form.unwrap_or(Form::Infix), st);
        let st = self.sized(e, st);
        let mut text = operator_text(e);
        if req.accent
            && let Some(c) = single_char(&text).and_then(accent_form)
            && self.font.glyph_id(c).is_some()
        {
            text = c.to_string();
        }
        let variant = e.attr("mathvariant").and_then(Variant::parse).or(st.variant);
        let glyph =
            single_char(&text).and_then(|c| self.font.glyph_id(variant.map_or(c, |v| variants::apply(c, v))));
        if let Some(id) = glyph {
            if props.has(LARGEOP) {
                return self.large_operator(id, st, props);
            }
            if props.has(STRETCHY)
                && let Some(stretch) = req.stretch
                && let Some(b) = self.stretched(e, &text, id, stretch, st, props)
            {
                return b;
            }
        }
        let mut b = self.text(&text, variant, st);
        b.operator = Some(props);
        b.combining = req.accent && single_char(&text).is_some_and(is_designed_accent);
        b
    }

    /// A large operator (∑, ∫…): the display size in display style, centered
    /// on the math axis.
    fn large_operator(&self, id: GlyphId, st: Style, props: Operator) -> MathBox {
        let mut glyph = id;
        if st.display
            && let Some(construction) = self.font.construction(id, Axis::Vertical)
        {
            let min = self.font.constant(C::DisplayOperatorMinHeight);
            let variant =
                construction.variants.iter().find(|v| v.size >= min).or(construction.variants.last());
            if let Some(v) = variant {
                glyph = v.glyph;
            }
        }
        let g = self.font.glyph(glyph);
        let ink = g.ink.unwrap_or(Bounds::point(0.0, 0.0));
        let dy = self.c(C::AxisHeight, st) - (ink.y0 + ink.y1) / 2.0 * st.size;
        MathBox {
            width: g.advance * st.size,
            ascent: ink.y1 * st.size + dy,
            descent: -(ink.y0 * st.size + dy),
            items: vec![Item::Glyph { glyph, x: 0.0, y: dy, size: st.size }],
            italic: g.italic * st.size,
            operator: Some(props),
            ..MathBox::default()
        }
    }

    /// An operator grown to cover `stretch`, if its glyph can grow that way.
    fn stretched(
        &self,
        e: &Element,
        text: &str,
        id: GlyphId,
        stretch: Stretch,
        st: Style,
        props: Operator,
    ) -> Option<MathBox> {
        let size = st.size;
        match stretch {
            Stretch::Vertical { ascent, descent } => {
                let construction = self.font.construction(id, Axis::Vertical)?;
                let axis = self.c(C::AxisHeight, st);
                let symmetric = props.has(SYMMETRIC);
                let mut target =
                    if symmetric { 2.0 * (ascent - axis).max(descent + axis) } else { ascent + descent };
                let base = construction.variants.first().map_or(0.0, |v| v.size * size);
                if let Some(min) = e.attr("minsize").and_then(|v| self.length(v, st, Some(base))) {
                    target = target.max(min);
                }
                if let Some(max) = e.attr("maxsize").and_then(|v| self.length(v, st, Some(base))) {
                    target = target.min(max);
                }
                let drawn = self.stretch_glyph(id, &construction, Axis::Vertical, target / size, false);
                let center = if symmetric { axis } else { (ascent - descent) / 2.0 };
                let dy = center - (drawn.ink.y0 + drawn.ink.y1) / 2.0 * size;
                Some(MathBox {
                    width: drawn.advance * size,
                    ascent: drawn.ink.y1 * size + dy,
                    descent: -(drawn.ink.y0 * size + dy),
                    items: pieces(&drawn, 0.0, dy, size),
                    italic: drawn.italic * size,
                    operator: Some(props),
                    ..MathBox::default()
                })
            }
            Stretch::Horizontal { width } => {
                let mut glyph = id;
                let mut construction = self.font.construction(id, Axis::Horizontal);
                if construction.is_none() {
                    // Spacing accents (^ ~ ¯) grow as their combining forms.
                    let combining = single_char(text).and_then(stretchy_form)?;
                    glyph = self.font.glyph_id(combining)?;
                    construction = self.font.construction(glyph, Axis::Horizontal);
                }
                let construction = construction?;
                let fitted = props.has(ACCENT) && construction.parts.is_empty();
                let drawn = self.stretch_glyph(glyph, &construction, Axis::Horizontal, width / size, fitted);
                let left = drawn.ink.x0.min(0.0);
                let right = drawn.advance.max(drawn.ink.x1);
                Some(MathBox {
                    width: (right - left) * size,
                    ascent: drawn.ink.y1 * size,
                    descent: -drawn.ink.y0 * size,
                    items: pieces(&drawn, -left * size, 0.0, size),
                    operator: Some(props),
                    combining: single_char(text).is_some_and(is_designed_accent),
                    ..MathBox::default()
                })
            }
        }
    }

    /// The glyphs of `id` at least `target` long along `axis` (in em at a
    /// font size of 1): the first variant long enough, else an assembly of
    /// parts, else the largest variant. A `fitted` accent instead takes the
    /// widest variant no wider than its base, as TeX's wide accents do.
    fn stretch_glyph(
        &self,
        id: GlyphId,
        construction: &Construction,
        axis: Axis,
        target: f32,
        fitted: bool,
    ) -> Stretched {
        let variants = &construction.variants;
        let pick = if fitted {
            variants.iter().take_while(|v| v.size <= target * 1.05).last().or(variants.first())
        } else {
            variants.iter().find(|v| v.size >= target)
        };
        if let Some(v) = pick {
            return self.single(v.glyph);
        }
        if !construction.parts.is_empty() {
            return self.assemble(&construction.parts, axis, target, construction.italic);
        }
        self.single(variants.last().map_or(id, |v| v.glyph))
    }

    fn single(&self, id: GlyphId) -> Stretched {
        let g = self.font.glyph(id);
        Stretched {
            pieces: vec![(id, 0.0, 0.0)],
            advance: g.advance,
            ink: g.ink.unwrap_or(Bounds::point(0.0, 0.0)),
            italic: g.italic,
        }
    }

    /// Parts end to end (bottom to top, or left to right), the extenders
    /// repeated until they reach `target`, with the overlaps spread evenly.
    fn assemble(&self, parts: &[Part], axis: Axis, target: f32, italic: f32) -> Stretched {
        let min_overlap = self.font.min_connector_overlap();
        let least = |a: &Part, b: &Part| min_overlap.min(a.end.min(b.start));
        let sequence = |repeats: usize| -> Vec<Part> {
            parts.iter().flat_map(|p| std::iter::repeat_n(*p, if p.extender { repeats } else { 1 })).collect()
        };
        let longest = |seq: &[Part]| {
            seq.iter().map(|p| p.full).sum::<f32>() - seq.windows(2).map(|w| least(&w[0], &w[1])).sum::<f32>()
        };
        let mut seq = sequence(0);
        if parts.iter().any(|p| p.extender && p.full > min_overlap) {
            let mut repeats = 0;
            while longest(&seq) < target && repeats < 500 {
                repeats += 1;
                seq = sequence(repeats);
            }
        }
        let total: f32 = seq.iter().map(|p| p.full).sum();
        let overlap = if seq.len() > 1 { (total - target) / (seq.len() - 1) as f32 } else { 0.0 };
        let mut drawn = Stretched { pieces: Vec::new(), advance: 0.0, ink: Bounds::point(0.0, 0.0), italic };
        let mut ink: Option<Bounds> = None;
        let mut position = 0.0;
        for (i, part) in seq.iter().enumerate() {
            if i > 0 {
                let previous = &seq[i - 1];
                let most = previous.end.min(part.start);
                position -= overlap.clamp(least(previous, part), most.max(least(previous, part)));
            }
            let (x, y) = match axis {
                Axis::Vertical => (0.0, position),
                Axis::Horizontal => (position, 0.0),
            };
            let g = self.font.glyph(part.glyph);
            if let Some(g_ink) = g.ink {
                let placed = g_ink.placed(x, y, 1.0);
                ink = Some(ink.map_or(placed, |i| i.union(placed)));
            }
            if axis == Axis::Vertical {
                drawn.advance = drawn.advance.max(g.advance);
            }
            drawn.pieces.push((part.glyph, x, y));
            position += part.full;
        }
        if axis == Axis::Horizontal {
            drawn.advance = position;
        }
        drawn.ink = ink.unwrap_or(Bounds::point(0.0, 0.0));
        drawn
    }

    /// Break only the outer display row, before a binary operator. Nested
    /// structures and fenced expressions move as units. Keep one SVG so
    /// the surrounding text's CFI paths remain unchanged.
    fn wrap(&self, children: &[Element], st: Style, width: f32) -> Option<MathBox> {
        let mut depth = 0usize;
        let mut breaks = vec![0];
        for (i, child) in children.iter().enumerate() {
            if child.name != "mo" {
                continue;
            }
            match child.text.trim() {
                "(" | "[" | "{" | "⟨" => depth += 1,
                ")" | "]" | "}" | "⟩" => depth = depth.saturating_sub(1),
                "=" | "+" | "-" | "−" | "±" | "≤" | "≥" | "≈" | "≠" | "⇒"
                    if depth == 0
                        && i > 0
                        && i + 1 < children.len()
                        && children[i - 1].name != "mo"
                        && child.attr("linebreak") != Some("nobreak") =>
                {
                    breaks.push(i)
                }
                _ => {}
            }
        }
        if breaks.len() == 1 {
            return None;
        }
        breaks.push(children.len());
        let mut lines = Vec::new();
        let mut start = 0;
        let mut used = 0.0;
        for pair in breaks.windows(2) {
            let term = self.row(&children[pair[0]..pair[1]], st, Request::default());
            // Allow for the infix operator's space when terms are joined.
            if used > 0.0 && used + term.width + 0.5 * st.size > width {
                lines.push(self.row(&children[start..pair[0]], st, Request::default()));
                start = pair[0];
                used = 0.0;
            }
            used += term.width + 0.5 * st.size;
        }
        if lines.is_empty() {
            return None;
        }
        lines.push(self.row(&children[start..], st, Request::default()));
        let mut out = MathBox {
            width: lines.iter().map(|line| line.width).fold(0.0, f32::max),
            ascent: lines[0].ascent,
            ..MathBox::default()
        };
        let mut top = out.ascent;
        for line in lines {
            let y = top - line.ascent;
            top = y - line.descent - 0.45 * st.size;
            out.descent = line.descent - y;
            out.add(line, 0.0, y);
        }
        Some(out)
    }

    /// Children side by side, operators spaced, fences stretched to the
    /// height of the rest.
    fn row(&self, children: &[Element], st: Style, req: Request) -> MathBox {
        let n = children.len();
        // An embellished row (one operator among spaces) passes the request on.
        let core = embellished_child(children);
        let form_of = |i: usize| -> Option<Form> {
            if Some(i) == core && req.form.is_some() {
                return req.form;
            }
            Some(if n > 1 && i == 0 {
                Form::Prefix
            } else if n > 1 && i == n - 1 {
                Form::Postfix
            } else {
                Form::Infix
            })
        };
        let stretchy: Vec<bool> = (0..n)
            .map(|i| {
                Some(i) != core
                    && self.stretches_vertically(&children[i], form_of(i).unwrap_or(Form::Infix), st)
            })
            .collect();
        let mut boxes: Vec<Option<MathBox>> = vec![None; n];
        for i in (0..n).filter(|&i| !stretchy[i]) {
            let child_req = if Some(i) == core {
                Request { form: form_of(i), ..req }
            } else {
                Request { form: form_of(i), ..Request::default() }
            };
            boxes[i] = Some(self.node(&children[i], st, child_req));
        }
        let extent = |boxes: &[Option<MathBox>]| {
            boxes.iter().flatten().fold(None, |acc: Option<(f32, f32)>, b| {
                Some(acc.map_or((b.ascent, b.descent), |(a, d)| (a.max(b.ascent), d.max(b.descent))))
            })
        };
        let (ascent, descent) = match extent(&boxes) {
            Some(e) => e,
            None => {
                // Only stretchy operators: they cover each other's normal size.
                let normal: Vec<Option<MathBox>> = (0..n)
                    .map(|i| {
                        Some(self.node(&children[i], st, Request { form: form_of(i), ..Request::default() }))
                    })
                    .collect();
                extent(&normal).unwrap_or((0.0, 0.0))
            }
        };
        for i in (0..n).filter(|&i| stretchy[i]) {
            let stretch = Some(Stretch::Vertical { ascent, descent });
            boxes[i] =
                Some(self.node(&children[i], st, Request { form: form_of(i), stretch, accent: false }));
        }

        let mut b = MathBox::default();
        let (mut ascent, mut descent) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut x = 0.0;
        let mut last_italic = 0.0;
        for (i, child) in boxes.into_iter().flatten().enumerate() {
            let (lspace, rspace) = match child.operator {
                Some(op) if Some(i) != core => (op.lspace, op.rspace),
                _ => (0.0, 0.0),
            };
            if Some(i) == core {
                b.operator = child.operator;
            }
            if n == 1 {
                b.top_accent = child.top_accent;
                b.combining = child.combining;
            }
            x += lspace;
            ascent = ascent.max(child.ascent);
            descent = descent.max(child.descent);
            last_italic = if rspace > 0.0 { 0.0 } else { child.italic };
            let width = child.width;
            b.add(child, x, 0.0);
            x += width + rspace;
        }
        b.width = x;
        b.italic = last_italic;
        (b.ascent, b.descent) = if ascent.is_finite() { (ascent, descent) } else { (0.0, 0.0) };
        b
    }

    /// Whether `e` is (or embellishes) an operator that stretches to the
    /// height of its row.
    fn stretches_vertically(&self, e: &Element, form: Form, st: Style) -> bool {
        let Some(op) = core_operator(e) else { return false };
        let props = self.operator_properties(op, form, st);
        props.has(STRETCHY) && !props.has(LARGEOP) && !operators::stretches_horizontally(&operator_text(op))
    }

    fn stretches_horizontally(&self, e: &Element, st: Style) -> bool {
        let Some(op) = core_operator(e) else { return false };
        let text = operator_text(op);
        self.operator_properties(op, Form::Infix, st).has(STRETCHY)
            && (operators::stretches_horizontally(&text)
                || single_char(&text)
                    .and_then(|c| self.font.glyph_id(c))
                    .is_some_and(|g| self.font.construction(g, Axis::Horizontal).is_some()))
    }

    fn padded(&self, e: &Element, st: Style, req: Request) -> MathBox {
        let content = self.row(&e.children, st, req);
        let dims = (content.width, content.ascent, content.descent);
        let get = |name: &str, current: f32| {
            e.attr(name).and_then(|v| self.pseudo_length(v, current, dims, st)).unwrap_or(current)
        };
        let width = get("width", content.width).max(0.0);
        let ascent = get("height", content.ascent);
        let descent = get("depth", content.descent);
        let lspace = get("lspace", 0.0);
        let voffset = get("voffset", 0.0);
        let mut b = MathBox { width, ascent, descent, operator: content.operator, ..MathBox::default() };
        b.add(content, lspace, voffset);
        b
    }

    /// An `<mpadded>` value: a length, a percentage or multiple of a
    /// dimension of the content (`50%height`, `2width`), added to the
    /// current value with a leading sign.
    fn pseudo_length(&self, value: &str, current: f32, (w, h, d): (f32, f32, f32), st: Style) -> Option<f32> {
        let value = value.trim();
        let (sign, rest) = match value.as_bytes().first() {
            Some(b'+') => (Some(1.0), &value[1..]),
            Some(b'-') => (Some(-1.0), &value[1..]),
            _ => (None, value),
        };
        let pseudo = [("width", w), ("height", h), ("depth", d)];
        let amount = match pseudo.iter().find(|(name, _)| rest.ends_with(name)) {
            Some((name, dim)) => {
                let number = rest[..rest.len() - name.len()].trim();
                match number.strip_suffix('%') {
                    Some(p) => p.trim().parse::<f32>().ok()? / 100.0 * dim,
                    None if number.is_empty() => *dim,
                    None => number.parse::<f32>().ok()? * dim,
                }
            }
            None => self.length(rest, st, Some(current))?,
        };
        Some(match sign {
            Some(s) => current + s * amount,
            None => amount,
        })
    }

    /// Lines around or across content, for `<menclose>` and `<merror>`.
    fn enclosed(&self, content: MathBox, notations: &[&str], st: Style) -> MathBox {
        let has = |n: &str| notations.contains(&n);
        let t = self.rule(st);
        let pad = 0.1 * st.size + t;
        let boxed = has("box") || has("roundedbox");
        let left = boxed || has("left") || has("longdiv");
        let right = boxed || has("right") || has("actuarial") || has("madruwb");
        let top = boxed || has("top") || has("longdiv") || has("actuarial");
        let bottom = boxed || has("bottom") || has("madruwb");
        let circle = has("circle");
        let side = |on: bool| if on || circle { pad + t } else { 0.0 };
        let (mut l, mut r, mut up, mut down) = (side(left), side(right), side(top), side(bottom));
        if circle {
            // An ellipse through the corners of the padded content.
            let extra_x = (content.width / 2.0 + pad) * (std::f32::consts::SQRT_2 - 1.0);
            let extra_y = (content.height() / 2.0 + pad) * (std::f32::consts::SQRT_2 - 1.0);
            l = l.max(pad + t + extra_x);
            r = r.max(pad + t + extra_x);
            up = up.max(pad + t + extra_y);
            down = down.max(pad + t + extra_y);
        }
        let mut b = MathBox {
            width: content.width + l + r,
            ascent: content.ascent + up,
            descent: content.descent + down,
            operator: content.operator,
            ..MathBox::default()
        };
        let (x0, x1, y0, y1) = (t / 2.0, b.width - t / 2.0, -b.descent + t / 2.0, b.ascent - t / 2.0);
        let line = |x0: f32, y0: f32, x1: f32, y1: f32| Item::Line { x0, y0, x1, y1, thickness: t };
        let (cx0, cx1) = (l, l + content.width);
        let (cy0, cy1) = (-content.descent, content.ascent);
        if has("roundedbox") {
            let radius = (0.25 * st.size).min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
            b.items.push(Item::RoundRect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
                radius,
                thickness: t,
            });
        } else {
            if left {
                b.items.push(line(x0, y0, x0, y1));
            }
            if right {
                b.items.push(line(x1, y0, x1, y1));
            }
            if top {
                b.items.push(line(x0, y1, x1, y1));
            }
            if bottom {
                b.items.push(line(x0, y0, x1, y0));
            }
        }
        if circle {
            b.items.push(Item::Ellipse {
                cx: b.width / 2.0,
                cy: (y0 + y1) / 2.0,
                rx: (x1 - x0) / 2.0,
                ry: (y1 - y0) / 2.0,
                thickness: t,
            });
        }
        let axis = self.c(C::AxisHeight, st);
        if has("horizontalstrike") {
            b.items.push(line(cx0, axis, cx1, axis));
        }
        if has("verticalstrike") {
            let mid = (cx0 + cx1) / 2.0;
            b.items.push(line(mid, cy0, mid, cy1));
        }
        if has("updiagonalstrike") {
            b.items.push(line(cx0, cy0, cx1, cy1));
        }
        if has("downdiagonalstrike") {
            b.items.push(line(cx0, cy1, cx1, cy0));
        }
        b.add(content, l, 0.0);
        b
    }

    fn radical(&self, base: MathBox, index: Option<MathBox>, st: Style) -> MathBox {
        let size = st.size;
        let t = self.c(C::RadicalRuleThickness, st);
        let mut gap = if st.display {
            self.c(C::RadicalDisplayStyleVerticalGap, st)
        } else {
            self.c(C::RadicalVerticalGap, st)
        };
        let target = base.height() + gap + t;
        let sign = self.font.glyph_id('√').map(|id| match self.font.construction(id, Axis::Vertical) {
            Some(c) => self.stretch_glyph(id, &c, Axis::Vertical, target / size, false),
            None => self.single(id),
        });
        let Some(sign) = sign else {
            self.fail(Error::MissingGlyph('√'));
            return base;
        };
        let sign_height = (sign.ink.y1 - sign.ink.y0) * size;
        if sign_height > target {
            // A larger sign leaves the content in the middle.
            gap += (sign_height - target) / 2.0;
        }
        let rule_top = base.ascent + gap + t;
        let dy = rule_top - sign.ink.y1 * size;
        let sign_width = sign.advance * size;

        let mut b = MathBox::default();
        let mut x = 0.0;
        let mut ascent = rule_top + self.c(C::RadicalExtraAscender, st);
        if let Some(index) = index {
            let before = self.c(C::RadicalKernBeforeDegree, st);
            let after = self.c(C::RadicalKernAfterDegree, st);
            let raise = self.font.constant(C::RadicalDegreeBottomRaisePercent) * sign_height;
            let index_y = sign.ink.y0 * size + dy + raise + index.descent;
            ascent = ascent.max(index_y + index.ascent);
            let index_x = before.max(0.0);
            x = (index_x + index.width + after).max(0.0);
            b.add(index, index_x, index_y);
        }
        b.items.extend(pieces(&sign, x, dy, size));
        b.items.push(Item::Rect { x: x + sign_width, y: rule_top - t, width: base.width, height: t });
        b.width = x + sign_width + base.width;
        b.ascent = ascent;
        b.descent = base.descent.max(-(sign.ink.y0 * size + dy));
        b.add(base, x + sign_width, 0.0);
        b
    }

    fn fraction(&self, e: &Element, st: Style, req: Request) -> MathBox {
        let child = if st.display { st.inline() } else { st.script(self.font) };
        let numerator = self.node(&e.child(0), child, req);
        let denominator = self.node(&e.child(1), child.cramped(), Request::default());
        let default = self.c(C::FractionRuleThickness, st);
        let t = match e.attr("linethickness") {
            None => default,
            Some("thin") => default / 2.0,
            Some("medium") => default,
            Some("thick") => default * 2.0,
            Some(v) => self.length(v, st, Some(default)).unwrap_or(default),
        }
        .max(0.0);
        let axis = self.c(C::AxisHeight, st);
        let (up, down) = if t > 0.0 {
            let (shift_up, shift_down, gap_num, gap_den) = if st.display {
                (
                    C::FractionNumeratorDisplayStyleShiftUp,
                    C::FractionDenominatorDisplayStyleShiftDown,
                    C::FractionNumDisplayStyleGapMin,
                    C::FractionDenomDisplayStyleGapMin,
                )
            } else {
                (
                    C::FractionNumeratorShiftUp,
                    C::FractionDenominatorShiftDown,
                    C::FractionNumeratorGapMin,
                    C::FractionDenominatorGapMin,
                )
            };
            (
                self.c(shift_up, st).max(axis + t / 2.0 + self.c(gap_num, st) + numerator.descent),
                self.c(shift_down, st).max(denominator.ascent + self.c(gap_den, st) - (axis - t / 2.0)),
            )
        } else {
            let (top, bottom, min_gap) = if st.display {
                (
                    C::StackTopDisplayStyleShiftUp,
                    C::StackBottomDisplayStyleShiftDown,
                    C::StackDisplayStyleGapMin,
                )
            } else {
                (C::StackTopShiftUp, C::StackBottomShiftDown, C::StackGapMin)
            };
            let (mut up, mut down) = (self.c(top, st), self.c(bottom, st));
            let gap = (up - numerator.descent) - (denominator.ascent - down);
            let min_gap = self.c(min_gap, st);
            if gap < min_gap {
                up += (min_gap - gap) / 2.0;
                down += (min_gap - gap) / 2.0;
            }
            (up, down)
        };

        // Room on both sides, and the bar a little longer than the content.
        let side = 0.06 * st.size;
        let overhang = 0.06 * st.size;
        let inner = numerator.width.max(denominator.width);
        let bar = inner + 2.0 * overhang;
        let align = |b: &MathBox, attr: &str| {
            let free = inner - b.width;
            side + overhang
                + match e.attr(attr) {
                    Some("left") => 0.0,
                    Some("right") => free,
                    _ => free / 2.0,
                }
        };
        let mut b = MathBox {
            width: bar + 2.0 * side,
            ascent: (up + numerator.ascent).max(axis + t / 2.0),
            descent: (down + denominator.descent).max(-(axis - t / 2.0)),
            operator: numerator.operator,
            ..MathBox::default()
        };
        if t > 0.0 {
            b.items.push(Item::Rect { x: side, y: axis - t / 2.0, width: bar, height: t });
        }
        let (nx, dx) = (align(&numerator, "numalign"), align(&denominator, "denomalign"));
        b.add(numerator, nx, up);
        b.add(denominator, dx, -down);
        b
    }

    fn scripts(&self, e: &Element, st: Style, req: Request) -> MathBox {
        let base = self.node(&e.child(0), st, req);
        let script = st.script(self.font);
        let (sub, sup) = match e.name.as_str() {
            "msub" => (Some(self.node(&e.child(1), script.cramped(), Request::default())), None),
            "msup" => (None, Some(self.node(&e.child(1), script, Request::default()))),
            _ => (
                Some(self.node(&e.child(1), script.cramped(), Request::default())),
                Some(self.node(&e.child(2), script, Request::default())),
            ),
        };
        self.attach_scripts(base, vec![], vec![(sub, sup)], st)
    }

    /// Shifts of a subscript (down) and superscript (up) on `base`.
    fn script_shifts(
        &self,
        base: &MathBox,
        sub: Option<&MathBox>,
        sup: Option<&MathBox>,
        st: Style,
    ) -> (f32, f32) {
        let c = |k| self.c(k, st);
        let down = sub.map_or(0.0, |sub| {
            c(C::SubscriptShiftDown)
                .max(base.descent + c(C::SubscriptBaselineDropMin))
                .max(sub.ascent - c(C::SubscriptTopMax))
        });
        let up = sup.map_or(0.0, |sup| {
            let shift = if st.cramped { c(C::SuperscriptShiftUpCramped) } else { c(C::SuperscriptShiftUp) };
            shift
                .max(base.ascent - c(C::SuperscriptBaselineDropMax))
                .max(sup.descent + c(C::SuperscriptBottomMin))
        });
        let (mut up, mut down) = (up, down);
        if let (Some(sub), Some(sup)) = (sub, sup) {
            let gap = (up - sup.descent) - (sub.ascent - down);
            let min_gap = c(C::SubSuperscriptGapMin);
            if gap < min_gap {
                // Raise the superscript as far as allowed, then lower the subscript.
                let deficit = min_gap - gap;
                let room = (c(C::SuperscriptBottomMaxWithSubscript) - (up - sup.descent)).max(0.0);
                let raise = room.min(deficit);
                up += raise;
                down += deficit - raise;
            }
        }
        (up, down)
    }

    /// Scripts on `base`: pairs (subscript, superscript) before and after it.
    fn attach_scripts(
        &self,
        base: MathBox,
        pre: Vec<(Option<MathBox>, Option<MathBox>)>,
        post: Vec<(Option<MathBox>, Option<MathBox>)>,
        st: Style,
    ) -> MathBox {
        let (mut up, mut down) = (0.0f32, 0.0f32);
        for (sub, sup) in pre.iter().chain(&post) {
            let (u, d) = self.script_shifts(&base, sub.as_ref(), sup.as_ref(), st);
            up = up.max(u);
            down = down.max(d);
        }
        let space = self.c(C::SpaceAfterScript, st);
        let mut b = MathBox { operator: base.operator, ..MathBox::default() };
        let (mut ascent, mut descent) = (base.ascent, base.descent);
        let mut extend = |s: &MathBox, y: f32| {
            ascent = ascent.max(y + s.ascent);
            descent = descent.max(s.descent - y);
        };
        let mut x = 0.0;
        for (sub, sup) in pre {
            let width = sub.as_ref().map_or(0.0, |s| s.width).max(sup.as_ref().map_or(0.0, |s| s.width));
            // Prescripts are right aligned, against the base.
            if let Some(sub) = sub {
                extend(&sub, -down);
                let sx = x + width - sub.width;
                b.add(sub, sx, -down);
            }
            if let Some(sup) = sup {
                extend(&sup, up);
                let sx = x + width - sup.width;
                b.add(sup, sx, up);
            }
            x += width + space;
        }
        let base_width = base.width;
        let italic = base.italic;
        b.add(base, x, 0.0);
        x += base_width;
        let mut end = x;
        for (i, (sub, sup)) in post.into_iter().enumerate() {
            // The subscript tucks under a slanted base, the superscript does not.
            let sub_x = if i == 0 { x - italic } else { x };
            let mut width: f32 = 0.0;
            if let Some(sub) = sub {
                extend(&sub, -down);
                width = width.max(sub_x - x + sub.width);
                b.add(sub, sub_x, -down);
            }
            if let Some(sup) = sup {
                extend(&sup, up);
                width = width.max(sup.width);
                b.add(sup, x, up);
            }
            x += width;
            end = x + space;
        }
        b.width = end;
        b.ascent = ascent;
        b.descent = descent;
        b
    }

    fn multiscripts(&self, e: &Element, st: Style, req: Request) -> MathBox {
        let base = self.node(&e.child(0), st, req);
        let script = st.script(self.font);
        let mut post = Vec::new();
        let mut pre = Vec::new();
        let mut current = &mut post;
        let mut pending: Vec<&Element> = Vec::new();
        for child in e.children.iter().skip(1) {
            if child.name == "mprescripts" {
                pending.clear();
                current = &mut pre;
                continue;
            }
            pending.push(child);
            if pending.len() == 2 {
                let lay = |el: &Element, style: Style| {
                    (el.name != "none").then(|| self.node(el, style, Request::default()))
                };
                current.push((lay(pending[0], script.cramped()), lay(pending[1], script)));
                pending.clear();
            }
        }
        self.attach_scripts(base, pre, post, st)
    }

    fn under_over(&self, e: &Element, st: Style, req: Request) -> MathBox {
        let base_el = e.child(0);
        let (under_el, over_el) = match e.name.as_str() {
            "munder" => (Some(e.child(1)), None),
            "mover" => (None, Some(e.child(1))),
            _ => (Some(e.child(1)), Some(e.child(2))),
        };
        let base_op = core_operator(&base_el)
            .map(|op| self.operator_properties(op, req.form.unwrap_or(Form::Infix), st));
        if base_op.is_some_and(|o| o.has(MOVABLELIMITS)) && !st.display {
            // Limits beside the operator, as scripts, out of display style.
            let base = self.node(&base_el, st, req);
            let script = st.script(self.font);
            let sub = under_el.map(|u| self.node(&u, script.cramped(), Request::default()));
            let sup = over_el.map(|o| self.node(&o, script, Request::default()));
            return self.attach_scripts(base, vec![], vec![(sub, sup)], st);
        }
        let is_accent = |el: &Option<Element>, attr: &str| {
            let Some(el) = el else { return false };
            match e.attr(attr) {
                Some(v) => v == "true",
                None => core_operator(el).is_some_and(|op| {
                    self.operator_properties(op, Form::Postfix, st.script(self.font)).has(ACCENT)
                }),
            }
        };
        let accent = is_accent(&over_el, "accent");
        let accent_under = is_accent(&under_el, "accentunder");
        let over_style = if accent { st.inline().cramped() } else { st.script(self.font) };
        let under_style = if accent_under { st.inline() } else { st.script(self.font).cramped() };

        // Lay out what does not stretch, then stretch the rest to its width.
        let base_stretchy = req.stretch.is_none() && self.stretches_horizontally(&base_el, st);
        let under_stretchy = under_el.as_ref().is_some_and(|u| self.stretches_horizontally(u, under_style));
        let over_stretchy = over_el.as_ref().is_some_and(|o| self.stretches_horizontally(o, over_style));
        let lay = |el: &Element, style: Style, request: Request| self.node(el, style, request);
        let script_req = |is_accent: bool| Request { accent: is_accent, ..Request::default() };
        let mut base = (!base_stretchy).then(|| lay(&base_el, st, req));
        let mut under = under_el
            .as_ref()
            .filter(|_| !under_stretchy)
            .map(|u| lay(u, under_style, script_req(accent_under)));
        let mut over =
            over_el.as_ref().filter(|_| !over_stretchy).map(|o| lay(o, over_style, script_req(accent)));
        let widest = |boxes: [&Option<MathBox>; 3]| {
            boxes
                .iter()
                .filter_map(|b| b.as_ref())
                .map(|b| b.width)
                .fold(None, |m: Option<f32>, w| Some(m.map_or(w, |m| m.max(w))))
        };
        let target = widest([&base, &under, &over]).unwrap_or_else(|| {
            let normal = [
                Some(lay(&base_el, st, req)),
                under_el.as_ref().map(|u| lay(u, under_style, script_req(accent_under))),
                over_el.as_ref().map(|o| lay(o, over_style, script_req(accent))),
            ];
            widest([&normal[0], &normal[1], &normal[2]]).unwrap_or(0.0)
        });
        let stretch = Some(Stretch::Horizontal { width: target });
        if base.is_none() {
            base = Some(lay(&base_el, st, Request { stretch, ..req }));
        }
        if under.is_none()
            && let Some(u) = &under_el
        {
            under = Some(lay(u, under_style, Request { stretch, ..script_req(accent_under) }));
        }
        if over.is_none()
            && let Some(o) = &over_el
        {
            over = Some(lay(o, over_style, Request { stretch, ..script_req(accent) }));
        }
        let base = base.unwrap_or_default();
        let limits = base.operator.is_some_and(|o| o.has(LARGEOP));
        let c = |k| self.c(k, st);
        let accent_gap = c(C::OverbarVerticalGap) / 2.0;

        let width = [Some(&base), under.as_ref(), over.as_ref()]
            .iter()
            .flatten()
            .map(|b| b.width)
            .fold(0.0f32, f32::max);
        let base_x = (width - base.width) / 2.0;
        let mut placed: Vec<(MathBox, f32, f32)> = Vec::new();
        let mut ascent = base.ascent;
        let mut descent = base.descent;
        if let Some(over) = over {
            let y = if accent {
                // Combining accents are drawn to clear a lowercase letter:
                // raised by what the base has above that height, and by no
                // less than they need to clear it.
                let stacked = base.ascent + accent_gap + over.descent;
                if over.combining {
                    (base.ascent - c(C::AccentBaseHeight)).max(0.0).max(stacked)
                } else {
                    stacked
                }
            } else if limits {
                base.ascent + c(C::UpperLimitBaselineRiseMin).max(c(C::UpperLimitGapMin) + over.descent)
            } else if over_stretchy {
                base.ascent + c(C::StretchStackGapBelowMin) + over.descent
            } else if base_stretchy {
                c(C::StretchStackTopShiftUp).max(base.ascent + c(C::StretchStackGapAboveMin) + over.descent)
            } else {
                base.ascent + c(C::OverbarVerticalGap) + over.descent
            };
            let extra = if accent || limits { 0.0 } else { c(C::OverbarExtraAscender) };
            ascent = ascent.max(y + over.ascent + extra);
            let x = if accent {
                let attach = base_x + base.top_accent.unwrap_or(base.width / 2.0);
                attach - over.top_accent.unwrap_or(over.width / 2.0)
            } else {
                (width - over.width) / 2.0 + if limits { base.italic / 2.0 } else { 0.0 }
            };
            placed.push((over, x, y));
        }
        if let Some(under) = under {
            let drop = if accent_under {
                (base.descent + accent_gap + under.ascent).max(0.0)
            } else if limits {
                base.descent + c(C::LowerLimitBaselineDropMin).max(c(C::LowerLimitGapMin) + under.ascent)
            } else if under_stretchy {
                base.descent + c(C::StretchStackGapAboveMin) + under.ascent
            } else if base_stretchy {
                c(C::StretchStackBottomShiftDown)
                    .max(base.descent + c(C::StretchStackGapBelowMin) + under.ascent)
            } else {
                base.descent + c(C::UnderbarVerticalGap) + under.ascent
            };
            let extra = if accent_under || limits { 0.0 } else { c(C::UnderbarExtraDescender) };
            descent = descent.max(drop + under.descent + extra);
            let x = (width - under.width) / 2.0 - if limits { base.italic / 2.0 } else { 0.0 };
            placed.push((under, x, -drop));
        }
        // Accents moved to their attachment point can stick out: keep them in the box.
        let left = placed.iter().map(|(_, x, _)| *x).fold(0.0f32, f32::min);
        let right = placed.iter().map(|(b, x, _)| x + b.width).fold(width, f32::max);
        let mut b = MathBox {
            width: right - left,
            ascent,
            descent,
            operator: base.operator,
            top_accent: base.top_accent.map(|t| t + base_x - left),
            ..MathBox::default()
        };
        b.add(base, base_x - left, 0.0);
        for (child, x, y) in placed {
            b.add(child, x - left, y);
        }
        b
    }

    fn table(&self, e: &Element, st: Style) -> MathBox {
        let cell_style = Style { display: e.attr("displaystyle") == Some("true"), ..st };
        let list = |value: Option<&str>| -> Vec<String> {
            value.map(|v| v.split_whitespace().map(str::to_string).collect()).unwrap_or_default()
        };
        let pick = |values: &[String], i: usize| values.get(i).or(values.last()).cloned();

        // Rows of (cell box, column alignment, row alignment).
        let table_columns = list(e.attr("columnalign"));
        let table_rows = list(e.attr("rowalign"));
        let mut rows: Vec<Vec<(MathBox, String, String)>> = Vec::new();
        for (r, row) in e.children.iter().enumerate() {
            let (cells, row_attrs): (Vec<&Element>, Option<&Element>) = match row.name.as_str() {
                "mtr" => (row.children.iter().collect(), Some(row)),
                // The label of a labeled row is left out.
                "mlabeledtr" => (row.children.iter().skip(1).collect(), Some(row)),
                _ => (vec![row], None),
            };
            let row_columns = list(row_attrs.and_then(|r| r.attr("columnalign")));
            let row_align = row_attrs.and_then(|r| r.attr("rowalign")).map(str::to_string);
            let mut out = Vec::new();
            for (c, cell) in cells.into_iter().enumerate() {
                let content = if cell.name == "mtd" {
                    self.row(&cell.children, cell_style, Request::default())
                } else {
                    self.node(cell, cell_style, Request::default())
                };
                let column_align = cell
                    .attr("columnalign")
                    .map(str::to_string)
                    .or_else(|| pick(&row_columns, c))
                    .or_else(|| pick(&table_columns, c))
                    .unwrap_or_else(|| "center".into());
                let row_align = cell
                    .attr("rowalign")
                    .map(str::to_string)
                    .or_else(|| row_align.clone())
                    .or_else(|| pick(&table_rows, r))
                    .unwrap_or_else(|| "baseline".into());
                out.push((content, column_align, row_align));
            }
            rows.push(out);
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return MathBox::default();
        }

        let column_spacing = list(e.attr("columnspacing"));
        let row_spacing = list(e.attr("rowspacing"));
        let spacing = |values: &[String], i: usize, default: f32| {
            pick(values, i).and_then(|v| self.length(&v, st, Some(default))).unwrap_or(default)
        };
        let frame = e.attr("frame").is_some_and(|f| f == "solid" || f == "dashed");
        let frame_spacing = list(e.attr("framespacing"));
        let (frame_x, frame_y) = if frame {
            (spacing(&frame_spacing, 0, 0.4 * st.size), {
                let ex = 0.5 * self.font.x_height() * st.size;
                frame_spacing.get(1).and_then(|v| self.length(v, st, Some(ex))).unwrap_or(ex)
            })
        } else {
            (0.0, 0.0)
        };

        let mut widths = vec![0.0f32; columns];
        let mut heights: Vec<(f32, f32)> = Vec::new();
        for row in &rows {
            let (mut a, mut d) = (0.0f32, 0.0f32);
            for (c, (cell, ..)) in row.iter().enumerate() {
                widths[c] = widths[c].max(cell.width);
                a = a.max(cell.ascent);
                d = d.max(cell.descent);
            }
            heights.push((a, d));
        }
        let column_gaps: Vec<f32> =
            (0..columns.saturating_sub(1)).map(|i| spacing(&column_spacing, i, 0.8 * st.size)).collect();
        let ex = self.font.x_height() * st.size;
        let row_gaps: Vec<f32> =
            (0..rows.len().saturating_sub(1)).map(|i| spacing(&row_spacing, i, ex)).collect();
        let total_width = widths.iter().sum::<f32>() + column_gaps.iter().sum::<f32>() + 2.0 * frame_x;
        let total_height =
            heights.iter().map(|(a, d)| a + d).sum::<f32>() + row_gaps.iter().sum::<f32>() + 2.0 * frame_y;

        // The table is centered on the math axis, unless `align` says otherwise.
        let axis = self.c(C::AxisHeight, st);
        let top = match e.attr("align").and_then(|a| a.split_whitespace().next()) {
            Some("top") => 0.0,
            Some("bottom") => total_height,
            Some("baseline") => total_height / 2.0,
            _ => total_height / 2.0 + axis,
        };
        let mut b =
            MathBox { width: total_width, ascent: top, descent: total_height - top, ..MathBox::default() };

        let column_x: Vec<f32> = (0..columns)
            .scan(frame_x, |x, c| {
                let at = *x;
                *x += widths[c] + column_gaps.get(c).copied().unwrap_or(0.0);
                Some(at)
            })
            .collect();
        let t = self.rule(st);
        let row_lines = list(e.attr("rowlines"));
        let column_lines = list(e.attr("columnlines"));
        let mut y = top - frame_y;
        let row_count = rows.len();
        for (r, row) in rows.into_iter().enumerate() {
            let (a, d) = heights[r];
            let baseline = y - a;
            for (c, (cell, column_align, row_align)) in row.into_iter().enumerate() {
                let x = column_x[c]
                    + match column_align.as_str() {
                        "left" => 0.0,
                        "right" => widths[c] - cell.width,
                        _ => (widths[c] - cell.width) / 2.0,
                    };
                let cell_y = match row_align.as_str() {
                    "top" => y - cell.ascent,
                    "bottom" => baseline - d + cell.descent,
                    "center" | "axis" => baseline + (a - d) / 2.0 - (cell.ascent - cell.descent) / 2.0,
                    _ => baseline,
                };
                b.add(cell, x, cell_y);
            }
            y = baseline - d;
            if r + 1 < row_count {
                let gap = row_gaps[r];
                if pick(&row_lines, r).is_some_and(|l| l != "none") {
                    b.items.push(Item::Line {
                        x0: 0.0,
                        y0: y - gap / 2.0,
                        x1: total_width,
                        y1: y - gap / 2.0,
                        thickness: t,
                    });
                }
                y -= gap;
            }
        }
        for c in 0..columns.saturating_sub(1) {
            if pick(&column_lines, c).is_some_and(|l| l != "none") {
                let x = column_x[c] + widths[c] + column_gaps[c] / 2.0;
                b.items.push(Item::Line { x0: x, y0: -b.descent, x1: x, y1: b.ascent, thickness: t });
            }
        }
        if frame {
            let h = t / 2.0;
            let (x0, x1, y0, y1) = (h, total_width - h, -b.descent + h, b.ascent - h);
            for (ax, ay, bx, by) in [(x0, y0, x1, y0), (x1, y0, x1, y1), (x1, y1, x0, y1), (x0, y1, x0, y0)] {
                b.items.push(Item::Line { x0: ax, y0: ay, x1: bx, y1: by, thickness: t });
            }
        }
        b
    }
}

/// Items for the glyphs of a stretched operator, moved by (`x`, `y`).
fn pieces(drawn: &Stretched, x: f32, y: f32, size: f32) -> Vec<Item> {
    drawn
        .pieces
        .iter()
        .map(|&(glyph, px, py)| Item::Glyph { glyph, x: x + px * size, y: y + py * size, size })
        .collect()
}

fn shift_box(mut b: MathBox, dx: f32) -> MathBox {
    b.items = b.items.into_iter().map(|i| i.moved(dx, 0.0)).collect();
    b.top_accent = b.top_accent.map(|t| t + dx);
    b
}

/// Token text as MathML reads it: no white space at the ends, runs of it
/// inside as one space.
fn collapse(text: &str) -> String {
    text.split([' ', '\t', '\n', '\r']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The text of an `<mo>`, with a hyphen drawn as the minus sign it means.
fn operator_text(e: &Element) -> String {
    let text = collapse(&e.text);
    if text == "-" { "−".to_string() } else { text }
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// The combining form of a spacing accent, drawn over a base.
fn accent_form(c: char) -> Option<char> {
    Some(match c {
        '^' | 'ˆ' => '\u{0302}',
        '~' | '˜' => '\u{0303}',
        'ˇ' => '\u{030C}',
        '˘' => '\u{0306}',
        '˙' => '\u{0307}',
        '¨' => '\u{0308}',
        '´' => '\u{0301}',
        '`' => '\u{0300}',
        '˚' => '\u{030A}',
        '¯' | '‾' => '\u{0305}',
        '_' => '\u{0332}',
        _ => return None,
    })
}

/// The character whose glyph grows for a stretchy accent.
fn stretchy_form(c: char) -> Option<char> {
    Some(match c {
        '\u{0304}' => '\u{0305}',
        _ => accent_form(c)?,
    })
}

/// Accents designed to sit over lowercase letters at their own height: the
/// combining marks, but not the lines and arrows, which stack over their base.
fn is_designed_accent(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{0331}') && !matches!(c, '\u{0305}')
}

/// Width of a space character the font lacks, in em.
fn space_width(c: char) -> Option<f32> {
    Some(match c {
        ' ' | '\u{00A0}' => 0.25,
        '\u{2000}' | '\u{2002}' => 0.5,
        '\u{2001}' | '\u{2003}' => 1.0,
        '\u{2004}' => 1.0 / 3.0,
        '\u{2005}' => 0.25,
        '\u{2006}' => 1.0 / 6.0,
        '\u{2007}' => 0.5,
        '\u{2008}' => 0.25,
        '\u{2009}' => 0.2,
        '\u{200A}' => 0.1,
        '\u{202F}' => 0.2,
        '\u{205F}' => 4.0 / 18.0,
        '\u{3000}' => 1.0,
        '\t' => 0.25,
        _ => return None,
    })
}

/// Characters drawn as nothing: invisible operators, joiners, marks.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{00AD}' | '\u{FE00}'..='\u{FE0F}')
}

/// Space-like elements: white space and phantoms of it, which leave an
/// operator next to them embellished.
fn is_space_like(e: &Element) -> bool {
    match e.name.as_str() {
        "mtext" | "mspace" => true,
        "mrow" | "mstyle" | "mphantom" | "mpadded" => e.children.iter().all(is_space_like),
        _ => false,
    }
}

/// The `<mo>` that `e` is or embellishes.
fn core_operator(e: &Element) -> Option<&Element> {
    match e.name.as_str() {
        "mo" => Some(e),
        "msub" | "msup" | "msubsup" | "munder" | "mover" | "munderover" | "mmultiscripts" | "mfrac" => {
            e.children.first().and_then(core_operator)
        }
        "mrow" | "mstyle" | "mphantom" | "mpadded" => {
            embellished_child(&e.children).and_then(|i| core_operator(&e.children[i]))
        }
        _ => None,
    }
}

/// The one child of a row that is not space-like, if it is an embellished operator.
fn embellished_child(children: &[Element]) -> Option<usize> {
    let mut found = None;
    for (i, child) in children.iter().enumerate() {
        if is_space_like(child) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(i);
    }
    found.filter(|&i| core_operator(&children[i]).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::font;

    fn lay(markup: &str) -> MathBox {
        let doc = roxmltree::Document::parse(markup).expect("valid MathML");
        let root = crate::tree::from_node(doc.root_element());
        let display = doc.root_element().attribute("display") == Some("block");
        layout(font(), &root, display, f32::INFINITY).expect("laid out")
    }

    fn glyph_count(b: &MathBox) -> usize {
        b.items.iter().filter(|i| matches!(i, Item::Glyph { .. })).count()
    }

    #[test]
    fn a_letter_sits_on_the_baseline() {
        let b = lay("<math><mi>x</mi></math>");
        assert!(b.ascent > 0.4 && b.ascent < 0.5, "{b:?}");
        assert!(b.descent.abs() < 0.05);
        assert!(b.width > 0.45 && b.width < 0.6);
        assert_eq!(glyph_count(&b), 1);
    }

    #[test]
    fn operators_are_spaced() {
        let tight = lay("<math><mi>a</mi><mi>b</mi></math>");
        let spaced = lay("<math><mi>a</mi><mo>+</mo><mi>b</mi></math>");
        let plus = lay("<math><mo>+</mo></math>");
        let gap = spaced.width - tight.width - plus.width;
        assert!((gap - 8.0 / 18.0).abs() < 0.01, "medium spaces around +: {gap}");
    }

    #[test]
    fn fractions_straddle_the_axis() {
        let f = lay("<math><mfrac><mi>a</mi><mi>b</mi></mfrac></math>");
        let axis = font().constant(C::AxisHeight);
        // Numerator above the bar, denominator below the baseline.
        assert!(f.ascent > axis + 0.4 && f.descent > 0.2, "{f:?}");
        let bar = f.items.iter().find_map(|i| match i {
            Item::Rect { y, height, width, .. } => Some((*y, *height, *width)),
            _ => None,
        });
        let (y, height, width) = bar.expect("a fraction bar");
        assert!((y + height / 2.0 - axis).abs() < 1e-4);
        assert!(width < f.width && width > 0.4);
        // Display style is roomier and keeps the letters full size.
        let d = lay(r#"<math display="block"><mfrac><mi>a</mi><mi>b</mi></mfrac></math>"#);
        assert!(d.ascent > f.ascent && d.descent > f.descent && d.width > f.width);
        // Without a bar, the numerator and denominator stack.
        let stack = lay(r#"<math><mfrac linethickness="0"><mi>a</mi><mi>b</mi></mfrac></math>"#);
        assert!(!stack.items.iter().any(|i| matches!(i, Item::Rect { .. })));
    }

    #[test]
    fn nested_fractions_shrink() {
        let one = lay("<math><mfrac><mn>1</mn><mn>2</mn></mfrac></math>");
        let nested = lay("<math><mfrac><mn>1</mn><mfrac><mn>1</mn><mn>2</mn></mfrac></mfrac></math>");
        let sizes: Vec<f32> = nested
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Glyph { size, .. } => Some(*size),
                _ => None,
            })
            .collect();
        assert_eq!(sizes.len(), 3);
        assert!((sizes[0] - 0.8).abs() < 1e-4 && (sizes[1] - 0.6).abs() < 1e-4, "{sizes:?}");
        assert!(nested.descent > one.descent);
    }

    #[test]
    fn scripts_rise_and_drop() {
        let x = lay("<math><mi>x</mi></math>");
        let sup = lay("<math><msup><mi>x</mi><mn>2</mn></msup></math>");
        let sub = lay("<math><msub><mi>x</mi><mn>2</mn></msub></math>");
        let both = lay("<math><msubsup><mi>x</mi><mn>1</mn><mn>2</mn></msubsup></math>");
        let up = font().constant(C::SuperscriptShiftUp);
        let down = font().constant(C::SubscriptShiftDown);
        assert!(sup.ascent >= up + 0.3 && sup.descent < 0.05, "{sup:?}");
        assert!(sub.descent >= down && sub.ascent <= x.ascent + 1e-4, "{sub:?}");
        assert!(both.ascent >= sup.ascent - 1e-4 && both.descent >= sub.descent - 1e-4);
        assert!(sup.width > x.width && sub.width > x.width);
        // Scripts are smaller.
        let sizes: Vec<f32> = both
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Glyph { size, .. } => Some(*size),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, [1.0, 0.8, 0.8]);
    }

    #[test]
    fn roots_cover_their_content() {
        let x = lay("<math><mi>x</mi></math>");
        let sqrt = lay("<math><msqrt><mi>x</mi></msqrt></math>");
        assert!(sqrt.ascent > x.ascent + font().constant(C::RadicalVerticalGap));
        assert!(sqrt.width > x.width + 0.5);
        let rule = sqrt.items.iter().find_map(|i| match i {
            Item::Rect { y, height, width, .. } => Some((*y + *height, *width)),
            _ => None,
        });
        let (rule_top, rule_width) = rule.expect("an overbar");
        assert!((rule_width - x.width).abs() < 1e-4);
        assert!(rule_top <= sqrt.ascent && rule_top > x.ascent);
        // A taller radicand takes a taller sign.
        let tall = lay("<math><msqrt><mfrac><mi>a</mi><mi>b</mi></mfrac></msqrt></math>");
        assert!(tall.height() > sqrt.height() + 0.5);
        // The index of a cube root sits up on the left, over the sign's tail.
        let cube = lay("<math><mroot><mi>x</mi><mn>3</mn></mroot></math>");
        assert!(cube.width >= sqrt.width - 1e-4);
        let first = cube.items.iter().find_map(|i| match i {
            Item::Glyph { x, y, size, .. } if *size < 1.0 => Some((*x, *y)),
            _ => None,
        });
        let (ix, iy) = first.expect("an index");
        assert!(ix < 0.3 && iy > 0.1, "index at {ix}, {iy}");
    }

    #[test]
    fn parentheses_grow_with_their_content() {
        let small = lay("<math><mrow><mo>(</mo><mi>x</mi><mo>)</mo></mrow></math>");
        let frac = lay("<math><mrow><mo>(</mo><mfrac><mi>a</mi><mi>b</mi></mfrac><mo>)</mo></mrow></math>");
        let tall = lay(
            "<math><mrow><mo>(</mo><mfrac><mfrac><mi>a</mi><mi>b</mi></mfrac><mfrac><mi>c</mi><mi>d</mi></mfrac></mfrac><mo>)</mo></mrow></math>",
        );
        let paren_height = |b: &MathBox| {
            let glyph = b.items.iter().find_map(|i| match i {
                Item::Glyph { glyph, size, .. } => Some((*glyph, *size)),
                _ => None,
            });
            let (glyph, size) = glyph.expect("a parenthesis");
            let ink = font().glyph(glyph).ink.expect("ink");
            (ink.y1 - ink.y0) * size
        };
        let (h1, h2, h3) = (paren_height(&small), paren_height(&frac), paren_height(&tall));
        assert!(h1 < h2 && h2 < h3, "{h1} {h2} {h3}");
        // The fraction is covered.
        let inner = lay("<math><mfrac><mi>a</mi><mi>b</mi></mfrac></math>");
        assert!(h2 >= inner.height() - 1e-3, "{h2} < {}", inner.height());
        assert!(frac.ascent >= inner.ascent - 1e-3 && frac.descent >= inner.descent - 1e-3);
        // Very tall content gets an assembly of parts.
        let mut rows = String::new();
        for _ in 0..12 {
            rows.push_str("<mtr><mtd><mn>1</mn></mtd></mtr>");
        }
        let column = lay(&format!("<math><mrow><mo>(</mo><mtable>{rows}</mtable><mo>)</mo></mrow></math>"));
        let table = lay(&format!("<math><mtable>{rows}</mtable></math>"));
        let glyphs = glyph_count(&column) - glyph_count(&table);
        assert!(glyphs > 2, "parts of the parentheses: {glyphs}");
        assert!(column.height() >= table.height() - 1e-3);
    }

    #[test]
    fn large_operators_grow_in_display_style() {
        let inline = lay("<math><munderover><mo>∑</mo><mi>i</mi><mi>n</mi></munderover></math>");
        let display =
            lay(r#"<math display="block"><munderover><mo>∑</mo><mi>i</mi><mi>n</mi></munderover></math>"#);
        // Inline, the limits are scripts beside the sign; in display, above and below.
        assert!(display.height() > inline.height() + 0.5);
        assert!(display.width < inline.width + 0.5);
        let positions: Vec<(f32, f32)> = display
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Glyph { x, y, .. } => Some((*x, *y)),
                _ => None,
            })
            .collect();
        assert_eq!(positions.len(), 3);
        assert!(positions[1].1 > 0.5 && positions[2].1 < -0.5, "{positions:?}");
    }

    #[test]
    fn accents_center_over_their_base() {
        let hat = lay(r#"<math><mover accent="true"><mi>x</mi><mo>^</mo></mover></math>"#);
        let x = lay("<math><mi>x</mi></math>");
        assert!(hat.ascent > x.ascent + 0.1 && hat.ascent < x.ascent + 0.4, "{hat:?}");
        let bar = lay(r#"<math><mover><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow><mo>¯</mo></mover></math>"#);
        let sum = lay(r#"<math><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow></math>"#);
        let ink = bar.items.iter().filter_map(|i| i.bounds(font())).filter(|b| b.y0 > sum.ascent);
        let span = ink.reduce(Bounds::union).expect("a bar");
        assert!(span.x1 - span.x0 > sum.width * 0.95, "the bar spans the base: {span:?}, {}", sum.width);
        assert!(span.y0 - sum.ascent < 0.15, "close above it");
    }

    #[test]
    fn tables_align_on_the_axis() {
        let m = lay("<math><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>0</mn></mtd></mtr>\
             <mtr><mtd><mn>0</mn></mtd><mtd><mn>1</mn></mtd></mtr></mtable></math>");
        let axis = font().constant(C::AxisHeight);
        assert!(((m.ascent - m.descent) / 2.0 - axis).abs() < 1e-3);
        assert_eq!(glyph_count(&m), 4);
        assert!(m.width > 1.5);
    }

    #[test]
    fn missing_glyphs_fail() {
        let doc = roxmltree::Document::parse("<math><mtext>漢字</mtext></math>").expect("xml");
        let root = crate::tree::from_node(doc.root_element());
        assert!(matches!(layout(font(), &root, false, f32::INFINITY), Err(Error::MissingGlyph('漢'))));
    }
}
