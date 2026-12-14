//! Dictionaries for Colophon.
//!
//! - [`Dictionary`]: a StarDict dictionary (`.ifo`, `.idx`, `.dict` or
//!   `.dict.dz`, `.syn`), with lookups that fall back to other letter case,
//!   to words without accents and to English and Spanish base forms.
//! - [`install`] and [`Library`]: unpacking dictionaries from archives and
//!   querying all installed ones, the reader's language first.
//! - [`wiktionary_url`], [`parse_wiktionary`], [`wikipedia_url`],
//!   [`parse_wikipedia`]: online lookups, where the app does the HTTP.

mod data;
mod dictionary;
mod error;
mod fold;
mod ifo;
mod library;
mod markup;
mod online;

pub use dictionary::{Dictionary, Entry};
pub use error::{Error, Result};
pub use ifo::DictInfo;
pub use library::{Installed, Library, LookupResult, install, install_all};
pub use online::{Sense, Summary, parse_wikipedia, parse_wiktionary, wikipedia_url, wiktionary_url};

/// HTML to plain text with line breaks and list markers, as used for
/// definitions; exposed for other text the app shows.
pub fn html_to_text(html: &str) -> String {
    markup::to_text(html, markup::Markup::Html)
}
