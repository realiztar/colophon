//! Experiment D in the app: the library's first books as hardcovers in 3D.
//!
//! The `books3d` spike draws them with the device Slint renders with, into
//! a texture that the shelf screen shows as an image; desktop only, for
//! now. The books follow the pointer: the one under it rises and tilts
//! toward it, and with "tilt them all" the others lean toward it too. A
//! click opens a book: it comes to the middle, its cover swings open, and
//! a book the reader can open goes on to the reader.

use std::cell::RefCell;
use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use colophon_spike_books3d::wgpu;
use colophon_spike_books3d::{Book, CoverImage, Renderer, Scene};
use colophon_spike_ui::device;
use colophon_spike_ui::frames::{FrameLog, decimal};
use slint::ComponentHandle;

use crate::ui::{App, Theme};
use crate::with_state;

/// How many books the screen offers.
pub const COUNTS: [usize; 3] = [12, 30, 100];

/// Covers of fewer books are sharper: the memory stays near 30 MB.
fn cover_size(count: usize) -> [u32; 2] {
    match count {
        0..=12 => [320, 480],
        13..=30 => [256, 384],
        _ => [192, 288],
    }
}

/// The covers being loaded: a new load stops the old one.
static GENERATION: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static SHELF: RefCell<Shelf> = RefCell::new(Shelf::default());
}

/// The device Slint lent, the renderer and its targets.
struct Gpu {
    device: wgpu::Device,
    renderer: Renderer,
    /// Drawn in turns: one is on screen while the other is drawn.
    textures: [Option<wgpu::Texture>; 2],
    next: usize,
}

#[derive(Default)]
struct Shelf {
    gpu: Option<Gpu>,
    /// The graphics card and its API.
    adapter: String,
    /// The CPU draws: a computer without a usable graphics card.
    on_cpu: bool,
    count: usize,
    books: Vec<Motion>,
    layout: Layout,
    generation: u64,
    /// Covers asked for before the thumbnails were made.
    covers_wanted: bool,
    covers_started: Option<Instant>,
    covers_arrived: usize,
    /// The area, in logical pixels.
    area: [f32; 2],
    pointer: Option<[f32; 2]>,
    parallax: bool,
    hero: Option<Hero>,
    shown: bool,
    /// Something changed that needs a frame.
    dirty: bool,
    last_frame: Option<Instant>,
    /// For the numbers over the books: frame intervals and the time the
    /// books took to draw (CPU side).
    live: FrameLog,
    live_since: Option<Instant>,
}

/// The book that opens: it comes to the middle and its cover swings open.
#[derive(Clone, Copy, Debug)]
struct Hero {
    index: usize,
    closing: bool,
    /// The reader was asked to open it.
    reading: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
}

impl Spring {
    fn at(value: f32) -> Spring {
        Spring { value, velocity: 0.0, target: value }
    }

    /// One step toward the target; `stiffness` per s², `damping` per s.
    fn step(&mut self, dt: f32, stiffness: f32, damping: f32) {
        let force = stiffness * (self.target - self.value) - damping * self.velocity;
        self.velocity += force * dt;
        self.value += self.velocity * dt;
    }

    fn settled(&self, epsilon: f32) -> bool {
        (self.target - self.value).abs() < epsilon && self.velocity.abs() < epsilon * 10.0
    }

    fn snap(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }
}

/// A book's movements. Angles in radians, distances in logical pixels.
#[derive(Clone, Copy, Debug, Default)]
struct Motion {
    yaw: Spring,
    pitch: Spring,
    lift: Spring,
    /// 0 before its cover arrives, 1 in place: books drop in.
    appear: Spring,
    appear_at: Option<Instant>,
    /// The hero's way to the middle, its growth and its cover.
    dx: Spring,
    dy: Spring,
    grow: Spring,
    open: Spring,
    /// 1 while another book is the hero.
    dim: Spring,
    /// Of the cover's width.
    thickness: f32,
    /// A book the reader can open.
    real: bool,
}

impl Motion {
    fn new(index: usize, real: bool) -> Motion {
        // Books of different thickness, the same on every start.
        let jitter = (index as u32).wrapping_mul(2_654_435_761) % 1000;
        Motion {
            grow: Spring::at(1.0),
            thickness: 0.15 + 0.09 * jitter as f32 / 1000.0,
            real,
            ..Motion::default()
        }
    }

    fn springs(&mut self) -> [(&mut Spring, f32, f32); 9] {
        // (spring, stiffness, damping): lively, with a little overshoot.
        [
            (&mut self.yaw, 220.0, 20.0),
            (&mut self.pitch, 220.0, 20.0),
            (&mut self.lift, 260.0, 22.0),
            (&mut self.appear, 140.0, 14.0),
            (&mut self.dx, 120.0, 20.0),
            (&mut self.dy, 120.0, 20.0),
            (&mut self.grow, 120.0, 20.0),
            (&mut self.open, 60.0, 13.0),
            (&mut self.dim, 120.0, 22.0),
        ]
    }

    fn settled(&mut self) -> bool {
        self.springs().into_iter().all(|(s, ..)| s.settled(0.002))
    }
}

/// Where the books stand, in logical pixels.
#[derive(Clone, Debug, Default, PartialEq)]
struct Layout {
    /// Cover width; the height is 1.5 times it.
    width: f32,
    centers: Vec<[f32; 2]>,
}

/// A grid with the biggest books that fit `area`.
fn layout(count: usize, area: [f32; 2]) -> Layout {
    let [w, h] = area;
    if count == 0 || w < 1.0 || h < 1.0 {
        return Layout::default();
    }
    // Margins and gaps, as parts of a cover's width.
    let pad = 24.0;
    let (gap_x, gap_y) = (0.34, 0.3);
    let fit = |columns: usize| {
        let rows = count.div_ceil(columns) as f32;
        let columns = columns as f32;
        let by_width = (w - 2.0 * pad) / (columns + (columns - 1.0) * gap_x);
        let by_height = (h - 2.0 * pad) / (rows * 1.5 + (rows - 1.0) * gap_y);
        by_width.min(by_height)
    };
    let columns = (1..=count).max_by(|&a, &b| fit(a).total_cmp(&fit(b))).unwrap_or(1);
    let width = fit(columns).max(1.0);
    let rows = count.div_ceil(columns);
    let step = [width * (1.0 + gap_x), width * (1.5 + gap_y)];
    let grid = [columns as f32 * step[0] - width * gap_x, rows as f32 * step[1] - width * gap_y];
    let origin = [(w - grid[0] + width) / 2.0, (h - grid[1] + width * 1.5) / 2.0];
    let centers = (0..count)
        .map(|i| [origin[0] + (i % columns) as f32 * step[0], origin[1] + (i / columns) as f32 * step[1]])
        .collect();
    Layout { width, centers }
}

/// The book whose cover, at rest, is under `point`.
fn book_at(layout: &Layout, point: [f32; 2]) -> Option<usize> {
    let half = [layout.width / 2.0, layout.width * 0.75];
    layout
        .centers
        .iter()
        .position(|c| (point[0] - c[0]).abs() <= half[0] && (point[1] - c[1]).abs() <= half[1])
}

/// What a frame hands back to the app, once the shelf is no longer
/// borrowed.
#[derive(Default)]
struct Frame {
    image: Option<slint::Image>,
    stats: Option<String>,
    again: bool,
    read: Option<usize>,
}

impl Shelf {
    fn set_count(&mut self, count: usize) {
        self.count = count;
        self.hero = None;
        self.books = (0..count)
            .map(|i| {
                Motion::new(i, with_state(|s| s.books.get(i).is_some_and(|b| b.is_real())).unwrap_or(false))
            })
            .collect();
        self.layout = layout(count, self.area);
        self.dirty = true;
    }

    /// Sets each spring's target from the pointer and the hero.
    fn aim(&mut self, now: Instant, reduce_motion: bool) {
        let layout = &self.layout;
        let hovered = match self.hero {
            None => self.pointer.and_then(|p| book_at(layout, p)),
            Some(_) => None,
        };
        let [area_w, area_h] = self.area;
        for (i, m) in self.books.iter_mut().enumerate() {
            let Some(&center) = layout.centers.get(i) else { continue };
            if m.appear_at.is_some_and(|at| at <= now) {
                m.appear.target = 1.0;
            }
            let hero = self.hero.filter(|h| h.index == i);
            let (mut yaw, mut pitch, mut lift) = (0.0, 0.0, 0.0);
            match (self.pointer, self.hero) {
                (Some(p), None) if hovered == Some(i) => {
                    let dx = ((p[0] - center[0]) / (layout.width * 0.5)).clamp(-1.0, 1.0);
                    let dy = ((p[1] - center[1]) / (layout.width * 0.75)).clamp(-1.0, 1.0);
                    (yaw, pitch, lift) = (0.42 * dx, 0.3 * dy, 0.25 * layout.width);
                }
                (Some(p), None) if self.parallax && !reduce_motion => {
                    let dx = ((p[0] - center[0]) / (area_w * 0.5)).clamp(-1.0, 1.0);
                    let dy = ((p[1] - center[1]) / (area_h * 0.5)).clamp(-1.0, 1.0);
                    (yaw, pitch) = (0.2 * dx, 0.16 * dy);
                }
                _ => {}
            }
            m.dim.target = if self.hero.is_some_and(|h| !h.closing && h.index != i) { 1.0 } else { 0.0 };
            match hero {
                Some(h) if !h.closing => {
                    // As big as the area allows, open nearly flat, the
                    // pages' middle in the middle of the area.
                    let grow =
                        (area_h * 0.7 / (layout.width * 1.5)).min(area_w * 0.4 / layout.width).max(1.0);
                    let open = PI * 0.96;
                    let width = layout.width * grow;
                    m.grow.target = grow;
                    m.open.target = open;
                    m.dx.target = area_w / 2.0 + width / 2.0 * (open / PI) - center[0];
                    m.dy.target = area_h / 2.0 - center[1];
                    // Above every other book, its own thickness included.
                    lift = m.thickness * layout.width * (grow + 1.0) * 0.5 + layout.width * 0.4;
                    (yaw, pitch) = (0.0, 0.06);
                }
                _ => {
                    m.grow.target = 1.0;
                    m.open.target = 0.0;
                    m.dx.target = 0.0;
                    m.dy.target = 0.0;
                }
            }
            m.yaw.target = yaw;
            m.pitch.target = pitch;
            m.lift.target = lift;
        }
    }

    /// Moves every book `dt` on; true while something still moves.
    fn step(&mut self, dt: f32, reduce_motion: bool) -> bool {
        let mut moving = false;
        for m in &mut self.books {
            if reduce_motion {
                for (s, ..) in m.springs() {
                    s.snap();
                }
                continue;
            }
            // Short steps keep stiff springs stable.
            let steps = (dt / (1.0 / 240.0)).ceil().max(1.0);
            for _ in 0..steps as usize {
                for (s, stiffness, damping) in m.springs() {
                    s.step(dt / steps, stiffness, damping);
                }
            }
            moving |= !m.settled();
        }
        moving
    }

    /// The books as the renderer takes them, in physical pixels.
    fn books(&self, scale: f32) -> Vec<Book> {
        let w = self.layout.width;
        let mut books: Vec<Book> = self
            .books
            .iter()
            .zip(&self.layout.centers)
            .enumerate()
            .filter(|(_, (m, _))| m.appear.value > 0.01)
            .map(|(i, (m, c))| {
                let appear = m.appear.value;
                let grow = m.grow.value;
                Book {
                    center: [(c[0] + m.dx.value) * scale, (c[1] + m.dy.value) * scale],
                    size: [w * grow * scale, w * 1.5 * grow * scale, w * m.thickness * grow * scale],
                    yaw: m.yaw.value,
                    pitch: m.pitch.value,
                    open: m.open.value.max(0.0),
                    // Dropping in from above.
                    lift: (m.lift.value + (1.0 - appear) * w * 0.8) * scale,
                    opacity: appear.clamp(0.0, 1.0) * (1.0 - 0.7 * m.dim.value.clamp(0.0, 1.0)),
                    cover: i as u32,
                }
            })
            .collect();
        // The hero last: drawn over the dimmed books where they blend.
        if let Some(h) = self.hero
            && let Some(at) = books.iter().position(|b| b.cover == h.index as u32)
        {
            let hero = books.remove(at);
            books.push(hero);
        }
        books
    }

    fn frame(
        &mut self,
        now: Instant,
        scale: f32,
        clear: [f64; 4],
        reduce_motion: bool,
        spanish: bool,
    ) -> Frame {
        let mut out = Frame::default();
        if !self.shown || self.gpu.is_none() || self.area[0] < 1.0 || self.area[1] < 1.0 {
            return out;
        }
        let dt = self.last_frame.map_or(1.0 / 60.0, |t| (now - t).as_secs_f32()).clamp(0.0, 0.05);
        if self.last_frame.is_none_or(|t| now - t > Duration::from_millis(100)) {
            // Nothing moved since: the wait is not a frame interval.
            self.live.pause();
        }
        self.aim(now, reduce_motion);
        let moving = self.step(dt, reduce_motion);

        // The hero: on to the reader once open, and gone once closed.
        if let Some(h) = self.hero
            && let Some(m) = self.books.get_mut(h.index)
        {
            if !h.closing && !h.reading && m.real && m.open.value > m.open.target * 0.9 {
                out.read = Some(h.index);
                self.hero = Some(Hero { reading: true, ..h });
            } else if h.closing && m.settled() {
                self.hero = None;
            }
        }

        let waiting = self.books.iter().any(|m| m.appear_at.is_some_and(|at| at > now));
        if !moving && !waiting && !self.dirty {
            self.last_frame = None;
            return out;
        }
        self.dirty = false;
        self.last_frame = Some(now);

        let started = Instant::now();
        let size = [(self.area[0] * scale).round() as u32, (self.area[1] * scale).round() as u32];
        let books = self.books(scale);
        let scene = Scene { eye: 2.5 * size[0].max(size[1]) as f32, clear, ..Scene::default() };
        let gpu = self.gpu.as_mut().expect("checked above");
        let slot = gpu.next;
        let texture = match &gpu.textures[slot] {
            Some(t) if t.width() == size[0] && t.height() == size[1] => t.clone(),
            _ => {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("shelf"),
                    size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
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
        gpu.renderer.render(&view, size[0], size[1], &books, &scene);
        gpu.next = 1 - slot;
        match slint::Image::try_from(texture) {
            Ok(image) => out.image = Some(image),
            Err(e) => log::error!("3D books: {e}"),
        }
        self.live.record(now, started.elapsed());
        out.again = true;

        let since = *self.live_since.get_or_insert(now);
        if now - since >= Duration::from_millis(500) && self.live.len() > 2 {
            out.stats = Some(self.stats(spanish));
            self.live.clear();
            self.live_since = Some(now);
        }
        out
    }

    fn stats(&self, spanish: bool) -> String {
        let s = self.live.summary();
        let ms = |v: f64| decimal(v, 1, spanish);
        let gpu =
            self.gpu_memory_mb().map_or(String::new(), |mb| format!(" · GPU {} MB", decimal(mb, 0, spanish)));
        let frame = if spanish { "cuadro" } else { "frame" };
        format!("{:.0} fps · {frame} p95 {} ms · 3D {} ms{gpu}", s.fps, ms(s.interval_p95), ms(s.draw_p50))
    }

    /// The renderer's memory and the two textures shown in turns.
    fn gpu_memory_mb(&self) -> Option<f64> {
        let gpu = self.gpu.as_ref()?;
        let textures: u64 =
            gpu.textures.iter().flatten().map(|t| u64::from(t.width()) * u64::from(t.height()) * 4).sum();
        Some((gpu.renderer.memory() + textures) as f64 / (1024.0 * 1024.0))
    }
}

/// Slint lent its device: the books can be drawn. Returns the graphics
/// card and API, for the report.
pub fn setup(device: wgpu::Device, queue: wgpu::Queue) -> String {
    let info = device.adapter_info();
    let api = match info.backend {
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Dx12 => "Direct3D 12",
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::Gl => "OpenGL",
        _ => "?",
    };
    let adapter = format!("{} · {api}", info.name.trim());
    let on_cpu = info.device_type == wgpu::DeviceType::Cpu;
    log::info!("3D books: {adapter} ({:?})", info.device_type);
    let renderer =
        Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, 4, cover_size(COUNTS[0]), 1);
    SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        shelf.gpu = Some(Gpu { device, renderer, textures: [None, None], next: 0 });
        shelf.adapter = adapter.clone();
        shelf.on_cpu = on_cpu;
        shelf.covers_wanted = true;
        shelf.dirty = true;
    });
    format!("wgpu, {adapter}")
}

/// The window's renderer is going away, and the device with it.
pub fn teardown() {
    SHELF.with(|shelf| shelf.borrow_mut().gpu = None);
}

/// Called before Slint draws each frame: draws the books when they move.
pub fn before_rendering(app: &App) {
    if !SHELF.with(|shelf| {
        let shelf = shelf.borrow();
        shelf.shown && shelf.gpu.is_some()
    }) {
        return;
    }
    let now = Instant::now();
    let theme = app.global::<Theme>();
    let surface = theme.get_s().surface;
    let clear = [surface.red(), surface.green(), surface.blue()].map(|c| f64::from(c) / 255.0);
    let clear = [clear[0], clear[1], clear[2], 1.0];
    let reduce_motion = theme.get_reduce_motion();
    let spanish = with_state(|s| s.lang.is_spanish()).unwrap_or(true);
    let scale = app.window().scale_factor();
    if SHELF.with(|shelf| shelf.borrow().covers_wanted) {
        load_covers(app);
    }
    let frame = SHELF.with(|shelf| shelf.borrow_mut().frame(now, scale, clear, reduce_motion, spanish));
    if let Some(image) = frame.image {
        app.set_shelf_image(image);
    }
    if let Some(stats) = frame.stats {
        app.set_shelf_stats(stats.into());
    }
    if let Some(index) = frame.read {
        // After this frame: the reader opens over the open book.
        let weak = app.as_weak();
        slint::Timer::single_shot(Duration::from_millis(120), move || {
            if let Some(app) = weak.upgrade() {
                crate::open_reader(&app, index);
            }
        });
    }
    if frame.again {
        app.window().request_redraw();
    }
}

pub fn connect(app: &App) {
    app.set_shelf_enabled(true);
    SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        shelf.parallax = app.get_shelf_parallax();
        let index = app.get_shelf_count().clamp(0, COUNTS.len() as i32 - 1) as usize;
        shelf.set_count(COUNTS[index]);
    });
    update_texts(app);

    let weak = app.as_weak();
    app.on_shelf_count_changed(move |index| {
        if let Some(app) = weak.upgrade() {
            set_count(&app, index.clamp(0, COUNTS.len() as i32 - 1) as usize);
        }
    });
    let weak = app.as_weak();
    app.on_shelf_parallax_changed(move |on| {
        changed(&weak, |shelf| shelf.parallax = on);
    });
    let weak = app.as_weak();
    app.on_shelf_pointer(move |x, y| {
        changed(&weak, |shelf| shelf.pointer = Some([x, y]));
    });
    let weak = app.as_weak();
    app.on_shelf_pointer_left(move || {
        changed(&weak, |shelf| shelf.pointer = None);
    });
    let weak = app.as_weak();
    app.on_shelf_clicked(move |x, y| {
        changed(&weak, |shelf| {
            shelf.pointer = Some([x, y]);
            click(shelf, book_at(&shelf.layout, [x, y]));
        });
        sync_hero(&weak);
    });
    let weak = app.as_weak();
    app.on_shelf_area(move |width, height| {
        changed(&weak, |shelf| {
            shelf.area = [width, height];
            shelf.layout = layout(shelf.count, shelf.area);
        });
    });
    let weak = app.as_weak();
    app.on_shelf_shown(move |shown| {
        changed(&weak, |shelf| {
            shelf.shown = shown;
            shelf.last_frame = None;
        });
    });
    let weak = app.as_weak();
    app.on_shelf_close(move || {
        changed(&weak, |shelf| {
            if let Some(h) = &mut shelf.hero {
                h.closing = true;
            }
        });
        sync_hero(&weak);
    });
}

/// Changes the shelf, then asks for a frame.
fn changed(weak: &slint::Weak<App>, f: impl FnOnce(&mut Shelf)) {
    SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        f(&mut shelf);
        shelf.dirty = true;
    });
    if let Some(app) = weak.upgrade() {
        app.window().request_redraw();
    }
}

/// A click on `book`, or beside the books.
fn click(shelf: &mut Shelf, book: Option<usize>) {
    match (shelf.hero, book) {
        (Some(h), _) if !h.closing => shelf.hero = Some(Hero { closing: true, ..h }),
        (None, Some(index)) => shelf.hero = Some(Hero { index, closing: false, reading: false }),
        _ => {}
    }
}

/// Tells the screen whether a book is open, for Escape.
fn sync_hero(weak: &slint::Weak<App>) {
    let open = SHELF.with(|shelf| shelf.borrow().hero.is_some_and(|h| !h.closing));
    if let Some(app) = weak.upgrade() {
        app.set_shelf_hero_open(open);
    }
}

/// The reader closed: the book it came from closes too.
pub fn reader_closed(app: &App) {
    changed(&app.as_weak(), |shelf| {
        if let Some(h) = &mut shelf.hero
            && h.reading
        {
            h.closing = true;
        }
    });
    sync_hero(&app.as_weak());
}

pub fn set_count(app: &App, index: usize) {
    app.set_shelf_count(index as i32);
    SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        shelf.set_count(COUNTS[index]);
        shelf.covers_wanted = true;
    });
    app.set_shelf_hero_open(false);
    app.window().request_redraw();
}

/// The thumbnails are there: covers asked for before can load.
pub fn thumbnails_ready(app: &App) {
    if SHELF.with(|shelf| shelf.borrow().covers_wanted) {
        app.window().request_redraw();
    }
}

/// Starts loading the covers of the books on the shelf, a few threads
/// decoding the thumbnails and making their mip levels.
fn load_covers(app: &App) {
    let Some((thumbnails, ready, placeholders)) = with_state(|s| {
        let placeholders: Vec<(u8, u8, u8)> = s.books.iter().map(|b| b.placeholder()).collect();
        (s.thumbnails.clone(), s.thumbnails_ready, placeholders)
    }) else {
        return;
    };
    if !ready {
        return;
    }
    let started = Instant::now();
    let Some((count, size, generation)) = SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        let count = shelf.count;
        let size = cover_size(count);
        let gpu = shelf.gpu.as_mut()?;
        gpu.renderer.resize_covers(size, count as u32);
        shelf.covers_wanted = false;
        shelf.covers_started = Some(started);
        shelf.covers_arrived = 0;
        shelf.generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        for m in &mut shelf.books {
            m.appear = Spring::at(0.0);
            m.appear_at = None;
        }
        Some((count, size, shelf.generation))
    }) else {
        return;
    };
    let next = Arc::new(AtomicUsize::new(0));
    let threads = device::cores().saturating_sub(1).clamp(1, 4);
    for _ in 0..threads {
        let (next, thumbnails, weak) = (next.clone(), thumbnails.clone(), app.as_weak());
        let placeholders = placeholders.clone();
        std::thread::spawn(move || {
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= count || GENERATION.load(Ordering::SeqCst) != generation {
                    break;
                }
                let cover = thumbnails
                    .decode(i)
                    .ok()
                    .and_then(|p| CoverImage::new(&p.rgba, p.width, p.height, size))
                    .unwrap_or_else(|| {
                        let (r, g, b) = placeholders.get(i).copied().unwrap_or((90, 90, 90));
                        CoverImage::solid([r, g, b], size)
                    });
                let _ = weak.upgrade_in_event_loop(move |app| cover_arrived(&app, generation, i, cover));
            }
        });
    }
}

fn cover_arrived(app: &App, generation: u64, index: usize, cover: CoverImage) {
    let done = SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        if shelf.generation != generation {
            return None;
        }
        let gpu = shelf.gpu.as_mut()?;
        if index as u32 >= gpu.renderer.cover_layers() {
            return None;
        }
        gpu.renderer.upload_cover(index as u32, &cover);
        // A cascade over half a second, whatever the number of books.
        let started = shelf.covers_started.unwrap_or_else(Instant::now);
        let count = shelf.count.max(1) as u64;
        let at = started + Duration::from_millis(index as u64 * 500 / count + 100);
        if let Some(m) = shelf.books.get_mut(index) {
            m.appear_at = Some(at.max(Instant::now()));
        }
        shelf.covers_arrived += 1;
        shelf.dirty = true;
        Some((shelf.covers_arrived == shelf.count, started.elapsed()))
    });
    if let Some((all, elapsed)) = done {
        if all {
            log::info!("3D books: {} covers in {elapsed:?}", SHELF.with(|shelf| shelf.borrow().count));
        }
        app.window().request_redraw();
    }
}

/// The texts of the screen, in the current language.
pub fn update_texts(app: &App) {
    let spanish = with_state(|s| s.lang.is_spanish()).unwrap_or(true);
    let (gpu, adapter, on_cpu) = SHELF.with(|shelf| {
        let shelf = shelf.borrow();
        (shelf.gpu.is_some(), shelf.adapter.clone(), shelf.on_cpu)
    });
    let t = |es: &str, en: &str| if spanish { es.to_string() } else { en.to_string() };
    let subtitle = match (gpu, on_cpu) {
        (true, false) => adapter,
        (true, true) => format!(
            "{adapter} · {}",
            t("sin placa de video: dibuja el procesador", "no graphics card: the processor draws")
        ),
        (false, _) => String::new(),
    };
    app.set_shelf_subtitle(subtitle.into());
    app.set_shelf_unavailable(
        if gpu {
            String::new()
        } else {
            t(
                "Esta computadora no le da a la app una placa de video con Vulkan o Direct3D 12, así que los libros 3D no se pueden dibujar. Más adelante se van a ver planos, con sombra.",
                "This computer gives the app no graphics card with Vulkan or Direct3D 12, so the 3D books can't be drawn. Later on they will show flat, with a shadow.",
            )
        }
        .into(),
    );
}

// For the measurements.

/// The books can be drawn in 3D.
pub fn available() -> bool {
    SHELF.with(|shelf| shelf.borrow().gpu.is_some())
}

pub fn adapter() -> Option<String> {
    SHELF.with(|shelf| {
        let shelf = shelf.borrow();
        shelf.gpu.as_ref().map(|_| shelf.adapter.clone())
    })
}

/// Every cover of the shelf is in place.
pub fn covers_in() -> bool {
    SHELF.with(|shelf| {
        let shelf = shelf.borrow();
        !shelf.covers_wanted && shelf.covers_arrived >= shelf.count
    })
}

pub fn gpu_memory_mb() -> Option<f64> {
    SHELF.with(|shelf| shelf.borrow().gpu_memory_mb())
}

/// Moves the pointer to `(x, y)`, as parts of the area: 0 to 1.
pub fn point_at(app: &App, x: f32, y: f32) {
    changed(&app.as_weak(), |shelf| shelf.pointer = Some([x * shelf.area[0], y * shelf.area[1]]));
}

pub fn set_parallax(app: &App, on: bool) {
    app.set_shelf_parallax(on);
    changed(&app.as_weak(), |shelf| shelf.parallax = on);
}

pub fn pointer_away(app: &App) {
    changed(&app.as_weak(), |shelf| shelf.pointer = None);
}

/// Opens book `index` as a click would, or closes the open one.
pub fn toggle(app: &App, index: Option<usize>) {
    changed(&app.as_weak(), |shelf| click(shelf, index));
    sync_hero(&app.as_weak());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_fits_the_area() {
        for (count, area) in
            [(12, [900.0, 600.0]), (30, [900.0, 600.0]), (100, [1200.0, 800.0]), (12, [360.0, 640.0])]
        {
            let l = layout(count, area);
            assert_eq!(l.centers.len(), count);
            for c in &l.centers {
                assert!(
                    c[0] - l.width / 2.0 >= 0.0 && c[0] + l.width / 2.0 <= area[0],
                    "{count} {area:?} {c:?}"
                );
                assert!(
                    c[1] - l.width * 0.75 >= 0.0 && c[1] + l.width * 0.75 <= area[1],
                    "{count} {area:?} {c:?}"
                );
            }
        }
        // More books, smaller.
        assert!(layout(100, [900.0, 600.0]).width < layout(12, [900.0, 600.0]).width);
    }

    #[test]
    fn a_point_finds_its_book() {
        let l = layout(12, [900.0, 600.0]);
        assert_eq!(book_at(&l, l.centers[5]), Some(5));
        assert_eq!(book_at(&l, [1.0, 1.0]), None);
    }

    #[test]
    fn a_spring_comes_to_rest_at_its_target() {
        let mut s = Spring { target: 1.0, ..Spring::default() };
        for _ in 0..240 {
            s.step(1.0 / 240.0, 140.0, 14.0);
        }
        // A little overshoot is the point; after a second it is still.
        let mut peak = 0.0f32;
        let mut s2 = Spring { target: 1.0, ..Spring::default() };
        for _ in 0..240 {
            s2.step(1.0 / 240.0, 140.0, 14.0);
            peak = peak.max(s2.value);
        }
        assert!(peak > 1.0, "no overshoot: {peak}");
        for _ in 0..480 {
            s.step(1.0 / 240.0, 140.0, 14.0);
        }
        assert!(s.settled(0.002), "{s:?}");
    }
}
