//! The reader's own library: the EPUBs they imported, copied into
//! Colophon's data folder so they stay readable wherever the originals go.
//!
//! `library.tsv` lists them, one per line: key, when it was added, language,
//! title and author. The key is a hash of the file, so the same book
//! imported twice is one book, and it names the copy (`books/<key>.epub`),
//! its thumbnail and its lines in the reading journal.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use colophon_spike_ui::catalog::{self, Book, Kind, Source};
use sha2::{Digest, Sha256};

/// Where Colophon keeps the reader's library, journal and settings:
/// `%APPDATA%\Colophon` on Windows, `$XDG_DATA_HOME/colophon` (or
/// `~/.local/share/colophon`) elsewhere.
pub fn data_dir() -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("APPDATA")
    {
        return PathBuf::from(appdata).join("Colophon");
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("colophon")
}

/// One line of the index.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    key: String,
    added: u64,
    language: &'static str,
    title: String,
    author: String,
}

/// The kinds of file the import dialog offers: EPUB and the formats that
/// become one on the way in.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub const BOOK_EXTENSIONS: &[&str] = &[
    "epub", "txt", "md", "markdown", "html", "htm", "xhtml", "fb2", "zip", "docx", "odt", "rtf", "mobi",
    "prc", "azw", "azw3", "kf8", "pdb", "cbz", "cbr", "cb7", "cbt", "pdf",
];

/// The kinds of file the library keeps as they came, by their extension.
const KEPT: &[&str] =
    &["cbz", "cbr", "cb7", "cbt", "pdf", "m4b", "m4a", "mp3", "ogg", "oga", "opus", "aac", "flac", "wav"];

/// What came of importing one file.
#[derive(Debug)]
pub enum Imported {
    /// A new book, at the end of the library, and the file it came from.
    Added(Book, PathBuf),
    /// The library already had it.
    AlreadyThere,
    /// Not an EPUB Colophon can read, or it could not be copied.
    Failed(PathBuf, String),
    /// Locked with DRM (the scheme's name): left out, never copied.
    Locked(PathBuf, String),
}

#[derive(Debug, Clone)]
pub struct Library {
    dir: PathBuf,
}

impl Library {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn index(&self) -> PathBuf {
        self.dir.join("library.tsv")
    }

    /// The copy of the book with `key`: an EPUB, or a file kept as it came
    /// (a comic, a PDF, an audiobook).
    fn book_path(&self, key: &str) -> PathBuf {
        let books = self.dir.join("books");
        let epub = books.join(format!("{key}.epub"));
        if epub.is_file() {
            return epub;
        }
        KEPT.iter().map(|ext| books.join(format!("{key}.{ext}"))).find(|p| p.is_file()).unwrap_or(epub)
    }

    /// The library's books, in the order they were added. A book whose
    /// file went missing is left out, and stays in the index.
    pub fn books(&self) -> Vec<Book> {
        self.entries()
            .into_iter()
            .filter(|e| self.book_path(&e.key).is_file())
            .enumerate()
            .map(|(id, e)| self.book(id, e))
            .collect()
    }

    fn book(&self, id: usize, e: Entry) -> Book {
        Book {
            id,
            source: Source::Epub(self.book_path(&e.key)),
            key: e.key,
            title: e.title,
            author: e.author,
            year: 0,
            language: e.language,
            progress: 0.0,
        }
    }

    fn entries(&self) -> Vec<Entry> {
        let Ok(text) = fs::read_to_string(self.index()) else { return Vec::new() };
        text.lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let key = fields.next()?.to_string();
                let added = fields.next()?.parse().ok()?;
                let language = if fields.next()? == "es" { "es" } else { "en" };
                let title = fields.next()?.to_string();
                let author = fields.next().unwrap_or_default().to_string();
                (!key.is_empty()).then_some(Entry { key, added, language, title, author })
            })
            .collect()
    }

    fn write(&self, entries: &[Entry]) -> io::Result<()> {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        let mut text = String::from("# Colophon's library: key, added, language, title, author.\n");
        for e in entries {
            text.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                e.key,
                e.added,
                e.language,
                clean(&e.title),
                clean(&e.author)
            ));
        }
        fs::create_dir_all(&self.dir)?;
        // Written whole or not at all.
        let partial = self.index().with_extension("part");
        fs::write(&partial, text)?;
        fs::rename(partial, self.index())
    }

    /// Copies `paths` into the library. EPUBs inside a folder count too.
    /// `first_id` is the place the first new book takes.
    pub fn import(&self, paths: &[PathBuf], first_id: usize) -> Vec<Imported> {
        let mut entries = self.entries();
        let mut results = Vec::new();
        for path in expand(paths) {
            let result = self.import_one(&path, &entries, first_id + results_added(&results));
            if let Imported::Added(book, _) = &result {
                entries.push(Entry {
                    key: book.key.clone(),
                    added: now(),
                    language: book.language,
                    title: book.title.clone(),
                    author: book.author.clone(),
                });
            }
            results.push(result);
        }
        if results_added(&results) > 0
            && let Err(e) = self.write(&entries)
        {
            log::error!("library index: {e}");
        }
        results
    }

    fn import_one(&self, path: &Path, entries: &[Entry], id: usize) -> Imported {
        let failed = |why: String| Imported::Failed(path.to_path_buf(), why);
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => return failed(e.to_string()),
        };
        let key = hex(&Sha256::digest(&bytes)[..12]);
        if entries.iter().any(|e| e.key == key) && self.book_path(&key).is_file() {
            return Imported::AlreadyThere;
        }
        // Comics are kept as they came, once they open.
        if Kind::of(path) == Kind::Comic {
            match colophon_comic::Comic::open(path) {
                Ok(comic) if comic.page_count() > 0 => {}
                Ok(_) => return failed("no pages".into()),
                Err(e) => return failed(e.to_string()),
            }
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("cbz").to_ascii_lowercase();
            return self.keep(path, &bytes, &key, &extension, id);
        }
        // PDFs too, once they open: locked ones stay out.
        if Kind::of(path) == Kind::Pdf {
            match colophon_pdf::Pdf::from_bytes(bytes.clone()) {
                Ok(pdf) if pdf.page_count() > 0 => {}
                Ok(_) => return failed("no pages".into()),
                Err(colophon_pdf::Error::Unsupported(why)) if why.contains("DRM (") => {
                    let scheme = why.split("DRM (").nth(1).and_then(|s| s.split(')').next()).unwrap_or("DRM");
                    return Imported::Locked(path.to_path_buf(), scheme.to_string());
                }
                Err(colophon_pdf::Error::PasswordRequired) => {
                    return failed("the PDF needs a password to open".into());
                }
                Err(e) => return failed(e.to_string()),
            }
            return self.keep(path, &bytes, &key, "pdf", id);
        }
        // Other formats become an EPUB on the way in; the key stays the
        // original file's, so importing it again finds it.
        let bytes = if colophon_convert::format_of(path).is_some() {
            match colophon_convert::convert(path) {
                Ok(converted) => converted.epub,
                Err(colophon_convert::Error::DrmProtected { scheme }) => {
                    return Imported::Locked(path.to_path_buf(), scheme);
                }
                Err(e) => return failed(e.to_string()),
            }
        } else {
            bytes
        };
        // Read before it is copied: what Colophon cannot open stays out.
        match colophon_epub::Book::from_bytes(bytes.clone()) {
            Ok(_) => {}
            Err(colophon_epub::Error::DrmProtected { scheme }) => {
                return Imported::Locked(path.to_path_buf(), scheme);
            }
            Err(e) => return failed(e.to_string()),
        }
        self.keep(path, &bytes, &key, "epub", id)
    }

    /// Copies `bytes`, which came from `path`, into the library as the book
    /// with `key`.
    fn keep(&self, path: &Path, bytes: &[u8], key: &str, extension: &str, id: usize) -> Imported {
        let target = self.dir.join("books").join(format!("{key}.{extension}"));
        let copied = target
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(target.with_extension("part"), bytes))
            .and_then(|()| fs::rename(target.with_extension("part"), &target));
        if let Err(e) = copied {
            return Imported::Failed(path.to_path_buf(), e.to_string());
        }
        let mut book = catalog::from_epub(id, key.to_string(), &target);
        // A file that does not name itself is called as it was.
        if book.title.trim().is_empty() || book.title == key {
            book.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        Imported::Added(book, path.to_path_buf())
    }

    /// When the book with `key` was added, in seconds since 1970.
    pub fn added(&self, key: &str) -> Option<u64> {
        self.entries().into_iter().find(|e| e.key == key).map(|e| e.added)
    }

    /// Puts the EPUB at `path` in place of the book with `key`'s copy. The
    /// book keeps its key, so its progress, notes and place in the library
    /// stay; it takes the new file's title, author and language.
    #[cfg_attr(target_os = "android", allow(dead_code))]
    pub fn replace(&self, key: &str, path: &Path) -> Result<Book, String> {
        let mut entries = self.entries();
        let Some(at) = entries.iter().position(|e| e.key == key) else {
            return Err("not in the library".into());
        };
        match colophon_epub::Book::open(path) {
            Ok(_) => {}
            Err(colophon_epub::Error::DrmProtected { scheme }) => return Err(format!("DRM: {scheme}")),
            Err(e) => return Err(e.to_string()),
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let target = self.book_path(key);
        fs::write(target.with_extension("part"), &bytes)
            .and_then(|()| fs::rename(target.with_extension("part"), &target))
            .map_err(|e| e.to_string())?;
        let mut book = catalog::from_epub(at, key.to_string(), &target);
        if book.title.trim().is_empty() {
            book.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let e = &mut entries[at];
        e.title = book.title.clone();
        e.author = book.author.clone();
        e.language = book.language;
        self.write(&entries).map_err(|e| e.to_string())?;
        Ok(book)
    }

    /// Takes the book with `key` out of the library, and deletes its copy.
    pub fn remove(&self, key: &str) -> io::Result<()> {
        let entries: Vec<Entry> = self.entries().into_iter().filter(|e| e.key != key).collect();
        self.write(&entries)?;
        match fs::remove_file(self.book_path(key)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

fn results_added(results: &[Imported]) -> usize {
    results.iter().filter(|r| matches!(r, Imported::Added(..))).count()
}

/// The files to import: each file named, and the books in each folder
/// named (one level down too), sorted by name.
fn expand(paths: &[PathBuf]) -> Vec<PathBuf> {
    let is_epub = |p: &Path| {
        p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            e.eq_ignore_ascii_case("epub")
                || colophon_convert::Format::from_extension(e).is_some()
                || matches!(Kind::of(p), Kind::Comic | Kind::Pdf)
        })
    };
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut found: Vec<PathBuf> = walk(path, 2).into_iter().filter(|p| is_epub(p)).collect();
            found.sort();
            files.extend(found);
        } else {
            files.push(path.clone());
        }
    }
    files
}

fn walk(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 1 {
                out.extend(walk(&path, depth - 1));
            }
        } else {
            out.push(path);
        }
    }
    out
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus_book() -> Option<PathBuf> {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let books = colophon_spike_ui::device::desktop_books(include_str!("../books.txt"), &repo);
        books.into_iter().next()
    }

    #[test]
    fn imports_once_keeps_the_index_and_removes() {
        let dir = std::env::temp_dir().join(format!("colophon-library-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let library = Library::new(&dir);
        assert!(library.books().is_empty());

        let junk = dir.join("not-a-book.epub");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&junk, b"plain text").unwrap();
        let results = library.import(std::slice::from_ref(&junk), 0);
        assert!(matches!(results[..], [Imported::Failed(..)]));
        assert!(library.books().is_empty());

        // The corpus is downloaded, not committed: without it, the rest
        // has nothing to import.
        let Some(epub) = corpus_book() else {
            let _ = fs::remove_dir_all(&dir);
            return;
        };
        let results = library.import(std::slice::from_ref(&epub), 0);
        let Imported::Added(book, from) = &results[0] else { panic!("{results:?}") };
        assert_eq!(from, &epub);
        assert!(!book.title.is_empty());
        let again = library.import(&[epub], 1);
        assert!(matches!(again[..], [Imported::AlreadyThere]));

        let books = library.books();
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].key, book.key);
        assert_eq!(books[0].title, book.title);
        assert!(books[0].epub().is_some_and(Path::is_file));

        library.remove(&book.key).unwrap();
        assert!(library.books().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folders_bring_their_epubs() {
        let dir = std::env::temp_dir().join(format!("colophon-expand-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("inner")).unwrap();
        for name in ["b.epub", "a.EPUB", "notes.txt", "inner/c.epub"] {
            fs::write(dir.join(name), b"").unwrap();
        }
        let names: Vec<String> = expand(std::slice::from_ref(&dir))
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(names, ["a.EPUB", "b.epub", "inner/c.epub"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
