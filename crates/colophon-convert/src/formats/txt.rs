//! Plain text: paragraphs by blank lines (or one per line), chapters at
//! heading-like lines, Project Gutenberg headers read and removed.

use super::headings::{Kind, bare_number, caps_heading, chapter_heading, scene_break};
use crate::model::{Book, Element, Node, heading};
use crate::split::{self, Level};

pub(crate) fn convert(bytes: &[u8]) -> Book {
    let text =
        crate::text::decode(bytes).replace("\r\n", "\n").replace(['\r'], "\n").replace('\u{c}', "\n\n");
    let mut book = Book::default();
    let body_text = gutenberg(&text, &mut book);
    let lines: Vec<&str> = body_text.lines().collect();
    let body = if hard_wrapped(&lines) { by_blocks(&lines) } else { by_lines(&lines) };
    book.chapters = split::at_headings(body, Level::Deepest(2), 0);
    book
}

/// Reads `Title:` and `Author:` from a Project Gutenberg header and returns
/// the text between its start and end markers (or all of it).
fn gutenberg<'a>(text: &'a str, book: &mut Book) -> &'a str {
    let marker = |line: &str, word: &str| {
        let l = line.trim_start_matches(['*', ' ']).to_ascii_lowercase();
        line.starts_with("***") && l.starts_with(word) && l.contains("project gutenberg")
    };
    let mut offset = 0;
    let mut start = None;
    for line in text.split_inclusive('\n') {
        offset += line.len();
        if marker(line, "start of") {
            start = Some(offset);
            break;
        }
        if offset > 20_000 {
            break;
        }
    }
    let Some(start) = start else { return text };
    for line in text[..start].lines() {
        if let Some(title) = line.strip_prefix("Title:") {
            book.title = Some(title.trim().to_string()).filter(|t| !t.is_empty());
        } else if let Some(author) = line.strip_prefix("Author:") {
            book.authors
                .extend(author.split(" and ").map(|a| a.trim().to_string()).filter(|a| !a.is_empty()));
        }
    }
    let rest = &text[start..];
    let mut end = rest.len();
    let mut pos = 0;
    for line in rest.split_inclusive('\n') {
        if marker(line, "end of") {
            end = pos;
            break;
        }
        pos += line.len();
    }
    &rest[..end]
}

/// Hard-wrapped text (lines of ~70 characters, paragraphs separated by blank
/// lines), as opposed to one paragraph per line.
fn hard_wrapped(lines: &[&str]) -> bool {
    let lengths: Vec<usize> =
        lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.chars().count()).collect();
    if lengths.is_empty() || lengths.len() == lines.len() {
        return false;
    }
    let long = lengths.iter().filter(|&&n| n > 100).count();
    let (mut blocks, mut multi, mut run) = (0, 0, 0);
    for line in lines.iter().chain(std::iter::once(&"")) {
        if line.trim().is_empty() {
            if run > 0 {
                blocks += 1;
                multi += usize::from(run > 1);
            }
            run = 0;
        } else {
            run += 1;
        }
    }
    long * 10 < lengths.len() && multi * 3 >= blocks
}

/// One paragraph per block of lines.
fn by_blocks(lines: &[&str]) -> Vec<Node> {
    let mut body = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    for line in lines.iter().chain(std::iter::once(&"")) {
        if line.trim().is_empty() {
            if !block.is_empty() {
                let first_block = body.is_empty();
                push_block(&block, first_block, &mut body);
                block.clear();
            }
        } else {
            block.push(line);
        }
    }
    body
}

fn push_block(block: &[&str], first: bool, body: &mut Vec<Node>) {
    if let [line] = block {
        if scene_break(line) {
            body.push(Element::new("hr").into());
        } else if let Some(kind) = chapter_heading(line, true) {
            body.push(heading(kind.level()).child(line.trim()).into());
        } else if bare_number(line) || (caps_heading(line) && !first) {
            body.push(heading(Kind::Chapter.level()).child(line.trim()).into());
        } else if first && caps_heading(line) {
            body.push(Element::new("p").with("class", "title").child(line.trim()).into());
        } else {
            body.push(paragraph(block));
        }
        return;
    }
    // "CHAPTER I." with its title on the next line(s).
    if block.len() <= 3
        && let Some(kind) = chapter_heading(block[0], true)
        && block.iter().all(|l| l.trim().chars().count() <= 80)
    {
        let mut h = heading(kind.level());
        for (i, line) in block.iter().enumerate() {
            if i > 0 {
                h = h.child(Element::new("br"));
            }
            h = h.child(line.trim());
        }
        body.push(h.into());
        return;
    }
    // Indented lines start paragraphs, when the block is written that way.
    let indented = |l: &&str| l.starts_with([' ', '\t']);
    let mixed = block.iter().skip(1).any(indented) && !block.iter().all(indented);
    let mut start = 0;
    for i in 1..block.len() {
        if mixed && indented(&block[i]) {
            body.push(paragraph(&block[start..i]));
            start = i;
        }
    }
    body.push(paragraph(&block[start..]));
}

/// Lines joined with spaces; a line ending in a hyphen joins the next word.
fn paragraph(lines: &[&str]) -> Node {
    let mut text = String::new();
    for line in lines {
        let line = line.trim();
        if !text.is_empty() {
            let hyphen = text.ends_with('-') && !text.ends_with("--");
            if !(hyphen && line.starts_with(char::is_alphabetic)) {
                text.push(' ');
            }
        }
        text.push_str(line);
    }
    Element::new("p").child(text).into()
}

/// One paragraph per line.
fn by_lines(lines: &[&str]) -> Vec<Node> {
    let blank = |i: usize| lines.get(i).is_none_or(|l| l.trim().is_empty());
    let mut body = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let isolated = (i == 0 || blank(i - 1)) && blank(i + 1);
        let node: Node = if scene_break(trimmed) {
            Element::new("hr").into()
        } else if let Some(kind) = chapter_heading(trimmed, isolated) {
            heading(kind.level()).child(trimmed).into()
        } else if isolated && (bare_number(trimmed) || (caps_heading(trimmed) && !body.is_empty())) {
            heading(Kind::Chapter.level()).child(trimmed).into()
        } else {
            Element::new("p").child(trimmed).into()
        };
        body.push(node);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::plain_text;

    #[test]
    fn paragraphs_by_blank_lines() {
        let text = "Chapter 1\n\nIt was a dark and stormy\nnight; the rain fell in\ntorrents.\n\nExcept at occasional\nintervals, when it was\nchecked.\n\nChapter 2\n\nAnother day came\nand went away.\n";
        let book = convert(text.as_bytes());
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.chapters[0].title.as_deref(), Some("Chapter 1"));
        assert_eq!(book.chapters[0].body.len(), 3);
        assert!(plain_text(&book.chapters[0].body).contains("stormy night; the rain"));
    }

    #[test]
    fn one_paragraph_per_line() {
        let text = "CAPÍTULO I\nEn un lugar de la Mancha.\nNo ha mucho tiempo.\nCAPÍTULO II\nOtra cosa.\n";
        let book = convert(text.as_bytes());
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.chapters[0].body.len(), 3);
    }

    #[test]
    fn gutenberg_header_is_metadata() {
        let text = "The Project Gutenberg eBook\n\nTitle: Frankenstein\n\nAuthor: Mary Shelley\n\n*** START OF THE PROJECT GUTENBERG EBOOK FRANKENSTEIN ***\n\nLetter 1\n\nYou will rejoice.\n\n*** END OF THE PROJECT GUTENBERG EBOOK FRANKENSTEIN ***\n\nLicense text.\n";
        let book = convert(text.as_bytes());
        assert_eq!(book.title.as_deref(), Some("Frankenstein"));
        assert_eq!(book.authors, ["Mary Shelley"]);
        let all: String = book.chapters.iter().map(|c| plain_text(&c.body)).collect();
        assert!(all.contains("You will rejoice."));
        assert!(!all.contains("License"));
    }

    #[test]
    fn caps_lines_between_blank_lines_are_headings() {
        let text = "MY BOOK\n\nTHE BEGINNING\n\nSome text here that is long enough.\nAnd more.\n\nTHE END OF IT\n\nMore text\nhere.\n";
        let book = convert(text.as_bytes());
        // The title line makes a title page.
        assert_eq!(book.chapters.len(), 3);
        assert_eq!(book.chapters[2].title.as_deref(), Some("THE END OF IT"));
    }
}
