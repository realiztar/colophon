//! Phase 0, experiment B: what the two test apps share, so that they differ
//! only in their framework. The library of 500 books and their covers, the
//! pages of the engine from experiment A, the frame measurements and the
//! texts in Spanish and English.

pub mod accent;
#[cfg(any(target_os = "android", test))]
pub mod android_bridge;
pub mod assistant;
pub mod catalog;
mod cover_hooks;
pub mod covers;
pub mod device;
pub mod discover;
pub mod frames;
pub mod loader;
pub mod pages;
pub mod power;
pub mod report;
pub mod strings;
pub mod worker;

pub use colophon_layout::Settings;

/// The fonts the reader offers besides the book's own: Literata, a serif
/// made for reading on screens, and Atkinson Hyperlegible, a sans made to
/// tell letters apart. Both under the SIL Open Font License.
pub const READING_FONTS: [&str; 2] = ["Literata", "Atkinson Hyperlegible"];

/// The system's fonts and the reader's own.
pub fn font_context() -> blitz_dom::FontContext {
    let mut fonts = colophon_layout::font_context();
    colophon_layout::register_fonts(
        &mut fonts,
        &[
            include_bytes!("../../../assets/fonts/reading/Literata-Regular.ttf"),
            include_bytes!("../../../assets/fonts/reading/Literata-Italic.ttf"),
            include_bytes!("../../../assets/fonts/reading/Literata-Bold.ttf"),
            include_bytes!("../../../assets/fonts/reading/Literata-BoldItalic.ttf"),
            include_bytes!("../../../assets/fonts/reading/AtkinsonHyperlegible-Regular.ttf"),
            include_bytes!("../../../assets/fonts/reading/AtkinsonHyperlegible-Italic.ttf"),
            include_bytes!("../../../assets/fonts/reading/AtkinsonHyperlegible-Bold.ttf"),
            include_bytes!("../../../assets/fonts/reading/AtkinsonHyperlegible-BoldItalic.ttf"),
        ],
    );
    fonts
}

pub use colophon_theme as theme;

/// The build the app comes from (set by the APK and CI scripts), to tell
/// builds apart on the results screen.
pub fn build_id() -> &'static str {
    option_env!("COLOPHON_BUILD").unwrap_or("dev")
}
