//! Markdown (CommonMark with tables, footnotes, strikethrough and task
//! lists): rendered to HTML, then cleaned like any HTML. Chapters start at
//! each `#` heading (or `##` when there is a single `#`).

use std::collections::HashMap;

use pulldown_cmark::{Alignment, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::Loader;
use super::html::{self, ClassStyles, LocalFiles};
use crate::model::Book;
use crate::split::{self, Level};
use crate::xml::{escape, escape_attribute};

pub(crate) fn convert(bytes: &[u8], load: Loader<'_>) -> Book {
    let text = crate::text::decode(bytes).replace("\r\n", "\n");
    let (front, source) = front_matter(&text);
    let mut book = Book::default();
    let rendered = render(source);
    let mut resolver = LocalFiles { load, resources: &mut book.resources, inline: 0 };
    let doc = html::read(&rendered, &mut resolver, ClassStyles::default());
    book.title = front.title.or_else(|| html::first_h1(&doc.body));
    book.authors = front.authors;
    book.language = front.language;
    book.description = front.description;
    book.chapters = split::at_headings(doc.body, Level::Top, 0);
    book
}

#[derive(Debug, Default)]
struct FrontMatter {
    title: Option<String>,
    authors: Vec<String>,
    language: Option<String>,
    description: Option<String>,
}

/// Reads a YAML front matter block (`---` … `---`), the simple keys only.
fn front_matter(text: &str) -> (FrontMatter, &str) {
    let mut front = FrontMatter::default();
    let text = text.trim_start_matches('\u{feff}');
    let Some(rest) = text.strip_prefix("---\n") else { return (front, text) };
    let mut end = None;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if matches!(line.trim_end(), "---" | "...") {
            end = Some((offset, offset + line.len()));
            break;
        }
        offset += line.len();
    }
    let Some((yaml_end, body_start)) = end else { return (front, text) };
    let unquote = |v: &str| v.trim().trim_matches(['"', '\'']).trim().to_string();
    let mut list_key: Option<String> = None;
    for line in rest[..yaml_end].lines() {
        if let Some(item) = line.trim_start().strip_prefix("- ")
            && line.starts_with([' ', '-'])
            && list_key.as_deref().is_some_and(|k| matches!(k, "author" | "authors" | "creator"))
        {
            front.authors.push(unquote(item));
            continue;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let key = key.trim().to_ascii_lowercase();
        let value = unquote(value);
        list_key = Some(key.clone());
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "title" => front.title = Some(value),
            "author" | "authors" | "creator" => {
                let list = value.trim_start_matches('[').trim_end_matches(']');
                front.authors.extend(list.split([',', ';']).map(unquote).filter(|a| !a.is_empty()));
            }
            "lang" | "language" => front.language = Some(value),
            "description" | "abstract" | "summary" => front.description = Some(value),
            _ => {}
        }
    }
    (front, &rest[body_start..])
}

/// Markdown to HTML. Footnotes become `noteref` links and `footnote` asides.
fn render(source: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_SMART_PUNCTUATION
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_DEFINITION_LIST;
    let mut out = String::with_capacity(source.len() * 3 / 2);
    let mut notes: HashMap<String, usize> = HashMap::new();
    let note_id = |label: &str, notes: &mut HashMap<String, usize>| -> (String, usize) {
        let next = notes.len() + 1;
        let n = *notes.entry(label.to_string()).or_insert(next);
        let clean: String =
            label.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
        (format!("fn-{clean}"), n)
    };
    let mut alignments: Vec<Alignment> = Vec::new();
    let mut cell = 0;
    let mut in_head = false;
    // Inside an image, text is its alt text.
    let mut image: Option<(String, String)> = None;

    for event in Parser::new_ext(source, options) {
        if let Some((_, alt)) = &mut image {
            match event {
                Event::End(TagEnd::Image) => {
                    let (src, alt) = image.take().unwrap_or_default();
                    out.push_str(&format!(
                        "<img src=\"{}\" alt=\"{}\"/>",
                        escape_attribute(&src),
                        escape_attribute(&alt)
                    ));
                }
                Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => out.push_str("<p>"),
                Tag::Heading { level, id, .. } => {
                    out.push_str(&format!("<{}", heading_tag(level)));
                    if let Some(id) = id {
                        out.push_str(&format!(" id=\"{}\"", escape_attribute(&id)));
                    }
                    out.push('>');
                }
                Tag::BlockQuote(_) => out.push_str("<blockquote>"),
                Tag::CodeBlock(_) => out.push_str("<pre><code>"),
                Tag::HtmlBlock | Tag::MetadataBlock(_) => {}
                Tag::List(Some(1)) => out.push_str("<ol>"),
                Tag::List(Some(start)) => out.push_str(&format!("<ol start=\"{start}\">")),
                Tag::List(None) => out.push_str("<ul>"),
                Tag::Item => out.push_str("<li>"),
                Tag::FootnoteDefinition(label) => {
                    let (id, _) = note_id(&label, &mut notes);
                    out.push_str(&format!("<aside epub:type=\"footnote\" id=\"{}\">", escape_attribute(&id)));
                }
                Tag::DefinitionList => out.push_str("<dl>"),
                Tag::DefinitionListTitle => out.push_str("<dt>"),
                Tag::DefinitionListDefinition => out.push_str("<dd>"),
                Tag::Table(a) => {
                    alignments = a;
                    out.push_str("<table>");
                }
                Tag::TableHead => {
                    in_head = true;
                    cell = 0;
                    out.push_str("<thead><tr>");
                }
                Tag::TableRow => {
                    cell = 0;
                    out.push_str("<tr>");
                }
                Tag::TableCell => {
                    out.push_str(if in_head { "<th" } else { "<td" });
                    match alignments.get(cell) {
                        Some(Alignment::Center) => out.push_str(" align=\"center\""),
                        Some(Alignment::Right) => out.push_str(" align=\"right\""),
                        _ => {}
                    }
                    out.push('>');
                }
                Tag::Emphasis => out.push_str("<em>"),
                Tag::Strong => out.push_str("<strong>"),
                Tag::Strikethrough => out.push_str("<s>"),
                Tag::Superscript => out.push_str("<sup>"),
                Tag::Subscript => out.push_str("<sub>"),
                Tag::Link { dest_url, title, .. } => {
                    out.push_str(&format!("<a href=\"{}\"", escape_attribute(&dest_url)));
                    if !title.is_empty() {
                        out.push_str(&format!(" title=\"{}\"", escape_attribute(&title)));
                    }
                    out.push('>');
                }
                Tag::Image { dest_url, .. } => image = Some((dest_url.to_string(), String::new())),
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => out.push_str("</p>\n"),
                TagEnd::Heading(level) => out.push_str(&format!("</{}>\n", heading_tag(level))),
                TagEnd::BlockQuote(_) => out.push_str("</blockquote>\n"),
                TagEnd::CodeBlock => out.push_str("</code></pre>\n"),
                TagEnd::HtmlBlock | TagEnd::MetadataBlock(_) | TagEnd::Image => {}
                TagEnd::List(true) => out.push_str("</ol>\n"),
                TagEnd::List(false) => out.push_str("</ul>\n"),
                TagEnd::Item => out.push_str("</li>\n"),
                TagEnd::FootnoteDefinition => out.push_str("</aside>\n"),
                TagEnd::DefinitionList => out.push_str("</dl>\n"),
                TagEnd::DefinitionListTitle => out.push_str("</dt>\n"),
                TagEnd::DefinitionListDefinition => out.push_str("</dd>\n"),
                TagEnd::Table => out.push_str("</tbody></table>\n"),
                TagEnd::TableHead => {
                    in_head = false;
                    out.push_str("</tr></thead><tbody>\n");
                }
                TagEnd::TableRow => out.push_str("</tr>\n"),
                TagEnd::TableCell => {
                    cell += 1;
                    out.push_str(if in_head { "</th>" } else { "</td>" });
                }
                TagEnd::Emphasis => out.push_str("</em>"),
                TagEnd::Strong => out.push_str("</strong>"),
                TagEnd::Strikethrough => out.push_str("</s>"),
                TagEnd::Superscript => out.push_str("</sup>"),
                TagEnd::Subscript => out.push_str("</sub>"),
                TagEnd::Link => out.push_str("</a>"),
            },
            Event::Text(t) => out.push_str(&escape(&t)),
            Event::Code(t) => out.push_str(&format!("<code>{}</code>", escape(&t))),
            Event::InlineMath(t) | Event::DisplayMath(t) => out.push_str(&escape(&t)),
            Event::Html(h) | Event::InlineHtml(h) => out.push_str(&h),
            Event::FootnoteReference(label) => {
                let (id, n) = note_id(&label, &mut notes);
                out.push_str(&format!(
                    "<sup><a epub:type=\"noteref\" href=\"#{}\">{n}</a></sup>",
                    escape_attribute(&id)
                ));
            }
            Event::SoftBreak => out.push('\n'),
            Event::HardBreak => out.push_str("<br/>\n"),
            Event::Rule => out.push_str("<hr/>\n"),
            Event::TaskListMarker(done) => out.push_str(if done { "\u{2611} " } else { "\u{2610} " }),
        }
    }
    out
}

fn heading_tag(level: HeadingLevel) -> &'static str {
    match level {
        HeadingLevel::H1 => "h1",
        HeadingLevel::H2 => "h2",
        HeadingLevel::H3 => "h3",
        HeadingLevel::H4 => "h4",
        HeadingLevel::H5 => "h5",
        HeadingLevel::H6 => "h6",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::plain_text;

    #[test]
    fn reads_front_matter() {
        let (front, rest) =
            front_matter("---\ntitle: \"My Book\"\nauthor:\n  - Ana\n  - Luis\nlang: es\n---\n# One\n");
        assert_eq!(front.title.as_deref(), Some("My Book"));
        assert_eq!(front.authors, ["Ana", "Luis"]);
        assert_eq!(front.language.as_deref(), Some("es"));
        assert_eq!(rest, "# One\n");
    }

    #[test]
    fn renders_footnotes_tables_and_strikes() {
        let html = render("Text[^a] ~~old~~.\n\n| A | B |\n|---|:-:|\n| 1 | 2 |\n\n[^a]: The note.\n");
        assert!(html.contains("<sup><a epub:type=\"noteref\" href=\"#fn-a\">1</a></sup>"), "{html}");
        assert!(html.contains("<s>old</s>"));
        assert!(html.contains("<td align=\"center\">2</td>"));
        assert!(html.contains("<aside epub:type=\"footnote\" id=\"fn-a\">"));
    }

    #[test]
    fn chapters_at_h2_under_a_single_h1() {
        let book = convert(b"# Book\n\nIntro.\n\n## One\n\nA.\n\n## Two\n\nB.\n", &|_| None);
        assert_eq!(book.title.as_deref(), Some("Book"));
        assert_eq!(book.chapters.len(), 3);
        assert_eq!(plain_text(&book.chapters[2].body), "Two B.");
    }
}
