//! EPUB pagination and page rendering for Colophon.
//!
//! Each content document is parsed and laid out by Blitz (Stylo for CSS,
//! Taffy for boxes, Parley for text) as one column as wide as a page, then
//! split into pages between line boxes ([`paginate`]). A page is painted by
//! scrolling the column to the page's top and clipping to its height, with any
//! `anyrender` backend: CPU (vello_cpu) for tests and thumbnails, GPU (vello)
//! in the app.

pub mod breaks;
mod chapter;
mod compat;
mod dom;
mod fonts;
pub mod hyphenate;
mod math;
mod media;
mod net;
pub mod paginate;
mod selection;

pub use chapter::{Chapter, Link, Timings};
pub use dom::BlitzDom;
pub use fonts::{AddedFonts, FontError, add_font, remove_fonts, unwrap_font};
pub use media::{MEDIA_CSS, MediaBox, MediaKind};
pub use selection::{Highlight, PageBlock, PageRect, TextPos};

/// Font context shared by every document of the app: system fonts are found
/// once, and fonts embedded in a book are registered once for all its chapters.
pub fn font_context() -> blitz_dom::FontContext {
    let collection = parley::fontique::Collection::new(parley::fontique::CollectionOptions {
        shared: true,
        system_fonts: true,
    });
    blitz_dom::FontContext { collection, source_cache: Default::default() }
}

/// Adds fonts the app carries (TrueType or OpenType files) to `fonts`, for
/// the reader to choose by family name over the book's own.
pub fn register_fonts(fonts: &mut blitz_dom::FontContext, files: &[&'static [u8]]) {
    for file in files {
        let blob = parley::fontique::Blob::new(std::sync::Arc::new(*file));
        fonts.collection.register_fonts(blob, None);
    }
}

/// Errors laying out a document.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Epub(#[from] colophon_epub::Error),
    #[error("the book has no document {0} in its reading order")]
    NoSuchDocument(usize),
}

/// Colors of a reading theme, as sRGB bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub background: [u8; 3],
    pub text: [u8; 3],
    /// Replace the publisher's text and background colors (needed for dark themes).
    pub override_colors: bool,
}

impl Theme {
    pub const PAPER: Theme =
        Theme { background: [0xFF, 0xFF, 0xFF], text: [0x1A, 0x1A, 0x1A], override_colors: false };
    pub const SEPIA: Theme =
        Theme { background: [0xF4, 0xEC, 0xD8], text: [0x3B, 0x2F, 0x22], override_colors: true };
    pub const NIGHT: Theme =
        Theme { background: [0x12, 0x12, 0x12], text: [0xD8, 0xD4, 0xCC], override_colors: true };
}

/// Page geometry and typography chosen by the reader.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Text area of a page, in CSS px.
    pub page_width: f32,
    pub page_height: f32,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub margin_left: f32,
    /// Device pixels per CSS px.
    pub scale: f32,
    /// Base font size in CSS px; the book's relative sizes scale with it.
    pub font_size: f32,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    /// Font family replacing the publisher's body font, if any.
    pub font_family: Option<String>,
    pub justify: bool,
    /// Hyphenate the text, in the 40-odd languages there are patterns for (see [`hyphenate`]).
    pub hyphenate: bool,
    pub theme: Theme,
    /// First-line indent of paragraphs, in em; `None` keeps the book's.
    pub indent: Option<f32>,
    /// Space after each paragraph, in em; `None` keeps the book's.
    pub paragraph_spacing: Option<f32>,
    /// Extra space between letters, and between words, in em; 0 keeps the
    /// book's.
    pub letter_spacing: f32,
    pub word_spacing: f32,
    /// Continuous scrolling: a document is cut in bands as tall as the
    /// whole page, margins included, that follow one another with nothing
    /// between them (see [`paginate::bands`]), instead of in pages.
    pub scroll: bool,
}

impl Default for Settings {
    /// A mid-size phone (412×915 CSS px at 2.625 device pixels per px).
    fn default() -> Self {
        Self {
            page_width: 412.0 - 2.0 * 24.0,
            page_height: 915.0 - 48.0 - 40.0,
            margin_top: 48.0,
            margin_right: 24.0,
            margin_bottom: 40.0,
            margin_left: 24.0,
            scale: 2.625,
            font_size: 18.0,
            line_height: 1.5,
            font_family: None,
            justify: true,
            hyphenate: true,
            theme: Theme::PAPER,
            indent: None,
            paragraph_spacing: None,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            scroll: false,
        }
    }
}

impl Settings {
    /// User-agent stylesheet with the reader's choices. Its `!important`
    /// declarations beat the book's, as the cascade gives user-agent important
    /// rules the last word; plain ones are defaults the book can override.
    pub fn reader_css(&self) -> String {
        let rgb = |[r, g, b]: [u8; 3]| format!("rgb({r}, {g}, {b})");
        let mut css = format!(
            "html {{ font-size: {size}px !important; background-color: {bg} !important; color: {fg}; }}
             body {{ margin: 0 !important; padding: 0 !important; line-height: {lh} !important;
                     max-width: none !important; widows: 2; orphans: 2; overflow-wrap: break-word; }}
             p, li, dd, blockquote {{ line-height: inherit !important; }}
             img, svg, video {{ max-width: 100% !important; max-height: {height}px !important;
                                object-fit: contain; }}
             table {{ max-width: 100%; }}
             pre {{ white-space: pre-wrap; }}",
            size = self.font_size,
            bg = rgb(self.theme.background),
            fg = rgb(self.theme.text),
            lh = self.line_height,
            // Leaves room for a caption line, or for text beside an image
            // in the same line, as Readium CSS does.
            height = (self.page_height * 0.95).floor(),
        );
        if self.justify {
            css.push_str("body { text-align: justify !important; }");
        }
        if let Some(family) = &self.font_family {
            // The generic families (`serif`, `sans-serif`) are keywords: quoted,
            // they would name a font called "serif".
            let family = match family.as_str() {
                "serif" | "sans-serif" | "monospace" => family.clone(),
                _ => format!("\"{family}\""),
            };
            css.push_str(&format!(
                "body, p, li, div, span, blockquote {{ font-family: {family} !important; }}"
            ));
        }
        if let Some(indent) = self.indent {
            css.push_str(&format!("p {{ text-indent: {indent}em !important; }}"));
        }
        if let Some(space) = self.paragraph_spacing {
            css.push_str(&format!("p {{ margin-top: 0 !important; margin-bottom: {space}em !important; }}"));
        }
        if self.letter_spacing != 0.0 {
            css.push_str(&format!(
                "body, body * {{ letter-spacing: {}em !important; }}",
                self.letter_spacing
            ));
        }
        if self.word_spacing != 0.0 {
            css.push_str(&format!("body, body * {{ word-spacing: {}em !important; }}", self.word_spacing));
        }
        if self.theme.override_colors {
            css.push_str(&format!(
                "body, body * {{ color: {fg} !important; background-color: transparent !important;
                                  border-color: {fg} !important; }}",
                fg = rgb(self.theme.text)
            ));
        }
        css
    }
}
