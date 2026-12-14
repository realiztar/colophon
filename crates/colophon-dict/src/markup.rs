//! Markup to readable plain text: HTML (StarDict `h`, Wiktionary), Pango
//! markup (`g`) and XDXF (`x`).
//!
//! Tags are dropped; block elements, `<br>` and list items become line
//! breaks, list items get a bullet or their number, entities are decoded.
//! Not a full HTML parser: enough for dictionary definitions.

/// How whitespace and tags are treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Markup {
    /// Whitespace collapses; layout comes from the tags.
    Html,
    /// Pango markup: line breaks are real newlines.
    Pango,
    /// XDXF: real newlines, `<k>` headwords and `<tr>` transcriptions.
    Xdxf,
}

/// Converts markup to plain text with line breaks.
pub(crate) fn to_text(input: &str, markup: Markup) -> String {
    let mut out = Text::new(markup != Markup::Html);
    let mut lists: Vec<Option<u32>> = Vec::new();
    let mut rest = input;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.find("-->").map_or("", |end| &after[end + 3..]);
                continue;
            }
            let Some((tag, after)) = parse_tag(rest) else {
                out.push_char('<');
                rest = &rest[1..];
                continue;
            };
            rest = after;
            if !tag.closing && matches!(tag.name.as_str(), "script" | "style") {
                let close = format!("</{}", tag.name);
                rest = find_ignore_case(rest, &close).map_or("", |at| {
                    let tail = &rest[at..];
                    tail.find('>').map_or("", |end| &tail[end + 1..])
                });
                continue;
            }
            handle_tag(&tag, markup, &mut out, &mut lists);
        } else if c == '&' {
            match decode_entity(rest) {
                Some((decoded, len)) => {
                    decoded.into_iter().for_each(|ch| out.push_char(ch));
                    rest = &rest[len..];
                }
                None => {
                    out.push_char('&');
                    rest = &rest[1..];
                }
            }
        } else {
            out.push_char(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out.finish()
}

/// Decodes the entities of a plain string (no tags).
pub(crate) fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        match decode_entity(&rest[at..]) {
            Some((decoded, len)) => {
                out.extend(decoded);
                rest = &rest[at + len..];
            }
            None => {
                out.push('&');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Debug)]
struct Tag {
    name: String,
    closing: bool,
}

/// Parses `<name ...>` at the start of `s`; returns the tag and what follows.
fn parse_tag(s: &str) -> Option<(Tag, &str)> {
    let body = &s[1..];
    let (closing, body) = match body.strip_prefix('/') {
        Some(b) => (true, b),
        None => (false, body),
    };
    let name_len =
        body.find(|c: char| !(c.is_ascii_alphanumeric() || c == ':' || c == '-')).unwrap_or(body.len());
    if name_len == 0 || !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
        // "<!DOCTYPE ...>", "<?xml ...?>": skip; a lone "<" is text.
        if body.starts_with(['!', '?']) {
            return body.find('>').map(|end| (Tag { name: String::new(), closing: false }, &body[end + 1..]));
        }
        return None;
    }
    let name = body[..name_len].to_ascii_lowercase();
    // Find the closing '>' outside quoted attribute values.
    let mut quote = None;
    for (i, c) in body[name_len..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some((Tag { name, closing }, &body[name_len + i + 1..])),
            (None, '<') => return None,
            _ => {}
        }
    }
    None
}

fn handle_tag(tag: &Tag, markup: Markup, out: &mut Text, lists: &mut Vec<Option<u32>>) {
    let name = tag.name.as_str();
    if markup == Markup::Xdxf {
        match (name, tag.closing) {
            ("tr", false) => return out.push_str("["),
            ("tr", true) => return out.push_str("]"),
            ("k", true) => return out.soft_break(),
            ("def", _) => return out.soft_break(),
            _ => {}
        }
    }
    match name {
        "br" => out.hard_break(),
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "table" | "section"
        | "article" | "header" | "footer" | "dl" | "pre" | "hr" | "tr" | "figure" | "center" => {
            out.block_break();
            if name == "pre" {
                out.preformatted += if tag.closing { -1 } else { 1 };
            }
        }
        "ul" | "ol" => {
            out.soft_break();
            if tag.closing {
                lists.pop();
            } else {
                lists.push((name == "ol").then_some(0));
            }
        }
        "li" if !tag.closing => {
            out.soft_break();
            let depth = lists.len().max(1);
            out.push_raw(&"  ".repeat(depth - 1));
            match lists.last_mut() {
                Some(Some(n)) => {
                    *n += 1;
                    let marker = format!("{n}. ");
                    out.push_raw(&marker);
                }
                _ => out.push_raw("• "),
            }
        }
        "li" => out.soft_break(),
        "dt" => out.soft_break(),
        "dd" if !tag.closing => {
            out.soft_break();
            out.push_raw("  ");
        }
        "dd" => out.soft_break(),
        "td" | "th" if tag.closing => out.push_char(' '),
        _ => {}
    }
}

/// Builds the text: collapses whitespace in HTML, keeps track of line starts.
struct Text {
    out: String,
    keep_whitespace: bool,
    preformatted: i32,
    pending_space: bool,
    /// A tag just ended the line, so a newline right after it in the text
    /// is the same break.
    absorb_newline: bool,
}

impl Text {
    fn new(keep_whitespace: bool) -> Text {
        Text {
            out: String::new(),
            keep_whitespace,
            preformatted: 0,
            pending_space: false,
            absorb_newline: false,
        }
    }

    fn at_line_start(&self) -> bool {
        self.out.is_empty() || self.out.ends_with('\n')
    }

    fn push_char(&mut self, c: char) {
        if c == '\r' {
            return;
        }
        if self.keep_whitespace || self.preformatted > 0 {
            if c == '\n' {
                if !std::mem::take(&mut self.absorb_newline) {
                    self.hard_break();
                }
            } else {
                self.absorb_newline = false;
                self.flush_space();
                self.out.push(if c == '\u{a0}' { ' ' } else { c });
            }
            return;
        }
        if c.is_whitespace() {
            if !self.at_line_start() {
                self.pending_space = true;
            }
        } else {
            self.flush_space();
            self.out.push(c);
        }
    }

    fn push_str(&mut self, s: &str) {
        s.chars().for_each(|c| self.push_char(c));
    }

    /// Text that is never collapsed (list markers, indentation).
    fn push_raw(&mut self, s: &str) {
        self.pending_space = false;
        self.absorb_newline = false;
        self.out.push_str(s);
    }

    fn flush_space(&mut self) {
        if self.pending_space && !self.at_line_start() {
            self.out.push(' ');
        }
        self.pending_space = false;
    }

    /// `<br>` or a newline in Pango and XDXF: always a new line.
    fn hard_break(&mut self) {
        self.pending_space = false;
        self.absorb_newline = false;
        // Trailing spaces never end a line.
        let trimmed = self.out.trim_end_matches([' ', '\t']).len();
        self.out.truncate(trimmed);
        self.out.push('\n');
    }

    /// The end of a block or list item: a new line unless already at one.
    fn soft_break(&mut self) {
        if self.at_line_start() {
            self.pending_space = false;
        } else {
            self.hard_break();
            self.absorb_newline = true;
        }
    }

    /// A paragraph boundary: at most one empty line between blocks.
    fn block_break(&mut self) {
        if !self.out.is_empty() {
            self.soft_break();
            if !self.out.ends_with("\n\n") {
                self.out.push('\n');
            }
        }
    }

    fn finish(self) -> String {
        let mut out = String::with_capacity(self.out.len());
        let mut blank_lines = 0;
        for line in self.out.lines() {
            let line = line.trim_end();
            if line.trim().is_empty() {
                blank_lines += 1;
                continue;
            }
            if !out.is_empty() {
                out.push_str(if blank_lines > 0 { "\n\n" } else { "\n" });
            }
            blank_lines = 0;
            out.push_str(line);
        }
        out
    }
}

fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let lower = haystack.to_ascii_lowercase();
    lower.find(&needle.to_ascii_lowercase())
}

/// Decodes the entity at the start of `s` (which starts with '&'): the
/// character (none for a soft hyphen) and the bytes it took. `None` when it
/// isn't a known entity.
fn decode_entity(s: &str) -> Option<(Option<char>, usize)> {
    let body = &s[1..];
    let end = body.find(';').filter(|&e| e <= 32)?;
    let name = &body[..end];
    let ch = if let Some(num) = name.strip_prefix('#') {
        let value = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => num.parse().ok(),
        };
        value.and_then(char::from_u32)?
    } else {
        ENTITIES.binary_search_by(|(n, _)| n.cmp(&name)).ok().map(|i| ENTITIES[i].1)?
    };
    let ch = match ch {
        '\u{a0}' => Some(' '),
        '\u{ad}' => None,
        c => Some(c),
    };
    Some((ch, end + 2))
}

/// HTML 4 named entities (and `apos`), sorted by name.
const ENTITIES: &[(&str, char)] = &[
    ("AElig", 'Æ'),
    ("Aacute", 'Á'),
    ("Acirc", 'Â'),
    ("Agrave", 'À'),
    ("Alpha", 'Α'),
    ("Aring", 'Å'),
    ("Atilde", 'Ã'),
    ("Auml", 'Ä'),
    ("Beta", 'Β'),
    ("Ccedil", 'Ç'),
    ("Chi", 'Χ'),
    ("Dagger", '‡'),
    ("Delta", 'Δ'),
    ("ETH", 'Ð'),
    ("Eacute", 'É'),
    ("Ecirc", 'Ê'),
    ("Egrave", 'È'),
    ("Epsilon", 'Ε'),
    ("Eta", 'Η'),
    ("Euml", 'Ë'),
    ("Gamma", 'Γ'),
    ("Iacute", 'Í'),
    ("Icirc", 'Î'),
    ("Igrave", 'Ì'),
    ("Iota", 'Ι'),
    ("Iuml", 'Ï'),
    ("Kappa", 'Κ'),
    ("Lambda", 'Λ'),
    ("Mu", 'Μ'),
    ("Ntilde", 'Ñ'),
    ("Nu", 'Ν'),
    ("OElig", 'Œ'),
    ("Oacute", 'Ó'),
    ("Ocirc", 'Ô'),
    ("Ograve", 'Ò'),
    ("Omega", 'Ω'),
    ("Omicron", 'Ο'),
    ("Oslash", 'Ø'),
    ("Otilde", 'Õ'),
    ("Ouml", 'Ö'),
    ("Phi", 'Φ'),
    ("Pi", 'Π'),
    ("Prime", '″'),
    ("Psi", 'Ψ'),
    ("Rho", 'Ρ'),
    ("Scaron", 'Š'),
    ("Sigma", 'Σ'),
    ("THORN", 'Þ'),
    ("Tau", 'Τ'),
    ("Theta", 'Θ'),
    ("Uacute", 'Ú'),
    ("Ucirc", 'Û'),
    ("Ugrave", 'Ù'),
    ("Upsilon", 'Υ'),
    ("Uuml", 'Ü'),
    ("Xi", 'Ξ'),
    ("Yacute", 'Ý'),
    ("Yuml", 'Ÿ'),
    ("Zeta", 'Ζ'),
    ("aacute", 'á'),
    ("acirc", 'â'),
    ("acute", '´'),
    ("aelig", 'æ'),
    ("agrave", 'à'),
    ("alefsym", 'ℵ'),
    ("alpha", 'α'),
    ("amp", '&'),
    ("and", '∧'),
    ("ang", '∠'),
    ("apos", '\u{27}'),
    ("aring", 'å'),
    ("asymp", '≈'),
    ("atilde", 'ã'),
    ("auml", 'ä'),
    ("bdquo", '„'),
    ("beta", 'β'),
    ("brvbar", '¦'),
    ("bull", '•'),
    ("cap", '∩'),
    ("ccedil", 'ç'),
    ("cedil", '¸'),
    ("cent", '¢'),
    ("chi", 'χ'),
    ("circ", 'ˆ'),
    ("clubs", '♣'),
    ("cong", '≅'),
    ("copy", '©'),
    ("crarr", '↵'),
    ("cup", '∪'),
    ("curren", '¤'),
    ("dArr", '⇓'),
    ("dagger", '†'),
    ("darr", '↓'),
    ("deg", '°'),
    ("delta", 'δ'),
    ("diams", '♦'),
    ("divide", '÷'),
    ("eacute", 'é'),
    ("ecirc", 'ê'),
    ("egrave", 'è'),
    ("empty", '∅'),
    ("emsp", '\u{2003}'),
    ("ensp", '\u{2002}'),
    ("epsilon", 'ε'),
    ("equiv", '≡'),
    ("eta", 'η'),
    ("eth", 'ð'),
    ("euml", 'ë'),
    ("euro", '€'),
    ("exist", '∃'),
    ("fnof", 'ƒ'),
    ("forall", '∀'),
    ("frac12", '½'),
    ("frac14", '¼'),
    ("frac34", '¾'),
    ("frasl", '⁄'),
    ("gamma", 'γ'),
    ("ge", '≥'),
    ("gt", '>'),
    ("hArr", '⇔'),
    ("harr", '↔'),
    ("hearts", '♥'),
    ("hellip", '…'),
    ("iacute", 'í'),
    ("icirc", 'î'),
    ("iexcl", '¡'),
    ("igrave", 'ì'),
    ("image", 'ℑ'),
    ("infin", '∞'),
    ("int", '∫'),
    ("iota", 'ι'),
    ("iquest", '¿'),
    ("isin", '∈'),
    ("iuml", 'ï'),
    ("kappa", 'κ'),
    ("lArr", '⇐'),
    ("lambda", 'λ'),
    ("lang", '〈'),
    ("laquo", '«'),
    ("larr", '←'),
    ("lceil", '⌈'),
    ("ldquo", '“'),
    ("le", '≤'),
    ("lfloor", '⌊'),
    ("lowast", '∗'),
    ("loz", '◊'),
    ("lrm", '\u{200e}'),
    ("lsaquo", '‹'),
    ("lsquo", '‘'),
    ("lt", '<'),
    ("macr", '¯'),
    ("mdash", '—'),
    ("micro", 'µ'),
    ("middot", '·'),
    ("minus", '−'),
    ("mu", 'μ'),
    ("nabla", '∇'),
    ("nbsp", '\u{a0}'),
    ("ndash", '–'),
    ("ne", '≠'),
    ("ni", '∋'),
    ("not", '¬'),
    ("notin", '∉'),
    ("nsub", '⊄'),
    ("ntilde", 'ñ'),
    ("nu", 'ν'),
    ("oacute", 'ó'),
    ("ocirc", 'ô'),
    ("oelig", 'œ'),
    ("ograve", 'ò'),
    ("oline", '‾'),
    ("omega", 'ω'),
    ("omicron", 'ο'),
    ("oplus", '⊕'),
    ("or", '∨'),
    ("ordf", 'ª'),
    ("ordm", 'º'),
    ("oslash", 'ø'),
    ("otilde", 'õ'),
    ("otimes", '⊗'),
    ("ouml", 'ö'),
    ("para", '¶'),
    ("part", '∂'),
    ("permil", '‰'),
    ("perp", '⊥'),
    ("phi", 'φ'),
    ("pi", 'π'),
    ("piv", 'ϖ'),
    ("plusmn", '±'),
    ("pound", '£'),
    ("prime", '′'),
    ("prod", '∏'),
    ("prop", '∝'),
    ("psi", 'ψ'),
    ("quot", '"'),
    ("rArr", '⇒'),
    ("radic", '√'),
    ("rang", '〉'),
    ("raquo", '»'),
    ("rarr", '→'),
    ("rceil", '⌉'),
    ("rdquo", '”'),
    ("real", 'ℜ'),
    ("reg", '®'),
    ("rfloor", '⌋'),
    ("rho", 'ρ'),
    ("rlm", '\u{200f}'),
    ("rsaquo", '›'),
    ("rsquo", '’'),
    ("sbquo", '‚'),
    ("scaron", 'š'),
    ("sdot", '⋅'),
    ("sect", '§'),
    ("shy", '\u{ad}'),
    ("sigma", 'σ'),
    ("sigmaf", 'ς'),
    ("sim", '∼'),
    ("spades", '♠'),
    ("sub", '⊂'),
    ("sube", '⊆'),
    ("sum", '∑'),
    ("sup", '⊃'),
    ("sup1", '¹'),
    ("sup2", '²'),
    ("sup3", '³'),
    ("supe", '⊇'),
    ("szlig", 'ß'),
    ("tau", 'τ'),
    ("there4", '∴'),
    ("theta", 'θ'),
    ("thetasym", 'ϑ'),
    ("thinsp", '\u{2009}'),
    ("thorn", 'þ'),
    ("tilde", '˜'),
    ("times", '×'),
    ("trade", '™'),
    ("uArr", '⇑'),
    ("uacute", 'ú'),
    ("uarr", '↑'),
    ("ucirc", 'û'),
    ("ugrave", 'ù'),
    ("uml", '¨'),
    ("upsih", 'ϒ'),
    ("upsilon", 'υ'),
    ("uuml", 'ü'),
    ("weierp", '℘'),
    ("xi", 'ξ'),
    ("yacute", 'ý'),
    ("yen", '¥'),
    ("yuml", 'ÿ'),
    ("zeta", 'ζ'),
    ("zwj", '\u{200d}'),
    ("zwnj", '\u{200c}'),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_blocks_lists_and_entities() {
        let html = "<b>casa</b> <i>f.</i><br>\n  Edificio   para <a href=\"x\">vivir</a>.\
            <ol><li>Uno &amp; dos</li><li>Tres&nbsp;&#8212; &#x41;&eacute;</li></ol>\
            <ul><li>a</li><li>b<ul><li>c</li></ul></li></ul><p>Fin &unknown; &lt;x&gt;</p>";
        assert_eq!(
            to_text(html, Markup::Html),
            "casa f.\nEdificio para vivir.\n1. Uno & dos\n2. Tres — Aé\n• a\n• b\n  • c\n\nFin &unknown; <x>"
        );
    }

    #[test]
    fn scripts_comments_and_stray_brackets() {
        let html = "a<!-- hidden --> < b<script>var x = '<p>';</script><style>p{}</style> c > d";
        assert_eq!(to_text(html, Markup::Html), "a < b c > d");
    }

    #[test]
    fn pango_keeps_newlines() {
        let pango = "<b>word</b>\n<span foreground=\"blue\">n.</span>  a  thing\n\n\n<i>more</i>";
        assert_eq!(to_text(pango, Markup::Pango), "word\nn.  a  thing\n\nmore");
    }

    #[test]
    fn xdxf_headwords_and_transcriptions() {
        let xdxf = "<k>run</k>\n<tr>rʌn</tr> <abr>v.</abr> to move fast\n<ex>I run daily</ex>";
        assert_eq!(to_text(xdxf, Markup::Xdxf), "run\n[rʌn] v. to move fast\nI run daily");
    }

    #[test]
    fn entities_alone() {
        assert_eq!(decode_entities("a &amp; b &apos;c&apos; &#233; &zz; &"), "a & b 'c' é &zz; &");
        assert!(ENTITIES.windows(2).all(|w| w[0].0 < w[1].0));
    }
}
