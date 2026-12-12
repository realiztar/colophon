//! Page breaks declared in the book's CSS.
//!
//! Blitz's style engine (Stylo in Servo mode) doesn't compute the fragmentation
//! properties (`break-before`, `page-break-after`…): they are Gecko-only. Books
//! that keep several chapters in one file rely on them, so this module reads
//! the declarations from the stylesheets and the paginator applies them, with
//! the cascade rules that matter here: importance, specificity and order
//! (Project Gutenberg books do `h2 { page-break-before: always }` and then
//! `h2.nobreak { page-break-before: avoid }`). Media queries are ignored.

/// Which side of an element a declaration is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BreakSide {
    Before,
    After,
}

/// One `break-before`/`break-after` (or legacy `page-break-*`) declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakRule {
    /// A single complex selector (selector lists are split).
    pub selector: String,
    pub side: BreakSide,
    /// Whether the value forces a page break (`always`, `page`, `left`…);
    /// otherwise it cancels one (`auto`, `avoid`…).
    pub forced: bool,
    /// Cascade precedence: importance, specificity, then source order.
    pub precedence: Precedence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Precedence {
    pub important: bool,
    /// Inline `style` attributes beat any selector.
    pub inline: bool,
    /// (ids, classes/attributes/pseudo-classes, types).
    pub specificity: (u32, u32, u32),
    pub order: usize,
}

/// Break declarations of a stylesheet, in source order. `order_base` numbers
/// rules after those of earlier stylesheets.
pub fn rules(css: &str, order_base: usize) -> Vec<BreakRule> {
    let mut out = Vec::new();
    scan_rules(&strip_comments(css), order_base, &mut out);
    out
}

/// Break declarations of an inline `style` attribute.
pub fn inline_rules(style: &str, order: usize) -> Vec<(BreakSide, bool, Precedence)> {
    declarations(style)
        .into_iter()
        .map(|(side, forced, important)| {
            (side, forced, Precedence { important, inline: true, specificity: (0, 0, 0), order })
        })
        .collect()
}

fn scan_rules(css: &str, order_base: usize, out: &mut Vec<BreakRule>) {
    let mut rest = css;
    loop {
        // `@import …;` and similar statements end at a semicolon, not a block.
        while let Some(stripped) = rest.trim_start().strip_prefix('@') {
            match (stripped.find(';'), stripped.find('{')) {
                (Some(semi), Some(brace)) if semi < brace => rest = &stripped[semi + 1..],
                (Some(semi), None) => rest = &stripped[semi + 1..],
                _ => break,
            }
        }
        let Some(open) = rest.find('{') else { break };
        let prelude = rest[..open].trim();
        let Some(close) = matching_brace(rest, open) else { break };
        let body = &rest[open + 1..close];
        if let Some(at_rule) = prelude.strip_prefix('@') {
            // Conditional group rules contain rules; others (@font-face, @page…) don't.
            if at_rule.starts_with("media") || at_rule.starts_with("supports") || at_rule.starts_with("layer")
            {
                scan_rules(body, order_base, out);
            }
        } else if !prelude.is_empty() {
            for (side, forced, important) in declarations(body) {
                for selector in split_selector_list(prelude) {
                    let precedence = Precedence {
                        important,
                        inline: false,
                        specificity: specificity(&selector),
                        order: order_base + out.len(),
                    };
                    out.push(BreakRule { selector, side, forced, precedence });
                }
            }
        }
        rest = &rest[close + 1..];
    }
}

/// (side, forced, important) for each break declaration in a block.
fn declarations(body: &str) -> Vec<(BreakSide, bool, bool)> {
    let mut found = Vec::new();
    for declaration in body.split(';') {
        let Some((property, value)) = declaration.split_once(':') else { continue };
        let property = property.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        let important = value.ends_with("!important");
        let value = value.trim_end_matches("!important").trim();
        let forced = match property.as_str() {
            "page-break-before" | "page-break-after" => matches!(value, "always" | "left" | "right"),
            "break-before" | "break-after" => {
                matches!(value, "page" | "always" | "left" | "right" | "recto" | "verso")
            }
            _ => continue,
        };
        let side = if property.ends_with("before") { BreakSide::Before } else { BreakSide::After };
        found.push((side, forced, important));
    }
    found
}

/// Splits `a, b:is(c, d)` at top-level commas.
fn split_selector_list(list: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for c in list.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(current.trim().to_string());
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    parts.push(current.trim().to_string());
    parts.retain(|p| !p.is_empty());
    parts
}

/// Approximate specificity of a complex selector: enough to order the rules
/// books write (`h2` < `h2.nobreak` < `#id`).
fn specificity(selector: &str) -> (u32, u32, u32) {
    let (mut ids, mut classes, mut types) = (0, 0, 0);
    let mut chars = selector.chars().peekable();
    let mut at_compound_start = true;
    while let Some(c) = chars.next() {
        match c {
            '#' => ids += 1,
            '.' => classes += 1,
            '[' => {
                classes += 1;
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                }
            }
            ':' => {
                if chars.peek() == Some(&':') {
                    chars.next();
                    types += 1; // Pseudo-element.
                } else {
                    classes += 1;
                }
                // Skip the name and any argument.
                while chars.peek().is_some_and(|c| c.is_alphanumeric() || *c == '-') {
                    chars.next();
                }
                if chars.peek() == Some(&'(') {
                    let mut depth = 0;
                    for c in chars.by_ref() {
                        match c {
                            '(' => depth += 1,
                            ')' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            c if c.is_whitespace() || matches!(c, '>' | '+' | '~') => {
                at_compound_start = true;
                continue;
            }
            c if at_compound_start && (c.is_alphabetic() || c == '_') => {
                types += 1;
                while chars.peek().is_some_and(|c| c.is_alphanumeric() || matches!(*c, '-' | '_' | '|')) {
                    chars.next();
                }
            }
            _ => {}
        }
        at_compound_start = false;
    }
    (ids, classes, types)
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Index of the `}` closing the `{` at `open`, skipping strings.
fn matching_brace(css: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in css[open..].char_indices() {
        if let Some(q) = quote {
            match c {
                '\\' if !escaped => {
                    escaped = true;
                    continue;
                }
                c if c == q && !escaped => quote = None,
                _ => {}
            }
            escaped = false;
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(rules: &[BreakRule]) -> Vec<(&str, BreakSide, bool)> {
        rules.iter().map(|r| (r.selector.as_str(), r.side, r.forced)).collect()
    }

    #[test]
    fn finds_legacy_and_modern_breaks() {
        let css = r#"
            @charset "utf-8";
            @import url("base.css");
            /* h1 { page-break-before: always } */
            h1, h2.chapter { page-break-before: always; }
            div.chapter { break-before: page !important }
            .end { PAGE-BREAK-AFTER: Always }
            p { page-break-inside: avoid; content: "}" }
            @media screen { .part { break-before: right } }
            @font-face { font-family: X; src: url(x.otf) }
            h2.nobreak { page-break-before: avoid }
        "#;
        let rules = rules(css, 0);
        assert_eq!(
            summary(&rules),
            vec![
                ("h1", BreakSide::Before, true),
                ("h2.chapter", BreakSide::Before, true),
                ("div.chapter", BreakSide::Before, true),
                (".end", BreakSide::After, true),
                (".part", BreakSide::Before, true),
                ("h2.nobreak", BreakSide::Before, false),
            ]
        );
        assert!(rules[2].precedence.important);
        // The cancelling rule outranks `h1`-style type selectors.
        assert!(rules[5].precedence > rules[0].precedence);
    }

    #[test]
    fn computes_specificity() {
        assert_eq!(specificity("h2"), (0, 0, 1));
        assert_eq!(specificity("h2.nobreak"), (0, 1, 1));
        assert_eq!(specificity("div#main > p.first:first-child"), (1, 2, 2));
        assert_eq!(specificity("section[epub|type~='chapter'] h1::before"), (0, 1, 3));
        assert_eq!(specificity("*"), (0, 0, 0));
    }

    #[test]
    fn splits_selector_lists() {
        assert_eq!(split_selector_list("a, b:is(c, d) ,e"), vec!["a", "b:is(c, d)", "e"]);
    }

    #[test]
    fn reads_inline_styles() {
        let rules = inline_rules("margin: 0; page-break-after: always", 7);
        assert_eq!(rules.len(), 1);
        assert_eq!((rules[0].0, rules[0].1), (BreakSide::After, true));
        assert!(rules[0].2.inline);
    }
}
