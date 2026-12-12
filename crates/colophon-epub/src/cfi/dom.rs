//! Mapping between CFI paths and positions in a DOM.
//!
//! The algorithms only need a small read-only view of a DOM ([`CfiDom`]), so the
//! same code works on our own XML parse of a chapter (roxmltree, see
//! [`super::roxml`]) and on the layout engine's DOM.
//!
//! Positions inside text are expressed with UTF-8 byte offsets on the Rust side
//! and converted to UTF-16 code units in the CFI.

use super::{Offset, Step};

/// What a DOM node is, as far as CFI counting is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Element,
    /// Text or CDATA: contributes characters to a text run.
    Text,
    /// Comments, processing instructions…: part of a run but without characters.
    Other,
}

/// Read-only view of a DOM, enough to generate and resolve CFIs.
pub trait CfiDom {
    type Node: Copy + Eq + std::fmt::Debug;

    /// The document element (`<html>`). The first step after an indirection
    /// indexes its children.
    fn root_element(&self) -> Option<Self::Node>;
    fn parent(&self, node: Self::Node) -> Option<Self::Node>;
    fn children(&self, node: Self::Node) -> Vec<Self::Node>;
    fn kind(&self, node: Self::Node) -> NodeKind;
    /// Text content of a text node; empty for other nodes.
    fn text(&self, node: Self::Node) -> &str;
    /// The `id` (or `xml:id`) attribute of an element.
    fn id(&self, node: Self::Node) -> Option<&str>;
    /// Finds an element by id, used to recover from stale step indices.
    fn element_by_id(&self, id: &str) -> Option<Self::Node>;
}

/// A position in a DOM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomPoint<N> {
    /// Inside a text node, at a UTF-8 byte offset into its text.
    Text { node: N, offset: usize },
    /// At the start of an element (images, empty elements, stale ranges…).
    Element(N),
}

/// Why a CFI could not be resolved against a document.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    #[error("the document has no root element")]
    NoRoot,
    #[error("step {step} (/{index}) points past the children of its parent")]
    MissingChild { step: usize, index: u32 },
    #[error("step {step} (/{index}) is a text run but is not the last step")]
    TextRunNotLast { step: usize, index: u32 },
    #[error("step index 0 is not valid")]
    ZeroIndex,
}

/// Errors generating a CFI for a position.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GenerateError {
    #[error("the node is not inside the document element")]
    Detached,
    #[error("the offset is not inside the text node")]
    OffsetOutOfRange,
}

/// Generates the steps and offset (relative to the document element) for `point`.
pub fn generate<D: CfiDom>(
    dom: &D,
    point: DomPoint<D::Node>,
) -> Result<(Vec<Step>, Option<Offset>), GenerateError> {
    match point {
        DomPoint::Element(element) => Ok((element_path(dom, element)?, None)),
        DomPoint::Text { node, offset } => {
            let text = dom.text(node);
            if offset > text.len() || !text.is_char_boundary(offset) {
                return Err(GenerateError::OffsetOutOfRange);
            }
            let parent = dom.parent(node).ok_or(GenerateError::Detached)?;
            // Find the run (odd index) holding `node` and the UTF-16 length of the
            // text that precedes it within that run.
            let mut elements_before = 0u32;
            let mut run_prefix = 0usize;
            let mut found = false;
            for child in dom.children(parent) {
                if child == node {
                    found = true;
                    break;
                }
                match dom.kind(child) {
                    NodeKind::Element => {
                        elements_before += 1;
                        run_prefix = 0;
                    }
                    NodeKind::Text => run_prefix += utf16_len(dom.text(child)),
                    NodeKind::Other => {}
                }
            }
            if !found {
                return Err(GenerateError::Detached);
            }
            let mut steps = element_path(dom, parent)?;
            steps.push(Step::new(2 * elements_before + 1));
            let char_offset = run_prefix + utf8_to_utf16(text, offset);
            Ok((steps, Some(Offset::character(char_offset as u32))))
        }
    }
}

/// Steps from the document element down to `element` (excluded root).
fn element_path<D: CfiDom>(dom: &D, element: D::Node) -> Result<Vec<Step>, GenerateError> {
    let root = dom.root_element().ok_or(GenerateError::Detached)?;
    let mut steps = Vec::new();
    let mut current = element;
    while current != root {
        let parent = dom.parent(current).ok_or(GenerateError::Detached)?;
        let position = dom
            .children(parent)
            .into_iter()
            .filter(|c| dom.kind(*c) == NodeKind::Element)
            .position(|c| c == current)
            .ok_or(GenerateError::Detached)?;
        let index = 2 * (position as u32 + 1);
        steps.push(match dom.id(current) {
            Some(id) if !id.is_empty() => Step::with_assertion(index, id),
            _ => Step::new(index),
        });
        current = parent;
    }
    steps.reverse();
    Ok(steps)
}

/// Resolves steps (relative to the document element) and an optional offset.
///
/// Stale indices are corrected with the step's id assertion when possible, as
/// the CFI specification recommends. Offsets past the end of a text run are
/// clamped to its end.
pub fn resolve<D: CfiDom>(
    dom: &D,
    steps: &[Step],
    offset: Option<&Offset>,
) -> Result<DomPoint<D::Node>, ResolveError> {
    let mut current = dom.root_element().ok_or(ResolveError::NoRoot)?;
    for (i, step) in steps.iter().enumerate() {
        if step.index == 0 {
            return Err(ResolveError::ZeroIndex);
        }
        if step.is_element() {
            let by_index = dom
                .children(current)
                .into_iter()
                .filter(|c| dom.kind(*c) == NodeKind::Element)
                .nth(step.index as usize / 2 - 1);
            let asserted = step.assertion.as_deref();
            current = match by_index {
                Some(found) if asserted.is_none() || dom.id(found) == asserted => found,
                // The assertion wins when it disagrees with the index. The lookup
                // by id is only done then: it may scan the whole document.
                _ => match (asserted.and_then(|id| dom.element_by_id(id)), by_index) {
                    (Some(by_id), _) | (None, Some(by_id)) => by_id,
                    (None, None) => return Err(ResolveError::MissingChild { step: i, index: step.index }),
                },
            };
        } else {
            if i + 1 != steps.len() {
                return Err(ResolveError::TextRunNotLast { step: i, index: step.index });
            }
            let char_offset = match offset {
                Some(Offset::Character { offset, .. }) => *offset as usize,
                _ => 0,
            };
            return resolve_in_run(dom, current, step.index, char_offset)
                .ok_or(ResolveError::MissingChild { step: i, index: step.index });
        }
    }
    Ok(DomPoint::Element(current))
}

/// Finds the text position `char_offset` (UTF-16) inside run `index` of `parent`.
fn resolve_in_run<D: CfiDom>(
    dom: &D,
    parent: D::Node,
    index: u32,
    char_offset: usize,
) -> Option<DomPoint<D::Node>> {
    let run = (index as usize - 1) / 2; // number of element children before the run
    let children = dom.children(parent);
    let element_count = children.iter().filter(|c| dom.kind(**c) == NodeKind::Element).count();
    if run > element_count {
        return None;
    }
    let mut elements_seen = 0;
    let mut remaining = char_offset;
    let mut last_text = None;
    let mut next_element = None;
    for child in children {
        match dom.kind(child) {
            NodeKind::Element => {
                if elements_seen == run {
                    next_element = Some(child);
                    break;
                }
                elements_seen += 1;
            }
            NodeKind::Text if elements_seen == run => {
                let text = dom.text(child);
                let len = utf16_len(text);
                if remaining <= len {
                    // At the boundary between two text nodes of one run this picks
                    // the end of the first; both are the same CFI position.
                    return Some(DomPoint::Text { node: child, offset: utf16_to_utf8(text, remaining) });
                }
                remaining -= len;
                last_text = Some(child);
            }
            _ => {}
        }
    }
    // Offset past the run: clamp to the end of its last text node.
    if let Some(node) = last_text {
        return Some(DomPoint::Text { node, offset: dom.text(node).len() });
    }
    // Empty run: the closest element boundary.
    Some(DomPoint::Element(next_element.unwrap_or(parent)))
}

// ---------------------------------------------------------------------------
// UTF-16 offsets
// ---------------------------------------------------------------------------

/// Length of `s` in UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Converts a UTF-8 byte offset (on a char boundary) to UTF-16 code units.
pub fn utf8_to_utf16(s: &str, byte_offset: usize) -> usize {
    utf16_len(&s[..byte_offset])
}

/// Converts a UTF-16 offset to a UTF-8 byte offset, clamping to the end of `s`.
/// An offset in the middle of a surrogate pair moves to the start of that char.
pub fn utf16_to_utf8(s: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    for (byte, c) in s.char_indices() {
        if units >= utf16_offset {
            return byte;
        }
        units += c.len_utf16();
        if units > utf16_offset {
            return byte;
        }
    }
    s.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_conversions_handle_accents_and_astral_chars() {
        let s = "camión 📖 ñ";
        // "camión " is 7 UTF-16 units but 8 bytes.
        assert_eq!(utf8_to_utf16(s, 8), 7);
        assert_eq!(utf16_to_utf8(s, 7), 8);
        // The emoji takes 2 UTF-16 units and 4 bytes.
        let after_emoji_bytes = 8 + 4;
        assert_eq!(utf8_to_utf16(s, after_emoji_bytes), 9);
        assert_eq!(utf16_to_utf8(s, 9), after_emoji_bytes);
        // Middle of the surrogate pair snaps to the start of the emoji.
        assert_eq!(utf16_to_utf8(s, 8), 8);
        // Past the end clamps.
        assert_eq!(utf16_to_utf8(s, 1000), s.len());
    }
}
