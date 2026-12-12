//! Colors for Colophon: Material 3 color schemes from a seed color (the
//! system's accent, a cover, or the app's own), the reading themes, and the
//! seed color of a book cover.
//!
//! Schemes follow Material 3's "tonal spot" variant, the one Android uses
//! for its dynamic colors, through the `material-colors` crate (a port of
//! Google's material-color-utilities).

use material_colors::color::Rgb;
use material_colors::dynamic_color::{DynamicScheme, Variant};
use material_colors::quantize::{Quantizer, QuantizerCelebi};
use material_colors::score::Score;

/// An sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// From `0xRRGGBB`.
    pub const fn hex(value: u32) -> Self {
        Self::rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }

    /// `0xRRGGBB`.
    pub const fn to_u32(self) -> u32 {
        (self.r as u32) << 16 | (self.g as u32) << 8 | self.b as u32
    }

    /// `#rrggbb`, for CSS.
    pub fn css(self) -> String {
        format!("#{:06x}", self.to_u32())
    }

    /// Relative luminance, as WCAG 2 defines it: 0 for black, 1 for white.
    pub fn luminance(self) -> f64 {
        let linear = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// WCAG 2 contrast ratio with `other`, from 1 to 21. Body text needs at
    /// least 4.5 (level AA).
    pub fn contrast(self, other: Color) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

impl From<Rgb> for Color {
    fn from(c: Rgb) -> Self {
        Self::rgb(c.red, c.green, c.blue)
    }
}

impl From<Color> for Rgb {
    fn from(c: Color) -> Self {
        Rgb::new(c.r, c.g, c.b)
    }
}

/// The app's own seed color, when the system offers none: an ink blue.
pub const DEFAULT_SEED: Color = Color::hex(0x3F5F90);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Light,
    Dark,
}

/// The Material 3 color roles the app uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scheme {
    pub mode: Mode,
    pub primary: Color,
    pub on_primary: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub secondary: Color,
    pub on_secondary: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub tertiary: Color,
    pub on_tertiary: Color,
    pub tertiary_container: Color,
    pub on_tertiary_container: Color,
    pub error: Color,
    pub on_error: Color,
    pub surface: Color,
    pub on_surface: Color,
    pub on_surface_variant: Color,
    pub surface_container_lowest: Color,
    pub surface_container_low: Color,
    pub surface_container: Color,
    pub surface_container_high: Color,
    pub surface_container_highest: Color,
    pub outline: Color,
    pub outline_variant: Color,
    pub inverse_surface: Color,
    pub inverse_on_surface: Color,
    pub inverse_primary: Color,
    pub scrim: Color,
}

impl Scheme {
    /// The scheme Android would make from `seed` (tonal spot, standard
    /// contrast).
    pub fn from_seed(seed: Color, mode: Mode) -> Self {
        let dynamic = DynamicScheme::by_variant(seed.into(), &Variant::TonalSpot, mode == Mode::Dark, None);
        let s = material_colors::scheme::Scheme::from(dynamic);
        Self {
            mode,
            primary: s.primary.into(),
            on_primary: s.on_primary.into(),
            primary_container: s.primary_container.into(),
            on_primary_container: s.on_primary_container.into(),
            secondary: s.secondary.into(),
            on_secondary: s.on_secondary.into(),
            secondary_container: s.secondary_container.into(),
            on_secondary_container: s.on_secondary_container.into(),
            tertiary: s.tertiary.into(),
            on_tertiary: s.on_tertiary.into(),
            tertiary_container: s.tertiary_container.into(),
            on_tertiary_container: s.on_tertiary_container.into(),
            error: s.error.into(),
            on_error: s.on_error.into(),
            surface: s.surface.into(),
            on_surface: s.on_surface.into(),
            on_surface_variant: s.on_surface_variant.into(),
            surface_container_lowest: s.surface_container_lowest.into(),
            surface_container_low: s.surface_container_low.into(),
            surface_container: s.surface_container.into(),
            surface_container_high: s.surface_container_high.into(),
            surface_container_highest: s.surface_container_highest.into(),
            outline: s.outline.into(),
            outline_variant: s.outline_variant.into(),
            inverse_surface: s.inverse_surface.into(),
            inverse_on_surface: s.inverse_on_surface.into(),
            inverse_primary: s.inverse_primary.into(),
            scrim: s.scrim.into(),
        }
    }

    /// Every role with its name, as in Material's tokens (`md.sys.color.*`),
    /// for CSS variables and tests.
    pub fn roles(&self) -> [(&'static str, Color); 28] {
        [
            ("primary", self.primary),
            ("on-primary", self.on_primary),
            ("primary-container", self.primary_container),
            ("on-primary-container", self.on_primary_container),
            ("secondary", self.secondary),
            ("on-secondary", self.on_secondary),
            ("secondary-container", self.secondary_container),
            ("on-secondary-container", self.on_secondary_container),
            ("tertiary", self.tertiary),
            ("on-tertiary", self.on_tertiary),
            ("tertiary-container", self.tertiary_container),
            ("on-tertiary-container", self.on_tertiary_container),
            ("error", self.error),
            ("on-error", self.on_error),
            ("surface", self.surface),
            ("on-surface", self.on_surface),
            ("on-surface-variant", self.on_surface_variant),
            ("surface-container-lowest", self.surface_container_lowest),
            ("surface-container-low", self.surface_container_low),
            ("surface-container", self.surface_container),
            ("surface-container-high", self.surface_container_high),
            ("surface-container-highest", self.surface_container_highest),
            ("outline", self.outline),
            ("outline-variant", self.outline_variant),
            ("inverse-surface", self.inverse_surface),
            ("inverse-on-surface", self.inverse_on_surface),
            ("inverse-primary", self.inverse_primary),
            ("scrim", self.scrim),
        ]
    }

    /// The pairs of a foreground role on its background that must be
    /// readable, with their names.
    pub fn text_pairs(&self) -> [(&'static str, Color, Color); 9] {
        [
            ("on-surface / surface", self.on_surface, self.surface),
            ("on-surface-variant / surface", self.on_surface_variant, self.surface),
            ("on-surface / surface-container-highest", self.on_surface, self.surface_container_highest),
            ("on-primary / primary", self.on_primary, self.primary),
            ("on-primary-container / primary-container", self.on_primary_container, self.primary_container),
            (
                "on-secondary-container / secondary-container",
                self.on_secondary_container,
                self.secondary_container,
            ),
            (
                "on-tertiary-container / tertiary-container",
                self.on_tertiary_container,
                self.tertiary_container,
            ),
            ("on-error / error", self.on_error, self.error),
            ("inverse-on-surface / inverse-surface", self.inverse_on_surface, self.inverse_surface),
        ]
    }
}

/// The page colors the reader offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReadingTheme {
    White,
    Sepia,
    Gray,
    Dark,
    /// Pure black, which turns OLED pixels off.
    Black,
}

/// The colors of a reading theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingColors {
    pub background: Color,
    pub text: Color,
    /// Page numbers, progress and other secondary text.
    pub secondary_text: Color,
    pub link: Color,
    /// Behind highlighted text, which keeps `text` as its color.
    pub highlight: Color,
    /// Whether to replace the book's own text and background colors, which
    /// assume a white page.
    pub override_book_colors: bool,
}

impl ReadingTheme {
    pub const ALL: [ReadingTheme; 5] = [
        ReadingTheme::White,
        ReadingTheme::Sepia,
        ReadingTheme::Gray,
        ReadingTheme::Dark,
        ReadingTheme::Black,
    ];

    pub fn colors(self) -> ReadingColors {
        let c = |background, text, secondary_text, link, highlight, override_book_colors| ReadingColors {
            background: Color::hex(background),
            text: Color::hex(text),
            secondary_text: Color::hex(secondary_text),
            link: Color::hex(link),
            highlight: Color::hex(highlight),
            override_book_colors,
        };
        match self {
            ReadingTheme::White => c(0xFFFFFF, 0x1A1A1A, 0x5F6368, 0x1A5FB4, 0xFCE8A0, false),
            ReadingTheme::Sepia => c(0xF4ECD8, 0x3B2F22, 0x6B5A45, 0x7A3E00, 0xE9D38A, true),
            ReadingTheme::Gray => c(0x4A4A4D, 0xE6E6E6, 0xC4C4C4, 0xA8CCFF, 0x6E6240, true),
            ReadingTheme::Dark => c(0x121212, 0xD8D4CC, 0x9E9A93, 0x8AB4F8, 0x4A4020, true),
            ReadingTheme::Black => c(0x000000, 0xC8C8C8, 0x8F8F8F, 0x8AB4F8, 0x3D3418, true),
        }
    }

    pub fn is_dark(self) -> bool {
        self.colors().background.luminance() < 0.2
    }
}

/// The seed color of a cover, as Android picks one from a wallpaper: the
/// colors are reduced to at most 128, then ranked by how much of the image
/// they cover and how colorful they are. `rgba` holds `width` × `height`
/// pixels, 4 bytes each. Like Android, it samples large images down to
/// about 112 × 112 pixels first. None for an empty image.
pub fn seed_from_image(rgba: &[u8], width: usize, height: usize) -> Option<Color> {
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    // One pixel in `step` × `step`, so that at most about 112² remain.
    let step = ((width * height) as f64 / (112.0 * 112.0)).sqrt().ceil().max(1.0) as usize;
    let mut pixels = Vec::with_capacity((width / step + 1) * (height / step + 1));
    for y in (0..height).step_by(step) {
        for x in (0..width).step_by(step) {
            let i = (y * width + x) * 4;
            // Transparent pixels say nothing about the cover.
            if rgba[i + 3] >= 128 {
                pixels.push(Rgb::new(rgba[i], rgba[i + 1], rgba[i + 2]));
            }
        }
    }
    if pixels.is_empty() {
        return None;
    }
    let quantized = QuantizerCelebi::quantize(&pixels, 128);
    let ranked = Score::score(&quantized.color_to_count, Some(1), Some(DEFAULT_SEED.into()), None);
    ranked.first().map(|&c| c.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_matches_wcag_examples() {
        let black = Color::hex(0x000000);
        let white = Color::hex(0xFFFFFF);
        assert!((black.contrast(white) - 21.0).abs() < 1e-9);
        assert!((white.contrast(white) - 1.0).abs() < 1e-9);
        // #767676 on white is the classic lightest gray that passes AA.
        let gray = Color::hex(0x767676);
        assert!(gray.contrast(white) > 4.5 && gray.contrast(white) < 4.6);
    }

    #[test]
    fn hex_round_trip() {
        let c = Color::hex(0x3F5F90);
        assert_eq!(c, Color::rgb(0x3F, 0x5F, 0x90));
        assert_eq!(c.to_u32(), 0x3F5F90);
        assert_eq!(c.css(), "#3f5f90");
    }

    #[test]
    fn reading_themes_are_readable() {
        for theme in ReadingTheme::ALL {
            let c = theme.colors();
            for (name, color, minimum) in
                [("text", c.text, 7.0), ("secondary text", c.secondary_text, 4.5), ("link", c.link, 4.5)]
            {
                let ratio = color.contrast(c.background);
                assert!(ratio >= minimum, "{theme:?}: {name} has contrast {ratio:.2}, needs {minimum}");
            }
            let ratio = c.text.contrast(c.highlight);
            assert!(ratio >= 4.5, "{theme:?}: highlighted text has contrast {ratio:.2}");
        }
    }

    #[test]
    fn reading_themes_dark_flag() {
        let dark: Vec<_> = ReadingTheme::ALL.into_iter().filter(|t| t.is_dark()).collect();
        assert_eq!(dark, [ReadingTheme::Gray, ReadingTheme::Dark, ReadingTheme::Black]);
    }

    #[test]
    fn schemes_are_readable_for_many_seeds() {
        // Every 15° of hue, plus grays and the default seed.
        let mut seeds = vec![DEFAULT_SEED, Color::hex(0x808080), Color::hex(0x000000), Color::hex(0xFFFFFF)];
        for hue in (0..360).step_by(15) {
            let (r, g, b) = hsv(hue as f64, 0.7, 0.8);
            seeds.push(Color::rgb(r, g, b));
        }
        for seed in seeds {
            for mode in [Mode::Light, Mode::Dark] {
                let scheme = Scheme::from_seed(seed, mode);
                for (name, fg, bg) in scheme.text_pairs() {
                    let ratio = fg.contrast(bg);
                    assert!(ratio >= 4.5, "seed {} {mode:?}: {name} has contrast {ratio:.2}", seed.css());
                }
                let dark_surface = scheme.surface.luminance() < 0.2;
                assert_eq!(dark_surface, mode == Mode::Dark, "seed {} {mode:?}", seed.css());
            }
        }
    }

    #[test]
    fn seed_of_a_two_color_image_is_the_colorful_one() {
        // A big gray area and a smaller vivid red one: Material prefers the
        // colorful color.
        let (width, height) = (200, 300);
        let mut rgba = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for _ in 0..width {
                let color = if y < 200 { [120, 120, 120, 255] } else { [200, 30, 40, 255] };
                rgba.extend_from_slice(&color);
            }
        }
        let seed = seed_from_image(&rgba, width, height).unwrap();
        assert!(seed.r > 150 && seed.g < 80 && seed.b < 80, "got {}", seed.css());
    }

    #[test]
    fn seed_of_an_empty_or_transparent_image() {
        assert_eq!(seed_from_image(&[], 0, 0), None);
        assert_eq!(seed_from_image(&[0; 16], 2, 2), None);
    }

    /// HSV (hue in degrees) to sRGB bytes.
    fn hsv(h: f64, s: f64, v: f64) -> (u8, u8, u8) {
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = v - c;
        let (r, g, b) = match (h / 60.0) as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let byte = |v: f64| ((v + m) * 255.0).round() as u8;
        (byte(r), byte(g), byte(b))
    }
}
