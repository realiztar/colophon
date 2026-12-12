//! Hand-written parser for the EPUB CFI grammar.
//!
//! ```text
//! fragment        = "epubcfi(" path [ range ] ")"
//! path            = step local_path
//! range           = "," local_path "," local_path
//! local_path      = { step | redirected_path } [ offset ]
//! redirected_path = "!" ( offset | path )
//! step            = "/" integer [ "[" assertion "]" ]
//! offset          = ":" integer [ "[" text_assertion "]" ]
//!                 | "~" number [ "@" number ":" number ]
//!                 | "@" number ":" number
//! ```
//!
//! Inside assertions, `^` escapes the next character.

use super::{Cfi, CfiPath, Offset, SideBias, Step, TextAssertion};

/// Why a string is not a valid CFI.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid EPUB CFI at byte {position}: {message}")]
pub struct ParseError {
    pub position: usize,
    pub message: String,
}

pub(super) fn parse_cfi(input: &str) -> Result<Cfi, ParseError> {
    let mut p = Parser { s: input.as_bytes(), src: input, pos: 0 };
    p.expect_str("epubcfi(")?;
    let path = p.local_path()?;
    if path.segments.first().is_none_or(|s| s.is_empty()) {
        return Err(p.error("a CFI must start with a step"));
    }
    let range = if p.peek() == Some(b',') {
        p.pos += 1;
        let start = p.local_path()?;
        p.expect(b',')?;
        let end = p.local_path()?;
        Some((start, end))
    } else {
        None
    };
    p.expect(b')')?;
    if p.pos != p.s.len() {
        return Err(p.error("unexpected characters after the closing parenthesis"));
    }
    Ok(Cfi { path, range })
}

struct Parser<'a> {
    s: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl Parser<'_> {
    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError { position: self.pos, message: message.into() }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn expect(&mut self, c: u8) -> Result<(), ParseError> {
        if self.peek() == Some(c) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(format!("expected '{}'", c as char)))
        }
    }

    fn expect_str(&mut self, lit: &str) -> Result<(), ParseError> {
        if self.s[self.pos..].starts_with(lit.as_bytes()) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(self.error(format!("expected \"{lit}\"")))
        }
    }

    /// `{ step | "!" path } [ offset ]`. Segments are split at each `!`.
    fn local_path(&mut self) -> Result<CfiPath, ParseError> {
        let mut segments = vec![Vec::new()];
        loop {
            match self.peek() {
                Some(b'/') => {
                    let step = self.step()?;
                    segments.last_mut().expect("never empty").push(step);
                }
                Some(b'!') => {
                    self.pos += 1;
                    segments.push(Vec::new());
                }
                _ => break,
            }
        }
        let offset = match self.peek() {
            Some(b':' | b'~' | b'@') => Some(self.offset()?),
            _ => None,
        };
        // "!" must be followed by a step or an offset.
        if segments.len() > 1 && segments.last().is_some_and(Vec::is_empty) && offset.is_none() {
            return Err(self.error("'!' must be followed by a path or an offset"));
        }
        // A local path that starts with "!" keeps an empty first segment, which
        // `CfiPath::join` interprets as "continue after an indirection".
        if segments.len() == 1 && segments[0].is_empty() {
            segments.clear();
        }
        Ok(CfiPath { segments, offset })
    }

    fn step(&mut self) -> Result<Step, ParseError> {
        self.expect(b'/')?;
        let index = self.integer()?;
        let assertion = if self.peek() == Some(b'[') {
            let raw = self.assertion_body()?;
            // Step assertions are ids; ignore any parameters (";k=v").
            let values = split_unescaped(&raw, b';');
            Some(unescape(values.first().map(String::as_str).unwrap_or_default()))
        } else {
            None
        };
        Ok(Step { index, assertion })
    }

    fn offset(&mut self) -> Result<Offset, ParseError> {
        match self.peek() {
            Some(b':') => {
                self.pos += 1;
                let offset = self.integer()?;
                let assertion = if self.peek() == Some(b'[') {
                    Some(parse_text_assertion(&self.assertion_body()?))
                } else {
                    None
                };
                Ok(Offset::Character { offset, assertion })
            }
            Some(b'~') => {
                self.pos += 1;
                let seconds = self.number()?;
                let spatial = if self.peek() == Some(b'@') {
                    self.pos += 1;
                    let x = self.number()?;
                    self.expect(b':')?;
                    let y = self.number()?;
                    Some((x, y))
                } else {
                    None
                };
                Ok(Offset::Temporal { seconds, spatial })
            }
            Some(b'@') => {
                self.pos += 1;
                let x = self.number()?;
                self.expect(b':')?;
                let y = self.number()?;
                Ok(Offset::Spatial { x, y })
            }
            _ => Err(self.error("expected an offset")),
        }
    }

    fn integer(&mut self) -> Result<u32, ParseError> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if start == self.pos {
            return Err(self.error("expected an integer"));
        }
        self.src[start..self.pos].parse().map_err(|_| self.error("integer out of range"))
    }

    fn number(&mut self) -> Result<f64, ParseError> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == b'.') {
            self.pos += 1;
        }
        self.src[start..self.pos].parse().map_err(|_| self.error("expected a number"))
    }

    /// Reads `[...]` and returns the raw (still escaped) content.
    fn assertion_body(&mut self) -> Result<String, ParseError> {
        self.expect(b'[')?;
        let start = self.pos;
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated assertion")),
                Some(b'^') => self.pos += 2,
                Some(b']') => break,
                Some(_) => {
                    // Advance one UTF-8 character.
                    let ch = self.src[self.pos..].chars().next().expect("not at end");
                    self.pos += ch.len_utf8();
                }
            }
        }
        if self.pos > self.s.len() {
            return Err(self.error("dangling escape character"));
        }
        let raw = self.src[start..self.pos].to_string();
        self.pos += 1; // ']'
        Ok(raw)
    }
}

/// Splits `raw` on `sep` where it is not escaped with `^`. Keeps escapes.
fn split_unescaped(raw: &str, sep: u8) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '^' {
            let part = parts.last_mut().expect("never empty");
            part.push('^');
            if let Some(next) = chars.next() {
                part.push(next);
            }
        } else if c as u32 == u32::from(sep) {
            parts.push(String::new());
        } else {
            parts.last_mut().expect("never empty").push(c);
        }
    }
    parts
}

fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '^' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `before,after;s=b` → [`TextAssertion`].
fn parse_text_assertion(raw: &str) -> TextAssertion {
    let mut parts = split_unescaped(raw, b';').into_iter();
    let text = parts.next().unwrap_or_default();
    let mut values = split_unescaped(&text, b',').into_iter();
    let before = values.next().filter(|v| !v.is_empty()).map(|v| unescape(&v));
    let after = values.next().map(|v| unescape(&v));
    let mut side = None;
    for param in parts {
        if let Some(("s", v)) = param.split_once('=') {
            side = match v {
                "b" => Some(SideBias::Before),
                "a" => Some(SideBias::After),
                _ => None,
            };
        }
    }
    TextAssertion { before, after, side }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_input() {
        for bad in [
            "",
            "epubcfi()",
            "epubcfi(/6/4",
            "epubcfi(/6/a)",
            "epubcfi(6/4)",
            "epubcfi(/6/4[unterminated)",
            "epubcfi(/6/4!)",
            "epubcfi(/6/4)trailing",
            "epubcfi(/6/4,/2)",
        ] {
            assert!(parse_cfi(bad).is_err(), "{bad:?} should not parse");
        }
    }

    #[test]
    fn parses_indirection_and_offsets() {
        let cfi = parse_cfi("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/3:10)").unwrap();
        assert_eq!(cfi.path.segments.len(), 2);
        assert_eq!(cfi.path.segments[0][1].assertion.as_deref(), Some("chap01ref"));
        assert_eq!(cfi.path.segments[1].len(), 3);
        assert_eq!(cfi.path.offset, Some(Offset::character(10)));
    }

    #[test]
    fn parses_text_assertion_with_side_bias() {
        let cfi = parse_cfi("epubcfi(/6/4!/4/10/3:10[yyy,xxx;s=b])").unwrap();
        let Some(Offset::Character { assertion: Some(a), .. }) = cfi.path.offset else {
            panic!("missing assertion");
        };
        assert_eq!(a.before.as_deref(), Some("yyy"));
        assert_eq!(a.after.as_deref(), Some("xxx"));
        assert_eq!(a.side, Some(SideBias::Before));
    }

    #[test]
    fn parses_ranges_with_offset_only_locals() {
        let cfi = parse_cfi("epubcfi(/6/4!/4/10/1,:5,:9)").unwrap();
        let (start, end) = cfi.range.as_ref().unwrap();
        assert!(start.segments.is_empty());
        assert_eq!(start.offset, Some(Offset::character(5)));
        assert_eq!(end.offset, Some(Offset::character(9)));
    }

    #[test]
    fn parses_range_locals_with_indirection() {
        let cfi = parse_cfi("epubcfi(/6/4,!/4/2/1:0,!/6/2/1:3)").unwrap();
        assert_eq!(cfi.start().to_string(), "/6/4!/4/2/1:0");
        assert_eq!(cfi.end().to_string(), "/6/4!/6/2/1:3");
        assert_eq!(cfi.to_string(), "epubcfi(/6/4,!/4/2/1:0,!/6/2/1:3)");
    }
}
