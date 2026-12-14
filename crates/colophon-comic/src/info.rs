//! `ComicInfo.xml` (the Anansi schema used by ComicRack and most taggers),
//! completed with what the file name says.

/// What a comic says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    pub title: Option<String>,
    pub series: Option<String>,
    /// Issue or chapter number, as written ("12", "12.5", "1a").
    pub number: Option<String>,
    pub volume: Option<u32>,
    /// Issues in the series.
    pub count: Option<u32>,
    pub summary: Option<String>,
    pub writer: Option<String>,
    pub penciller: Option<String>,
    pub publisher: Option<String>,
    pub year: Option<i32>,
    pub language_iso: Option<String>,
    pub manga: Manga,
    /// Right to left only when ComicInfo says `YesAndRightToLeft`.
    pub reading_direction: Direction,
    /// Per-page details from ComicInfo, when present.
    pub pages: Vec<PageInfo>,
}

/// ComicInfo's `Manga` field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Manga {
    #[default]
    Unknown,
    No,
    Yes,
    YesAndRightToLeft,
}

/// Reading direction of pages and panels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

/// One `<Page>` of ComicInfo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageInfo {
    /// Index of the page in reading order.
    pub image: usize,
    pub kind: PageKind,
    /// The image is a two-page spread.
    pub double_page: bool,
}

/// ComicInfo's page `Type`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PageKind {
    FrontCover,
    InnerCover,
    Roundup,
    #[default]
    Story,
    Advertisement,
    Editorial,
    Letters,
    Preview,
    BackCover,
    Other,
    /// Marked to be skipped by the reader.
    Deleted,
}

impl Info {
    /// Parses `ComicInfo.xml`. Unknown or malformed fields are left empty.
    pub fn parse_comic_info(bytes: &[u8]) -> Option<Info> {
        let text = decode_text(bytes);
        let doc =
            roxmltree::Document::parse(&text).map_err(|e| log::warn!("malformed ComicInfo.xml: {e}")).ok()?;
        let root = doc.root_element();
        if !root.tag_name().name().eq_ignore_ascii_case("ComicInfo") {
            return None;
        }
        let mut info = Info::default();
        for node in root.children().filter(|n| n.is_element()) {
            let text = node.text().map(str::trim).filter(|t| !t.is_empty());
            let name = node.tag_name().name();
            let string = || text.map(str::to_owned);
            match name.to_ascii_lowercase().as_str() {
                "title" => info.title = string(),
                "series" => info.series = string(),
                "number" => info.number = string(),
                "volume" => info.volume = text.and_then(|t| t.parse().ok()),
                "count" => info.count = text.and_then(|t| t.parse().ok()).filter(|&c: &u32| c > 0),
                "summary" => info.summary = string(),
                "writer" => info.writer = string(),
                "penciller" => info.penciller = string(),
                "publisher" => info.publisher = string(),
                "year" => info.year = text.and_then(|t| t.parse().ok()).filter(|&y: &i32| y > 0),
                "languageiso" => info.language_iso = string(),
                "manga" => info.manga = parse_manga(text.unwrap_or_default()),
                "pages" => info.pages = parse_pages(node),
                _ => {}
            }
        }
        if info.manga == Manga::YesAndRightToLeft {
            info.reading_direction = Direction::Rtl;
        }
        Some(info)
    }

    /// What a file name (without its extension) says: series, volume,
    /// number and year.
    pub fn from_name(stem: &str) -> Info {
        let mut info = Info::default();
        info.complete_from_name(stem);
        info
    }

    /// Fills series, volume, number and year from the file name when
    /// ComicInfo did not give them.
    pub fn complete_from_name(&mut self, stem: &str) {
        let parts = parse_name(stem);
        if self.series.is_none() {
            self.series = parts.series;
        }
        if self.volume.is_none() {
            self.volume = parts.volume;
        }
        if self.number.is_none() {
            self.number = parts.number;
        }
        if self.year.is_none() {
            self.year = parts.year;
        }
    }
}

fn parse_manga(text: &str) -> Manga {
    match text.to_ascii_lowercase().as_str() {
        "yes" => Manga::Yes,
        "yesandrighttoleft" => Manga::YesAndRightToLeft,
        "no" => Manga::No,
        _ => Manga::Unknown,
    }
}

fn parse_pages(pages: roxmltree::Node<'_, '_>) -> Vec<PageInfo> {
    let mut out: Vec<PageInfo> = pages
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("Page"))
        .filter_map(|n| {
            let image = n.attribute("Image")?.trim().parse().ok()?;
            let kind = n.attribute("Type").map(parse_kind).unwrap_or_default();
            let double_page =
                n.attribute("DoublePage").is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
            Some(PageInfo { image, kind, double_page })
        })
        .collect();
    out.sort_by_key(|p| p.image);
    out
}

fn parse_kind(text: &str) -> PageKind {
    match text.trim().to_ascii_lowercase().as_str() {
        "frontcover" => PageKind::FrontCover,
        "innercover" => PageKind::InnerCover,
        "roundup" => PageKind::Roundup,
        "story" => PageKind::Story,
        "advertisement" => PageKind::Advertisement,
        "editorial" => PageKind::Editorial,
        "letters" => PageKind::Letters,
        "preview" => PageKind::Preview,
        "backcover" => PageKind::BackCover,
        "deleted" => PageKind::Deleted,
        _ => PageKind::Other,
    }
}

/// UTF-8 (with or without BOM) or UTF-16 with a BOM.
fn decode_text(bytes: &[u8]) -> String {
    let utf16 = |be: bool| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| if be { u16::from_be_bytes(c) } else { u16::from_le_bytes(c) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, ..] => utf16(false),
        [0xFE, 0xFF, ..] => utf16(true),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// What a file name like "Series v03 c012 (2016) [Group]" says.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NameParts {
    pub series: Option<String>,
    pub volume: Option<u32>,
    pub number: Option<String>,
    pub year: Option<i32>,
}

const VOLUME_MARKERS: &[&str] = &["vol", "volume", "tome", "tomo", "v"];
const NUMBER_MARKERS: &[&str] = &["chapter", "chap", "ch", "c", "capitulo", "capítulo", "cap", "issue", "#"];

/// Parses series, volume, chapter or issue number and year from a file name
/// without extension.
pub(crate) fn parse_name(stem: &str) -> NameParts {
    let mut parts = NameParts::default();
    // Bracketed groups hold the year, the scanner, the source...: keep only the year.
    let mut plain = String::new();
    let mut depth = 0usize;
    let mut group = String::new();
    for c in stem.chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                group.clear();
                plain.push(' ');
            }
            ')' | ']' | '}' if depth > 0 => {
                depth -= 1;
                if let Ok(y) = group.trim().parse::<i32>()
                    && (1900..2100).contains(&y)
                {
                    parts.year.get_or_insert(y);
                }
            }
            _ if depth > 0 => group.push(c),
            '_' => plain.push(' '),
            _ => plain.push(c),
        }
    }

    let tokens: Vec<&str> = plain.split_whitespace().collect();
    let mut series_end = None;
    let mut bare_number = None;
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        let lower = token.to_lowercase();
        if let Some((kind, value)) = marked_number(&lower) {
            // "v03", "c012", "#5", "Vol.2"
            series_end.get_or_insert(i);
            set_marked(&mut parts, kind, value);
        } else if let Some(kind) = marker_kind(lower.trim_end_matches('.'))
            && let Some(value) = tokens.get(i + 1).and_then(|t| number_value(t))
            && (kind == Marker::Number || lower != "v" || i > 0)
        {
            // "Vol. 2", "Chapter 12"
            series_end.get_or_insert(i);
            set_marked(&mut parts, kind, value);
            i += 1;
        } else if i > 0
            && let Some(value) = number_value(token)
        {
            bare_number = Some((i, value));
        }
        i += 1;
    }
    if parts.number.is_none()
        && let Some((at, value)) = bare_number
        && series_end.is_none_or(|end| at > end)
    {
        parts.number = Some(value);
        series_end.get_or_insert(at);
    }

    let end = series_end.unwrap_or(tokens.len());
    let series = tokens[..end].join(" ");
    let series = series.trim_matches(|c: char| c.is_whitespace() || "-–—_.,:;#".contains(c));
    if !series.is_empty() {
        parts.series = Some(series.to_owned());
    }
    parts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    Volume,
    Number,
}

fn marker_kind(word: &str) -> Option<Marker> {
    if VOLUME_MARKERS.contains(&word) {
        Some(Marker::Volume)
    } else if NUMBER_MARKERS.contains(&word) {
        Some(Marker::Number)
    } else {
        None
    }
}

/// A marker glued to its number: "v03", "c012", "ch.12", "#5", "t03".
fn marked_number(lower: &str) -> Option<(Marker, String)> {
    let split = lower.find(|c: char| c.is_ascii_digit())?;
    let (marker, digits) = lower.split_at(split);
    if marker.is_empty() {
        return None;
    }
    let marker = marker.trim_end_matches('.');
    let kind = if marker == "t" { Some(Marker::Volume) } else { marker_kind(marker) }?;
    Some((kind, number_value(digits)?))
}

fn set_marked(parts: &mut NameParts, kind: Marker, value: String) {
    match kind {
        Marker::Volume => {
            if parts.volume.is_none() {
                parts.volume = value.parse().ok();
            }
        }
        Marker::Number => {
            parts.number.get_or_insert(value);
        }
    }
}

/// "012" → "12", "12.5" → "12.5", "7a" → "7a"; anything else is not a number.
fn number_value(token: &str) -> Option<String> {
    let token = token.trim_start_matches('#');
    let digits_end = token.find(|c: char| !c.is_ascii_digit()).unwrap_or(token.len());
    if digits_end == 0 {
        return None;
    }
    let rest = &token[digits_end..];
    let valid_rest = rest.is_empty()
        || (rest.len() >= 2 && rest.starts_with('.') && rest[1..].chars().all(|c| c.is_ascii_digit()))
        || (rest.len() == 1 && rest.chars().all(|c| c.is_ascii_alphabetic()));
    if !valid_rest {
        return None;
    }
    let int = token[..digits_end].trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    Some(format!("{int}{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(series: &str, volume: Option<u32>, number: Option<&str>, year: Option<i32>) -> NameParts {
        NameParts { series: Some(series.into()), volume, number: number.map(Into::into), year }
    }

    #[test]
    fn file_names() {
        assert_eq!(parse_name("Series v03 c012"), parts("Series", Some(3), Some("12"), None));
        assert_eq!(parse_name("Series - Vol. 2 #5"), parts("Series", Some(2), Some("5"), None));
        assert_eq!(parse_name("Series 012"), parts("Series", None, Some("12"), None));
        assert_eq!(
            parse_name("Batman 001 (2016) (Digital) (Zone-Empire)"),
            parts("Batman", None, Some("1"), Some(2016))
        );
        assert_eq!(
            parse_name("[Group] One Piece - Chapter 1000"),
            parts("One Piece", None, Some("1000"), None)
        );
        assert_eq!(parse_name("Berserk_v01"), parts("Berserk", Some(1), None, None));
        assert_eq!(parse_name("Spider-Man 2099 001"), parts("Spider-Man 2099", None, Some("1"), None));
        assert_eq!(parse_name("Asterix T03"), parts("Asterix", Some(3), None, None));
        assert_eq!(parse_name("Saga #12.5"), parts("Saga", None, Some("12.5"), None));
        assert_eq!(parse_name("Watchmen"), parts("Watchmen", None, None, None));
    }

    #[test]
    fn comic_info() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<ComicInfo xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Title>The Beginning</Title>
  <Series>Example</Series>
  <Number>3</Number>
  <Volume>2</Volume>
  <Count>12</Count>
  <Summary>Things happen.</Summary>
  <Year>2021</Year>
  <Writer>A. Writer</Writer>
  <Penciller>P. Artist</Penciller>
  <Publisher>Pub</Publisher>
  <LanguageISO>ja</LanguageISO>
  <Manga>YesAndRightToLeft</Manga>
  <Pages>
    <Page Image="0" Type="FrontCover" ImageWidth="800" ImageHeight="1200" />
    <Page Image="2" DoublePage="True" />
    <Page Image="1" Type="Story" />
  </Pages>
</ComicInfo>"#;
        let info = Info::parse_comic_info(xml.as_bytes()).unwrap();
        assert_eq!(info.title.as_deref(), Some("The Beginning"));
        assert_eq!(info.series.as_deref(), Some("Example"));
        assert_eq!(info.number.as_deref(), Some("3"));
        assert_eq!((info.volume, info.count, info.year), (Some(2), Some(12), Some(2021)));
        assert_eq!(info.summary.as_deref(), Some("Things happen."));
        assert_eq!(info.writer.as_deref(), Some("A. Writer"));
        assert_eq!(info.penciller.as_deref(), Some("P. Artist"));
        assert_eq!(info.publisher.as_deref(), Some("Pub"));
        assert_eq!(info.language_iso.as_deref(), Some("ja"));
        assert_eq!(info.manga, Manga::YesAndRightToLeft);
        assert_eq!(info.reading_direction, Direction::Rtl);
        assert_eq!(
            info.pages,
            [
                PageInfo { image: 0, kind: PageKind::FrontCover, double_page: false },
                PageInfo { image: 1, kind: PageKind::Story, double_page: false },
                PageInfo { image: 2, kind: PageKind::Story, double_page: true },
            ]
        );
    }

    #[test]
    fn comic_info_utf16_and_garbage() {
        let xml = "\u{feff}<ComicInfo><Series>Ñandú</Series><Manga>Yes</Manga></ComicInfo>";
        let mut bytes = vec![0xFF, 0xFE];
        for u in xml.trim_start_matches('\u{feff}').encode_utf16() {
            bytes.extend(u.to_le_bytes());
        }
        let info = Info::parse_comic_info(&bytes).unwrap();
        assert_eq!(info.series.as_deref(), Some("Ñandú"));
        assert_eq!((info.manga, info.reading_direction), (Manga::Yes, Direction::Ltr));
        assert!(Info::parse_comic_info(b"<not xml").is_none());
        assert!(Info::parse_comic_info(b"<Other/>").is_none());
    }
}
