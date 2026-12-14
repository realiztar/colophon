//! EPUB 3 Media Overlays: SMIL documents that pair a recorded narration with
//! the text, clip by clip, for read-aloud with the text highlighted.

use roxmltree::Node;

use crate::book::{Book, decode_text, resolve_href};
use crate::cfi::roxml;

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
}

/// The clips of a SMIL document (at `smil_path`) that narrate `document_path`.
fn parse_smil(source: &str, smil_path: &str, document_path: &str) -> Result<Vec<Clip>, roxmltree::Error> {
    let doc = roxml::parse(source)?;
    Ok(doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "par")
        .filter_map(|par| clip(par, smil_path, document_path))
        .collect())
}

fn clip(par: Node<'_, '_>, smil_path: &str, document_path: &str) -> Option<Clip> {
    let child = |name: &str| par.children().find(|n| n.is_element() && n.tag_name().name() == name);
    let (text_path, fragment) = resolve_href(smil_path, child("text")?.attribute("src")?)?;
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
    }
}
