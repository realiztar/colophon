//! Parsing the XML of FB2, DOCX and ODT with roxmltree, tolerating the HTML
//! entities (`&nbsp;`) that hand-made FB2 files often contain.

use roxmltree::{Document, Node, ParsingOptions};

use crate::{Error, Result};

fn options<'i>() -> ParsingOptions<'i> {
    ParsingOptions { allow_dtd: true, ..ParsingOptions::default() }
}

/// Parses `text` and calls `f` with the document. On an unknown entity, the
/// text is parsed again with HTML entities as character references.
pub(crate) fn with_document<T>(
    text: &str,
    format: &'static str,
    f: impl FnOnce(&Document<'_>) -> Result<T>,
) -> Result<T> {
    match Document::parse_with_options(text, options()) {
        Ok(doc) => f(&doc),
        Err(
            roxmltree::Error::UnknownEntityReference(..) | roxmltree::Error::MalformedEntityReference(..),
        ) => {
            let fixed = numeric_entities(text);
            let doc = Document::parse_with_options(&fixed, options())
                .map_err(|e| Error::unreadable(format, e.to_string()))?;
            f(&doc)
        }
        Err(e) => Err(Error::unreadable(format, e.to_string())),
    }
}

/// Parses machine-written XML (Office documents), which needs no fallback.
pub(crate) fn parse<'i>(text: &'i str, format: &'static str) -> Result<Document<'i>> {
    Document::parse_with_options(text, options()).map_err(|e| Error::unreadable(format, e.to_string()))
}

/// The first child element with this local name.
pub(crate) fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

/// Child elements with this local name.
pub(crate) fn children<'a, 'i: 'a>(
    node: Node<'a, 'i>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    node.children().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

/// An attribute by local name, whatever its namespace.
pub(crate) fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

/// All text inside a node.
pub(crate) fn text(node: Node<'_, '_>) -> String {
    node.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect()
}

/// Replaces HTML named entities with character references; unknown ones
/// become literal text.
fn numeric_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let name_end = rest[1..].find(|c: char| !c.is_ascii_alphanumeric()).map(|i| i + 1);
        match name_end {
            Some(end) if end > 1 && rest[end..].starts_with(';') => {
                let name = &rest[1..end];
                if matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") {
                    out.push_str(&rest[..=end]);
                } else if let Some(code) = entity(name) {
                    out.push_str(&format!("&#{code};"));
                } else {
                    out.push_str("&amp;");
                    out.push_str(&rest[1..=end]);
                }
                rest = &rest[end + 1..];
            }
            _ if rest[1..].starts_with('#') => {
                out.push('&');
                rest = &rest[1..];
            }
            _ => {
                out.push_str("&amp;");
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<u32> {
    const LATIN1: [&str; 96] = [
        "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf", "laquo",
        "not", "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro", "para", "middot",
        "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest", "Agrave", "Aacute",
        "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml", "Igrave",
        "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times",
        "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute",
        "acirc", "atilde", "auml", "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml", "igrave",
        "iacute", "icirc", "iuml", "eth", "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml", "divide",
        "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute", "thorn", "yuml",
    ];
    if let Some(i) = LATIN1.iter().position(|n| *n == name) {
        return Some(160 + i as u32);
    }
    Some(match name {
        "ndash" => 8211,
        "mdash" => 8212,
        "lsquo" => 8216,
        "rsquo" => 8217,
        "sbquo" => 8218,
        "ldquo" => 8220,
        "rdquo" => 8221,
        "bdquo" => 8222,
        "hellip" => 8230,
        "bull" => 8226,
        "prime" => 8242,
        "trade" => 8482,
        "euro" => 8364,
        "OElig" => 338,
        "oelig" => 339,
        "thinsp" => 8201,
        "ensp" => 8194,
        "emsp" => 8195,
        "zwnj" => 8204,
        "zwj" => 8205,
        "dagger" => 8224,
        "Dagger" => 8225,
        "larr" => 8592,
        "rarr" => 8594,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tolerates_html_entities() {
        let fixed = numeric_entities("a&nbsp;b &mdash; &amp; &#169; &bogus; R&D");
        assert_eq!(fixed, "a&#160;b &#8212; &amp; &#169; &amp;bogus; R&amp;D");
        let title = with_document("<a>x&nbsp;y</a>", "test", |doc| Ok(text(doc.root_element()))).unwrap();
        assert_eq!(title, "x\u{a0}y");
    }
}
