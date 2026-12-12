//! The app's own screens: HTML pages laid out and painted by Blitz, the same
//! engine as the books. A view is painted once, whole; scrolling just shows
//! another part of it.

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{DocumentConfig, FontContext, local_name};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};

pub struct View {
    doc: HtmlDocument,
    scale: f32,
    width: u32,
    /// Height of the whole page in device pixels (at least the screen's).
    height: u32,
    /// The whole page, RGBA.
    pixels: Vec<u8>,
}

impl View {
    /// Lays out and paints `html` at `width` device pixels, at least
    /// `min_height` tall (taller if its content is).
    pub fn new(html: &str, width: u32, min_height: u32, scale: f32, fonts: &FontContext) -> Self {
        let viewport = |height| Viewport::new(width, height, scale, ColorScheme::Light);
        let config = DocumentConfig {
            viewport: Some(viewport(min_height)),
            font_ctx: Some(fonts.clone()),
            ..Default::default()
        };
        let mut doc = HtmlDocument::from_html(html, config);
        doc.resolve_at_frame_time();
        let content = (doc.root_element().final_layout().size.height * scale).ceil() as u32;
        let height = content.max(min_height).max(1);
        if height > min_height {
            doc.set_viewport(viewport(height));
            doc.resolve_at_frame_time();
        }
        let mut renderer = VelloCpuImageRenderer::new(width, height);
        let mut pixels = Vec::new();
        renderer.render_to_vec(
            |scene| blitz_paint::paint_scene(scene, &mut doc, f64::from(scale), width, height, 0, 0),
            &mut pixels,
        );
        Self { doc, scale, width, height, pixels }
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The `id` of the element at device pixel (`x`, `y`) of the page, or of
    /// its nearest ancestor that has one: the button pressed.
    pub fn action_at(&self, x: f32, y: f32) -> Option<String> {
        let mut id = self.doc.element_from_point(x / self.scale, y / self.scale)?;
        loop {
            let node = self.doc.get_node(id)?;
            if let Some(action) = node.attr(local_name!("id")) {
                return Some(action.to_string());
            }
            id = node.parent?;
        }
    }

    /// Copies `rows` rows of the page, from row `from`, into `frame` (as wide
    /// as the view) at row `to`.
    pub fn blit(&self, frame: &mut [u8], from: u32, to: u32, rows: u32) {
        let stride = self.width as usize * 4;
        let rows = rows.min(self.height.saturating_sub(from)) as usize;
        let source = &self.pixels[from as usize * stride..][..rows * stride];
        if let Some(target) = frame.get_mut(to as usize * stride..).and_then(|f| f.get_mut(..rows * stride)) {
            target.copy_from_slice(source);
        }
    }
}

/// Escapes text for HTML.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Shared style of the app's screens: Material 3 colors, system sans-serif.
pub const STYLE: &str = r#"
html { background: #fdfbff; }
body { margin: 0; padding: 16px; font-family: sans-serif; font-size: 14px; line-height: 1.35;
       color: #1b1b1f; background: #fdfbff; }
h1 { font-size: 20px; margin: 4px 0 2px; font-weight: 600; }
.sub { color: #45464f; margin: 0 0 12px; font-size: 13px; }
.card { background: #eff0f8; border-radius: 12px; padding: 10px 12px; margin: 10px 0; }
.card h2 { font-size: 15px; margin: 0 0 6px; font-weight: 600; }
.row { display: flex; justify-content: space-between; gap: 12px; padding: 2px 0; }
.row span:last-child { text-align: right; font-weight: 600; }
.note { color: #45464f; font-size: 12px; margin-top: 4px; }
.ok { color: #1e6b2e; } .bad { color: #b3261e; }
.buttons { display: flex; gap: 8px; margin: 14px 0 6px; }
.button { flex: 1; text-align: center; padding: 12px 8px; border-radius: 20px;
          background: #3f5f90; color: #ffffff; font-weight: 600; }
.button.tonal { background: #d6e3ff; color: #0f1c2e; }
.book { display: flex; justify-content: space-between; align-items: center; padding: 8px 0;
        border-top: 1px solid #c5c6d0; }
.book .button { flex: 0 0 auto; padding: 8px 16px; }
"#;
