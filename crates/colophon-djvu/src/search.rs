//! Finding text in the pages' text layers, by the same rules as
//! colophon-pdf.
//!
//! Matching ignores how text is broken into lines: runs of white space
//! match any white space, a word hyphenated across lines ("exam-" / "ple")
//! matches "example", and Chinese or Japanese text matches across line
//! breaks. Curly quotes match straight ones and dashes match '-'.

use crate::document::Djvu;
use crate::error::Result;
use crate::geom::Rect;
use crate::text::{FlatChar, flat};

/// How to search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchOptions {
    pub match_case: bool,
    /// Only matches that are whole words (no letter or digit just before
    /// or after).
    pub whole_word: bool,
    /// Stop after this many hits (a search for "e" in a long book would
    /// otherwise find a million).
    pub max_hits: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions { match_case: false, whole_word: false, max_hits: 1000 }
    }
}

/// One match.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub page: usize,
    /// Boxes to highlight, in page pixels: one per line the match spans.
    pub rects: Vec<Rect>,
    /// Some text before the match, for a result list.
    pub before: String,
    /// The text matched, as on the page.
    pub matched: String,
    /// Some text after the match.
    pub after: String,
}

/// Characters of context on each side of a hit.
const CONTEXT: usize = 40;

impl Djvu {
    /// Searches every page, in order, up to `options.max_hits` hits. Pages
    /// whose text can't be read are skipped.
    ///
    /// This decompresses every page's text, which takes a moment on long
    /// documents; to show progress or cancel, call [`Djvu::search_page`]
    /// page by page.
    pub fn search(&self, query: &str, options: &SearchOptions) -> Vec<Hit> {
        let mut hits = Vec::new();
        for page in 0..self.page_count() {
            if hits.len() >= options.max_hits {
                break;
            }
            let limit = SearchOptions { max_hits: options.max_hits - hits.len(), ..*options };
            match self.search_page(page, query, &limit) {
                Ok(found) => hits.extend(found),
                Err(e) => log::warn!("djvu: no text for page {page}: {e}"),
            }
        }
        hits
    }

    /// Searches one page.
    pub fn search_page(&self, index: usize, query: &str, options: &SearchOptions) -> Result<Vec<Hit>> {
        let flat = flat(&self.text(index)?);
        Ok(find(&flat, query, options).into_iter().map(|range| hit(&flat, index, range)).collect())
    }
}

/// A match as a range of `flat` indices (inclusive start, exclusive end),
/// with the normalized positions it came from.
struct Found {
    start: usize,
    end: usize,
    /// Flat indices of the normalized characters matched, in order.
    picked: Vec<usize>,
}

fn find(flat: &[FlatChar], query: &str, options: &SearchOptions) -> Vec<Found> {
    let query_chars: Vec<char> = query.chars().collect();
    let (needle, _) = normalize(&query_chars, options.match_case, false);
    let needle: Vec<char> = needle.into_iter().collect::<String>().trim().chars().collect();
    if needle.is_empty() || options.max_hits == 0 {
        return Vec::new();
    }
    let page_chars: Vec<char> = flat.iter().map(|c| c.ch).collect();
    let (hay, src) = normalize(&page_chars, options.match_case, true);

    let word_start = needle[0].is_alphanumeric();
    let word_end = needle[needle.len() - 1].is_alphanumeric();
    let mut found = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let end = i + needle.len();
        let matches = hay[i..end] == needle[..]
            && (!options.whole_word
                || ((!word_start || i == 0 || !hay[i - 1].is_alphanumeric())
                    && (!word_end || end == hay.len() || !hay[end].is_alphanumeric())));
        if !matches {
            i += 1;
            continue;
        }
        let mut picked: Vec<usize> = src[i..end].to_vec();
        picked.dedup();
        found.push(Found { start: src[i], end: src[end - 1] + 1, picked });
        if found.len() >= options.max_hits {
            break;
        }
        i = end;
    }
    found
}

/// Characters folded for matching, each with the index of the character
/// it came from. White space collapses to one space; with
/// `join_hyphens`, a hyphen ending a line before a lowercase letter goes
/// away with the line break.
fn normalize(chars: &[char], match_case: bool, join_hyphens: bool) -> (Vec<char>, Vec<usize>) {
    let mut out = Vec::with_capacity(chars.len());
    let mut src = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if join_hyphens
            && matches!(c, '-' | '\u{2010}')
            && chars.get(i + 1) == Some(&'\n')
            && i > 0
            && chars[i - 1].is_alphabetic()
            && chars.get(i + 2).is_some_and(|n| n.is_lowercase())
        {
            i += 2;
            continue;
        }
        if c == '\n' && chars.get(i + 1).is_some_and(|&n| is_cjk(n)) && i > 0 && is_cjk(chars[i - 1]) {
            // Chinese and Japanese lines break anywhere, without a space.
        } else if c.is_whitespace() {
            if out.last().is_some_and(|&l| l != ' ') {
                out.push(' ');
                src.push(i);
            }
        } else {
            let c = fold(c);
            if match_case {
                out.push(c);
                src.push(i);
            } else {
                for l in c.to_lowercase() {
                    out.push(l);
                    src.push(i);
                }
            }
        }
        i += 1;
    }
    (out, src)
}

/// Chinese, Japanese and Korean characters, whose lines break without a
/// space.
fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3000}'..='\u{30FF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FF00}'..='\u{FFEF}'
        | '\u{20000}'..='\u{3FFFF}')
}

/// Typographic quotes and dashes as typed on a keyboard.
fn fold(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        c => c,
    }
}

fn hit(flat: &[FlatChar], page: usize, found: Found) -> Hit {
    // One box per run (line) the match spans.
    let mut rects: Vec<(usize, Rect)> = Vec::new();
    for c in &flat[found.start..found.end] {
        let (Some(rect), Some(run)) = (c.rect, c.run) else { continue };
        match rects.last_mut() {
            Some((r, acc)) if *r == run => *acc = acc.union(&rect),
            _ => rects.push((run, rect)),
        }
    }
    let chars: Vec<char> = flat.iter().map(|c| c.ch).collect();
    let matched: String =
        found.picked.iter().map(|&i| chars[i]).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    let skip = found.start.saturating_sub(CONTEXT);
    let mut before = display(&chars[skip..found.start]);
    if skip > 0 {
        before = drop_partial_word(&before, false);
    }
    let after_end = (found.end + CONTEXT).min(chars.len());
    let mut after = display(&chars[found.end..after_end]);
    if after_end < chars.len() {
        after = drop_partial_word(&after, true);
    }
    Hit {
        page,
        rects: rects.into_iter().map(|(_, r)| r).collect(),
        before: before.trim_start().to_string(),
        matched,
        after: after.trim_end().to_string(),
    }
}

/// Text for a result list: white space runs as single spaces, words
/// hyphenated across lines joined.
fn display(chars: &[char]) -> String {
    let (folded, src) = normalize(chars, true, true);
    // `normalize` drops leading white space, which matters between a match
    // and the text after it.
    let lead = if chars.first().is_some_and(|c| c.is_whitespace()) { " " } else { "" };
    let mut out = lead.to_string();
    for (c, i) in folded.into_iter().zip(src) {
        out.push(if c == ' ' { ' ' } else { chars[i] });
    }
    out
}

/// Drops the word cut in half at the start (or, with `at_end`, the end).
fn drop_partial_word(s: &str, at_end: bool) -> String {
    if at_end {
        match s.rfind(' ') {
            Some(i) => s[..=i].to_string(),
            None => s.to_string(),
        }
    } else {
        match s.find(' ') {
            Some(i) => s[i..].to_string(),
            None => s.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(text: &str) -> Vec<FlatChar> {
        let mut x = 0.0;
        let mut run = 0;
        text.chars()
            .map(|ch| {
                if ch == '\n' {
                    run += 1;
                    return FlatChar { ch, rect: None, run: None };
                }
                x += 5.0;
                FlatChar { ch, rect: Some(Rect::new(x, run as f32 * 12.0, 5.0, 10.0)), run: Some(run) }
            })
            .collect()
    }

    fn matches(text: &str, query: &str, options: SearchOptions) -> Vec<String> {
        let flat = flat(text);
        find(&flat, query, &options).into_iter().map(|f| hit(&flat, 0, f).matched).collect()
    }

    #[test]
    fn case_and_whole_words() {
        let text = "The cat sat on the Category.";
        let any = SearchOptions::default();
        assert_eq!(matches(text, "cat", any), ["cat", "Cat"]);
        assert_eq!(matches(text, "Cat", SearchOptions { match_case: true, ..any }), ["Cat"]);
        assert_eq!(matches(text, "cat", SearchOptions { whole_word: true, ..any }), ["cat"]);
        assert_eq!(matches(text, "the", SearchOptions { max_hits: 1, ..any }), ["The"]);
    }

    #[test]
    fn across_lines_and_hyphens() {
        let text = "an exam-\nple of\nwrapped  text, don\u{2019}t";
        let any = SearchOptions::default();
        assert_eq!(matches(text, "example", any), ["example"]);
        assert_eq!(matches(text, "of wrapped text", any), ["of wrapped text"]);
        assert_eq!(matches(text, "don't", any), ["don\u{2019}t"]);
        let ja = "\u{540D}\u{524D}\u{306F}\n\u{307E}\u{3060}\u{7121}\u{3044}";
        assert_eq!(matches(ja, "\u{306F}\u{307E}\u{3060}", any), ["\u{306F}\u{307E}\u{3060}"]);
    }

    #[test]
    fn boxes_and_context() {
        let flat = flat("first line here\nsecond line");
        let found = find(&flat, "here second", &SearchOptions::default());
        let hit = hit(&flat, 3, found.into_iter().next().unwrap());
        assert_eq!(hit.rects.len(), 2);
        assert_eq!((hit.before.as_str(), hit.after.as_str()), ("first line ", " line"));
    }
}
