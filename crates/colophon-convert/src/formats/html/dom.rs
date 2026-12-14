//! A minimal DOM for html5ever to build: reference-counted nodes, enough to
//! walk the parsed document once.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use html5ever::interface::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, ParseOpts, QualName, local_name, ns, parse_document};

pub(crate) type Handle = Rc<DomNode>;

#[derive(Debug)]
pub(crate) struct DomNode {
    pub data: NodeData,
    parent: RefCell<Option<Weak<DomNode>>>,
    pub children: RefCell<Vec<Handle>>,
}

#[derive(Debug)]
pub(crate) enum NodeData {
    Document,
    Element {
        name: QualName,
        attrs: RefCell<Vec<Attribute>>,
        template: Option<Handle>,
    },
    Text(RefCell<StrTendril>),
    /// Comments, doctypes, processing instructions.
    Other,
}

impl DomNode {
    fn new(data: NodeData) -> Handle {
        Rc::new(DomNode { data, parent: RefCell::new(None), children: RefCell::new(Vec::new()) })
    }

    /// Local name of an element (lowercase for HTML elements).
    pub fn name(&self) -> Option<&str> {
        match &self.data {
            NodeData::Element { name, .. } => Some(&name.local),
            _ => None,
        }
    }

    pub fn is_html(&self) -> bool {
        matches!(&self.data, NodeData::Element { name, .. } if name.ns == ns!(html))
    }

    pub fn attr(&self, name: &str) -> Option<String> {
        match &self.data {
            NodeData::Element { attrs, .. } => {
                attrs.borrow().iter().find(|a| &*a.name.local == name).map(|a| a.value.to_string())
            }
            _ => None,
        }
    }

    pub fn attrs(&self) -> Vec<(String, String)> {
        match &self.data {
            NodeData::Element { attrs, .. } => {
                attrs.borrow().iter().map(|a| (a.name.local.to_string(), a.value.to_string())).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Text content, iteratively (documents can nest very deep).
    pub fn text(self: &Rc<Self>) -> String {
        let mut out = String::new();
        let mut stack = vec![self.clone()];
        while let Some(node) = stack.pop() {
            if let NodeData::Text(t) = &node.data {
                out.push_str(&t.borrow());
            }
            stack.extend(node.children.borrow().iter().rev().cloned());
        }
        out
    }

    pub fn find(self: &Rc<Self>, local: &str) -> Option<Handle> {
        let mut stack = vec![self.clone()];
        while let Some(node) = stack.pop() {
            if node.name() == Some(local) {
                return Some(node);
            }
            stack.extend(node.children.borrow().iter().rev().cloned());
        }
        None
    }
}

impl Drop for DomNode {
    /// Drops descendants iteratively, so deep documents don't overflow the stack.
    fn drop(&mut self) {
        let mut stack = std::mem::take(self.children.get_mut());
        while let Some(node) = stack.pop() {
            if let Ok(mut node) = Rc::try_unwrap(node) {
                stack.append(node.children.get_mut());
            }
        }
    }
}

fn parent_of(node: &Handle) -> Option<Handle> {
    node.parent.borrow().as_ref().and_then(Weak::upgrade)
}

fn detach(node: &Handle) {
    if let Some(parent) = parent_of(node) {
        parent.children.borrow_mut().retain(|c| !Rc::ptr_eq(c, node));
    }
    *node.parent.borrow_mut() = None;
}

fn append_node(parent: &Handle, child: Handle) {
    detach(&child);
    *child.parent.borrow_mut() = Some(Rc::downgrade(parent));
    parent.children.borrow_mut().push(child);
}

/// Parses an HTML document.
pub(crate) fn parse(html: &str) -> Handle {
    let sink = Sink {
        document: DomNode::new(NodeData::Document),
        placeholder: QualName::new(None, ns!(html), local_name!("div")),
    };
    parse_document(sink, ParseOpts::default()).one(html)
}

struct Sink {
    document: Handle,
    placeholder: QualName,
}

impl TreeSink for Sink {
    type Handle = Handle;
    type Output = Handle;
    type ElemName<'a> = &'a QualName;

    fn finish(self) -> Handle {
        self.document
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> Handle {
        self.document.clone()
    }

    fn elem_name<'a>(&'a self, target: &'a Handle) -> &'a QualName {
        match &target.data {
            NodeData::Element { name, .. } => name,
            _ => &self.placeholder,
        }
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Handle {
        let template = flags.template.then(|| DomNode::new(NodeData::Document));
        DomNode::new(NodeData::Element { name, attrs: RefCell::new(attrs), template })
    }

    fn create_comment(&self, _text: StrTendril) -> Handle {
        DomNode::new(NodeData::Other)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Handle {
        DomNode::new(NodeData::Other)
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        match child {
            NodeOrText::AppendNode(node) => append_node(parent, node),
            NodeOrText::AppendText(text) => {
                let last = parent.children.borrow().last().cloned();
                if let Some(last) = last
                    && let NodeData::Text(existing) = &last.data
                {
                    existing.borrow_mut().push_tendril(&text);
                    return;
                }
                append_node(parent, DomNode::new(NodeData::Text(RefCell::new(text))));
            }
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Handle,
        prev_element: &Handle,
        child: NodeOrText<Handle>,
    ) {
        if parent_of(element).is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, _name: StrTendril, _public_id: StrTendril, _system_id: StrTendril) {}

    fn get_template_contents(&self, target: &Handle) -> Handle {
        match &target.data {
            NodeData::Element { template: Some(contents), .. } => contents.clone(),
            _ => target.clone(),
        }
    }

    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        Rc::ptr_eq(x, y)
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Handle, child: NodeOrText<Handle>) {
        let Some(parent) = parent_of(sibling) else { return };
        let index = parent.children.borrow().iter().position(|c| Rc::ptr_eq(c, sibling)).unwrap_or(0);
        let node = match child {
            NodeOrText::AppendText(text) => {
                let previous = index.checked_sub(1).and_then(|i| parent.children.borrow().get(i).cloned());
                if let Some(previous) = previous
                    && let NodeData::Text(existing) = &previous.data
                {
                    existing.borrow_mut().push_tendril(&text);
                    return;
                }
                DomNode::new(NodeData::Text(RefCell::new(text)))
            }
            NodeOrText::AppendNode(node) => {
                detach(&node);
                node
            }
        };
        *node.parent.borrow_mut() = Some(Rc::downgrade(&parent));
        let mut children = parent.children.borrow_mut();
        // Detaching may have moved the sibling.
        let index = children.iter().position(|c| Rc::ptr_eq(c, sibling)).unwrap_or(index.min(children.len()));
        children.insert(index, node);
    }

    fn add_attrs_if_missing(&self, target: &Handle, attrs: Vec<Attribute>) {
        if let NodeData::Element { attrs: existing, .. } = &target.data {
            let mut existing = existing.borrow_mut();
            for attr in attrs {
                if !existing.iter().any(|a| a.name == attr.name) {
                    existing.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &Handle) {
        detach(target);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        let children = std::mem::take(&mut *node.children.borrow_mut());
        for child in children {
            *child.parent.borrow_mut() = Some(Rc::downgrade(new_parent));
            new_parent.children.borrow_mut().push(child);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_broken_html() {
        let doc = parse("<p>One <b>two <i>three</b> four<p>five<table><td>x</table>");
        let body = doc.find("body").unwrap();
        assert_eq!(body.text(), "One two three fourfivex");
        assert_eq!(body.children.borrow().iter().filter(|c| c.name() == Some("p")).count(), 2);
    }

    #[test]
    fn deep_documents_drop_quietly() {
        let html = "<div>".repeat(3_000);
        let doc = parse(&html);
        assert!(doc.find("body").is_some());
    }
}
