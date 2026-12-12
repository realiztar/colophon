//! EPUB CFI over Blitz's DOM: positions found on screen (page starts, taps,
//! selections) become CFIs without a second parse of the document.

use blitz_dom::node::NodeData;
use blitz_dom::{BaseDocument, NodeId};
use colophon_epub::cfi::dom::{CfiDom, NodeKind};

/// A Blitz document seen as a [`CfiDom`]. Nodes are Blitz node ids.
#[derive(Clone, Copy)]
pub struct BlitzDom<'a>(pub &'a BaseDocument);

impl std::fmt::Debug for BlitzDom<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BlitzDom")
    }
}

impl CfiDom for BlitzDom<'_> {
    type Node = NodeId;

    fn root_element(&self) -> Option<NodeId> {
        self.0.try_root_element().map(|n| n.id)
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.0.get_node(node)?.parent
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.0.get_node(node).map(|n| n.children.to_vec()).unwrap_or_default()
    }

    fn kind(&self, node: NodeId) -> NodeKind {
        match self.0.get_node(node).map(|n| &n.data) {
            Some(NodeData::Element(_)) => NodeKind::Element,
            Some(NodeData::Text(_)) => NodeKind::Text,
            _ => NodeKind::Other,
        }
    }

    fn text(&self, node: NodeId) -> &str {
        self.0.get_node(node).and_then(|n| n.text_data()).map_or("", |t| t.content.as_str())
    }

    fn id(&self, node: NodeId) -> Option<&str> {
        // `id` and `xml:id` share the local name.
        let element = self.0.get_node(node)?.element_data()?;
        element.attrs.iter().find(|a| &*a.name.local == "id").map(|a| a.value.as_str())
    }

    fn element_by_id(&self, id: &str) -> Option<NodeId> {
        self.0.get_element_by_id(id)
    }
}
