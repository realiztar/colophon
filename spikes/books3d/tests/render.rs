//! Draws books on whatever GPU there is (a software one on a server: Mesa's
//! lavapipe, WARP) and checks pixels. Without any GPU the tests say so and
//! pass: CI runs them on lavapipe (Vulkan) on Linux and on WARP (Direct3D
//! 12) on Windows.

use colophon_spike_books3d::offscreen::Gpu;
use colophon_spike_books3d::{Book, Renderer, Scene, wgpu};

const W: u32 = 200;
const H: u32 = 260;

/// A cover in two colours: its left tenth `edge` (where the spine takes its
/// colour), the rest `face`.
fn cover(edge: [u8; 3], face: [u8; 3]) -> Vec<u8> {
    (0..64 * 96)
        .flat_map(|i| {
            let [r, g, b] = if i % 64 < 6 { edge } else { face };
            [r, g, b, 255]
        })
        .collect()
}

struct Shot {
    pixels: Vec<u8>,
}

impl Shot {
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * W + x) * 4) as usize;
        self.pixels[i..i + 4].try_into().expect("four bytes")
    }
}

/// One GPU device at a time. Mesa's software Vulkan on CI sometimes crashes
/// when tests create and drop devices on several threads at once.
static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn draw(books: &[Book], scene: &Scene, samples: u32) -> Option<Shot> {
    // Declared first so it is dropped last, after the device.
    let _one_at_a_time = GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter: skipped");
        return None;
    };
    // Which GPU drew them, once: CI looks for this line.
    static NAMED: std::sync::Once = std::sync::Once::new();
    NAMED.call_once(|| {
        let info = &gpu.adapter;
        eprintln!("adapter: {} · {:?} ({:?})", info.name, info.backend, info.device_type);
    });
    let mut renderer =
        Renderer::new(&gpu.device, &gpu.queue, wgpu::TextureFormat::Rgba8Unorm, samples, [64, 96], 2);
    renderer.set_cover(0, &cover([200, 20, 20], [20, 40, 200]), 64, 96);
    let target = gpu.target(W, H);
    let view = target.create_view(&Default::default());
    let drawn = renderer.render(&view, W, H, books, scene);
    assert_eq!(drawn.books + drawn.culled, books.len());
    Some(Shot { pixels: gpu.read(&target) })
}

fn book() -> Book {
    Book { center: [100.0, 130.0], size: [120.0, 180.0, 30.0], ..Default::default() }
}

fn near(a: [u8; 4], b: [u8; 4], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= tolerance)
}

#[test]
fn a_book_at_rest_shows_its_cover_as_it_is() {
    let no_shadow = Scene { shadow: 0.0, ..Default::default() };
    let Some(shot) = draw(&[book()], &no_shadow, 4) else { return };
    // Mid-cover: the face colour, unchanged by the light but for a faint
    // sheen.
    let middle = shot.at(100, 130);
    assert!(near(middle, [20, 40, 200, 255], 6), "middle of the cover: {middle:?}");
    // Outside the book: nothing.
    assert_eq!(shot.at(5, 5), [0, 0, 0, 0]);
    assert_eq!(shot.at(195, 255), [0, 0, 0, 0]);
}

#[test]
fn a_book_turned_toward_its_spine_shows_the_spine() {
    let no_shadow = Scene { shadow: 0.0, ..Default::default() };
    let turned = Book { yaw: 0.7, ..book() };
    let Some(shot) = draw(&[turned], &no_shadow, 1) else { return };
    // The leftmost pixel drawn on the middle row is the spine: the cover's
    // red edge, in shade.
    let first = (0..W).map(|x| shot.at(x, 130)).find(|p| p[3] == 255).expect("the book is drawn");
    assert!(first[0] > 60 && first[0] > 2 * first[2], "spine: {first:?}");
}

#[test]
fn a_book_turned_the_other_way_shows_its_pages() {
    let no_shadow = Scene { shadow: 0.0, ..Default::default() };
    let turned = Book { yaw: -0.7, ..book() };
    let Some(shot) = draw(&[turned], &no_shadow, 1) else { return };
    // Paper among the rightmost pixels of the middle row: the fore-edge.
    let right: Vec<[u8; 4]> =
        (0..W).rev().map(|x| shot.at(x, 130)).filter(|p| p[3] == 255).take(12).collect();
    assert!(right.iter().any(|p| p[0] > 150 && p[1] > 150 && p[2] > 130), "fore-edge: {right:?}");
}

#[test]
fn an_open_book_shows_its_first_page() {
    let no_shadow = Scene { shadow: 0.0, ..Default::default() };
    // Flat open: the cover lies left of the spine, out of the way.
    let open = Book { open: 3.1, center: [150.0, 130.0], size: [90.0, 140.0, 20.0], ..Default::default() };
    let Some(shot) = draw(&[open], &no_shadow, 1) else { return };
    let page = shot.at(150, 130);
    assert!(page[0] > 220 && page[1] > 220 && page[2] > 200, "first page: {page:?}");
    // The open cover's inside, left of the spine.
    let inside = shot.at(60, 130);
    assert!(inside[3] == 255 && inside[0] > 150, "inside of the cover: {inside:?}");
}

#[test]
fn a_book_casts_a_shadow_away_from_the_light() {
    let lifted = Book { lift: 30.0, ..book() };
    let Some(shot) = draw(&[lifted], &Scene::default(), 4) else { return };
    // The light comes from the top left: the shadow falls below right.
    let below_right = shot.at(170, 235);
    let above_left = shot.at(30, 25);
    assert!(below_right[3] > 20, "below right: {below_right:?}");
    assert!(above_left[3] < below_right[3], "above left {above_left:?}, below right {below_right:?}");
    // A shadow is black, premultiplied.
    assert_eq!(below_right[..3], [0, 0, 0]);
}
