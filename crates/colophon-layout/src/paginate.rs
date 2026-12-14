//! Splits a laid-out document (one long column) into pages.
//!
//! The document is reduced to *atoms*: vertical slices that must not be cut
//! (line boxes, images). Overlapping atoms (a line next to a float, cells of a
//! table row) merge into one span; a page break can only fall between spans.
//! Pages are filled greedily, then each break is moved earlier when it would
//! leave a heading at the bottom of a page or split a paragraph leaving fewer
//! than `orphans` lines before or `widows` lines after it.

/// A vertical slice of the document that must stay on one page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Atom {
    pub top: f32,
    pub bottom: f32,
    /// What the atom belongs to: line boxes of one paragraph share an owner.
    pub owner: usize,
    /// Line of a heading: it should not end a page.
    pub keep_with_next: bool,
    /// Top of the boxes the atom opens (their borders and padding): where a
    /// page starting with it begins. At most `top`.
    pub lead: f32,
    /// Bottom of the boxes the atom closes: how far a page ending with it
    /// shows. At least `bottom`.
    pub trail: f32,
}

impl Atom {
    pub fn new(top: f32, bottom: f32, owner: usize, keep_with_next: bool) -> Self {
        Self { top, bottom, owner, keep_with_next, lead: top, trail: bottom }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    pub page_height: f32,
    /// Minimum lines of a paragraph left at the bottom of a page.
    pub orphans: usize,
    /// Minimum lines of a paragraph carried to the top of the next page.
    pub widows: usize,
}

/// One page: the document between `top` and `bottom`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Page {
    pub top: f32,
    pub bottom: f32,
    /// Index (into the atoms given to [`paginate`]) of the first atom that
    /// starts on this page: on a page that continues a span cut across pages
    /// (two columns of a bilingual table), the first line starting on it.
    /// `None` when no atom starts on the page (inside a huge image).
    pub first_atom: Option<usize>,
}

const EPSILON: f32 = 0.01;
/// Atoms overlapping by less than this are neighbors, not one unbreakable
/// block: layout rounds block positions to whole pixels, but line heights
/// are fractional (a 27.06px line in a 27px `display: block` verse).
const OVERLAP: f32 = 0.5;

#[derive(Debug, Clone, Copy)]
struct Span {
    top: f32,
    bottom: f32,
    lead: f32,
    trail: f32,
    first_atom: usize,
    first_owner: usize,
    last_owner: usize,
    keep_with_next: bool,
    forced_before: bool,
    /// Atoms merged into the span (lines, for widows and orphans).
    lines: usize,
}

/// Paginates `atoms`. `forced` holds document positions where a new page must
/// start (from `break-before`/`break-after`).
pub fn paginate(atoms: &[Atom], forced: &[f32], rules: &Rules) -> Vec<Page> {
    let spans = spans(atoms, forced);
    if spans.is_empty() {
        return vec![Page { top: 0.0, bottom: rules.page_height, first_atom: None }];
    }
    let height = rules.page_height;
    let mut pages = Vec::new();
    let mut i = 0;
    // The first page starts at the top of the document, keeping the space a
    // chapter opening leaves above its heading.
    let mut top = 0.0_f32.min(spans[0].lead);
    while i < spans.len() {
        let limit = top + height;
        if spans[i].bottom > limit + EPSILON {
            if spans[i].bottom - spans[i].top <= height + EPSILON {
                // It fits on a page once part of the space kept above it after
                // a forced break is dropped.
                top = spans[i].bottom - height;
                continue;
            }
            // Taller than a page: cut it (a huge table, a long `<pre>`).
            let first_atom = (spans[i].top >= top - EPSILON).then_some(spans[i].first_atom);
            pages.push(Page { top, bottom: limit, first_atom });
            top = limit;
            continue;
        }
        let mut j = i;
        while j + 1 < spans.len() && !spans[j + 1].forced_before && spans[j + 1].bottom <= limit + EPSILON {
            j += 1;
        }
        let natural_break = j + 1 < spans.len() && !spans[j + 1].forced_before;
        if natural_break {
            j = adjust_break(&spans, i, j, rules);
        }
        let first_atom = (spans[i].top >= top - EPSILON).then_some(spans[i].first_atom);
        let next = spans.get(j + 1);
        // The page shows the padding and borders closed by its last span, up
        // to where the next page starts showing the boxes the next span opens.
        let bottom =
            spans[j].trail.min(limit).min(next.map_or(f32::INFINITY, |n| n.lead)).max(spans[j].bottom);
        pages.push(Page { top, bottom, first_atom });
        i = j + 1;
        if let Some(next) = next {
            // After a forced break the space before the new content is kept
            // (CSS keeps margins there); after a natural one it is dropped down
            // to the borders of the boxes it opens. Never below the next span's
            // top: neighbors can overlap by rounding.
            top = if next.forced_before {
                bottom.min(next.lead)
            } else {
                next.lead.max(spans[j].bottom.min(next.top))
            };
        }
    }
    // Pages that continue a cut span start at the first atom starting on them.
    for page in pages.iter_mut().filter(|p| p.first_atom.is_none()) {
        page.first_atom = atoms
            .iter()
            .enumerate()
            .filter(|(_, a)| a.top >= page.top - EPSILON && a.top < page.bottom && a.bottom > a.top)
            .min_by(|(_, a), (_, b)| a.top.total_cmp(&b.top))
            .map(|(i, _)| i);
    }
    pages
}

/// Moves the break between spans `j` and `j + 1` earlier (never before span
/// `first`, the first span of the page) to honor keep-with-next, orphans and widows.
fn adjust_break(spans: &[Span], first: usize, mut j: usize, rules: &Rules) -> usize {
    let original = j;
    // Headings stay with what follows them.
    while j > first && spans[j].keep_with_next {
        j -= 1;
    }
    if spans[j].keep_with_next {
        return original; // The page is all heading: nothing better to do.
    }
    // Inside a paragraph?
    let owner = spans[j].last_owner;
    if spans[j].first_owner == owner && spans[j + 1].first_owner == owner {
        let start = (0..=j).rev().take_while(|&k| spans[k].first_owner == owner).last().unwrap_or(j);
        let end = (j + 1..spans.len()).take_while(|&k| spans[k].last_owner == owner).last().unwrap_or(j + 1);
        let page_start = start.max(first);
        let mut before: usize = spans[page_start..=j].iter().map(|s| s.lines).sum();
        let mut after: usize = spans[j + 1..=end].iter().map(|s| s.lines).sum();
        let paragraph_starts_on_page = start > first;
        if after < rules.widows {
            // Carry lines over until `widows` lines go to the next page.
            let mut k = j;
            while k > page_start && after < rules.widows {
                after += spans[k].lines;
                before -= spans[k].lines;
                k -= 1;
            }
            if after >= rules.widows && before >= rules.orphans {
                return k;
            }
            if paragraph_starts_on_page {
                return start - 1;
            }
        } else if before < rules.orphans && paragraph_starts_on_page {
            return start - 1;
        }
    }
    j
}

fn spans(atoms: &[Atom], forced: &[f32]) -> Vec<Span> {
    let mut order: Vec<usize> = (0..atoms.len()).filter(|&i| atoms[i].bottom > atoms[i].top).collect();
    order.sort_by(|&a, &b| {
        atoms[a].top.total_cmp(&atoms[b].top).then(atoms[a].bottom.total_cmp(&atoms[b].bottom))
    });

    let mut spans: Vec<Span> = Vec::new();
    for index in order {
        let atom = atoms[index];
        match spans.last_mut() {
            Some(span) if atom.top < span.bottom - OVERLAP => {
                span.bottom = span.bottom.max(atom.bottom);
                span.lead = span.lead.min(atom.lead);
                span.trail = span.trail.max(atom.trail);
                span.last_owner = atom.owner;
                span.keep_with_next &= atom.keep_with_next;
                span.lines += 1;
            }
            _ => spans.push(Span {
                top: atom.top,
                bottom: atom.bottom,
                lead: atom.lead,
                trail: atom.trail,
                first_atom: index,
                first_owner: atom.owner,
                last_owner: atom.owner,
                keep_with_next: atom.keep_with_next,
                forced_before: false,
                lines: 1,
            }),
        }
    }
    // A break before the first span changes nothing, but it must still claim
    // that span rather than move on to the next one.
    for &y in forced {
        if let Some(span) = spans.iter_mut().find(|s| s.top >= y - EPSILON) {
            span.forced_before = true;
        }
    }
    spans
}

/// Cuts a document `height` tall into bands `band` tall, one after another
/// with nothing left out or between them: the pages of continuous
/// scrolling. A line the edge of a band cuts shows in two parts, on the two
/// bands, which meet on screen. Every band is as tall as the others, so
/// that the bands after one always fill the screen below it: the last one
/// ends with the document and takes in the end of the one before it (a
/// document shorter than a band gets one band, blank below the text).
pub fn bands(atoms: &[Atom], height: f32, band: f32) -> Vec<Page> {
    let band = band.max(1.0);
    let count = ((height / band).ceil() as usize).max(1);
    (0..count)
        .map(|i| {
            let top = if i + 1 == count { (height - band).max(0.0) } else { i as f32 * band };
            let bottom = top + band;
            let first_atom = atoms.iter().position(|a| a.top >= top - EPSILON && a.top < bottom);
            Page { top, bottom, first_atom }
        })
        .collect()
}

/// How far down from the top of band `index` the next band starts: a whole
/// band, but less before the last band of a document, which takes in the
/// end of the one before it.
pub fn band_step(bands: &[Page], index: usize) -> f32 {
    match (bands.get(index), bands.get(index + 1)) {
        (Some(band), Some(next)) => next.top - band.top,
        (Some(band), None) => band.bottom - band.top,
        _ => 0.0,
    }
}

/// Where a point `y` CSS px down a document cut into `bands` is: the band
/// it is on, and how far below the top of that band. The view of continuous
/// scrolling that starts at `y` shows that band, scrolled by that much.
pub fn band_at(bands: &[Page], y: f32) -> (usize, f32) {
    let index = bands.partition_point(|b| b.top <= y + EPSILON).saturating_sub(1);
    let top = bands.get(index).map_or(0.0, |b| b.top);
    (index, (y - top).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: Rules = Rules { page_height: 100.0, orphans: 2, widows: 2 };

    /// Paragraphs of `lines` 10px lines, separated by 5px margins.
    fn paragraphs(lines: &[usize]) -> Vec<Atom> {
        let mut atoms = Vec::new();
        let mut y = 0.0;
        for (owner, &count) in lines.iter().enumerate() {
            for _ in 0..count {
                atoms.push(Atom::new(y, y + 10.0, owner, false));
                y += 10.0;
            }
            y += 5.0;
        }
        atoms
    }

    fn bounds(pages: &[Page]) -> Vec<(f32, f32)> {
        pages.iter().map(|p| (p.top, p.bottom)).collect()
    }

    #[test]
    fn fills_pages_without_cutting_lines() {
        // 25 lines of one paragraph: 10 + 10 + 5.
        let pages = paginate(&paragraphs(&[25]), &[], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 100.0), (100.0, 200.0), (200.0, 250.0)]);
        assert_eq!(pages[1].first_atom, Some(10));
    }

    #[test]
    fn avoids_widows() {
        // 11 lines: a full page would leave 1 line alone on the next one.
        let pages = paginate(&paragraphs(&[11]), &[], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 90.0), (90.0, 110.0)]);
    }

    #[test]
    fn avoids_orphans() {
        // A 6-line paragraph, then one whose first line would end the page alone.
        // Paragraph 2 starts at y=65; its first line fits (65–75), the second would too…
        let atoms = paragraphs(&[6, 1, 6]);
        // Lines: p0 0–60, p1 65–75, p2 80–140. Page 1 can hold p2's first two lines (80–100).
        let pages = paginate(&atoms, &[], &RULES);
        assert_eq!(pages[0].bottom, 100.0);
        let atoms = paragraphs(&[8, 6]);
        // p0 0–80, p1 85–145: only one line of p1 (85–95) fits: move it to the next page.
        let pages = paginate(&atoms, &[], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 80.0), (85.0, 145.0)]);
    }

    #[test]
    fn keeps_headings_with_the_next_paragraph() {
        let mut atoms = paragraphs(&[8, 1, 3]);
        atoms[8].keep_with_next = true; // p1 is a heading at 85–95.
        let pages = paginate(&atoms, &[], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 80.0), (85.0, 130.0)]);
    }

    #[test]
    fn honors_forced_breaks_and_keeps_their_space() {
        let atoms = paragraphs(&[2, 2]); // p0 0–20, p1 25–45
        let pages = paginate(&atoms, &[25.0], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 20.0), (20.0, 45.0)]);
    }

    #[test]
    fn forced_break_at_the_start_changes_nothing() {
        let atoms = paragraphs(&[3, 3]);
        let pages = paginate(&atoms, &[atoms[0].top], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 65.0)]);
    }

    #[test]
    fn drops_space_after_a_forced_break_when_short() {
        // A 90px figure 20px below a forced break fits once 10px of that space go.
        let atoms = vec![Atom::new(0.0, 10.0, 0, false), Atom::new(30.0, 120.0, 1, false)];
        let pages = paginate(&atoms, &[10.0], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 10.0), (20.0, 120.0)]);
        assert_eq!(pages[1].first_atom, Some(1));
    }

    #[test]
    fn neighbors_overlapping_by_rounding_stay_apart() {
        let atoms: Vec<Atom> = (0..20)
            .map(|i| {
                let top = 10.0 * i as f32;
                Atom::new(top, top + 10.06, i, false)
            })
            .collect();
        let pages = paginate(&atoms, &[], &RULES);
        // Nine 10.06px lines per page (a tenth would end at 100.06), none cut.
        assert_eq!(pages.iter().map(|p| p.first_atom).collect::<Vec<_>>(), vec![Some(0), Some(9), Some(18)]);
    }

    #[test]
    fn cuts_atoms_taller_than_a_page() {
        let atoms = vec![Atom::new(0.0, 10.0, 0, false), Atom::new(10.0, 260.0, 1, false)];
        let pages = paginate(&atoms, &[], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 10.0), (10.0, 110.0), (110.0, 210.0), (210.0, 260.0)]);
        assert_eq!(pages[2].first_atom, None);
    }

    #[test]
    fn pages_inside_a_cut_span_start_at_their_first_line() {
        // Two columns with staggered 12px lines: one span, cut at 100px.
        let mut atoms = Vec::new();
        for i in 0..15 {
            let top = 12.0 * i as f32;
            atoms.push(Atom::new(top, top + 12.0, 0, false));
            atoms.push(Atom::new(top + 6.0, top + 18.0, 1, false));
        }
        let pages = paginate(&atoms, &[], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 100.0), (100.0, 186.0)]);
        // The first line starting at or after 100px: column 2's at 102px.
        assert_eq!(pages[1].first_atom.map(|i| atoms[i].top), Some(102.0));
    }

    #[test]
    fn merges_overlapping_atoms() {
        // A float (0–30) beside lines: no break inside the float.
        let mut atoms = paragraphs(&[12]);
        atoms.push(Atom::new(85.0, 115.0, 99, false));
        let pages = paginate(&atoms, &[], &RULES);
        assert_eq!(pages[0].bottom, 80.0);
    }

    #[test]
    fn pages_show_the_borders_of_the_boxes_they_close_and_open() {
        // Two boxes (0–68 and 78–146), each with 6 lines inside 4px of border
        // and padding. The second box would leave an orphan: it moves whole.
        let mut atoms = Vec::new();
        for owner in 0..2 {
            let y = owner as f32 * 78.0 + 4.0;
            for line in 0..6 {
                let top = y + line as f32 * 10.0;
                atoms.push(Atom::new(top, top + 10.0, owner, false));
            }
            atoms[owner * 6].lead = y - 4.0;
            atoms[owner * 6 + 5].trail = y + 64.0;
        }
        let pages = paginate(&atoms, &[], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 68.0), (78.0, 146.0)]);
    }

    #[test]
    fn box_borders_past_the_page_are_cut() {
        let mut atoms = paragraphs(&[10]);
        atoms[9].trail = 104.0;
        atoms.push(Atom::new(110.0, 120.0, 1, false));
        let pages = paginate(&atoms, &[], &RULES);
        assert_eq!(bounds(&pages), vec![(0.0, 100.0), (110.0, 120.0)]);
    }

    #[test]
    fn empty_document_has_one_page() {
        assert_eq!(paginate(&[], &[], &RULES).len(), 1);
    }

    #[test]
    fn bands_cover_the_document_without_gaps() {
        let atoms = paragraphs(&[6, 9, 4]);
        // Not a whole number of bands.
        let height = atoms.last().unwrap().bottom + 5.0;
        let bands = bands(&atoms, height, 40.0);
        assert_eq!(bands.len(), (height / 40.0).ceil() as usize);
        assert_eq!(bands[0].top, 0.0);
        assert!(bands.iter().all(|b| b.bottom - b.top == 40.0), "all as tall");
        let count = bands.len();
        for pair in bands[..count - 1].windows(2) {
            assert_eq!(pair[0].bottom, pair[1].top, "one after another");
        }
        // The last one ends with the document, taking in the end of the
        // one before.
        let (before, last) = (bands[count - 2], bands[count - 1]);
        assert_eq!(last.bottom, height);
        assert!(last.top < before.bottom && last.top > before.top);
        assert_eq!(band_step(&bands, count - 2), last.top - before.top);
        assert_eq!(band_step(&bands, count - 1), 40.0);
        assert_eq!(band_step(&bands, 0), 40.0);
        // Each band knows the first line starting on it.
        for band in &bands {
            let first = band.first_atom.map(|a| atoms[a].top);
            assert!(first.is_none_or(|top| top >= band.top - EPSILON && top < band.bottom));
        }
        assert_eq!(bands[0].first_atom, Some(0));
        // A document shorter than a band, or with nothing in it, gets one.
        let short = super::bands(&atoms[..2], 20.0, 40.0);
        assert_eq!(short, [Page { top: 0.0, bottom: 40.0, first_atom: Some(0) }]);
        assert_eq!(super::bands(&[], 0.0, 40.0).len(), 1);
    }

    #[test]
    fn a_point_is_found_in_its_band() {
        let bands = bands(&paragraphs(&[30]), 300.0, 100.0);
        assert_eq!(bands.len(), 3);
        assert_eq!(band_at(&bands, 0.0), (0, 0.0));
        assert_eq!(band_at(&bands, 99.0), (0, 99.0));
        assert_eq!(band_at(&bands, 100.0), (1, 0.0));
        assert_eq!(band_at(&bands, 250.0), (2, 50.0));
        // Past the end: the last band.
        assert_eq!(band_at(&bands, 350.0).0, 2);
    }
}
