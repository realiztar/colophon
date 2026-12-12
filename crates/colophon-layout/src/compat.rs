//! Workarounds for gaps in the layout engine that books run into.
//!
//! Each one changes inline `style` attributes or the computed layout, never
//! the DOM structure, so CFI paths stay those of the book's own markup.
//! Upstream fixes would make them unnecessary; they are listed in the Phase 0
//! report.

use std::collections::HashMap;

use blitz_dom::node::LayoutData;
use blitz_dom::{BaseDocument, Node, NodeId, QualName, local_name, ns};
use kurbo::Rect;
use style::counter_style::CounterStyle;
use style::values::specified::box_::{DisplayInside, DisplayOutside};

/// Turns "tables" without rows or cells into shrink-to-fit blocks.
///
/// `display: table` on an ordinary container is a common way to shrink a box
/// to its content and center it (Standard Ebooks does it with every epigraph
/// in a section header). CSS wraps such content in an anonymous row and cell;
/// Blitz instead drops every child that is not a table part, so the text
/// vanishes. `display: flow-root` with `width: fit-content` gives the same
/// box. Returns how many elements changed (they need a new style pass).
pub(crate) fn fix_pseudo_tables(doc: &mut BaseDocument) -> usize {
    let targets: Vec<(NodeId, String)> = doc
        .tree()
        .iter()
        .filter_map(|(id, node)| {
            let display = node.display_style()?;
            if display.inside() != DisplayInside::Table {
                return None;
            }
            let has_table_parts = node.children.iter().any(|&child| {
                doc.get_node(child).and_then(|c| c.display_style()).is_some_and(|d| {
                    d.outside() == DisplayOutside::TableCaption
                        || matches!(
                            d.inside(),
                            DisplayInside::TableRowGroup
                                | DisplayInside::TableHeaderGroup
                                | DisplayInside::TableFooterGroup
                                | DisplayInside::TableRow
                                | DisplayInside::TableCell
                                | DisplayInside::TableColumn
                                | DisplayInside::TableColumnGroup
                        )
                })
            });
            if has_table_parts {
                return None;
            }
            let mut style = style_attribute(node);
            style.push_str(if display.outside() == DisplayOutside::Inline {
                "display: inline-block !important;"
            } else {
                "display: flow-root !important;"
            });
            // A table with a set width keeps it.
            if node.primary_styles()?.get_position().width.is_auto() {
                style.push_str("width: fit-content !important;");
            }
            Some((id, style))
        })
        .collect();
    set_styles(doc, &targets);
    targets.len()
}

/// Gives list items in counter styles Blitz does not know (it draws "□" for
/// all but decimal, alphabetic and bullets) their marker as a string, which it
/// draws: roman numerals, `lower-latin`, `lower-greek`, `decimal-leading-zero`;
/// decimal for the rest. Returns how many items changed.
pub(crate) fn fix_list_markers(doc: &mut BaseDocument) -> usize {
    let mut items: Vec<(NodeId, NodeId, String)> = Vec::new();
    for (id, node) in doc.tree().iter() {
        let Some(style) = node.primary_styles() else { continue };
        if !style.get_box().display.is_list_item() {
            continue;
        }
        let CounterStyle::Name(name) = &style.get_list().list_style_type.0 else { continue };
        let name = name.0.to_string();
        if SUPPORTED_MARKERS.contains(&name.as_str()) {
            continue;
        }
        if let Some(parent) = node.parent {
            items.push((id, parent, name));
        }
    }
    if items.is_empty() {
        return 0;
    }

    // Ordinals of the list items of each list.
    let mut ordinals: HashMap<NodeId, usize> = HashMap::new();
    let mut lists: Vec<NodeId> = items.iter().map(|&(_, parent, _)| parent).collect();
    lists.sort_by_key(|id| id.as_u64());
    lists.dedup();
    for list in lists {
        let Some(node) = doc.get_node(list) else { continue };
        let entries: Vec<&Node> = node
            .children
            .iter()
            .filter_map(|&c| doc.get_node(c))
            .filter(|c| c.primary_styles().is_some_and(|s| s.get_box().display.is_list_item()))
            .collect();
        let reversed = node.attr(local_name!("reversed")).is_some();
        let start = node.attr(local_name!("start")).and_then(|v| v.trim().parse::<i64>().ok());
        let mut next = start.unwrap_or(if reversed { entries.len() as i64 } else { 1 });
        for entry in entries {
            if let Some(value) = entry.attr(local_name!("value")).and_then(|v| v.trim().parse::<i64>().ok()) {
                next = value;
            }
            ordinals.insert(entry.id, next.max(0) as usize);
            next += if reversed { -1 } else { 1 };
        }
    }

    let styles: Vec<(NodeId, String)> = items
        .iter()
        .filter_map(|(id, _, name)| {
            let marker = marker(name, *ordinals.get(id)?);
            let existing = style_attribute(doc.get_node(*id)?);
            Some((*id, format!("{existing}list-style-type: \"{marker}. \" !important;")))
        })
        .collect();
    set_styles(doc, &styles);
    styles.len()
}

/// Restores thin borders that layout rounding erased.
///
/// Stylo snaps border widths to whole device pixels, then Taffy rounds the
/// layout to whole CSS pixels. At fractional scales (most phones: 2.625,
/// 2.75, 3.5) a 1px border is less than one CSS pixel, so it rounds to 0 or 1
/// depending on where its box falls: a quarter of the scene-break rules in a
/// book vanished. A border rounded to nothing becomes one CSS pixel, like the
/// ones rounded up, taken from the padding when there is some so the content
/// stays where layout put it. Changes the rounded layout, which the next
/// layout pass recomputes: run it after the last one. Returns how many boxes
/// changed.
pub(crate) fn keep_thin_borders(doc: &mut BaseDocument) -> usize {
    let erased = |data: &LayoutData| {
        let (unrounded, rounded) = (data.unrounded_layout.border, data.final_layout.border);
        [
            (unrounded.top, rounded.top),
            (unrounded.bottom, rounded.bottom),
            (unrounded.left, rounded.left),
            (unrounded.right, rounded.right),
        ]
        .into_iter()
        .any(|(before, after)| before > 0.0 && after == 0.0)
    };
    let targets: Vec<NodeId> = doc
        .tree()
        .iter()
        .filter(|(_, node)| node.try_layout_data().is_some_and(erased))
        .map(|(id, _)| id)
        .collect();
    let scale = doc.viewport().scale_f64();
    for &id in &targets {
        let Some(data) = doc.get_node_mut(id).and_then(Node::try_layout_data_mut) else {
            continue;
        };
        let unrounded = data.unrounded_layout.border;
        let layout = &mut data.final_layout;
        for (before, border, padding) in [
            (unrounded.top, &mut layout.border.top, &mut layout.padding.top),
            (unrounded.bottom, &mut layout.border.bottom, &mut layout.padding.bottom),
            (unrounded.left, &mut layout.border.left, &mut layout.padding.left),
            (unrounded.right, &mut layout.border.right, &mut layout.padding.right),
        ] {
            if before > 0.0 && *border == 0.0 {
                *border = 1.0;
                *padding = (*padding - 1.0).max(0.0);
            }
        }
        // The border box holds its borders (all a rule's box has).
        layout.size.height = layout.size.height.max(layout.border.top + layout.border.bottom);
        layout.size.width = layout.size.width.max(layout.border.left + layout.border.right);
        // Blitz skips painting a box that clips its overflow (the default
        // style sheet clips `hr`) when its overflow area, measured in device
        // pixels from the rounded size, is empty.
        let size = layout.size;
        let border_box = Rect::new(0.0, 0.0, f64::from(size.width) * scale, f64::from(size.height) * scale);
        data.scrollable_overflow = data.scrollable_overflow.union(border_box);
    }
    targets.len()
}

/// Replaces the `style` attribute of each element.
fn set_styles(doc: &mut BaseDocument, styles: &[(NodeId, String)]) {
    let mut mutator = doc.mutate();
    for (id, style) in styles {
        mutator.set_attribute(*id, QualName::new(None, ns!(), local_name!("style")), style);
    }
}

/// Counter styles Blitz draws itself.
const SUPPORTED_MARKERS: &[&str] = &[
    "decimal",
    "lower-alpha",
    "upper-alpha",
    "cjk-decimal",
    "disc",
    "circle",
    "square",
    "disclosure-open",
    "disclosure-closed",
];

/// The element's `style` attribute, ready for more declarations.
fn style_attribute(node: &Node) -> String {
    let mut style = node.attr(local_name!("style")).unwrap_or_default().trim().to_owned();
    if !style.is_empty() && !style.ends_with(';') {
        style.push(';');
    }
    style
}

/// The marker text for `ordinal` in counter style `name`.
fn marker(name: &str, ordinal: usize) -> String {
    match name {
        "lower-roman" => roman(ordinal).to_lowercase(),
        "upper-roman" => roman(ordinal),
        "lower-latin" => alphabetic(ordinal, 'a', 26),
        "upper-latin" => alphabetic(ordinal, 'A', 26),
        "lower-greek" => alphabetic(ordinal, 'α', 24),
        "decimal-leading-zero" => format!("{ordinal:02}"),
        _ => ordinal.to_string(),
    }
}

/// Roman numerals for 1–3999 (decimal outside that range, as browsers do).
fn roman(mut n: usize) -> String {
    if !(1..=3999).contains(&n) {
        return n.to_string();
    }
    const VALUES: [(usize, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, digits) in VALUES {
        while n >= value {
            out.push_str(digits);
            n -= value;
        }
    }
    out
}

/// Bijective base-`len` numbering (a, b, … z, aa, ab, …) from `first`; Greek
/// skips the final sigma (U+03C2), as CSS does.
fn alphabetic(n: usize, first: char, len: usize) -> String {
    if n == 0 {
        return n.to_string();
    }
    let letter = |i: usize| {
        let skip = usize::from(first == 'α' && i >= 17); // α…ρ, then σ after ς
        char::from_u32(first as u32 + (i + skip) as u32).unwrap_or('?')
    };
    let mut out = Vec::new();
    let mut n = n;
    while n > 0 {
        n -= 1;
        out.push(letter(n % len));
        n /= len;
    }
    out.iter().rev().collect()
}

/// Whether `node` is generated content (or inside it): the element owning the
/// `::before` or `::after` pseudo-element, and `true` for `::before`.
///
/// Pseudo-elements are nodes of their owner in Blitz but not its children, so
/// they are outside the book's DOM and have no CFI.
pub(crate) fn generated_content_owner(doc: &BaseDocument, node: NodeId) -> Option<(NodeId, bool)> {
    let mut current = doc.get_node(node)?;
    while let Some(parent) = current.parent.and_then(|p| doc.get_node(p)) {
        if parent.before() == Some(current.id) {
            return Some((parent.id, true));
        }
        if parent.after() == Some(current.id) {
            return Some((parent.id, false));
        }
        current = parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        assert_eq!(marker("lower-roman", 4), "iv");
        assert_eq!(marker("upper-roman", 1994), "MCMXCIV");
        assert_eq!(marker("upper-roman", 4000), "4000");
        assert_eq!(marker("lower-latin", 1), "a");
        assert_eq!(marker("lower-latin", 27), "aa");
        assert_eq!(marker("upper-latin", 52), "AZ");
        assert_eq!(marker("lower-greek", 1), "α");
        assert_eq!(marker("lower-greek", 18), "σ");
        assert_eq!(marker("lower-greek", 24), "ω");
        assert_eq!(marker("lower-greek", 25), "αα");
        assert_eq!(marker("decimal-leading-zero", 7), "07");
        assert_eq!(marker("hebrew", 12), "12");
    }

    #[test]
    fn thin_borders_survive_rounding() {
        use blitz_dom::DocumentConfig;
        use blitz_html::HtmlDocument;
        use blitz_traits::shell::{ColorScheme, Viewport};

        // Blocks of fractional heights put the rules at many fractions of a
        // pixel; at a phone's scale a 1px border is under one CSS pixel.
        let body: String = (0..20)
            .map(|i| {
                format!(
                    r#"<div style="height: {:.2}px"></div><hr style="border: none; border-top: 1px solid; height: 0; margin: 0"/>"#,
                    10.0 + f64::from(i) * 0.07
                )
            })
            .collect();
        let config = DocumentConfig {
            viewport: Some(Viewport::new(800, 1200, 2.625, ColorScheme::Light)),
            ..Default::default()
        };
        let mut doc = HtmlDocument::from_html(&format!("<html><body>{body}</body></html>"), config);
        doc.resolve_at_frame_time();
        let rules = |doc: &BaseDocument| -> Vec<(f32, f32)> {
            let ids = doc.query_selector_all("hr").expect("valid selector");
            ids.iter()
                .map(|&id| {
                    let layout = doc.get_node(id).expect("rule").final_layout();
                    (layout.border.top, layout.size.height)
                })
                .collect()
        };
        assert!(
            rules(&doc).iter().any(|&(border, _)| border == 0.0),
            "rounding no longer erases thin borders: keep_thin_borders can go"
        );
        assert!(keep_thin_borders(&mut doc) > 0);
        assert!(rules(&doc).iter().all(|&rule| rule == (1.0, 1.0)), "{:?}", rules(&doc));
    }
}
