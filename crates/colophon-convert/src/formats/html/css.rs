//! The little of CSS a converted book keeps: italic, bold, underline,
//! strike-through, small caps, super/subscript, centered or right-aligned
//! text, and hidden elements. Rules for single classes (`.c`, `p.c`) are
//! read from stylesheets so classes can become inline styles.

use std::collections::HashMap;

/// The properties kept, each `None` when unset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub italic: Option<bool>,
    pub bold: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub small_caps: Option<bool>,
    pub align: Option<&'static str>,
    pub vertical: Option<&'static str>,
    pub hidden: bool,
}

impl Style {
    /// Overrides `self` with what `other` sets.
    pub fn merge(&mut self, other: &Style) {
        self.italic = other.italic.or(self.italic);
        self.bold = other.bold.or(self.bold);
        self.underline = other.underline.or(self.underline);
        self.strike = other.strike.or(self.strike);
        self.small_caps = other.small_caps.or(self.small_caps);
        self.align = other.align.or(self.align);
        self.vertical = other.vertical.or(self.vertical);
        self.hidden |= other.hidden;
    }

    /// Reads declarations (`font-style: italic; text-align: center`).
    pub fn parse(declarations: &str) -> Style {
        let mut style = Style::default();
        for declaration in declarations.split(';') {
            let Some((property, value)) = declaration.split_once(':') else { continue };
            let property = property.trim().to_ascii_lowercase();
            let value = value.replace("!important", "").trim().to_ascii_lowercase();
            match property.as_str() {
                "font-style" => style.italic = Some(matches!(value.as_str(), "italic" | "oblique")),
                "font-weight" => {
                    style.bold = match value.as_str() {
                        "bold" | "bolder" => Some(true),
                        "normal" | "lighter" => Some(false),
                        n => n.parse::<u32>().ok().map(|w| w >= 600),
                    }
                }
                "text-decoration" | "text-decoration-line" => {
                    style.underline = Some(value.contains("underline"));
                    style.strike = Some(value.contains("line-through"));
                }
                "font-variant" | "font-variant-caps" => style.small_caps = Some(value.contains("small-caps")),
                "text-align" => {
                    style.align = match value.as_str() {
                        "center" => Some("center"),
                        "right" | "end" => Some("right"),
                        "left" | "start" | "justify" => Some("left"),
                        _ => style.align,
                    }
                }
                "vertical-align" => {
                    style.vertical = match value.as_str() {
                        "super" => Some("super"),
                        "sub" => Some("sub"),
                        "baseline" => Some("baseline"),
                        _ => style.vertical,
                    }
                }
                "display" if value == "none" => style.hidden = true,
                "visibility" if value == "hidden" => style.hidden = true,
                _ => {}
            }
        }
        style
    }

    /// The inline `style` attribute for what's set (defaults left out).
    pub fn to_inline(self) -> Option<String> {
        let mut parts = Vec::new();
        if self.italic == Some(true) {
            parts.push("font-style: italic");
        }
        if self.bold == Some(true) {
            parts.push("font-weight: bold");
        }
        match (self.underline, self.strike) {
            (Some(true), Some(true)) => parts.push("text-decoration: underline line-through"),
            (Some(true), _) => parts.push("text-decoration: underline"),
            (_, Some(true)) => parts.push("text-decoration: line-through"),
            _ => {}
        }
        if self.small_caps == Some(true) {
            parts.push("font-variant: small-caps");
        }
        match self.align {
            Some("center") => parts.push("text-align: center"),
            Some("right") => parts.push("text-align: right"),
            _ => {}
        }
        match self.vertical {
            Some("super") => parts.push("vertical-align: super; font-size: 0.75em"),
            Some("sub") => parts.push("vertical-align: sub; font-size: 0.75em"),
            _ => {}
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

/// Styles of classes, from stylesheets.
#[derive(Debug, Default)]
pub(crate) struct ClassStyles {
    classes: HashMap<String, Style>,
}

impl ClassStyles {
    /// Adds the single-class rules of a stylesheet. At-rules are skipped.
    pub fn add_stylesheet(&mut self, css: &str) {
        let css = strip_comments(css);
        let mut rest = css.as_str();
        while let Some(open) = rest.find('{') {
            let selectors = rest[..open].trim();
            let Some(len) = block_len(&rest[open..]) else { break };
            let block = &rest[open + 1..open + len - 1];
            rest = &rest[open + len..];
            if selectors.starts_with('@') {
                // `@media` and `@supports` hold rules that may apply.
                let lower = selectors.to_ascii_lowercase();
                if lower.starts_with("@media") && !lower.contains("amzn-mobi")
                    || lower.starts_with("@supports")
                {
                    self.add_stylesheet(block);
                }
                continue;
            }
            let style = Style::parse(block);
            for selector in selectors.split(',') {
                if let Some(class) = single_class(selector.trim()) {
                    self.classes.entry(class.to_string()).or_default().merge(&style);
                }
            }
        }
    }

    /// The combined style of a `class` attribute.
    pub fn of(&self, class_attr: &str) -> Style {
        let mut style = Style::default();
        for class in class_attr.split_whitespace() {
            if let Some(s) = self.classes.get(class) {
                style.merge(s);
            }
        }
        style
    }
}

/// `x` of a selector `.x` or `tag.x`.
fn single_class(selector: &str) -> Option<&str> {
    let (tag, class) = selector.split_once('.')?;
    let ident =
        |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ((tag.is_empty() || ident(tag)) && ident(class)).then_some(class)
}

/// Length of a `{…}` block including both braces, nesting respected.
fn block_len(s: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..].find("*/").map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_rules_become_styles() {
        let mut styles = ClassStyles::default();
        styles.add_stylesheet(
            "/* x */ .it { font-style: italic } p.c, h1 { text-align: center; font-weight: 700 }\n\
             @media amzn-mobi { .it { font-style: normal } } @font-face { src: url(x) } .gone { display: none }\n\
             div p.nested { font-weight: bold }",
        );
        assert_eq!(styles.of("it").italic, Some(true));
        let c = styles.of("c it");
        assert_eq!(c.align, Some("center"));
        assert_eq!(c.bold, Some(true));
        assert_eq!(
            c.to_inline().as_deref(),
            Some("font-style: italic; font-weight: bold; text-align: center")
        );
        assert!(styles.of("gone").hidden);
        assert_eq!(styles.of("nested"), Style::default());
    }
}
