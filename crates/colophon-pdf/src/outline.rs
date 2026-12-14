//! The outline (bookmarks, the table of contents) and links on pages.

use std::collections::HashSet;

use hayro::hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, String as PdfString};

use crate::document::Pdf;
use crate::error::Result;
use crate::geom::Rect;
use crate::geom::kurbo;
use crate::strings::decode_text;

/// One outline entry. The outline is a flat list in document order;
/// `level` gives the nesting (0 for top entries).
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineItem {
    pub title: String,
    /// The page it goes to, `None` for entries that go nowhere in this
    /// document (web links, other files) or whose target is broken.
    pub page: Option<usize>,
    /// Where on the page, when the PDF says: the y of the top of the view in
    /// page points.
    pub top: Option<f32>,
    pub level: usize,
}

/// Where a link goes.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    /// A page of this document, and the y of the top of the view in page
    /// points when given.
    Page { page: usize, top: Option<f32> },
    /// A web address (or `mailto:`...).
    Uri(String),
}

/// A link on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// The area to tap, in page points.
    pub rect: Rect,
    pub target: LinkTarget,
}

/// More entries than any real outline has: a guard against loops.
const MAX_ITEMS: usize = 100_000;
const MAX_DEPTH: usize = 64;

impl Pdf {
    /// The outline, empty when the PDF has none.
    pub fn outline(&self) -> Vec<OutlineItem> {
        let mut items = Vec::new();
        let first = self
            .catalog()
            .and_then(|c| c.get::<Dict<'_>>(b"Outlines"))
            .and_then(|o| o.get::<Dict<'_>>(b"First"));
        if let Some(first) = first {
            let mut seen = HashSet::new();
            self.walk_outline(first, 0, &mut seen, &mut items);
        }
        items
    }

    fn walk_outline(
        &self,
        first: Dict<'_>,
        level: usize,
        seen: &mut HashSet<ObjectIdentifier>,
        items: &mut Vec<OutlineItem>,
    ) {
        let mut next = Some(first);
        while let Some(item) = next {
            if items.len() >= MAX_ITEMS || item.obj_id().is_some_and(|id| !seen.insert(id)) {
                return;
            }
            let title =
                item.get::<PdfString<'_>>(b"Title").map(|t| decode_text(t.as_bytes())).unwrap_or_default();
            let target = self.action_target(&item);
            let (page, top) = match target {
                Some(LinkTarget::Page { page, top }) => (Some(page), top),
                _ => (None, None),
            };
            items.push(OutlineItem { title, page, top, level });
            if level + 1 < MAX_DEPTH
                && let Some(child) = item.get::<Dict<'_>>(b"First")
            {
                self.walk_outline(child, level + 1, seen, items);
            }
            next = item.get::<Dict<'_>>(b"Next");
        }
    }

    /// The links on a page: internal ones (table of contents, footnotes,
    /// cross references) and web links.
    pub fn links(&self, index: usize) -> Result<Vec<Link>> {
        use hayro::hayro_interpret::util::TransformExt;
        let page = self.page(index)?;
        let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else {
            return Ok(Vec::new());
        };
        let to_page = page.initial_transform(true).to_kurbo();
        let mut links = Vec::new();
        for annot in annots.iter::<Dict<'_>>() {
            if annot.get::<Name<'_>>(b"Subtype").as_deref() != Some(&b"Link"[..]) {
                continue;
            }
            let Some(rect) = annot.get::<hayro::hayro_syntax::object::Rect>(b"Rect") else { continue };
            let Some(target) = self.action_target(&annot) else { continue };
            let user = kurbo::Rect::new(rect.x0, rect.y0, rect.x1, rect.y1);
            links.push(Link { rect: Rect::from_kurbo(to_page.transform_rect_bbox(user)), target });
        }
        Ok(links)
    }

    /// The target of an outline item or link: its `/Dest`, or its `/A`
    /// action when that is a go-to or a URI.
    fn action_target(&self, dict: &Dict<'_>) -> Option<LinkTarget> {
        if let Some(dest) = dict.get::<Object<'_>>(b"Dest") {
            let (page, top) = self.resolve_dest(&dest, 0)?;
            return Some(LinkTarget::Page { page, top });
        }
        let action = dict.get::<Dict<'_>>(b"A")?;
        match action.get::<Name<'_>>(b"S").as_deref()? {
            b"GoTo" => {
                let (page, top) = self.resolve_dest(&action.get::<Object<'_>>(b"D")?, 0)?;
                Some(LinkTarget::Page { page, top })
            }
            b"URI" => {
                let uri = action.get::<PdfString<'_>>(b"URI")?;
                // URIs are 7-bit ASCII; anything else is a writer's mistake.
                let uri = String::from_utf8_lossy(uri.as_bytes()).trim().to_string();
                (!uri.is_empty()).then_some(LinkTarget::Uri(uri))
            }
            _ => None,
        }
    }
}
