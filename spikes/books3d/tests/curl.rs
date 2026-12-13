//! Turns a red page to a blue one with the curl, on whatever GPU there is,
//! and checks pixels. Without any GPU the tests say so and pass, as the
//! books' do.

use colophon_spike_books3d::curl::{Fold, PageCurl, Turn};
use colophon_spike_books3d::offscreen::Gpu;
use colophon_spike_books3d::wgpu;

const W: u32 = 200;
const H: u32 = 300;
const LEAVING: [u8; 4] = [200, 60, 60, 255];
const ARRIVING: [u8; 4] = [60, 60, 200, 255];
const PAPER: [f32; 4] = [0.94, 0.925, 0.88, 1.0];

fn solid(color: [u8; 4]) -> Vec<u8> {
    color.repeat((W * H) as usize)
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

fn turn(progress: f32, forward: bool) -> Option<Shot> {
    // Declared first so it is dropped last, after the device.
    let _one_at_a_time = GPU_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter: skipped");
        return None;
    };
    let mut curl = PageCurl::new(&gpu.device, &gpu.queue, wgpu::TextureFormat::Rgba8Unorm);
    assert_eq!(curl.memory(), 0);
    curl.set_pages(&solid(LEAVING), &solid(ARRIVING), W, H);
    assert_eq!(curl.page_size(), Some([W, H]));
    assert_eq!(curl.memory(), u64::from(2 * 4 * W * H));
    let target = gpu.target(W, H);
    let view = target.create_view(&Default::default());
    curl.render(&view, W, H, &Turn { progress, forward, paper: PAPER, shadow: 0.5 });
    Some(Shot { pixels: gpu.read(&target) })
}

fn near(a: [u8; 4], b: [u8; 4], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= tolerance)
}

/// Points spread over the whole page.
fn grid() -> impl Iterator<Item = (u32, u32)> {
    (0..10).flat_map(|i| (0..10).map(move |j| (i * (W - 1) / 9, j * (H - 1) / 9)))
}

#[test]
fn a_turn_starts_on_the_leaving_page() {
    let Some(shot) = turn(0.0, true) else { return };
    for (x, y) in grid() {
        assert!(near(shot.at(x, y), LEAVING, 2), "({x}, {y}): {:?}", shot.at(x, y));
    }
}

#[test]
fn a_turn_ends_on_the_arriving_page() {
    for forward in [true, false] {
        let Some(shot) = turn(1.0, forward) else { return };
        for (x, y) in grid() {
            assert!(near(shot.at(x, y), ARRIVING, 2), "forward {forward}, ({x}, {y}): {:?}", shot.at(x, y));
        }
    }
}

#[test]
fn halfway_the_page_rolls_over_toward_the_left() {
    let Some(shot) = turn(0.5, true) else { return };
    let y = H / 2;
    // Still flat on the left; gone on the right.
    assert!(near(shot.at(1, y), LEAVING, 2), "left: {:?}", shot.at(1, y));
    assert!(near(shot.at(W - 2, y), ARRIVING, 6), "right: {:?}", shot.at(W - 2, y));
    // In between, its back: mostly paper, a little of its print.
    let back = (0..W).map(|x| shot.at(x, y)).find(|p| p[0] > 200 && p[1] > 180 && p[2] > 170);
    assert!(back.is_some(), "no back of the page on row {y}");
}

#[test]
fn a_turn_back_brings_the_page_in_from_the_left() {
    let Some(shot) = turn(0.5, false) else { return };
    let y = H / 2;
    assert!(near(shot.at(1, y), ARRIVING, 2), "left: {:?}", shot.at(1, y));
    assert!(near(shot.at(W - 2, y), LEAVING, 6), "right: {:?}", shot.at(W - 2, y));
}

#[test]
fn the_curl_shades_the_page_below_it() {
    let Some(shot) = turn(0.5, true) else { return };
    let fold = Fold::at(0.5, [W as f32, H as f32]);
    let y = H / 2;
    // Just past the roll, and far from it.
    let x = (0..W)
        .find(|&x| fold.past([x as f32 + 0.5, y as f32 + 0.5]) > fold.radius + 2.0)
        .expect("past the roll");
    let (near_roll, far) = (shot.at(x, y), shot.at(W - 2, y));
    assert!(near_roll[2] + 20 < far[2], "near the roll {near_roll:?}, far {far:?}");
    // A shadow darkens; it does not tint.
    assert!(near_roll[2] > near_roll[0], "{near_roll:?}");
}
