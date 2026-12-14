//! MathML markup as a tree of elements for layout.
//!
//! Namespaces are ignored (books write `<math>`, `<m:math>` or `<mml:math>`).
//! Legacy forms become their modern equivalent here: `<mfenced>` an `<mrow>`
//! with fences and separators, `<semantics>` and `<maction>` the child that
//! is shown. Elements that are not presentation MathML (content MathML, HTML)
//! become `<mtext>` with their text.

use roxmltree::Node;

/// Deeper markup is drawn as text: recursion has to stop somewhere.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Element {
    /// Local name: "mi", "mrow"…
    pub name: String,
    pub attrs: Vec<(String, String)>,
    /// Child elements (of layout elements).
    pub children: Vec<Element>,
    /// Text (of token elements).
    pub text: String,
}

/// Token elements, whose content is text.
const TOKENS: &[&str] = &["mi", "mn", "mo", "mtext", "ms"];

/// Elements laid out from their child elements.
const LAYOUT: &[&str] = &[
    "math",
    "mrow",
    "mfrac",
    "msqrt",
    "mroot",
    "mstyle",
    "merror",
    "mpadded",
    "mphantom",
    "menclose",
    "msub",
    "msup",
    "msubsup",
    "munder",
    "mover",
    "munderover",
    "mmultiscripts",
    "mprescripts",
    "none",
    "mtable",
    "mtr",
    "mlabeledtr",
    "mtd",
    "mspace",
];

impl Element {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_string(), ..Self::default() }
    }

    pub fn token(name: &str, text: &str) -> Self {
        Self { name: name.to_string(), text: text.to_string(), ..Self::default() }
    }

    pub fn with_attr(mut self, name: &str, value: &str) -> Self {
        self.attrs.push((name.to_string(), value.to_string()));
        self
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.trim())
    }

    /// The child at `index`, or an empty `<mrow>` where the markup has none.
    pub fn child(&self, index: usize) -> Element {
        self.children.get(index).cloned().unwrap_or_else(|| Element::new("mrow"))
    }
}

/// The element tree of a MathML element (normally `<math>`).
pub(crate) fn from_node(node: Node<'_, '_>) -> Element {
    convert(node, 0).unwrap_or_else(|| Element::new("mrow"))
}

fn convert(node: Node<'_, '_>, depth: usize) -> Option<Element> {
    if !node.is_element() {
        return None;
    }
    let name = node.tag_name().name();
    let attrs: Vec<(String, String)> =
        node.attributes().map(|a| (a.name().to_string(), a.value().to_string())).collect();
    if depth > MAX_DEPTH {
        return Some(Element { name: "mtext".into(), attrs, children: Vec::new(), text: text_of(node) });
    }
    let element_children = || node.children().filter_map(|c| convert(c, depth + 1));
    match name {
        _ if TOKENS.contains(&name) => {
            Some(Element { name: name.into(), attrs, children: Vec::new(), text: text_of(node) })
        }
        "semantics" => {
            // The first child is what is shown, unless it is content MathML and
            // an annotation carries presentation MathML.
            let first = node.children().find(|c| c.is_element());
            let presentation = first.filter(|c| is_presentation(c.tag_name().name())).or_else(|| {
                node.children()
                    .filter(|c| c.has_tag_name_local("annotation-xml"))
                    .find(|c| {
                        c.attribute("encoding").is_some_and(|e| {
                            let e = e.to_ascii_lowercase();
                            e == "mathml-presentation" || e == "application/mathml-presentation+xml"
                        })
                    })
                    .and_then(|a| a.children().find(|c| c.is_element()))
                    .or(first)
            });
            presentation.and_then(|c| convert(c, depth + 1))
        }
        "maction" => {
            let selection: usize =
                node.attribute("selection").and_then(|s| s.trim().parse().ok()).unwrap_or(1);
            let children: Vec<Node<'_, '_>> = node.children().filter(|c| c.is_element()).collect();
            children
                .get(selection.saturating_sub(1))
                .or(children.first())
                .and_then(|c| convert(*c, depth + 1))
        }
        "annotation" | "annotation-xml" => None,
        "mfenced" => Some(fenced(&attrs, element_children().collect())),
        "mglyph" => {
            // An image glyph we cannot show: its alternative text.
            let alt = node.attribute("alt").unwrap_or_default();
            Some(Element::token("mtext", alt))
        }
        _ if LAYOUT.contains(&name) => Some(Element {
            name: name.into(),
            attrs,
            children: element_children().collect(),
            text: String::new(),
        }),
        // Content MathML, HTML, or anything else: its text.
        _ => Some(Element {
            name: "mtext".into(),
            attrs: Vec::new(),
            children: Vec::new(),
            text: text_of(node),
        }),
    }
}

fn is_presentation(name: &str) -> bool {
    TOKENS.contains(&name) || LAYOUT.contains(&name) || matches!(name, "mfenced" | "maction" | "semantics")
}

/// The text of a token: its text nodes, without those of annotations.
fn text_of(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.is_text())
        .filter(|n| {
            !n.ancestors()
                .take_while(|a| *a != node)
                .any(|a| a.has_tag_name_local("annotation") || a.has_tag_name_local("annotation-xml"))
        })
        .filter_map(|n| n.text())
        .collect()
}

trait LocalName {
    fn has_tag_name_local(&self, name: &str) -> bool;
}

impl LocalName for Node<'_, '_> {
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}

/// `<mfenced open="(" close=")" separators=",">a b</mfenced>` as the
/// `<mrow>` it stands for: `(a,b)`, the content in an inner row.
fn fenced(attrs: &[(String, String)], children: Vec<Element>) -> Element {
    let attr = |name: &str| attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    let open = attr("open").unwrap_or("(").trim();
    let close = attr("close").unwrap_or(")").trim();
    let separators: Vec<char> =
        attr("separators").unwrap_or(",").chars().filter(|c| !c.is_whitespace()).collect();
    let fence = |text: &str, form: &str| {
        Element::token("mo", text)
            .with_attr("fence", "true")
            .with_attr("stretchy", "true")
            .with_attr("form", form)
    };

    let count = children.len();
    let mut inner = Vec::new();
    for (i, child) in children.into_iter().enumerate() {
        if i > 0
            && let Some(&separator) = separators.get(i - 1).or(separators.last())
        {
            inner.push(Element::token("mo", &separator.to_string()).with_attr("separator", "true"));
        }
        inner.push(child);
    }
    let mut row = Element::new("mrow");
    if !open.is_empty() {
        row.children.push(fence(open, "prefix"));
    }
    if count > 1 {
        row.children.push(Element { name: "mrow".into(), children: inner, ..Element::default() });
    } else {
        row.children.extend(inner);
    }
    if !close.is_empty() {
        row.children.push(fence(close, "postfix"));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(markup: &str) -> Element {
        let doc = roxmltree::Document::parse(markup).expect("valid XML");
        from_node(doc.root_element())
    }

    #[test]
    fn fenced_becomes_a_row() {
        let e = parse("<mfenced><mi>a</mi><mi>b</mi><mi>c</mi></mfenced>");
        assert_eq!(e.name, "mrow");
        let texts: Vec<&str> = e.children.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["(", "", ")"]);
        let inner: Vec<&str> = e.children[1].children.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(inner, ["a", ",", "b", ",", "c"]);
    }

    #[test]
    fn semantics_shows_presentation() {
        let e = parse(
            r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><semantics><mi>x</mi>
               <annotation encoding="application/x-tex">x</annotation></semantics></math>"#,
        );
        assert_eq!(e.children, [Element::token("mi", "x")]);
        let e = parse(
            r#"<semantics><apply><ci>y</ci></apply><annotation-xml encoding="MathML-Presentation"><mi>y</mi></annotation-xml></semantics>"#,
        );
        assert_eq!(e, Element::token("mi", "y"));
    }

    #[test]
    fn unknown_elements_become_text() {
        let e = parse(r#"<mrow><apply><plus/><ci>a</ci><cn>1</cn></apply></mrow>"#);
        assert_eq!(e.children, [Element::token("mtext", "a1")]);
    }
}
