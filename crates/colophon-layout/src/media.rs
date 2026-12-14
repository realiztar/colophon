//! Audio and video in a document, and finding narrated text: what the app
//! needs to put its own player over a page (Colophon has no video decoder,
//! and plays audio itself), and to start a book's narration from the text
//! under a finger.
//!
//! `<audio>` and `<video>` are laid out as plain boxes ([`MEDIA_CSS`]): an
//! audio element as a bar the height of a player, a video as a 16:9 frame
//! (or the size the book gives it), their fallback content hidden (its text
//! too: transparent, on one line, clipped). The app
//! draws the player in the box ([`Chapter::media_on_page`]).

use blitz_dom::NodeId;

use crate::chapter::Chapter;
use crate::selection::PageRect;

/// The style of media elements, after the reader's: a box for each, which
/// the app covers with its player. Every `<audio>` shows, with `controls`
/// or not: the book's scripts, which would drive one without, do not run.
pub const MEDIA_CSS: &str = "
audio { display: block !important; box-sizing: border-box; width: 100%; max-width: 32em;
        height: 3.25em !important; margin: 0.8em auto; border-radius: 1.625em;
        background-color: rgba(128, 128, 128, 0.16); }
video { display: block !important; box-sizing: border-box; width: 100%; height: auto;
        aspect-ratio: 16 / 9; margin: 0.8em auto; background-color: rgba(128, 128, 128, 0.2); }
audio, video { overflow: hidden; color: transparent; text-indent: 0; white-space: nowrap; }
audio > *, video > * { display: none !important; }
";

/// Audio or video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Audio,
    Video,
}

/// An `<audio>` or `<video>` element on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaBox {
    pub kind: MediaKind,
    /// Its `id`, if it has one.
    pub id: Option<String>,
    /// Where it shows on the page: CSS px from the page's top left corner,
    /// margins included; only the part on the page.
    pub rect: PageRect,
    /// The file, as the book writes it (relative to the document): its
    /// `src`, or its first `<source>`'s.
    pub src: Option<String>,
    /// A video's picture to show before it plays, as the book writes it.
    pub poster: Option<String>,
    /// Its `title` or `aria-label`.
    pub title: Option<String>,
}

impl Chapter {
    /// The audio and video elements on page `index`, in the order of the
    /// document.
    pub fn media_on_page(&self, index: usize) -> Vec<MediaBox> {
        let Some(page) = self.pages.get(index) else { return Vec::new() };
        let s = &self.settings;
        let mut found: Vec<(f32, MediaBox)> = Vec::new();
        for (&node_id, &atom) in &self.box_atoms {
            let atom = self.atoms[atom];
            if atom.bottom <= page.top || atom.top >= page.bottom {
                continue;
            }
            let Some(node) = self.doc.get_node(node_id) else { continue };
            let Some(element) = node.element_data() else { continue };
            let kind = match &*element.name.local {
                "audio" => MediaKind::Audio,
                "video" => MediaKind::Video,
                _ => continue,
            };
            let attr = |name: &str| {
                element
                    .attrs
                    .iter()
                    .find(|a| &*a.name.local == name)
                    .map(|a| a.value.trim().to_string())
                    .filter(|v| !v.is_empty())
            };
            let src = attr("src").or_else(|| first_source(self, node_id));
            let position = node.absolute_position(0.0, 0.0);
            let size = node.final_layout().size;
            let top = position.y.max(page.top);
            let bottom = (position.y + size.height).min(page.bottom);
            let rect = PageRect {
                x: position.x + s.margin_left,
                y: top - page.top + s.margin_top,
                width: size.width,
                height: (bottom - top).max(0.0),
            };
            found.push((
                atom.top,
                MediaBox {
                    kind,
                    id: attr("id"),
                    rect,
                    src,
                    poster: (kind == MediaKind::Video).then(|| attr("poster")).flatten(),
                    title: attr("title").or_else(|| attr("aria-label")),
                },
            ));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|(_, media)| media).collect()
    }

    /// The `id` of the innermost element under a point of page `index`
    /// (CSS px from the page's corner, margins included) that `wanted`
    /// accepts: the narrated sentence or paragraph a finger is on. `None`
    /// off the text.
    pub fn id_at(&self, index: usize, x: f32, y: f32, wanted: &dyn Fn(&str) -> bool) -> Option<String> {
        let page = self.pages.get(index)?;
        let s = &self.settings;
        let (x, y) = (x - s.margin_left, page.top + (y - s.margin_top));
        if y < page.top || y >= page.bottom || x < 0.0 || x > s.page_width {
            return None;
        }
        let hit = self.doc.hit(x, y)?;
        let mut node = Some(hit.node_id);
        while let Some(id) = node {
            let current = self.doc.get_node(id)?;
            if let Some(value) = current.element_data().and_then(|e| e.attr(blitz_dom::local_name!("id")))
                && wanted(value)
            {
                return Some(value.to_string());
            }
            node = current.parent;
        }
        None
    }
}

/// The `src` of the first `<source>` inside a media element.
fn first_source(chapter: &Chapter, media: NodeId) -> Option<String> {
    let node = chapter.doc.get_node(media)?;
    node.children.iter().find_map(|&child| {
        let element = chapter.doc.get_node(child)?.element_data()?;
        if &*element.name.local != "source" {
            return None;
        }
        element.attr(blitz_dom::local_name!("src")).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use crate::selection::tests::book_of;
    use crate::{Chapter, Settings};

    use super::*;

    #[test]
    fn media_elements_get_boxes_to_cover() {
        let book = book_of(
            r#"<p>Before the song.</p>
<audio controls="controls" src="audio/song.ogg" title="A song">Your reader cannot play audio.</audio>
<p>Between.</p>
<video poster="images/frame.png" id="v1"><source src="video/clip.mp4" type="video/mp4"/>No video here.</video>
<p>After.</p>"#,
        );
        let settings = Settings { hyphenate: false, ..Settings::default() };
        let chapter = Chapter::layout(&book, 0, &settings, &crate::font_context()).expect("layout");
        let media = chapter.media_on_page(0);
        assert_eq!(media.len(), 2, "{media:?}");
        let (audio, video) = (&media[0], &media[1]);
        assert_eq!(audio.kind, MediaKind::Audio);
        assert_eq!(audio.src.as_deref(), Some("audio/song.ogg"));
        assert_eq!(audio.title.as_deref(), Some("A song"));
        let em = settings.font_size;
        assert!((audio.rect.height - 3.25 * em).abs() < 1.0, "{:?}", audio.rect);
        assert!(audio.rect.width > 10.0 * em);
        assert_eq!(video.kind, MediaKind::Video);
        assert_eq!(video.id.as_deref(), Some("v1"));
        assert_eq!(video.src.as_deref(), Some("video/clip.mp4"));
        assert_eq!(video.poster.as_deref(), Some("images/frame.png"));
        // 16:9, as wide as the text.
        let ratio = video.rect.width / video.rect.height;
        assert!((ratio - 16.0 / 9.0).abs() < 0.05, "{:?}", video.rect);
        assert!(video.rect.y > audio.rect.y + audio.rect.height);
        // The fallback text is not laid out.
        let text = chapter.page_text(0);
        assert!(!text.contains("cannot play") && !text.contains("No video"), "{text}");
    }

    #[test]
    fn finds_the_narrated_element_under_a_point() {
        let book = book_of(
            r#"<p id="p1"><span id="s1">Call me Ishmael.</span> <span id="s2">Some years ago, never mind how long precisely.</span></p>"#,
        );
        let settings = Settings { hyphenate: false, justify: false, ..Settings::default() };
        let chapter = Chapter::layout(&book, 0, &settings, &crate::font_context()).expect("layout");
        let s = &chapter.settings;
        // The middle of the first line, below the paragraph's margin.
        let (start, end) = chapter.word_at(0, s.margin_left, s.margin_top).expect("a word");
        let rect = chapter.range_rects(0, start, end)[0];
        let line = rect.y + rect.height / 2.0;
        let wanted = |id: &str| id.starts_with('s');
        assert_eq!(chapter.id_at(0, s.margin_left + 4.0, line, &wanted).as_deref(), Some("s1"));
        // The paragraph, when only it is wanted.
        assert_eq!(chapter.id_at(0, s.margin_left + 4.0, line, &|id| id == "p1").as_deref(), Some("p1"));
        // Far below the text: nothing.
        assert_eq!(chapter.id_at(0, s.margin_left + 4.0, s.margin_top + s.page_height - 2.0, &wanted), None);
    }
}
