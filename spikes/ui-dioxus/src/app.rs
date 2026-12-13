//! The screens' state, in Dioxus signals, the root component that lays
//! them out, and what the screens do: open a book's page with the cover
//! flying to it, read, go back, and follow the system's colors.

use std::rc::Rc;
use std::time::Duration;

use colophon_spike_ui::accent::SystemColors;
use colophon_spike_ui::catalog::LIBRARY_SIZE;
use colophon_spike_ui::pages::settings_for;
use colophon_spike_ui::strings::Lang;
use colophon_spike_ui::theme::{self, Mode, ReadingTheme, Scheme};
use colophon_spike_ui::worker::PageCommand;
use dioxus_native::prelude::dioxus_html::geometry::PixelsVector2D;
use dioxus_native::prelude::dioxus_vdom::{Runtime, Task, current_scope_id};
use dioxus_native::prelude::*;
use dioxus_native::winit::event::{ElementState, WindowEvent};
use dioxus_native::{ColorScheme, use_back_button, use_color_scheme, use_window, use_window_event};
use futures_util::StreamExt;

use crate::page::PageImage;
use crate::screens::{Detail, EmptyPane, HeroCover, Library, Navigation, Reader, Results, SettingsScreen};
use crate::{Message, books, timer, with_state};

const CSS: &str = include_str!("style.css");

/// The navigation rail's width and the navigation bar's height.
pub const RAIL: f64 = 80.0;
pub const BAR: f64 = 80.0;
/// The library's title and subtitle above the grid.
pub const LIBRARY_HEADER: f64 = 84.0;
/// The cover transition and the page turn.
pub const HERO_TIME: Duration = Duration::from_millis(300);
pub const TURN_TIME: Duration = Duration::from_millis(250);

/// The screens' state. Every field is a signal, so the struct is `Copy`
/// and goes everywhere through the context.
#[derive(Clone, Copy)]
pub(crate) struct Ui {
    /// The root component, which owns the signals and the tasks that must
    /// outlive the screen that started them.
    pub scope: ScopeId,
    /// The window in CSS px, its scale and the system bars' insets: left,
    /// top, right and bottom.
    pub window: Signal<(f64, f64)>,
    pub scale: Signal<f64>,
    pub insets: Signal<[f64; 4]>,
    pub tab: Signal<usize>,
    pub lang: Signal<Lang>,

    pub covers_ready: Signal<bool>,
    pub covers_made: Signal<usize>,
    /// The grid's scroll offset, from its scroll events.
    pub scroll: Signal<f64>,
    pub grid: Signal<Option<Rc<MountedData>>>,

    pub selected: Signal<Option<usize>>,
    pub hero: Signal<Option<Hero>>,
    pub hero_task: Signal<Option<Task>>,
    /// A cover's schemes, light and dark, once made.
    pub cover_scheme: Signal<Option<(usize, Scheme, Scheme)>>,

    pub reading: Signal<Option<usize>>,
    pub pages: Signal<Pages>,
    pub reader_title: Signal<String>,
    pub location: Signal<Option<(usize, usize, usize, usize)>>,
    pub progress: Signal<f32>,
    pub chrome: Signal<bool>,

    pub name: Signal<String>,
    pub name_field: Signal<Option<Rc<MountedData>>>,
    /// 0 follows the system, 1 is light and 2 dark.
    pub mode: Signal<usize>,
    pub system_color: Signal<bool>,
    pub cover_colors: Signal<bool>,
    pub reduce_motion: Signal<bool>,
    /// The system asks for less motion (Android: animations off).
    pub system_reduce: Signal<bool>,
    pub reading_theme: Signal<usize>,
    /// 0 slides, 1 changes the page at once.
    pub page_turn: Signal<usize>,
    pub font_size: Signal<f32>,
    pub colors: Signal<SystemColors>,

    /// Measurements done, to show their results.
    pub measured: Signal<u32>,
    pub measuring: Signal<bool>,
    pub status: Signal<String>,
}

impl Ui {
    fn new() -> Self {
        let (colors, window) = with_state(|s| (s.launch_colors, s.window)).unwrap_or_default();
        Ui {
            scope: current_scope_id(),
            window: Signal::new(window),
            scale: Signal::new(1.0),
            insets: Signal::new([0.0; 4]),
            tab: Signal::new(0),
            lang: Signal::new(Lang::Es),
            covers_ready: Signal::new(false),
            covers_made: Signal::new(0),
            scroll: Signal::new(0.0),
            grid: Signal::new(None),
            selected: Signal::new(None),
            hero: Signal::new(None),
            hero_task: Signal::new(None),
            cover_scheme: Signal::new(None),
            reading: Signal::new(None),
            pages: Signal::new(Pages::default()),
            reader_title: Signal::new(String::new()),
            location: Signal::new(None),
            progress: Signal::new(0.0),
            chrome: Signal::new(true),
            name: Signal::new(String::new()),
            name_field: Signal::new(None),
            mode: Signal::new(0),
            system_color: Signal::new(true),
            cover_colors: Signal::new(true),
            reduce_motion: Signal::new(false),
            system_reduce: Signal::new(false),
            reading_theme: Signal::new(0),
            page_turn: Signal::new(0),
            font_size: Signal::new(18.0),
            colors: Signal::new(colors),
            measured: Signal::new(0),
            measuring: Signal::new(false),
            status: Signal::new(String::new()),
        }
    }

    /// The window's layout, after Material 3's width classes.
    pub fn layout(&self) -> Layout {
        Layout::new(self.window.cloned(), self.insets.cloned())
    }

    /// Runs `future` as a task of the root component.
    pub fn spawn(&self, future: impl Future<Output = ()> + 'static) -> Task {
        Runtime::current().in_scope(self.scope, || spawn(future))
    }

    /// No animations: the user's choice or the system's.
    pub fn still(&self) -> bool {
        self.reduce_motion.cloned() || self.system_reduce.cloned()
    }
}

/// A rectangle in CSS px.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn css(&self) -> String {
        format!("left: {}px; top: {}px; width: {}px; height: {}px;", self.x, self.y, self.w, self.h)
    }
}

/// Where the big blocks go, as in the Slint app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub width: f64,
    pub height: f64,
    pub insets: [f64; 4],
    /// Under 600 px: a bar at the bottom. From 840 px: the book's page in a
    /// pane beside the grid.
    pub compact: bool,
    pub expanded: bool,
    /// Beside the navigation, inside the system bars.
    pub content: Rect,
    pub pane_width: f64,
}

impl Layout {
    pub fn new((width, height): (f64, f64), insets: [f64; 4]) -> Self {
        let [left, top, right, bottom] = insets;
        let compact = width < 600.0;
        let x = if compact { left } else { RAIL + left };
        let content = Rect {
            x,
            y: top,
            w: (width - x - right).max(0.0),
            h: (height - top - if compact { BAR } else { 0.0 } - bottom).max(0.0),
        };
        Layout {
            width,
            height,
            insets,
            compact,
            expanded: width >= 840.0,
            content,
            pane_width: (width * 0.4).min(400.0),
        }
    }

    pub fn library_width(&self) -> f64 {
        if self.expanded { self.content.w - self.pane_width } else { self.content.w }
    }

    /// The book's page: a pane at the right of the content, or the whole
    /// window.
    pub fn detail(&self) -> Rect {
        if self.expanded {
            Rect {
                x: self.content.x + self.content.w - self.pane_width,
                y: self.content.y,
                w: self.pane_width,
                h: self.content.h,
            }
        } else {
            Rect { x: 0.0, y: 0.0, w: self.width, h: self.height }
        }
    }

    /// The cover's size on the book's page.
    pub fn detail_cover_width(&self) -> f64 {
        if self.expanded {
            (180.0_f64).min((self.pane_width - 48.0) * 0.42)
        } else {
            let inner = self.width - self.insets[0] - self.insets[2];
            (220.0_f64).min((inner - 48.0) * 0.42)
        }
    }

    /// Where the cover lands on the book's page, in the window.
    pub fn detail_cover(&self) -> Rect {
        let w = self.detail_cover_width();
        Rect { x: self.insets[0] + 24.0, y: self.insets[1] + 64.0 + 16.0, w, h: w * 1.5 }
    }

    pub fn grid(&self) -> Grid {
        Grid::new(self)
    }
}

/// The library's grid: its columns and rows, as in the Slint app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Grid {
    pub pad: f64,
    pub gap: f64,
    pub columns: usize,
    pub rows: usize,
    pub cell_width: f64,
    pub cover_height: f64,
    pub pitch: f64,
    /// The scrolling area, in the window.
    pub area: Rect,
}

impl Grid {
    fn new(layout: &Layout) -> Self {
        let width = layout.library_width();
        let compact = width < 600.0;
        let pad = if compact { 16.0 } else { 24.0 };
        let gap = if compact { 12.0 } else { 20.0 };
        let min_cell = if compact { 100.0 } else { 132.0 };
        let columns = (((width - 2.0 * pad + gap) / (min_cell + gap)).floor() as usize).max(2);
        let cell_width = ((width - 2.0 * pad - (columns - 1) as f64 * gap) / columns as f64).max(1.0);
        let cover_height = cell_width * 1.5;
        let pitch = cover_height + 48.0 + gap;
        Grid {
            pad,
            gap,
            columns,
            rows: LIBRARY_SIZE.div_ceil(columns),
            cell_width,
            cover_height,
            pitch,
            area: Rect {
                x: layout.content.x,
                y: layout.content.y + LIBRARY_HEADER,
                w: width,
                h: (layout.content.h - LIBRARY_HEADER).max(0.0),
            },
        }
    }

    /// A cell's corner in the scrolling content.
    pub fn cell(&self, index: usize) -> (f64, f64) {
        let (row, column) = (index / self.columns, index % self.columns);
        (self.pad + column as f64 * (self.cell_width + self.gap), row as f64 * self.pitch + self.gap / 2.0)
    }

    pub fn content_height(&self) -> f64 {
        self.rows as f64 * self.pitch
    }

    pub fn max_scroll(&self) -> f64 {
        (self.content_height() - self.area.h).max(0.0)
    }

    /// The rows on screen at `scroll`, with one more on each side.
    pub fn visible_rows(&self, scroll: f64) -> std::ops::Range<usize> {
        let first = (scroll / self.pitch).floor().max(0.0) as usize;
        let last = ((scroll + self.area.h) / self.pitch).ceil().max(0.0) as usize;
        first.saturating_sub(1)..(last + 1).min(self.rows)
    }

    /// A cover in the window, at `scroll`.
    pub fn cover(&self, index: usize, scroll: f64) -> Rect {
        let (x, y) = self.cell(index);
        Rect { x: self.area.x + x, y: self.area.y + y - scroll, w: self.cell_width, h: self.cover_height }
    }
}

/// A cover flying between the grid and the book's page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Hero {
    pub book: usize,
    pub from: Rect,
    pub to: Rect,
    pub opening: bool,
    /// Second step: the transition runs to the other end.
    pub moving: bool,
}

impl Hero {
    /// Where the cover is drawn now: at its end on the book's page, moved
    /// back to the grid by a transform while it is there.
    pub fn at_grid(&self) -> bool {
        self.opening != self.moving
    }

    /// The book's page, fading in or out with the flight.
    pub fn detail_opacity(&self) -> f64 {
        if self.at_grid() { 0.0 } else { 1.0 }
    }
}

/// The reader's pages: the one shown and, while a slide runs, the one it
/// replaces. Each has a number, which keys its element.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Pages {
    pub current: Option<(u64, PageImage)>,
    pub previous: Option<(u64, PageImage)>,
    pub forward: bool,
    pub sliding: bool,
    pub count: u64,
}

pub(crate) fn root() -> Element {
    let ui = use_context_provider(Ui::new);
    use_hook(move || start(ui));
    let window = use_window();
    use_hook(move || {
        let size = window.surface_size();
        refresh_window(ui, size.width, size.height, window.scale_factor());
    });
    use_window_event(move |event, _| on_window_event(ui, event));
    use_back_button(move || {
        if !go_back(ui) {
            crate::leave();
        }
    });
    use_reading_settings(ui);

    let os_scheme = use_color_scheme();
    let dark = use_memo(move || match ui.mode.cloned() {
        1 => false,
        2 => true,
        _ => ui.colors.read().prefers_dark.unwrap_or(*os_scheme.read() == ColorScheme::Dark),
    });
    let scheme = use_memo(move || {
        let seed = match ui.colors.read().accent {
            Some(accent) if ui.system_color.cloned() => accent,
            _ => theme::DEFAULT_SEED,
        };
        Scheme::from_seed(seed, if dark() { Mode::Dark } else { Mode::Light })
    });
    // The book's page in its cover's colors, once they are made.
    let detail_scheme = use_memo(move || match *ui.cover_scheme.read() {
        Some((book, light, dark_scheme))
            if ui.cover_colors.cloned() && Some(book) == ui.selected.cloned() =>
        {
            if dark() {
                dark_scheme
            } else {
                light
            }
        }
        _ => scheme(),
    });

    let layout = ui.layout();
    let tab = ui.tab.cloned();
    let selected = ui.selected.cloned();
    let reading = ui.reading.cloned().is_some();
    let hero = ui.hero.cloned();
    let lang = ui.lang.cloned();
    let detail_shown = selected.is_some() && (!layout.expanded || tab == 0);
    let empty_pane = layout.expanded && tab == 0 && selected.is_none();

    rsx! {
        style { {CSS} }
        div {
            class: "app",
            lang: lang.tag(),
            style: "{variables(&scheme())} width: {layout.width}px; height: {layout.height}px;",
            Library { layout }
            if empty_pane {
                EmptyPane { rect: layout.detail() }
            }
            SettingsScreen { layout }
            Results { layout }
            Navigation { layout, scheme: scheme() }
            if detail_shown {
                if let Some(book) = selected {
                    Detail {
                        book,
                        layout,
                        scheme: detail_scheme(),
                        hero,
                    }
                }
            }
            if let Some(hero) = hero {
                HeroCover { hero }
            }
            if reading {
                Reader { layout }
            }
        }
    }
}

/// The scheme's colors as CSS custom properties.
pub(crate) fn variables(s: &Scheme) -> String {
    let roles = [
        ("primary", s.primary),
        ("on-primary", s.on_primary),
        ("primary-container", s.primary_container),
        ("on-primary-container", s.on_primary_container),
        ("secondary-container", s.secondary_container),
        ("on-secondary-container", s.on_secondary_container),
        ("surface", s.surface),
        ("on-surface", s.on_surface),
        ("on-surface-variant", s.on_surface_variant),
        ("surface-container-low", s.surface_container_low),
        ("surface-container", s.surface_container),
        ("surface-container-high", s.surface_container_high),
        ("surface-container-highest", s.surface_container_highest),
        ("outline", s.outline),
        ("outline-variant", s.outline_variant),
    ];
    let mut css = String::with_capacity(roles.len() * 40);
    for (name, color) in roles {
        css.push_str("--");
        css.push_str(name);
        css.push_str(": ");
        css.push_str(&color.css());
        css.push_str("; ");
    }
    css
}

/// At the start: the messages from other threads, and the measurements when
/// the app runs on its own.
fn start(ui: Ui) {
    if let Some(mut messages) = crate::take_messages() {
        spawn(async move {
            while let Some(message) = messages.next().await {
                handle(ui, message);
            }
        });
    }
    if colophon_spike_ui::device::autorun().is_some() {
        spawn(async move {
            timer::sleep(Duration::from_millis(1500)).await;
            crate::bench::start(ui);
        });
    }
    #[cfg(target_os = "android")]
    refresh_android(ui);
}

fn handle(mut ui: Ui, message: Message) {
    match message {
        Message::Thumbnails(done) => ui.covers_made.set(done),
        Message::ThumbnailsMade(Ok(report)) => {
            log::info!(
                "thumbnails: {} made in {:?}, {} already there, {} failed",
                report.made,
                report.elapsed,
                report.already_there,
                report.failed
            );
            with_state(|s| s.report.thumbnails = Some(report));
            ui.covers_ready.set(true);
        }
        Message::ThumbnailsMade(Err(e)) => log::error!("thumbnails: {e}"),
        Message::Page(event) => {
            with_state(|s| {
                s.pages_painted += 1;
                if s.measuring {
                    s.report.page_latency.push(ms(event.latency));
                }
            });
            // A page for a book closed since is of no use.
            if ui.reading.peek().is_none() {
                return;
            }
            let image = PageImage::new(event.image);
            let slide = event.forward.is_some() && ui.page_turn.cloned() == 0 && !ui.still();
            let mut pages = ui.pages.write();
            pages.count += 1;
            let number = pages.count;
            pages.previous = if slide { pages.current.take() } else { None };
            pages.current = Some((number, image));
            pages.forward = event.forward.unwrap_or(true);
            pages.sliding = slide;
            drop(pages);
            ui.reader_title.set(event.title);
            ui.location.set(Some(event.location));
            ui.progress.set(event.progress);
            if slide {
                // The page slid out is of no use once the slide ends.
                ui.spawn(async move {
                    timer::sleep(TURN_TIME + Duration::from_millis(30)).await;
                    let mut pages = ui.pages;
                    if pages.peek().count == number {
                        let mut pages = pages.write();
                        pages.previous = None;
                        pages.sliding = false;
                    }
                });
            }
        }
        Message::PageError(error) => log::error!("pages: {error}"),
        Message::CoverScheme { book, light, dark, elapsed } => {
            with_state(|s| s.report.cover_theme.push(ms(elapsed)));
            if ui.selected.cloned() == Some(book) {
                ui.cover_scheme.set(Some((book, light, dark)));
            }
        }
        Message::SystemColors(colors) => ui.colors.set(colors),
    }
}

fn on_window_event(ui: Ui, event: &WindowEvent) {
    match event {
        WindowEvent::SurfaceResized(size) => {
            let scale = ui.scale.cloned();
            refresh_window(ui, size.width, size.height, scale);
        }
        WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
            let (width, height) = ui.window.cloned();
            let old = ui.scale.cloned();
            refresh_window(ui, (width * old).round() as u32, (height * old).round() as u32, *scale_factor);
            // Android sends this on every configuration change: night
            // mode, the wallpaper's colors, the animations.
            #[cfg(target_os = "android")]
            refresh_android(ui);
        }
        WindowEvent::Focused(true) => {
            #[cfg(target_os = "android")]
            refresh_android(ui);
        }
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
            on_key(ui, &event.logical_key);
        }
        _ => {}
    }
}

/// Keys for the whole window: Escape goes back, the arrows turn pages and
/// F5 measures.
fn on_key(ui: Ui, key: &dioxus_native::winit::keyboard::Key) {
    use dioxus_native::winit::keyboard::{Key, NamedKey};
    match key {
        Key::Named(NamedKey::Escape) => {
            go_back(ui);
        }
        Key::Named(NamedKey::F5) => crate::bench::start(ui),
        Key::Named(NamedKey::ArrowRight | NamedKey::PageDown) if ui.reading.cloned().is_some() => {
            turn_page(ui, true);
        }
        Key::Character(c) if c.as_str() == " " && ui.reading.cloned().is_some() => turn_page(ui, true),
        Key::Named(NamedKey::ArrowLeft | NamedKey::PageUp) if ui.reading.cloned().is_some() => {
            turn_page(ui, false)
        }
        _ => {}
    }
}

/// The window's size in physical pixels and its scale.
fn refresh_window(mut ui: Ui, width: u32, height: u32, scale: f64) {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let size = (f64::from(width) / scale, f64::from(height) / scale);
    if ui.window.cloned() != size {
        ui.window.set(size);
    }
    if ui.scale.cloned() != scale {
        ui.scale.set(scale);
    }
    #[cfg(target_os = "android")]
    {
        let insets = crate::android::insets(width, height).map(|v| f64::from(v) / scale);
        if ui.insets.cloned() != insets {
            ui.insets.set(insets);
        }
        // The content rectangle can come a moment after the new size.
        ui.spawn(async move {
            timer::sleep(Duration::from_millis(300)).await;
            let scale = ui.scale.cloned();
            let (w, h) = ui.window.cloned();
            let insets = crate::android::insets((w * scale).round() as u32, (h * scale).round() as u32)
                .map(|v| f64::from(v) / scale);
            let mut signal = ui.insets;
            if signal.cloned() != insets {
                signal.set(insets);
            }
        });
    }
}

/// What winit does not pass on, on Android: night mode, the accent color
/// and whether animations are off.
#[cfg(target_os = "android")]
fn refresh_android(mut ui: Ui) {
    let colors = crate::android::colors();
    if ui.colors.cloned() != colors {
        log::info!("system colors {colors:?}");
        ui.colors.set(colors);
    }
    let still = crate::android::animations_off();
    if ui.system_reduce.cloned() != still {
        log::info!("system animations off: {still}");
        ui.system_reduce.set(still);
    }
}

/// Opens a book's page, with its cover flying from the grid unless the
/// page is a pane or there is no motion.
pub(crate) fn open_book(mut ui: Ui, book: usize) {
    let layout = ui.layout();
    cancel_hero(ui);
    ui.selected.set(Some(book));
    crate::cover_scheme(book);
    if layout.expanded || ui.still() || ui.tab.cloned() != 0 {
        ui.hero.set(None);
        return;
    }
    let from = layout.grid().cover(book, ui.scroll.cloned());
    let to = layout.detail_cover();
    fly(ui, Hero { book, from, to, opening: true, moving: false });
}

/// Closes the book's page, the cover flying back to the grid if it is
/// there.
pub(crate) fn close_book(mut ui: Ui) {
    let Some(book) = ui.selected.cloned() else { return };
    let layout = ui.layout();
    cancel_hero(ui);
    if layout.expanded || ui.still() || ui.tab.cloned() != 0 {
        ui.hero.set(None);
        ui.selected.set(None);
        return;
    }
    let from = layout.grid().cover(book, ui.scroll.cloned());
    let to = layout.detail_cover();
    fly(ui, Hero { book, from, to, opening: false, moving: false });
}

fn cancel_hero(mut ui: Ui) {
    if let Some(task) = ui.hero_task.cloned() {
        task.cancel();
        ui.hero_task.set(None);
    }
}

/// The flight: drawn at its start, then moved by a CSS transition once that
/// frame is on screen, then gone.
fn fly(mut ui: Ui, hero: Hero) {
    ui.hero.set(Some(hero));
    let task = ui.spawn(async move {
        timer::next_frame_or(Duration::from_millis(100)).await;
        ui.hero.set(Some(Hero { moving: true, ..hero }));
        timer::sleep(HERO_TIME + Duration::from_millis(20)).await;
        ui.hero.set(None);
        if !hero.opening {
            ui.selected.set(None);
        }
        ui.hero_task.set(None);
    });
    ui.hero_task.set(Some(task));
}

/// Opens the reader on a book of the corpus.
pub(crate) fn read(mut ui: Ui, book: usize) {
    let Some(path) = books().get(book).and_then(|b| b.epub()).map(std::path::Path::to_path_buf) else {
        return;
    };
    ui.pages.set(Pages::default());
    ui.reader_title.set(books()[book].title.clone());
    ui.location.set(None);
    ui.progress.set(0.0);
    ui.chrome.set(true);
    ui.reading.set(Some(book));
    let settings = reading_settings(ui);
    with_state(|s| {
        s.page_settings = Some(settings.clone());
        s.pages.send(PageCommand::Open { path, settings, at: None, spread: false });
    });
}

pub(crate) fn close_reader(mut ui: Ui) {
    ui.reading.set(None);
    ui.pages.set(Pages::default());
    with_state(|s| {
        s.page_settings = None;
        s.pages.send(PageCommand::Close);
    });
}

pub(crate) fn turn_page(ui: Ui, forward: bool) {
    if ui.reading.peek().is_some() {
        with_state(|s| s.pages.send(PageCommand::Turn(forward)));
    }
}

/// The reader's typography for its page area, in the current settings.
fn reading_settings(ui: Ui) -> colophon_spike_ui::Settings {
    let layout = ui.layout();
    let width = layout.width.max(200.0) as f32;
    let height = (layout.height - layout.insets[1] - layout.insets[3]).max(200.0) as f32;
    let theme = ReadingTheme::ALL[ui.reading_theme.cloned().min(4)];
    settings_for(width, height, ui.scale.cloned() as f32, ui.font_size.cloned(), theme)
}

/// Lays the book out again when the page area or the typography change.
fn use_reading_settings(ui: Ui) {
    use_effect(move || {
        if ui.reading.read().is_none() {
            return;
        }
        let settings = reading_settings(ui);
        with_state(|s| {
            if s.page_settings.as_ref() != Some(&settings) {
                s.page_settings = Some(settings.clone());
                s.pages.send(PageCommand::Settings(settings));
            }
        });
    });
}

/// Back (Android) or Escape: closes what is open; false when nothing is.
pub(crate) fn go_back(mut ui: Ui) -> bool {
    if ui.reading.cloned().is_some() {
        close_reader(ui);
    } else if ui.selected.cloned().is_some() && ui.hero.cloned().is_none_or(|h| h.opening) {
        close_book(ui);
    } else if ui.tab.cloned() != 0 {
        ui.tab.set(0);
    } else {
        return false;
    }
    true
}

/// Scrolls the library's grid to `y`, as a finger would.
pub(crate) async fn scroll_library(ui: Ui, y: f64) {
    let grid = ui.grid.cloned();
    if let Some(grid) = grid {
        let _ = grid.scroll(PixelsVector2D::new(0.0, y), ScrollBehavior::Instant).await;
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
