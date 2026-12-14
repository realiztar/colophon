//! HTML and XHTML: parsed leniently with html5ever, then rebuilt as clean
//! XHTML. Structure, text, links, images and footnotes are kept; scripts,
//! forms, frames, embeds and most styling are dropped.

mod css;
pub(crate) mod dom;

use std::borrow::Cow;

pub(crate) use css::ClassStyles;
use css::Style;
use dom::{Handle, NodeData};
use html5ever::ns;

use super::Loader;
use crate::model::{Book, Element, MAX_DEPTH, Node, PAGE_BREAK, Resources, collapse_whitespace, walk};
use crate::split::{self, Level};

/// Documents shorter than this (in characters) stay one chapter.
const SPLIT_ABOVE: usize = 20_000;

pub(crate) fn convert(bytes: &[u8], load: Loader<'_>) -> Book {
    let text = decode(bytes);
    let mut book = Book::default();
    let mut resolver = LocalFiles { load, resources: &mut book.resources, inline: 0 };
    let doc = read(&text, &mut resolver, ClassStyles::default());
    book.title = doc.title.or_else(|| first_h1(&doc.body));
    book.authors = doc.authors;
    book.language = doc.language;
    book.description = doc.description;
    book.chapters = split::at_headings(doc.body, Level::Top, SPLIT_ABOVE);
    book
}

/// Decodes an HTML file: by BOM, else the declared charset, else UTF-8 or
/// Windows-1252.
pub(crate) fn decode(bytes: &[u8]) -> String {
    let label = crate::text::xml_declared_encoding(bytes).or_else(|| meta_charset(bytes));
    crate::text::decode_as(bytes, label.as_deref())
}

fn meta_charset(bytes: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    let at = head.find("charset=")? + "charset=".len();
    let value: String = head[at..]
        .trim_start_matches(['"', '\''])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
        .collect();
    (!value.is_empty()).then_some(value)
}

pub(crate) fn first_h1(body: &[Node]) -> Option<String> {
    let mut found = None;
    walk(body, &mut |e| {
        if found.is_none() && e.name == "h1" {
            found = Some(e.text()).map(|t| collapse_whitespace(&t)).filter(|t| !t.is_empty());
        }
    });
    found
}

/// Element attributes by local name.
#[derive(Debug, Default)]
pub(crate) struct Attrs(Vec<(String, String)>);

impl Attrs {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// What the sanitizer asks of the format it reads.
pub(crate) trait Resolver {
    /// Href of the image an `<img>` shows, after adding it to the book.
    fn image(&mut self, attrs: &Attrs) -> Option<String>;

    /// Text of a stylesheet a `<link>` points to.
    fn stylesheet(&mut self, _href: &str) -> Option<String> {
        None
    }

    /// A link's href in the book; `None` drops it.
    fn link(&mut self, href: &str) -> Option<String> {
        default_link(href)
    }

    /// An `id` for an element that has none (e.g. from MOBI's `aid`).
    fn extra_id(&mut self, _attrs: &Attrs) -> Option<String> {
        None
    }
}

/// External links stay; `page.html#x` becomes `#x` (the import is one
/// document); other relative links and scripts are dropped.
pub(crate) fn default_link(href: &str) -> Option<String> {
    let href = href.trim();
    if href.starts_with('#') {
        return Some(href.to_string());
    }
    let lower = href.to_ascii_lowercase();
    if ["http://", "https://", "mailto:", "ftp://", "tel:"].iter().any(|s| lower.starts_with(s)) {
        return Some(href.to_string());
    }
    if lower.contains(':') {
        return None;
    }
    href.split_once('#').map(|(_, f)| format!("#{f}"))
}

/// Images next to an HTML or Markdown file, and `data:` images.
pub(crate) struct LocalFiles<'a> {
    pub load: Loader<'a>,
    pub resources: &'a mut Resources,
    pub inline: usize,
}

impl Resolver for LocalFiles<'_> {
    fn image(&mut self, attrs: &Attrs) -> Option<String> {
        let src = attrs.get("src").or_else(|| attrs.get("data-src"))?.trim();
        if let Some(data) = src.strip_prefix("data:") {
            let (header, payload) = data.split_once(',')?;
            if !header.ends_with(";base64") {
                return None;
            }
            self.inline += 1;
            let key = format!("inline-{}", self.inline);
            return self.resources.add_image(&key, crate::base64::decode(payload));
        }
        let load = self.load;
        self.resources.add_image_with(src, || load(src))
    }

    fn stylesheet(&mut self, href: &str) -> Option<String> {
        (self.load)(href).map(|bytes| crate::text::decode(&bytes))
    }
}

/// A parsed and cleaned document.
#[derive(Debug, Default)]
pub(crate) struct Document {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub description: Option<String>,
    pub body: Vec<Node>,
}

/// Parses HTML (or XHTML) and rebuilds its body as clean XHTML nodes.
pub(crate) fn read(html: &str, resolver: &mut dyn Resolver, mut styles: ClassStyles) -> Document {
    let html = expand_self_closing(html);
    let root = dom::parse(&html);
    let mut doc = Document::default();
    read_head(&root, resolver, &mut styles, &mut doc);
    let mut sanitizer = Sanitizer { resolver, styles };
    if let Some(body) = root.find("body") {
        sanitizer.children(&body, 0, &mut doc.body);
    }
    doc
}

fn read_head(root: &Handle, resolver: &mut dyn Resolver, styles: &mut ClassStyles, doc: &mut Document) {
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        match node.name() {
            Some("html") => {
                let lang = node.attr("lang").or_else(|| node.attr("xml:lang"));
                doc.language = doc.language.take().or(lang.filter(|l| !l.trim().is_empty()));
            }
            Some("title") if doc.title.is_none() && node.is_html() => {
                doc.title = Some(collapse_whitespace(&node.text())).filter(|t| !t.is_empty());
            }
            Some("meta") => {
                let key = node.attr("name").or_else(|| node.attr("http-equiv")).unwrap_or_default();
                let content = node.attr("content").map(|c| collapse_whitespace(&c)).filter(|c| !c.is_empty());
                if let Some(content) = content {
                    match key.to_ascii_lowercase().as_str() {
                        "author" | "dc.creator" | "dcterms.creator" | "creator" => doc.authors.push(content),
                        "description" | "dc.description" | "dcterms.description" => {
                            doc.description.get_or_insert(content);
                        }
                        "dc.language" | "dcterms.language" | "language" | "content-language" => {
                            doc.language.get_or_insert(content);
                        }
                        "dc.title" | "dcterms.title" => {
                            doc.title.get_or_insert(content);
                        }
                        _ => {}
                    }
                }
            }
            Some("style") => styles.add_stylesheet(&node.text()),
            Some("link") => {
                let rel = node.attr("rel").unwrap_or_default().to_ascii_lowercase();
                if rel.split_whitespace().any(|r| r == "stylesheet")
                    && let Some(css) = node.attr("href").and_then(|href| resolver.stylesheet(&href))
                {
                    styles.add_stylesheet(&css);
                }
            }
            _ => {}
        }
        stack.extend(node.children.borrow().iter().rev().cloned());
    }
}

/// Elements dropped with everything in them.
const DROPPED: &[&str] = &[
    "head", "script", "style", "noscript", "template", "iframe", "frame", "frameset", "object", "embed",
    "applet", "canvas", "video", "audio", "source", "track", "map", "area", "input", "button", "select",
    "option", "optgroup", "textarea", "datalist", "output", "progress", "meter", "title", "meta", "link",
    "base", "param", "guide", "mbp:nu", "dialog",
];

/// The element an HTML element becomes; `None` keeps only its content.
fn kept_name(local: &str) -> Option<&'static str> {
    Some(match local {
        "p" => "p",
        "div" => "div",
        "h1" => "h1",
        "h2" => "h2",
        "h3" => "h3",
        "h4" => "h4",
        "h5" => "h5",
        "h6" => "h6",
        "blockquote" => "blockquote",
        "pre" | "listing" | "xmp" | "plaintext" => "pre",
        "ul" | "menu" | "dir" => "ul",
        "ol" => "ol",
        "li" => "li",
        "dl" => "dl",
        "dt" => "dt",
        "dd" => "dd",
        "table" => "table",
        "thead" => "thead",
        "tbody" => "tbody",
        "tfoot" => "tfoot",
        "tr" => "tr",
        "td" => "td",
        "th" => "th",
        "caption" => "caption",
        "colgroup" => "colgroup",
        "col" => "col",
        "section" => "section",
        "article" => "article",
        "aside" => "aside",
        "header" => "header",
        "footer" => "footer",
        "figure" => "figure",
        "figcaption" => "figcaption",
        "address" => "address",
        "main" | "nav" | "center" | "hgroup" | "details" | "fieldset" | "form" => "div",
        "summary" | "legend" => "p",
        "em" => "em",
        "strong" => "strong",
        "i" => "i",
        "b" => "b",
        "u" => "u",
        "s" | "strike" => "s",
        "del" => "del",
        "ins" => "ins",
        "sub" => "sub",
        "sup" => "sup",
        "small" => "small",
        "code" | "tt" => "code",
        "kbd" => "kbd",
        "samp" => "samp",
        "var" => "var",
        "cite" => "cite",
        "q" => "q",
        "abbr" | "acronym" => "abbr",
        "dfn" => "dfn",
        "mark" => "mark",
        "bdi" => "bdi",
        "bdo" => "bdo",
        "ruby" => "ruby",
        "rt" => "rt",
        "rp" => "rp",
        "span" | "font" | "big" | "time" | "data" | "label" | "nobr" | "basefont" => "span",
        _ => return None,
    })
}

/// Inline elements removed when empty and without id.
const DROP_IF_EMPTY: &[&str] = &[
    "span", "em", "strong", "i", "b", "u", "s", "del", "ins", "sub", "sup", "small", "code", "kbd", "samp",
    "var", "cite", "q", "abbr", "dfn", "mark", "bdi", "bdo",
];

/// Containers whose whitespace-only text is formatting, not content.
const NO_TEXT: &[&str] = &["ul", "ol", "dl", "table", "thead", "tbody", "tfoot", "tr", "colgroup"];

struct Sanitizer<'a> {
    resolver: &'a mut dyn Resolver,
    styles: ClassStyles,
}

impl Sanitizer<'_> {
    fn children(&mut self, node: &Handle, depth: usize, out: &mut Vec<Node>) {
        for child in node.children.borrow().iter() {
            self.node(child, depth, out);
        }
    }

    fn node(&mut self, node: &Handle, depth: usize, out: &mut Vec<Node>) {
        match &node.data {
            NodeData::Text(text) => push_text(out, &text.borrow()),
            NodeData::Element { .. } => self.element(node, depth, out),
            _ => {}
        }
    }

    fn element(&mut self, node: &Handle, depth: usize, out: &mut Vec<Node>) {
        let NodeData::Element { name, .. } = &node.data else { return };
        if depth > MAX_DEPTH {
            push_text(out, &node.text());
            return;
        }
        if name.ns == ns!(svg) {
            if &*name.local == "svg" {
                self.svg(node, out);
            }
            return;
        }
        if name.ns != ns!(html) {
            return;
        }
        let local = name.local.to_string().to_ascii_lowercase();
        if DROPPED.contains(&local.as_str()) {
            return;
        }
        let attrs = Attrs(node.attrs());
        let mut style = attrs.get("class").map(|c| self.styles.of(c)).unwrap_or_default();
        if let Some(inline) = attrs.get("style") {
            style.merge(&Style::parse(inline));
        }
        if style.align.is_none() {
            style.align = match attrs.get("align").map(str::to_ascii_lowercase).as_deref() {
                Some("center" | "middle") => Some("center"),
                Some("right") => Some("right"),
                _ => None,
            };
        }
        if local == "center" {
            style.align = Some("center");
        }
        if style.hidden || attrs.get("hidden").is_some() {
            return;
        }
        let id = attrs
            .get("id")
            .or_else(|| attrs.get("name").filter(|_| local == "a"))
            .map(str::to_string)
            .or_else(|| self.resolver.extra_id(&attrs))
            .filter(|id| !id.trim().is_empty());

        match local.as_str() {
            "img" | "image" => {
                if let Some(src) = self.resolver.image(&attrs) {
                    let alt = attrs.get("alt").unwrap_or_default();
                    let mut img = Element::new("img").with("src", src).with("alt", alt);
                    if let Some(id) = id {
                        img.set_attr("id", id);
                    }
                    out.push(img.into());
                }
                return;
            }
            "br" => return out.push(Element::new("br").into()),
            "hr" => return out.push(Element::new("hr").into()),
            "wbr" => return,
            "mbp:pagebreak" => return out.push(Element::new(PAGE_BREAK).into()),
            "a" => return self.link(node, &attrs, id, style, depth, out),
            _ => {}
        }

        let mut children = Vec::new();
        self.children(node, depth + 1, &mut children);
        let Some(tag) = kept_name(&local) else {
            // Unknown elements keep their content (and their id).
            if let Some(id) = id {
                out.push(Element::new("a").with("id", id).into());
            }
            return out.extend(children);
        };
        if NO_TEXT.contains(&tag) {
            children.retain(|c| !matches!(c, Node::Text(t) if t.trim().is_empty()));
        }
        let mut element = Element::new(tag);
        if let Some(id) = id {
            element.set_attr("id", id);
        }
        self.common_attrs(&attrs, &local, &mut element);
        if let Some(inline) = style.to_inline() {
            element.set_attr("style", inline);
        }
        if tag == "span" && element.attrs.is_empty() || DROP_IF_EMPTY.contains(&tag) && children.is_empty() {
            if element.attr("id").is_some() {
                out.push(Element::new("a").with("id", element.attr("id").unwrap_or_default()).into());
            }
            return out.extend(children);
        }
        element.children = children;
        if is_note_target(&attrs) {
            element = Element::new("aside")
                .with("epub:type", "footnote")
                .with("id", element.attr("id").unwrap_or_default())
                .children(vec![element.into()]);
            if let Node::Element(inner) = &mut element.children[0] {
                inner.remove_attr("id");
                if inner.name == "li" {
                    inner.name = "div";
                }
            }
        }
        out.push(element.into());
    }

    fn link(
        &mut self,
        node: &Handle,
        attrs: &Attrs,
        id: Option<String>,
        style: Style,
        depth: usize,
        out: &mut Vec<Node>,
    ) {
        let class = attrs.get("class").unwrap_or_default().to_ascii_lowercase();
        let role = attrs.get("role").unwrap_or_default();
        if role == "doc-backlink"
            || class.split_whitespace().any(|c| c == "footnote-back" || c == "footnote-backref")
        {
            return;
        }
        let href = match attrs.get("filepos") {
            Some(pos) => {
                Some(format!("#filepos{}", pos.trim().trim_start_matches('0').parse::<u64>().unwrap_or(0)))
            }
            None => attrs.get("href").and_then(|h| self.resolver.link(h)),
        };
        let mut children = Vec::new();
        self.children(node, depth + 1, &mut children);
        let noteref = role == "doc-noteref"
            || attrs.get("epub:type").is_some_and(|t| t.split_whitespace().any(|t| t == "noteref"))
            || class
                .split_whitespace()
                .any(|c| matches!(c, "footnote-ref" | "noteref" | "footnote-reference"));
        let mut a = Element::new("a");
        if let Some(id) = id {
            a.set_attr("id", id);
        }
        if let Some(href) = href {
            a.set_attr("href", href);
            if noteref {
                a.set_attr("epub:type", "noteref");
            }
        }
        if let Some(title) = attrs.get("title") {
            a.set_attr("title", title);
        }
        if let Some(inline) = style.to_inline() {
            a.set_attr("style", inline);
        }
        if a.attrs.is_empty() {
            return out.extend(children);
        }
        a.children = children;
        out.push(a.into());
    }

    fn common_attrs(&self, attrs: &Attrs, local: &str, element: &mut Element) {
        if let Some(lang) =
            attrs.get("lang").or_else(|| attrs.get("xml:lang")).and_then(crate::text::language_tag)
        {
            element.set_attr("lang", lang);
        }
        if let Some(dir) = attrs.get("dir").filter(|d| matches!(*d, "ltr" | "rtl" | "auto")) {
            element.set_attr("dir", dir);
        }
        if let Some(title) = attrs.get("title").filter(|t| !t.is_empty()) {
            element.set_attr("title", title);
        }
        if let Some(kind) = attrs.get("epub:type").filter(|t| !t.trim().is_empty()) {
            element.set_attr("epub:type", kind.trim());
        }
        let number = |name: &str| attrs.get(name).map(str::trim).filter(|v| v.parse::<u32>().is_ok());
        match local {
            "td" | "th" => {
                for name in ["colspan", "rowspan"] {
                    if let Some(v) = number(name).filter(|v| *v != "1") {
                        element.set_attr(if name == "colspan" { "colspan" } else { "rowspan" }, v);
                    }
                }
            }
            "ol" => {
                if let Some(start) = number("start") {
                    element.set_attr("start", start);
                }
                if let Some(kind) = attrs.get("type").filter(|t| matches!(*t, "1" | "a" | "A" | "i" | "I")) {
                    element.set_attr("type", kind);
                }
            }
            "li" => {
                if let Some(value) = number("value") {
                    element.set_attr("value", value);
                }
            }
            "col" | "colgroup" => {
                if let Some(span) = number("span") {
                    element.set_attr("span", span);
                }
            }
            _ => {}
        }
    }

    /// An SVG keeps only the images it shows (often a cover).
    fn svg(&mut self, node: &Handle, out: &mut Vec<Node>) {
        let mut stack = vec![node.clone()];
        while let Some(n) = stack.pop() {
            if n.name() == Some("image")
                && let Some(href) = n.attr("href")
            {
                let attrs = Attrs(vec![("src".into(), href)]);
                if let Some(src) = self.resolver.image(&attrs) {
                    out.push(Element::new("img").with("src", src).with("alt", "").into());
                }
            }
            stack.extend(n.children.borrow().iter().rev().cloned());
        }
    }
}

/// Footnotes marked by their role or type (as pandoc and EPUBs write them).
fn is_note_target(attrs: &Attrs) -> bool {
    attrs.get("id").is_some()
        && (matches!(attrs.get("role"), Some("doc-footnote" | "doc-endnote"))
            || attrs.get("epub:type").is_some_and(|t| {
                t.split_whitespace().any(|t| matches!(t, "footnote" | "endnote" | "rearnote"))
            }))
}

fn push_text(out: &mut Vec<Node>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Node::Text(last)) = out.last_mut() {
        last.push_str(text);
    } else {
        out.push(Node::Text(text.to_string()));
    }
}

/// HTML elements that never have content, so `<x/>` is fine as it is.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track",
    "wbr", "basefont", "frame", "keygen", "image",
];

/// Turns XHTML's `<a id="x"/>` into `<a id="x"></a>`: an HTML parser reads
/// the first as an open tag holding everything after it.
pub(crate) fn expand_self_closing(html: &str) -> Cow<'_, str> {
    if !html.contains("/>") {
        return Cow::Borrowed(html);
    }
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len() + html.len() / 32);
    let (mut i, mut copied) = (0, 0);
    while let Some(rel) = html[i..].find('<') {
        let start = i + rel;
        if html[start..].starts_with("<!--") {
            i = html[start..].find("-->").map_or(html.len(), |e| start + e + 3);
            continue;
        }
        let name_len = html[start + 1..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_')))
            .unwrap_or(html.len() - start - 1);
        if name_len == 0 {
            i = start + 1;
            continue;
        }
        let name = &html[start + 1..start + 1 + name_len];
        // The end of the tag, skipping quoted values.
        let mut j = start + 1 + name_len;
        let mut quote = None;
        while j < bytes.len() {
            match (bytes[j], quote) {
                (b'"' | b'\'', None) => quote = Some(bytes[j]),
                (q, Some(open)) if q == open => quote = None,
                (b'>', None) => break,
                _ => {}
            }
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }
        let lower = name.to_ascii_lowercase();
        if bytes[j - 1] == b'/' && !VOID.contains(&lower.as_str()) {
            out.push_str(&html[copied..j - 1]);
            out.push_str("></");
            out.push_str(name);
            out.push('>');
            copied = j + 1;
        }
        i = j + 1;
        if (lower == "script" || lower == "style") && bytes[j - 1] != b'/' {
            let close = format!("</{lower}");
            i = html[i..].to_ascii_lowercase().find(&close).map_or(html.len(), |e| i + e);
        }
    }
    out.push_str(&html[copied..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::plain_text;

    struct NoImages;
    impl Resolver for NoImages {
        fn image(&mut self, attrs: &Attrs) -> Option<String> {
            attrs.get("src").map(|s| format!("images/{s}"))
        }
    }

    fn clean(html: &str) -> Document {
        read(html, &mut NoImages, ClassStyles::default())
    }

    fn serialize(nodes: &[Node]) -> String {
        let mut out = String::new();
        crate::xml::write_nodes(nodes, &mut out);
        out
    }

    #[test]
    fn drops_scripts_forms_and_events() {
        let doc = clean(
            "<html lang=en><head><title>T</title><script>alert(1)</script></head><body onload=x()>\
             <form><input name=q><p onclick=\"evil()\">Hello <b>world</b></p></form>\
             <iframe src=x></iframe><a href=\"javascript:alert(1)\">link</a></body></html>",
        );
        assert_eq!(doc.title.as_deref(), Some("T"));
        assert_eq!(doc.language.as_deref(), Some("en"));
        assert_eq!(serialize(&doc.body), "<div><p>Hello <b>world</b></p>\n</div>\nlink");
    }

    #[test]
    fn classes_become_inline_styles() {
        let doc = clean(
            "<style>.c { text-align: center } .hide { display: none }</style>\
             <p class=c>Mid</p><p class=hide>Gone</p><p align=right>R</p>",
        );
        assert_eq!(
            serialize(&doc.body),
            "<p style=\"text-align: center\">Mid</p>\n<p style=\"text-align: right\">R</p>\n"
        );
    }

    #[test]
    fn xhtml_self_closing_tags() {
        let doc = clean("<p>a<a id=\"x\"/>b</p><div/><p>c</p>");
        assert_eq!(serialize(&doc.body), "<p>a<a id=\"x\"></a>b</p>\n<div></div>\n<p>c</p>\n");
        assert_eq!(expand_self_closing("<br/><x a='/>'/>"), "<br/><x a='/>'></x>");
    }

    #[test]
    fn pandoc_footnotes_become_asides() {
        let doc = clean(
            "<p>Text<a href=\"#fn1\" class=\"footnote-ref\" id=\"fnref1\" role=\"doc-noteref\"><sup>1</sup></a></p>\
             <section class=footnotes role=doc-endnotes><ol><li id=fn1 role=doc-endnote><p>Note.\
             <a href=\"#fnref1\" class=\"footnote-back\" role=\"doc-backlink\">↩</a></p></li></ol></section>",
        );
        let out = serialize(&doc.body);
        assert!(
            out.contains("<a id=\"fnref1\" href=\"#fn1\" epub:type=\"noteref\"><sup>1</sup></a>"),
            "{out}"
        );
        assert!(out.contains("<aside epub:type=\"footnote\" id=\"fn1\"><div><p>Note.</p>"), "{out}");
    }

    #[test]
    fn svg_covers_become_images() {
        let doc = clean(
            "<div><svg xmlns:xlink=\"http://www.w3.org/1999/xlink\"><image xlink:href=\"cover.jpg\"/></svg></div>",
        );
        assert_eq!(serialize(&doc.body), "<div><img src=\"images/cover.jpg\" alt=\"\"/></div>\n");
        assert_eq!(plain_text(&doc.body), "");
    }

    #[test]
    fn charset_from_meta() {
        let bytes =
            b"<html><head><meta charset=\"windows-1251\"></head><body>\xcf\xf0\xe8\xe2\xe5\xf2</body></html>";
        assert!(decode(bytes).contains("Привет"));
    }
}
