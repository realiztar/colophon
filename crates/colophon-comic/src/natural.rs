//! Natural sort order for page names: "2.jpg" before "10.jpg", ignoring case.

use std::cmp::Ordering;

/// Compares two paths in natural order: runs of digits compare as numbers,
/// everything else compares case-insensitively. Ties fall back to fewer
/// leading zeros first, then to the plain byte order, so the order is total.
pub fn compare(a: &str, b: &str) -> Ordering {
    let mut x = a.chars().peekable();
    let mut y = b.chars().peekable();
    let mut zeros = Ordering::Equal;
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => break,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let m = take_digits(&mut x);
                let n = take_digits(&mut y);
                let (mt, nt) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let order = mt.len().cmp(&nt.len()).then_with(|| mt.cmp(nt));
                if order != Ordering::Equal {
                    return order;
                }
                if zeros == Ordering::Equal {
                    zeros = m.len().cmp(&n.len());
                }
            }
            (Some(c), Some(d)) => {
                x.next();
                y.next();
                let order = c.to_lowercase().cmp(d.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
    zeros.then_with(|| a.cmp(b))
}

fn take_digits(it: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut s = String::new();
    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
        s.push(c);
        it.next();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_compare_by_value() {
        let mut v = vec!["10.jpg", "2.jpg", "1.jpg", "Page 3.png", "page 20.png", "001.jpg"];
        v.sort_by(|a, b| compare(a, b));
        assert_eq!(v, ["1.jpg", "001.jpg", "2.jpg", "10.jpg", "Page 3.png", "page 20.png"]);
    }

    #[test]
    fn folders_sort_by_full_path() {
        let mut v = vec!["ch10/01.jpg", "ch2/02.jpg", "ch2/01.jpg", "CH1/10.jpg", "ch1/9.jpg"];
        v.sort_by(|a, b| compare(a, b));
        assert_eq!(v, ["ch1/9.jpg", "CH1/10.jpg", "ch2/01.jpg", "ch2/02.jpg", "ch10/01.jpg"]);
    }

    #[test]
    fn case_only_differences_are_ordered() {
        assert_eq!(compare("a.jpg", "A.jpg"), "a.jpg".cmp("A.jpg"));
        assert_eq!(compare("a.jpg", "a.jpg"), Ordering::Equal);
    }
}
