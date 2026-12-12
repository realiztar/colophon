//! The app without the window system: three screens (measuring, results,
//! reading), input in window pixels, and drawing into an RGBA frame as large
//! as the window. The shell (desktop or Android) and the headless mode drive
//! it the same way.

use std::sync::Arc;
use std::time::Instant;

use blitz_dom::FontContext;
use colophon_epub::Book;
use colophon_layout::{Settings, Theme};

use crate::bench::{self, BenchEvent, BookSource, Report};
use crate::platform::{DeviceInfo, ms};
use crate::reader::Reader;
use crate::view::{STYLE, View, escape};

/// Delivers benchmark events to the event loop, waking it up.
pub type Notify = Arc<dyn Fn(BenchEvent) + Send + Sync>;

/// What the user did. Positions are in window (device) pixels.
#[derive(Debug, Clone)]
pub enum Input {
    Tap {
        x: f32,
        y: f32,
    },
    /// A finished horizontal swipe; positive `dx` goes right.
    Swipe {
        dx: f32,
    },
    /// Positive `dy` shows what is further down.
    Scroll {
        dy: f32,
    },
    Command(Command),
    /// A book dropped on the window: read it now.
    Open(BookSource),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Next,
    Previous,
    Bigger,
    Smaller,
    Theme,
    Hyphens,
    Justify,
    Toolbar,
    NextBook,
    /// Read book `n` (from the results screen).
    Read(usize),
    Rerun,
    /// Paint the benchmark's pages with Vello on the GPU.
    Gpu,
    /// Back to the results (Escape, Android's back).
    Back,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Measuring,
    Results,
    Reading,
}

const THEMES: [(Theme, &str); 3] =
    [(Theme::PAPER, "papel"), (Theme::SEPIA, "sepia"), (Theme::NIGHT, "noche")];
const FONT_SIZES: [f32; 9] = [14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 28.0, 32.0, 40.0];

pub struct App {
    fonts: FontContext,
    books: Vec<BookSource>,
    device: DeviceInfo,
    notify: Option<Notify>,
    started: Instant,
    first_frame_ms: Option<f64>,
    width: u32,
    height: u32,
    scale: f32,
    screen: Screen,
    progress: String,
    measuring_since: Instant,
    running: bool,
    report: Option<Report>,
    results: Option<View>,
    /// How far down the results are scrolled, in device pixels.
    scroll: f32,
    reader: Option<Reader>,
    book: usize,
    toolbar: Option<View>,
    show_toolbar: bool,
    font_size: usize,
    theme: usize,
    hyphenate: bool,
    justify: bool,
    message: Option<String>,
    frame: Vec<u8>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("screen", &self.screen)
            .field("size", &(self.width, self.height, self.scale))
            .field("books", &self.books.len())
            .finish_non_exhaustive()
    }
}

impl App {
    /// With `notify`, the benchmark starts in a thread as soon as the window
    /// size is known; without it (headless), call [`App::set_report`].
    pub fn new(books: Vec<BookSource>, device: DeviceInfo, notify: Option<Notify>, started: Instant) -> Self {
        let t = Instant::now();
        let fonts = colophon_layout::font_context();
        log::info!("system fonts in {:.0} ms", ms(t));
        Self {
            fonts,
            books,
            device,
            notify,
            started,
            first_frame_ms: None,
            width: 0,
            height: 0,
            scale: 1.0,
            screen: Screen::Measuring,
            progress: "Preparando…".into(),
            measuring_since: Instant::now(),
            running: false,
            report: None,
            results: None,
            scroll: 0.0,
            reader: None,
            book: 0,
            toolbar: None,
            show_toolbar: false,
            font_size: 2,
            theme: 0,
            hyphenate: true,
            justify: true,
            message: None,
            frame: Vec::new(),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        if (width, height, scale) == (self.width, self.height, self.scale) || width == 0 || height == 0 {
            return;
        }
        (self.width, self.height, self.scale) = (width, height, scale);
        self.results = None;
        self.toolbar = None;
        self.apply_settings();
        if self.report.is_none() && !self.running {
            self.start_benchmark();
        }
    }

    /// Reading settings for the current window: the page fills it.
    pub fn settings(&self) -> Settings {
        let base = Settings::default();
        let (width, height) = (self.width as f32 / self.scale, self.height as f32 / self.scale);
        Settings {
            page_width: (width - base.margin_left - base.margin_right).max(120.0),
            page_height: (height - base.margin_top - base.margin_bottom).max(120.0),
            scale: self.scale,
            font_size: FONT_SIZES[self.font_size],
            hyphenate: self.hyphenate,
            justify: self.justify,
            theme: THEMES[self.theme].0,
            ..base
        }
    }

    fn start_benchmark(&mut self) {
        let books = self.books.clone();
        let settings = self.settings();
        let device = self.device.clone();
        self.measure("benchmark", move |notify| {
            let progress = |text: String| notify(BenchEvent::Progress(text));
            let report = bench::run_benchmark(&books, &settings, device, &progress);
            notify(BenchEvent::Done(Box::new(report)));
        });
    }

    #[cfg(feature = "gpu")]
    fn start_gpu(&mut self) {
        let Some(target) = self.report.as_ref().and_then(|report| report.target.clone()) else { return };
        let books = self.books.clone();
        self.measure("gpu", move |notify| {
            let progress = |text: String| notify(BenchEvent::Progress(text));
            notify(BenchEvent::Renderer(bench::measure_gpu(&books, &target, &progress)));
        });
    }

    /// Runs `work` in a thread named `name`, showing its progress meanwhile.
    fn measure(&mut self, name: &str, work: impl FnOnce(&Notify) + Send + 'static) {
        let Some(notify) = self.notify.clone() else { return };
        if self.running {
            return;
        }
        self.running = true;
        self.screen = Screen::Measuring;
        self.progress = "Preparando…".into();
        self.measuring_since = Instant::now();
        let spawned = std::thread::Builder::new()
            .name(name.into())
            // Style and layout recurse over the DOM: deep books need room.
            .stack_size(32 << 20)
            .spawn(move || work(&notify));
        if let Err(e) = spawned {
            self.running = false;
            self.message = Some(format!("No se pudo iniciar la medición: {e}"));
            self.screen = Screen::Results;
        }
    }

    pub fn bench_event(&mut self, event: BenchEvent) {
        match event {
            BenchEvent::Progress(text) => self.progress = text,
            BenchEvent::Done(report) => self.set_report(*report),
            BenchEvent::Renderer(renderer) => {
                log::info!("{}", renderer.summary());
                log::info!("measured: {}", renderer.name);
                self.running = false;
                if let Some(report) = self.report.as_mut() {
                    report.renderers.retain(|r| r.name != renderer.name);
                    report.renderers.push(renderer);
                }
                self.results = None;
                if self.screen == Screen::Measuring {
                    self.screen = Screen::Results;
                }
            }
        }
    }

    /// Whether the app shows its first screen, where going back leaves it.
    pub fn at_root(&self) -> bool {
        self.screen != Screen::Reading
    }

    pub fn set_report(&mut self, report: Report) {
        for line in report.summary() {
            log::info!("{line}");
        }
        log::info!("benchmark done in {:.1} s", report.total_s);
        self.report = Some(report);
        self.running = false;
        self.results = None;
        if self.screen == Screen::Measuring {
            self.screen = Screen::Results;
        }
    }

    pub fn handle(&mut self, input: Input) {
        match input {
            Input::Open(source) => {
                self.books.push(source);
                self.results = None;
                self.open_book(self.books.len() - 1);
            }
            Input::Command(command) => self.command(command),
            Input::Tap { x, y } => match self.screen {
                Screen::Measuring => {}
                Screen::Results => {
                    self.build_results();
                    let action = self.results.as_ref().and_then(|view| view.action_at(x, y + self.scroll));
                    if let Some(action) = action {
                        self.action(&action);
                    }
                }
                Screen::Reading => {
                    self.build_toolbar();
                    let toolbar = self.toolbar.as_ref().filter(|_| self.show_toolbar);
                    if let Some(view) = toolbar.filter(|view| y < view.height() as f32) {
                        if let Some(action) = view.action_at(x, y) {
                            self.action(&action);
                        }
                    } else if x < self.width as f32 / 3.0 {
                        self.command(Command::Previous);
                    } else if x > self.width as f32 * 2.0 / 3.0 {
                        self.command(Command::Next);
                    } else {
                        self.command(Command::Toolbar);
                    }
                }
            },
            Input::Swipe { dx } if self.screen == Screen::Reading => {
                self.command(if dx < 0.0 { Command::Next } else { Command::Previous });
            }
            Input::Swipe { .. } => {}
            Input::Scroll { dy } => {
                if self.screen == Screen::Results {
                    self.build_results();
                    let most = self
                        .results
                        .as_ref()
                        .map_or(0.0, |view| view.height().saturating_sub(self.height) as f32);
                    self.scroll = (self.scroll + dy).clamp(0.0, most);
                }
            }
        }
    }

    /// A button of one of the app's screens, by its `id`.
    fn action(&mut self, id: &str) {
        let command = match id {
            "rerun" => Command::Rerun,
            "back" => Command::Back,
            "smaller" => Command::Smaller,
            "bigger" => Command::Bigger,
            "theme" => Command::Theme,
            "hyphens" => Command::Hyphens,
            "justify" => Command::Justify,
            "next-book" => Command::NextBook,
            "gpu" => Command::Gpu,
            _ => match id.strip_prefix("read-").and_then(|n| n.parse().ok()) {
                Some(book) => Command::Read(book),
                None => return,
            },
        };
        self.command(command);
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Next | Command::Previous => {
                let Some(reader) = self.reader.as_mut() else { return };
                let moved = if command == Command::Next {
                    reader.next(&self.fonts)
                } else {
                    reader.previous(&self.fonts)
                };
                if let Err(e) = moved {
                    self.message = Some(format!("Error al pasar de página: {e}"));
                }
                self.toolbar = None;
            }
            Command::Bigger => {
                self.font_size = (self.font_size + 1).min(FONT_SIZES.len() - 1);
                self.apply_settings();
            }
            Command::Smaller => {
                self.font_size = self.font_size.saturating_sub(1);
                self.apply_settings();
            }
            Command::Theme => {
                self.theme = (self.theme + 1) % THEMES.len();
                self.apply_settings();
            }
            Command::Hyphens => {
                self.hyphenate = !self.hyphenate;
                self.apply_settings();
            }
            Command::Justify => {
                self.justify = !self.justify;
                self.apply_settings();
            }
            Command::Toolbar => {
                if self.screen == Screen::Reading {
                    self.show_toolbar = !self.show_toolbar;
                }
            }
            Command::NextBook => {
                if !self.books.is_empty() {
                    self.open_book((self.book + 1) % self.books.len());
                }
            }
            Command::Read(book) => {
                if book < self.books.len() {
                    self.open_book(book);
                }
            }
            Command::Rerun => {
                if !self.running {
                    self.report = None;
                    self.start_benchmark();
                }
            }
            Command::Gpu => {
                #[cfg(feature = "gpu")]
                self.start_gpu();
            }
            Command::Back => {
                if self.screen == Screen::Reading {
                    self.screen = if self.running { Screen::Measuring } else { Screen::Results };
                }
            }
        }
    }

    fn open_book(&mut self, index: usize) {
        let source = &self.books[index];
        let opened = Book::from_bytes(source.bytes.to_vec()).map_err(|e| e.to_string()).and_then(|book| {
            Reader::open(Arc::new(book), self.settings(), &self.fonts).map_err(|e| e.to_string())
        });
        match opened {
            Ok(reader) => {
                log::info!("opened {}", reader.title);
                self.reader = Some(reader);
                self.book = index;
                self.screen = Screen::Reading;
                self.show_toolbar = false;
                self.toolbar = None;
            }
            Err(e) => {
                log::warn!("could not open {}: {e}", source.name);
                self.message = Some(format!("No se pudo abrir {}: {e}", source.name));
                self.results = None;
            }
        }
    }

    /// Lays the open book out again after a change of settings or window.
    fn apply_settings(&mut self) {
        self.toolbar = None;
        let settings = self.settings();
        if let Some(reader) = self.reader.as_mut()
            && let Err(e) = reader.set_settings(settings, &self.fonts)
        {
            self.message = Some(format!("Error al maquetar: {e}"));
        }
    }

    /// Paints the current screen; RGBA, `width × height`.
    pub fn draw(&mut self) -> &[u8] {
        let (width, height) = (self.width, self.height);
        self.frame.resize(width as usize * height as usize * 4, 0);
        match self.screen {
            Screen::Measuring => {
                let view = View::new(&self.measuring_html(), width, height, self.scale, &self.fonts);
                view.blit(&mut self.frame, 0, 0, height);
            }
            Screen::Results => {
                self.build_results();
                if let Some(view) = &self.results {
                    self.scroll = self.scroll.min(view.height().saturating_sub(height) as f32);
                    view.blit(&mut self.frame, self.scroll as u32, 0, height);
                }
            }
            Screen::Reading => {
                if let Some(reader) = self.reader.as_mut() {
                    let pixels = reader.pixels();
                    let n = self.frame.len().min(pixels.len());
                    self.frame[..n].copy_from_slice(&pixels[..n]);
                }
                self.build_toolbar();
                if let Some(view) = self.toolbar.as_ref().filter(|_| self.show_toolbar) {
                    view.blit(&mut self.frame, 0, 0, view.height().min(height));
                }
            }
        }
        if self.first_frame_ms.is_none() {
            let frame = ms(self.started);
            log::info!("first frame in {frame:.0} ms");
            self.first_frame_ms = Some(frame);
        }
        &self.frame
    }

    /// Lays the results out if they are out of date: before drawing them, and
    /// before a tap or a scroll, which may come first.
    fn build_results(&mut self) {
        if self.results.is_none() {
            let html = self.results_html();
            self.results = Some(View::new(&html, self.width, self.height, self.scale, &self.fonts));
        }
    }

    /// Lays out the reader's toolbar if it shows and is out of date: before
    /// drawing it, and before finding the button under a tap.
    fn build_toolbar(&mut self) {
        if self.show_toolbar && self.toolbar.is_none() && self.reader.is_some() {
            let html = self.toolbar_html();
            self.toolbar = Some(View::new(&html, self.width, 1, self.scale, &self.fonts));
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn measuring_html(&self) -> String {
        let seconds = self.measuring_since.elapsed().as_secs_f64();
        format!(
            r#"<html><head><style>{STYLE}</style></head><body>
<h1>Colophon · prueba A</h1>
<p class="sub">Midiendo el motor de libros en este dispositivo. No toques nada: tarda un par de minutos.</p>
<div class="card"><h2>{progress}</h2><div class="note">{seconds} s · {books} libros</div></div>
</body></html>"#,
            progress = escape(&self.progress),
            seconds = decimal(seconds, 0),
            books = self.books.len(),
        )
    }

    fn toolbar_html(&self) -> String {
        let Some(reader) = &self.reader else { return String::new() };
        let yes_no = |on: bool| if on { "sí" } else { "no" };
        format!(
            r#"<html><head><style>
html, body {{ margin: 0; padding: 0; background: #1b1b1f; color: #e4e2e6; font-family: sans-serif; font-size: 13px; }}
.bar {{ display: flex; gap: 6px; padding: 8px 8px 6px; }}
.b {{ flex: 1; text-align: center; padding: 10px 0; border-radius: 16px; background: #34353b; font-weight: 600; }}
.info {{ padding: 0 12px 4px; color: #c6c6d0; }}
.cfi {{ padding: 0 12px 10px; font-family: monospace; font-size: 11px; color: #a0a0aa; }}
</style></head><body>
<div class="bar"><div class="b" id="back">Salir</div><div class="b" id="smaller">A−</div><div class="b" id="bigger">A+</div><div class="b" id="theme">Tema</div><div class="b" id="hyphens">Guion</div><div class="b" id="justify">Just.</div><div class="b" id="next-book">Libro</div></div>
<div class="info">{title} · {location}</div>
<div class="info">{size} px · tema {theme} · guiones {hyphens} · justificado {justify}</div>
<div class="cfi">{cfi}</div>
</body></html>"#,
            title = escape(&reader.title),
            location = reader.location(),
            size = FONT_SIZES[self.font_size],
            theme = THEMES[self.theme].1,
            hyphens = yes_no(self.hyphenate),
            justify = yes_no(self.justify),
            cfi = escape(&reader.cfi().unwrap_or_default()),
        )
    }

    fn results_html(&self) -> String {
        let mut html =
            format!(r#"<html><head><style>{STYLE}</style></head><body><h1>Colophon · prueba A</h1>"#);
        if let Some(message) = &self.message {
            html += &format!(r#"<div class="card bad">{}</div>"#, escape(message));
        }
        let Some(report) = &self.report else {
            html += r#"<p class="sub">Sin mediciones todavía.</p>"#;
            html += &self.books_html();
            return html + "</body></html>";
        };
        let d = &report.device;
        html += &format!(
            r#"<p class="sub">{model} · {system}<br>{cpu} · {cores} núcleos{memory} · pantalla {w}×{h} px a {scale}×<br>Compilación {build}</p>"#,
            build = escape(option_env!("COLOPHON_BUILD").unwrap_or("de desarrollo")),
            model = escape(&d.model),
            system = escape(&d.system),
            cpu = escape(&d.cpu),
            cores = d.cores,
            memory = d
                .memory_mb
                .map(|mb| format!(" · {} GB de RAM", decimal(mb as f64 / 1024.0, 1)))
                .unwrap_or_default(),
            w = report.screen.0,
            h = report.screen.1,
            scale = decimal(f64::from(report.screen.2), 3),
        );
        html += r#"<div class="buttons"><div class="button" id="read-0">Leer</div><div class="button tonal" id="rerun">Repetir la medición</div></div>"#;

        // The figures the plan sets goals for.
        let first = report.books.iter().find_map(|b| b.first_page.map(|(l, p)| (b, l + p)));
        html += r#"<div class="card"><h2>Resumen</h2>"#;
        if let Some((book, time)) = first {
            html += &row_goal(
                &format!("Primera página, en frío ({})", escape(&book.title)),
                &format!("{} ms", decimal(time, 0)),
                time < 1000.0,
            );
        }
        html += &row("Fuentes del sistema", &format!("{} ms", decimal(report.fonts_ms, 0)));
        if let Some(frame) = self.first_frame_ms {
            html += &row("Primer cuadro de la app", &format!("{} ms", decimal(frame, 0)));
        }
        let errors: usize = report.books.iter().map(|b| b.errors.len()).sum();
        html += &row_goal("Errores o fallos del motor", &errors.to_string(), errors == 0);
        if let Some(peak) = report.peak_memory_kb {
            html += &row("Memoria máxima", &format!("{} MB", decimal(peak as f64 / 1024.0, 0)));
        }
        html += &row("Duración de la medición", &format!("{} s", decimal(report.total_s, 1)));
        html += "</div>";

        // Renderers.
        if !report.renderers.is_empty() {
            html += &format!(
                r#"<div class="card"><h2>Dibujo de páginas</h2><div class="note">{}</div>"#,
                escape(&report.painted)
            );
            for r in &report.renderers {
                html += &renderer_html(r);
            }
            html += r#"<div class="note">Mediana y percentil 95 por página, sin contar la primera. En la GPU incluye copiar la imagen a la memoria.</div>"#;
            if cfg!(feature = "gpu") && !report.renderers.iter().any(|r| r.name == "Vello GPU") {
                html += r#"<div class="buttons"><div class="button tonal" id="gpu">Probar Vello en la GPU</div></div><div class="note">Va aparte porque, si el controlador gráfico del teléfono falla, la app se cierra. Si pasa, avisame: también es un resultado.</div>"#;
            }
            html += "</div>";
        }

        // Books.
        for (i, b) in report.books.iter().enumerate() {
            html += &format!(r#"<div class="card"><h2>{}</h2>"#, escape(&b.title));
            html +=
                &row("Archivo", &format!("{} · {} KB · {}", escape(&b.name), b.size_kb, escape(&b.language)));
            html += &row(
                "Leer el archivo y abrirlo",
                &format!("{} + {} ms", decimal(b.read_ms, 0), decimal(b.open_ms, 0)),
            );
            if let Some((layout, paint)) = b.first_page {
                html += &row_goal(
                    "Primera página (maquetar + dibujar)",
                    &format!("{} + {} ms", decimal(layout, 0), decimal(paint, 0)),
                    layout + paint < 1000.0,
                );
            }
            html += &row(
                "Libro entero",
                &format!(
                    "{} documentos, {} páginas en {} s",
                    b.documents,
                    b.pages,
                    decimal(b.whole_ms / 1000.0, 1)
                ),
            );
            html += &row(
                "Documento más lento",
                &format!("{} ms ({} páginas)", decimal(b.slowest.0, 0), b.slowest.1),
            );
            if let Some(peak) = b.peak_memory_kb {
                html += &row("Memoria máxima hasta acá", &format!("{} MB", decimal(peak as f64 / 1024.0, 0)));
            }
            for error in &b.errors {
                html += &format!(r#"<div class="note bad">{}</div>"#, escape(error));
            }
            html += &format!(
                r#"<div class="buttons"><div class="button tonal" id="read-{i}">Leer este libro</div></div></div>"#
            );
        }
        html += &self.books_html_extra(report.books.len());
        html += r#"<p class="note">En el lector: tocá a la derecha o deslizá para avanzar, a la izquierda para volver, y en el centro para el menú (tamaño, tema, guiones, justificado). Al cambiar la letra, la página sigue empezando por el mismo texto.</p>"#;
        html + "</body></html>"
    }

    /// The books, before any measurement.
    fn books_html(&self) -> String {
        self.books_html_extra(0)
    }

    /// Books added after the measurement (dropped on the window), from `from`.
    fn books_html_extra(&self, from: usize) -> String {
        let mut html = String::new();
        for (i, book) in self.books.iter().enumerate().skip(from) {
            html += &format!(
                r#"<div class="book"><span>{}</span><div class="button tonal" id="read-{i}">Leer</div></div>"#,
                escape(&book.name)
            );
        }
        if self.books.is_empty() {
            html += r#"<div class="card">No hay libros. En el escritorio, arrastrá un EPUB a la ventana o pasalo como argumento.</div>"#;
        }
        html
    }
}

fn row(label: &str, value: &str) -> String {
    format!(r#"<div class="row"><span>{label}</span><span>{value}</span></div>"#)
}

/// A row with a goal: the value in green when met, in red when not.
fn row_goal(label: &str, value: &str, met: bool) -> String {
    let class = if met { "ok" } else { "bad" };
    format!(r#"<div class="row"><span>{label}</span><span class="{class}">{value}</span></div>"#)
}

fn renderer_html(r: &crate::bench::RendererReport) -> String {
    if let Some(error) = &r.error {
        return row_goal(r.name, &format!("no funciona: {}", escape(error)), false);
    }
    let Some((median, p95)) = r.stats() else {
        return row(r.name, "sin datos");
    };
    let mut html = row(
        r.name,
        &format!("{} ms (p95 {}) · inicio {} ms", decimal(median, 0), decimal(p95, 0), decimal(r.init_ms, 0)),
    );
    if let Some(same) = r.matches_cpu {
        html += &row_goal(
            &format!("{}: igual a Vello CPU", r.name),
            &format!("{} %", decimal(same * 100.0, 1)),
            same > 0.95,
        );
    }
    html
}

/// A number with `places` decimals and a decimal comma.
fn decimal(value: f64, places: usize) -> String {
    format!("{value:.places$}").replace('.', ",")
}
