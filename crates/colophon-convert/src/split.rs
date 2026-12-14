//! Splitting a document into chapters: at headings, at page breaks, and by
//! size, so no chapter is too long for the layout engine.

use crate::model::{Chapter, Element, Node, PAGE_BREAK, has_content, plain_text, text_len};

/// Characters (whitespace aside) above which a chapter is split further.
pub(crate) const MAX_CHAPTER_CHARS: usize = 100_000;

/// Elements that only group blocks; a split point inside one is lifted out.
const CONTAINERS: &[&str] = &["div", "section", "article", "header", "footer"];

/// Which heading level starts a chapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    /// The highest level that appears at least twice (`h1`, or `h2` when
    /// there is a single `h1`…).
    Top,
    /// The deepest level up to this one that appears at least twice; every
    /// heading at or above it starts a chapter (parts and chapters).
    Deepest(u8),
}

/// Splits at headings of the level `level` picks (and the levels above it),
/// if the document has at least `min_chars` characters.
pub(crate) fn at_headings(body: Vec<Node>, level: Level, min_chars: usize) -> Vec<Chapter> {
    let mut counts = [0usize; 7];
    count_headings(&body, &mut counts);
    let split_level = match level {
        Level::Top => (1..=3).find(|&l| counts[l] >= 2),
        Level::Deepest(max) => (1..=usize::from(max).min(6)).rev().find(|&l| counts[l] >= 2),
    };
    let chapters = match split_level {
        Some(l) if text_len(&body) >= min_chars => {
            let is_split = |e: &Element| e.heading_level().is_some_and(|h| usize::from(h) <= l);
            split_where(flatten(body, &is_split), &is_split, false)
        }
        _ => vec![body],
    };
    into_chapters(chapters)
}

/// Splits at [`PAGE_BREAK`] markers, which are removed.
pub(crate) fn at_page_breaks(body: Vec<Node>) -> Vec<Chapter> {
    let is_break = |e: &Element| e.name == PAGE_BREAK;
    let mut parts = split_where(flatten(body, &is_break), &is_break, true);
    for part in &mut parts {
        crate::model::extract(part, &is_break);
    }
    into_chapters(parts)
}

/// Splits chapters longer than [`MAX_CHAPTER_CHARS`]. Returns the new
/// chapters and, for each old chapter, the index of its first new one.
pub(crate) fn oversized(chapters: Vec<Chapter>) -> (Vec<Chapter>, Vec<usize>) {
    let mut out = Vec::with_capacity(chapters.len());
    let mut map = Vec::with_capacity(chapters.len());
    for chapter in chapters {
        map.push(out.len());
        if text_len(&chapter.body) <= MAX_CHAPTER_CHARS {
            out.push(chapter);
            continue;
        }
        let title = chapter.title.clone();
        for (i, body) in split_large(chapter.body).into_iter().enumerate() {
            let own = first_heading_text(&body);
            out.push(Chapter { title: own.or_else(|| title.clone().filter(|_| i == 0)), body });
        }
    }
    (out, map)
}

fn split_large(body: Vec<Node>) -> Vec<Vec<Node>> {
    if text_len(&body) <= MAX_CHAPTER_CHARS {
        return vec![body];
    }
    let body = flatten(body, &|e: &Element| e.heading_level().is_some());
    for level in 1..=6u8 {
        let is_split = |e: &Element| e.heading_level().is_some_and(|h| h <= level);
        if body.iter().skip(1).any(|n| matches!(n, Node::Element(e) if is_split(e))) {
            let parts = split_where(body, &is_split, false);
            if parts.len() > 1 {
                return parts.into_iter().flat_map(split_large).collect();
            }
            return by_size(parts.into_iter().flatten().collect());
        }
    }
    by_size(body)
}

/// Cuts at top-level nodes into parts of similar size.
fn by_size(body: Vec<Node>) -> Vec<Vec<Node>> {
    let total = text_len(&body);
    let target = total / total.div_ceil(MAX_CHAPTER_CHARS).max(1);
    let mut parts = vec![Vec::new()];
    let mut size = 0;
    for node in unwrap_large(body, target) {
        let len = text_len(std::slice::from_ref(&node));
        let after_heading = matches!(parts.last().and_then(|p| p.last()), Some(Node::Element(e)) if e.heading_level().is_some());
        if size >= target && !after_heading {
            parts.push(Vec::new());
            size = 0;
        }
        size += len;
        parts.last_mut().expect("parts is never empty").push(node);
    }
    parts
}

/// Replaces containers longer than `limit` with their children, so there
/// are places to cut between.
fn unwrap_large(nodes: Vec<Node>, limit: usize) -> Vec<Node> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            Node::Element(mut e)
                if CONTAINERS.contains(&e.name) && text_len(&e.children) > limit && e.children.len() > 1 =>
            {
                let id = e.attr("id").map(str::to_string);
                let children = unwrap_large(std::mem::take(&mut e.children), limit);
                out.extend(with_id(children, id));
            }
            other => out.push(other),
        }
    }
    out
}

/// Gives `id` to the first child element without one (or to a new anchor).
fn with_id(mut children: Vec<Node>, id: Option<String>) -> Vec<Node> {
    let Some(id) = id else { return children };
    match children.iter_mut().find_map(|n| match n {
        Node::Element(c) if c.attr("id").is_none() => Some(c),
        _ => None,
    }) {
        Some(first) => first.set_attr("id", id),
        None => children.insert(0, Element::new("a").with("id", id).into()),
    }
    children
}

fn count_headings(nodes: &[Node], counts: &mut [usize; 7]) {
    for node in nodes {
        if let Node::Element(e) = node {
            if let Some(level) = e.heading_level() {
                counts[usize::from(level)] += 1;
            } else if CONTAINERS.contains(&e.name) {
                count_headings(&e.children, counts);
            }
        }
    }
}

fn contains_split(nodes: &[Node], is_split: &impl Fn(&Element) -> bool) -> bool {
    nodes.iter().any(|node| match node {
        Node::Element(e) => {
            is_split(e) || (CONTAINERS.contains(&e.name) && contains_split(&e.children, is_split))
        }
        Node::Text(_) => false,
    })
}

/// Replaces containers that hold a split point with their children, so every
/// split point is at the top level. A container's id moves to its first child.
fn flatten(nodes: Vec<Node>, is_split: &impl Fn(&Element) -> bool) -> Vec<Node> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            Node::Element(mut e)
                if !is_split(&e) && CONTAINERS.contains(&e.name) && contains_split(&e.children, is_split) =>
            {
                let id = e.attr("id").map(str::to_string);
                let children = flatten(std::mem::take(&mut e.children), is_split);
                out.extend(with_id(children, id));
            }
            other => out.push(other),
        }
    }
    out
}

/// Splits top-level nodes before each split point. Nothing is cut before a
/// split point that has no content yet (anchors stay with their heading), and
/// parts without content join the previous part.
fn split_where(nodes: Vec<Node>, is_split: &impl Fn(&Element) -> bool, remove: bool) -> Vec<Vec<Node>> {
    let mut parts: Vec<Vec<Node>> = vec![Vec::new()];
    for node in nodes {
        let split = matches!(&node, Node::Element(e) if is_split(e));
        let current = parts.last_mut().expect("parts is never empty");
        if split && has_content(current) {
            parts.push(Vec::new());
        }
        if !(split && remove) {
            parts.last_mut().expect("parts is never empty").push(node);
        }
    }
    let mut merged: Vec<Vec<Node>> = Vec::with_capacity(parts.len());
    for part in parts {
        match merged.last_mut() {
            Some(previous) if !has_content(&part) => previous.extend(part),
            _ => merged.push(part),
        }
    }
    merged.retain(|p| !p.is_empty());
    if merged.is_empty() {
        merged.push(Vec::new());
    }
    merged
}

fn into_chapters(parts: Vec<Vec<Node>>) -> Vec<Chapter> {
    parts.into_iter().map(|body| Chapter { title: first_heading_text(&body), body }).collect()
}

/// Text of the first heading among the top-level nodes (or in containers).
pub(crate) fn first_heading_text(nodes: &[Node]) -> Option<String> {
    for node in nodes {
        if let Node::Element(e) = node {
            if e.heading_level().is_some() {
                let text = plain_text(&e.children);
                if !text.is_empty() {
                    return Some(text);
                }
            } else if CONTAINERS.contains(&e.name)
                && let Some(text) = first_heading_text(&e.children)
            {
                return Some(text);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::heading;

    fn p(text: &str) -> Node {
        Element::new("p").child(text).into()
    }

    fn h(level: usize, text: &str) -> Node {
        heading(level).child(text).into()
    }

    #[test]
    fn splits_at_the_top_level_that_repeats() {
        let body = vec![h(1, "Book"), p("intro"), h(2, "One"), p("a"), h(2, "Two"), p("b")];
        let chapters = at_headings(body, Level::Top, 0);
        assert_eq!(chapters.len(), 3);
        assert_eq!(chapters[0].title.as_deref(), Some("Book"));
        assert_eq!(chapters[2].title.as_deref(), Some("Two"));
    }

    #[test]
    fn lifts_headings_out_of_containers() {
        let wrap = |nodes: Vec<Node>| -> Node { Element::new("div").with("id", "c").children(nodes).into() };
        let body = vec![wrap(vec![h(1, "One"), p("a")]), wrap(vec![h(1, "Two"), p("b")])];
        let chapters = at_headings(body, Level::Top, 0);
        assert_eq!(chapters.len(), 2);
        assert!(matches!(&chapters[0].body[0], Node::Element(e) if e.attr("id") == Some("c")));
    }

    #[test]
    fn short_documents_stay_whole() {
        let body = vec![h(1, "One"), p("a"), h(1, "Two"), p("b")];
        assert_eq!(at_headings(body, Level::Top, 1000).len(), 1);
    }

    #[test]
    fn page_breaks_split_and_vanish() {
        let br = || Node::Element(Element::new(PAGE_BREAK));
        let body = vec![br(), p("a"), br(), br(), p("b"), br()];
        let chapters = at_page_breaks(body);
        assert_eq!(chapters.len(), 2);
        assert_eq!(plain_text(&chapters[1].body), "b");
    }

    #[test]
    fn long_chapters_are_cut() {
        let para = "word ".repeat(2000);
        let body: Vec<Node> = (0..120).map(|_| p(&para)).collect();
        let (chapters, map) = oversized(vec![Chapter::new(body)]);
        assert!(chapters.len() >= 2);
        assert_eq!(map, vec![0]);
        assert!(chapters.iter().all(|c| text_len(&c.body) <= MAX_CHAPTER_CHARS + 10_000));
    }
}
