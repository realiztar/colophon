//! Text recognized (OCR) on pages that have none of their own: scans in a
//! PDF without a text layer, DjVu pages without hidden text. Kept per book
//! and put under the book's own text, so that those pages search, select
//! and take highlights as pages with text do.
//!
//! `ocr/<key>.json` in the library's folder keeps a book's pages, so each
//! is recognized once:
//!
//! ```json
//! {"version":1,"pages":{"4":{"lines":[[
//!   {"text":"Call","box":[0.1012,0.0833,0.0711,0.0201],
//!    "edges":[0.1012,0.1213,0.1388,0.1551,0.1723]}
//! ]]}}}
//! ```
//!
//! Pages are counted from 0. Each line is its words, left to right. A
//! word's `box` is x, y, width and height as fractions of the page (the
//! page as shown, not turned or trimmed); `edges` are where each of its
//! characters starts across the page and where the last one ends, also as
//! fractions of the page's width: the box of character `i` runs from
//! `edges[i]` to `edges[i + 1]`, as tall as the word. Numbers keep four
//! decimals. A page recognized with nothing on it has no lines, and is
//! still not recognized again.
//!
//! Search here ignores case and accents: the OCR models read letters
//! without accents, so "canción" finds "cancion". They were trained to put
//! "?" for any letter outside their alphabet (an accented one, mostly), so
//! a "?" touching a letter matches any letter: "rocín" finds "roc?n".

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::pictures::{Pages, Text};

/// The format's version, written in each file.
const VERSION: u32 = 1;

/// Characters of context on each side of a match, for the list of results.
const CONTEXT: usize = 40;

/// The text recognized on a book's pages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Book {
    #[serde(default)]
    pub version: u32,
    /// By page, counted from 0.
    #[serde(default)]
    pub pages: BTreeMap<usize, Page>,
}

impl Default for Book {
    fn default() -> Self {
        Book { version: VERSION, pages: BTreeMap::new() }
    }
}

/// The text recognized on one page.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// In reading order; each line its words, left to right.
    #[serde(default)]
    pub lines: Vec<Vec<Word>>,
}

/// A word and where it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    /// x, y, width and height, as fractions of the page.
    #[serde(rename = "box")]
    pub rect: [f32; 4],
    /// Where each character starts across the page, and where the last
    /// one ends, as fractions of the page's width: one more than the
    /// characters.
    #[serde(default)]
    pub edges: Vec<f32>,
}

/// A fraction with four decimals, as the file keeps it.
fn four(value: f32) -> f32 {
    ((value.clamp(0.0, 1.0) * 10_000.0).round() / 10_000.0).clamp(0.0, 1.0)
}

impl Book {
    /// The book kept in `path`: empty when there is none yet, or it can't
    /// be read.
    pub fn load(path: &Path) -> Book {
        let Ok(text) = std::fs::read_to_string(path) else { return Book::default() };
        match Book::from_json(&text) {
            Ok(book) => book,
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                Book::default()
            }
        }
    }

    pub fn from_json(text: &str) -> Result<Book, String> {
        let book: Book = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if book.version > VERSION {
            return Err(format!("written by a newer Colophon (version {})", book.version));
        }
        Ok(Book { version: VERSION, ..book })
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Writes the book to `path`, by way of a new file put in its place.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.new");
        std::fs::write(&temp, self.to_json())?;
        std::fs::rename(&temp, path)
    }
}

/// One character of a page's text in reading order: a word's letter with
/// its box, or a space or line break put between words and lines.
#[derive(Debug, Clone, Copy)]
struct Letter {
    ch: char,
    rect: Option<[f32; 4]>,
    line: usize,
}

impl Page {
    /// What colophon-ocr found on a page painted whole, not turned.
    pub fn from_ocr(page: &colophon_ocr::Page) -> Page {
        Page::from_lines(page.width, &page.lines)
    }

    /// Lines colophon-ocr found on a picture `width` pixels wide.
    fn from_lines(width: u32, lines: &[colophon_ocr::Line]) -> Page {
        let width = width.max(1) as f32;
        let lines = lines
            .iter()
            .map(|line| {
                line.words
                    .iter()
                    .map(|word| {
                        let f = &word.frac;
                        let mut edges: Vec<f32> = word.chars.iter().map(|c| four(c.x / width)).collect();
                        if let Some(last) = word.chars.last() {
                            edges.push(four(last.right() / width));
                        }
                        Word {
                            text: word.text.clone(),
                            rect: [four(f.x), four(f.y), four(f.width), four(f.height)],
                            edges,
                        }
                    })
                    .collect()
            })
            .collect();
        Page { lines }
    }

    pub fn word_count(&self) -> usize {
        self.lines.iter().map(Vec::len).sum()
    }

    /// The plain text: words joined by spaces, lines by line breaks.
    #[cfg(test)]
    fn text(&self) -> String {
        self.letters().iter().map(|l| l.ch).collect()
    }

    fn letters(&self) -> Vec<Letter> {
        let mut out = Vec::new();
        for (l, line) in self.lines.iter().enumerate() {
            if l > 0 {
                out.push(Letter { ch: '\n', rect: None, line: l - 1 });
            }
            for (w, word) in line.iter().enumerate() {
                if w > 0 {
                    out.push(Letter { ch: ' ', rect: None, line: l });
                }
                let count = word.text.chars().count();
                for (i, ch) in word.text.chars().enumerate() {
                    out.push(Letter { ch, rect: Some(word.char_box(i, count)), line: l });
                }
            }
        }
        out
    }

    /// The matches of `query`, as ranges of `letters`.
    fn find(letters: &[Letter], query: &str) -> Vec<(usize, usize)> {
        let needle = fold_query(query);
        if needle.is_empty() {
            return Vec::new();
        }
        let chars: Vec<char> = letters.iter().map(|l| l.ch).collect();
        let (hay, src) = normalize(&chars);
        let mut found = Vec::new();
        let mut i = 0;
        while i + needle.len() <= hay.len() {
            let end = i + needle.len();
            if needle.iter().enumerate().all(|(k, &c)| same(&hay, i + k, c)) {
                found.push((src[i], src[end - 1] + 1));
                i = end;
            } else {
                i += 1;
            }
        }
        found
    }

    /// The matches of `query` on the page, each with some words around it,
    /// for the list of results.
    pub fn search(&self, query: &str) -> Vec<String> {
        let letters = self.letters();
        let chars: Vec<char> = letters.iter().map(|l| l.ch).collect();
        Page::find(&letters, query)
            .into_iter()
            .map(|(start, end)| {
                // Whole words around the match.
                let mut from = start.saturating_sub(CONTEXT);
                if from > 0 {
                    from = (from..start).find(|&i| chars[i].is_whitespace()).unwrap_or(start);
                }
                let mut to = (end + CONTEXT).min(chars.len());
                if to < chars.len() {
                    to = (end..to).rev().find(|&i| chars[i].is_whitespace()).unwrap_or(end);
                }
                format!("…{}…", display(&chars[from..to]))
            })
            .collect()
    }

    /// Where `query`'s matches are, as fractions of the page: a box for
    /// each line a match spans.
    pub fn boxes(&self, query: &str) -> Vec<[f32; 4]> {
        let letters = self.letters();
        Page::find(&letters, query)
            .into_iter()
            .flat_map(|(start, end)| line_boxes(&letters[start..end]))
            .collect()
    }

    /// The text from the letter nearest `from` to the letter nearest `to`
    /// (fractions of the page), in reading order, and a box for each line
    /// it covers.
    pub fn select(&self, from: (f32, f32), to: (f32, f32)) -> (String, Vec<[f32; 4]>) {
        let letters = self.letters();
        let nearest = |(x, y): (f32, f32)| -> Option<usize> {
            let away = |r: &[f32; 4]| {
                let dx = (r[0] - x).max(x - (r[0] + r[2])).max(0.0);
                let dy = (r[1] - y).max(y - (r[1] + r[3])).max(0.0);
                // A letter on the same line wins over one just above or
                // below.
                dx * dx + (dy * 4.0) * (dy * 4.0)
            };
            let mut best: Option<(usize, f32)> = None;
            for (at, letter) in letters.iter().enumerate() {
                let Some(rect) = &letter.rect else { continue };
                let d = away(rect);
                if best.is_none_or(|(_, b)| d < b) {
                    best = Some((at, d));
                }
            }
            best.map(|(at, _)| at)
        };
        let (Some(a), Some(b)) = (nearest(from), nearest(to)) else { return Default::default() };
        let (first, last) = (a.min(b), a.max(b));
        let picked = &letters[first..=last];
        (picked.iter().map(|l| l.ch).collect(), line_boxes(picked))
    }
}

/// Whether the folded page text has `c` at `at`: the same character, or a
/// "?" in a word, where the models met a letter they don't know.
fn same(hay: &[char], at: usize, c: char) -> bool {
    let h = hay[at];
    h == c
        || (h == '?'
            && c.is_alphabetic()
            && ((at > 0 && hay[at - 1].is_alphanumeric())
                || hay.get(at + 1).is_some_and(|n| n.is_alphanumeric())))
}

/// The union of the letters' boxes on each line they are on, in order.
fn line_boxes(letters: &[Letter]) -> Vec<[f32; 4]> {
    let mut boxes: Vec<(usize, [f32; 4])> = Vec::new();
    for letter in letters {
        let Some(r) = letter.rect else { continue };
        match boxes.last_mut() {
            Some((line, acc)) if *line == letter.line => *acc = union(acc, &r),
            _ => boxes.push((letter.line, r)),
        }
    }
    boxes.into_iter().map(|(_, r)| r).collect()
}

fn union(a: &[f32; 4], b: &[f32; 4]) -> [f32; 4] {
    let x = a[0].min(b[0]);
    let y = a[1].min(b[1]);
    let right = (a[0] + a[2]).max(b[0] + b[2]);
    let bottom = (a[1] + a[3]).max(b[1] + b[3]);
    [x, y, right - x, bottom - y]
}

impl Word {
    /// The box of character `i` of `count`: from its edge to the next, as
    /// tall as the word; an equal share of the word when the edges don't
    /// add up.
    fn char_box(&self, i: usize, count: usize) -> [f32; 4] {
        let [x, y, width, height] = self.rect;
        let (left, right) = match (self.edges.get(i), self.edges.get(i + 1)) {
            (Some(&a), Some(&b)) if self.edges.len() == count + 1 && b >= a => (a, b),
            _ => {
                let share = width / count.max(1) as f32;
                (x + share * i as f32, x + share * (i + 1) as f32)
            }
        };
        [left, y, right - left, height]
    }
}

/// Letters with accents and other marks as the plain letters the OCR
/// models read in their place (lowercase).
fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĳ' => "ij",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' => "n",
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'þ' => "th",
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        // Typographic quotes and dashes, as typed on a keyboard.
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' => "'",
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' | '«' | '»' => "\"",
        '\u{2010}'..='\u{2015}' | '\u{2212}' => "-",
        _ => return None,
    })
}

/// `c` as search compares it: lowercase, without accents. Combining marks
/// (an accent typed apart from its letter) are dropped.
fn fold(c: char, out: &mut impl FnMut(char)) {
    if c.is_ascii() {
        out(c.to_ascii_lowercase());
        return;
    }
    for lower in c.to_lowercase() {
        if ('\u{0300}'..='\u{036F}').contains(&lower) {
            continue;
        }
        match plain(lower) {
            Some(text) => text.chars().for_each(&mut *out),
            None => out(lower),
        }
    }
}

/// A query folded for matching, its white space as single spaces.
fn fold_query(query: &str) -> Vec<char> {
    let (folded, _) = normalize(&query.chars().collect::<Vec<_>>());
    let text: String = folded.into_iter().collect();
    text.trim().chars().collect()
}

/// Characters folded for matching, each with the index of the character
/// it came from. White space collapses to one space, none at the start;
/// a hyphen ending a line before a lowercase letter goes away with the
/// line break, so "exam-" and "ple" on the next line match "example".
fn normalize(chars: &[char]) -> (Vec<char>, Vec<usize>) {
    let mut out = Vec::with_capacity(chars.len());
    let mut src = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if joins(chars, i) {
            i += 2;
            continue;
        }
        if c.is_whitespace() {
            if out.last().is_some_and(|&l| l != ' ') {
                out.push(' ');
                src.push(i);
            }
        } else {
            fold(c, &mut |f| {
                out.push(f);
                src.push(i);
            });
        }
        i += 1;
    }
    (out, src)
}

/// Whether the character at `i` is a hyphen ending a line, between a
/// letter and a lowercase letter: a word broken across lines.
fn joins(chars: &[char], i: usize) -> bool {
    matches!(chars[i], '-' | '\u{2010}')
        && chars.get(i + 1) == Some(&'\n')
        && i > 0
        && chars[i - 1].is_alphabetic()
        && chars.get(i + 2).is_some_and(|n| n.is_lowercase())
}

/// Text for the list of results: white space as single spaces, words
/// broken across lines whole again.
fn display(chars: &[char]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if joins(chars, i) {
            i += 2;
            continue;
        }
        let c = chars[i];
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        i += 1;
    }
    out.trim_end().to_string()
}

/// The text recognized in the open book, shared by the thread that paints
/// and searches its pages and the one that recognizes them.
pub type Shared = Arc<RwLock<Book>>;

pub fn read(shared: &Shared) -> RwLockReadGuard<'_, Book> {
    shared.read().unwrap_or_else(|e| e.into_inner())
}

pub fn write(shared: &Shared) -> RwLockWriteGuard<'_, Book> {
    shared.write().unwrap_or_else(|e| e.into_inner())
}

/// A book of pages with text (a PDF, a DjVu document), with the text
/// recognized on the pages that have none of their own put in.
pub struct WithRecognized {
    inner: Box<dyn Pages>,
    book: Shared,
    /// Whether each page asked about has text of its own: finding out
    /// reads the page.
    own: RefCell<HashMap<usize, bool>>,
}

impl WithRecognized {
    pub fn new(inner: Box<dyn Pages>, book: Shared) -> WithRecognized {
        WithRecognized { inner, book, own: RefCell::new(HashMap::new()) }
    }

    /// Whether page `index` has text of its own, recognized or not.
    fn own_text(&self, index: usize) -> bool {
        if let Some(&known) = self.own.borrow().get(&index) {
            return known;
        }
        let has = self.inner.text().is_none_or(|t| t.has_text(index));
        self.own.borrow_mut().insert(index, has);
        has
    }
}

impl Pages for WithRecognized {
    fn count(&self) -> usize {
        self.inner.count()
    }
    fn size(&self, index: usize) -> (u32, u32) {
        self.inner.size(index)
    }
    fn paint(&self, index: usize, width: u32, height: u32) -> Option<RgbaImage> {
        self.inner.paint(index, width, height)
    }
    fn is_double(&self, index: usize) -> bool {
        self.inner.is_double(index)
    }
    fn panels(&self, page: &RgbaImage, rtl: bool) -> Vec<(u32, u32, u32, u32)> {
        self.inner.panels(page, rtl)
    }
    fn text(&self) -> Option<&dyn Text> {
        self.inner.text().map(|_| self as &dyn Text)
    }
}

impl Text for WithRecognized {
    fn search(&self, query: &str, limit: usize) -> Vec<(usize, String)> {
        let Some(inner) = self.inner.text() else { return Vec::new() };
        let book = read(&self.book);
        let mut hits: Vec<(usize, String)> = inner
            .search(query, limit)
            .into_iter()
            .filter(|(page, _)| !book.pages.contains_key(page))
            .collect();
        for (&index, page) in &book.pages {
            hits.extend(page.search(query).into_iter().map(|text| (index, text)));
        }
        // By page; on a page, in the order found.
        hits.sort_by_key(|(page, _)| *page);
        hits.truncate(limit);
        hits
    }

    fn boxes(&self, index: usize, query: &str) -> Vec<[f32; 4]> {
        if let Some(page) = read(&self.book).pages.get(&index) {
            return page.boxes(query);
        }
        self.inner.text().map(|t| t.boxes(index, query)).unwrap_or_default()
    }

    fn select(&self, index: usize, from: (f32, f32), to: (f32, f32)) -> (String, Vec<[f32; 4]>) {
        if let Some(page) = read(&self.book).pages.get(&index) {
            return page.select(from, to);
        }
        self.inner.text().map(|t| t.select(index, from, to)).unwrap_or_default()
    }

    fn has_text(&self, index: usize) -> bool {
        read(&self.book).pages.contains_key(&index) || self.own_text(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A word of `text` from `x` on a line at `y`, each letter 0.01 wide
    /// and the line 0.02 tall.
    fn word(text: &str, x: f32, y: f32) -> Word {
        let n = text.chars().count();
        Word {
            text: text.into(),
            rect: [four(x), four(y), four(0.01 * n as f32), 0.02],
            edges: (0..=n).map(|i| four(x + 0.01 * i as f32)).collect(),
        }
    }

    /// A page of lines of words, each word 0.01 a letter with a gap of
    /// one letter between words, lines 0.03 apart.
    fn page(lines: &[&str]) -> Page {
        Page {
            lines: lines
                .iter()
                .enumerate()
                .map(|(l, line)| {
                    let mut x = 0.1;
                    line.split(' ')
                        .map(|w| {
                            let made = word(w, x, 0.1 + 0.03 * l as f32);
                            x += 0.01 * (w.chars().count() + 1) as f32;
                            made
                        })
                        .collect()
                })
                .collect(),
        }
    }

    fn close(a: &[f32; 4], b: &[f32; 4]) -> bool {
        a.iter().zip(b).all(|(p, q)| (p - q).abs() < 1e-4)
    }

    #[test]
    fn the_file_keeps_words_and_character_boxes_as_fractions() {
        let mut book = Book::default();
        book.pages.insert(4, page(&["Call me", "Ishmael."]));
        book.pages.insert(7, Page::default());
        let json = book.to_json();
        assert!(json.starts_with(r#"{"version":1,"pages":{"4":{"lines":[[{"text":"Call","box":[0.1,0.1,0.04,0.02],"edges":[0.1,0.11,0.12,0.13,0.14]}"#), "{json}");
        // A page with nothing on it is kept: it is not recognized again.
        assert!(json.ends_with(r#""7":{"lines":[]}}}"#), "{json}");
        let back = Book::from_json(&json).unwrap();
        assert_eq!(back, book);
        assert_eq!(back.pages[&4].text(), "Call me\nIshmael.");
        assert_eq!(back.pages[&4].word_count(), 3);
    }

    #[test]
    fn files_that_dont_fit_read_as_nothing() {
        assert!(Book::from_json("{").is_err());
        assert!(Book::from_json(r#"{"version":9,"pages":{}}"#).is_err());
        // Missing fields take their defaults; a word without edges still
        // has character boxes.
        let book =
            Book::from_json(r#"{"pages":{"0":{"lines":[[{"text":"ab","box":[0,0,0.2,0.1]}]]}}}"#).unwrap();
        assert_eq!(book.version, VERSION);
        let (text, boxes) = book.pages[&0].select((0.15, 0.05), (0.19, 0.05));
        assert_eq!(text, "b");
        assert!(close(&boxes[0], &[0.1, 0.0, 0.1, 0.1]), "{boxes:?}");

        let dir = std::env::temp_dir().join(format!("colophon-ocr-test-{}", std::process::id()));
        let path = dir.join("ocr/book.json");
        assert_eq!(Book::load(&path), Book::default());
        let mut book = Book::default();
        book.pages.insert(0, page(&["kept"]));
        book.save(&path).unwrap();
        assert_eq!(Book::load(&path), book);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn from_what_ocr_found() {
        use colophon_ocr::Rect;
        let frac = Rect::new(0.1, 0.1, 0.1, 0.2);
        let lines = [colophon_ocr::Line {
            text: "ab".into(),
            rect: Rect::new(20.0, 10.0, 20.0, 20.0),
            frac,
            words: vec![colophon_ocr::Word {
                text: "ab".into(),
                rect: Rect::new(20.0, 10.0, 20.0, 20.0),
                frac,
                chars: vec![Rect::new(20.0, 10.0, 12.0, 20.0), Rect::new(32.0, 10.0, 8.0, 20.0)],
                range: 0..2,
            }],
        }];
        let page = Page::from_lines(200, &lines);
        assert_eq!(page.lines[0][0].edges, [0.1, 0.16, 0.2]);
        assert_eq!(page.lines[0][0].rect, [0.1, 0.1, 0.1, 0.2]);
        assert_eq!(page.text(), "ab");
    }

    #[test]
    fn search_ignores_accents_and_case() {
        let p = page(&["La cancion del NINO", "y el Ano nuevo"]);
        assert_eq!(p.boxes("canción").len(), 1);
        assert_eq!(p.boxes("Niño").len(), 1);
        assert_eq!(p.boxes("AÑO").len(), 1);
        assert_eq!(p.boxes("cancion").len(), 1);
        assert!(p.boxes("canciones").is_empty());
        // White space matches any white space, line breaks too.
        let boxes = p.boxes("nino  y");
        assert_eq!(boxes.len(), 2, "one box per line: {boxes:?}");
        // "cancion" is letters 3 to 9 of the first line.
        let first = p.boxes("canción")[0];
        assert!(close(&first, &[0.13, 0.1, 0.07, 0.02]), "{first:?}");
        assert!(p.boxes("").is_empty() && p.boxes("  ").is_empty());
    }

    #[test]
    fn letters_the_models_dont_know_match_any_letter() {
        let p = page(&["En ?n lugar, el roc?n est? flaco ? viejo. What?"]);
        assert_eq!(p.boxes("rocín").len(), 1);
        assert_eq!(p.boxes("ROCIN").len(), 1);
        assert_eq!(p.boxes("está flaco").len(), 1);
        assert_eq!(p.boxes("un lugar").len(), 1);
        assert_eq!(p.boxes("what?").len(), 1);
        // A "?" alone is not a letter, nor does it match punctuation.
        assert!(p.boxes("flaco y viejo").is_empty());
        assert!(p.boxes("rocon").len() == 1 && p.boxes("roc.n").is_empty());
    }

    #[test]
    fn folding() {
        let folded = |s: &str| fold_query(s).into_iter().collect::<String>();
        assert_eq!(folded("Árbol ÑANDÚ pingüino"), "arbol nandu pinguino");
        assert_eq!(folded("Straße cœur Øre façade"), "strasse coeur ore facade");
        // An accent typed apart from its letter.
        assert_eq!(folded("cafe\u{0301}"), "cafe");
        assert_eq!(folded("“quoted” — it’s"), "\"quoted\" - it's");
        assert_eq!(folded("  two\n\twords "), "two words");
    }

    #[test]
    fn hyphens_at_line_ends_join() {
        let p = page(&["an exam-", "ple of it"]);
        assert_eq!(p.boxes("example").len(), 2);
        assert_eq!(p.search("example"), ["…an example of it…"]);
    }

    #[test]
    fn results_show_words_around() {
        let p = page(&["one two three four five six seven eight nine ten eleven twelve thirteen"]);
        let hits = p.search("SIX");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0], "…one two three four five six seven eight nine ten eleven twelve…");
    }

    #[test]
    fn selecting_follows_reading_order() {
        let p = page(&["Hello world", "second line"]);
        // From the "w" of "world" to the "s" of "second", dragged backwards.
        let w = p.lines[0][1].rect;
        let s = p.lines[1][0].rect;
        let (text, boxes) = p.select((s[0] + 0.005, s[1] + 0.01), (w[0] + 0.005, w[1] + 0.01));
        assert_eq!(text, "world\ns");
        assert_eq!(boxes.len(), 2);
        assert!(close(&boxes[0], &[w[0], w[1], w[2], w[3]]), "{boxes:?}");
        // A tap picks one letter; an empty page, nothing.
        let (text, _) = p.select((w[0] + 0.015, w[1] + 0.01), (w[0] + 0.015, w[1] + 0.01));
        assert_eq!(text, "o");
        assert_eq!(Page::default().select((0.5, 0.5), (0.6, 0.6)), Default::default());
    }

    /// Two pages with text of their own and one without.
    struct Mixed;

    impl Pages for Mixed {
        fn count(&self) -> usize {
            3
        }
        fn size(&self, _: usize) -> (u32, u32) {
            (100, 140)
        }
        fn paint(&self, _: usize, _: u32, _: u32) -> Option<RgbaImage> {
            None
        }
        fn text(&self) -> Option<&dyn Text> {
            Some(self)
        }
    }

    impl Text for Mixed {
        fn search(&self, query: &str, _: usize) -> Vec<(usize, String)> {
            [0, 2].into_iter().filter(|_| query == "whale").map(|p| (p, format!("…whale {p}…"))).collect()
        }
        fn boxes(&self, index: usize, _: &str) -> Vec<[f32; 4]> {
            vec![[index as f32, 0.0, 0.1, 0.1]]
        }
        fn select(&self, _: usize, _: (f32, f32), _: (f32, f32)) -> (String, Vec<[f32; 4]>) {
            ("own".into(), Vec::new())
        }
        fn has_text(&self, index: usize) -> bool {
            index != 1
        }
    }

    #[test]
    fn a_book_with_some_pages_recognized() {
        let shared: Shared = Arc::default();
        let pages = WithRecognized::new(Box::new(Mixed), shared.clone());
        let text = pages.text().unwrap();
        assert!(text.has_text(0) && !text.has_text(1));
        assert_eq!(text.search("whale", 10).len(), 2);

        write(&shared).pages.insert(1, page(&["the white whale"]));
        assert!(text.has_text(1));
        let hits = text.search("whale", 10);
        let pages_found: Vec<usize> = hits.iter().map(|h| h.0).collect();
        assert_eq!(pages_found, [0, 1, 2]);
        assert_eq!(hits[1].1, "…the white whale…");
        assert_eq!(text.search("whale", 2).len(), 2);
        // Boxes and selections come from the recognized text on its page,
        // from the page's own elsewhere.
        assert_eq!(text.boxes(1, "white").len(), 1);
        assert_eq!(text.boxes(2, "whale"), [[2.0, 0.0, 0.1, 0.1]]);
        assert_eq!(text.select(0, (0.0, 0.0), (1.0, 1.0)).0, "own");
        assert_eq!(text.select(1, (0.0, 0.0), (1.0, 1.0)).0, "the white whale");
    }
}
