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

use std::sync::{Mutex, OnceLock, PoisonError};

pub use colophon_layout::{AddedFonts, FontError, Settings};

/// The fonts the reader offers besides the book's own: Literata, a serif
/// made for reading on screens, and Atkinson Hyperlegible, a sans made to
/// tell letters apart. Both under the SIL Open Font License.
pub const READING_FONTS: [&str; 2] = ["Literata", "Atkinson Hyperlegible"];

/// The system's fonts, the app's reading fonts and the reader's own.
pub fn font_context() -> blitz_dom::FontContext {
    let base = base_fonts().lock().unwrap_or_else(PoisonError::into_inner);
    blitz_dom::FontContext { collection: base.collection.clone(), source_cache: Default::default() }
}

/// The fonts every layout starts from. Its collection is shared: a font the
/// reader adds later ([`add_font`]) shows in the layouts made before too,
/// the page worker's included.
fn base_fonts() -> &'static Mutex<blitz_dom::FontContext> {
    static BASE: OnceLock<Mutex<blitz_dom::FontContext>> = OnceLock::new();
    BASE.get_or_init(|| {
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
        Mutex::new(fonts)
    })
}

/// Adds a font the reader brought (TrueType, OpenType, WOFF or WOFF2) to
/// every layout, so that the reader can choose it and a book's CSS finds
/// it by its family's name.
pub fn add_font(data: Vec<u8>) -> Result<colophon_layout::AddedFonts, colophon_layout::FontError> {
    let mut base = base_fonts().lock().unwrap_or_else(PoisonError::into_inner);
    colophon_layout::add_font(&mut base, data)
}

/// Takes a font [`add_font`] added away from every layout.
pub fn remove_fonts(added: &colophon_layout::AddedFonts) {
    let mut base = base_fonts().lock().unwrap_or_else(PoisonError::into_inner);
    colophon_layout::remove_fonts(&mut base, added);
}

pub use colophon_theme as theme;

/// The build the app comes from (set by the APK and CI scripts), to tell
/// builds apart on the results screen.
pub fn build_id() -> &'static str {
    option_env!("COLOPHON_BUILD").unwrap_or("dev")
}
