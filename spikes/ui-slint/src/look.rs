//! A book's own look: the text's theme, size, font and spacing, kept for
//! one book when the reader asks, in `book-looks.json` in the library's
//! folder. While such a book is open, the app's controls show its look,
//! and the look of every other book waits here to come back.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slint::ComponentHandle;

use crate::ui::{App, Fonts, Tools};

/// The text's look, as the controls set it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub theme: i32,
    pub font_size: f32,
    pub line_spacing: i32,
    pub font: i32,
    pub justify: bool,
    pub line_length: i32,
    #[serde(default)]
    pub indent: i32,
    #[serde(default)]
    pub paragraph: i32,
    #[serde(default)]
    pub letters: i32,
    #[serde(default)]
    pub words: i32,
    /// The family of a font the reader brought, read in when `font` is 3.
    #[serde(default)]
    pub own_font: String,
    /// Continuous scrolling instead of pages.
    #[serde(default)]
    pub scroll: bool,
}

impl Look {
    /// The look the controls show now.
    pub fn read(app: &App) -> Self {
        let tools = app.global::<Tools>();
        Look {
            theme: app.get_reading_theme(),
            font_size: app.get_font_size(),
            line_spacing: app.get_line_spacing(),
            font: app.get_reading_font(),
            justify: app.get_justify(),
            line_length: app.get_line_length(),
            indent: tools.get_indent(),
            paragraph: tools.get_paragraph(),
            letters: tools.get_letters(),
            words: tools.get_words(),
            own_font: app.global::<Fonts>().get_chosen().to_string(),
            scroll: app.get_reading_scroll(),
        }
    }

    /// Shows `self` in the controls. The caller lays the book out again.
    fn apply(&self, app: &App) {
        let tools = app.global::<Tools>();
        app.set_reading_theme(self.theme.clamp(0, 4));
        app.set_font_size(self.font_size.clamp(12.0, 32.0));
        app.set_line_spacing(self.line_spacing.clamp(0, 2));
        app.set_reading_font(self.font.clamp(0, 3));
        if !self.own_font.is_empty() {
            app.global::<Fonts>().set_chosen(self.own_font.as_str().into());
        }
        app.set_justify(self.justify);
        app.set_line_length(self.line_length.clamp(0, 2));
        tools.set_indent(self.indent.clamp(0, 3));
        tools.set_paragraph(self.paragraph.clamp(0, 3));
        tools.set_letters(self.letters.clamp(0, 2));
        tools.set_words(self.words.clamp(0, 2));
        app.set_reading_scroll(self.scroll);
    }
}

#[derive(Default)]
struct Looks {
    file: Option<PathBuf>,
    /// Each book's own look, by the book's key.
    books: BTreeMap<String, Look>,
    /// The open book's key.
    open: Option<String>,
    /// Every other book's look, while the open book shows its own.
    general: Option<Look>,
}

thread_local! {
    static LOOKS: RefCell<Looks> = RefCell::new(Looks::default());
}

/// Reads the books' looks kept in `dir`.
pub fn load(dir: &Path) {
    let file = dir.join("book-looks.json");
    let books =
        std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    LOOKS.with(|l| *l.borrow_mut() = Looks { file: Some(file), books, ..Looks::default() });
}

fn save(looks: &Looks) {
    let Some(file) = &looks.file else { return };
    let Ok(json) = serde_json::to_vec_pretty(&looks.books) else { return };
    let partial = file.with_extension("json.new");
    if let Err(e) = std::fs::write(&partial, json).and_then(|()| std::fs::rename(&partial, file)) {
        log::warn!("book looks: {e}");
    }
}

/// A book opens: with its own look, if it has one. Comes before the
/// first layout, which reads the controls.
pub fn opened(app: &App, key: &str) {
    let own = LOOKS.with(|l| {
        let mut l = l.borrow_mut();
        l.open = Some(key.to_string());
        let own = l.books.get(key).cloned();
        if own.is_some() && l.general.is_none() {
            l.general = Some(Look::read(app));
        }
        own
    });
    app.global::<Tools>().set_this_book(own.is_some());
    if let Some(own) = own {
        own.apply(app);
        crate::apply_reading_theme(app);
    }
}

/// The book closes: every other book's look comes back.
pub fn closed(app: &App) {
    let general = LOOKS.with(|l| {
        let mut l = l.borrow_mut();
        l.open = None;
        l.general.take()
    });
    app.global::<Tools>().set_this_book(false);
    if let Some(general) = general {
        general.apply(app);
        crate::apply_reading_theme(app);
    }
}

/// The look changed in the reader: the open book keeps it, if its look is
/// its own.
pub fn changed(app: &App) {
    if !app.global::<Tools>().get_this_book() {
        return;
    }
    let now = Look::read(app);
    LOOKS.with(|l| {
        let mut l = l.borrow_mut();
        let Some(key) = l.open.clone() else { return };
        if l.books.get(&key) != Some(&now) {
            l.books.insert(key, now);
            save(&l);
        }
    });
}

/// "Only for this book" turned on or off. On, the book keeps the look it
/// shows; off, it forgets it and takes every other book's.
fn set_own(app: &App, on: bool) {
    let now = Look::read(app);
    let back = LOOKS.with(|l| {
        let mut l = l.borrow_mut();
        let key = l.open.clone()?;
        if on {
            l.general.get_or_insert_with(|| now.clone());
            l.books.insert(key, now);
            save(&l);
            None
        } else {
            l.books.remove(&key);
            save(&l);
            l.general.take()
        }
    });
    if let Some(general) = back {
        general.apply(app);
        crate::apply_reading_theme(app);
        crate::relayout(app);
    }
}

/// Every other book's look, while the open book shows its own: what the
/// settings file keeps.
pub fn general() -> Option<Look> {
    LOOKS.with(|l| l.borrow().general.clone())
}

pub fn connect(app: &App) {
    let weak = app.as_weak();
    app.global::<Tools>().on_this_book_changed(move |on| {
        if let Some(app) = weak.upgrade() {
            set_own(&app, on);
        }
    });
}
