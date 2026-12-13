//! The apps' texts in Spanish and English. The Dioxus app reads them from
//! here; the Slint app uses Slint's own translations (`@tr` and gettext
//! catalogs), which is part of what experiment B compares.

/// A language the app speaks. Another one takes a variant here, its name
/// in [`Lang::native_name`], and a catalog in `spikes/ui-slint/lang`; the
/// texts made in Rust fall back to English where they have no translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Lang {
    #[default]
    En,
    Es,
}

impl Lang {
    /// Every language, in the order Settings lists them.
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Es];

    pub fn is_spanish(self) -> bool {
        self == Lang::Es
    }

    /// Its name in itself, as the list of languages shows it.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Es => "Español",
        }
    }

    /// Its place in [`Lang::ALL`].
    pub fn index(self) -> usize {
        Lang::ALL.iter().position(|l| *l == self).unwrap_or(0)
    }

    /// The language at `index` in [`Lang::ALL`], English when there is none.
    pub fn at(index: i32) -> Lang {
        usize::try_from(index).ok().and_then(|i| Lang::ALL.get(i)).copied().unwrap_or_default()
    }

    /// The language of a BCP 47 tag or a POSIX locale ("es-AR", "es_AR.UTF-8"),
    /// if the app speaks it.
    pub fn from_tag(tag: &str) -> Option<Lang> {
        let primary = tag.split(['-', '_', '.', '@']).next()?.to_ascii_lowercase();
        Lang::ALL.into_iter().find(|l| l.tag() == primary)
    }

    /// The first of the system's languages the app speaks.
    pub fn system() -> Option<Lang> {
        sys_locale::get_locales().find_map(|tag| Lang::from_tag(&tag))
    }

    /// BCP 47 tag.
    pub fn tag(self) -> &'static str {
        match self {
            Lang::Es => "es",
            Lang::En => "en",
        }
    }

    pub fn texts(self) -> &'static Texts {
        match self {
            Lang::Es => &ES,
            Lang::En => &EN,
        }
    }
}

/// Every text of the app's screens.
#[derive(Debug)]
pub struct Texts {
    pub library: &'static str,
    pub settings: &'static str,
    pub results: &'static str,
    pub back: &'static str,
    pub books_count: &'static str,
    pub preparing_covers: &'static str,
    pub read: &'static str,
    pub continue_reading: &'static str,
    pub author: &'static str,
    pub year: &'static str,
    pub progress: &'static str,
    pub not_started: &'static str,
    pub cover_colors: &'static str,
    pub cover_colors_hint: &'static str,
    pub page_of: &'static str,
    pub previous_page: &'static str,
    pub next_page: &'static str,
    pub language: &'static str,
    pub appearance: &'static str,
    pub light: &'static str,
    pub dark: &'static str,
    pub automatic: &'static str,
    pub system_color: &'static str,
    pub system_color_hint: &'static str,
    pub reading_theme: &'static str,
    pub reading_themes: [&'static str; 5],
    pub page_turn: &'static str,
    pub slide: &'static str,
    pub no_animation: &'static str,
    pub reduce_motion: &'static str,
    pub reduce_motion_hint: &'static str,
    pub font_size: &'static str,
    pub your_name: &'static str,
    pub your_name_hint: &'static str,
    pub greeting: &'static str,
    pub measure: &'static str,
    pub measure_hint: &'static str,
    pub measuring: &'static str,
    pub no_book: &'static str,
    pub profile: &'static str,
    pub reading: &'static str,
    pub choose_book: &'static str,
    pub only_corpus: &'static str,
    pub read_percent: &'static str,
}

impl Texts {
    /// `page_of` with its numbers: "Página 3 de 12".
    pub fn page(&self, page: usize, pages: usize) -> String {
        self.page_of.replacen("{}", &page.to_string(), 1).replacen("{}", &pages.to_string(), 1)
    }

    /// `books_count` with its number: "500 libros".
    pub fn books(&self, count: usize) -> String {
        self.books_count.replacen("{}", &count.to_string(), 1)
    }

    /// `read_percent` with the share read: "Leído: 12 %".
    pub fn percent(&self, progress: f32) -> String {
        self.read_percent.replacen("{}", &((progress * 100.0).round() as u32).to_string(), 1)
    }

    /// `greeting` with the name, or nothing without one.
    pub fn greet(&self, name: &str) -> String {
        let name = name.trim();
        if name.is_empty() { String::new() } else { self.greeting.replacen("{}", name, 1) }
    }
}

static ES: Texts = Texts {
    library: "Biblioteca",
    settings: "Ajustes",
    results: "Resultados",
    back: "Volver",
    books_count: "{} libros",
    preparing_covers: "Preparando portadas…",
    read: "Leer",
    continue_reading: "Seguir leyendo",
    author: "Autor",
    year: "Año",
    progress: "Leído",
    not_started: "Sin empezar",
    cover_colors: "Colores de la portada",
    cover_colors_hint: "La ficha toma los colores de la portada",
    page_of: "Página {} de {}",
    previous_page: "Página anterior",
    next_page: "Página siguiente",
    language: "Idioma",
    appearance: "Apariencia",
    light: "Claro",
    dark: "Oscuro",
    automatic: "Automático",
    system_color: "Color del sistema",
    system_color_hint: "Usar el color de acento del sistema",
    reading_theme: "Tema de lectura",
    reading_themes: ["Blanco", "Sepia", "Gris", "Oscuro", "Negro"],
    page_turn: "Pase de página",
    slide: "Deslizar",
    no_animation: "Sin animación",
    reduce_motion: "Reducir movimiento",
    reduce_motion_hint: "Quita las animaciones de la app",
    font_size: "Tamaño de letra",
    your_name: "Tu nombre",
    your_name_hint: "Probá con tildes, ñ, ¿ y ¡",
    greeting: "¡Hola, {}!",
    measure: "Medir rendimiento",
    measure_hint: "Recorre la biblioteca, abre una ficha y pasa páginas",
    measuring: "Midiendo…",
    no_book: "No hay ningún libro incluido",
    profile: "Perfil",
    reading: "Lectura",
    choose_book: "Elegí un libro para verlo acá",
    only_corpus: "Solo se abren los libros del corpus",
    read_percent: "Leído: {} %",
};

static EN: Texts = Texts {
    library: "Library",
    settings: "Settings",
    results: "Results",
    back: "Back",
    books_count: "{} books",
    preparing_covers: "Preparing covers…",
    read: "Read",
    continue_reading: "Continue reading",
    author: "Author",
    year: "Year",
    progress: "Read",
    not_started: "Not started",
    cover_colors: "Cover colors",
    cover_colors_hint: "The book page takes the colors of its cover",
    page_of: "Page {} of {}",
    previous_page: "Previous page",
    next_page: "Next page",
    language: "Language",
    appearance: "Appearance",
    light: "Light",
    dark: "Dark",
    automatic: "Automatic",
    system_color: "System color",
    system_color_hint: "Use the system's accent color",
    reading_theme: "Reading theme",
    reading_themes: ["White", "Sepia", "Gray", "Dark", "Black"],
    page_turn: "Page turn",
    slide: "Slide",
    no_animation: "No animation",
    reduce_motion: "Reduce motion",
    reduce_motion_hint: "Turns off the app's animations",
    font_size: "Font size",
    your_name: "Your name",
    your_name_hint: "Try accents: á, ñ, ¿, ¡",
    greeting: "Hello, {}!",
    measure: "Measure performance",
    measure_hint: "Scrolls the library, opens a book page and turns pages",
    measuring: "Measuring…",
    no_book: "There is no bundled book",
    profile: "Profile",
    reading: "Reading",
    choose_book: "Choose a book to see it here",
    only_corpus: "Only the corpus books open",
    read_percent: "Read: {}%",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_fill_in() {
        assert_eq!(Lang::Es.texts().page(3, 12), "Página 3 de 12");
        assert_eq!(Lang::En.texts().books(500), "500 books");
        assert_eq!(Lang::Es.texts().greet(" Ñandú "), "¡Hola, Ñandú!");
        assert_eq!(Lang::En.texts().greet("  "), "");
        assert_eq!(Lang::Es.texts().percent(0.124), "Leído: 12 %");
        assert_eq!(Lang::En.texts().percent(1.0), "Read: 100%");
    }

    #[test]
    fn languages_from_system_tags() {
        assert_eq!(Lang::from_tag("es-AR"), Some(Lang::Es));
        assert_eq!(Lang::from_tag("es_AR.UTF-8"), Some(Lang::Es));
        assert_eq!(Lang::from_tag("EN"), Some(Lang::En));
        assert_eq!(Lang::from_tag("fr-FR"), None);
        assert_eq!(Lang::at(1), Lang::Es);
        assert_eq!(Lang::at(9), Lang::En);
        assert_eq!(Lang::Es.index(), 1);
    }
}
