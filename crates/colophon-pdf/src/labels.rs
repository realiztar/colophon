//! Page labels (`/PageLabels`): "i", "ii", "1", "A-1"...

use hayro::hayro_syntax::object::{Array, Dict, Name, Object, String as PdfString};

use crate::strings::decode_text;

/// One label range: from `start` on, `prefix` + a number in `style`
/// counting from `first`.
struct Range {
    start: usize,
    style: Option<u8>,
    prefix: String,
    first: i64,
}

/// The label of each of the `count` pages, from the number tree `tree`.
/// Empty if the tree has no usable entry.
pub(crate) fn page_labels(tree: &Dict<'_>, count: usize) -> Vec<String> {
    let mut ranges = Vec::new();
    collect(tree, &mut ranges, 0);
    if ranges.is_empty() {
        return Vec::new();
    }
    ranges.sort_by_key(|r| r.start);
    (0..count)
        .map(|page| match ranges.iter().rev().find(|r| r.start <= page) {
            Some(r) => {
                let n = r.first.saturating_add((page - r.start) as i64);
                format!("{}{}", r.prefix, number(n, r.style))
            }
            None => (page + 1).to_string(),
        })
        .collect()
}

fn collect(node: &Dict<'_>, ranges: &mut Vec<Range>, depth: u32) {
    if depth > 32 || ranges.len() > 100_000 {
        return;
    }
    if let Some(nums) = node.get::<Array<'_>>(b"Nums") {
        let mut items = nums.iter::<Object<'_>>();
        while let (Some(key), Some(value)) = (items.next(), items.next()) {
            let (Object::Number(start), Object::Dict(label)) = (key, value) else { continue };
            let Ok(start) = usize::try_from(start.as_i64()) else { continue };
            ranges.push(Range {
                start,
                style: label.get::<Name<'_>>(b"S").and_then(|s| s.first().copied()),
                prefix: label
                    .get::<PdfString<'_>>(b"P")
                    .map(|p| decode_text(p.as_bytes()))
                    .unwrap_or_default(),
                first: label.get::<i64>(b"St").unwrap_or(1).max(1),
            });
        }
    }
    if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
        for kid in kids.iter::<Dict<'_>>() {
            collect(&kid, ranges, depth + 1);
        }
    }
}

/// `n` in a label style: D decimal, R/r roman, A/a letters; none for no
/// number (the prefix alone).
fn number(n: i64, style: Option<u8>) -> String {
    match style {
        Some(b'D') => n.to_string(),
        Some(b'R') => roman(n),
        Some(b'r') => roman(n).to_lowercase(),
        Some(b'A') => letters(n),
        Some(b'a') => letters(n).to_lowercase(),
        _ => String::new(),
    }
}

fn roman(mut n: i64) -> String {
    if !(1..4000).contains(&n) {
        return n.to_string();
    }
    const DIGITS: [(i64, &str); 13] = [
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
    for (value, digits) in DIGITS {
        while n >= value {
            out.push_str(digits);
            n -= value;
        }
    }
    out
}

/// A..Z, then AA..ZZ, AAA..., as the spec says.
fn letters(n: i64) -> String {
    if !(1..=26 * 1000).contains(&n) {
        return n.to_string();
    }
    let letter = char::from(b'A' + ((n - 1) % 26) as u8);
    std::iter::repeat_n(letter, ((n - 1) / 26 + 1) as usize).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_every_style() {
        assert_eq!(number(14, Some(b'r')), "xiv");
        assert_eq!(number(1994, Some(b'R')), "MCMXCIV");
        assert_eq!(number(28, Some(b'A')), "BB");
        assert_eq!(number(3, Some(b'a')), "c");
        assert_eq!(number(7, Some(b'D')), "7");
        assert_eq!(number(7, None), "");
    }
}
