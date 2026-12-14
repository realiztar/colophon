//! RTF: a tolerant reader for the common subset. Paragraphs, bold, italic,
//! underline, strike-through, super/subscript, `\u` and code-page text,
//! headings by style name, simple tables, footnotes, hyperlinks, PNG and
//! JPEG pictures, and `\info` metadata. Other destinations are skipped.

use std::collections::HashMap;

use encoding_rs::{Encoding, WINDOWS_1252};

use super::runs::{Format, Piece, group, wrap_hyperlink};
use crate::model::{Book, Element, Node, Note, heading};
use crate::split::{self, Level};
use crate::{Error, Result};

const FORMAT: &str = "RTF";

/// Groups nested deeper than this are skipped.
const MAX_GROUPS: usize = 1000;

pub(crate) fn convert(bytes: &[u8]) -> Result<Book> {
    let start = bytes.iter().position(|&b| b == b'{').unwrap_or(0);
    if !bytes[start..].starts_with(b"{\\rtf") {
        return Err(Error::unreadable(FORMAT, "it does not start with {\\rtf"));
    }
    let mut reader = Reader::new();
    reader.read(&bytes[start..]);
    Ok(reader.finish())
}

/// Where text goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dest {
    Text,
    Skip,
    /// Inside `\info`: only its fields are read.
    InfoGroup,
    FontTable,
    StyleSheet,
    Info(InfoField),
    FieldInstruction,
    Bookmark,
    Picture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InfoField {
    Title,
    Author,
    Comment,
    Other,
}

/// What closing a group finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Nothing,
    Footnote,
    Field,
    Picture,
    Bookmark,
    Font,
    Style,
    Info(InfoField),
}

#[derive(Debug, Clone)]
struct State {
    dest: Dest,
    end: End,
    format: Format,
    hidden: bool,
    /// Characters to skip after `\uN`.
    uc: usize,
    encoding: &'static Encoding,
    star: bool,
}

/// Paragraph properties (reset by `\pard`).
#[derive(Debug, Clone, Copy, Default)]
struct Para {
    align: Option<&'static str>,
    style: i32,
    outline: Option<u8>,
    in_table: bool,
}

/// A place paragraphs go: the body, or a footnote.
#[derive(Debug, Default)]
struct Context {
    blocks: Vec<Node>,
    pieces: Vec<Piece>,
    para: Para,
    rows: Vec<Node>,
    cells: Vec<Node>,
    cell: Vec<Node>,
    note: Option<String>,
}

#[derive(Debug)]
struct Field {
    instruction: String,
    /// Context, paragraph and piece where the visible result starts.
    start: Option<(usize, usize, usize)>,
}

struct Reader {
    states: Vec<State>,
    contexts: Vec<Context>,
    notes: Vec<Note>,
    fields: Vec<Field>,
    book: Book,
    default_encoding: &'static Encoding,
    fonts: HashMap<i32, &'static Encoding>,
    /// Font being defined in the font table.
    font_def: Option<(i32, Option<&'static Encoding>)>,
    styles: HashMap<i32, String>,
    style_def: Option<i32>,
    capture: String,
    picture: Picture,
    /// Bytes waiting to be decoded with the current encoding.
    pending: Vec<u8>,
    skip_chars: usize,
    high_surrogate: Option<u16>,
    paragraphs: usize,
    pictures: usize,
}

#[derive(Debug, Default)]
struct Picture {
    kind: Option<&'static str>,
    hex: Vec<u8>,
    nibble: Option<u8>,
}

impl Reader {
    fn new() -> Self {
        let state = State {
            dest: Dest::Text,
            end: End::Nothing,
            format: Format::default(),
            hidden: false,
            uc: 1,
            encoding: WINDOWS_1252,
            star: false,
        };
        Self {
            states: vec![state],
            contexts: vec![Context::default()],
            notes: Vec::new(),
            fields: Vec::new(),
            book: Book::default(),
            default_encoding: WINDOWS_1252,
            fonts: HashMap::new(),
            font_def: None,
            styles: HashMap::new(),
            style_def: None,
            capture: String::new(),
            picture: Picture::default(),
            pending: Vec::new(),
            skip_chars: 0,
            high_surrogate: None,
            paragraphs: 0,
            pictures: 0,
        }
    }

    fn state(&mut self) -> &mut State {
        self.states.last_mut().expect("the root state is never popped")
    }

    fn context(&mut self) -> &mut Context {
        self.contexts.last_mut().expect("the body context is never popped")
    }

    fn read(&mut self, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            match b {
                b'{' => {
                    self.flush();
                    let mut state = self.state().clone();
                    state.end = End::Nothing;
                    state.star = false;
                    if self.states.len() > MAX_GROUPS {
                        state.dest = Dest::Skip;
                    }
                    self.states.push(state);
                    i += 1;
                }
                b'}' => {
                    self.flush();
                    if self.states.len() > 1 {
                        let state = self.states.pop().expect("checked");
                        self.end_group(state.end);
                    }
                    self.skip_chars = 0;
                    i += 1;
                }
                b'\\' => i = self.control(bytes, i),
                b'\r' | b'\n' => i += 1,
                _ => {
                    let end =
                        bytes[i..].iter().position(|&c| matches!(c, b'{' | b'}' | b'\\' | b'\r' | b'\n'));
                    let end = end.map_or(bytes.len(), |e| i + e);
                    for &c in &bytes[i..end] {
                        self.byte(c);
                    }
                    i = end;
                }
            }
        }
        self.flush();
    }

    /// Reads a control word or symbol at `i`; returns where reading goes on.
    fn control(&mut self, bytes: &[u8], i: usize) -> usize {
        let Some(&next) = bytes.get(i + 1) else { return bytes.len() };
        if !next.is_ascii_alphabetic() {
            return match next {
                b'\'' => {
                    let hex = bytes.get(i + 2..i + 4).and_then(|h| std::str::from_utf8(h).ok());
                    if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                        self.byte(b);
                    }
                    i + 4
                }
                b'*' => {
                    self.state().star = true;
                    i + 2
                }
                b'\\' | b'{' | b'}' => {
                    self.byte(next);
                    i + 2
                }
                b'~' => {
                    self.text("\u{a0}");
                    i + 2
                }
                b'-' => {
                    self.text("\u{ad}");
                    i + 2
                }
                b'_' => {
                    self.text("\u{2011}");
                    i + 2
                }
                b'\r' | b'\n' => {
                    self.flush();
                    self.paragraph_end();
                    i + 2
                }
                _ => i + 2,
            };
        }
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_alphabetic() && j - i <= 32 {
            j += 1;
        }
        let word = std::str::from_utf8(&bytes[i + 1..j]).unwrap_or_default().to_string();
        let param_start = j;
        if bytes.get(j) == Some(&b'-') {
            j += 1;
        }
        while j < bytes.len() && bytes[j].is_ascii_digit() && j - param_start < 10 {
            j += 1;
        }
        let param = std::str::from_utf8(&bytes[param_start..j]).ok().and_then(|p| p.parse::<i32>().ok());
        if bytes.get(j) == Some(&b' ') {
            j += 1;
        }
        if word == "bin" {
            let len = usize::try_from(param.unwrap_or(0)).unwrap_or(0).min(bytes.len() - j);
            if self.state().dest == Dest::Picture {
                self.picture.hex.extend_from_slice(&bytes[j..j + len]);
            }
            return j + len;
        }
        self.flush();
        self.word(&word, param);
        j
    }

    /// A byte of text (raw, or from `\'hh`), decoded later in a run.
    fn byte(&mut self, b: u8) {
        if self.skip_chars > 0 {
            self.skip_chars -= 1;
            return;
        }
        match self.state().dest {
            Dest::Picture => self.picture_hex(b),
            Dest::Skip | Dest::InfoGroup | Dest::FontTable => {}
            _ => self.pending.push(b),
        }
    }

    fn picture_hex(&mut self, b: u8) {
        let Some(value) = (b as char).to_digit(16) else { return };
        let value = value as u8;
        match self.picture.nibble.take() {
            Some(high) => self.picture.hex.push(high << 4 | value),
            None => self.picture.nibble = Some(value),
        }
    }

    /// Decodes pending bytes with the current encoding.
    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let bytes = std::mem::take(&mut self.pending);
        let encoding = self.state().encoding;
        let text = encoding.decode_without_bom_handling(&bytes).0.into_owned();
        self.text(&text);
    }

    fn text(&mut self, text: &str) {
        let state = self.state().clone();
        if state.hidden {
            return;
        }
        match state.dest {
            Dest::Text => {
                let context = self.context();
                match context.pieces.last_mut() {
                    Some(Piece::Text(f, existing)) if *f == state.format => existing.push_str(text),
                    _ => context.pieces.push(Piece::Text(state.format, text.to_string())),
                }
            }
            Dest::FontTable | Dest::Skip | Dest::Picture | Dest::InfoGroup => {}
            Dest::StyleSheet | Dest::Info(_) | Dest::FieldInstruction | Dest::Bookmark => {
                self.capture.push_str(text)
            }
        }
    }

    fn unicode(&mut self, param: i32) {
        let unit = (param.rem_euclid(65_536)) as u16;
        let skip = self.state().uc;
        if (0xD800..0xDC00).contains(&unit) {
            self.high_surrogate = Some(unit);
        } else {
            let c = match self.high_surrogate.take() {
                Some(high) if (0xDC00..0xE000).contains(&unit) => char::decode_utf16([high, unit]).next(),
                _ => char::decode_utf16([unit]).next(),
            };
            if let Some(Ok(c)) = c {
                self.text(&c.to_string());
            }
        }
        self.skip_chars = skip;
    }

    fn word(&mut self, word: &str, param: Option<i32>) {
        let on = param != Some(0);
        let star = std::mem::take(&mut self.state().star);
        if self.state().dest == Dest::Skip {
            return;
        }
        // Destinations.
        match word {
            "fonttbl" => return self.set_dest(Dest::FontTable, End::Nothing),
            "stylesheet" => return self.set_dest(Dest::StyleSheet, End::Nothing),
            "info" => return self.set_dest(Dest::InfoGroup, End::Nothing),
            "title" | "author" | "doccomm" | "subject" | "operator" | "keywords" | "company"
                if self.state().dest == Dest::InfoGroup =>
            {
                let field = match word {
                    "title" => InfoField::Title,
                    "author" => InfoField::Author,
                    "doccomm" | "subject" => InfoField::Comment,
                    _ => InfoField::Other,
                };
                self.capture.clear();
                return self.set_dest(Dest::Info(field), End::Info(field));
            }
            "footnote" => return self.start_footnote(),
            "field" => {
                self.fields.push(Field { instruction: String::new(), start: None });
                self.state().end = End::Field;
                return;
            }
            "fldinst" => {
                self.capture.clear();
                return self.set_dest(Dest::FieldInstruction, End::Nothing);
            }
            "fldrslt" => {
                let place = (self.contexts.len() - 1, self.paragraphs, self.context().pieces.len());
                if let Some(field) = self.fields.last_mut() {
                    field.instruction = std::mem::take(&mut self.capture);
                    field.start = Some(place);
                }
                return self.set_dest(Dest::Text, End::Nothing);
            }
            "pict" => {
                self.picture = Picture::default();
                return self.set_dest(Dest::Picture, End::Picture);
            }
            "bkmkstart" => {
                self.capture.clear();
                return self.set_dest(Dest::Bookmark, End::Bookmark);
            }
            "shppict" | "listtext" | "pntext" => return,
            "colortbl" | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr"
            | "footerf" | "nonshppict" | "object" | "shp" | "ftnsep" | "ftnsepc" | "aftnsep" | "aftnsepc"
            | "listtable" | "listoverridetable" | "rsidtbl" | "generator" | "xmlnstbl" | "themedata"
            | "colorschememapping" | "datastore" | "latentstyles" | "pgdsctbl" | "annotation" | "atnid"
            | "atnauthor" | "comment" | "revtbl" | "filetbl" | "mmathPr" | "docvar" | "userprops"
            | "template" | "fchars" | "lchars" | "pnseclvl" | "xe" | "tc" | "bkmkend" => {
                return self.set_dest(Dest::Skip, End::Nothing);
            }
            _ if star => return self.set_dest(Dest::Skip, End::Nothing),
            _ => {}
        }
        match self.state().dest {
            Dest::FontTable => return self.font_word(word, param),
            Dest::StyleSheet => {
                if word == "s" {
                    self.style_def = param;
                    self.capture.clear();
                    self.state().end = End::Style;
                }
                return;
            }
            Dest::Picture => {
                self.picture.kind = match word {
                    "pngblip" => Some("png"),
                    "jpegblip" => Some("jpeg"),
                    "emfblip" | "wmetafile" | "macpict" | "dibitmap" | "wbitmap" | "pmmetafile" => {
                        Some("other")
                    }
                    _ => self.picture.kind,
                };
                return;
            }
            _ => {}
        }
        let format = &mut self.state().format;
        match word {
            "b" => format.bold = on,
            "i" => format.italic = on,
            "ul" | "uld" | "uldb" | "uldash" | "uldashd" | "uldashdd" | "ulth" | "ulw" | "ulwave"
            | "uldbwave" => format.underline = on,
            "ulnone" => format.underline = false,
            "strike" | "striked" => format.strike = on,
            "super" => {
                format.superscript = on;
                format.subscript = false;
            }
            "sub" => {
                format.subscript = on;
                format.superscript = false;
            }
            "nosupersub" => {
                format.superscript = false;
                format.subscript = false;
            }
            "up" => format.superscript = param.unwrap_or(6) > 0,
            "dn" => format.subscript = param.unwrap_or(6) > 0,
            "scaps" => format.small_caps = on,
            "plain" => {
                *format = Format::default();
                self.state().hidden = false;
            }
            "v" => self.state().hidden = on,
            "uc" => self.state().uc = usize::try_from(param.unwrap_or(1)).unwrap_or(1).min(4),
            "u" => self.unicode(param.unwrap_or(0)),
            "ansicpg" => {
                if let Some(encoding) = param.and_then(codepage) {
                    self.default_encoding = encoding;
                    self.state().encoding = encoding;
                }
            }
            "mac" => {
                self.default_encoding = encoding_rs::MACINTOSH;
                self.state().encoding = encoding_rs::MACINTOSH;
            }
            "f" => {
                let encoding =
                    param.and_then(|f| self.fonts.get(&f).copied()).unwrap_or(self.default_encoding);
                self.state().encoding = encoding;
            }
            "par" | "sect" | "page" => self.paragraph_end(),
            "line" => self.node(Element::new("br").into()),
            "tab" => self.text("\t"),
            "emdash" => self.text("\u{2014}"),
            "endash" => self.text("\u{2013}"),
            "emspace" => self.text("\u{2003}"),
            "enspace" => self.text("\u{2002}"),
            "qmspace" => self.text("\u{2005}"),
            "bullet" => self.text("\u{2022}"),
            "lquote" => self.text("\u{2018}"),
            "rquote" => self.text("\u{2019}"),
            "ldblquote" => self.text("\u{201C}"),
            "rdblquote" => self.text("\u{201D}"),
            "zwj" => self.text("\u{200D}"),
            "zwnj" => self.text("\u{200C}"),
            "pard" => {
                self.context().para = Para::default();
            }
            "qc" => self.context().para.align = Some("center"),
            "qr" => self.context().para.align = Some("right"),
            "ql" | "qj" => self.context().para.align = None,
            "s" => self.context().para.style = param.unwrap_or(0),
            "outlinelevel" => {
                self.context().para.outline = param.and_then(|p| u8::try_from(p).ok()).filter(|p| *p < 9)
            }
            "intbl" => self.context().para.in_table = true,
            "cell" | "nestcell" => self.cell_end(),
            "row" | "nestrow" => self.row_end(),
            _ => {}
        }
    }

    fn set_dest(&mut self, dest: Dest, end: End) {
        let state = self.state();
        state.dest = dest;
        if end != End::Nothing {
            state.end = end;
        }
    }

    fn font_word(&mut self, word: &str, param: Option<i32>) {
        match word {
            "f" => {
                self.font_def = param.map(|f| (f, None));
                self.state().end = End::Font;
            }
            "fcharset" => {
                if let Some((_, encoding)) = &mut self.font_def {
                    *encoding = param.and_then(charset_codepage).and_then(codepage);
                }
            }
            _ => {}
        }
    }

    fn start_footnote(&mut self) {
        let id = format!("rtf-note-{}", self.notes.len() + self.contexts.len());
        let number = self.notes.len() + self.contexts.len();
        let a = Element::new("a")
            .with("epub:type", "noteref")
            .with("href", format!("#{id}"))
            .child(number.to_string());
        self.node(Element::new("sup").child(a).into());
        self.contexts.push(Context { note: Some(id), ..Context::default() });
        let state = self.state();
        state.dest = Dest::Text;
        state.end = End::Footnote;
        state.format = Format::default();
    }

    fn node(&mut self, node: Node) {
        if self.state().dest == Dest::Text && !self.state().hidden {
            self.context().pieces.push(Piece::Node(node));
        }
    }

    fn end_group(&mut self, end: End) {
        match end {
            End::Nothing => {}
            End::Footnote => {
                if self.contexts.len() > 1 {
                    self.paragraph_end();
                    let mut context = self.contexts.pop().expect("checked");
                    close_table(&mut context);
                    if let Some(id) = context.note {
                        self.notes.push(Note { id, body: context.blocks });
                    }
                }
            }
            End::Field => {
                if let Some(field) = self.fields.pop()
                    && let Some((context, paragraph, start)) = field.start
                    && context == self.contexts.len() - 1
                    && paragraph == self.paragraphs
                {
                    wrap_hyperlink(&field.instruction, &mut self.context().pieces, start);
                }
            }
            End::Picture => {
                let picture = std::mem::take(&mut self.picture);
                if matches!(picture.kind, Some("png" | "jpeg"))
                    && let Some(src) = {
                        self.pictures += 1;
                        self.book.resources.add_image(&format!("picture-{}", self.pictures), picture.hex)
                    }
                {
                    self.node(Element::new("img").with("src", src).with("alt", "").into());
                }
            }
            End::Bookmark => {
                let name = std::mem::take(&mut self.capture);
                let name = name.trim();
                if !name.is_empty() {
                    self.node(Element::new("a").with("id", name).into());
                }
            }
            End::Font => {
                if let Some((font, Some(encoding))) = self.font_def.take() {
                    self.fonts.insert(font, encoding);
                }
            }
            End::Style => {
                let name = std::mem::take(&mut self.capture);
                if let Some(style) = self.style_def.take() {
                    self.styles.insert(style, name.trim().trim_end_matches(';').trim().to_lowercase());
                }
            }
            End::Info(field) => {
                let value = crate::model::collapse_whitespace(&std::mem::take(&mut self.capture));
                if !value.is_empty() {
                    match field {
                        InfoField::Title => self.book.title = Some(value),
                        InfoField::Author => self.book.authors.push(value),
                        InfoField::Comment => self.book.description = Some(value),
                        InfoField::Other => {}
                    }
                }
            }
        }
    }

    /// Ends the paragraph: into the current cell, footnote or body.
    fn paragraph_end(&mut self) {
        self.paragraphs += 1;
        let styles = &self.styles;
        let context = self.contexts.last_mut().expect("the body context is never popped");
        let pieces = std::mem::take(&mut context.pieces);
        let content = group(pieces);
        let para = context.para;
        if !para.in_table {
            close_table(context);
        }
        if !crate::model::has_content(&content) {
            let anchors =
                content.into_iter().filter(|n| matches!(n, Node::Element(e) if e.attr("id").is_some()));
            if para.in_table {
                context.cell.extend(anchors);
            } else {
                context.blocks.extend(anchors);
            }
            return;
        }
        let level = para.outline.map(|l| usize::from(l) + 1).or_else(|| {
            let name = styles.get(&para.style)?;
            name.strip_prefix("heading ")?.trim().parse::<usize>().ok()
        });
        let mut element = match level {
            Some(level) if context.note.is_none() && !para.in_table => heading(level),
            _ => Element::new("p"),
        };
        if let Some(align) = para.align {
            element.set_attr("style", format!("text-align: {align}"));
        }
        element.children = content;
        if para.in_table {
            context.cell.push(element.into());
        } else {
            context.blocks.push(element.into());
        }
    }

    fn cell_end(&mut self) {
        if !self.context().pieces.is_empty() {
            self.context().para.in_table = true;
            self.paragraph_end();
        }
        let context = self.context();
        let cell = std::mem::take(&mut context.cell);
        context.cells.push(Element::new("td").children(cell).into());
    }

    fn row_end(&mut self) {
        let context = self.context();
        let cells = std::mem::take(&mut context.cells);
        if !cells.is_empty() {
            context.rows.push(Element::new("tr").children(cells).into());
        }
    }

    fn finish(mut self) -> Book {
        self.flush();
        while self.contexts.len() > 1 {
            self.end_group(End::Footnote);
        }
        if !self.context().pieces.is_empty() {
            self.paragraph_end();
        }
        let mut context = self.contexts.pop().expect("the body context");
        close_table(&mut context);
        let body = context.blocks;
        let mut book = self.book;
        book.notes = self.notes;
        book.title = book.title.or_else(|| super::html::first_h1(&body));
        book.chapters = split::at_headings(body, Level::Top, 0);
        book
    }
}

fn close_table(context: &mut Context) {
    if !context.cells.is_empty() {
        let cells = std::mem::take(&mut context.cells);
        context.rows.push(Element::new("tr").children(cells).into());
    }
    if !context.rows.is_empty() {
        let rows = std::mem::take(&mut context.rows);
        context.blocks.push(Element::new("table").children(rows).into());
    }
}

/// The encoding of a Windows code page.
fn codepage(cp: i32) -> Option<&'static Encoding> {
    let label = match cp {
        65001 => "utf-8",
        932 => "shift_jis",
        936 => "gbk",
        949 => "euc-kr",
        950 => "big5",
        866 => "ibm866",
        874 => "windows-874",
        20866 => "koi8-r",
        21866 => "koi8-u",
        10000 => "macintosh",
        10007 => "x-mac-cyrillic",
        1250..=1258 => return Encoding::for_label(format!("windows-{cp}").as_bytes()),
        28591..=28606 => return Encoding::for_label(format!("iso-8859-{}", cp - 28590).as_bytes()),
        _ => return None,
    };
    Encoding::for_label(label.as_bytes())
}

/// The code page of a font `\fcharset`.
fn charset_codepage(charset: i32) -> Option<i32> {
    Some(match charset {
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::plain_text;

    fn read(rtf: &str) -> Book {
        convert(rtf.as_bytes()).unwrap()
    }

    #[test]
    fn paragraphs_and_formatting() {
        let book = read(
            r"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Times;}}{\info{\title Mi libro}{\author Ana}}
\pard Caf\'e9 {\b bold \i both}\b0  plain\par
\pard\qc Second\line line\u8212?end\par}",
        );
        assert_eq!(book.title.as_deref(), Some("Mi libro"));
        assert_eq!(book.authors, ["Ana"]);
        let mut out = String::new();
        crate::xml::write_nodes(&book.chapters[0].body, &mut out);
        assert_eq!(
            out,
            "<p>Café <strong>bold </strong><strong><em>both</em></strong> plain</p>\n\
             <p style=\"text-align: center\">Second<br/>line\u{2014}end</p>\n"
        );
    }

    #[test]
    fn headings_tables_and_notes() {
        let book = read(
            r"{\rtf1{\stylesheet{\s1 heading 1;}}
\pard\s1 One\par\pard Text{\super\chftn}{\footnote\pard{\super\chftn} A note.}\par
\pard\s1 Two\par
\trowd\cellx1000\cellx2000\pard\intbl a\cell b\cell\row\pard After\par}",
        );
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.notes.len(), 1);
        assert_eq!(plain_text(&book.notes[0].body), "A note.");
        let mut out = String::new();
        crate::xml::write_nodes(&book.chapters[1].body, &mut out);
        assert!(out.contains("<table><tr><td><p>a</p>\n</td><td><p>b</p>\n</td></tr>\n</table>"), "{out}");
        assert!(out.ends_with("<p>After</p>\n"), "{out}");
    }

    #[test]
    fn code_pages_and_unicode() {
        let book = read(r"{\rtf1\ansi\ansicpg1251\uc1 \'cf\'f0\'e8\'e2\'e5\'f2 \u-10179\'3f\u-8704\'3f\par}");
        assert_eq!(plain_text(&book.chapters[0].body), "Привет \u{1F600}");
    }

    #[test]
    fn hyperlink_fields() {
        let book = read(
            r#"{\rtf1 See {\field{\*\fldinst{HYPERLINK "https://example.org"}}{\fldrslt{\ul site}}}.\par}"#,
        );
        let mut out = String::new();
        crate::xml::write_nodes(&book.chapters[0].body, &mut out);
        assert_eq!(out, "<p>See <a href=\"https://example.org\"><u>site</u></a>.</p>\n");
    }
}
