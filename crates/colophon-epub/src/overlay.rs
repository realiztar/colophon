//! EPUB 3 Media Overlays: SMIL documents that pair a recorded narration with
//! the text, clip by clip, for read-aloud with the text highlighted.

use std::collections::HashMap;

use roxmltree::{Document, Node, NodeId};

use crate::book::{Book, decode_text, resolve_href};
use crate::cfi::dom::{DomPoint, generate};
use crate::cfi::{Cfi, CfiPath, roxml};

/// One narrated piece of a content document.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Id of the element of the content document read in this clip.
    pub text_fragment: String,
    /// Absolute decoded path of the audio file.
    pub audio_path: String,
    /// Start of the clip in the audio file, in seconds.
    pub begin: f64,
    /// End of the clip in seconds; `f64::INFINITY` when it runs to the end of the file.
    pub end: f64,
}

impl Book {
    /// The narration of spine item `spine_index`, clip by clip in reading order,
    /// from the SMIL document its manifest item names in `media-overlay`. `None`
    /// when it has no media overlay, or the overlay can't be read.
    pub fn media_overlay(&self, spine_index: usize) -> Option<Vec<Clip>> {
        let item = self.spine().get(spine_index)?;
        let smil = self.epub().manifest().by_id(&item.idref)?.media_overlay()?;
        let smil_path = smil.href().path().decode().into_owned();
        let source = decode_text(self.resource(&smil_path).ok()?);
        match parse_smil(&source, &smil_path, &item.path) {
            Ok(clips) => Some(clips),
            Err(e) => {
                log::warn!("unreadable media overlay {smil_path}: {e}");
                None
            }
        }
    }

    /// Whether spine item `spine_index` has a media overlay, without reading it.
    pub fn has_media_overlay(&self, spine_index: usize) -> bool {
        self.spine()
            .get(spine_index)
            .and_then(|item| self.epub().manifest().by_id(&item.idref))
            .is_some_and(|item| item.media_overlay().is_some())
    }

    /// Whether the book holds a file at `path` (absolute and decoded), without
    /// reading it: the audio or video an element names, say.
    pub fn has_resource(&self, path: &str) -> bool {
        let encoded = path.replace('%', "%25").replace('#', "%23").replace('?', "%3F");
        self.epub().contains_resource(encoded.as_str())
    }

    /// Where the text of the elements with these ids is in document
    /// `spine_index`: from its first character to its last, as EPUB CFIs
    /// inside the document (`epubcfi(/4/2/2[c01s0002]/1:0)`), the form the
    /// reader's highlights keep. `None` for an id that is not there or has
    /// no text. The document is read once for all of them.
    pub fn fragment_ranges(&self, spine_index: usize, ids: &[String]) -> Vec<Option<(String, String)>> {
        let Ok(source) = self.document(spine_index) else { return vec![None; ids.len()] };
        let source = roxml::xml_compatible(&source);
        let Ok(doc) = roxml::parse(&source) else { return vec![None; ids.len()] };
        let by_id = elements_by_id(&doc);
        ids.iter().map(|id| text_range(&doc, *by_id.get(id.as_str())?)).collect()
    }
}

/// Every element with an `id` (or `xml:id`), by it.
fn elements_by_id<'a>(doc: &'a Document<'_>) -> HashMap<&'a str, NodeId> {
    let mut found = HashMap::new();
    for node in doc.descendants().filter(Node::is_element) {
        let id =
            node.attribute("id").or_else(|| node.attribute(("http://www.w3.org/XML/1998/namespace", "id")));
        if let Some(id) = id {
            found.entry(id).or_insert(node.id());
        }
    }
    found
}

/// The CFIs of the first and last visible characters inside `element`.
fn text_range(doc: &Document<'_>, element: NodeId) -> Option<(String, String)> {
    let element = doc.get_node(element)?;
    let texts: Vec<Node<'_, '_>> = element
        .descendants()
        .filter(|n| n.is_text() && n.text().is_some_and(|t| !t.trim().is_empty()))
        .collect();
    let (first, last) = (texts.first()?, texts.last()?);
    let first_text = first.text().unwrap_or_default();
    let last_text = last.text().unwrap_or_default();
    let start = DomPoint::Text { node: first.id(), offset: first_text.len() - first_text.trim_start().len() };
    let end = DomPoint::Text { node: last.id(), offset: last_text.trim_end().len() };
    let cfi = |point| {
        let (steps, offset) = generate(doc, point).ok()?;
        Some(Cfi::position(CfiPath::new(vec![steps], offset)).to_string())
    };
    Some((cfi(start)?, cfi(end)?))
}

/// The namespace of `epub:textref`.
const OPS_NS: &str = "http://www.idpf.org/2007/ops";

/// The clips of a SMIL document (at `smil_path`) that narrate `document_path`,
/// in reading order: the `par`s in the order they come, through nested `seq`s.
fn parse_smil(source: &str, smil_path: &str, document_path: &str) -> Result<Vec<Clip>, roxmltree::Error> {
    let doc = roxml::parse(source)?;
    let mut clips = Vec::new();
    walk(doc.root_element(), smil_path, None, document_path, &mut clips);
    Ok(clips)
}

/// The clips under `node`. `textref` is the document the nearest `seq` (or
/// `body`) around names in `epub:textref`: a `text` that names only a
/// fragment (`#p3`) is of that document.
fn walk(
    node: Node<'_, '_>,
    smil_path: &str,
    textref: Option<&str>,
    document_path: &str,
    clips: &mut Vec<Clip>,
) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "par" {
            clips.extend(clip(child, smil_path, textref, document_path));
            continue;
        }
        let own = child
            .attribute((OPS_NS, "textref"))
            .or_else(|| child.attributes().find(|a| a.name() == "textref").map(|a| a.value()))
            .and_then(|href| resolve_href(smil_path, href))
            .map(|(path, _)| path);
        walk(child, smil_path, own.as_deref().or(textref), document_path, clips);
    }
}

fn clip(par: Node<'_, '_>, smil_path: &str, textref: Option<&str>, document_path: &str) -> Option<Clip> {
    let child = |name: &str| par.children().find(|n| n.is_element() && n.tag_name().name() == name);
    let src = child("text")?.attribute("src")?.trim();
    let (text_path, fragment) = match (src.strip_prefix('#'), textref) {
        (Some(fragment), Some(textref)) => (textref.to_string(), Some(fragment.to_string())),
        _ => resolve_href(smil_path, src)?,
    };
    if text_path != document_path {
        return None;
    }
    let audio = child("audio")?;
    let (audio_path, _) = resolve_href(smil_path, audio.attribute("src")?)?;
    let begin = match audio.attribute("clipBegin") {
        Some(value) => parse_clock(value)?,
        None => 0.0,
    };
    let end = match audio.attribute("clipEnd") {
        Some(value) => parse_clock(value)?,
        None => f64::INFINITY,
    };
    Some(Clip { text_fragment: fragment.filter(|f| !f.is_empty())?, audio_path, begin, end })
}

/// Parses a SMIL clock value into seconds: full (`0:00:01.500`) or partial
/// (`01:02`, `00:10.5`) clock values, and timecounts (`1.5s`, `500ms`,
/// `2min`, `1h`, `12.3`, which is seconds).
pub fn parse_clock(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.contains(':') {
        let parts: Vec<&str> = value.split(':').collect();
        let (hours, minutes, seconds) = match parts.as_slice() {
            [h, m, s] => (number(h)?, number(m)?, number(s)?),
            [m, s] => (0.0, number(m)?, number(s)?),
            _ => return None,
        };
        return Some(hours * 3600.0 + minutes * 60.0 + seconds);
    }
    let (number_part, scale) = if let Some(n) = value.strip_suffix("ms") {
        (n, 0.001)
    } else if let Some(n) = value.strip_suffix("min") {
        (n, 60.0)
    } else if let Some(n) = value.strip_suffix('h') {
        (n, 3600.0)
    } else if let Some(n) = value.strip_suffix('s') {
        (n, 1.0)
    } else {
        (value, 1.0)
    };
    Some(number(number_part)? * scale)
}

/// A plain decimal number: digits with an optional fraction, no sign or exponent.
fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    let valid = !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && s.bytes().filter(|&b| b == b'.').count() <= 1
        && s != ".";
    if valid { s.parse().ok() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{epub, package, xhtml};

    #[test]
    fn parses_clock_values() {
        let cases = [
            ("0:00:01.500", 1.5),
            ("1:02:03", 3723.0),
            ("01:02", 62.0),
            ("00:10.5", 10.5),
            ("1.5s", 1.5),
            ("500ms", 0.5),
            ("2min", 120.0),
            ("1h", 3600.0),
            ("12.25", 12.25),
            (" 3s ", 3.0),
        ];
        for (text, seconds) in cases {
            assert_eq!(parse_clock(text), Some(seconds), "{text}");
        }
        for bad in ["", "abc", "-1s", "1:2:3:4", "1e3", "..", "1.2.3s", ":"] {
            assert_eq!(parse_clock(bad), None, "{bad}");
        }
    }

    const SMIL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<smil xmlns="http://www.w3.org/ns/SMIL" xmlns:epub="http://www.idpf.org/2007/ops" version="3.0">
  <body>
    <seq id="s1" epub:textref="../Text/c1.xhtml" epub:type="chapter">
      <par id="p1">
        <text src="../Text/c1.xhtml#t1"/>
        <audio src="../Audio/c1.mp3" clipBegin="0:00:00.000" clipEnd="0:00:01.500"/>
      </par>
      <seq id="s2">
        <par id="p2">
          <text src="../Text/c1.xhtml#t2"/>
          <audio src="../Audio/c1.mp3" clipBegin="1.5s" clipEnd="3200ms"/>
        </par>
      </seq>
      <par id="p3">
        <text src="../Text/c1.xhtml#t3"/>
        <audio src="../Audio/c1.mp3" clipBegin="00:03.2"/>
      </par>
      <par id="other"><text src="../Text/c2.xhtml#x"/><audio src="../Audio/c2.mp3"/></par>
    </seq>
  </body>
</smil>"#;

    #[test]
    fn reads_the_media_overlay_of_a_spine_item() {
        let manifest = r#"
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="Text/c1.xhtml" media-type="application/xhtml+xml" media-overlay="mo1"/>
    <item id="c2" href="Text/c2.xhtml" media-type="application/xhtml+xml"/>
    <item id="mo1" href="Overlays/c1.smil" media-type="application/smil+xml"/>
    <item id="a1" href="Audio/c1.mp3" media-type="audio/mpeg"/>"#;
        let metadata = r##"<meta property="media:duration" refines="#mo1">0:00:05</meta>
    <meta property="media:duration">0:00:05</meta>"##;
        let opf = package(
            "3.0",
            metadata,
            manifest,
            r#"<spine><itemref idref="c1"/><itemref idref="c2"/></spine>"#,
        );
        let nav = xhtml(r#"<nav epub:type="toc"><ol><li><a href="Text/c1.xhtml">1</a></li></ol></nav>"#);
        let chapter = xhtml(r#"<p id="t1">One.</p><p id="t2">Two.</p><p id="t3">Three.</p>"#);
        let book = Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/Text/c1.xhtml", chapter.as_bytes()),
            ("OEBPS/Text/c2.xhtml", chapter.as_bytes()),
            ("OEBPS/Overlays/c1.smil", SMIL.as_bytes()),
            ("OEBPS/Audio/c1.mp3", b"ID3"),
        ]))
        .unwrap();

        let clips = book.media_overlay(0).expect("chapter 1 has a media overlay");
        assert_eq!(clips.len(), 3);
        assert_eq!(clips[0].text_fragment, "t1");
        assert_eq!(clips[0].audio_path, "/OEBPS/Audio/c1.mp3");
        assert_eq!((clips[0].begin, clips[0].end), (0.0, 1.5));
        assert_eq!((clips[1].begin, clips[1].end), (1.5, 3.2));
        assert_eq!(clips[2].text_fragment, "t3");
        assert!((clips[2].begin - 3.2).abs() < 1e-9);
        assert_eq!(clips[2].end, f64::INFINITY);

        assert_eq!(book.media_overlay(1), None);
        assert_eq!(book.media_overlay(9), None);
        assert!(book.features().has_media_overlays);
        assert!(book.has_media_overlay(0) && !book.has_media_overlay(1) && !book.has_media_overlay(9));
        assert!(book.has_resource("/OEBPS/Audio/c1.mp3") && !book.has_resource("/OEBPS/Audio/c2.mp3"));

        let ids = ["t1", "t3", "missing"].map(String::from);
        let ranges = book.fragment_ranges(0, &ids);
        assert_eq!(ranges.len(), 3);
        let (start, end) = ranges[0].clone().expect("t1 has text");
        assert!(start.contains("[t1]") && start.ends_with(":0)"), "{start}");
        assert!(end.contains("[t1]") && end.ends_with(":4)"), "{end}");
        assert!(ranges[1].is_some());
        assert_eq!(ranges[2], None);
    }

    #[test]
    fn follows_textref_and_nested_seqs() {
        let smil = r##"<smil xmlns="http://www.w3.org/ns/SMIL" xmlns:epub="http://www.idpf.org/2007/ops" version="3.0">
  <body epub:textref="../Text/c1.xhtml">
    <par><text src="#a"/><audio src="../Audio/one.ogg" clipBegin="0s" clipEnd="1s"/></par>
    <seq epub:textref="../Text/c2.xhtml#part">
      <par><text src="#b"/><audio src="../Audio/one.ogg" clipBegin="1s" clipEnd="2s"/></par>
      <seq>
        <par><text src="#c"/><audio src="../Audio/two.ogg" clipBegin="0s" clipEnd="2s"/></par>
      </seq>
      <par><text src="../Text/c1.xhtml#d"/><audio src="../Audio/one.ogg" clipBegin="2s"/></par>
    </seq>
    <par><text src="#e"/><audio src="../Audio/one.ogg" clipBegin="5s" clipEnd="6s"/></par>
    <par><text src="#no-audio"/></par>
  </body>
</smil>"##;
        let ids = |document: &str| -> Vec<String> {
            parse_smil(smil, "/OEBPS/Overlays/c.smil", document)
                .unwrap()
                .into_iter()
                .map(|c| c.text_fragment)
                .collect()
        };
        assert_eq!(ids("/OEBPS/Text/c1.xhtml"), ["a", "d", "e"]);
        assert_eq!(ids("/OEBPS/Text/c2.xhtml"), ["b", "c"]);
        let clips = parse_smil(smil, "/OEBPS/Overlays/c.smil", "/OEBPS/Text/c2.xhtml").unwrap();
        assert_eq!(clips[1].audio_path, "/OEBPS/Audio/two.ogg");
        assert_eq!((clips[1].begin, clips[1].end), (0.0, 2.0));
    }

    #[test]
    fn fragment_ranges_skip_white_space_and_span_children() {
        let source = xhtml(
            "<p id=\"p\">\n  <span id=\"s1\">Call me</span> <em>Ishmael</em>.\n</p><img id=\"i\" src=\"x.png\"/>",
        );
        let doc = roxml::parse(&source).unwrap();
        let by_id = elements_by_id(&doc);
        let (start, end) = text_range(&doc, by_id["p"]).unwrap();
        // The paragraph starts at "Call", in the span, and ends after the
        // full stop, in the paragraph's last text.
        assert_eq!(start, "epubcfi(/4/2[p]/2[s1]/1:0)");
        assert_eq!(end, "epubcfi(/4/2[p]/5:1)");
        assert_eq!(text_range(&doc, by_id["i"]), None);
    }
}
