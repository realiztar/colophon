//! The outline (bookmarks, the table of contents).

use djvu_rs::DjVuBookmark;

use crate::document::Djvu;

/// One outline entry. The outline is a flat list in document order;
/// `level` gives the nesting (0 for top entries).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub title: String,
    /// The page it goes to, `None` for entries that go nowhere in this
    /// document (web links) or whose target is broken.
    pub page: Option<usize>,
    pub level: usize,
}

/// More entries than any real outline has: a guard against loops.
const MAX_ITEMS: usize = 100_000;

impl Djvu {
    /// The outline, empty when the document has none.
    pub fn outline(&self) -> Vec<OutlineItem> {
        let pages = Pages::of(self);
        let mut items = Vec::new();
        walk(self.doc().bookmarks(), 0, &pages, &mut items);
        items
    }
}

fn walk(bookmarks: &[DjVuBookmark], level: usize, pages: &Pages, items: &mut Vec<OutlineItem>) {
    for bookmark in bookmarks {
        if items.len() >= MAX_ITEMS {
            return;
        }
        let title = bookmark.title.trim().to_string();
        items.push(OutlineItem { title, page: pages.resolve(&bookmark.url), level });
        walk(&bookmark.children, level + 1, pages, items);
    }
}

/// What a link inside the document can name a page by.
struct Pages {
    count: usize,
    /// The page files' names, in page order ("p0001.djvu").
    ids: Vec<String>,
    /// Their titles, often the printed page number ("xii", "15").
    titles: Vec<String>,
}

impl Pages {
    fn of(djvu: &Djvu) -> Pages {
        let entries = djvu.doc().component_directory().unwrap_or_default();
        let (ids, titles) = entries.into_iter().filter(|e| e.kind == 'P').map(|e| (e.id, e.title)).unzip();
        Pages { count: djvu.page_count(), ids, titles }
    }

    /// The page a link goes to. Links inside the document start with '#'
    /// and name a page as DjVuLibre's viewer reads them: by its file name,
    /// by its title, then by its number from 1 ("#12", also "#page=12").
    fn resolve(&self, url: &str) -> Option<usize> {
        let name = url.trim().strip_prefix('#')?;
        let page = self
            .ids
            .iter()
            .position(|id| id == name)
            .or_else(|| self.titles.iter().position(|t| t == name))
            .or_else(|| {
                let number = name.strip_prefix("page").map_or(name, |n| n.trim_start_matches(['=', '_']));
                number.trim().parse::<usize>().ok().and_then(|n| n.checked_sub(1))
            })?;
        (page < self.count).then_some(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_links_to_pages() {
        let pages = Pages {
            count: 3,
            ids: vec!["p1.djvu".into(), "p2.djvu".into(), "p3.djvu".into()],
            titles: vec!["i".into(), "1".into(), "2".into()],
        };
        assert_eq!(pages.resolve("#p3.djvu"), Some(2));
        assert_eq!(pages.resolve("#i"), Some(0));
        // A title wins over a page number: page "1" is the second page.
        assert_eq!(pages.resolve("#1"), Some(1));
        assert_eq!(pages.resolve("#page=3"), Some(2));
        assert_eq!(pages.resolve("#9"), None);
        assert_eq!(pages.resolve("#0"), None);
        assert_eq!(pages.resolve("https://example.com/"), None);
    }
}
