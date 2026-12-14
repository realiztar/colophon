//! The test library: the bundled public-domain books first, then invented
//! ones up to 500, with titles, authors and covers made up from their number.
//! Nothing in it is a real book but the bundled ones.

use std::path::{Path, PathBuf};

/// How many books the library holds.
pub const LIBRARY_SIZE: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    /// Position in the library, from 0.
    pub id: usize,
    /// What names the book wherever it is in the library: its thumbnail and
    /// its line in the reading journal. For an imported book, a hash of its
    /// file; for the test library, its position.
    pub key: String,
    pub title: String,
    pub author: String,
    pub year: u16,
    /// BCP 47 language tag: "es" or "en".
    pub language: &'static str,
    /// How much of it has been read, from 0 to 1.
    pub progress: f32,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A bundled EPUB file, with its own cover.
    Epub(PathBuf),
    /// An invented book: its cover is drawn from `seed`.
    Invented { seed: u64 },
}

/// What a book's file holds, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Epub,
    /// A comic or manga: CBZ, CBR, CB7, CBT.
    Comic,
    Pdf,
    /// A DjVu document, most often a scanned book: DJVU, DJV.
    Djvu,
    /// An audiobook: M4B, MP3, M4A, OGG and the like, or a folder of them
    /// as the library keeps it (`<key>.audiobook`).
    Audio,
}

impl Kind {
    pub fn of(path: &Path) -> Kind {
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        match extension.as_str() {
            "cbz" | "cbr" | "cb7" | "cbt" => Kind::Comic,
            "pdf" => Kind::Pdf,
            "djvu" | "djv" => Kind::Djvu,
            "m4b" | "m4a" | "mp3" | "ogg" | "oga" | "opus" | "aac" | "flac" | "wav" | "audiobook" => {
                Kind::Audio
            }
            _ => Kind::Epub,
        }
    }
}

impl Book {
    /// What its file holds; the test library's invented books are EPUBs.
    pub fn kind(&self) -> Kind {
        self.epub().map_or(Kind::Epub, Kind::of)
    }

    pub fn is_real(&self) -> bool {
        matches!(self.source, Source::Epub(_))
    }

    pub fn epub(&self) -> Option<&Path> {
        match &self.source {
            Source::Epub(path) => Some(path),
            Source::Invented { .. } => None,
        }
    }

    /// A muted color of its own, shown while its cover loads: HSV with
    /// saturation 0.35 and value 0.55, the hue taken from the book.
    pub fn placeholder(&self) -> (u8, u8, u8) {
        let seed = match self.source {
            Source::Invented { seed } => seed,
            Source::Epub(_) => self.id as u64 * 7919,
        };
        let hue = (seed % 360) as f32;
        let (s, v) = (0.35_f32, 0.55_f32);
        let c = v * s;
        let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
        let (r, g, b) = match (hue / 60.0) as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = v - c;
        let byte = |f: f32| ((f + m) * 255.0).round() as u8;
        (byte(r), byte(g), byte(b))
    }
}

/// The library: one entry per EPUB in `epubs` (in that order), then
/// invented books up to [`LIBRARY_SIZE`]. A book that cannot be opened
/// still gets an entry, named after its file.
pub fn library(epubs: &[PathBuf]) -> Vec<Book> {
    let mut books = Vec::with_capacity(LIBRARY_SIZE.max(epubs.len()));
    for (id, path) in epubs.iter().enumerate() {
        let mut book = from_epub(id, id.to_string(), path);
        book.progress = if id == 0 { 0.12 } else { 0.0 };
        books.push(book);
    }
    for id in books.len()..LIBRARY_SIZE {
        books.push(invented(id));
    }
    books
}

/// What a book's file says about itself: an EPUB's metadata, a comic's
/// ComicInfo. A file that cannot be opened, or says nothing, is named after
/// itself.
pub fn from_epub(id: usize, key: String, path: &Path) -> Book {
    let named = || path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (title, author, language) = match Kind::of(path) {
        Kind::Epub => epub_metadata(path),
        Kind::Comic => match colophon_comic::Comic::open(path) {
            Ok(comic) => {
                let info = comic.info();
                let title = match (&info.series, &info.number, &info.title) {
                    (Some(series), Some(number), _) => format!("{series} #{number}"),
                    (_, _, Some(title)) => title.clone(),
                    (Some(series), None, None) => series.clone(),
                    _ => named(),
                };
                let author = info.writer.clone().or_else(|| info.penciller.clone()).unwrap_or_default();
                let spanish = info.language_iso.as_deref().is_some_and(|l| l.starts_with("es"));
                (title, author, if spanish { "es" } else { "en" })
            }
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                (named(), String::new(), "en")
            }
        },
        Kind::Pdf => match colophon_pdf::Pdf::open(path) {
            Ok(pdf) => {
                let info = pdf.metadata();
                let title = info.title.filter(|t| !t.trim().is_empty()).unwrap_or_else(named);
                (title, info.author.unwrap_or_default(), "en")
            }
            Err(_) => (named(), String::new(), "en"),
        },
        Kind::Djvu => match colophon_djvu::Djvu::open(path) {
            Ok(djvu) => {
                let info = djvu.metadata();
                (info.title.unwrap_or_else(named), info.author.unwrap_or_default(), "en")
            }
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                (named(), String::new(), "en")
            }
        },
        Kind::Audio => match colophon_audio::audiobook::open(path) {
            Ok(book) => {
                let title = Some(book.title).filter(|t| !t.trim().is_empty()).unwrap_or_else(named);
                (title, book.author.unwrap_or_default(), "en")
            }
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                (named(), String::new(), "en")
            }
        },
    };
    Book {
        id,
        key,
        title,
        author,
        year: 0,
        language,
        progress: 0.0,
        source: Source::Epub(path.to_path_buf()),
    }
}

fn epub_metadata(path: &Path) -> (String, String, &'static str) {
    match colophon_epub::Book::open(path) {
        Ok(book) => {
            let metadata = book.metadata();
            let title = metadata.title.clone().unwrap_or_default();
            let author = metadata
                .creators
                .iter()
                .find(|c| c.is_author())
                .or(metadata.creators.first())
                .map(|c| c.name.clone())
                .unwrap_or_default();
            let spanish = metadata.languages.first().is_some_and(|l| l.starts_with("es"));
            let language = if spanish { "es" } else { "en" };
            (title, author, language)
        }
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            (name, String::new(), "en")
        }
    }
}

/// The invented book number `id`: always the same for the same number.
pub fn invented(id: usize) -> Book {
    let mut rng = Rng::new(id as u64);
    let spanish = rng.below(2) == 0;
    let title = if spanish {
        format!("{} {}", pick(&mut rng, NOUNS_ES), pick(&mut rng, COMPLEMENTS_ES))
    } else if rng.below(2) == 0 {
        format!("The {} {}", pick(&mut rng, ADJECTIVES_EN), pick(&mut rng, NOUNS_EN))
    } else {
        format!("{} of the {}", pick(&mut rng, NOUNS_EN), pick(&mut rng, PLACES_EN))
    };
    let author = format!("{} {}", pick(&mut rng, FIRST_NAMES), pick(&mut rng, LAST_NAMES));
    let year = 1700 + rng.below(230) as u16;
    // A third of the library has been started.
    let progress = if rng.below(3) == 0 { rng.below(100) as f32 / 100.0 } else { 0.0 };
    Book {
        id,
        key: id.to_string(),
        title,
        author,
        year,
        language: if spanish { "es" } else { "en" },
        progress,
        source: Source::Invented { seed: rng.next_u64() },
    }
}

fn pick<'a>(rng: &mut Rng, words: &[&'a str]) -> &'a str {
    words[rng.below(words.len() as u64) as usize]
}

/// SplitMix64: small, fast and the same everywhere, which is all the
/// invented library needs.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from 0 to `n` - 1.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }

    /// A number from 0 to 1.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

const NOUNS_ES: &[&str] = &[
    "La casa",
    "El jardín",
    "La sombra",
    "El río",
    "La memoria",
    "El faro",
    "La noche",
    "El viaje",
    "La isla",
    "El silencio",
    "La ciudad",
    "El invierno",
    "La carta",
    "El espejo",
    "La puerta",
    "El camino",
    "La tormenta",
    "El retrato",
    "La biblioteca",
    "El puerto",
    "La niña",
    "El reloj",
];
const COMPLEMENTS_ES: &[&str] = &[
    "de los vientos",
    "del sur",
    "de cristal",
    "de la bahía",
    "sin nombre",
    "de las horas",
    "del olvido",
    "de papel",
    "de la montaña",
    "de los sueños",
    "del norte",
    "de sal",
    "de las lluvias",
    "del alba",
    "de humo",
    "de los espejos",
    "en otoño",
    "junto al mar",
];
const ADJECTIVES_EN: &[&str] = &[
    "Silent",
    "Hidden",
    "Last",
    "Distant",
    "Golden",
    "Broken",
    "Winter",
    "Quiet",
    "Lost",
    "Northern",
    "Paper",
    "Glass",
    "Hollow",
    "Crimson",
    "Wandering",
    "Forgotten",
    "Restless",
];
const NOUNS_EN: &[&str] = &[
    "Harbor",
    "Garden",
    "Lighthouse",
    "River",
    "Letter",
    "Island",
    "Orchard",
    "Mirror",
    "Voyage",
    "Archive",
    "Bridge",
    "Cathedral",
    "Meadow",
    "Station",
    "Tide",
    "Season",
    "Clockmaker",
];
const PLACES_EN: &[&str] =
    &["North", "Valley", "Lowlands", "Moor", "Coast", "Old Town", "Marshes", "Fens", "Headland"];
const FIRST_NAMES: &[&str] = &[
    "Elena", "Tomás", "Lucía", "Martín", "Inés", "Julián", "Clara", "Andrés", "Margaret", "Henry", "Eleanor",
    "Arthur", "Beatrice", "Walter", "Rosa", "Felipe", "Amelia", "Ignacio", "Harriet", "Gabriel", "Dolores",
    "Edmund",
];
const LAST_NAMES: &[&str] = &[
    "Ibarra",
    "Calloway",
    "Montes",
    "Whitfield",
    "Salcedo",
    "Ashdown",
    "Valdés",
    "Pemberton",
    "Ríos",
    "Hartley",
    "Aguirre",
    "Lindqvist",
    "Ferrer",
    "Okafor",
    "Navarro",
    "Bramwell",
    "Quiroga",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invented_books_are_stable_and_varied() {
        assert_eq!(invented(42), invented(42));
        let books = library(&[]);
        assert_eq!(books.len(), LIBRARY_SIZE);
        let titles: std::collections::HashSet<_> = books.iter().map(|b| b.title.as_str()).collect();
        assert!(titles.len() > 300, "only {} distinct titles", titles.len());
        let spanish = books.iter().filter(|b| b.language == "es").count();
        assert!((150..350).contains(&spanish), "{spanish} Spanish books");
        assert!(books.iter().all(|b| (0.0..=1.0).contains(&b.progress)));
        assert!(books.iter().enumerate().all(|(i, b)| b.id == i && !b.is_real()));
    }

    #[test]
    fn missing_epub_gets_an_entry() {
        let books = library(&[PathBuf::from("/nonexistent/some-book.epub")]);
        assert_eq!(books.len(), LIBRARY_SIZE);
        assert_eq!(books[0].title, "some-book");
        assert!(books[0].is_real());
    }

    #[test]
    fn djvu_titles_and_covers() {
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/colophon-djvu/tests/fixtures");
        let book = from_epub(0, "k".into(), &fixtures.join("book.djvu"));
        assert_eq!(book.kind(), Kind::Djvu);
        assert_eq!((book.title.as_str(), book.author.as_str()), ("A Tiny DjVu Book", "Colophon Tests"));
        // No metadata: the file's name.
        let rotated = from_epub(1, "k".into(), &fixtures.join("rotated.djvu"));
        assert_eq!((rotated.title.as_str(), rotated.author.as_str()), ("rotated", ""));
        let cover = crate::cover_hooks::djvu_cover(&fixtures.join("book.djvu")).unwrap();
        assert_eq!((cover.width, cover.height), (1000, 1333));
    }

    #[test]
    fn rng_unit_is_in_range() {
        let mut rng = Rng::new(7);
        for _ in 0..1000 {
            let u = rng.unit();
            assert!((0.0..1.0).contains(&u));
        }
    }
}
