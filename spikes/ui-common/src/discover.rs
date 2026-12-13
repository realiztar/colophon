//! Discover: books from Open Library's catalog, millions of them, by what
//! readers read this week, the best rated, new ones and subjects, and a
//! search. Colophon sells nothing and downloads nothing here: a book's page
//! points to where it can be had, the free public-domain editions of
//! Project Gutenberg and Standard Ebooks first, then stores.
//!
//! This module builds the requests and reads the answers; the app makes
//! the requests, only while the reader has Discover open.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use image::imageops::FilterType;
use serde_json::Value;

use crate::covers::Pixels;

/// Open Library asks that programs name themselves.
pub const USER_AGENT: &str = "Colophon/0.2 (+https://github.com/realiztar/colophon)";

const SEARCH: &str = "https://openlibrary.org/search.json";
const FIELDS: &str = "key,title,author_name,first_publish_year,cover_i,ratings_average,ratings_count,\
id_project_gutenberg,id_standard_ebooks,editions,editions.title,editions.cover_i,editions.language";

/// Works with a free edition that is in the public domain in the United
/// States: on Project Gutenberg or Standard Ebooks.
const FREE: &str = "(id_project_gutenberg:* OR id_standard_ebooks:*)";

/// A book of the catalog: a work, with the edition in the reader's language
/// when there is one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Work {
    /// Open Library's key, "/works/OL…W".
    pub key: String,
    pub title: String,
    /// The work's own title, when `title` is a translation's.
    pub original_title: String,
    pub authors: Vec<String>,
    pub year: Option<i32>,
    /// Open Library's cover id.
    pub cover: Option<u64>,
    /// 1 to 5, and how many readers rated it.
    pub rating: Option<f32>,
    pub ratings: u32,
    /// Its first Project Gutenberg number and Standard Ebooks path.
    pub gutenberg: Option<String>,
    pub standard_ebooks: Option<String>,
}

impl Work {
    pub fn author(&self) -> String {
        self.authors.iter().take(2).cloned().collect::<Vec<_>>().join(", ")
    }

    /// Free to read: a public-domain edition on Gutenberg or Standard
    /// Ebooks.
    pub fn free(&self) -> bool {
        self.gutenberg.is_some() || self.standard_ebooks.is_some()
    }

    /// Where its cover is: Open Library's, or Project Gutenberg's for a
    /// free book without one.
    pub fn cover_url(&self) -> Option<String> {
        match (self.cover, &self.gutenberg) {
            // Without `default=false` a missing cover comes as a blank
            // pixel instead of an error.
            (Some(id), _) => Some(format!("https://covers.openlibrary.org/b/id/{id}-M.jpg?default=false")),
            (None, Some(n)) => {
                Some(format!("https://www.gutenberg.org/cache/epub/{n}/pg{n}.cover.medium.jpg"))
            }
            _ => None,
        }
    }

    /// A key that a book of the library with the same title and author
    /// shares: see [`match_key`].
    pub fn match_keys(&self) -> Vec<String> {
        let author = self.authors.first().map_or("", String::as_str);
        let mut keys = vec![match_key(&self.title, author)];
        if !self.original_title.is_empty() && self.original_title != self.title {
            keys.push(match_key(&self.original_title, author));
        }
        keys
    }
}

/// What a row or a page of Discover shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shelf {
    /// Picked for the reader, from their taste and their friends': see
    /// [`for_you`]. Not a request of its own.
    ForYou,
    /// What Open Library's readers read most this week.
    Trending,
    BestRated,
    /// Published in the last few years.
    New,
    /// With editions in Spanish.
    Spanish,
    /// Public-domain classics, free.
    Free,
    /// One of [`SUBJECTS`].
    Subject(usize),
    Search(String),
}

/// The subjects Discover has rows for: Open Library's name, then the
/// Spanish and English titles.
pub const SUBJECTS: [(&str, &str, &str); 11] = [
    ("fantasy", "Fantasía", "Fantasy"),
    ("science fiction", "Ciencia ficción", "Science fiction"),
    ("mystery", "Misterio y policiales", "Mystery"),
    ("romance", "Romance", "Romance"),
    ("horror", "Terror", "Horror"),
    ("young adult fiction", "Juvenil", "Young adult"),
    ("history", "Historia", "History"),
    ("biography", "Biografías", "Biography"),
    ("poetry", "Poesía", "Poetry"),
    ("philosophy", "Filosofía", "Philosophy"),
    ("children's fiction", "Infantiles", "Children's books"),
];

/// What the reader narrows Discover to: the front page's rows and every
/// list. Each field but `free` is an index in its list below, 0 for any.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Filters {
    /// Only free books in the public domain.
    pub free: bool,
    /// In [`LANGUAGES`].
    pub language: usize,
    /// When it was first published: see [`Filters::years`].
    pub era: usize,
    /// How long it is: see [`Filters::pages`].
    pub length: usize,
    /// In [`SORTS`]; 0 keeps the shelf's own order. Lists only.
    pub sort: usize,
}

/// The languages Discover filters by: Open Library's code, and the one it
/// picks a work's edition by.
pub const LANGUAGES: [(&str, &str); 7] =
    [("", ""), ("eng", "en"), ("spa", "es"), ("fre", "fr"), ("ger", "de"), ("ita", "it"), ("por", "pt")];

/// The orders a list can take, as Open Library names them.
pub const SORTS: [&str; 5] = ["", "readinglog", "rating", "new", "old"];

impl Filters {
    /// Whether anything but the order narrows the books.
    pub fn narrows(&self) -> bool {
        self.free || self.language > 0 || self.era > 0 || self.length > 0
    }

    /// The years of [`Filters::era`], from this `year`.
    fn years(&self, year: i32) -> Option<String> {
        Some(match self.era {
            1 => format!("[{} TO *]", year - 5),
            2 => "[2000 TO *]".into(),
            3 => "[1900 TO 1999]".into(),
            4 => "[1800 TO 1899]".into(),
            5 => "[* TO 1799]".into(),
            _ => return None,
        })
    }

    /// The pages of [`Filters::length`]: short, medium or long.
    fn pages(&self) -> Option<&'static str> {
        Some(match self.length {
            1 => "[1 TO 199]",
            2 => "[200 TO 399]",
            3 => "[400 TO *]",
            _ => return None,
        })
    }

    /// The language whose editions' titles a list shows: the one filtered
    /// by, else the reader's. Open Library's code, and its two letters.
    pub fn reads_in(&self, spanish: bool) -> (&'static str, &'static str) {
        match LANGUAGES.get(self.language) {
            Some(&(code, short)) if !code.is_empty() => (code, short),
            _ if spanish => ("spa", "es"),
            _ => ("eng", "en"),
        }
    }
}

impl Shelf {
    /// The rows of Discover's front page, in order. Free books are old
    /// ones, so with `free` there are no new ones, and no row of free
    /// books apart; with a language or a time chosen, no row of them.
    pub fn rows(spanish: bool, filters: &Filters) -> Vec<Shelf> {
        let mut rows = vec![Shelf::Trending, Shelf::BestRated];
        if !filters.free && filters.era == 0 {
            rows.push(Shelf::New);
        }
        if spanish && filters.language == 0 {
            rows.push(Shelf::Spanish);
        }
        if !filters.free {
            rows.push(Shelf::Free);
        }
        rows.extend((0..SUBJECTS.len()).map(Shelf::Subject));
        rows
    }

    pub fn title(&self, spanish: bool) -> String {
        let t = |es: &str, en: &str| if spanish { es.to_string() } else { en.to_string() };
        match self {
            Shelf::ForYou => t("Elegidos para vos", "Picked for you"),
            Shelf::Trending => t("Lo más leído esta semana", "Most read this week"),
            Shelf::BestRated => t("Mejor valorados", "Best rated"),
            Shelf::New => t("Novedades", "New and notable"),
            Shelf::Spanish => t("En español", "In Spanish"),
            Shelf::Free => t("Clásicos gratis", "Free classics"),
            Shelf::Subject(i) => {
                let (_, es, en) = SUBJECTS[*i % SUBJECTS.len()];
                t(es, en)
            }
            Shelf::Search(q) => {
                if spanish {
                    format!("Resultados para «{q}»")
                } else {
                    format!("Results for “{q}”")
                }
            }
        }
    }

    /// The request for `limit` books from `offset`, narrowed by
    /// `filters`. `year` is this year, for the new ones.
    pub fn url(&self, spanish: bool, filters: &Filters, offset: usize, limit: usize, year: i32) -> String {
        let (_, lang) = filters.reads_in(spanish);
        let narrowed = filters.narrows();
        let (query, mut sort) = match self {
            Shelf::ForYou => return String::new(),
            // The weekly list takes no filter nor order: the search's own
            // trending order does the same with a filter, and with an
            // order, the books many readers read.
            Shelf::Trending if !narrowed && filters.sort == 0 => {
                // It goes by pages, from 1.
                return format!(
                    "https://openlibrary.org/trending/weekly.json?limit={limit}&page={}&lang={lang}",
                    offset / limit.max(1) + 1,
                );
            }
            Shelf::Trending if !narrowed => ("readinglog_count:[100 TO *]".to_string(), "trending"),
            Shelf::Trending => (String::new(), "trending"),
            // Fewer readers rate the free classics, and books in other
            // languages.
            Shelf::BestRated if narrowed => ("ratings_count:[25 TO *]".to_string(), "rating"),
            Shelf::BestRated => ("ratings_count:[200 TO *]".to_string(), "rating"),
            Shelf::New => {
                (format!("first_publish_year:[{} TO *] ratings_count:[5 TO *]", year - 3), "readinglog")
            }
            Shelf::Spanish => ("language:spa".to_string(), "readinglog"),
            Shelf::Free => (String::new(), "readinglog"),
            Shelf::Subject(i) => {
                let (subject, ..) = SUBJECTS[*i % SUBJECTS.len()];
                (format!("subject:\"{subject}\""), "readinglog")
            }
            Shelf::Search(q) => (q.trim().to_string(), "relevance"),
        };
        let mut clauses = Vec::new();
        if !query.is_empty() {
            clauses.push(query);
        }
        // The reader's order over the shelf's; the best rated, of books
        // enough readers rated.
        if let Some(&order) = SORTS.get(filters.sort).filter(|o| !o.is_empty()) {
            if order == "rating" && sort != "rating" {
                clauses.push("ratings_count:[10 TO *]".into());
            }
            // By date, of books readers logged: the catalog holds records
            // of little else, some from the year 0 or from next year.
            if order == "old" || order == "new" {
                clauses.push("readinglog_count:[10 TO *]".into());
                let years = if order == "old" { "[1 TO *]".to_string() } else { format!("[* TO {year}]") };
                clauses.push(format!("first_publish_year:{years}"));
            }
            sort = order;
        }
        if filters.free || *self == Shelf::Free {
            clauses.push(FREE.into());
        }
        if let Some(&(code, _)) = LANGUAGES.get(filters.language).filter(|(c, _)| !c.is_empty()) {
            clauses.push(format!("language:{code}"));
        }
        if let Some(years) = filters.years(year) {
            clauses.push(format!("first_publish_year:{years}"));
        }
        if let Some(pages) = filters.pages() {
            clauses.push(format!("number_of_pages_median:{pages}"));
        }
        let query = clauses.join(" AND ");
        let sort = if sort == "relevance" { String::new() } else { format!("&sort={sort}") };
        format!(
            "{SEARCH}?q={}{sort}&limit={limit}&offset={offset}&fields={FIELDS}&lang={lang}",
            encode(&query)
        )
    }
}

/// The language Open Library picks each work's edition by.
fn lang(spanish: bool) -> &'static str {
    if spanish { "es" } else { "en" }
}

/// Whether a reader of Spanish or English can read `title`'s letters.
fn latin(title: &str) -> bool {
    let letters = title.chars().filter(|c| c.is_alphabetic());
    let (latin, all) = letters.fold((0, 0), |(l, a), c| {
        (l + usize::from(c.is_ascii() || ('\u{c0}'..'\u{250}').contains(&c)), a + 1)
    });
    latin * 2 >= all
}

/// The books of an answer from the search or the trending list, and how
/// many the search found in all (the trending list does not say). A work's title is that of its edition in
/// the reader's language when there is one: Spanish with `spanish`, else
/// English.
pub fn parse_list(json: &str, spanish: bool) -> Result<(Vec<Work>, Option<usize>), String> {
    parse_list_in(json, if spanish { "spa" } else { "eng" })
}

/// [`parse_list`], with the titles of the editions in `code`, Open
/// Library's code of a language ("fre").
pub fn parse_list_in(json: &str, code: &str) -> Result<(Vec<Work>, Option<usize>), String> {
    let value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(error.to_string());
    }
    let docs =
        value.get("docs").or_else(|| value.get("works")).and_then(Value::as_array).ok_or("no books")?;
    let works: Vec<Work> = docs.iter().filter_map(|d| work(d, code)).collect();
    let found = value.get("numFound").and_then(Value::as_u64).map(|n| n as usize);
    Ok((works, found))
}

fn work(doc: &Value, code: &str) -> Option<Work> {
    let text = |v: &Value| v.as_str().map(compose);
    let first = |name: &str| doc.get(name).and_then(Value::as_array).and_then(|a| a.first()).and_then(text);
    let key = doc.get("key").and_then(text)?;
    let original = tidy(&doc.get("title").and_then(text)?);
    let edition =
        doc.get("editions").and_then(|e| e.get("docs")).and_then(Value::as_array).and_then(|d| d.first());
    let readable = edition.is_some_and(|e| {
        e.get("language")
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|l| l.as_str() == Some(code)))
    });
    let title = match edition.and_then(|e| e.get("title")).and_then(text).map(|t| tidy(&t)) {
        Some(t) if readable => t,
        // Better a translation's title in letters the reader knows than
        // the original's in Cyrillic or Greek.
        Some(t) if !latin(&original) && latin(&t) => t,
        _ => original.clone(),
    };
    let cover = match edition.and_then(|e| e.get("cover_i")).and_then(Value::as_u64) {
        Some(c) if readable => Some(c),
        _ => doc.get("cover_i").and_then(Value::as_u64),
    };
    Some(Work {
        key,
        original_title: if title == original { String::new() } else { original },
        title,
        authors: doc
            .get("author_name")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(text).collect())
            .unwrap_or_default(),
        year: doc.get("first_publish_year").and_then(Value::as_i64).map(|y| y as i32),
        cover: cover.filter(|c| *c > 0),
        rating: doc.get("ratings_average").and_then(Value::as_f64).map(|r| r as f32),
        ratings: doc.get("ratings_count").and_then(Value::as_u64).unwrap_or(0) as u32,
        gutenberg: first("id_project_gutenberg"),
        standard_ebooks: first("id_standard_ebooks"),
    })
}

/// Accents written as a letter and a combining mark ("a" and U+0301), as
/// some of Open Library's records have them, made one letter ("á").
pub fn compose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let mark = match c {
            '\u{300}' => 0,
            '\u{301}' => 1,
            '\u{302}' => 2,
            '\u{303}' => 3,
            '\u{308}' => 4,
            '\u{327}' => 5,
            _ => {
                out.push(c);
                continue;
            }
        };
        // Grave, acute, circumflex, tilde, diaeresis, cedilla.
        const TABLE: [(char, [char; 6]); 12] = [
            ('a', ['à', 'á', 'â', 'ã', 'ä', 'a']),
            ('e', ['è', 'é', 'ê', 'e', 'ë', 'e']),
            ('i', ['ì', 'í', 'î', 'i', 'ï', 'i']),
            ('o', ['ò', 'ó', 'ô', 'õ', 'ö', 'o']),
            ('u', ['ù', 'ú', 'û', 'u', 'ü', 'u']),
            ('n', ['n', 'n', 'n', 'ñ', 'n', 'n']),
            ('c', ['c', 'c', 'c', 'c', 'c', 'ç']),
            ('A', ['À', 'Á', 'Â', 'Ã', 'Ä', 'A']),
            ('E', ['È', 'É', 'Ê', 'E', 'Ë', 'E']),
            ('O', ['Ò', 'Ó', 'Ô', 'Õ', 'Ö', 'O']),
            ('U', ['Ù', 'Ú', 'Û', 'U', 'Ü', 'U']),
            ('N', ['N', 'N', 'N', 'Ñ', 'N', 'N']),
        ];
        let base = out.chars().last();
        let composed =
            base.and_then(|b| TABLE.iter().find(|(l, _)| *l == b)).map(|(l, forms)| (*l, forms[mark]));
        match composed {
            Some((letter, form)) if form != letter => {
                out.pop();
                out.push(form);
            }
            _ => out.push(c),
        }
    }
    out
}

/// A title as a book's cover would not shout it: "FICCIONES" becomes
/// "Ficciones".
fn tidy(title: &str) -> String {
    let title = title.trim();
    let letters = title.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 4 || title.chars().any(char::is_lowercase) {
        return title.to_string();
    }
    let mut chars = title.chars();
    chars.next().map_or_else(String::new, |first| first.to_string() + &chars.as_str().to_lowercase())
}

/// The start of a description: its first paragraph, cut at the end of a
/// sentence if it is long. The same text when it is short already.
pub fn opening(description: &str, most: usize) -> String {
    let first = description.split("\n\n").next().unwrap_or(description).trim();
    if first.chars().count() <= most {
        return first.to_string();
    }
    let cut: String = first.chars().take(most).collect();
    match cut.rfind(['.', '!', '?']) {
        Some(end) if end > most / 3 => cut[..=end].to_string(),
        _ => format!("{}…", cut.trim_end()),
    }
}

/// What a work's own page adds: what it is about, and its subjects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    pub description: String,
    pub subjects: Vec<String>,
}

pub fn work_url(key: &str) -> String {
    format!("https://openlibrary.org{key}.json")
}

pub fn parse_details(json: &str) -> Result<Details, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let description = match value.get("description") {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.get("value").and_then(Value::as_str).unwrap_or_default().to_string(),
        None => String::new(),
    };
    // Descriptions often end with a list of links or the source in
    // Markdown: what comes before is enough.
    let description = description
        .split("\r\n----")
        .next()
        .unwrap_or_default()
        .split("\n----")
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    let subjects = value
        .get("subjects")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| s.len() < 40 && !s.contains(':') && !s.contains('='))
                .take(8)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(Details { description, subjects })
}

/// A place to get a book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    pub name: String,
    /// What it offers: "EPUB gratis", "Tienda".
    pub note: String,
    pub url: String,
    pub free: bool,
}

/// Where `work` can be had: its free public-domain editions first, then
/// stores that sell ebooks, searched by title and author. Only legal
/// sources.
pub fn stores(work: &Work, spanish: bool) -> Vec<Store> {
    let t = |es: &str, en: &str| if spanish { es.to_string() } else { en.to_string() };
    let mut stores = Vec::new();
    if let Some(path) = &work.standard_ebooks {
        stores.push(Store {
            name: "Standard Ebooks".into(),
            note: t("EPUB gratis, edición cuidada", "Free EPUB, carefully produced"),
            url: format!("https://standardebooks.org/ebooks/{path}"),
            free: true,
        });
    }
    if let Some(n) = &work.gutenberg {
        stores.push(Store {
            name: "Project Gutenberg".into(),
            note: t("EPUB gratis", "Free EPUB"),
            url: format!("https://www.gutenberg.org/ebooks/{n}"),
            free: true,
        });
    }
    let query = encode(&format!("{} {}", work.title, work.authors.first().map_or("", String::as_str)));
    let shop = t("Tienda de ebooks", "Ebook store");
    stores.extend([
        Store {
            name: "Kobo".into(),
            note: shop.clone(),
            url: format!("https://www.kobo.com/search?query={query}"),
            free: false,
        },
        Store {
            name: "Google Play Libros".into(),
            note: shop.clone(),
            url: format!("https://play.google.com/store/search?q={query}&c=books"),
            free: false,
        },
        Store {
            name: "Smashwords".into(),
            note: t("Autores independientes, sin DRM", "Independent authors, DRM-free"),
            url: format!("https://www.smashwords.com/books/search?query={query}"),
            free: false,
        },
    ]);
    stores.push(Store {
        name: "Open Library".into(),
        note: t("La ficha completa", "The full record"),
        url: format!("https://openlibrary.org{}", work.key),
        free: false,
    });
    stores
}

/// Title and author reduced to what two copies of a book share: lower
/// case, no accents or punctuation, the subtitle dropped, and only the
/// author's last name.
pub fn match_key(title: &str, author: &str) -> String {
    let words = |s: &str| -> Vec<String> {
        compose(s)
            .chars()
            .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
            .map(|c| crate::pages::fold(c.to_lowercase().next().unwrap_or(c)))
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect::<String>()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    };
    let title = title.split([':', '(', '[']).next().unwrap_or(title);
    let title = words(title).join(" ");
    let last = words(author).pop().unwrap_or_default();
    format!("{title}|{last}")
}

/// Answers and covers kept on disk, so that Discover opens at once the
/// next time and asks Open Library again only after a while.
#[derive(Debug, Clone)]
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, url: &str, extension: &str) -> PathBuf {
        self.dir.join(format!("{:016x}.{extension}", fnv(url)))
    }

    /// `url`'s answer, from the disk while it is younger than `fresh`.
    pub fn text(&self, url: &str, fresh: Duration) -> Result<String, String> {
        let path = self.path(url, "json");
        let young = fs::metadata(&path)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < fresh));
        if young && let Ok(text) = fs::read_to_string(&path) {
            return Ok(text);
        }
        match fetch(url) {
            Ok(text) => {
                self.keep(&path, text.as_bytes());
                Ok(text)
            }
            // Offline, an old answer is better than none.
            Err(e) => fs::read_to_string(&path).map_err(|_| e),
        }
    }

    /// `url`'s answer at once from the disk, however old, and whether it
    /// is older than `fresh` and should be asked again with
    /// [`Cache::refresh`]. Without one, asked now.
    pub fn text_quick(&self, url: &str, fresh: Duration) -> Result<(String, bool), String> {
        let path = self.path(url, "json");
        let age = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if let Some(age) = age
            && let Ok(text) = fs::read_to_string(&path)
        {
            return Ok((text, age >= fresh));
        }
        self.text(url, fresh).map(|text| (text, false))
    }

    /// Asks for `url` again and keeps the answer, for the next time.
    pub fn refresh(&self, url: &str) {
        match fetch(url) {
            Ok(text) => self.keep(&self.path(url, "json"), text.as_bytes()),
            Err(e) => log::debug!("discover refresh: {e}"),
        }
    }

    /// Whether the cover at `url` is on the disk already.
    pub fn has_cover(&self, url: &str) -> bool {
        self.path(url, "img").exists()
    }

    /// The cover at `url`, at most `height` px tall.
    pub fn cover(&self, url: &str, height: u32) -> Result<Pixels, String> {
        let path = self.path(url, "img");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => {
                let bytes = fetch_bytes(url)?;
                self.keep(&path, &bytes);
                bytes
            }
        };
        let image = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
        // Open Library answers a 1×1 pixel for a cover it does not have.
        if image.width() < 8 || image.height() < 8 {
            return Err("no cover".into());
        }
        let image =
            if image.height() > height { image.resize(height, height, FilterType::Triangle) } else { image };
        let rgba = image.to_rgba8();
        Ok(Pixels { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
    }

    fn keep(&self, path: &Path, bytes: &[u8]) {
        let saved = fs::create_dir_all(&self.dir).and_then(|()| {
            let part = path.with_extension("part");
            fs::write(&part, bytes)?;
            fs::rename(&part, path)
        });
        if let Err(e) = saved {
            log::warn!("discover cache {}: {e}", path.display());
        }
    }

    /// Drops what is older than `age`, so the cache does not grow forever.
    pub fn trim(&self, age: Duration) {
        let Ok(entries) = fs::read_dir(&self.dir) else { return };
        for entry in entries.flatten() {
            let old =
                entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > age));
            if old {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// FNV-1a: a name for a cached file that stays the same from one version
/// of Rust to the next.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// A color for a book while its cover is on its way: muted, one of a few,
/// always the same for the same book.
pub fn placeholder(key: &str) -> [u8; 3] {
    const COLORS: [[u8; 3]; 8] = [
        [0x5b, 0x4a, 0x3a],
        [0x3d, 0x52, 0x4b],
        [0x4a, 0x4d, 0x63],
        [0x6b, 0x45, 0x45],
        [0x52, 0x5a, 0x3e],
        [0x3f, 0x4f, 0x5f],
        [0x66, 0x55, 0x3a],
        [0x58, 0x46, 0x5c],
    ];
    COLORS[(fnv(key) % COLORS.len() as u64) as usize]
}

/// One agent for every request, so that its connections stay open: a
/// cover goes through three servers (Open Library's, then the Internet
/// Archive's), and opening each anew took longer than the picture.
fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .max_idle_connections(32)
            .max_idle_connections_per_host(8)
            .user_agent(USER_AGENT)
            .build()
            .into()
    })
}

/// Fetches `url` as text.
pub fn fetch(url: &str) -> Result<String, String> {
    let mut response = agent().get(url).call().map_err(|e| e.to_string())?;
    response.body_mut().with_config().limit(8 * 1024 * 1024).read_to_string().map_err(|e| e.to_string())
}

/// Fetches `url` as bytes: a cover.
pub fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    let mut response = agent().get(url).call().map_err(|e| e.to_string())?;
    response.body_mut().with_config().limit(4 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())
}

/// Percent-encodes `s` for a query string.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A book that says something about the reader's taste, and how much: a
/// favorite most, then five stars, four, finished, started.
#[derive(Debug, Clone, PartialEq)]
pub struct Taste {
    pub title: String,
    pub author: String,
    pub weight: f32,
}

/// Books to suggest: how many, and how many of each list.
const PICKS: usize = 24;
const BY_EACH: usize = 12;

/// Subjects that say something about a taste, as Open Library names them;
/// a book's subject counts when it holds one of these.
const KINDS: [&str; 34] = [
    "fantasy",
    "science fiction",
    "detective and mystery",
    "mystery",
    "thriller",
    "romance",
    "love stories",
    "horror",
    "ghost stories",
    "historical fiction",
    "short stories",
    "poetry",
    "philosophy",
    "magic realism",
    "magical realism",
    "dystopias",
    "adventure stories",
    "war stories",
    "humorous stories",
    "biography",
    "essays",
    "argentine fiction",
    "mexican fiction",
    "colombian fiction",
    "chilean fiction",
    "latin american fiction",
    "russian fiction",
    "french fiction",
    "japanese fiction",
    "young adult fiction",
    "children's fiction",
    "graphic novels",
    "psychological fiction",
    "mythology",
];

/// Books picked for the reader: first what friends loved or recommended,
/// then more by the authors and of the subjects of the books the reader
/// loved most, one list and the other in turn. Books in `skip` (keys of
/// [`match_key`]: what the reader read, started or has) are left out.
pub fn for_you(
    cache: &Cache,
    spanish: bool,
    taste: &[Taste],
    friends: &[Taste],
    skip: &std::collections::HashSet<String>,
    fresh: Duration,
) -> Result<Vec<Work>, String> {
    use std::collections::{HashMap, HashSet};

    let mut taste: Vec<&Taste> = taste.iter().filter(|t| t.weight > 0.0).collect();
    taste.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    let own: HashSet<String> = taste.iter().map(|t| match_key(&t.title, &t.author)).collect();
    let lookup = |t: &Taste, fields: &str| {
        format!(
            "{SEARCH}?q={}&limit=1&fields={fields}&lang={}",
            encode(&format!("{} {}", t.title, t.author)),
            lang(spanish)
        )
    };

    // What friends loved, found in the catalog for its cover and key.
    let mut lists: Vec<Vec<Work>> = Vec::new();
    let mut failures = 0;
    let mut friends_found = Vec::new();
    for t in friends.iter().take(8) {
        match cache.text(&lookup(t, FIELDS), fresh).and_then(|text| parse_list(&text, spanish)) {
            Ok((works, _)) => friends_found.extend(works.into_iter().take(1)),
            Err(_) => failures += 1,
        }
    }

    // The reader's authors, and the subjects of the books they loved.
    let mut authors: HashMap<String, f32> = HashMap::new();
    for t in &taste {
        let author = t.author.trim();
        if !author.is_empty() {
            *authors.entry(author.to_string()).or_default() += t.weight;
        }
    }
    let mut subjects: HashMap<String, f32> = HashMap::new();
    let mut shared: HashMap<String, usize> = HashMap::new();
    let looked = taste.len().min(5);
    for t in taste.iter().take(5) {
        let Ok(text) = cache.text(&lookup(t, "key,subject"), fresh) else {
            failures += 1;
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
        let Some(list) = value["docs"][0]["subject"].as_array() else { continue };
        // Each kind once a book, however many of its subjects hold it.
        let held: HashSet<&str> = list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_lowercase)
            .flat_map(|subject| KINDS.iter().copied().filter(move |k| subject.contains(k)))
            .collect();
        for kind in held {
            *subjects.entry(kind.to_string()).or_default() += t.weight;
            *shared.entry(kind.to_string()).or_default() += 1;
        }
    }
    let top = |map: HashMap<String, f32>, n: usize| {
        let mut v: Vec<(String, f32)> = map.into_iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.into_iter().take(n).map(|(k, _)| k).collect::<Vec<_>>()
    };
    // A kind of book counts when more than one of the loved ones is of
    // it, unless there is just one.
    subjects.retain(|kind, _| looked < 2 || shared.get(kind).is_some_and(|n| *n >= 2));
    let mut queries: Vec<(String, &str)> = Vec::new();
    for author in top(authors, 3) {
        queries.push((format!("author:\"{}\"", author.replace('"', "")), "readinglog"));
    }
    // The best rated of a kind, and not only the most read; children's
    // books are tagged with the same kinds, and are not what an adult's
    // favorites ask for.
    for subject in top(subjects, 2) {
        queries.push((
            format!(
                "subject:\"{}\" ratings_count:[50 TO *] -subject:\"juvenile fiction\" -subject:\"picture books\"",
                subject.replace('"', "")
            ),
            "rating",
        ));
    }
    log::debug!("for you: {queries:?}");
    for (query, sort) in &queries {
        let url = format!(
            "{SEARCH}?q={}&sort={sort}&limit={BY_EACH}&fields={FIELDS}&lang={}",
            encode(query),
            lang(spanish)
        );
        match cache.text(&url, fresh).and_then(|text| parse_list(&text, spanish)) {
            Ok((works, _)) => lists.push(works),
            Err(_) => failures += 1,
        }
    }
    if failures > 0 && lists.is_empty() && friends_found.is_empty() {
        return Err("Open Library did not answer".into());
    }

    // Friends' first, then each list in turn.
    let mut picked: Vec<Work> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut take = |work: Work, picked: &mut Vec<Work>| {
        let keys = work.match_keys();
        if keys.iter().any(|k| skip.contains(k) || own.contains(k) || seen.contains(k)) {
            return;
        }
        seen.extend(keys);
        picked.push(work);
    };
    for work in friends_found {
        take(work, &mut picked);
    }
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for list in &lists {
            if let Some(work) = list.get(i) {
                take(work.clone(), &mut picked);
            }
        }
    }
    picked.truncate(PICKS);
    Ok(picked)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH_ANSWER: &str = r#"{"numFound": 221, "docs": [
        {"key": "/works/OL1W", "title": "Project Hail Mary", "author_name": ["Andy Weir"],
         "first_publish_year": 2021, "cover_i": 11200092, "ratings_average": 4.5, "ratings_count": 120,
         "editions": {"docs": [{"title": "Proyecto Hail Mary", "cover_i": 555, "language": ["spa"]}]}},
        {"key": "/works/OL2W", "title": "Dracula", "author_name": ["Bram Stoker"],
         "id_project_gutenberg": ["345"], "id_standard_ebooks": ["bram-stoker/dracula"],
         "editions": {"docs": [{"title": "Drakula", "language": ["fin"]}]}},
        {"title": "No key, left out"}
    ]}"#;

    #[test]
    fn an_answer_gives_its_books_with_spanish_titles_when_there_are() {
        let (works, found) = parse_list(SEARCH_ANSWER, true).unwrap();
        assert_eq!(found, Some(221));
        assert_eq!(works.len(), 2);
        assert_eq!(works[0].title, "Proyecto Hail Mary");
        assert_eq!(works[0].original_title, "Project Hail Mary");
        assert_eq!(works[0].cover, Some(555));
        assert_eq!(works[0].rating, Some(4.5));
        assert!(!works[0].free());
        // A Finnish edition is no help to a Spanish reader.
        assert_eq!(works[1].title, "Dracula");
        assert!(works[1].free());
        assert_eq!(
            works[1].cover_url().as_deref(),
            Some("https://www.gutenberg.org/cache/epub/345/pg345.cover.medium.jpg")
        );
        assert!(works[0].cover_url().unwrap().ends_with("/b/id/555-M.jpg?default=false"));
        // In English, the work's own title.
        let (works, _) = parse_list(SEARCH_ANSWER, false).unwrap();
        assert_eq!(works[0].title, "Project Hail Mary");
        assert_eq!(works[0].cover, Some(11200092));
        let russian = r#"{"docs": [{"key": "/works/OL3W", "title": "Преступление и наказание",
            "editions": {"docs": [{"title": "Crime and Punishment", "language": ["eng"]}]}}]}"#;
        assert_eq!(parse_list(russian, true).unwrap().0[0].title, "Crime and Punishment");
        assert!(parse_list(r#"{"error": "bad query"}"#, true).is_err());
    }

    #[test]
    fn free_books_come_first_among_the_places_to_get_them() {
        let (works, _) = parse_list(SEARCH_ANSWER, true).unwrap();
        let places = stores(&works[1], true);
        assert_eq!(places[0].name, "Standard Ebooks");
        assert_eq!(places[1].url, "https://www.gutenberg.org/ebooks/345");
        assert!(places[0].free && places[1].free && !places[2].free);
        assert!(
            places
                .iter()
                .any(|s| s.url.starts_with("https://www.kobo.com/search?query=Dracula%20Bram%20Stoker"))
        );
        assert_eq!(stores(&works[0], true).iter().filter(|s| s.free).count(), 0);
    }

    #[test]
    fn requests_filter_free_books_and_ask_for_spanish_editions() {
        let free = Filters { free: true, ..Filters::default() };
        let any = Filters::default();
        let url = Shelf::Subject(0).url(true, &free, 0, 20, 2026);
        assert!(url.contains("q=subject%3A%22fantasy%22%20AND%20%28id_project_gutenberg"), "{url}");
        assert!(url.contains("&sort=readinglog") && url.ends_with("&lang=es"), "{url}");
        assert!(
            Shelf::Trending
                .url(false, &any, 40, 20, 2026)
                .starts_with("https://openlibrary.org/trending/weekly.json?limit=20&page=3")
        );
        assert!(Shelf::Trending.url(false, &free, 0, 20, 2026).contains("sort=trending"));
        assert!(Shelf::New.url(false, &any, 0, 20, 2026).contains("first_publish_year%3A%5B2023"));
        let search = Shelf::Search("el principito".into()).url(true, &any, 40, 20, 2026);
        assert!(search.contains("q=el%20principito&limit=20&offset=40"), "{search}");
        assert_eq!(Shelf::rows(true, &any).len(), Shelf::rows(false, &any).len() + 1);
        assert!(!Shelf::rows(true, &free).contains(&Shelf::New));
    }

    #[test]
    fn filters_narrow_every_request() {
        // French books of the 19th century, short, the best rated first.
        let filters = Filters { language: 3, era: 4, length: 1, sort: 2, ..Filters::default() };
        let url = Shelf::Subject(2).url(true, &filters, 0, 20, 2026);
        let query = "subject%3A%22mystery%22%20AND%20ratings_count%3A%5B10%20TO%20%2A%5D%20AND%20\
                     language%3Afre%20AND%20first_publish_year%3A%5B1800%20TO%201899%5D%20AND%20\
                     number_of_pages_median%3A%5B1%20TO%20199%5D";
        assert!(url.contains(query), "{url}");
        assert!(url.contains("&sort=rating&") && url.ends_with("&lang=fr"), "{url}");
        // The weekly list can't be narrowed: the search's trending order is.
        let trending = Shelf::Trending.url(false, &filters, 0, 20, 2026);
        assert!(trending.starts_with(SEARCH) && trending.contains("language%3Afre"), "{trending}");
        let oldest = Filters { sort: 4, ..Filters::default() };
        let trending = Shelf::Trending.url(false, &oldest, 0, 20, 2026);
        assert!(trending.contains("readinglog_count") && trending.contains("&sort=old&"), "{trending}");
        let newest = Filters { sort: 3, ..Filters::default() };
        assert!(Shelf::Subject(0).url(false, &newest, 0, 20, 2026).contains("%5B%2A%20TO%202026%5D"));
        let recent = Filters { era: 1, ..Filters::default() };
        assert!(Shelf::Search("x".into()).url(false, &recent, 0, 20, 2026).contains("%5B2021%20TO%20%2A%5D"));
        // With a language or a time chosen, no rows of them apart.
        assert!(!Shelf::rows(true, &filters).contains(&Shelf::Spanish));
        assert!(!Shelf::rows(true, &filters).contains(&Shelf::New));
        assert_eq!(filters.reads_in(true), ("fre", "fr"));
        assert_eq!(Filters::default().reads_in(true), ("spa", "es"));
    }

    #[test]
    fn a_library_book_matches_its_work() {
        assert_eq!(
            match_key("Cien años de soledad: edición conmemorativa", "Gabriel García Márquez"),
            match_key("Cien Años de Soledad", "García Márquez")
        );
        let (works, _) = parse_list(SEARCH_ANSWER, true).unwrap();
        assert!(works[0].match_keys().contains(&match_key("Project Hail Mary", "Andy Weir")));
    }

    #[test]
    fn titles_stop_shouting_and_descriptions_open_short() {
        assert_eq!(tidy("FICCIONES"), "Ficciones");
        assert_eq!(compose("Pa\u{301}ramo, Bronte\u{308}, An\u{303}o"), "Páramo, Brontë, Año");
        assert_eq!(match_key("Pa\u{301}ramo", "Rulfo"), match_key("Páramo", "Rulfo"));
        assert_eq!(tidy("IT"), "IT");
        assert_eq!(tidy("El Aleph"), "El Aleph");
        assert_eq!(opening("One. Two.\n\nThree.", 100), "One. Two.");
        assert_eq!(opening("First sentence here. Second one is long", 30), "First sentence here.");
        assert_eq!(opening("no stops at all in this text", 10), "no stops a…");
    }

    #[test]
    fn details_drop_the_trailing_links() {
        let d = parse_details(
            r#"{"description": {"type": "/type/text", "value": "A whale.\r\n----------\nSee also: [x](y)"},
                "subjects": ["Whaling", "Fiction", "nyt:bestseller=2020", "Sea stories"]}"#,
        )
        .unwrap();
        assert_eq!(d.description, "A whale.");
        assert_eq!(d.subjects, ["Whaling", "Fiction", "Sea stories"]);
    }

    #[test]
    fn the_cache_keeps_answers_by_their_address() {
        let dir = std::env::temp_dir().join(format!("colophon-discover-{}", std::process::id()));
        let cache = Cache::new(&dir);
        let url = "https://openlibrary.org/search.json?q=x";
        cache.keep(&cache.path(url, "json"), br#"{"docs": []}"#);
        assert_eq!(cache.text(url, Duration::from_secs(60)).unwrap(), r#"{"docs": []}"#);
        // An old answer comes at once all the same, said to be old.
        assert_eq!(
            cache.text_quick(url, Duration::from_secs(60)).unwrap(),
            (r#"{"docs": []}"#.into(), false)
        );
        assert!(cache.text_quick(url, Duration::ZERO).unwrap().1);
        assert_ne!(cache.path(url, "json"), cache.path("https://openlibrary.org/search.json?q=y", "json"));
        cache.trim(Duration::ZERO);
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        let _ = fs::remove_dir_all(dir);
    }

    /// Asks Open Library for every row: run with `--ignored` when online.
    #[test]
    #[ignore]
    fn every_row_finds_books() {
        for spanish in [true, false] {
            for free in [false, true] {
                let filters = Filters { free, ..Filters::default() };
                for shelf in Shelf::rows(spanish, &filters) {
                    let url = shelf.url(spanish, &filters, 0, 12, 2026);
                    let (works, found) = parse_list(&fetch(&url).unwrap(), spanish).unwrap();
                    println!(
                        "{:>9?} {:<28} free={free} {}",
                        found,
                        shelf.title(spanish),
                        works.iter().take(3).map(|w| w.title.as_str()).collect::<Vec<_>>().join(" · ")
                    );
                    assert!(!works.is_empty(), "{url}");
                }
            }
        }
        let details = parse_details(&fetch(&work_url("/works/OL27448W")).unwrap()).unwrap();
        assert!(!details.description.is_empty());
    }

    #[test]
    #[ignore = "asks Open Library"]
    fn picks_books_like_the_ones_loved() {
        let dir = std::env::temp_dir().join(format!("colophon-foryou-{}", std::process::id()));
        let cache = Cache::new(&dir);
        let taste = [
            Taste { title: "Ficciones".into(), author: "Jorge Luis Borges".into(), weight: 5.0 },
            Taste { title: "Rayuela".into(), author: "Julio Cortázar".into(), weight: 4.0 },
        ];
        let friends = [Taste { title: "Pedro Páramo".into(), author: "Juan Rulfo".into(), weight: 3.0 }];
        let skip = std::collections::HashSet::from([match_key("El Aleph", "Jorge Luis Borges")]);
        let picks = for_you(&cache, true, &taste, &friends, &skip, Duration::from_secs(60)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        for w in &picks {
            println!("{} · {}", w.title, w.author());
        }
        assert!(picks.len() >= 8);
        assert_eq!(picks[0].match_keys()[0], match_key("Pedro Páramo", "Juan Rulfo"));
        assert!(picks.iter().all(|w| !w.match_keys().iter().any(|k| skip.contains(k))));
        assert!(!picks.iter().any(|w| w.title == "Ficciones"));
    }
}
