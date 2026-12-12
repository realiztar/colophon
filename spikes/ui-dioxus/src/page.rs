//! A page of the reader in the app's DOM: a custom Blitz widget that draws
//! the page image the engine of experiment A painted, with no encoding in
//! between (an `<img>` would need PNG bytes).

use std::rc::Rc;

use anyrender::{PaintScene, RenderContext, Scene};
use blitz_dom::Widget;
use blitz_dom::node::ComputedStyles;
use peniko::kurbo::Affine;
use peniko::{Blob, ImageAlphaType, ImageBrush, ImageData, ImageFormat, ImageQuality};

/// A painted page, shared by the signal that holds it and its widget.
#[derive(Debug, Clone)]
pub struct PageImage(pub Rc<ImageData>);

impl PageImage {
    pub fn new(page: colophon_spike_ui::pages::PageImage) -> Self {
        Self(Rc::new(ImageData {
            data: Blob::from(page.rgba),
            format: ImageFormat::Rgba8,
            // Opaque: premultiplied or not, the same bytes.
            alpha_type: ImageAlphaType::AlphaPremultiplied,
            width: page.width,
            height: page.height,
        }))
    }
}

impl PartialEq for PageImage {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

pub struct PageWidget {
    image: PageImage,
}

impl PageWidget {
    pub fn new(image: PageImage) -> Self {
        Self { image }
    }
}

impl Widget for PageWidget {
    fn paint(
        &mut self,
        _render_ctx: &mut dyn RenderContext,
        _styles: &ComputedStyles,
        width: u32,
        height: u32,
        _scale: f64,
    ) -> Scene {
        let mut scene = Scene::new();
        let image = &*self.image.0;
        if image.width == 0 || image.height == 0 {
            return scene;
        }
        // The page was painted for this area: the scale is 1 unless the area
        // changed since, until the new page arrives.
        let transform = Affine::scale_non_uniform(
            f64::from(width) / f64::from(image.width),
            f64::from(height) / f64::from(image.height),
        );
        let brush = ImageBrush::new(image.clone()).with_quality(ImageQuality::Medium);
        scene.draw_image(brush.as_ref(), transform);
        scene
    }
}
