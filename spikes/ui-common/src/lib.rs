//! Phase 0, experiment B: what the two test apps share, so that they differ
//! only in their framework. The library of 500 books and their covers, the
//! pages of the engine from experiment A, the frame measurements and the
//! texts in Spanish and English.

pub mod accent;
pub mod assistant;
pub mod catalog;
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

pub use colophon_layout::{Settings, font_context};
pub use colophon_theme as theme;

/// The build the app comes from (set by the APK and CI scripts), to tell
/// builds apart on the results screen.
pub fn build_id() -> &'static str {
    option_env!("COLOPHON_BUILD").unwrap_or("dev")
}
