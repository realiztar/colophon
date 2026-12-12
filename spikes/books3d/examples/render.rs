//! Draws a few scenes of books into PNG files, to look at, and times a
//! grid of many; then pages turning with a curl, timed too:
//! `cargo run -p colophon-spike-books3d --example render -- OUT_DIR`.
//!
//! The covers are made up here: blocks of colour with a band and a mark in
//! the top left corner, so a turned or mirrored cover shows. So are the
//! pages: lines of grey "text" on paper.

use std::time::Instant;

use colophon_spike_books3d::curl::{PageCurl, Turn};
use colophon_spike_books3d::offscreen::Gpu;
use colophon_spike_books3d::{Book, Renderer, Scene};

const COLORS: [[u8; 3]; 8] = [
    [178, 34, 52],
    [28, 76, 132],
    [36, 110, 72],
    [222, 160, 40],
    [92, 44, 120],
    [20, 20, 24],
    [232, 226, 210],
    [196, 90, 48],
];

/// A cover: its colour, a lighter band for the title and a dark square at
/// the top left.
fn cover(n: usize, width: u32, height: u32) -> Vec<u8> {
    let [r, g, b] = COLORS[n % COLORS.len()];
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32 / width as f32, y as f32 / height as f32);
            let band = (0.18..0.36).contains(&fy) && (0.1..0.9).contains(&fx);
            let mark = fx < 0.16 && fy < 0.11;
            let rule = (0.62..0.635).contains(&fy) && (0.2..0.8).contains(&fx);
            let (r, g, b) = if mark {
                (16, 16, 16)
            } else if band || rule {
                (r / 3 + 160, g / 3 + 160, b / 3 + 160)
            } else {
                (r, g, b)
            };
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
    }
    pixels
}

fn save(gpu: &Gpu, texture: &colophon_spike_books3d::wgpu::Texture, path: &std::path::Path) {
    let pixels = gpu.read(texture);
    image::save_buffer(path, &pixels, texture.width(), texture.height(), image::ExtendedColorType::Rgba8)
        .expect("PNG written");
    println!("{}", path.display());
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "out/books3d".into()));
    std::fs::create_dir_all(&out).expect("output folder");
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter");
        std::process::exit(1);
    };
    println!("adapter: {} ({:?}, {:?})", gpu.adapter.name, gpu.adapter.device_type, gpu.adapter.backend);
    let format = colophon_spike_books3d::wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = Renderer::new(&gpu.device, &gpu.queue, format, 4, [256, 384], 8);
    for n in 0..8 {
        renderer.set_cover(n as u32, &cover(n, 240, 360), 240, 360);
    }
    // A page-coloured background, as the library's.
    let scene = Scene { clear: [0.96, 0.95, 0.93, 1.0], ..Default::default() };
    let book = |x: f32, y: f32, cover: u32| Book {
        center: [x, y],
        size: [160.0, 240.0, 34.0],
        cover,
        ..Default::default()
    };

    let (width, height) = (900, 340);
    let target = gpu.target(width, height);
    let view = target.create_view(&Default::default());
    let scenes: [(&str, Vec<Book>); 4] = [
        ("01-rest", vec![book(150.0, 170.0, 0), book(450.0, 170.0, 1), book(750.0, 170.0, 2)]),
        (
            "02-turned",
            vec![
                Book { yaw: 0.5, ..book(150.0, 170.0, 0) },
                Book { yaw: -0.5, ..book(450.0, 170.0, 1) },
                Book { pitch: 0.35, yaw: 0.2, lift: 30.0, ..book(750.0, 170.0, 2) },
            ],
        ),
        (
            "03-opening",
            vec![
                Book { open: 0.5, yaw: 0.25, ..book(150.0, 170.0, 3) },
                Book { open: 1.5, yaw: 0.25, ..book(450.0, 170.0, 4) },
                Book { open: 2.7, yaw: 0.1, ..book(750.0, 170.0, 5) },
            ],
        ),
        (
            "04-lifted",
            vec![
                Book { lift: 0.0, ..book(150.0, 170.0, 6) },
                Book { lift: 40.0, ..book(450.0, 170.0, 7) },
                Book { lift: 120.0, yaw: -0.15, pitch: 0.1, ..book(750.0, 170.0, 0) },
            ],
        ),
    ];
    for (name, books) in &scenes {
        renderer.render(&view, width, height, books, &scene);
        save(&gpu, &target, &out.join(format!("{name}.png")));
    }

    // Grids of 12, 30 and 100 books, every one turned a little, as when the
    // phone tilts: the time to draw a frame and read it back.
    let (width, height) = (1280, 960);
    let target = gpu.target(width, height);
    let view = target.create_view(&Default::default());
    for count in [12usize, 30, 100] {
        let columns = (count as f32 * 4.0 / 3.0).sqrt().ceil() as usize;
        let rows = count.div_ceil(columns);
        let cell_w = width as f32 / columns as f32;
        let cell_h = height as f32 / rows as f32;
        let w = (cell_w * 0.62).min(cell_h * 0.62 / 1.5);
        let books: Vec<Book> = (0..count)
            .map(|i| {
                let (c, r) = (i % columns, i / columns);
                Book {
                    center: [cell_w * (c as f32 + 0.5), cell_h * (r as f32 + 0.5)],
                    size: [w, w * 1.5, w * 0.2],
                    yaw: 0.25 * ((i as f32) * 0.7).sin(),
                    pitch: 0.15 * ((i as f32) * 1.3).cos(),
                    cover: (i % 8) as u32,
                    ..Default::default()
                }
            })
            .collect();
        renderer.render(&view, width, height, &books, &scene);
        gpu.wait();
        let frames = 20;
        let started = Instant::now();
        for _ in 0..frames {
            renderer.render(&view, width, height, &books, &scene);
        }
        gpu.wait();
        let per_frame = started.elapsed() / frames;
        println!("{count} books: {per_frame:?} a frame, {} MB on the GPU", renderer.memory() / (1024 * 1024));
        save(&gpu, &target, &out.join(format!("05-grid-{count}.png")));
    }

    curls(&gpu, &out);
}

const PAPER: [u8; 3] = [246, 241, 230];

/// A page of `width` × `height`: a title block on the first, lines of
/// "text" of uneven length, and the page's number as dots at the foot.
fn page(number: usize, width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as f32, height as f32);
    let margin = 0.1 * w;
    let line = 0.032 * h;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32, y as f32);
            let mut ink = false;
            let mut accent = false;
            if number == 1 && (0.1 * h..0.16 * h).contains(&fy) && (margin..w * 0.7).contains(&fx) {
                accent = true;
            }
            let top = if number == 1 { 0.22 * h } else { 0.08 * h };
            if fy > top && fy < 0.88 * h && fx > margin && fx < w - margin {
                let row = ((fy - top) / line) as usize;
                let within = (fy - top) % line;
                // Each line ends somewhere of its own; a paragraph's last
                // one, short.
                let seed = (row * 7 + number * 13) % 11;
                let end = if seed == 0 { 0.45 } else { 0.86 + 0.012 * seed as f32 };
                ink = within > 0.3 * line && within < 0.72 * line && fx < margin + (w - 2.0 * margin) * end;
            }
            let dots = (0..number.min(5)).any(|i| {
                let cx = w * 0.5 + (i as f32 - (number.min(5) as f32 - 1.0) / 2.0) * 0.03 * w;
                (fx - cx).hypot(fy - 0.94 * h) < 0.008 * w
            });
            let [r, g, b] = if accent {
                [150, 40, 50]
            } else if ink || dots {
                [70, 66, 60]
            } else {
                PAPER
            };
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
    }
    pixels
}

/// Pages turning with a curl: frames of a forward turn and of one back,
/// side by side in one picture; then the time a frame takes at a phone's
/// page and a desktop's.
fn curls(gpu: &Gpu, out: &std::path::Path) {
    let format = colophon_spike_books3d::wgpu::TextureFormat::Rgba8Unorm;
    let mut curl = PageCurl::new(&gpu.device, &gpu.queue, format);
    let paper = PAPER.map(|c| f32::from(c) / 255.0);
    let paper = [paper[0], paper[1], paper[2], 1.0];
    let (width, height) = (300, 450);
    curl.set_pages(&page(1, width, height), &page(2, width, height), width, height);
    let target = gpu.target(width, height);
    let view = target.create_view(&Default::default());
    let frames: [(f32, bool); 6] =
        [(0.12, true), (0.3, true), (0.5, true), (0.7, true), (0.9, true), (0.5, false)];
    let gap = 12;
    let strip_width = frames.len() as u32 * (width + gap) - gap;
    let mut strip = image::RgbaImage::from_pixel(strip_width, height, image::Rgba([40, 40, 44, 255]));
    for (i, &(progress, forward)) in frames.iter().enumerate() {
        curl.render(&view, width, height, &Turn { progress, forward, paper, shadow: 0.45 });
        let pixels = gpu.read(&target);
        let frame = image::RgbaImage::from_raw(width, height, pixels).expect("a frame");
        image::imageops::replace(&mut strip, &frame, i64::from(i as u32 * (width + gap)), 0);
    }
    let path = out.join("06-page-curl.png");
    strip.save(&path).expect("PNG written");
    println!("{}", path.display());

    for (name, width, height) in [("phone", 1080, 2100), ("desktop", 900, 1200)] {
        curl.set_pages(&page(3, width, height), &page(4, width, height), width, height);
        let target = gpu.target(width, height);
        let view = target.create_view(&Default::default());
        let turn = |progress| Turn { progress, forward: true, paper, shadow: 0.45 };
        curl.render(&view, width, height, &turn(0.0));
        gpu.wait();
        let frames = 20;
        let started = Instant::now();
        for frame in 0..frames {
            curl.render(&view, width, height, &turn(frame as f32 / frames as f32));
        }
        gpu.wait();
        println!("page curl, {name} page {width}×{height}: {:?} a frame", started.elapsed() / frames);
    }
}
