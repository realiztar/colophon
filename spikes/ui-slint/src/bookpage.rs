//! A library book's page: what the book says of itself (its description,
//! series, publisher and the like), how long it is and how long is left at
//! the reader's pace, and where the reader keeps it. What the EPUB says is
//! read on another thread the first time, and kept while the app runs. A
//! watermarked EPUB (social DRM) says so, with what its watermark says.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use chrono::{Datelike, Local, TimeZone};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use colophon_spike_ui::catalog::Kind;

use crate::ui::{App, BookPage, Fact};
use crate::{curate, home, reading, with_state};

/// Letters to a printed page, for the length in pages.
const PAGE: f64 = 1800.0;

/// What the EPUB says of itself, and how long it is.
#[derive(Clone, Default)]
struct Read {
    description: String,
    series: String,
    publisher: String,
    published: String,
    isbn: String,
    /// BCP 47 tag.
    language: String,
    subjects: Vec<String>,
    chapters: usize,
    letters: u64,
    bytes: u64,
    /// "EPUB", "CBZ", "PDF": the file's kind, as its name says.
    format: String,
    /// Pages of a comic or PDF, which have no letters to count.
    pages: usize,
    /// An audiobook's length, in seconds, and who reads it.
    seconds: f64,
    narrator: String,
    /// The traces of a shop's watermark, in an EPUB that has them.
    watermark: Option<colophon_epub::Watermark>,
}

#[derive(Default)]
struct Page {
    /// The book whose page is open.
    open: Option<(usize, String)>,
    read: HashMap<String, Read>,
}

thread_local! {
    static PAGE_STATE: RefCell<Page> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut Page) -> R) -> R {
    PAGE_STATE.with(|p| f(&mut p.borrow_mut()))
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()).unwrap_or(false)
}

/// The page of book `id` opened.
pub fn opened(app: &App, id: usize) {
    let Some((key, path)) =
        with_state(|s| s.books.get(id).map(|b| (b.key.clone(), b.epub().map(Path::to_path_buf)))).flatten()
    else {
        return;
    };
    let known = with(|p| {
        p.open = Some((id, key.clone()));
        p.read.contains_key(&key)
    });
    show(app);
    if known {
        return;
    }
    let Some(path) = path else {
        with(|p| p.read.insert(key, Read::default()));
        show(app);
        return;
    };
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let read = read_book(&path);
        let _ = weak.upgrade_in_event_loop(move |app| {
            with(|p| p.read.insert(key, read));
            show(&app);
        });
    });
}

/// The book with `key`'s file changed: it is read again next time.
// Files are replaced and exported on the desktop alone.
#[cfg(not(target_os = "android"))]
pub fn forget(key: &str) {
    with(|p| p.read.remove(key));
}

/// What the open page shows, again: after the reader changed the book's
/// collections, tags, heart or details.
pub fn refresh(app: &App) {
    if with(|p| p.open.is_some()) {
        show(app);
    }
}

fn show(app: &App) {
    let Some((id, key)) = with(|p| p.open.clone()) else { return };
    let Some(progress) =
        with_state(|s| s.books.get(id).filter(|b| b.key == key).map(|b| b.progress)).flatten()
    else {
        return;
    };
    let spanish = spanish();
    let read = with(|p| p.read.get(&key).cloned());
    let (collections, notes) = curate::kept(&key);
    let page = app.global::<BookPage>();
    page.set_loading(read.is_none());
    page.set_audio(
        with_state(|s| s.books.get(id).map(|b| b.kind() == colophon_spike_ui::catalog::Kind::Audio))
            .flatten()
            .unwrap_or(false),
    );
    page.set_favorite(notes.favorite);
    page.set_collections(strings(collections));
    page.set_tags(strings(notes.tags.clone()));
    page.set_last_read(last_read(&key, progress, spanish).into());
    let read = read.unwrap_or_default();
    page.set_description(notes.description.clone().unwrap_or_else(|| read.description.clone()).into());
    page.set_series(notes.series.clone().unwrap_or_else(|| read.series.clone()).into());
    page.set_subjects(read.subjects.join(" · ").into());
    let time = if read.seconds > 0.0 {
        listen_text(read.seconds, progress, spanish)
    } else {
        time_text(read.letters, progress, spanish)
    };
    page.set_time(time.into());
    let added = with_state(|s| s.library.as_ref().and_then(|l| l.added(&key))).flatten();
    page.set_facts(ModelRc::new(VecModel::from(facts(&read, added, spanish))));
    let watermark = read.watermark.as_ref().map(|mark| watermark_facts(mark, spanish)).unwrap_or_default();
    page.set_watermark(ModelRc::new(VecModel::from(watermark)));
}

fn strings(list: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(list.into_iter().map(SharedString::from).collect::<Vec<_>>()))
}

fn tr(spanish: bool, es: &str, en: &str) -> String {
    if spanish { es.to_string() } else { en.to_string() }
}

fn facts(read: &Read, added: Option<u64>, spanish: bool) -> Vec<Fact> {
    let mut facts = Vec::new();
    let mut fact = |label: String, value: String| {
        if !value.is_empty() {
            facts.push(Fact { label: label.into(), value: value.into() });
        }
    };
    fact(tr(spanish, "Publicado", "Published"), read.published.clone());
    fact(tr(spanish, "Editorial", "Publisher"), read.publisher.clone());
    if !read.language.is_empty() {
        fact(tr(spanish, "Idioma", "Language"), language_name(&read.language, spanish));
    }
    if read.letters > 0 {
        let pages = (read.letters as f64 / PAGE).round().max(1.0) as u64;
        let hours = duration(read.letters as f64 / reading::speed());
        let length = if spanish {
            format!("Unas {pages} páginas · {hours} de lectura")
        } else {
            format!("About {pages} pages · {hours} to read")
        };
        fact(tr(spanish, "Extensión", "Length"), length);
    }
    if read.seconds > 0.0 {
        let length = duration(read.seconds);
        fact(
            tr(spanish, "Duración", "Length"),
            tr(spanish, &format!("{length} de audio"), &format!("{length} to listen to")),
        );
    }
    fact(tr(spanish, "Narración", "Narrator"), read.narrator.clone());
    if read.pages > 0 {
        fact(tr(spanish, "Páginas", "Pages"), read.pages.to_string());
    }
    if read.chapters > 0 {
        fact(tr(spanish, "Capítulos", "Chapters"), read.chapters.to_string());
    }
    fact("ISBN".into(), read.isbn.clone());
    if let Some(added) = added.and_then(|at| i64::try_from(at).ok()) {
        fact(tr(spanish, "Agregado", "Added"), date_text(added, spanish));
    }
    if read.bytes > 0 {
        fact(tr(spanish, "Archivo", "File"), format!("{} · {}", read.format, size_text(read.bytes, spanish)));
    }
    facts
}

/// What a watermark says, one fact a line, and where it was found. Never
/// fewer than one line: a watermark is shown even when it says nothing
/// more.
fn watermark_facts(mark: &colophon_epub::Watermark, spanish: bool) -> Vec<Fact> {
    let mut facts = Vec::new();
    let fields = [
        (tr(spanish, "Servicio", "Service"), &mark.service),
        (tr(spanish, "Comprador", "Buyer"), &mark.buyer),
        (tr(spanish, "Correo", "Email"), &mark.email),
        (tr(spanish, "Fecha", "Date"), &mark.date),
        (tr(spanish, "Transacción", "Transaction"), &mark.transaction),
    ];
    for (label, value) in fields {
        if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
            facts.push(Fact { label: label.into(), value: value.into() });
        }
    }
    // The files, by their names; the first few.
    let mut names: Vec<&str> = mark.found_in.iter().map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
    names.dedup();
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    let mut places = names.join(", ");
    if more > 0 {
        places.push_str(&if spanish { format!(" y {more} más") } else { format!(" and {more} more") });
    }
    facts.push(Fact { label: tr(spanish, "Encontrado en", "Found in").into(), value: places.into() });
    facts
}

/// "About 3 h 20 min left", "About 6 h to read", or nothing when finished
/// or not known.
pub(crate) fn time_text(letters: u64, progress: f32, spanish: bool) -> String {
    if letters == 0 || progress >= 0.99 {
        return String::new();
    }
    let seconds = letters as f64 * f64::from(1.0 - progress.clamp(0.0, 1.0)) / reading::speed();
    let time = duration(seconds);
    match (progress > 0.0, spanish) {
        (true, true) => format!("quedan unas {time}"),
        (true, false) => format!("about {time} left"),
        (false, true) => format!("unas {time} de lectura"),
        (false, false) => format!("about {time} to read"),
    }
}

/// "About 3 h 20 min left" of an audiobook `seconds` long.
fn listen_text(seconds: f64, progress: f32, spanish: bool) -> String {
    if progress >= 0.99 {
        return String::new();
    }
    let time = duration(seconds * f64::from(1.0 - progress.clamp(0.0, 1.0)));
    match (progress > 0.0, spanish) {
        (true, true) => format!("quedan {time}"),
        (true, false) => format!("{time} left"),
        (false, true) => format!("{time} de audio"),
        (false, false) => format!("{time} to listen to"),
    }
}

/// "45 min", "3 h 20 min", or "12 h" when it is that long.
fn duration(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round().max(1.0) as u64;
    match minutes {
        m if m < 60 => format!("{m} min"),
        m if m >= 600 || m % 60 == 0 => format!("{} h", (m + 30) / 60),
        m => format!("{} h {} min", m / 60, (m % 60) / 5 * 5),
    }
}

pub(crate) fn last_read(key: &str, progress: f32, spanish: bool) -> String {
    if progress <= 0.0 {
        return String::new();
    }
    let Some((_, at)) = home::progress_stamped(key).filter(|(_, at)| *at > 0) else {
        return String::new();
    };
    let Some(then) = Local.timestamp_opt(at, 0).single() else { return String::new() };
    let days = (Local::now().date_naive() - then.date_naive()).num_days();
    match (days, spanish) {
        (..=0, true) => "Leído por última vez hoy".into(),
        (..=0, false) => "Last read today".into(),
        (1, true) => "Leído por última vez ayer".into(),
        (1, false) => "Last read yesterday".into(),
        (2..7, true) => format!("Leído por última vez hace {days} días"),
        (2..7, false) => format!("Last read {days} days ago"),
        (_, true) => format!("Leído por última vez el {}", date_text(at, true)),
        (_, false) => format!("Last read on {}", date_text(at, false)),
    }
}

/// "3 Dec 2026" / "3 dic 2026".
fn date_text(at: i64, spanish: bool) -> String {
    let Some(day) = Local.timestamp_opt(at, 0).single() else { return String::new() };
    const EN: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const ES: [&str; 12] =
        ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"];
    let month = if spanish { ES } else { EN }[day.month0() as usize];
    format!("{} {month} {}", day.day(), day.year())
}

fn size_text(bytes: u64, spanish: bool) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    let text = if mb >= 1.0 { format!("{mb:.1} MB") } else { format!("{} KB", (bytes / 1024).max(1)) };
    if spanish { text.replace('.', ",") } else { text }
}

/// What the EPUB at `path` says of itself, and how many letters it has.
fn read_book(path: &Path) -> Read {
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let format = path.extension().and_then(|e| e.to_str()).unwrap_or("epub").to_ascii_uppercase();
    match Kind::of(path) {
        Kind::Epub => {}
        Kind::Comic => {
            let pages = colophon_comic::Comic::open(path).map(|c| c.page_count()).unwrap_or(0);
            return Read { bytes, format, pages, ..Read::default() };
        }
        Kind::Pdf => {
            let pages = colophon_pdf::Pdf::open(path).map(|p| p.page_count()).unwrap_or(0);
            return Read { bytes, format, pages, ..Read::default() };
        }
        Kind::Djvu => {
            let Ok(djvu) = colophon_djvu::Djvu::open(path) else {
                return Read { bytes, format, ..Read::default() };
            };
            let info = djvu.metadata();
            return Read {
                bytes,
                format,
                pages: djvu.page_count(),
                publisher: info.publisher.unwrap_or_default(),
                published: info.year.as_deref().map(year).unwrap_or_default(),
                ..Read::default()
            };
        }
        Kind::Audio => {
            let Ok(book) = colophon_audio::audiobook::open(path) else {
                return Read { bytes, format, ..Read::default() };
            };
            let bytes =
                book.files.iter().filter_map(|f| std::fs::metadata(&f.path).ok()).map(|m| m.len()).sum();
            let format = if path.is_dir() {
                book.files
                    .first()
                    .and_then(|f| f.path.extension())
                    .map_or("AUDIO".into(), |e| e.to_string_lossy().to_ascii_uppercase())
            } else {
                format
            };
            return Read {
                bytes,
                format,
                chapters: book.chapters.len(),
                seconds: book.duration,
                narrator: book.narrator.unwrap_or_default(),
                ..Read::default()
            };
        }
    }
    let Ok(book) = colophon_epub::Book::open(path) else {
        return Read { bytes, format, ..Read::default() };
    };
    let m = book.metadata();
    let mut subjects: Vec<String> = Vec::new();
    for subject in &m.subjects {
        // "Alice (Fictitious character) -- Juvenile fiction": the first part.
        let first = subject.split(" -- ").next().unwrap_or("").trim();
        if !first.is_empty()
            && first.chars().count() <= 40
            && !subjects.iter().any(|s| s.eq_ignore_ascii_case(first))
        {
            subjects.push(first.to_string());
        }
    }
    subjects.truncate(8);
    let chapters = match book.toc().len() {
        0 => book.spine().len(),
        1 => book.toc()[0].children.len().max(1),
        n => n,
    };
    let letters =
        (0..book.spine().len()).filter_map(|i| book.document(i).ok()).map(|html| letters(&html)).sum();
    let watermark = book.watermark();
    Read {
        description: m.description.as_deref().map(curate::plain).unwrap_or_default(),
        series: m.series.as_ref().map(curate::series_text).unwrap_or_default(),
        publisher: m.publisher.clone().unwrap_or_default(),
        published: m.published.as_deref().map(year).unwrap_or_default(),
        isbn: m.identifier.as_deref().and_then(isbn).unwrap_or_default(),
        language: m.languages.first().cloned().unwrap_or_default(),
        subjects,
        chapters,
        letters,
        bytes,
        format,
        watermark,
        ..Read::default()
    }
}

/// The letters of a document's text, spaces counted once.
pub(crate) fn letters(html: &str) -> u64 {
    let body = html.find("<body").map_or(html, |at| &html[at..]);
    let mut count = 0u64;
    let mut in_tag = false;
    let mut space = true;
    for ch in body.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if in_tag => {}
            c if c.is_whitespace() => {
                if !space {
                    count += 1;
                    space = true;
                }
            }
            _ => {
                count += 1;
                space = false;
            }
        }
    }
    count
}

/// The year of a date as the metadata writes it: "1865", "2004-01-21".
fn year(date: &str) -> String {
    let digits: String = date.trim().chars().take_while(char::is_ascii_digit).collect();
    if digits.len() == 4 { digits } else { date.trim().to_string() }
}

/// An ISBN in the package's identifier, if it is one.
fn isbn(identifier: &str) -> Option<String> {
    let lower = identifier.to_ascii_lowercase();
    let rest = lower.strip_prefix("urn:isbn:").or_else(|| lower.strip_prefix("isbn:")).unwrap_or(&lower);
    let digits: String = rest.chars().filter(|c| c.is_ascii_digit() || *c == 'x').collect();
    let only_isbn = rest.chars().all(|c| c.is_ascii_digit() || c == '-' || c == ' ' || c == 'x');
    (only_isbn && (digits.len() == 10 || digits.len() == 13)).then(|| digits.to_uppercase())
}

/// The language of a BCP 47 tag, by its name; the tag itself when it is not
/// one of these.
pub fn language_name(tag: &str, spanish: bool) -> String {
    let primary = tag.split(['-', '_']).next().unwrap_or(tag).to_ascii_lowercase();
    let names: &[(&str, &str, &str)] = &[
        ("en", "English", "Inglés"),
        ("es", "Spanish", "Español"),
        ("fr", "French", "Francés"),
        ("de", "German", "Alemán"),
        ("it", "Italian", "Italiano"),
        ("pt", "Portuguese", "Portugués"),
        ("nl", "Dutch", "Neerlandés"),
        ("ca", "Catalan", "Catalán"),
        ("gl", "Galician", "Gallego"),
        ("eu", "Basque", "Euskera"),
        ("la", "Latin", "Latín"),
        ("el", "Greek", "Griego"),
        ("grc", "Ancient Greek", "Griego antiguo"),
        ("ru", "Russian", "Ruso"),
        ("pl", "Polish", "Polaco"),
        ("sv", "Swedish", "Sueco"),
        ("da", "Danish", "Danés"),
        ("no", "Norwegian", "Noruego"),
        ("nb", "Norwegian", "Noruego"),
        ("fi", "Finnish", "Finés"),
        ("cs", "Czech", "Checo"),
        ("hu", "Hungarian", "Húngaro"),
        ("ro", "Romanian", "Rumano"),
        ("tr", "Turkish", "Turco"),
        ("ar", "Arabic", "Árabe"),
        ("he", "Hebrew", "Hebreo"),
        ("ja", "Japanese", "Japonés"),
        ("zh", "Chinese", "Chino"),
        ("ko", "Korean", "Coreano"),
        ("eo", "Esperanto", "Esperanto"),
    ];
    names
        .iter()
        .find(|(code, _, _)| *code == primary)
        .map_or_else(|| tag.to_string(), |(_, en, es)| if spanish { es } else { en }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_names() {
        assert_eq!(
            letters("<html><head><title>X</title></head><body><p>Hola  mundo</p>\n<p>y</p></body>"),
            12
        );
        assert_eq!(year("2004-01-21"), "2004");
        assert_eq!(year("c. 1600"), "c. 1600");
        assert_eq!(isbn("urn:isbn:978-84-376-0494-7").as_deref(), Some("9788437604947"));
        assert_eq!(isbn("urn:uuid:1234"), None);
        assert_eq!(language_name("es-AR", true), "Español");
        assert_eq!(language_name("en", false), "English");
        assert_eq!(language_name("tlh", false), "tlh");
        assert_eq!(duration(45.0 * 60.0), "45 min");
        assert_eq!(duration(200.0 * 60.0), "3 h 20 min");
        assert_eq!(duration(700.0 * 60.0), "12 h");
    }

    #[test]
    fn says_what_a_watermark_holds() {
        let mark = colophon_epub::Watermark {
            buyer: Some("Jane Roe".into()),
            date: Some("2024-03-01".into()),
            found_in: [
                "OEBPS/a.xhtml",
                "OEBPS/b.xhtml",
                "OEBPS/c.xhtml",
                "OEBPS/d.xhtml",
                "OEBPS/content.opf",
            ]
            .map(String::from)
            .to_vec(),
            ..Default::default()
        };
        let facts: Vec<(String, String)> =
            watermark_facts(&mark, false).into_iter().map(|f| (f.label.into(), f.value.into())).collect();
        assert_eq!(
            facts,
            [
                ("Buyer", "Jane Roe"),
                ("Date", "2024-03-01"),
                ("Found in", "a.xhtml, b.xhtml, c.xhtml and 2 more")
            ]
            .map(|(l, v)| (l.to_string(), v.to_string()))
        );
        let nothing =
            colophon_epub::Watermark { found_in: vec!["META-INF/x.xml".into()], ..Default::default() };
        assert_eq!(watermark_facts(&nothing, true).len(), 1);
    }
}
