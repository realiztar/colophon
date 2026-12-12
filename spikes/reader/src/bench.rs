//! The benchmark: how long the engine takes on this device to show a book's
//! first page, to lay out whole books, and to paint pages with each renderer.
//! The GPU renderer runs apart, when asked ([`measure_gpu`]).

use std::fs::File;
use std::io::BufWriter;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::FontContext;
use colophon_epub::Book;
use colophon_layout::{Chapter, Settings};

use crate::platform::{DeviceInfo, memory_kb, ms, peak_memory_kb};

/// An EPUB file the app can open.
#[derive(Debug, Clone)]
pub struct BookSource {
    /// File name.
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    /// Time it took to read the file (from the APK on Android).
    pub load_ms: f64,
}

impl BookSource {
    /// A book read from `file`. A number before a dash, which the packaging
    /// scripts add to keep the order ("02-pg2000.epub"), is left out.
    pub fn new(file: &str, bytes: Vec<u8>, load_ms: f64) -> Self {
        let name = match file.split_once('-') {
            Some((number, rest)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => rest,
            _ => file,
        };
        Self { name: name.into(), bytes: Arc::new(bytes), load_ms }
    }
}

/// What the benchmark thread tells the app.
#[derive(Debug, Clone)]
pub enum BenchEvent {
    Progress(String),
    Done(Box<Report>),
    /// A renderer measured after the benchmark (the GPU).
    Renderer(RendererReport),
}

/// Everything measured, for the results page.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub device: DeviceInfo,
    /// Page size in device pixels, and device pixels per CSS px.
    pub screen: (u32, u32, f32),
    /// Finding the system fonts.
    pub fonts_ms: f64,
    pub books: Vec<BookReport>,
    /// The chapter the renderers painted, and how many of its pages.
    pub painted: String,
    /// The same, to paint it again with another renderer.
    pub target: Option<PaintTarget>,
    pub renderers: Vec<RendererReport>,
    pub peak_memory_kb: Option<u64>,
    pub memory_kb: Option<u64>,
    pub total_s: f64,
}

/// What the renderers paint: the first pages of the document with the most.
#[derive(Debug, Clone)]
pub struct PaintTarget {
    /// Index into the benchmark's books.
    pub book: usize,
    /// Spine index of the document.
    pub document: usize,
    pub pages: usize,
    /// The benchmark's settings: the reader's may have changed since.
    pub settings: Settings,
}

#[derive(Debug, Clone, Default)]
pub struct BookReport {
    pub name: String,
    pub title: String,
    pub language: String,
    pub size_kb: u64,
    pub read_ms: f64,
    pub open_ms: f64,
    /// Laying out the first document and painting its first page (CPU).
    pub first_page: Option<(f64, f64)>,
    pub documents: usize,
    pub pages: usize,
    /// Laying out and paginating every document.
    pub whole_ms: f64,
    /// The slowest document: time and pages.
    pub slowest: (f64, usize),
    pub peak_memory_kb: Option<u64>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RendererReport {
    pub name: &'static str,
    /// Creating the renderer (on the GPU: the device and the shaders).
    pub init_ms: f64,
    /// Time of each page, in order (the first one warms caches up).
    pub pages: Vec<f64>,
    /// Share of pixels of the first page that match Vello CPU's painting.
    pub matches_cpu: Option<f64>,
    pub error: Option<String>,
}

impl Report {
    /// The main figures, one line each, for the log.
    pub fn summary(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{} · {} · {}×{} at {} · fonts {:.0} ms · peak memory {} MB",
            self.device.model,
            self.device.system,
            self.screen.0,
            self.screen.1,
            self.screen.2,
            self.fonts_ms,
            self.peak_memory_kb.map_or_else(|| "?".into(), |kb| (kb / 1024).to_string()),
        )];
        for b in &self.books {
            let first = b.first_page.map_or_else(|| "-".into(), |(l, p)| format!("{l:.0} + {p:.0} ms"));
            lines.push(format!(
                "{}: first page {first}, {} documents, {} pages in {:.1} s, slowest {:.0} ms, {} errors",
                b.title,
                b.documents,
                b.pages,
                b.whole_ms / 1000.0,
                b.slowest.0,
                b.errors.len()
            ));
        }
        lines.extend(self.renderers.iter().map(RendererReport::summary));
        lines
    }
}

impl RendererReport {
    /// One line for the log.
    pub fn summary(&self) -> String {
        match (&self.error, self.stats()) {
            (Some(error), _) => format!("{}: failed: {error}", self.name),
            (None, Some((median, p95))) => format!(
                "{}: {median:.1} ms per page (p95 {p95:.1}), start {:.0} ms{}",
                self.name,
                self.init_ms,
                self.matches_cpu
                    .map_or_else(String::new, |m| format!(", same as Vello CPU {:.1} %", m * 100.0)),
            ),
            (None, None) => format!("{}: no pages", self.name),
        }
    }

    /// Median and 95th percentile of the pages after the first.
    pub fn stats(&self) -> Option<(f64, f64)> {
        let mut times: Vec<f64> = self.pages.iter().skip(1).copied().collect();
        if times.is_empty() {
            return None;
        }
        times.sort_by(f64::total_cmp);
        let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
        Some((at(0.5), at(0.95)))
    }
}

/// Pages each renderer paints.
const PAINTED_PAGES: usize = 21;

/// Runs the whole benchmark with `settings` (whose page is the screen),
/// reporting progress as it goes. Panics in the engine are caught and
/// reported, never propagated.
pub fn run_benchmark(
    books: &[BookSource],
    settings: &Settings,
    device: DeviceInfo,
    progress: &dyn Fn(String),
) -> Report {
    let start = Instant::now();
    let (width, height) = page_size(settings);
    let mut report = Report { device, screen: (width, height, settings.scale), ..Default::default() };

    progress("Buscando las fuentes del sistema…".into());
    let t = Instant::now();
    let mut fonts = colophon_layout::font_context();
    let _ = fonts.collection.family_names().count();
    report.fonts_ms = ms(t);

    // The document with the most pages, painted by every renderer at the end.
    let mut longest: Option<(Arc<Book>, PaintTarget, String)> = None;
    for (index, source) in books.iter().enumerate() {
        let (book_report, book, document) = measure_book(source, settings, &fonts, progress);
        if let (Some(book), Some((document, pages))) = (book, document)
            && longest.as_ref().is_none_or(|(_, target, _)| pages > target.pages)
        {
            let target = PaintTarget { book: index, document, pages, settings: settings.clone() };
            longest = Some((book, target, book_report.title.clone()));
        }
        report.books.push(book_report);
    }

    if let Some((book, mut target, title)) = longest {
        progress(format!("Preparando el dibujo de páginas ({title})…"));
        match catch(|| Chapter::layout(&book, target.document, settings, &fonts)) {
            Ok(Ok(mut chapter)) => {
                target.pages = target.pages.min(PAINTED_PAGES);
                let count = target.pages;
                report.painted = format!("{title}, documento {} ({count} páginas)", target.document + 1);
                report.target = Some(target);
                let mut reference = Vec::new();
                report.renderers.push(measure_renderer::<VelloCpuImageRenderer>(
                    "Vello CPU",
                    &mut chapter,
                    count,
                    None,
                    &mut reference,
                    progress,
                ));
                #[cfg(feature = "skia")]
                report.renderers.push(measure_renderer::<anyrender_skia::SkiaImageRenderer>(
                    "Skia CPU",
                    &mut chapter,
                    count,
                    Some(reference.as_slice()),
                    &mut Vec::new(),
                    progress,
                ));
            }
            Ok(Err(e)) => report.painted = format!("error: {e}"),
            Err(panic) => report.painted = format!("fallo: {panic}"),
        }
    }

    report.peak_memory_kb = peak_memory_kb();
    report.memory_kb = memory_kb();
    report.total_s = start.elapsed().as_secs_f64();
    report
}

/// Paints the benchmark's pages with Vello on the GPU. Apart from
/// [`run_benchmark`] and started by hand: a GPU driver that crashes takes
/// the whole app down, which no panic handler can stop, so the other
/// results must already be on screen.
#[cfg(feature = "gpu")]
pub fn measure_gpu(books: &[BookSource], target: &PaintTarget, progress: &dyn Fn(String)) -> RendererReport {
    const NAME: &str = "Vello GPU";
    let failed = |error: String| RendererReport { name: NAME, error: Some(error), ..Default::default() };
    progress("Preparando el dibujo de páginas…".into());
    let fonts = colophon_layout::font_context();
    let Some(source) = books.get(target.book) else { return failed("falta el libro".into()) };
    let laid_out = catch(|| {
        let book = Arc::new(Book::from_bytes(source.bytes.to_vec()).map_err(|e| e.to_string())?);
        Chapter::layout(&book, target.document, &target.settings, &fonts).map_err(|e| e.to_string())
    });
    let mut chapter = match laid_out {
        Ok(Ok(chapter)) => chapter,
        Ok(Err(e)) | Err(e) => return failed(e),
    };
    // The CPU painting of the first page, to compare with.
    let (width, height) = chapter.page_size_px();
    let mut reference = Vec::new();
    if let Err(panic) =
        catch(|| chapter.render_page(0, &mut VelloCpuImageRenderer::new(width, height), &mut reference))
    {
        return failed(panic);
    }
    measure_renderer::<anyrender_vello::VelloImageRenderer>(
        NAME,
        &mut chapter,
        target.pages,
        Some(reference.as_slice()),
        &mut Vec::new(),
        progress,
    )
}

/// Device pixels of a page with these settings (margins included).
pub fn page_size(settings: &Settings) -> (u32, u32) {
    let s = settings;
    (
        ((s.page_width + s.margin_left + s.margin_right) * s.scale).round() as u32,
        ((s.page_height + s.margin_top + s.margin_bottom) * s.scale).round() as u32,
    )
}

/// Opens a book, shows its first page, and lays out every document. Returns
/// the report, the book, and its document with the most pages.
fn measure_book(
    source: &BookSource,
    settings: &Settings,
    fonts: &FontContext,
    progress: &dyn Fn(String),
) -> (BookReport, Option<Arc<Book>>, Option<(usize, usize)>) {
    let mut report = BookReport {
        name: source.name.clone(),
        title: source.name.clone(),
        size_kb: source.bytes.len() as u64 / 1024,
        read_ms: source.load_ms,
        ..Default::default()
    };
    progress(format!("{}: abriendo", source.name));
    let t = Instant::now();
    let book = match catch(|| Book::from_bytes(source.bytes.to_vec())) {
        Ok(Ok(book)) => Arc::new(book),
        Ok(Err(e)) => {
            report.errors.push(format!("no se pudo abrir: {e}"));
            return (report, None, None);
        }
        Err(panic) => {
            report.errors.push(format!("fallo al abrir: {panic}"));
            return (report, None, None);
        }
    };
    report.open_ms = ms(t);
    let metadata = book.metadata();
    if let Some(title) = &metadata.title {
        report.title = title.clone();
    }
    report.language = metadata.languages.first().cloned().unwrap_or_default();

    // First page: what opening the book shows.
    let (width, height) = page_size(settings);
    match catch(|| {
        let t = Instant::now();
        let mut chapter = Chapter::layout(&book, 0, settings, fonts)?;
        let layout = ms(t);
        let t = Instant::now();
        let mut renderer = VelloCpuImageRenderer::new(width, height);
        let mut buffer = Vec::new();
        chapter.render_page(0, &mut renderer, &mut buffer);
        Ok::<_, colophon_layout::Error>((layout, ms(t)))
    }) {
        Ok(Ok(times)) => report.first_page = Some(times),
        Ok(Err(e)) => report.errors.push(format!("primera página: {e}")),
        Err(panic) => report.errors.push(format!("primera página: {panic}")),
    }

    // Whole book.
    let count = book.spine().len();
    let mut longest: Option<(usize, usize)> = None;
    for index in 0..count {
        progress(format!("{}: documento {} de {count}", report.title, index + 1));
        let t = Instant::now();
        match catch(|| Chapter::layout(&book, index, settings, fonts)) {
            Ok(Ok(chapter)) => {
                let time = ms(t);
                let pages = chapter.pages().len();
                report.documents += 1;
                report.pages += pages;
                report.whole_ms += time;
                if time > report.slowest.0 {
                    report.slowest = (time, pages);
                }
                if longest.is_none_or(|(_, most)| pages > most) {
                    longest = Some((index, pages));
                }
            }
            Ok(Err(e)) => report.errors.push(format!("documento {}: {e}", index + 1)),
            Err(panic) => report.errors.push(format!("documento {}: fallo: {panic}", index + 1)),
        }
    }
    report.peak_memory_kb = peak_memory_kb();
    (report, Some(book), longest)
}

/// Paints the first `count` pages of `chapter` with renderer `R`. With a
/// `reference` (the CPU painting of the first page), also checks that the
/// first page looks the same; without one, leaves the first page in `first`.
fn measure_renderer<R: ImageRenderer>(
    name: &'static str,
    chapter: &mut Chapter,
    count: usize,
    reference: Option<&[u8]>,
    first: &mut Vec<u8>,
    progress: &dyn Fn(String),
) -> RendererReport {
    progress(format!("Dibujando con {name}…"));
    let (width, height) = chapter.page_size_px();
    let mut report = RendererReport { name, ..Default::default() };
    let result = catch(|| {
        let t = Instant::now();
        let mut renderer = R::new(width, height);
        report.init_ms = ms(t);
        let mut buffer = Vec::new();
        for page in 0..count {
            let t = Instant::now();
            chapter.render_page(page, &mut renderer, &mut buffer);
            report.pages.push(ms(t));
            if page == 0 {
                dump_page(name, width, height, &buffer);
                match reference {
                    Some(reference) => report.matches_cpu = Some(similarity(reference, &buffer)),
                    None => first.clone_from(&buffer),
                }
            }
        }
    });
    if let Err(panic) = result {
        report.error = Some(panic);
    }
    report
}

/// With `COLOPHON_DUMP_PAGES=DIR`, saves the first page each renderer paints
/// as `DIR/<renderer>.png`, to compare them by eye.
fn dump_page(renderer: &str, width: u32, height: u32, rgba: &[u8]) {
    let Some(dir) = std::env::var_os("COLOPHON_DUMP_PAGES") else { return };
    let path = Path::new(&dir).join(format!("{}.png", renderer.to_lowercase().replace(' ', "-")));
    let saved =
        std::fs::create_dir_all(&dir).map_err(Into::into).and_then(|()| save_png(&path, width, height, rgba));
    match saved {
        Ok(()) => log::info!("saved {}", path.display()),
        Err(e) => log::warn!("{}: {e}", path.display()),
    }
}

/// Writes an RGBA image as a PNG file.
pub(crate) fn save_png(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}

/// Share of pixels whose channels all differ by less than 48 levels (out
/// of 255): anti-aliasing differs between renderers, broken output does not
/// come close.
fn similarity(a: &[u8], b: &[u8]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let same = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(p, q)| p.iter().zip(q.iter()).take(3).all(|(x, y)| x.abs_diff(*y) < 48))
        .count();
    same as f64 / (a.len() / 4) as f64
}

/// Runs `f`, turning a panic into its message.
fn catch<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|panic| {
        panic
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "pánico sin mensaje".into())
    })
}
