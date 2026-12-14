//! What a book uses, for the reader UI: fixed layout, reading direction,
//! vertical writing, MathML, SVG, audio, video, scripts, media overlays, ruby,
//! embedded fonts and languages.
//!
//! Read from the package and from one plain-text scan of the content documents
//! and stylesheets: no XML parsing, so it is cheap even for long books.

use crate::book::{Book, decode_text, non_empty};
use crate::lang::primary_subtag;

const APPLE_DISPLAY_OPTIONS: &str = "/META-INF/com.apple.ibooks.display-options.xml";
const FONT_EXTENSIONS: &[&str] = &["ttf", "otf", "woff", "woff2"];

/// What a book uses.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Features {
    /// Fixed layout: `rendition:layout` is `pre-paginated` for the whole book
    /// (or every spine item), or the EPUB 2 / Apple fixed-layout flags are set.
    pub fixed_layout: bool,
    /// `rendition:spread` as declared (`auto`, `none`, `landscape`, `both`).
    pub rendition_spread: Option<String>,
    /// Spine `page-progression-direction="rtl"`.
    pub page_progression_rtl: bool,
    /// Some stylesheet or style sets `writing-mode: vertical-*` (or `tb-rl`).
    pub vertical_writing: bool,
    pub has_mathml: bool,
    pub has_svg: bool,
    pub has_audio: bool,
    pub has_video: bool,
    /// Manifest items marked `scripted`, JavaScript files or `<script>` elements.
    pub has_scripts: bool,
    /// Manifest `media-overlay` attributes or SMIL documents.
    pub has_media_overlays: bool,
    pub has_ruby: bool,
    /// Font files in the manifest.
    pub embedded_fonts: usize,
    /// The languages declared in the metadata, as written, then those of
    /// content documents (`<html lang>`) not already covered that hold at
    /// least a tenth of the text (a license page in English does not make a
    /// Spanish novel bilingual).
    pub languages: Vec<String>,
}

impl Book {
    /// What the book uses. The first call reads the manifest and scans every
    /// content document and stylesheet once; later calls are free.
    pub fn features(&self) -> Features {
        self.features.get_or_init(|| read_features(self)).clone()
    }
}

fn read_features(book: &Book) -> Features {
    let epub = book.epub();
    let meta = epub.metadata();
    let meta_value = |property: &str| meta.by_property(property).find_map(|m| non_empty(m.value()));
    let spine = epub.spine();
    let every_item_fixed = !spine.is_empty()
        && spine.iter().all(|item| item.properties().has_property("rendition:layout-pre-paginated"));
    let mut features = Features {
        fixed_layout: meta_value("rendition:layout").is_some_and(|v| v == "pre-paginated")
            // EPUB 2 (Kobo, Amazon): <meta name="fixed-layout" content="true"/>.
            || meta_value("fixed-layout").is_some_and(|v| v.eq_ignore_ascii_case("true"))
            || every_item_fixed
            || apple_fixed_layout(book),
        rendition_spread: meta_value("rendition:spread"),
        page_progression_rtl: book.metadata().rtl,
        languages: Vec::new(),
        ..Features::default()
    };

    for item in epub.manifest().iter() {
        let media_type = item.media_type().to_ascii_lowercase();
        let properties = item.properties();
        features.has_mathml |= properties.has_property("mathml");
        features.has_svg |= properties.has_property("svg") || media_type == "image/svg+xml";
        features.has_scripts |= properties.has_property("scripted") || media_type.contains("javascript");
        features.has_audio |= media_type.starts_with("audio/");
        features.has_video |= media_type.starts_with("video/");
        features.has_media_overlays |= item.media_overlay().is_some() || media_type == "application/smil+xml";
        let path = item.href().path().decode().into_owned();
        let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        if item.kind().is_font() || FONT_EXTENSIONS.contains(&extension.as_str()) {
            features.embedded_fonts += 1;
        }
        if media_type == "text/css" && !features.vertical_writing {
            match book.resource(&path) {
                Ok(css) => features.vertical_writing = has_vertical_writing(&decode_text(css)),
                Err(e) => log::warn!("unreadable stylesheet: {e}"),
            }
        }
    }

    for language in &book.metadata().languages {
        push_language(&mut features.languages, language, false);
    }
    // Languages of documents, with the bytes of markup in each.
    let mut document_languages: Vec<(String, usize)> = Vec::new();
    let mut total = 0;
    for (index, item) in book.spine().iter().enumerate() {
        if !item.media_type.contains("html") {
            continue;
        }
        let source = match book.document(index) {
            Ok(source) => source,
            Err(e) => {
                log::warn!("unreadable document: {e}");
                continue;
            }
        };
        total += source.len();
        let mut root_seen = false;
        for (at, name) in start_tags(&source) {
            match name.to_ascii_lowercase().as_str() {
                "html" if !root_seen => {
                    root_seen = true;
                    if let Some(language) = root_language(&source[at..]) {
                        match document_languages.iter_mut().find(|(l, _)| l.eq_ignore_ascii_case(&language)) {
                            Some((_, bytes)) => *bytes += source.len(),
                            None => document_languages.push((language, source.len())),
                        }
                    }
                }
                "math" => features.has_mathml = true,
                "svg" => features.has_svg = true,
                "ruby" => features.has_ruby = true,
                "script" => features.has_scripts = true,
                "audio" => features.has_audio = true,
                "video" => features.has_video = true,
                _ => {}
            }
        }
        // `style` attributes and `<style>` elements.
        features.vertical_writing |= has_vertical_writing(&source);
    }
    for (language, bytes) in document_languages {
        if bytes * 10 >= total {
            push_language(&mut features.languages, &language, true);
        }
    }
    features
}

/// Adds `language` unless already listed; with `by_primary`, unless a language
/// with the same primary subtag is (`es` after `es-AR`).
fn push_language(languages: &mut Vec<String>, language: &str, by_primary: bool) {
    let language = language.trim();
    let Some(primary) = primary_subtag(language) else { return };
    let known = languages.iter().any(|l| {
        l.eq_ignore_ascii_case(language) || (by_primary && primary_subtag(l).as_deref() == Some(&primary))
    });
    if !known {
        languages.push(language.to_string());
    }
}

/// Apple's `com.apple.ibooks.display-options.xml` with `fixed-layout` set.
fn apple_fixed_layout(book: &Book) -> bool {
    if !book.epub().contains_resource(APPLE_DISPLAY_OPTIONS) {
        return false;
    }
    let Ok(bytes) = book.resource(APPLE_DISPLAY_OPTIONS) else { return false };
    let source = decode_text(bytes);
    let Ok(doc) = roxmltree::Document::parse(&source) else { return false };
    doc.descendants().any(|n| {
        n.has_tag_name("option")
            && n.attribute("name") == Some("fixed-layout")
            && n.text().is_some_and(|t| t.trim() == "true")
    })
}

/// Start tags in markup, as (byte offset of the `<`, local name): `<m:math …>`
/// gives `math`. A plain scan: tags inside comments or CDATA count too.
pub(crate) fn start_tags(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = source.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(found) = bytes[at..].iter().position(|&b| b == b'<') {
            let open = at + found;
            let start = open + 1;
            let len = bytes[start..]
                .iter()
                .position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-' | b'.')))
                .unwrap_or(bytes.len() - start);
            at = start + len;
            if len > 0 && bytes[start].is_ascii_alphabetic() {
                let name = &source[start..start + len];
                return Some((open, name.rsplit(':').next().unwrap_or(name)));
            }
        }
        at = bytes.len();
        None
    })
}

/// The `lang` (or `xml:lang`) of the start tag at the beginning of `tag`.
fn root_language(tag: &str) -> Option<String> {
    let tag = &tag[..tag.find('>')?];
    let mut rest = tag;
    while let Some(i) = rest.find("lang") {
        let before = rest[..i].bytes().last();
        let after = rest[i + 4..].trim_start();
        rest = &rest[i + 4..];
        if !matches!(before, Some(b' ' | b'\t' | b'\n' | b'\r' | b':')) {
            continue;
        }
        let Some(value) = after.strip_prefix('=').map(str::trim_start) else { continue };
        let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\'')) else { continue };
        let value = &value[1..];
        let language = value[..value.find(quote)?].trim();
        if !language.is_empty() {
            return Some(language.to_string());
        }
    }
    None
}

/// Whether CSS (a stylesheet, or a document with `style`) sets a vertical
/// `writing-mode` (also `-epub-` and `-webkit-` prefixed, and the old `tb-rl`).
fn has_vertical_writing(css: &str) -> bool {
    css.match_indices("writing-mode").any(|(i, name)| {
        let Some(value) = css[i + name.len()..].trim_start().strip_prefix(':') else { return false };
        let value = value.trim_start().trim_start_matches(['"', '\'']);
        let head = value.get(..8).unwrap_or(value).to_ascii_lowercase();
        head.starts_with("vertical") || head.starts_with("tb")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{epub, package, xhtml};

    #[test]
    fn scans_start_tags() {
        let tags: Vec<&str> = start_tags("<?xml?><!DOCTYPE html><html><m:math/> a < b <ruby>x</ruby></html>")
            .map(|(_, name)| name)
            .collect();
        assert_eq!(tags, ["html", "math", "ruby"]);
    }

    #[test]
    fn finds_root_language() {
        assert_eq!(root_language(r#"<html xmlns="x" xml:lang="ja" lang="ja">"#).as_deref(), Some("ja"));
        assert_eq!(root_language("<html lang='es-AR'>").as_deref(), Some("es-AR"));
        assert_eq!(root_language(r#"<html xmlns="x" data-slang="no">"#), None);
    }

    #[test]
    fn detects_vertical_writing() {
        assert!(has_vertical_writing("html { -epub-writing-mode: vertical-rl; }"));
        assert!(has_vertical_writing(r#"<p style="writing-mode:tb-rl">x</p>"#));
        assert!(!has_vertical_writing("body { writing-mode: horizontal-tb }"));
        assert!(!has_vertical_writing("no css here"));
    }

    #[test]
    fn summarizes_a_rich_book() {
        let manifest = r#"
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml" properties="mathml svg scripted"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="style.css" media-type="text/css"/>
    <item id="f1" href="fonts/a.otf" media-type="font/otf"/>
    <item id="f2" href="fonts/b.woff" media-type="application/octet-stream"/>
    <item id="v" href="clip.mp4" media-type="video/mp4"/>"#;
        let metadata = r#"<dc:language>ja</dc:language>
    <meta property="rendition:layout">pre-paginated</meta>
    <meta property="rendition:spread">landscape</meta>"#;
        let spine =
            r#"<spine page-progression-direction="rtl"><itemref idref="c1"/><itemref idref="c2"/></spine>"#;
        let opf = package("3.0", metadata, manifest, spine);
        let nav = xhtml(r#"<nav epub:type="toc"><ol><li><a href="c1.xhtml">1</a></li></ol></nav>"#);
        let c1 = xhtml(
            r#"<p><ruby>漢<rt>kan</rt></ruby></p><math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math>"#,
        );
        let c2 = xhtml("<p>Fin</p>").replace("<html ", r#"<html lang="fr" "#);
        let book = Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/c1.xhtml", c1.as_bytes()),
            ("OEBPS/c2.xhtml", c2.as_bytes()),
            ("OEBPS/style.css", b"html { writing-mode: vertical-rl }"),
            ("OEBPS/fonts/a.otf", b"font"),
            ("OEBPS/fonts/b.woff", b"font"),
            ("OEBPS/clip.mp4", b"mp4"),
        ]))
        .expect("a fixed-layout book still opens");
        let features = book.features();
        assert!(features.fixed_layout);
        assert_eq!(features.rendition_spread.as_deref(), Some("landscape"));
        assert!(features.page_progression_rtl);
        assert!(features.vertical_writing);
        assert!(features.has_mathml && features.has_svg && features.has_ruby && features.has_scripts);
        assert!(features.has_video && !features.has_audio && !features.has_media_overlays);
        assert_eq!(features.embedded_fonts, 2);
        assert_eq!(features.languages, ["en", "ja", "fr"]);
    }

    #[test]
    fn every_pre_paginated_spine_item_makes_a_fixed_layout_book() {
        let manifest = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="p1" href="p1.xhtml" media-type="application/xhtml+xml"/>
    <item id="p2" href="p2.xhtml" media-type="application/xhtml+xml"/>"#;
        let nav = xhtml(r#"<nav epub:type="toc"><ol><li><a href="p1.xhtml">1</a></li></ol></nav>"#);
        let page = xhtml("<p>Page</p>");
        let features = |p2_properties: &str| {
            let spine = format!(
                r#"<spine><itemref idref="p1" properties="rendition:layout-pre-paginated page-spread-left"/>
    <itemref idref="p2" properties="{p2_properties}"/></spine>"#
            );
            let opf = package("3.0", "", manifest, &spine);
            Book::from_bytes(epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/nav.xhtml", nav.as_bytes()),
                ("OEBPS/p1.xhtml", page.as_bytes()),
                ("OEBPS/p2.xhtml", page.as_bytes()),
            ]))
            .unwrap()
            .features()
        };
        assert!(features("rendition:layout-pre-paginated page-spread-right").fixed_layout);
        assert!(!features("page-spread-right").fixed_layout);
    }

    #[test]
    fn languages_of_small_documents_do_not_count() {
        let manifest = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="license" href="license.xhtml" media-type="application/xhtml+xml"/>"#;
        let metadata = "<dc:language>es</dc:language>";
        let spine = r#"<spine><itemref idref="c1"/><itemref idref="license"/></spine>"#;
        let opf = package("3.0", metadata, manifest, spine).replace("<dc:language>en</dc:language>", "");
        let nav = xhtml(r#"<nav epub:type="toc"><ol><li><a href="c1.xhtml">1</a></li></ol></nav>"#);
        let novel =
            xhtml(&"<p>En un lugar de la Mancha…</p>".repeat(100)).replace("<html ", r#"<html lang="es" "#);
        let license = xhtml("<p>License</p>").replace("<html ", r#"<html lang="en" "#);
        let book = Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/c1.xhtml", novel.as_bytes()),
            ("OEBPS/license.xhtml", license.as_bytes()),
        ]))
        .unwrap();
        assert_eq!(book.features().languages, ["es"]);
    }

    #[test]
    fn plain_book_uses_nothing_special() {
        let manifest = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="style.css" media-type="text/css"/>"#;
        let opf = package("3.0", "", manifest, r#"<spine><itemref idref="c1"/></spine>"#);
        let nav = xhtml(r#"<nav epub:type="toc"><ol><li><a href="c1.xhtml">1</a></li></ol></nav>"#);
        let c1 = xhtml("<p>Plain <em>text</em>.</p>").replace("<html ", r#"<html xml:lang="en-GB" "#);
        let book = Book::from_bytes(epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/c1.xhtml", c1.as_bytes()),
            ("OEBPS/style.css", b"p { text-indent: 1em }"),
        ]))
        .unwrap();
        let features = book.features();
        assert_eq!(features, Features { languages: vec!["en".into()], ..Features::default() });
    }
}
