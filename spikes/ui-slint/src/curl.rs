//! Experiment D in the reader: pages that turn with a curl. The `books3d`
//! spike draws the turn with the device Slint renders with, from the
//! page leaving and the page arriving, into a texture the reader shows
//! over the page while it turns; desktop only, as the 3D books.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use colophon_spike_books3d::curl::{PageCurl, Turn};
use colophon_spike_books3d::wgpu;
use slint::{ComponentHandle, Rgba8Pixel, SharedPixelBuffer};

use crate::ui::{App, Theme};

/// The page-turn setting that curls: after a slide (0) and none (1).
pub const PAGE_TURN_CURL: i32 = 2;

/// How long a page takes to turn.
const DURATION: Duration = Duration::from_millis(650);

thread_local! {
    static CURL: RefCell<Curl> = RefCell::new(Curl::default());
}

struct Gpu {
    device: wgpu::Device,
    curl: PageCurl,
    /// Drawn in turns: one is on screen while the other is drawn.
    textures: [Option<wgpu::Texture>; 2],
    next: usize,
}

#[derive(Default)]
struct Curl {
    gpu: Option<Gpu>,
    /// The page on screen: the one that leaves at the next turn.
    shown: Option<SharedPixelBuffer<Rgba8Pixel>>,
    turn: Option<Running>,
}

#[derive(Clone, Copy, Debug)]
struct Running {
    started: Instant,
    forward: bool,
}

/// Slint lent its device: pages can curl.
pub fn setup(device: wgpu::Device, queue: wgpu::Queue) {
    let curl = PageCurl::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
    CURL.with(|c| c.borrow_mut().gpu = Some(Gpu { device, curl, textures: [None, None], next: 0 }));
}

/// The window's renderer is going away, and the device with it.
pub fn teardown() {
    CURL.with(|c| c.borrow_mut().gpu = None);
}

/// Whether pages can curl: Slint lent a wgpu device.
pub fn available() -> bool {
    CURL.with(|c| c.borrow().gpu.is_some())
}

/// A new page is on screen. Starts a curl when the reader turned to it,
/// the setting asks for one and the old page is there to leave; the
/// reader shows the old page meanwhile, so no frame shows the new one
/// early. Returns whether it started.
pub fn page_arrived(app: &App, page: &SharedPixelBuffer<Rgba8Pixel>, forward: Option<bool>) -> bool {
    let wanted = forward.is_some()
        && app.get_page_turn() == PAGE_TURN_CURL
        && !app.get_reader_spread()
        // The curl lifts the right edge: a right-to-left book slides instead.
        && !app.get_reader_rtl()
        && !app.global::<Theme>().get_reduce_motion();
    let started = CURL.with(|c| {
        let mut c = c.borrow_mut();
        let leaving = c.shown.replace(page.clone());
        let (Some(forward), Some(leaving), Some(gpu)) = (forward, leaving, c.gpu.as_mut()) else {
            return false;
        };
        // A new layout (a resized window, another font size) has pages of
        // another size: those just show.
        if !wanted || leaving.width() != page.width() || leaving.height() != page.height() {
            return false;
        }
        gpu.curl.set_pages(leaving.as_bytes(), page.as_bytes(), page.width(), page.height());
        c.turn = Some(Running { started: Instant::now(), forward });
        true
    });
    if started {
        app.set_reader_curl(app.get_page());
        app.set_reader_curling(true);
        app.window().request_redraw();
    } else {
        stop(app);
    }
    started
}

/// The reader closed: the next book starts with no page shown, and the
/// pages' textures go.
pub fn reader_closed(app: &App) {
    CURL.with(|c| {
        let mut c = c.borrow_mut();
        c.shown = None;
        c.turn = None;
        if let Some(gpu) = &mut c.gpu {
            gpu.curl.release();
            gpu.textures = [None, None];
        }
    });
    app.set_reader_curling(false);
    app.set_reader_curl(slint::Image::default());
}

fn stop(app: &App) {
    CURL.with(|c| c.borrow_mut().turn = None);
    if app.get_reader_curling() {
        app.set_reader_curling(false);
        app.set_reader_curl(slint::Image::default());
    }
}

/// Called before Slint draws each frame: draws the turn while it runs.
pub fn before_rendering(app: &App) {
    let Some(running) = CURL.with(|c| c.borrow().turn) else { return };
    let progress = running.started.elapsed().as_secs_f32() / DURATION.as_secs_f32();
    if progress >= 1.0 {
        stop(app);
        return;
    }
    let paper = app.get_paper();
    let paper = [paper.red(), paper.green(), paper.blue()].map(|c| f32::from(c) / 255.0);
    let turn =
        Turn { progress, forward: running.forward, paper: [paper[0], paper[1], paper[2], 1.0], shadow: 0.45 };
    let image = CURL.with(|c| {
        let mut c = c.borrow_mut();
        let gpu = c.gpu.as_mut()?;
        let [width, height] = gpu.curl.page_size()?;
        let slot = gpu.next;
        let texture = match &gpu.textures[slot] {
            Some(t) if t.width() == width && t.height() == height => t.clone(),
            _ => {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("page turn"),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                gpu.textures[slot] = Some(t.clone());
                t
            }
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        gpu.curl.render(&view, width, height, &turn);
        gpu.next = 1 - slot;
        slint::Image::try_from(texture).map_err(|e| log::error!("page curl: {e}")).ok()
    });
    match image {
        Some(image) => {
            app.set_reader_curl(image);
            app.window().request_redraw();
        }
        None => stop(app),
    }
}
