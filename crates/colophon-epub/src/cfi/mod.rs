//! EPUB Canonical Fragment Identifiers (EPUB CFI 1.1).
//!
//! A CFI names a position (or a range) inside a book in a way that does not
//! depend on layout: it is a path through the DOM of the package document and,
//! after the `!` indirection, of a content document. That is what makes reading
//! positions and highlights survive font, size and margin changes.
//!
//! ```text
//! epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/3:10)
//!         └ spine ┘└ item ┘ └─ path in the XHTML ──┘ └ character offset
//! ```
//!
//! Element children are counted with even indices (2, 4, 6…). Odd indices name the
//! runs of non-element content between them (1 = before the first element child,
//! 3 = between the first and second…). Character offsets count UTF-16 code units,
//! like DOM offsets do, so CFIs interoperate with browser-based readers.
//!
//! This module holds the data model, the parser and the serializer. [`dom`] maps
//! CFIs to DOM positions and back, for any DOM implementing [`dom::CfiDom`].

pub mod dom;
mod parse;
pub mod roxml;

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

pub use parse::ParseError;

/// One `/n[assertion]` step of a CFI path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Even: the n/2-th element child. Odd: the run of text before/after an element.
    pub index: u32,
    /// Optional id assertion (`[id]`), used to recover when the index is stale.
    pub assertion: Option<String>,
}

impl Step {
    pub fn new(index: u32) -> Self {
        Self { index, assertion: None }
    }

    pub fn with_assertion(index: u32, assertion: impl Into<String>) -> Self {
        Self { index, assertion: Some(assertion.into()) }
    }

    pub fn is_element(&self) -> bool {
        self.index.is_multiple_of(2)
    }
}

/// Which side of a position a CFI prefers when it falls on a boundary (`;s=b` / `;s=a`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideBias {
    Before,
    After,
}

/// Text location assertion: `[before,after;s=b]`. Lets a resolver re-anchor a
/// position if the text was edited.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextAssertion {
    pub before: Option<String>,
    pub after: Option<String>,
    pub side: Option<SideBias>,
}

/// The terminal offset of a CFI path.
#[derive(Debug, Clone, PartialEq)]
pub enum Offset {
    /// `:n` — character offset in UTF-16 code units.
    Character { offset: u32, assertion: Option<TextAssertion> },
    /// `~t[@x:y]` — temporal offset in seconds (audio/video), optionally with a spatial one.
    Temporal { seconds: f64, spatial: Option<(f64, f64)> },
    /// `@x:y` — spatial offset in percent of an image or video.
    Spatial { x: f64, y: f64 },
}

impl Offset {
    pub fn character(offset: u32) -> Self {
        Offset::Character { offset, assertion: None }
    }
}

/// A path: one or more segments joined by `!` indirections, plus an optional offset.
///
/// The first segment of a book-level CFI walks the package document (spine and
/// itemref); the second walks the content document.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CfiPath {
    pub segments: Vec<Vec<Step>>,
    pub offset: Option<Offset>,
}

impl CfiPath {
    pub fn new(segments: Vec<Vec<Step>>, offset: Option<Offset>) -> Self {
        Self { segments, offset }
    }

    /// Appends `local` to this path, as a range does with its parent path.
    pub fn join(&self, local: &CfiPath) -> CfiPath {
        let mut segments = self.segments.clone();
        let mut local_segments = local.segments.iter();
        if let Some(first) = local_segments.next() {
            match segments.last_mut() {
                Some(last) => last.extend(first.iter().cloned()),
                None => segments.push(first.clone()),
            }
        }
        segments.extend(local_segments.cloned());
        CfiPath { segments, offset: local.offset.clone() }
    }

    /// Compares two paths in document order. Assertions are ignored.
    pub fn cmp_position(&self, other: &CfiPath) -> Ordering {
        let a = self.segments.iter().flatten().map(|s| s.index);
        let b = other.segments.iter().flatten().map(|s| s.index);
        match a.cmp(b) {
            Ordering::Equal => cmp_offsets(self.offset.as_ref(), other.offset.as_ref()),
            ord => ord,
        }
    }
}

fn cmp_offsets(a: Option<&Offset>, b: Option<&Offset>) -> Ordering {
    fn key(o: Option<&Offset>) -> (f64, f64) {
        match o {
            None => (-1.0, 0.0),
            Some(Offset::Character { offset, .. }) => (f64::from(*offset), 0.0),
            Some(Offset::Temporal { seconds, .. }) => (*seconds, 0.0),
            Some(Offset::Spatial { x, y }) => (*y, *x),
        }
    }
    let (a, b) = (key(a), key(b));
    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
}

/// A complete `epubcfi(...)`: a position, or a range when `range` is set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cfi {
    /// The position, or the common parent of a range.
    pub path: CfiPath,
    /// Start and end of a range, relative to `path`.
    pub range: Option<(CfiPath, CfiPath)>,
}

impl Cfi {
    pub fn position(path: CfiPath) -> Self {
        Self { path, range: None }
    }

    pub fn is_range(&self) -> bool {
        self.range.is_some()
    }

    /// The start position (the position itself if this is not a range).
    pub fn start(&self) -> CfiPath {
        match &self.range {
            Some((start, _)) => self.path.join(start),
            None => self.path.clone(),
        }
    }

    /// The end position (the position itself if this is not a range).
    pub fn end(&self) -> CfiPath {
        match &self.range {
            Some((_, end)) => self.path.join(end),
            None => self.path.clone(),
        }
    }

    /// Builds a range from two absolute paths, factoring out their common parent.
    pub fn range_between(start: &CfiPath, end: &CfiPath) -> Cfi {
        let a = flatten(start);
        let b = flatten(end);
        // Longest common prefix of steps (same segment, same index).
        let mut k =
            a.iter().zip(&b).take_while(|((sa, ta), (sb, tb))| sa == sb && ta.index == tb.index).count();
        // The parent may swallow a path's last step only when both paths end in the
        // same text run; then the locals are bare offsets (`epubcfi(/4/10/1,:5,:9)`).
        let both_end_in_same_run =
            k == a.len() && k == b.len() && a.last().is_some_and(|(_, s)| !s.is_element());
        if (k == a.len() || k == b.len()) && !both_end_in_same_run {
            k = k.saturating_sub(1);
        }
        let parent = regroup(&a[..k], None);
        let boundary_segment = a.get(k.wrapping_sub(1)).map(|(s, _)| *s);
        let local = |flat: &[(usize, Step)], offset: &Option<Offset>| {
            let mut path = regroup(&flat[k..], offset.clone());
            // A local that starts in a later segment than the parent's last step
            // begins with an indirection: represent it with an empty first segment.
            if let (Some(boundary), Some((first, _))) = (boundary_segment, flat.get(k))
                && *first > boundary
            {
                path.segments.insert(0, Vec::new());
            }
            path
        };
        Cfi { path: parent, range: Some((local(&a, &start.offset), local(&b, &end.offset))) }
    }
}

/// Flattens a path into `(segment index, step)` pairs.
fn flatten(path: &CfiPath) -> Vec<(usize, Step)> {
    path.segments.iter().enumerate().flat_map(|(i, seg)| seg.iter().map(move |s| (i, s.clone()))).collect()
}

/// Inverse of [`flatten`] for a slice of it: groups steps back into segments.
fn regroup(flat: &[(usize, Step)], offset: Option<Offset>) -> CfiPath {
    let mut segments: Vec<Vec<Step>> = Vec::new();
    let mut current = None;
    for (seg, step) in flat {
        if current != Some(*seg) {
            segments.push(Vec::new());
            current = Some(*seg);
        }
        segments.last_mut().expect("pushed above").push(step.clone());
    }
    CfiPath { segments, offset }
}

impl FromStr for Cfi {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse::parse_cfi(s)
    }
}

// ---------------------------------------------------------------------------
// Serialization
// ---------------------------------------------------------------------------

/// Escapes the characters that are special inside CFI assertions.
fn escape(value: &str, out: &mut String) {
    for c in value.chars() {
        if matches!(c, '^' | '[' | ']' | '(' | ')' | ',' | ';' | '=') {
            out.push('^');
        }
        out.push(c);
    }
}

fn write_number(n: f64, out: &mut String) {
    // Shortest decimal form without trailing zeros, as the grammar requires.
    let mut s = format!("{n}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    out.push_str(&s);
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = format!("/{}", self.index);
        if let Some(a) = &self.assertion {
            s.push('[');
            escape(a, &mut s);
            s.push(']');
        }
        f.write_str(&s)
    }
}

impl fmt::Display for Offset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = String::new();
        match self {
            Offset::Character { offset, assertion } => {
                s.push(':');
                s.push_str(&offset.to_string());
                if let Some(a) = assertion {
                    s.push('[');
                    if let Some(before) = &a.before {
                        escape(before, &mut s);
                    }
                    if a.after.is_some() {
                        s.push(',');
                        escape(a.after.as_deref().unwrap_or_default(), &mut s);
                    }
                    match a.side {
                        Some(SideBias::Before) => s.push_str(";s=b"),
                        Some(SideBias::After) => s.push_str(";s=a"),
                        None => {}
                    }
                    s.push(']');
                }
            }
            Offset::Temporal { seconds, spatial } => {
                s.push('~');
                write_number(*seconds, &mut s);
                if let Some((x, y)) = spatial {
                    s.push('@');
                    write_number(*x, &mut s);
                    s.push(':');
                    write_number(*y, &mut s);
                }
            }
            Offset::Spatial { x, y } => {
                s.push('@');
                write_number(*x, &mut s);
                s.push(':');
                write_number(*y, &mut s);
            }
        }
        f.write_str(&s)
    }
}

impl fmt::Display for CfiPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, segment) in self.segments.iter().enumerate() {
            if i > 0 {
                f.write_str("!")?;
            }
            for step in segment {
                write!(f, "{step}")?;
            }
        }
        if let Some(offset) = &self.offset {
            write!(f, "{offset}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Cfi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "epubcfi({}", self.path)?;
        if let Some((start, end)) = &self.range {
            write!(f, ",{start},{end}")?;
        }
        f.write_str(")")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(s: &str) {
        let cfi: Cfi = s.parse().unwrap_or_else(|e| panic!("{s}: {e}"));
        assert_eq!(cfi.to_string(), s, "round trip of {s}");
    }

    #[test]
    fn round_trips_spec_examples() {
        // Examples from the EPUB CFI specification.
        round_trip("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/3:10)");
        round_trip("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/2/1:3)");
        round_trip("epubcfi(/6/4[chap01ref]!/4[body01]/16[svgimg])");
        round_trip("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/1:0)");
        round_trip("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/2/1:0)");
        round_trip("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/2/1:3)");
        round_trip("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05],/2/1:1,/3:4)");
        round_trip("epubcfi(/6/4[chap01ref]!/4[body01]/10[para05]/3:10[yyy,xxx;s=b])");
        round_trip("epubcfi(/6/4!/4/10/1,:5,:9)");
        round_trip("epubcfi(/6/14[chap05ref]!/4[body01]/10/2/1:3[2^[1^]])");
        round_trip("epubcfi(/4/2/16~23.5@10:20)");
        round_trip("epubcfi(/4/2/16@10.5:20)");
    }

    #[test]
    fn unescapes_assertions() {
        let cfi: Cfi = "epubcfi(/6/14[chap05ref]!/4[body01]/10/2/1:3[2^[1^]])".parse().unwrap();
        match cfi.path.offset {
            Some(Offset::Character { offset: 3, assertion: Some(a) }) => {
                assert_eq!(a.before.as_deref(), Some("2[1]"));
            }
            other => panic!("unexpected offset {other:?}"),
        }
    }

    #[test]
    fn orders_positions_in_document_order() {
        let mut cfis: Vec<CfiPath> = [
            "epubcfi(/6/4!/4/10/3:10)",
            "epubcfi(/6/4!/4/10/1:0)",
            "epubcfi(/6/4!/4/10)",
            "epubcfi(/6/6!/4/2/1:0)",
            "epubcfi(/6/4!/4/10/3:2)",
            "epubcfi(/6/4!/4/12/1:0)",
        ]
        .iter()
        .map(|s| s.parse::<Cfi>().unwrap().path)
        .collect();
        cfis.sort_by(|a, b| a.cmp_position(b));
        let sorted: Vec<String> = cfis.iter().map(|p| p.to_string()).collect();
        assert_eq!(
            sorted,
            vec![
                "/6/4!/4/10",
                "/6/4!/4/10/1:0",
                "/6/4!/4/10/3:2",
                "/6/4!/4/10/3:10",
                "/6/4!/4/12/1:0",
                "/6/6!/4/2/1:0",
            ]
        );
    }

    #[test]
    fn range_start_and_end_join_parent() {
        let cfi: Cfi = "epubcfi(/6/4[chap01ref]!/4[body01]/10[para05],/2/1:1,/3:4)".parse().unwrap();
        assert_eq!(cfi.start().to_string(), "/6/4[chap01ref]!/4[body01]/10[para05]/2/1:1");
        assert_eq!(cfi.end().to_string(), "/6/4[chap01ref]!/4[body01]/10[para05]/3:4");
    }

    #[test]
    fn builds_ranges_from_two_positions() {
        let a: Cfi = "epubcfi(/6/4!/4/10/2/1:1)".parse().unwrap();
        let b: Cfi = "epubcfi(/6/4!/4/10/3:4)".parse().unwrap();
        let range = Cfi::range_between(&a.path, &b.path);
        assert_eq!(range.to_string(), "epubcfi(/6/4!/4/10,/2/1:1,/3:4)");
        assert_eq!(range.start(), a.path);
        assert_eq!(range.end(), b.path);

        // Same text run: the locals collapse to bare offsets.
        let a: Cfi = "epubcfi(/6/4!/4/10/1:5)".parse().unwrap();
        let b: Cfi = "epubcfi(/6/4!/4/10/1:9)".parse().unwrap();
        let range = Cfi::range_between(&a.path, &b.path);
        assert_eq!(range.to_string(), "epubcfi(/6/4!/4/10/1,:5,:9)");
        assert_eq!(range.start(), a.path);
        assert_eq!(range.end(), b.path);

        // Different chapters.
        let a: Cfi = "epubcfi(/6/4!/4/10/1:5)".parse().unwrap();
        let b: Cfi = "epubcfi(/6/6!/4/2/1:3)".parse().unwrap();
        let range = Cfi::range_between(&a.path, &b.path);
        assert_eq!(range.start(), a.path);
        assert_eq!(range.end(), b.path);
    }
}
