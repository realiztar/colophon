//! The shelf: the library's books as hardcovers in 3D, standing in rows on
//! wooden ledges, seen from the middle of the screen as in a photograph,
//! so the books at the sides show their edges. Many books scroll.
//!
//! The `books3d` spike draws them with the device Slint renders with, into
//! a transparent texture over the wall and ledges the screen draws itself;
//! desktop only, for now. The books follow the pointer: the one under it
//! rises and tilts toward it, and the others lean toward it too. A click
//! opens a book: it comes to the middle, its cover swings open, and it goes
//! on to the reader. The measurements' books keep their own controls: how
//! many, the tilt, the numbers.
//!
//! When 3D will not do, the same books stand flat on the same ledges, and
//! Slint draws them: without a wgpu device, with reduce motion or battery
//! saver, when the setting says so, or, on automatic, when the 3D books run
//! slow.

use std::cell::RefCell;
use std::f32::consts::PI;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use colophon_spike_books3d::wgpu;
use colophon_spike_books3d::{Book, CoverImage, Renderer, Scene};
use colophon_spike_ui::device;
use colophon_spike_ui::frames::{FrameLog, decimal};
use slint::{ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::ui::{App, FlatBook, Theme};
use crate::with_state;

/// How many books the measurements offer.
pub const COUNTS: [usize; 3] = [12, 30, 100];

/// The most books a reader's own shelf holds: their covers stay near 40 MB.
const MOST: usize = 200;

/// How far the eye stands from the books, as a part of the area's longer
/// side: near enough that the books at the sides show their edges.
const EYE: f32 = 1.2;

/// Covers of fewer books are sharper: the memory stays near 30 MB.
fn cover_size(count: usize) -> [u32; 2] {
    match count {
        0..=12 => [320, 480],
        13..=30 => [256, 384],
        31..=100 => [192, 288],
        _ => [160, 240],
    }
}

/// The covers being loaded: a new load stops the old one.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// How the books show: the setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    /// In 3D, flat once 3D runs slow.
    #[default]
    Automatic,
    ThreeD,
    Flat,
}

impl Style {
    fn from_index(index: i32) -> Style {
        match index {
            1 => Style::ThreeD,
            2 => Style::Flat,
            _ => Style::Automatic,
        }
    }
}

/// Why the books lie flat.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Flat {
    /// Slint lent no wgpu device.
    NoGpu,
    ReduceMotion,
    BatterySaver,
    /// The setting.
    Chosen,
    /// On automatic, the 3D books ran this many frames a second.
    Slow(f32),
    /// The measurements chose.
    Measured,
}

/// Watches how fast the 3D books move, for the automatic style: a stretch
/// of frames that mostly came late lays them flat.
#[derive(Debug, Default)]
struct Pace {
    intervals: Vec<f32>,
}

impl Pace {
    /// Frames of moving books judged at once: a second or two.
    const FRAMES: usize = 60;

    /// One more interval between frames of moving books, in ms. Some(fps)
    /// once a stretch came out too slow.
    fn push(&mut self, ms: f32) -> Option<f32> {
        self.intervals.push(ms);
        if self.intervals.len() < Self::FRAMES {
            return None;
        }
        let mut sorted = std::mem::take(&mut self.intervals);
        sorted.sort_by(f32::total_cmp);
        let middle = sorted[sorted.len() / 2];
        too_slow(f64::from(middle)).then(|| 1000.0 / middle)
    }

    fn reset(&mut self) {
        self.intervals.clear();
    }
}

/// Why the books lie flat, if they do: the first reason that holds.
fn flat_reason(gpu: bool, reduce_motion: bool, saver: bool, style: Style, slow: Option<f32>) -> Option<Flat> {
    if !gpu {
        Some(Flat::NoGpu)
    } else if reduce_motion {
        Some(Flat::ReduceMotion)
    } else if saver {
        Some(Flat::BatterySaver)
    } else {
        match style {
            Style::Flat => Some(Flat::Chosen),
            Style::ThreeD => None,
            Style::Automatic => slow.map(Flat::Slow),
        }
    }
}

/// The slowest middle frame interval that still counts as smooth, in ms:
/// 40 fps.
pub const SLOW_INTERVAL_MS: f64 = 25.0;

/// Whether 3D books whose middle frame interval is this, in ms, lie flat
/// on automatic.
pub fn too_slow(interval_p50: f64) -> bool {
    interval_p50 > SLOW_INTERVAL_MS
}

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
    /// The area, in logical pixels, and where it is in the window.
    area: [f32; 2],
    origin: [f32; 2],
    pointer: Option<[f32; 2]>,
    /// How far the shelf is scrolled down, in logical pixels.
    scroll: Spring,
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
    style: Style,
    /// Why the books lie flat; `None` in 3D.
    flat: Option<Flat>,
    /// On automatic, the 3D books ran slow: frames a second.
    slow: Option<f32>,
    pace: Pace,
    /// The books lying flat: where each is, and its cover.
    flat_books: Rc<VecModel<FlatBook>>,
    /// The measurements show the books flat (`Some(true)`) or in 3D,
    /// whatever the setting, reduce motion or battery saver say.
    forced: Option<bool>,
    /// The reader's own library, not the measurements' books.
    real: bool,
    /// The tops of the ledges, for the screen to draw.
    ledges: Rc<VecModel<f32>>,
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
    roll: Spring,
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
    /// How it stands at rest: no two books quite alike.
    rest_yaw: f32,
    rest_roll: f32,
    /// A book the reader can open.
    real: bool,
}

impl Motion {
    fn new(index: usize, real: bool) -> Motion {
        // Books of different thickness, the same on every start.
        let hash = |salt: u32| {
            let h = (index as u32 ^ salt).wrapping_mul(2_654_435_761);
            (h >> 8) as f32 / (1u32 << 24) as f32
        };
        let (rest_yaw, rest_roll) = (0.22 * (hash(0x9e37) - 0.5), 0.022 * (hash(0x85eb) - 0.5));
        Motion {
            grow: Spring::at(1.0),
            thickness: 0.19 + 0.12 * hash(0),
            yaw: Spring::at(rest_yaw),
            roll: Spring::at(rest_roll),
            rest_yaw,
            rest_roll,
            real,
            ..Motion::default()
        }
    }

    fn springs(&mut self) -> [(&mut Spring, f32, f32); 10] {
        // (spring, stiffness, damping): lively, with a little overshoot.
        [
            (&mut self.yaw, 220.0, 20.0),
            (&mut self.pitch, 220.0, 20.0),
            (&mut self.roll, 220.0, 20.0),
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

/// Where the books stand, in logical pixels of the shelf's content: rows
/// of books on wooden ledges, scrolled when they do not all fit.
#[derive(Clone, Debug, Default, PartialEq)]
struct Layout {
    /// Cover width; the height is 1.5 times it.
    width: f32,
    centers: Vec<[f32; 2]>,
    /// The tops of the ledges, where the books stand.
    ledges: Vec<f32>,
    /// The ledges' left end and length.
    span: [f32; 2],
    /// All of it, ledges included.
    height: f32,
}

/// The smallest a book gets before the shelf scrolls instead.
const SMALLEST: f32 = 104.0;

/// Rows of the biggest books that fit `area`; or, when they would come out
/// small, books of a comfortable size in rows that scroll.
fn layout(count: usize, area: [f32; 2]) -> Layout {
    let [w, h] = area;
    if count == 0 || w < 1.0 || h < 1.0 {
        return Layout::default();
    }
    // Margins and gaps, as parts of a cover's width; a row's height takes
    // in its ledge.
    let pad = if w < 600.0 { 20.0 } else { 36.0 };
    let (gap_x, row) = (0.3, 1.5 + 0.5);
    let fit = |columns: usize| {
        let rows = count.div_ceil(columns) as f32;
        let columns = columns as f32;
        let by_width = (w - 2.0 * pad) / (columns + (columns - 1.0) * gap_x);
        let by_height = (h - 2.0 * pad) / (rows * row);
        by_width.min(by_height)
    };
    let all = (1..=count).max_by(|&a, &b| fit(a).total_cmp(&fit(b))).unwrap_or(1);
    let (columns, width) = if fit(all) >= SMALLEST.min(w / 2.6) {
        (all, fit(all))
    } else {
        // As many columns of books near the comfortable size as fit.
        let size = (w / 7.0).clamp(SMALLEST, 160.0);
        let columns = (((w - 2.0 * pad) / size + gap_x) / (1.0 + gap_x)).floor().max(1.0) as usize;
        let columns = columns.min(count);
        let c = columns as f32;
        (columns, ((w - 2.0 * pad) / (c + (c - 1.0) * gap_x)).min(size * 1.25))
    };
    let width = width.max(1.0);
    let rows = count.div_ceil(columns);
    let step = [width * (1.0 + gap_x), width * row];
    let grid = [columns as f32 * step[0] - width * gap_x, rows as f32 * step[1]];
    let height = grid[1].max(h - 2.0 * pad) + 2.0 * pad;
    let origin = [(w - grid[0] + width) / 2.0, (height - grid[1]) / 2.0 + width * 0.9];
    let centers = (0..count)
        .map(|i| [origin[0] + (i % columns) as f32 * step[0], origin[1] + (i / columns) as f32 * step[1]])
        .collect();
    let ledges = (0..rows).map(|r| origin[1] + r as f32 * step[1] + width * 0.75).collect();
    let reach = width * 0.45;
    let span = [origin[0] - width / 2.0 - reach, grid[0] + 2.0 * reach];
    Layout { width, centers, ledges, span, height }
}

/// The book whose cover, at rest, is under `point`, in the content's
/// coordinates.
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
    /// On automatic, the books just turned out too slow in 3D.
    slow: bool,
    /// Where the books were drawn scrolled to: the ledges follow.
    scroll: f32,
}

impl Shelf {
    fn set_count(&mut self, count: usize) {
        // A small library shows all its books.
        let count = count.min(with_state(|s| s.books.len()).unwrap_or(count));
        self.count = count;
        self.hero = None;
        self.books = (0..count)
            .map(|i| {
                Motion::new(i, with_state(|s| s.books.get(i).is_some_and(|b| b.is_real())).unwrap_or(false))
            })
            .collect();
        self.layout = layout(count, self.area);
        self.scroll = Spring::default();
        self.dirty = true;
        self.covers_wanted = true;
        self.pace.reset();
        let placeholders: Vec<slint::Color> = with_state(|s| {
            (0..count)
                .map(|i| {
                    let (r, g, b) = s.books.get(i).map_or((90, 90, 90), |b| b.placeholder());
                    slint::Color::from_rgb_u8(r, g, b)
                })
                .collect()
        })
        .unwrap_or_default();
        let rows: Vec<FlatBook> = (0..count)
            .map(|i| FlatBook {
                placeholder: placeholders.get(i).copied().unwrap_or_default(),
                ..FlatBook::default()
            })
            .collect();
        self.flat_books.set_vec(rows);
        self.place_flat_books();
    }

    /// The flat books where the layout puts the covers.
    fn place_flat_books(&self) {
        let w = self.layout.width;
        for (i, c) in self.layout.centers.iter().enumerate() {
            if let Some(mut row) = self.flat_books.row_data(i) {
                row.x = c[0] - w / 2.0;
                row.y = c[1] - w * 0.75;
                row.width = w;
                row.height = w * 1.5;
                self.flat_books.set_row_data(i, row);
            }
        }
    }

    /// Furthest the shelf scrolls.
    fn most_scroll(&self) -> f32 {
        (self.layout.height - self.area[1]).max(0.0)
    }

    /// Where book `index` stands at rest in the area, scrolled.
    fn center(&self, index: usize) -> Option<[f32; 2]> {
        let c = self.layout.centers.get(index)?;
        Some([c[0], c[1] - self.scroll.value])
    }

    /// Where open book `index` lies, both pages of the spread, in logical
    /// pixels of the window (x, y, width, height): the reader grows out of
    /// it. Nearer as it lifts, as the renderer draws it, and seen from the
    /// middle of the area.
    fn spread(&self, index: usize) -> Option<[f32; 4]> {
        let m = self.books.get(index)?;
        let c = self.center(index)?;
        let w = self.layout.width * m.grow.value;
        let eye = EYE * self.area[0].max(self.area[1]);
        let near = eye / (eye - m.lift.value - 0.5 * m.thickness * w).max(1.0);
        let (cx, cy) = (c[0] + m.dx.value, c[1] + m.dy.value);
        let middle = [self.area[0] / 2.0, self.area[1] / 2.0];
        let at = |x: f32, y: f32| {
            [
                self.origin[0] + middle[0] + (x - middle[0]) * near,
                self.origin[1] + middle[1] + (y - middle[1]) * near,
            ]
        };
        // The front board lies open to the left of the spine.
        let [left, top] = at(cx - 1.5 * w, cy - 0.75 * w);
        let [right, bottom] = at(cx + 0.5 * w, cy + 0.75 * w);
        Some([left, top, right - left, bottom - top])
    }

    /// Where flat book `index` lies, risen as it opens, in logical pixels
    /// of the window, and its cover: the reader grows out of it.
    fn flat_spot(&self, index: usize) -> Option<([f32; 4], slint::Image)> {
        let row = self.flat_books.row_data(index)?;
        let (w, h) = (row.width * 1.1, row.height * 1.1);
        let x = self.origin[0] + row.x - (w - row.width) / 2.0;
        let y = self.origin[1] + row.y - self.scroll.target - (h - row.height) / 2.0;
        Some(([x, y, w, h], row.cover))
    }

    /// Why the books lie flat now, if they do.
    fn flat_reason(&self, reduce_motion: bool, saver: bool) -> Option<Flat> {
        match self.forced {
            Some(true) => Some(Flat::Measured),
            Some(false) if self.gpu.is_some() => None,
            _ => flat_reason(self.gpu.is_some(), reduce_motion, saver, self.style, self.slow),
        }
    }

    /// Sets each spring's target from the pointer and the hero.
    fn aim(&mut self, now: Instant, reduce_motion: bool) {
        let layout = &self.layout;
        let scroll = self.scroll.value;
        let hovered = match self.hero {
            None => self.pointer.and_then(|p| book_at(layout, [p[0], p[1] + scroll])),
            Some(_) => None,
        };
        let [area_w, area_h] = self.area;
        for (i, m) in self.books.iter_mut().enumerate() {
            let Some(&[cx, cy]) = layout.centers.get(i) else { continue };
            let center = [cx, cy - scroll];
            if m.appear_at.is_some_and(|at| at <= now) {
                m.appear.target = 1.0;
            }
            let hero = self.hero.filter(|h| h.index == i);
            let (mut yaw, mut pitch, mut roll, mut lift) = (m.rest_yaw, 0.0, m.rest_roll, 0.0);
            match (self.pointer, self.hero) {
                (Some(p), None) if hovered == Some(i) => {
                    let dx = ((p[0] - center[0]) / (layout.width * 0.5)).clamp(-1.0, 1.0);
                    let dy = ((p[1] - center[1]) / (layout.width * 0.75)).clamp(-1.0, 1.0);
                    (yaw, pitch, roll, lift) = (0.42 * dx, 0.3 * dy, 0.0, 0.25 * layout.width);
                }
                (Some(p), None) if self.parallax && !reduce_motion => {
                    let dx = ((p[0] - center[0]) / (area_w * 0.5)).clamp(-1.0, 1.0);
                    let dy = ((p[1] - center[1]) / (area_h * 0.5)).clamp(-1.0, 1.0);
                    (yaw, pitch) = (yaw + 0.2 * dx, pitch + 0.16 * dy);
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
                    (yaw, pitch, roll) = (0.0, 0.06, 0.0);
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
            m.roll.target = roll;
            m.lift.target = lift;
        }
    }

    /// Moves every book `dt` on; true while something still moves.
    fn step(&mut self, dt: f32, reduce_motion: bool) -> bool {
        let mut moving = false;
        if reduce_motion {
            self.scroll.snap();
        } else {
            let steps = (dt / (1.0 / 240.0)).ceil().max(1.0);
            for _ in 0..steps as usize {
                // Critically damped: no bounce past the end.
                self.scroll.step(dt / steps, 320.0, 36.0);
            }
            if self.scroll.settled(0.2) {
                self.scroll.snap();
            } else {
                moving = true;
            }
        }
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
        let scroll = self.scroll.value;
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
                    center: [(c[0] + m.dx.value) * scale, (c[1] - scroll + m.dy.value) * scale],
                    size: [w * grow * scale, w * 1.5 * grow * scale, w * m.thickness * grow * scale],
                    yaw: m.yaw.value,
                    pitch: m.pitch.value,
                    roll: m.roll.value,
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

    fn frame(&mut self, now: Instant, scale: f32, reduce_motion: bool, spanish: bool) -> Frame {
        let mut out = Frame::default();
        if !self.shown
            || self.gpu.is_none()
            || self.flat.is_some()
            || self.area[0] < 1.0
            || self.area[1] < 1.0
        {
            return out;
        }
        // Since the last frame while the books moved: what the automatic
        // style judges.
        let gap = self.last_frame.map(|t| now - t).filter(|gap| *gap < Duration::from_millis(100));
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
        // Seen from the middle of the area, as a photograph of a shelf: the
        // books at the sides show their edges. Transparent: the screen draws
        // the wall and the ledges under them.
        let scene = Scene {
            eye: EYE * size[0].max(size[1]) as f32,
            shared_eye: 1.0,
            shadow: 1.8,
            softness: 1.2,
            clear: [0.0; 4],
            ..Scene::default()
        };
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
        out.scroll = self.scroll.value;
        gpu.next = 1 - slot;
        match slint::Image::try_from(texture) {
            Ok(image) => out.image = Some(image),
            Err(e) => log::error!("3D books: {e}"),
        }
        self.live.record(now, started.elapsed());
        out.again = true;
        // Judged once every cover is in (loading them is not the pace) and
        // with no book open (a click must not end with the books flat).
        if self.style == Style::Automatic
            && self.forced.is_none()
            && self.hero.is_none()
            && self.covers_arrived >= self.count
            && let Some(gap) = gap
            && let Some(fps) = self.pace.push(gap.as_secs_f32() * 1000.0)
        {
            log::info!("3D books: {fps:.0} fps, too slow; on automatic they lie flat");
            self.slow = Some(fps);
            out.slow = true;
        }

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
    let reduce_motion = theme.get_reduce_motion();
    let spanish = with_state(|s| s.lang.is_spanish()).unwrap_or(true);
    let scale = app.window().scale_factor();
    load_covers(app);
    let frame = SHELF.with(|shelf| shelf.borrow_mut().frame(now, scale, reduce_motion, spanish));
    if let Some(image) = frame.image {
        app.set_shelf_image(image);
        app.set_shelf_scroll(frame.scroll);
    }
    if let Some(stats) = frame.stats {
        app.set_shelf_stats(stats.into());
    }
    if let Some(index) = frame.read {
        // After this frame: the reader grows out of the open book.
        let weak = app.as_weak();
        slint::Timer::single_shot(Duration::from_millis(120), move || {
            if let Some(app) = weak.upgrade() {
                let spread = SHELF.with(|shelf| shelf.borrow().spread(index));
                crate::open_reader(&app, index);
                if let Some(spread) = spread {
                    grow_reader(&app, spread, slint::Image::default());
                }
            }
        });
    }
    if frame.again {
        app.window().request_redraw();
    }
    if frame.slow {
        update_style(app);
    }
}

/// Decides between 3D and flat, from the setting, reduce motion, battery
/// saver, the device and the pace, and shows the one that wins.
pub fn update_style(app: &App) {
    let reduce_motion = app.global::<Theme>().get_reduce_motion();
    let saver = app.get_battery_saver();
    let style = Style::from_index(app.get_shelf_style());
    let (flat, changed) = SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        if shelf.style != style {
            // A new choice: automatic judges the pace afresh.
            shelf.style = style;
            shelf.slow = None;
            shelf.pace.reset();
        }
        let flat = shelf.flat_reason(reduce_motion, saver);
        let changed = flat != shelf.flat;
        shelf.flat = flat;
        if changed && flat.is_none() {
            shelf.dirty = true;
            shelf.last_frame = None;
            shelf.pace.reset();
        }
        if flat.is_some() {
            // An open 3D book closes: back in 3D it is on the shelf again.
            shelf.hero = None;
        }
        (flat, changed)
    });
    app.set_shelf_flat(flat.is_some());
    if flat.is_some() {
        app.set_shelf_hero_open(false);
    }
    if changed {
        log::info!("shelf: {}", flat.map_or("in 3D".to_string(), |f| format!("flat, {f:?}")));
        app.set_shelf_stats("".into());
        update_texts(app);
        app.window().request_redraw();
    }
}

pub fn connect(app: &App) {
    app.set_shelf_enabled(true);
    let real = !app.get_test_library();
    SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        shelf.real = real;
        // The reader's own shelf: every book leans toward the pointer.
        shelf.parallax = real || app.get_shelf_parallax();
        let index = app.get_shelf_count().clamp(0, COUNTS.len() as i32 - 1) as usize;
        shelf.set_count(if real { MOST } else { COUNTS[index] });
        app.set_shelf_flat_books(ModelRc::from(shelf.flat_books.clone()));
        app.set_shelf_ledges(ModelRc::from(shelf.ledges.clone()));
    });
    app.set_shelf_tools(!real);
    sync_layout(app);
    update_style(app);
    update_texts(app);

    let weak = app.as_weak();
    app.on_shelf_scrolled(move |dy| {
        let flat = SHELF.with(|shelf| {
            let mut shelf = shelf.borrow_mut();
            let most = shelf.most_scroll();
            shelf.scroll.target = (shelf.scroll.target + dy).clamp(0.0, most);
            // Flat, the screen moves the books itself.
            shelf.flat.is_some().then_some(shelf.scroll.target)
        });
        if let Some(to) = flat {
            SHELF.with(|shelf| shelf.borrow_mut().scroll.snap());
            if let Some(app) = weak.upgrade() {
                app.set_shelf_scroll(to);
            }
        }
        changed(&weak, |_| {});
    });

    let weak = app.as_weak();
    app.on_shelf_mode_changed(move || {
        if let Some(app) = weak.upgrade() {
            update_style(&app);
        }
    });
    let weak = app.as_weak();
    app.on_shelf_flat_clicked(move |index| {
        if let Some(app) = weak.upgrade() {
            flat_clicked(&app, index.max(0) as usize);
        }
    });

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
            let scroll = shelf.scroll.value;
            click(shelf, book_at(&shelf.layout, [x, y + scroll]));
        });
        sync_hero(&weak);
    });
    let weak = app.as_weak();
    app.on_shelf_area(move |x, y, width, height| {
        changed(&weak, |shelf| {
            shelf.origin = [x, y];
            shelf.area = [width, height];
            shelf.layout = layout(shelf.count, shelf.area);
            let most = shelf.most_scroll();
            shelf.scroll.target = shelf.scroll.target.min(most);
            shelf.scroll.value = shelf.scroll.value.min(most);
            shelf.place_flat_books();
        });
        if let Some(app) = weak.upgrade() {
            sync_layout(&app);
        }
    });
    let weak = app.as_weak();
    app.on_shelf_shown(move |shown| {
        changed(&weak, |shelf| {
            shelf.shown = shown;
            shelf.last_frame = None;
        });
        // Flat books load their covers here: Slint may draw them on the
        // CPU, with no frame notices.
        if let Some(app) = weak.upgrade() {
            load_covers(&app);
        }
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

/// Tells the screen where the ledges are, and how far it scrolls.
fn sync_layout(app: &App) {
    let (span, width, height, scroll) = SHELF.with(|shelf| {
        let shelf = shelf.borrow();
        let ledges: Vec<f32> = shelf.layout.ledges.clone();
        if shelf.ledges.iter().ne(ledges.iter().copied()) {
            shelf.ledges.set_vec(ledges);
        }
        (shelf.layout.span, shelf.layout.width, shelf.layout.height, shelf.scroll.value)
    });
    app.set_shelf_ledge_x(span[0]);
    app.set_shelf_ledge_width(span[1]);
    app.set_shelf_book_width(width);
    app.set_shelf_content_height(height);
    app.set_shelf_scroll(scroll);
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

/// A click on a flat book: it rises, and one the reader can open opens.
fn flat_clicked(app: &App, index: usize) {
    let real = with_state(|s| s.books.get(index).is_some_and(|b| b.is_real())).unwrap_or(false);
    app.set_shelf_flat_opening(index as i32);
    let weak = app.as_weak();
    let wait = if app.global::<Theme>().get_reduce_motion() { 0 } else { 180 };
    slint::Timer::single_shot(Duration::from_millis(wait), move || {
        let Some(app) = weak.upgrade() else { return };
        if real {
            let spot = SHELF.with(|shelf| shelf.borrow().flat_spot(index));
            crate::open_reader(&app, index);
            if let Some((rect, cover)) = spot {
                grow_reader(&app, rect, cover);
            }
        } else {
            app.set_shelf_flat_opening(-1);
        }
    });
}

/// The reader, just opened, grows out of `rect` (x, y, width, height, in
/// logical pixels of the window), where `cover` shows first.
fn grow_reader(app: &App, [x, y, width, height]: [f32; 4], cover: slint::Image) {
    app.invoke_grow_reader(x, y, width, height, cover);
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
    app.set_shelf_flat_opening(-1);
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
        let count = if shelf.real { MOST } else { COUNTS[index] };
        shelf.set_count(count);
    });
    sync_layout(app);
    update_texts(app);
    app.set_shelf_hero_open(false);
    app.set_shelf_flat_hover(-1);
    app.set_shelf_flat_opening(-1);
    load_covers(app);
    app.window().request_redraw();
}

/// Books came or went: the shelf shows the library as it is now.
pub fn library_changed(app: &App) {
    set_count(app, app.get_shelf_count().clamp(0, COUNTS.len() as i32 - 1) as usize);
}

/// The thumbnails are there: covers asked for before can load.
pub fn thumbnails_ready(app: &App) {
    load_covers(app);
    app.window().request_redraw();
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
        if !shelf.covers_wanted || !shelf.shown {
            return None;
        }
        let count = shelf.count;
        let size = cover_size(count);
        if let Some(gpu) = shelf.gpu.as_mut() {
            gpu.renderer.resize_covers(size, count as u32);
        }
        for i in 0..shelf.flat_books.row_count() {
            if let Some(mut row) = shelf.flat_books.row_data(i) {
                row.has_cover = false;
                shelf.flat_books.set_row_data(i, row);
            }
        }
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
        if shelf.generation != generation || index >= shelf.count {
            return None;
        }
        if let Some(gpu) = shelf.gpu.as_mut()
            && (index as u32) < gpu.renderer.cover_layers()
        {
            gpu.renderer.upload_cover(index as u32, &cover);
        }
        if let Some(mut row) = shelf.flat_books.row_data(index) {
            row.cover = flat_cover(&cover);
            row.has_cover = true;
            shelf.flat_books.set_row_data(index, row);
        }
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

/// A cover to lie flat, with the hinge by the spine painted in, as on a
/// hardcover: dark at the spine, a light ridge, then the cover.
fn flat_cover(cover: &CoverImage) -> slint::Image {
    let [w, h] = cover.size();
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(cover.pixels(), w, h);
    let hinge = (w as f32 * 0.08).round().max(1.0) as usize;
    let pixels = buffer.make_mut_slice();
    for x in 0..hinge.min(w as usize) {
        let (light, alpha) = hinge_shade(x as f32 / hinge as f32);
        for p in pixels.iter_mut().skip(x).step_by(w as usize) {
            let over = |c: u8| (f32::from(c) * (1.0 - alpha) + light).round().clamp(0.0, 255.0) as u8;
            (p.r, p.g, p.b) = (over(p.r), over(p.g), over(p.b));
        }
    }
    slint::Image::from_rgba8_premultiplied(buffer)
}

/// The hinge's shade `t` of the way from the spine: white to add
/// (premultiplied, 0 to 255) and how much of the cover it covers.
fn hinge_shade(t: f32) -> (f32, f32) {
    // Black at 22 %, white at 13 % by 45 % of the way, then nothing.
    let (dark, ridge, at) = (0.22, 0.13, 0.45);
    if t < at {
        let k = t / at;
        (255.0 * ridge * k, dark + (ridge - dark) * k)
    } else {
        let k = (t - at) / (1.0 - at);
        (255.0 * ridge * (1.0 - k), ridge * (1.0 - k))
    }
}

/// The texts of the screen, in the current language.
pub fn update_texts(app: &App) {
    let spanish = with_state(|s| s.lang.is_spanish()).unwrap_or(true);
    let (adapter, on_cpu, flat, real, count) = SHELF.with(|shelf| {
        let shelf = shelf.borrow();
        (shelf.adapter.clone(), shelf.on_cpu, shelf.flat, shelf.real, shelf.count)
    });
    let t = |es: &str, en: &str| if spanish { es.to_string() } else { en.to_string() };
    if real {
        // The reader's shelf: how many books, and why they lie flat only
        // when the reader did not choose it.
        let books = match (count, spanish) {
            (0, _) => String::new(),
            (1, true) => "1 libro".to_string(),
            (1, false) => "1 book".to_string(),
            (n, true) => format!("{n} libros"),
            (n, false) => format!("{n} books"),
        };
        let why = match flat {
            Some(Flat::NoGpu) => {
                t("planos: no hay placa de video disponible", "flat: no graphics card available")
            }
            Some(Flat::Slow(_)) => t("planos: en 3D iban lentos", "flat: they ran slow in 3D"),
            Some(Flat::BatterySaver) => t("planos mientras ahorra batería", "flat while saving battery"),
            _ => String::new(),
        };
        let subtitle = [books, why].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        app.set_shelf_subtitle(subtitle.into());
        return;
    }
    let subtitle = match flat {
        None if on_cpu => format!(
            "{adapter} · {}",
            t("sin placa de video: dibuja el procesador", "no graphics card: the processor draws")
        ),
        None => adapter,
        Some(Flat::NoGpu) => t(
            "Planos: esta computadora no le da a la app una placa de video con Vulkan o Direct3D 12",
            "Flat: this computer gives the app no graphics card with Vulkan or Direct3D 12",
        ),
        Some(Flat::ReduceMotion) => {
            t("Planos: «Reducir movimiento» está activado", "Flat: reduce motion is on")
        }
        Some(Flat::BatterySaver) => {
            t("Planos: la computadora está ahorrando batería", "Flat: the computer is saving battery")
        }
        Some(Flat::Chosen) => t("Planos, como pediste en Ajustes", "Flat, as chosen in Settings"),
        Some(Flat::Measured) => t("Planos, para medirlos", "Flat, to measure them"),
        Some(Flat::Slow(fps)) => {
            let fps = decimal(f64::from(fps), 0, spanish);
            if spanish {
                format!("Planos: en 3D iban lentos ({fps} fps). En Ajustes podés elegir 3D.")
            } else {
                format!("Flat: in 3D they ran slow ({fps} fps). Settings can choose 3D.")
            }
        }
    };
    app.set_shelf_subtitle(subtitle.into());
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

/// Moves the pointer to `(x, y)`, as parts of the area: 0 to 1. Over flat
/// books, the one under it rises.
pub fn point_at(app: &App, x: f32, y: f32) {
    changed(&app.as_weak(), |shelf| shelf.pointer = Some([x * shelf.area[0], y * shelf.area[1]]));
    let hovered = SHELF.with(|shelf| {
        let shelf = shelf.borrow();
        shelf.flat.and(shelf.pointer).and_then(|p| book_at(&shelf.layout, p))
    });
    app.set_shelf_flat_hover(hovered.map_or(-1, |i| i as i32));
}

/// The measurements show the books flat (`Some(true)`) or in 3D
/// (`Some(false)`); `None` gives the choice back to the settings.
pub fn measure_as(app: &App, flat: Option<bool>) {
    SHELF.with(|shelf| {
        let mut shelf = shelf.borrow_mut();
        shelf.forced = flat;
        shelf.pace.reset();
    });
    update_style(app);
}

/// The flat book the measurements point at.
pub fn hover_flat(app: &App, index: Option<usize>) {
    app.set_shelf_flat_hover(index.map_or(-1, |i| i as i32));
}

pub fn set_parallax(app: &App, on: bool) {
    app.set_shelf_parallax(on);
    changed(&app.as_weak(), |shelf| shelf.parallax = on);
}

pub fn pointer_away(app: &App) {
    changed(&app.as_weak(), |shelf| shelf.pointer = None);
    app.set_shelf_flat_hover(-1);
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
    fn the_rows_fit_the_width_and_scroll_when_tall() {
        for (count, area) in [
            (12, [900.0, 600.0]),
            (30, [900.0, 600.0]),
            (100, [1200.0, 800.0]),
            (12, [360.0, 640.0]),
            (200, [900.0, 600.0]),
        ] {
            let l = layout(count, area);
            assert_eq!(l.centers.len(), count);
            assert!(l.height >= area[1], "{count} {area:?}");
            for c in &l.centers {
                assert!(
                    c[0] - l.width / 2.0 >= 0.0 && c[0] + l.width / 2.0 <= area[0],
                    "{count} {area:?} {c:?}"
                );
                assert!(
                    c[1] - l.width * 0.75 >= 0.0 && c[1] + l.width * 0.75 <= l.height,
                    "{count} {area:?} {c:?}"
                );
                // Every book stands on a ledge.
                assert!(l.ledges.iter().any(|y| (y - (c[1] + l.width * 0.75)).abs() < 0.01));
            }
            // Books never get tiny: the shelf scrolls instead.
            assert!(l.width >= SMALLEST.min(area[0] / 2.6) - 0.01, "{count} {area:?} {}", l.width);
        }
        // A few books fit at once; many scroll.
        assert_eq!(layout(12, [900.0, 600.0]).height, 600.0);
        assert!(layout(200, [900.0, 600.0]).height > 600.0);
    }

    #[test]
    fn a_point_finds_its_book() {
        let l = layout(12, [900.0, 600.0]);
        assert_eq!(book_at(&l, l.centers[5]), Some(5));
        assert_eq!(book_at(&l, [1.0, 1.0]), None);
    }

    #[test]
    fn slow_frames_lay_the_books_flat() {
        let mut pace = Pace::default();
        // Smooth, with a few hitches: still 3D.
        for i in 0..Pace::FRAMES {
            let ms = if i % 10 == 0 { 50.0 } else { 16.7 };
            assert_eq!(pace.push(ms), None);
        }
        assert_eq!(pace.intervals.len(), 0, "judged and started over");
        // Mostly late: flat, with the rate it ran at.
        let mut verdict = None;
        for i in 0..Pace::FRAMES {
            verdict = pace.push(if i % 4 == 0 { 16.7 } else { 33.3 });
        }
        let fps = verdict.expect("too slow");
        assert!((fps - 30.0).abs() < 0.5, "{fps}");
        assert!(too_slow(33.3) && !too_slow(16.7));
    }

    #[test]
    fn reduce_motion_battery_saver_and_the_setting_lay_the_books_flat() {
        use Style::{Automatic, Flat as Flat_, ThreeD};
        let slow = Some(30.0);
        assert_eq!(flat_reason(false, false, false, ThreeD, None), Some(Flat::NoGpu));
        assert_eq!(flat_reason(true, false, false, ThreeD, slow), None, "3D chosen: slow does not matter");
        assert_eq!(flat_reason(true, true, false, ThreeD, None), Some(Flat::ReduceMotion));
        assert_eq!(flat_reason(true, false, true, ThreeD, None), Some(Flat::BatterySaver));
        assert_eq!(flat_reason(true, false, false, Automatic, None), None);
        assert_eq!(flat_reason(true, false, false, Automatic, slow), Some(Flat::Slow(30.0)));
        assert_eq!(flat_reason(true, false, false, Flat_, None), Some(Flat::Chosen));
    }

    #[test]
    fn the_hinge_darkens_the_spine_and_fades_into_the_cover() {
        let (light, alpha) = hinge_shade(0.0);
        assert_eq!(light, 0.0);
        assert!((alpha - 0.22).abs() < 1e-6);
        let (light, alpha) = hinge_shade(0.45);
        assert!((light - 255.0 * 0.13).abs() < 1e-3 && (alpha - 0.13).abs() < 1e-6);
        let (light, alpha) = hinge_shade(1.0);
        assert!(light.abs() < 1e-3 && alpha.abs() < 1e-6);
        // On a mid-gray cover: darker at the spine, lighter on the ridge.
        let cover = CoverImage::solid([128, 128, 128], [100, 150]);
        let image = flat_cover(&cover);
        let buffer = image.to_rgba8().expect("pixels");
        let row = &buffer.as_slice()[..100];
        assert!(row[0].r < 110, "{:?}", row[0]);
        assert!(row[3].r > 128, "{:?}", row[3]);
        assert_eq!(row[50].r, 128);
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
