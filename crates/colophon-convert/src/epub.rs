//! Writing a [`Book`] as an EPUB 3 package, with an NCX for EPUB 2 readers.
//!
//! Before writing, footnotes move to the end of the first chapter that cites
//! them, links to ids in other chapters get the chapter's file name, long
//! chapters are cut, and a table of contents is built from the headings when
//! the source has none.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Cursor, Write};

use sha1::{Digest, Sha1};
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

use crate::model::{
    Book, Chapter, Element, Node, Note, TocEntry, extract, has_content, plain_text, walk, walk_mut,
};
use crate::text::{detect_language, language_tag, percent_decode, title_from_name, utc_now};
use crate::xml::{escape, escape_attribute, write_nodes};
use crate::{Converted, Error, Result, split};

const CSS: &str = include_str!("style.css");

/// Prefix of internal links to a chapter by its index in [`Book::chapters`],
/// e.g. `colophon-chapter:3#note`; resolved here once chapters are final.
pub(crate) const CHAPTER_LINK: &str = "colophon-chapter:";

/// An internal link to chapter `index` (as converters number them).
pub(crate) fn chapter_link(index: usize, fragment: Option<&str>) -> String {
    match fragment {
        Some(f) => format!("{CHAPTER_LINK}{index}#{f}"),
        None => format!("{CHAPTER_LINK}{index}"),
    }
}

fn chapter_file(index: usize) -> String {
    format!("ch{:04}.xhtml", index + 1)
}

/// Elements that make a footnote body block content.
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "ul",
    "ol",
    "dl",
    "table",
    "blockquote",
    "pre",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "figure",
    "section",
    "aside",
];

pub(crate) fn write(mut book: Book, format: &'static str, source: &[u8], name: &str) -> Result<Converted> {
    if !book.chapters.iter().any(|c| has_content(&c.body)) {
        return Err(Error::unreadable(format, "there is no text in it"));
    }
    let title = book
        .title
        .as_deref()
        .map(crate::model::collapse_whitespace)
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| title_from_name(name));
    let authors: Vec<String> = {
        let mut seen = Vec::new();
        for a in &book.authors {
            let a = crate::model::collapse_whitespace(a);
            if !a.is_empty() && !seen.contains(&a) {
                seen.push(a);
            }
        }
        seen
    };

    let (chapters, first_of) = split::oversized(std::mem::take(&mut book.chapters));
    book.chapters = chapters;
    let origin = origins(&first_of, book.chapters.len());

    place_notes(&mut book);
    let owners = fix_links(&mut book.chapters, &first_of, &origin);
    let explicit = std::mem::take(&mut book.toc);
    let mut toc = if explicit.is_empty() {
        toc_from_headings(&mut book.chapters)
    } else {
        resolve_toc(explicit, &owners, &first_of, &origin)
    };
    if toc.is_empty() {
        toc = fallback_toc(&book.chapters, &title);
    }

    let language = book.language.as_deref().and_then(language_tag).or_else(|| detect(&book.chapters));
    let lang = language.clone().unwrap_or_else(|| "und".into());
    let identifier = format!("urn:colophon:sha1:{}", hex(&Sha1::digest(source)));

    let cover_page = book.cover.as_ref().is_some_and(|cover| {
        let mut shown = false;
        walk(book.chapters.first().map_or(&[][..], |c| &c.body), &mut |e| {
            shown |= e.name == "img" && e.attr("src") == Some(cover.as_str());
        });
        !shown
    });

    let package = Package {
        book: &book,
        title: &title,
        authors: &authors,
        lang: &lang,
        identifier: &identifier,
        toc: &toc,
        cover_page,
    };
    let epub = package.zip().map_err(|e| Error::Io(std::io::Error::other(e)))?;
    Ok(Converted { epub, title, authors, language })
}

/// For each new chapter, the index of the chapter it came from.
fn origins(first_of: &[usize], len: usize) -> Vec<usize> {
    let mut origin = vec![0; len];
    for (old, &start) in first_of.iter().enumerate() {
        let end = first_of.get(old + 1).copied().unwrap_or(len);
        for slot in &mut origin[start..end] {
            *slot = old;
        }
    }
    origin
}

/// Moves footnotes to the end of the first chapter that cites them (notes
/// cited by notes follow), marks their references as `noteref`, and puts
/// notes nobody cites at the end of the book.
fn place_notes(book: &mut Book) {
    let mut notes = std::mem::take(&mut book.notes);
    for chapter in &mut book.chapters {
        for aside in extract(&mut chapter.body, &|e: &Element| e.is_footnote() && e.attr("id").is_some()) {
            let id = aside.attr("id").unwrap_or_default().to_string();
            notes.push(Note { id, body: aside.children });
        }
    }
    if notes.is_empty() {
        return;
    }
    let index: HashMap<String, usize> =
        notes.iter().enumerate().rev().map(|(i, n)| (clean_id(&n.id), i)).collect();
    let mut pending: Vec<Option<Note>> = notes.into_iter().map(Some).collect();

    for chapter in &mut book.chapters {
        let mut cited = Vec::new();
        mark_note_refs(&mut chapter.body, &index, &mut cited);
        let mut placed = Vec::new();
        let mut i = 0;
        while i < cited.len() {
            let slot = index[&cited[i]];
            i += 1;
            if let Some(mut note) = pending[slot].take() {
                mark_note_refs(&mut note.body, &index, &mut cited);
                placed.push(note);
            }
        }
        chapter.body.extend(placed.into_iter().map(aside));
    }
    if let Some(last) = book.chapters.last_mut() {
        last.body.extend(pending.into_iter().flatten().map(aside));
    }
}

fn aside(note: Note) -> Node {
    let has_blocks = note.body.iter().any(|n| matches!(n, Node::Element(e) if BLOCKS.contains(&e.name)));
    let body = if has_blocks { note.body } else { vec![Element::new("p").children(note.body).into()] };
    Element::new("aside")
        .with("epub:type", "footnote")
        .with("class", "footnote")
        .with("id", note.id)
        .children(body)
        .into()
}

/// Marks links to notes as `noteref` and collects the notes they cite.
fn mark_note_refs(nodes: &mut [Node], notes: &HashMap<String, usize>, cited: &mut Vec<String>) {
    walk_mut(nodes, &mut |e| {
        if e.name != "a" {
            return;
        }
        let Some(target) = e.attr("href").and_then(|h| h.strip_prefix('#')) else { return };
        let target = clean_id(&percent_decode(target));
        if notes.contains_key(&target) {
            if !e.has_epub_type("noteref") {
                e.set_attr("epub:type", "noteref");
            }
            if !cited.contains(&target) {
                cited.push(target);
            }
        }
    });
}

/// Ids as XHTML allows them: no whitespace (nor `#` or `%`, which links can't
/// carry as they are).
fn clean_id(id: &str) -> String {
    id.trim().chars().map(|c| if c.is_whitespace() || c == '#' || c == '%' { '_' } else { c }).collect()
}

/// Makes ids unique within each chapter and points every internal link at
/// the file that holds its target. Links to ids that don't exist lose their
/// `href`. Returns the chapter of each id.
fn fix_links(chapters: &mut [Chapter], first_of: &[usize], origin: &[usize]) -> HashMap<String, usize> {
    let mut owners: HashMap<String, usize> = HashMap::new();
    let mut local: Vec<HashSet<String>> = Vec::with_capacity(chapters.len());
    for (i, chapter) in chapters.iter_mut().enumerate() {
        let mut ids = HashSet::new();
        walk_mut(&mut chapter.body, &mut |e| {
            if let Some(id) = e.remove_attr("id") {
                let id = clean_id(&id);
                if !id.is_empty() && ids.insert(id.clone()) {
                    owners.entry(id.clone()).or_insert(i);
                    e.attrs.insert(0, ("id", id));
                }
            }
        });
        local.push(ids);
    }
    for (i, chapter) in chapters.iter_mut().enumerate() {
        walk_mut(&mut chapter.body, &mut |e| {
            if e.name != "a" {
                return;
            }
            let Some(href) = e.attr("href") else { return };
            let resolved = if let Some(rest) = href.strip_prefix(CHAPTER_LINK) {
                let (index, fragment) = match rest.split_once('#') {
                    Some((n, f)) => (n, Some(clean_id(&percent_decode(f)))),
                    None => (rest, None),
                };
                index.parse::<usize>().ok().and_then(|old| {
                    let start = *first_of.get(old)?;
                    let range = start..first_of.get(old + 1).copied().unwrap_or(chapters_len(origin));
                    let target =
                        fragment.as_ref().and_then(|f| range.clone().find(|&c| local[c].contains(f)));
                    Some(match (target, fragment) {
                        (Some(c), Some(f)) if c == i => format!("#{f}"),
                        (Some(c), Some(f)) => format!("{}#{f}", chapter_file(c)),
                        _ => chapter_file(start),
                    })
                })
            } else if let Some(fragment) = href.strip_prefix('#') {
                let fragment = clean_id(&percent_decode(fragment));
                if local[i].contains(&fragment) {
                    Some(format!("#{fragment}"))
                } else {
                    owners.get(&fragment).map(|&c| format!("{}#{fragment}", chapter_file(c)))
                }
            } else {
                Some(href.to_string())
            };
            match resolved {
                Some(href) => e.set_attr("href", href),
                None => {
                    e.remove_attr("href");
                }
            }
        });
    }
    owners
}

fn chapters_len(origin: &[usize]) -> usize {
    origin.len()
}

/// A resolved table of contents entry.
#[derive(Debug)]
struct NavPoint {
    label: String,
    href: String,
    children: Vec<NavPoint>,
}

/// Table of contents from `h1`–`h3`, nested by level. Headings get ids as
/// needed. A chapter without headings is listed by its title, if it has one.
fn toc_from_headings(chapters: &mut [Chapter]) -> Vec<NavPoint> {
    let mut flat: Vec<(u8, NavPoint)> = Vec::new();
    for (i, chapter) in chapters.iter_mut().enumerate() {
        let mut ids = HashSet::new();
        walk(&chapter.body, &mut |e| {
            if let Some(id) = e.attr("id") {
                ids.insert(id.to_string());
            }
        });
        let leading = heading_leads(&chapter.body);
        let mut found = 0;
        let mut n = 0;
        walk_mut(&mut chapter.body, &mut |e| {
            let Some(level) = e.heading_level().filter(|l| *l <= 3) else { return };
            let label = plain_text(&e.children);
            if label.is_empty() {
                return;
            }
            let href = if found == 0 && leading {
                chapter_file(i)
            } else {
                let id = match e.attr("id") {
                    Some(id) => id.to_string(),
                    None => {
                        let mut id = format!("toc-{}", n + 1);
                        while ids.contains(&id) {
                            n += 1;
                            id = format!("toc-{}", n + 1);
                        }
                        n += 1;
                        ids.insert(id.clone());
                        e.set_attr("id", id.clone());
                        id
                    }
                };
                format!("{}#{id}", chapter_file(i))
            };
            found += 1;
            flat.push((level, NavPoint { label, href, children: Vec::new() }));
        });
        if found == 0
            && let Some(title) = &chapter.title
        {
            flat.push((1, NavPoint { label: title.clone(), href: chapter_file(i), children: Vec::new() }));
        }
    }
    nest(flat)
}

/// Whether the first heading comes before any content.
fn heading_leads(nodes: &[Node]) -> bool {
    for node in nodes {
        match node {
            Node::Element(e) if e.heading_level().is_some() => return true,
            Node::Element(e) if matches!(e.name, "div" | "section" | "article" | "header") => {
                if heading_leads(&e.children) {
                    return true;
                }
                if has_content(&e.children) {
                    return false;
                }
            }
            other => {
                if has_content(std::slice::from_ref(other)) {
                    return false;
                }
            }
        }
    }
    false
}

fn nest(flat: Vec<(u8, NavPoint)>) -> Vec<NavPoint> {
    fn build(
        items: &mut std::iter::Peekable<std::vec::IntoIter<(u8, NavPoint)>>,
        parent: u8,
    ) -> Vec<NavPoint> {
        let mut out = Vec::new();
        while let Some((level, _)) = items.peek() {
            if *level <= parent {
                break;
            }
            let (level, mut point) = items.next().expect("peeked");
            point.children = build(items, level);
            out.push(point);
        }
        out
    }
    build(&mut flat.into_iter().peekable(), 0)
}

fn resolve_toc(
    entries: Vec<TocEntry>,
    owners: &HashMap<String, usize>,
    first_of: &[usize],
    origin: &[usize],
) -> Vec<NavPoint> {
    let mut out = Vec::new();
    for entry in entries {
        let children = resolve_toc(entry.children, owners, first_of, origin);
        let fragment = entry.fragment.as_deref().map(clean_id);
        let owner = fragment.as_ref().and_then(|f| owners.get(f).copied());
        let chapter = match entry.chapter.and_then(|old| first_of.get(old).copied()) {
            // The fragment may have moved to a later piece of a cut chapter.
            Some(start) => Some(owner.filter(|&c| origin.get(c) == origin.get(start)).unwrap_or(start)),
            None => owner,
        };
        let label = crate::model::collapse_whitespace(&entry.label);
        match chapter {
            Some(c) if !label.is_empty() => {
                let href = match fragment.filter(|f| owners.get(f) == Some(&c)) {
                    Some(f) => format!("{}#{f}", chapter_file(c)),
                    None => chapter_file(c),
                };
                out.push(NavPoint { label, href, children });
            }
            _ => out.extend(children),
        }
    }
    out
}

fn fallback_toc(chapters: &[Chapter], title: &str) -> Vec<NavPoint> {
    if chapters.len() == 1 {
        return vec![NavPoint { label: title.to_string(), href: chapter_file(0), children: Vec::new() }];
    }
    chapters
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let label = c.title.clone().unwrap_or_else(|| {
                let text = plain_text(&c.body);
                let snippet: String = text.chars().take(40).collect();
                if snippet.is_empty() {
                    format!("{}", i + 1)
                } else if snippet.len() < text.len() {
                    format!("{}…", snippet.trim_end())
                } else {
                    snippet
                }
            });
            NavPoint { label, href: chapter_file(i), children: Vec::new() }
        })
        .collect()
}

/// Detects the language from the chapters around the middle of the book.
fn detect(chapters: &[Chapter]) -> Option<String> {
    const SAMPLE: usize = 4000;
    let middle = chapters.len() / 2;
    let mut order: Vec<usize> = (0..chapters.len()).collect();
    order.sort_by_key(|&i| i.abs_diff(middle));
    let mut sample = String::new();
    for i in order {
        if sample.len() >= SAMPLE {
            break;
        }
        sample.extend(plain_text(&chapters[i].body).chars().take(SAMPLE));
        sample.push('\n');
    }
    detect_language(&sample)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

struct Package<'a> {
    book: &'a Book,
    title: &'a str,
    authors: &'a [String],
    lang: &'a str,
    identifier: &'a str,
    toc: &'a [NavPoint],
    cover_page: bool,
}

impl Package<'_> {
    fn zip(&self) -> zip::result::ZipResult<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("mimetype", stored)?;
        zip.write_all(b"application/epub+zip")?;
        zip.start_file("META-INF/container.xml", deflated)?;
        zip.write_all(CONTAINER.as_bytes())?;
        zip.start_file("OEBPS/content.opf", deflated)?;
        zip.write_all(self.opf().as_bytes())?;
        zip.start_file("OEBPS/nav.xhtml", deflated)?;
        zip.write_all(self.nav().as_bytes())?;
        zip.start_file("OEBPS/toc.ncx", deflated)?;
        zip.write_all(self.ncx().as_bytes())?;
        zip.start_file("OEBPS/style.css", deflated)?;
        zip.write_all(CSS.as_bytes())?;
        if self.cover_page
            && let Some(cover) = &self.book.cover
        {
            zip.start_file("OEBPS/cover.xhtml", deflated)?;
            zip.write_all(self.cover_xhtml(cover).as_bytes())?;
        }
        for (i, chapter) in self.book.chapters.iter().enumerate() {
            zip.start_file(format!("OEBPS/{}", chapter_file(i)), deflated)?;
            let heading = chapter.title.clone().or_else(|| split::first_heading_text(&chapter.body));
            let title = heading.as_deref().unwrap_or(self.title);
            zip.write_all(self.xhtml(title, None, &chapter.body).as_bytes())?;
        }
        for resource in self.book.resources.items() {
            let options = if resource.media_type == "image/svg+xml" { deflated } else { stored };
            zip.start_file(format!("OEBPS/{}", resource.href), options)?;
            zip.write_all(&resource.data)?;
        }
        Ok(zip.finish()?.into_inner())
    }

    fn head(&self, title: &str, body_class: Option<&str>) -> String {
        let lang = escape_attribute(self.lang);
        let body = match body_class {
            Some(class) => format!("<body class=\"{class}\">"),
            None => "<body>".into(),
        };
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n\
             <html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" \
             lang=\"{lang}\" xml:lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{}</title>\n\
             <link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n{body}\n",
            escape(title)
        )
    }

    fn xhtml(&self, title: &str, body_class: Option<&str>, body: &[Node]) -> String {
        let mut out = self.head(title, body_class);
        write_nodes(body, &mut out);
        out.push_str("</body>\n</html>\n");
        out
    }

    fn cover_xhtml(&self, cover: &str) -> String {
        let img = Element::new("img").with("src", cover).with("alt", self.title);
        let section = Element::new("section").with("epub:type", "cover").child(img);
        self.xhtml(self.title, Some("cover"), &[section.into()])
    }

    fn opf(&self) -> String {
        let book = self.book;
        let mut m = String::new();
        let _ = writeln!(m, "<dc:identifier id=\"book-id\">{}</dc:identifier>", escape(self.identifier));
        let _ = writeln!(m, "<dc:title>{}</dc:title>", escape(self.title));
        for (i, author) in self.authors.iter().enumerate() {
            let _ = writeln!(m, "<dc:creator id=\"creator{}\">{}</dc:creator>", i + 1, escape(author));
            let _ = writeln!(
                m,
                "<meta refines=\"#creator{}\" property=\"role\" scheme=\"marc:relators\">aut</meta>",
                i + 1
            );
        }
        let _ = writeln!(m, "<dc:language>{}</dc:language>", escape(self.lang));
        if let Some(description) = book.description.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            let _ = writeln!(m, "<dc:description>{}</dc:description>", escape(description));
        }
        if let Some(publisher) = book.publisher.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            let _ = writeln!(m, "<dc:publisher>{}</dc:publisher>", escape(publisher));
        }
        if let Some(date) = book.date.as_deref().and_then(w3c_date) {
            let _ = writeln!(m, "<dc:date>{}</dc:date>", escape(&date));
        }
        let _ = writeln!(m, "<meta property=\"dcterms:modified\">{}</meta>", utc_now());

        let mut manifest = String::from(
            "<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n\
             <item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n\
             <item id=\"style\" href=\"style.css\" media-type=\"text/css\"/>\n",
        );
        let mut spine = String::new();
        if self.cover_page {
            manifest
                .push_str("<item id=\"cover\" href=\"cover.xhtml\" media-type=\"application/xhtml+xml\"/>\n");
            spine.push_str("<itemref idref=\"cover\"/>\n");
        }
        for i in 0..book.chapters.len() {
            let _ = writeln!(
                manifest,
                "<item id=\"ch{:04}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>",
                i + 1,
                chapter_file(i)
            );
            let _ = writeln!(spine, "<itemref idref=\"ch{:04}\"/>", i + 1);
        }
        for (i, resource) in book.resources.items().iter().enumerate() {
            let is_cover = book.cover.as_deref() == Some(resource.href.as_str());
            let id = if is_cover { "cover-image".to_string() } else { format!("img{:04}", i + 1) };
            let properties = if is_cover { " properties=\"cover-image\"" } else { "" };
            let _ = writeln!(
                manifest,
                "<item id=\"{id}\" href=\"{}\" media-type=\"{}\"{properties}/>",
                escape_attribute(&resource.href),
                resource.media_type
            );
            if is_cover {
                let _ = writeln!(m, "<meta name=\"cover\" content=\"cover-image\"/>");
            }
        }
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
             <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"book-id\" \
             xml:lang=\"{lang}\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n{m}</metadata>\n\
             <manifest>\n{manifest}</manifest>\n<spine toc=\"ncx\">\n{spine}</spine>\n</package>\n",
            lang = escape_attribute(self.lang)
        )
    }

    fn nav(&self) -> String {
        fn list(points: &[NavPoint], out: &mut String) {
            out.push_str("<ol>\n");
            for p in points {
                let _ = write!(out, "<li><a href=\"{}\">{}</a>", escape_attribute(&p.href), escape(&p.label));
                if !p.children.is_empty() {
                    out.push('\n');
                    list(&p.children, out);
                }
                out.push_str("</li>\n");
            }
            out.push_str("</ol>\n");
        }
        let mut out = self.head(self.title, None);
        out.push_str("<nav epub:type=\"toc\" id=\"toc\">\n<h1>Contents</h1>\n");
        list(self.toc, &mut out);
        out.push_str("</nav>\n<nav epub:type=\"landmarks\" hidden=\"hidden\">\n<ol>\n");
        if self.cover_page {
            out.push_str("<li><a epub:type=\"cover\" href=\"cover.xhtml\">Cover</a></li>\n");
        }
        let _ = writeln!(out, "<li><a epub:type=\"toc\" href=\"nav.xhtml\">Contents</a></li>");
        let _ = writeln!(out, "<li><a epub:type=\"bodymatter\" href=\"{}\">Start</a></li>", chapter_file(0));
        out.push_str("</ol>\n</nav>\n</body>\n</html>\n");
        out
    }

    fn ncx(&self) -> String {
        fn points(list: &[NavPoint], order: &mut usize, out: &mut String) {
            for p in list {
                *order += 1;
                let _ = writeln!(
                    out,
                    "<navPoint id=\"navpoint-{0}\" playOrder=\"{0}\"><navLabel><text>{1}</text></navLabel>\
                     <content src=\"{2}\"/>",
                    order,
                    escape(&p.label),
                    escape_attribute(&p.href)
                );
                points(&p.children, order, out);
                out.push_str("</navPoint>\n");
            }
        }
        fn depth(list: &[NavPoint]) -> usize {
            list.iter().map(|p| 1 + depth(&p.children)).max().unwrap_or(0)
        }
        let mut nav_map = String::new();
        points(self.toc, &mut 0, &mut nav_map);
        let authors: String = self
            .authors
            .iter()
            .map(|a| format!("<docAuthor><text>{}</text></docAuthor>\n", escape(a)))
            .collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
             <ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\" xml:lang=\"{}\">\n<head>\n\
             <meta name=\"dtb:uid\" content=\"{}\"/>\n<meta name=\"dtb:depth\" content=\"{}\"/>\n\
             <meta name=\"dtb:totalPageCount\" content=\"0\"/>\n<meta name=\"dtb:maxPageNumber\" content=\"0\"/>\n\
             </head>\n<docTitle><text>{}</text></docTitle>\n{authors}<navMap>\n{nav_map}</navMap>\n</ncx>\n",
            escape_attribute(self.lang),
            escape_attribute(self.identifier),
            depth(self.toc).max(1),
            escape(self.title)
        )
    }
}

/// A date as `dc:date` wants it (W3CDTF: `2004`, `2004-01`, `2004-01-21`),
/// from the start of what the source wrote.
fn w3c_date(date: &str) -> Option<String> {
    let date = date.trim();
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    let parts: Vec<&str> = date.get(..10.min(date.len()))?.split('-').collect();
    match parts.as_slice() {
        [y] if y.len() == 4 && digits(y) => Some(y.to_string()),
        [y, m] if y.len() == 4 && m.len() == 2 && digits(y) && digits(m) => Some(format!("{y}-{m}")),
        [y, m, d] if y.len() == 4 && m.len() == 2 && d.len() == 2 && digits(y) && digits(m) && digits(d) => {
            Some(format!("{y}-{m}-{d}"))
        }
        _ => date.get(..4).filter(|y| digits(y)).map(str::to_string),
    }
}

const CONTAINER: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n\
<rootfiles>\n<rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\n\
</rootfiles>\n</container>\n";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::heading;

    fn book(chapters: Vec<Vec<Node>>) -> Book {
        Book { chapters: chapters.into_iter().map(Chapter::new).collect(), ..Book::default() }
    }

    #[test]
    fn notes_move_to_the_citing_chapter() {
        let cite = |id: &str| -> Node {
            Element::new("p")
                .child("x")
                .child(Element::new("a").with("href", format!("#{id}")).child("1"))
                .into()
        };
        let mut b = book(vec![vec![cite("n1")], vec![cite("n2")]]);
        b.notes = vec![
            Note { id: "n1".into(), body: vec!["one".into()] },
            Note { id: "n2".into(), body: vec!["two".into()] },
            Note { id: "n3".into(), body: vec!["three".into()] },
        ];
        place_notes(&mut b);
        let asides = |c: &Chapter| -> Vec<String> {
            let mut out = Vec::new();
            walk(&c.body, &mut |e| {
                if e.is_footnote() {
                    out.push(e.attr("id").unwrap().to_string());
                }
            });
            out
        };
        assert_eq!(asides(&b.chapters[0]), ["n1"]);
        assert_eq!(asides(&b.chapters[1]), ["n2", "n3"]);
        let mut noteref = false;
        walk(&b.chapters[0].body, &mut |e| noteref |= e.has_epub_type("noteref"));
        assert!(noteref);
    }

    #[test]
    fn links_point_at_the_right_file() {
        let link = |href: &str| -> Node { Element::new("a").with("href", href).child("go").into() };
        let mut chapters = vec![
            Chapter::new(vec![
                link("#b"),
                link("#missing"),
                link("#a"),
                Element::new("p").with("id", "a").into(),
            ]),
            Chapter::new(vec![Element::new("p").with("id", "b").into(), link(&chapter_link(0, Some("a")))]),
        ];
        fix_links(&mut chapters, &[0, 1], &[0, 1]);
        let hrefs: Vec<Option<String>> = chapters
            .iter()
            .flat_map(|c| c.body.iter())
            .filter_map(|n| match n {
                Node::Element(e) if e.name == "a" => Some(e.attr("href").map(str::to_string)),
                _ => None,
            })
            .collect();
        assert_eq!(
            hrefs,
            [Some("ch0002.xhtml#b".into()), None, Some("#a".into()), Some("ch0001.xhtml#a".into())]
        );
    }

    #[test]
    fn toc_nests_headings() {
        let mut chapters = vec![
            Chapter::new(vec![heading(1).child("Part").into(), heading(2).child("One").into()]),
            Chapter::new(vec![Element::new("p").child("x").into(), heading(2).child("Two").into()]),
        ];
        let toc = toc_from_headings(&mut chapters);
        assert_eq!(toc.len(), 1);
        assert_eq!(toc[0].href, "ch0001.xhtml");
        assert_eq!(toc[0].children.len(), 2);
        assert_eq!(toc[0].children[1].href, "ch0002.xhtml#toc-1");
    }

    #[test]
    fn dates_in_w3c_form() {
        assert_eq!(w3c_date("2004-01-21T10:00:00").as_deref(), Some("2004-01-21"));
        assert_eq!(w3c_date("1605").as_deref(), Some("1605"));
        assert_eq!(w3c_date("2001 (reprint)").as_deref(), Some("2001"));
        assert_eq!(w3c_date("someday"), None);
    }
}
