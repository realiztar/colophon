//! The bundled math font, Libertinus Math, read with skrifa: characters,
//! advances and outlines of glyphs, and its MATH table (layout constants,
//! italic corrections, accent attachments, and the larger variants and part
//! assemblies of stretchy glyphs).
//!
//! Lengths leave this module in em, with y pointing up.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::tables::gsub::{AlternateSubst, SingleSubst, SubstitutionSubtables};
use skrifa::raw::tables::math::{Math, MathConstant, PartFlags};
use skrifa::raw::types::Tag;
use skrifa::raw::{FontRef, TableProvider};
use skrifa::{GlyphId, MetadataProvider};

pub(crate) use skrifa::raw::tables::math::StretchAxis as Axis;

/// Libertinus Math 7.051, under the SIL Open Font License 1.1
/// (fonts/OFL-LibertinusMath.txt).
static DATA: &[u8] = include_bytes!("../fonts/LibertinusMath-Regular.otf");

/// The font, loaded on first use.
pub(crate) fn font() -> &'static MathFont {
    static FONT: OnceLock<MathFont> = OnceLock::new();
    FONT.get_or_init(|| MathFont::load(DATA).expect("the bundled math font has a MATH table"))
}

/// A rectangle, in em, y up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bounds {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Bounds {
    pub fn point(x: f32, y: f32) -> Self {
        Self { x0: x, y0: y, x1: x, y1: y }
    }

    pub fn add(&mut self, x: f32, y: f32) {
        self.x0 = self.x0.min(x);
        self.y0 = self.y0.min(y);
        self.x1 = self.x1.max(x);
        self.y1 = self.y1.max(y);
    }

    pub fn union(self, other: Bounds) -> Bounds {
        Bounds {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    /// These bounds scaled by `size`, then moved by (`x`, `y`).
    pub fn placed(self, x: f32, y: f32, size: f32) -> Bounds {
        Bounds {
            x0: x + self.x0 * size,
            y0: y + self.y0 * size,
            x1: x + self.x1 * size,
            y1: y + self.y1 * size,
        }
    }
}

/// One segment of a glyph outline, in em, y up.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Segment {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// What layout and drawing need of a glyph, at a font size of 1 em.
#[derive(Debug)]
pub(crate) struct Glyph {
    pub advance: f32,
    /// Bounds of the ink (of the outline's points), `None` for a blank glyph.
    pub ink: Option<Bounds>,
    pub outline: Vec<Segment>,
    /// How far the top of a slanted glyph leans past its advance, which
    /// moves a superscript to the right.
    pub italic: f32,
    /// Where an accent above the glyph centers, from its origin.
    pub top_accent: Option<f32>,
}

/// A larger form of a stretchy glyph.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Variant {
    pub glyph: GlyphId,
    /// Its size along the stretch axis.
    pub size: f32,
}

/// A piece of a glyph assembly: the ends and the middle of a tall brace,
/// and extenders repeated as often as needed in between.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Part {
    pub glyph: GlyphId,
    /// Lengths that may overlap the previous and the next part.
    pub start: f32,
    pub end: f32,
    pub full: f32,
    pub extender: bool,
}

/// How a glyph stretches along an axis: larger variants, from the glyph
/// itself up, and parts to assemble it at any size beyond them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Construction {
    pub variants: Vec<Variant>,
    pub parts: Vec<Part>,
    /// Italic correction of the assembled glyph.
    pub italic: f32,
}

pub(crate) struct MathFont {
    font: FontRef<'static>,
    math: Math<'static>,
    upem: f32,
    /// The MathConstants, in design units, indexed by [`MathConstant`].
    constants: Vec<f32>,
    x_height: f32,
    /// Script forms (the `ssty` feature): primes drawn for a superscript.
    script_forms: HashMap<GlyphId, GlyphId>,
    glyphs: Mutex<HashMap<GlyphId, Arc<Glyph>>>,
}

impl std::fmt::Debug for MathFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MathFont").field("upem", &self.upem).finish_non_exhaustive()
    }
}

impl MathFont {
    fn load(data: &'static [u8]) -> Option<Self> {
        let font = FontRef::new(data).ok()?;
        let math = font.math().ok()?;
        let upem = f32::from(font.head().ok()?.units_per_em());
        let table = math.math_constants().ok()?;
        let constants = MathConstant::ALL.iter().map(|&c| table.constant(c) as f32).collect();
        let x_height =
            font.os2().ok().and_then(|os2| os2.sx_height()).filter(|&h| h > 0).map_or(upem * 0.45, f32::from);
        let script_forms = script_forms(&font);
        Some(Self { font, math, upem, constants, x_height, script_forms, glyphs: Mutex::default() })
    }

    /// A MATH constant: in em for lengths, as a fraction for the three
    /// percentages.
    pub fn constant(&self, constant: MathConstant) -> f32 {
        let value = self.constants[constant as usize];
        match constant {
            MathConstant::ScriptPercentScaleDown
            | MathConstant::ScriptScriptPercentScaleDown
            | MathConstant::RadicalDegreeBottomRaisePercent => value / 100.0,
            _ => value / self.upem,
        }
    }

    pub fn x_height(&self) -> f32 {
        self.x_height / self.upem
    }

    /// The glyph of a character, if the font has one.
    pub fn glyph_id(&self, c: char) -> Option<GlyphId> {
        self.font.charmap().map(c).filter(|g| g.to_u32() != 0)
    }

    /// The form of a glyph meant for scripts, if the font has one.
    pub fn script_form(&self, id: GlyphId) -> GlyphId {
        self.script_forms.get(&id).copied().unwrap_or(id)
    }

    pub fn glyph(&self, id: GlyphId) -> Arc<Glyph> {
        let mut glyphs = self.glyphs.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(glyphs.entry(id).or_insert_with(|| Arc::new(self.load_glyph(id))))
    }

    fn load_glyph(&self, id: GlyphId) -> Glyph {
        let scale = 1.0 / self.upem;
        let advance = self
            .font
            .glyph_metrics(Size::unscaled(), LocationRef::default())
            .advance_width(id)
            .unwrap_or(0.0)
            * scale;
        let mut pen = Pen { scale, outline: Vec::new(), ink: None };
        if let Some(outline) = self.font.outline_glyphs().get(id) {
            let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
            if let Err(e) = outline.draw(settings, &mut pen) {
                log::warn!("math font glyph {id}: {e}");
            }
        }
        let info = self.math.math_glyph_info().ok();
        let italic = info
            .as_ref()
            .and_then(|i| i.math_italics_correction_info()?.ok())
            .and_then(|t| t.correction(id))
            .map_or(0.0, |v| v as f32 * scale);
        let top_accent = info
            .as_ref()
            .and_then(|i| i.math_top_accent_attachment()?.ok())
            .and_then(|t| t.attachment(id))
            .map(|v| v as f32 * scale);
        Glyph { advance, ink: pen.ink, outline: pen.outline, italic, top_accent }
    }

    /// How `id` stretches along `axis`, if it does.
    pub fn construction(&self, id: GlyphId, axis: Axis) -> Option<Construction> {
        let scale = 1.0 / self.upem;
        let variants = self.math.math_variants().ok()?;
        let construction = variants.glyph_construction(id, axis)?;
        let mut result = Construction {
            variants: construction
                .math_glyph_variant_records()
                .iter()
                .map(|r| Variant {
                    glyph: r.variant_glyph().into(),
                    size: f32::from(r.advance_measurement().to_u16()) * scale,
                })
                .collect(),
            ..Construction::default()
        };
        if let Some(Ok(assembly)) = construction.glyph_assembly() {
            result.italic = f32::from(assembly.italics_correction().value().to_i16()) * scale;
            result.parts = assembly
                .part_records()
                .iter()
                .map(|p| Part {
                    glyph: p.glyph_id().into(),
                    start: f32::from(p.start_connector_length().to_u16()) * scale,
                    end: f32::from(p.end_connector_length().to_u16()) * scale,
                    full: f32::from(p.full_advance().to_u16()) * scale,
                    extender: p.part_flags().contains(PartFlags::EXTENDER_FLAG),
                })
                .collect();
        }
        Some(result)
    }

    /// The least overlap between two parts of an assembly.
    pub fn min_connector_overlap(&self) -> f32 {
        self.math.math_variants().map_or(0.0, |v| f32::from(v.min_connector_overlap().to_u16()) / self.upem)
    }
}

/// The single substitutions of the `ssty` feature (the first alternate of
/// alternate substitutions), in every script.
fn script_forms(font: &FontRef<'_>) -> HashMap<GlyphId, GlyphId> {
    let mut forms = HashMap::new();
    let Ok(gsub) = font.gsub() else { return forms };
    let (Ok(features), Ok(lookups)) = (gsub.feature_list(), gsub.lookup_list()) else { return forms };
    let ssty = Tag::new(b"ssty");
    for record in features.feature_records().iter().filter(|r| r.feature_tag() == ssty) {
        let Ok(feature) = record.feature(features.offset_data()) else { continue };
        for index in feature.lookup_list_indices() {
            let Ok(lookup) = lookups.lookups().get(usize::from(index.get())) else { continue };
            match lookup.subtables() {
                Ok(SubstitutionSubtables::Single(subtables)) => {
                    for subtable in subtables.iter().flatten() {
                        add_single(&subtable, &mut forms);
                    }
                }
                Ok(SubstitutionSubtables::Alternate(subtables)) => {
                    for subtable in subtables.iter().flatten() {
                        add_alternate(&subtable, &mut forms);
                    }
                }
                _ => {}
            }
        }
    }
    forms
}

fn add_single(subtable: &SingleSubst<'_>, forms: &mut HashMap<GlyphId, GlyphId>) {
    match subtable {
        SingleSubst::Format1(t) => {
            let Ok(coverage) = t.coverage() else { return };
            for glyph in coverage.iter() {
                let to = (glyph.to_u32() as i64 + i64::from(t.delta_glyph_id())).rem_euclid(0x10000);
                forms.entry(glyph).or_insert(GlyphId::new(to as u32));
            }
        }
        SingleSubst::Format2(t) => {
            let Ok(coverage) = t.coverage() else { return };
            for (glyph, to) in coverage.iter().zip(t.substitute_glyph_ids()) {
                forms.entry(glyph).or_insert(to.get().into());
            }
        }
        // Formats for fonts of more than 65536 glyphs.
        _ => {}
    }
}

fn add_alternate(subtable: &AlternateSubst<'_>, forms: &mut HashMap<GlyphId, GlyphId>) {
    let AlternateSubst::Format1(subtable) = subtable else { return };
    let Ok(coverage) = subtable.coverage() else { return };
    for (glyph, set) in coverage.iter().zip(subtable.alternate_sets().iter()) {
        if let Some(first) = set.ok().and_then(|s| s.alternate_glyph_ids().first().map(|g| g.get())) {
            forms.entry(glyph).or_insert(first.into());
        }
    }
}

/// Collects an outline in em, and the bounds of its points.
struct Pen {
    scale: f32,
    outline: Vec<Segment>,
    ink: Option<Bounds>,
}

impl Pen {
    fn point(&mut self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = (x * self.scale, y * self.scale);
        match &mut self.ink {
            Some(ink) => ink.add(x, y),
            None => self.ink = Some(Bounds::point(x, y)),
        }
        (x, y)
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.outline.push(Segment::Move(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.outline.push(Segment::Line(x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (cx, cy) = self.point(cx, cy);
        let (x, y) = self.point(x, y);
        self.outline.push(Segment::Quad(cx, cy, x, y));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (cx0, cy0) = self.point(cx0, cy0);
        let (cx1, cy1) = self.point(cx1, cy1);
        let (x, y) = self.point(x, y);
        self.outline.push(Segment::Cubic(cx0, cy0, cx1, cy1, x, y));
    }

    fn close(&mut self) {
        self.outline.push(Segment::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_math_table() {
        let font = font();
        assert!((font.constant(MathConstant::AxisHeight) - 0.26).abs() < 1e-6);
        assert!((font.constant(MathConstant::ScriptPercentScaleDown) - 0.8).abs() < 1e-6);
        let paren = font.glyph_id('(').expect("a parenthesis");
        let construction = font.construction(paren, Axis::Vertical).expect("parentheses stretch");
        assert!(construction.variants.len() > 3 && !construction.parts.is_empty());
        assert!(construction.variants.windows(2).all(|w| w[0].size < w[1].size));
        let x = font.glyph(font.glyph_id('𝑥').expect("math italic x"));
        assert!(x.italic > 0.0 && x.top_accent.is_some() && x.advance > 0.3);
        let ink = x.ink.expect("x has ink");
        assert!(ink.y0 < 0.05 && ink.y1 > 0.4 && ink.y1 < 0.5);
    }

    #[test]
    fn primes_have_script_forms() {
        let font = font();
        let prime = font.glyph_id('′').expect("a prime");
        let script = font.script_form(prime);
        assert_ne!(script, prime);
        // The script form sits on the baseline: the superscript raises it.
        assert!(font.glyph(script).ink.expect("ink").y0 < font.glyph(prime).ink.expect("ink").y0);
    }
}
