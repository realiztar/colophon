//! PDFs as pages, from colophon-pdf: painted for the viewer, searched, and
//! their text picked out where the reader drags.

use std::path::Path;

use colophon_pdf::{Pdf, Rect, RenderOptions, SearchOptions, TextRun};
use image::RgbaImage;

use crate::pictures::{Pages, Refused, Text};

/// A PDF, open.
struct PdfPages(Pdf);

/// Opens the PDF at `path` for the viewer, with its password if it has one.
pub fn open(path: &Path, password: Option<&str>) -> Result<Box<dyn Pages>, Refused> {
    let opened = match password {
        Some(password) => Pdf::open_with_password(path, password),
        None => Pdf::open(path),
    };
    match opened {
        Ok(pdf) if pdf.page_count() > 0 => Ok(Box::new(PdfPages(pdf))),
        Ok(_) => Err(Refused::Other("the PDF has no pages".into())),
        Err(colophon_pdf::Error::PasswordRequired) => Err(Refused::Password { wrong: false }),
        Err(colophon_pdf::Error::WrongPassword) => Err(Refused::Password { wrong: true }),
        Err(e) => Err(Refused::Other(e.to_string())),
    }
}

impl Pages for PdfPages {
    fn count(&self) -> usize {
        self.0.page_count()
    }

    fn size(&self, index: usize) -> (u32, u32) {
        let (w, h) = self.0.page_size(index).unwrap_or((595.0, 842.0));
        // In hundredths of a point: only the shape matters.
        ((w * 100.0) as u32, (h * 100.0) as u32)
    }

    fn paint(&self, index: usize, width: u32, height: u32) -> Option<RgbaImage> {
        match self.0.render(index, &RenderOptions::fit(width.max(1), height.max(1))) {
            Ok(image) => Some(image),
            Err(e) => {
                log::warn!("PDF page {index}: {e}");
                None
            }
        }
    }

    fn text(&self) -> Option<&dyn Text> {
        Some(self)
    }
}

impl Text for PdfPages {
    fn search(&self, query: &str, limit: usize) -> Vec<(usize, String)> {
        let options = SearchOptions { max_hits: limit, ..SearchOptions::default() };
        self.0
            .search(query, &options)
            .into_iter()
            .map(|hit| {
                let words = format!("{}{}{}", hit.before, hit.matched, hit.after);
                let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
                (hit.page, format!("…{words}…"))
            })
            .collect()
    }

    fn boxes(&self, index: usize, query: &str) -> Vec<[f32; 4]> {
        let Ok(size) = self.0.page_size(index) else { return Vec::new() };
        let Ok(hits) = self.0.search_page(index, query, &SearchOptions::default()) else {
            return Vec::new();
        };
        hits.iter().flat_map(|hit| hit.rects.iter()).map(|r| fraction(r, size)).collect()
    }

    fn select(&self, index: usize, from: (f32, f32), to: (f32, f32)) -> (String, Vec<[f32; 4]>) {
        let (Ok(size), Ok(runs)) = (self.0.page_size(index), self.0.text(index)) else {
            return Default::default();
        };
        selection(&runs, size, from, to)
    }

    /// A page with no text objects, or a scan with only a few words on it
    /// (a library's stamp, say), has none to search: its text can be
    /// recognized. A page that can't be read is left alone.
    fn has_text(&self, index: usize) -> bool {
        let Ok(runs) = self.0.text(index) else { return true };
        let letters = runs.iter().flat_map(|r| r.text.chars()).any(|c| !c.is_whitespace());
        letters && !self.0.is_scanned(index)
    }
}

/// A rectangle in page points as fractions of the page.
fn fraction(r: &Rect, (w, h): (f32, f32)) -> [f32; 4] {
    [r.x / w, r.y / h, r.width / w, r.height / h]
}

/// The text from the letter nearest `from` to the letter nearest `to` (as
/// fractions of the page), in reading order, and the boxes it covers.
fn selection(
    runs: &[TextRun],
    size: (f32, f32),
    from: (f32, f32),
    to: (f32, f32),
) -> (String, Vec<[f32; 4]>) {
    // Every letter, in reading order: its run and its place in it.
    let letters: Vec<(usize, usize)> =
        runs.iter().enumerate().flat_map(|(r, run)| (0..run.chars.len()).map(move |c| (r, c))).collect();
    if letters.is_empty() {
        return Default::default();
    }
    let nearest = |(fx, fy): (f32, f32)| -> usize {
        let (x, y) = (fx * size.0, fy * size.1);
        let away = |r: &Rect| {
            let dx = (r.x - x).max(x - r.right()).max(0.0);
            let dy = (r.y - y).max(y - r.bottom()).max(0.0);
            // A letter on the same line wins over one just above or below.
            dx * dx + (dy * 4.0) * (dy * 4.0)
        };
        let mut best = (0, f32::MAX);
        for (at, &(r, c)) in letters.iter().enumerate() {
            let d = away(&runs[r].chars[c]);
            if d < best.1 {
                best = (at, d);
            }
        }
        best.0
    };
    let (a, b) = (nearest(from), nearest(to));
    let (first, last) = (a.min(b), a.max(b));
    let mut text = String::new();
    let mut boxes = Vec::new();
    let mut line = None;
    let mut at = first;
    while at <= last {
        let (r, start) = letters[at];
        let run = &runs[r];
        // This run's letters within the selection.
        let end = (start + (last - at) + 1).min(run.chars.len());
        if let Some(line) = line {
            let gap = if run.line != line { '\n' } else { ' ' };
            if !text.ends_with(char::is_whitespace) {
                text.push(gap);
            }
        }
        text.push_str(&run.text[run.byte_offset(start)..run.byte_offset(end)]);
        if let Some(rect) = run.range_rect(start..end) {
            boxes.push(fraction(&rect, size));
        }
        line = Some(run.line);
        at += end - start;
    }
    (text, boxes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, x: f32, y: f32, line: usize) -> TextRun {
        let chars =
            text.chars().enumerate().map(|(i, _)| Rect::new(x + i as f32 * 10.0, y, 10.0, 12.0)).collect();
        let width = text.chars().count() as f32 * 10.0;
        TextRun { text: text.into(), rect: Rect::new(x, y, width, 12.0), chars, font_size: 12.0, line }
    }

    #[test]
    fn selects_across_lines_in_reading_order() {
        let runs = [run("Hello world", 0.0, 0.0, 0), run("second line", 0.0, 20.0, 1)];
        let size = (200.0, 100.0);
        // From the "w" of "world" to the "d" of "second", dragged backwards.
        let (text, boxes) = selection(&runs, size, (55.0 / 200.0, 25.0 / 100.0), (65.0 / 200.0, 5.0 / 100.0));
        assert_eq!(text, "world\nsecond");
        assert_eq!(boxes.len(), 2);
    }

    /// A PDF made of `objects`, numbered from 1; the first is the catalog.
    fn pdf(objects: &[Vec<u8>]) -> Pdf {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").as_bytes());
        }
        let size = objects.len() + 1;
        out.extend(format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        Pdf::from_bytes(out).unwrap()
    }

    fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
        let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        out.extend(data);
        out.extend(b"\nendstream");
        out
    }

    #[test]
    fn pages_without_text_can_be_recognized() {
        let page = |contents: usize| {
            format!("<< /Type /Page /Parent 2 0 R /Contents {contents} 0 R /Resources 11 0 R >>").into_bytes()
        };
        let scan = "q 612 0 0 792 0 0 cm /Im1 Do Q";
        let objects = [
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4 /MediaBox [0 0 612 792] >>".to_vec(),
            page(7),
            page(8),
            page(9),
            page(10),
            // A scan; a scan with a library's stamp; a page of text; nothing.
            stream("", scan.as_bytes()),
            stream("", format!("{scan} BT /F1 9 Tf 20 20 Td (Digitized) Tj ET").as_bytes()),
            stream(
                "",
                b"BT /F1 12 Tf 72 700 Td (Call me Ishmael. Some years ago, never mind how long.) Tj ET",
            ),
            stream("", b""),
            b"<< /XObject << /Im1 12 0 R >> /Font << /F1 13 0 R >> >>".to_vec(),
            stream(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
                &[200, 40, 40, 200],
            ),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        ];
        let pages = PdfPages(pdf(&objects));
        let text = pages.text().unwrap();
        let has: Vec<bool> = (0..4).map(|i| text.has_text(i)).collect();
        assert_eq!(has, [false, false, true, false]);
    }

    #[test]
    fn a_click_picks_one_letter() {
        let runs = [run("abc", 0.0, 0.0, 0)];
        let (text, _) = selection(&runs, (100.0, 100.0), (0.15, 0.05), (0.15, 0.05));
        assert_eq!(text, "b");
    }
}
