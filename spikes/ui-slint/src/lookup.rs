//! Looking up the words selected: the dictionaries the reader installed,
//! which work offline, then Wiktionary; or the Wikipedia article.
//!
//! Dictionaries are StarDict files, kept in `dictionaries/` in the
//! library's folder. Wiktionary and Wikipedia are asked only when the
//! reader looks a word up, and only the words selected are sent.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use colophon_dict::Library;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{App, LookupEntry, Marking};
use crate::with_state;

/// The dictionaries' folder, and the dictionaries once read.
static DICTIONARIES: Mutex<(Option<PathBuf>, Option<Arc<Library>>)> = Mutex::new((None, None));

/// Each lookup's number: an answer for an older one is dropped.
static GENERATION: Mutex<u64> = Mutex::new(0);

/// Notes where the dictionaries are kept: `dictionaries/` in `dir`.
pub fn load(app: &App, dir: &Path) {
    if let Ok(mut d) = DICTIONARIES.lock() {
        d.0 = Some(dir.join("dictionaries"));
        d.1 = None;
    }
    app.global::<Marking>().set_can_add_dictionary(cfg!(not(target_os = "android")));
}

/// The dictionaries, read the first time they are needed (on a worker
/// thread: a large word list takes a moment).
fn dictionaries() -> Arc<Library> {
    let Ok(mut d) = DICTIONARIES.lock() else { return Arc::default() };
    if let Some(library) = &d.1 {
        return library.clone();
    }
    let library = match &d.0 {
        Some(dir) => Library::scan(dir).unwrap_or_else(|e| {
            log::warn!("dictionaries: {e}");
            Library::default()
        }),
        None => Library::default(),
    };
    let library = Arc::new(library);
    d.1 = Some(library.clone());
    library
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

/// The open book's language, like "en".
fn book_language() -> Option<String> {
    with_state(|s| s.reading.and_then(|i| s.books.get(i)).map(|b| b.language.to_string()))
        .flatten()
        .filter(|l| !l.is_empty())
}

/// The words selected, without the punctuation around them.
fn cleaned(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").trim_matches(|c: char| !c.is_alphanumeric()).to_string()
}

/// Opens the lookup sheet on `tab` (0 the dictionary, 1 Wikipedia) for
/// `text`.
pub fn look_up(app: &App, tab: i32, text: &str) {
    let marking = app.global::<Marking>();
    let phrase = cleaned(text);
    // A dictionary has words, not sentences: the first word of a long
    // selection.
    let word = match phrase.split_whitespace().count() {
        0..=3 => phrase.clone(),
        _ => cleaned(phrase.split_whitespace().next().unwrap_or_default()),
    };
    let query = if tab == 1 { phrase.chars().take(120).collect::<String>() } else { word };
    marking.set_lookup_word(query.as_str().into());
    marking.set_lookup_tab(tab);
    marking.set_lookup_results(ModelRc::default());
    marking.set_lookup_empty("".into());
    marking.set_lookup_busy(true);
    marking.set_lookup_open(true);
    if query.is_empty() {
        marking.set_lookup_busy(false);
        return;
    }
    let generation = GENERATION.lock().map(|mut g| {
        *g += 1;
        *g
    });
    let Ok(generation) = generation else { return };
    let spanish = spanish();
    let language = book_language();
    let weak = app.as_weak();
    std::thread::Builder::new()
        .name("lookup".into())
        .spawn(move || {
            let current = || GENERATION.lock().map(|g| *g == generation).unwrap_or(false);
            if tab == 1 {
                let results = wikipedia(&query, language.as_deref());
                let empty = if spanish {
                    format!("Wikipedia no tiene un artículo sobre “{query}”, o no se pudo llegar.")
                } else {
                    format!("Wikipedia has no article on “{query}”, or could not be reached.")
                };
                if current() {
                    let _ = weak.upgrade_in_event_loop(move |app| show(&app, results, false, empty));
                }
                return;
            }
            // The dictionaries first: they answer at once, offline.
            let offline = offline(&query, language.as_deref());
            if !current() {
                return;
            }
            let shown = offline.clone();
            let weak_now = weak.clone();
            let _ = weak_now.upgrade_in_event_loop(move |app| show(&app, shown, true, String::new()));
            let mut all = offline;
            all.extend(wiktionary(&query, language.as_deref(), spanish));
            let empty = match (dictionaries().dictionaries().is_empty(), spanish) {
                (true, true) => format!(
                    "No hay diccionarios instalados, y Wiktionary no tiene “{query}” o no se pudo llegar. \
                     Agregá un diccionario StarDict para buscar sin conexión."
                ),
                (true, false) => format!(
                    "No dictionaries are installed, and Wiktionary has no “{query}” or could not be \
                     reached. Add a StarDict dictionary to look words up offline."
                ),
                (false, true) => format!("Ni tus diccionarios ni Wiktionary tienen “{query}”."),
                (false, false) => format!("Neither your dictionaries nor Wiktionary have “{query}”."),
            };
            if current() {
                let _ = weak.upgrade_in_event_loop(move |app| show(&app, all, false, empty));
            }
        })
        .expect("a thread to look words up");
}

fn show(app: &App, results: Vec<LookupEntry>, busy: bool, empty: String) {
    let marking = app.global::<Marking>();
    marking.set_lookup_busy(busy && results.is_empty());
    marking.set_lookup_empty(empty.into());
    marking.set_lookup_results(ModelRc::new(VecModel::from(results)));
}

fn offline(word: &str, language: Option<&str>) -> Vec<LookupEntry> {
    let mut out = Vec::new();
    for result in dictionaries().lookup(word, language) {
        for entry in result.entries.into_iter().take(4) {
            out.push(LookupEntry {
                source: result.dictionary.as_str().into(),
                heading: entry.headword.into(),
                body: entry.definition.trim().into(),
            });
        }
    }
    out
}

fn wiktionary(word: &str, language: Option<&str>, spanish: bool) -> Vec<LookupEntry> {
    // English Wiktionary is the one with the definitions service; it
    // defines words of every language.
    let url = colophon_dict::wiktionary_url("en", word);
    let Ok(json) = colophon_spike_ui::discover::fetch(&url) else { return Vec::new() };
    let mut senses = colophon_dict::parse_wiktionary(&json, language);
    if senses.is_empty() && language.is_some() {
        senses = colophon_dict::parse_wiktionary(&json, None);
    }
    let mut out = Vec::new();
    let mut last = String::new();
    for sense in senses.into_iter().take(10) {
        let group = format!("{} · {}", sense.language, sense.part_of_speech);
        let heading = if group == last { String::new() } else { group.clone() };
        last = group;
        let mut body = sense.definition;
        for example in sense.examples.iter().take(1) {
            body.push_str(&format!("\n“{example}”"));
        }
        out.push(LookupEntry {
            source: if heading.is_empty() {
                "".into()
            } else if spanish {
                "Wiktionary (en línea)".into()
            } else {
                "Wiktionary (online)".into()
            },
            heading: heading.into(),
            body: body.into(),
        });
    }
    out
}

fn wikipedia(phrase: &str, language: Option<&str>) -> Vec<LookupEntry> {
    let mut languages = vec![language.unwrap_or("en").to_string()];
    if languages[0] != "en" {
        languages.push("en".into());
    }
    for lang in languages {
        let url = colophon_dict::wikipedia_url(&lang, phrase);
        let Ok(json) = colophon_spike_ui::discover::fetch(&url) else { continue };
        let Some(summary) = colophon_dict::parse_wikipedia(&json) else { continue };
        let heading = match &summary.description {
            Some(description) => format!("{} · {description}", summary.title),
            None => summary.title.clone(),
        };
        let mut body = summary.extract.clone();
        if let Some(url) = &summary.page_url {
            body.push_str(&format!("\n\n{url}"));
        }
        return vec![LookupEntry {
            source: format!("Wikipedia ({lang})").into(),
            heading: heading.into(),
            body: body.into(),
        }];
    }
    Vec::new()
}

/// Installs the StarDict dictionaries in `path` (a folder, an archive or
/// an `.ifo`), then looks the word up again.
#[cfg(not(target_os = "android"))]
fn install(app: &App, path: PathBuf) {
    let Some(dir) = DICTIONARIES.lock().ok().and_then(|d| d.0.clone()) else { return };
    let spanish = spanish();
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let message = match colophon_dict::install_all(&path, &dir) {
            Ok(installed) if !installed.is_empty() => {
                if let Ok(mut d) = DICTIONARIES.lock() {
                    d.1 = None;
                }
                let names: Vec<String> = installed.iter().map(|i| i.name.clone()).collect();
                if spanish {
                    format!("Instalado: {}", names.join(", "))
                } else {
                    format!("Installed: {}", names.join(", "))
                }
            }
            Ok(_) if spanish => "No había un diccionario StarDict ahí.".to_string(),
            Ok(_) => "There was no StarDict dictionary there.".to_string(),
            Err(e) if spanish => format!("No se pudo instalar: {e}"),
            Err(e) => format!("Could not install it: {e}"),
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            crate::notify(&app, message);
            let marking = app.global::<Marking>();
            if marking.get_lookup_open() {
                let word = marking.get_lookup_word().to_string();
                look_up(&app, marking.get_lookup_tab(), &word);
            }
        });
    });
}

pub fn connect(app: &App) {
    #[cfg(not(target_os = "android"))]
    {
        let weak = app.as_weak();
        app.global::<Marking>().on_add_dictionary(move || {
            let Some(app) = weak.upgrade() else { return };
            let title = if spanish() { "Agregar un diccionario" } else { "Add a dictionary" };
            let weak = app.as_weak();
            std::thread::spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter("StarDict", &["zip", "gz", "tgz", "bz2", "xz", "tar", "ifo"])
                    .pick_file();
                if let Some(path) = picked {
                    let _ = weak.upgrade_in_event_loop(move |app| install(&app, path));
                }
            });
        });
    }
    #[cfg(target_os = "android")]
    let _ = app;
}
