//! Books made of pages as pictures: comics and manga (CBZ, CBR, CB7, CBT)
//! and PDFs. A thread of its own paints the page on screen for the room
//! the window gives it: trimmed of its margins, turned, two pages side by
//! side, or one panel at a time; and the pages either side of it ahead of
//! time. Another paints the small pictures of every page, when asked.
//! Pages of a PDF or DjVu document with no text of their own can have it
//! recognized (`ocr`), and then search and select as the others do.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use image::RgbaImage;
use image::imageops;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::ui::{App, PageBox, PageHit, PageMark, PageNote, StripPage, Viewer};
use crate::with_state;

/// What the viewer needs of a book of pages.
pub trait Pages: Send {
    fn count(&self) -> usize;
    /// The page's size in its own units: only its shape matters.
    fn size(&self, index: usize) -> (u32, u32);
    /// The page painted to fit `width` × `height` pixels.
    fn paint(&self, index: usize, width: u32, height: u32) -> Option<RgbaImage>;
    /// A page that is two pages wide (a spread in a comic).
    fn is_double(&self, index: usize) -> bool {
        let (w, h) = self.size(index);
        w > h
    }
    /// The panels of a painted page, in reading order, for the guided view.
    fn panels(&self, _page: &RgbaImage, _rtl: bool) -> Vec<(u32, u32, u32, u32)> {
        Vec::new()
    }
    /// Text and searching, for PDFs.
    fn text(&self) -> Option<&dyn Text> {
        None
    }
}

/// A book of pages with text: a PDF, a DjVu document.
pub trait Text {
    /// Matches of `query` in the whole book: page, and words around it.
    fn search(&self, query: &str, limit: usize) -> Vec<(usize, String)>;
    /// Where `query`'s matches are on page `index`, as fractions of it.
    fn boxes(&self, index: usize, query: &str) -> Vec<[f32; 4]>;
    /// The text between two points of page `index` (fractions of it), and
    /// the boxes it covers.
    fn select(&self, index: usize, from: (f32, f32), to: (f32, f32)) -> (String, Vec<[f32; 4]>);
    /// Whether page `index` has text to search and select. A page without
    /// (a scan) can have its text recognized.
    fn has_text(&self, _index: usize) -> bool {
        true
    }
}

/// A comic, from colophon-comic.
struct ComicPages(colophon_comic::Comic);

impl Pages for ComicPages {
    fn count(&self) -> usize {
        self.0.page_count()
    }
    fn size(&self, index: usize) -> (u32, u32) {
        self.0.page_size(index).unwrap_or((1000, 1500))
    }
    fn paint(&self, index: usize, width: u32, height: u32) -> Option<RgbaImage> {
        match self.0.decode(index, width, height) {
            Ok(image) => Some(image),
            Err(e) => {
                log::warn!("page {index}: {e}");
                None
            }
        }
    }
    fn is_double(&self, index: usize) -> bool {
        self.0.is_double(index).unwrap_or(false)
    }
    fn panels(&self, page: &RgbaImage, rtl: bool) -> Vec<(u32, u32, u32, u32)> {
        let direction = if rtl { colophon_comic::Direction::Rtl } else { colophon_comic::Direction::Ltr };
        colophon_comic::panels(page, direction).into_iter().map(|r| (r.x, r.y, r.width, r.height)).collect()
    }
}

/// Why a book of pages didn't open.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    /// It needs a password; `wrong` when the one given didn't open it.
    Password {
        wrong: bool,
    },
    Other(String),
}

/// Opens the book at `path` as pages, by its kind; `password` for a PDF
/// that has one.
fn open_pages(path: &std::path::Path, password: Option<&str>) -> Result<Box<dyn Pages>, Refused> {
    match colophon_spike_ui::catalog::Kind::of(path) {
        colophon_spike_ui::catalog::Kind::Comic => colophon_comic::Comic::open(path)
            .map(|c| Box::new(ComicPages(c)) as Box<dyn Pages>)
            .map_err(|e| Refused::Other(e.to_string())),
        colophon_spike_ui::catalog::Kind::Pdf => crate::pdf::open(path, password),
        colophon_spike_ui::catalog::Kind::Djvu => crate::djvu::open(path).map_err(Refused::Other),
        _ => Err(Refused::Other("not a book of pages".into())),
    }
}

/// The name a PDF's password is kept under in the system's safe.
fn password_name(key: &str) -> String {
    format!("pdf-password-{key}")
}

/// How pages show: what the settings sheet sets.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    fit: i32,
    layout: i32,
    rtl: bool,
    crop: bool,
    guided: bool,
    rotation: i32,
    zoom: f32,
    /// The room for the page, in physical pixels.
    room: (u32, u32),
}

enum Ask {
    /// Show page `index` (and its panel, in the guided view).
    Show { index: usize, panel: Option<usize>, look: Look },
    /// Turn forward or back from what is shown.
    Turn { step: i32, look: Look },
    /// Paint these pages of the strip, `width` pixels wide.
    Strip { pages: Vec<usize>, width: u32 },
    /// Search the text for `query`.
    Search { query: String },
    /// The boxes of `query` on the page shown.
    Boxes { index: usize, query: String },
    /// Text selected on page `index`.
    Select { index: usize, from: (f32, f32), to: (f32, f32) },
    /// Page `index` painted to have its text recognized.
    Recognize { index: usize, reply: Sender<ForOcr> },
}

/// A page painted to have its text recognized.
pub enum ForOcr {
    Picture(RgbaImage),
    /// It has text: of its own, or recognized already.
    HasText,
    /// It doesn't paint.
    Failed,
}

/// How tall pages are painted to have their text recognized: tall enough
/// for the letters of a book page, no taller (it costs memory).
const OCR_HEIGHT: u32 = 1800;
/// And how wide at most: a spread of two pages.
const OCR_WIDTH: u32 = 3000;

/// The thread that paints the open book's pages, as the one recognizing
/// their text asks it to.
#[derive(Clone)]
pub struct PageSource(Sender<Ask>);

impl PageSource {
    /// Page `index` painted to recognize its text; `None` once the book is
    /// closed.
    pub fn picture(&self, index: usize) -> Option<ForOcr> {
        let (reply, answer) = channel();
        self.0.send(Ask::Recognize { index, reply }).ok()?;
        answer.recv().ok()
    }
}

/// A view painted.
struct Shown {
    image: Option<RgbaImage>,
    index: usize,
    /// The pages it shows (one, or two side by side).
    pages: Vec<usize>,
    panel: Option<(usize, usize)>,
}

#[derive(Default)]
struct State {
    asks: Option<Sender<Ask>>,
    book: Option<usize>,
    key: String,
    count: usize,
    index: usize,
    pages: Vec<usize>,
    panel: Option<(usize, usize)>,
    ratios: Vec<f32>,
    /// The strip's pages painted, and asked for.
    strip_loaded: Vec<bool>,
    strip_rows: Option<Rc<VecModel<StripPage>>>,
    thumbs: Option<Rc<VecModel<Image>>>,
    thumbs_started: bool,
    path: PathBuf,
    query: String,
    hits: Vec<(usize, String)>,
    pdf: bool,
    /// The password the PDF opened with, for the thread of small pictures.
    password: Option<String>,
    title: String,
    author: String,
    /// The words selected: their page, text and boxes.
    selection: Option<(usize, String, Vec<[f32; 4]>)>,
    /// The highlight being changed, and the list's highlights in order.
    editing: Option<u64>,
    listed: Vec<(u64, usize)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Each book opened: what comes late from an earlier one is dropped.
static OPENED: AtomicU64 = AtomicU64::new(0);

fn image_of(picture: RgbaImage) -> Image {
    let (w, h) = picture.dimensions();
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(picture.as_raw(), w, h);
    Image::from_rgba8(buffer)
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

fn look(app: &App) -> Look {
    let viewer = app.global::<Viewer>();
    let scale = app.window().scale_factor();
    Look {
        fit: viewer.get_fit(),
        layout: viewer.get_layout(),
        rtl: viewer.get_rtl(),
        crop: viewer.get_crop(),
        guided: viewer.get_guided() && viewer.get_layout() == 0,
        rotation: viewer.get_rotation(),
        zoom: viewer.get_zoom(),
        room: ROOM.with(|r| {
            let (w, h) = *r.borrow();
            ((w * scale).max(200.0) as u32, (h * scale).max(200.0) as u32)
        }),
    }
}

thread_local! {
    /// The room for the page, in logical pixels.
    static ROOM: RefCell<(f32, f32)> = const { RefCell::new((800.0, 1000.0)) };
}

thread_local! {
    /// The book waiting for its password.
    static LOCKED: RefCell<Option<usize>> = const { RefCell::new(None) };
}

/// Opens the book at `index` of the library in the viewer.
pub fn open(app: &App, index: usize) {
    let key = with_state(|s| s.books.get(index).map(|b| b.key.clone())).flatten().unwrap_or_default();
    let kept = crate::secrets::load(&password_name(&key));
    open_with(app, index, kept, false);
}

/// Opens the book at `index` with `password`; `remember` keeps the
/// password in the system's safe once it opens the PDF.
fn open_with(app: &App, index: usize, password: Option<String>, remember: bool) {
    let Some((path, title, author, key)) = with_state(|s| {
        let book = s.books.get(index)?;
        Some((book.epub()?.to_path_buf(), book.title.clone(), book.author.clone(), book.key.clone()))
    })
    .flatten() else {
        return;
    };
    let viewer = app.global::<Viewer>();
    let pages = match open_pages(&path, password.as_deref()) {
        Ok(pages) => pages,
        Err(Refused::Password { wrong }) => {
            // A kept password that no longer opens it is forgotten.
            if wrong && !viewer.get_asking_password() {
                crate::secrets::forget(&password_name(&key));
            }
            LOCKED.with(|l| *l.borrow_mut() = Some(index));
            viewer.set_password_title(title.into());
            viewer.set_password_wrong(wrong && viewer.get_asking_password());
            viewer.set_asking_password(true);
            return;
        }
        Err(Refused::Other(e)) => {
            let text =
                if spanish() { format!("No se pudo abrir: {e}") } else { format!("Couldn't open it: {e}") };
            crate::notify(app, text);
            return;
        }
    };
    viewer.set_asking_password(false);
    LOCKED.with(|l| *l.borrow_mut() = None);
    if remember && let Some(password) = &password {
        crate::secrets::save(&password_name(&key), password);
    }
    let count = pages.count();
    if count == 0 {
        return;
    }
    let pdf = pages.text().is_some();
    // Pages with no text of their own get the text recognized on them.
    let recognized = crate::recognized::Shared::default();
    let pages: Box<dyn Pages> =
        if pdf { Box::new(crate::recognized::WithRecognized::new(pages, recognized.clone())) } else { pages };
    let kept = pdf.then(|| crate::ocr::results_file(&key)).flatten();
    let ratios: Vec<f32> = (0..count)
        .map(|i| {
            let (w, h) = pages.size(i);
            if w == 0 { 1.4 } else { h as f32 / w as f32 }
        })
        .collect();
    let start =
        crate::home::progress(&key).map_or(0, |p| ((p * (count - 1) as f32).round() as usize).min(count - 1));
    let opened = OPENED.fetch_add(1, Ordering::Relaxed) + 1;
    let (asks, inbox) = channel();
    let weak = app.as_weak();
    let shared = recognized.clone();
    std::thread::Builder::new()
        .name("pictures".into())
        .spawn(move || {
            // What was recognized before, before any page is shown.
            if let Some(file) = kept {
                *crate::recognized::write(&shared) = crate::recognized::Book::load(&file);
            }
            paint(pages, inbox, weak, opened)
        })
        .ok();
    if pdf {
        crate::ocr::opened(app, &key, count, PageSource(asks.clone()), recognized);
    } else {
        crate::ocr::closed(app);
    }

    viewer.set_title(title.as_str().into());
    viewer.set_count(count as i32);
    viewer.set_index(start as i32);
    viewer.set_pdf(pdf);
    viewer.set_needs_text(false);
    viewer.set_page(Image::default());
    viewer.set_sheet(0);
    viewer.set_zoom(1.0);
    viewer.set_rotation(0);
    viewer.set_selected("".into());
    viewer.set_hits(ModelRc::default());
    viewer.set_marks(ModelRc::default());
    viewer.set_highlights(ModelRc::default());
    viewer.set_editing(false);
    viewer.set_thumbs(ModelRc::default());
    // Manga say they read from the right.
    let rtl = colophon_comic::Comic::open(&path)
        .is_ok_and(|c| c.info().reading_direction == colophon_comic::Direction::Rtl);
    viewer.set_rtl(rtl);
    viewer.set_guided(false);
    STATE.with(|s| {
        *s.borrow_mut() = State {
            asks: Some(asks),
            book: Some(index),
            key: key.clone(),
            count,
            index: start,
            ratios,
            path,
            pdf,
            password,
            title,
            author,
            ..State::default()
        }
    });
    list_notes(app);
    viewer.set_open(true);
    crate::tools::opened(app);
    crate::home::started(&key, true);
    show(app, start, None);
    if viewer.get_layout() == 2 {
        strip(app, start);
    }
}

fn send(ask: Ask) {
    STATE.with(|s| {
        if let Some(asks) = &s.borrow().asks {
            let _ = asks.send(ask);
        }
    });
}

fn show(app: &App, index: usize, panel: Option<usize>) {
    let look = look(app);
    app.global::<Viewer>().set_busy(true);
    send(Ask::Show { index, panel, look });
}

/// A view arrived from the painting thread.
fn arrived(app: &App, shown: Shown) {
    let viewer = app.global::<Viewer>();
    viewer.set_busy(false);
    if let Some(image) = shown.image {
        viewer.set_page(image_of(image));
    }
    let count = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.index = shown.index;
        s.pages = shown.pages.clone();
        s.panel = shown.panel;
        s.count
    });
    viewer.set_index(shown.index as i32);
    // Known once the page is read, just after.
    viewer.set_needs_text(false);
    let knob = if viewer.get_rtl() { count - 1 - shown.index } else { shown.index };
    viewer.set_knob(knob as f32);
    viewer.set_where(where_text(&shown.pages, shown.panel, count).into());
    viewer.set_selected("".into());
    STATE.with(|s| s.borrow_mut().selection = None);
    show_highlights(app);
    // The matches of the search on this page, where they line up with it.
    let query = STATE.with(|s| s.borrow().query.clone());
    if query.is_empty() || !plain(&viewer) {
        viewer.set_marks(ModelRc::default());
    } else {
        send(Ask::Boxes { index: shown.index, query });
    }
}

/// Whether the pages shown have text, from the painting thread: those
/// without can have it recognized.
fn text_known(app: &App, pages: Vec<usize>, needs: bool) {
    let shown = STATE.with(|s| s.borrow().pages == pages);
    if shown {
        app.global::<Viewer>().set_needs_text(needs);
    }
}

/// The pages shown, and the panel.
pub fn shown() -> (Vec<usize>, Option<usize>) {
    STATE.with(|s| {
        let s = s.borrow();
        (if s.pages.is_empty() { vec![s.index] } else { s.pages.clone() }, s.panel.map(|(at, _)| at))
    })
}

/// Page `index` has text now, recognized: if it is on screen, its
/// highlights, matches and offer to recognize it are shown anew.
pub fn recognized(app: &App, index: usize) {
    let (pages, panel) = shown();
    let viewer = app.global::<Viewer>();
    if pages.contains(&index) && viewer.get_open() && viewer.get_layout() != 2 {
        let at = STATE.with(|s| s.borrow().index);
        show(app, at, panel);
    }
}

/// The highlights on the page shown, where they line up with it.
fn show_highlights(app: &App) {
    let viewer = app.global::<Viewer>();
    let (key, pages, pdf) = STATE.with(|s| {
        let s = s.borrow();
        (s.key.clone(), s.pages.clone(), s.pdf)
    });
    let [page] = pages[..] else {
        viewer.set_highlights(ModelRc::default());
        return;
    };
    if !pdf || !plain(&viewer) {
        viewer.set_highlights(ModelRc::default());
        return;
    }
    let rows: Vec<PageMark> = crate::marks::page_marks(&key)
        .into_iter()
        .filter(|m| m.page == page)
        .flat_map(|m| {
            let [r, g, b] = m.rgb;
            let color = slint::Color::from_rgb_u8(r, g, b);
            let (underline, id) = (m.underline, m.id as i32);
            m.boxes.into_iter().map(move |b| PageMark {
                x: b[0],
                y: b[1],
                width: b[2],
                height: b[3],
                color,
                underline,
                id,
            })
        })
        .collect();
    viewer.set_highlights(ModelRc::new(VecModel::from(rows)));
}

/// The book's highlights, page by page, for the list.
fn list_notes(app: &App) {
    let key = STATE.with(|s| s.borrow().key.clone());
    let marks = crate::marks::page_marks(&key);
    let rows: Vec<PageNote> = marks
        .iter()
        .map(|m| {
            let [r, g, b] = m.rgb;
            PageNote {
                page: m.page as i32,
                text: m.text.as_str().into(),
                note: m.note.as_str().into(),
                color: slint::Color::from_rgb_u8(r, g, b),
                underline: m.underline,
            }
        })
        .collect();
    STATE.with(|s| s.borrow_mut().listed = marks.iter().map(|m| (m.id, m.page)).collect());
    app.global::<Viewer>().set_notes(ModelRc::new(VecModel::from(rows)));
}

/// Keeps the words selected as a highlight; its id.
fn mark_selection(app: &App, color: usize, underline: bool) -> Option<u64> {
    let (key, selection, count) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        (s.key.clone(), s.selection.take(), s.count)
    });
    let (page, text, boxes) = selection?;
    let progress = if count <= 1 { 0.0 } else { page as f32 / (count - 1) as f32 };
    let id = crate::marks::add_page_mark(&key, page, boxes, text, color, underline, progress);
    let viewer = app.global::<Viewer>();
    viewer.set_last_color(color as i32);
    viewer.set_last_underline(underline);
    viewer.set_selected("".into());
    viewer.set_marks(ModelRc::default());
    show_highlights(app);
    list_notes(app);
    Some(id)
}

/// Opens highlight `id` to change it.
fn edit(app: &App, id: u64) {
    let key = STATE.with(|s| s.borrow().key.clone());
    let Some(mark) = crate::marks::page_marks(&key).into_iter().find(|m| m.id == id) else { return };
    STATE.with(|s| s.borrow_mut().editing = Some(id));
    let viewer = app.global::<Viewer>();
    viewer.set_edit_quote(mark.text.as_str().into());
    viewer.set_edit_note(mark.note.as_str().into());
    viewer.set_edit_color(mark.color as i32);
    viewer.set_edit_underline(mark.underline);
    viewer.set_editing(true);
}

/// The highlights changed: on the page and in the list.
fn marks_changed(app: &App) {
    show_highlights(app);
    list_notes(app);
}

/// One page as it is, not turned, trimmed or cut to a panel: where text
/// boxes line up with the picture.
fn plain(viewer: &Viewer) -> bool {
    viewer.get_layout() == 0 && viewer.get_rotation() == 0 && !viewer.get_crop() && !viewer.get_guided()
}

fn where_text(pages: &[usize], panel: Option<(usize, usize)>, count: usize) -> String {
    let spanish = spanish();
    let pages_text = match pages {
        [a, b] => {
            let (a, b) = (a.min(b) + 1, a.max(b) + 1);
            if spanish {
                format!("Páginas {a} y {b} de {count}")
            } else {
                format!("Pages {a} and {b} of {count}")
            }
        }
        [a, ..] => {
            if spanish {
                format!("Página {} de {count}", a + 1)
            } else {
                format!("Page {} of {count}", a + 1)
            }
        }
        [] => String::new(),
    };
    match panel {
        Some((at, of)) if spanish => format!("{pages_text} · viñeta {} de {of}", at + 1),
        Some((at, of)) => format!("{pages_text} · panel {} of {of}", at + 1),
        None => pages_text,
    }
}

/// The painting thread: paints what is asked, keeps a few pages ready.
fn paint(pages: Box<dyn Pages>, inbox: Receiver<Ask>, weak: slint::Weak<App>, opened: u64) {
    let mut painter =
        Painter { pages, ready: HashMap::new(), ready_for: None, index: 0, panel: None, shown: Vec::new() };
    let late = |o: u64| OPENED.load(Ordering::Relaxed) != o;
    while let Ok(first) = inbox.recv() {
        let mut queue = vec![first];
        while let Ok(next) = inbox.try_recv() {
            queue.push(next);
        }
        // A page asked for makes the turns and pages asked before it moot.
        let last_show = queue.iter().rposition(|a| matches!(a, Ask::Show { .. }));
        for (i, ask) in queue.into_iter().enumerate() {
            if late(opened) {
                return;
            }
            let moot = last_show.is_some_and(|last| i < last);
            match ask {
                Ask::Show { .. } | Ask::Turn { .. } if moot => {}
                Ask::Show { index, panel, look } => painter.view(index, panel, look, &weak, opened),
                Ask::Turn { step, look } => {
                    let (index, panel) = painter.turned(&look, step);
                    painter.view(index, panel, look, &weak, opened);
                }
                other => handle_other(&*painter.pages, other, &weak, opened),
            }
        }
    }
}

struct Painter {
    pages: Box<dyn Pages>,
    ready: HashMap<usize, RgbaImage>,
    ready_for: Option<Look>,
    index: usize,
    panel: Option<usize>,
    shown: Vec<usize>,
}

impl Painter {
    fn view(&mut self, index: usize, panel: Option<usize>, look: Look, weak: &slint::Weak<App>, opened: u64) {
        let pages = &*self.pages;
        // A different look paints anew; zoom alone does not.
        let mut page_look = look;
        page_look.zoom = 1.0;
        if self.ready_for != Some(page_look) {
            self.ready.clear();
            self.ready_for = Some(page_look);
        }
        self.index = index.min(pages.count() - 1);
        let view = compose(pages, &look, self.index, panel, &mut self.ready);
        self.panel = view.panel.map(|(at, _)| at);
        self.shown = view.pages.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            if OPENED.load(Ordering::Relaxed) == opened {
                arrived(&app, view);
            }
        });
        // Whether they have text: reading a page takes a moment, so after.
        if let Some(text) = pages.text() {
            let shown = self.shown.clone();
            let needs = shown.iter().any(|&page| !text.has_text(page));
            let _ = weak.upgrade_in_event_loop(move |app| {
                if OPENED.load(Ordering::Relaxed) == opened {
                    text_known(&app, shown, needs);
                }
            });
        }
        // The pages either side, ready for the next turn.
        let mut keep: Vec<usize> = self.shown.clone();
        for near in [self.index + 1, self.index + 2, self.index.wrapping_sub(1)] {
            if near < pages.count() {
                keep.push(near);
                if !self.ready.contains_key(&near)
                    && let Some(page) = page_for(pages, &look, near)
                {
                    self.ready.insert(near, page);
                }
            }
        }
        self.ready.retain(|i, _| keep.contains(i));
    }

    fn turned(&mut self, look: &Look, step: i32) -> (usize, Option<usize>) {
        turned(&*self.pages, look, self.index, self.panel, &self.shown, step, &mut self.ready)
    }
}

fn handle_other(pages: &dyn Pages, ask: Ask, weak: &slint::Weak<App>, opened: u64) {
    let late = move || OPENED.load(Ordering::Relaxed) != opened;
    match ask {
        Ask::Strip { pages: wanted, width } => {
            for index in wanted {
                let Some(picture) = pages.paint(index, width, width.saturating_mul(40)) else { continue };
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if !late() {
                        strip_painted(&app, index, picture);
                    }
                });
            }
        }
        Ask::Search { query } => {
            let hits = pages.text().map(|t| t.search(&query, 500)).unwrap_or_default();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !late() {
                    searched(&app, hits);
                }
            });
        }
        Ask::Boxes { index, query } => {
            let boxes = pages.text().map(|t| t.boxes(index, &query)).unwrap_or_default();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !late() {
                    app.global::<Viewer>().set_marks(boxes_model(&boxes));
                }
            });
        }
        Ask::Select { index, from, to } => {
            let (text, boxes) = pages.text().map(|t| t.select(index, from, to)).unwrap_or_default();
            let _ = weak.upgrade_in_event_loop(move |app| {
                if !late() {
                    let viewer = app.global::<Viewer>();
                    let text = text.trim().to_string();
                    viewer.set_selected(text.as_str().into());
                    viewer.set_marks(boxes_model(&boxes));
                    STATE.with(|s| {
                        s.borrow_mut().selection = (!text.is_empty()).then_some((index, text, boxes));
                    });
                }
            });
        }
        Ask::Recognize { index, reply } => {
            let has_text = pages.text().is_none_or(|t| t.has_text(index));
            let answer = if has_text {
                ForOcr::HasText
            } else {
                match pages.paint(index, OCR_WIDTH, OCR_HEIGHT) {
                    Some(picture) => ForOcr::Picture(picture),
                    None => ForOcr::Failed,
                }
            };
            let _ = reply.send(answer);
        }
        Ask::Show { .. } | Ask::Turn { .. } => {}
    }
}

fn boxes_model(boxes: &[[f32; 4]]) -> ModelRc<PageBox> {
    ModelRc::new(VecModel::from(
        boxes.iter().map(|b| PageBox { x: b[0], y: b[1], width: b[2], height: b[3] }).collect::<Vec<_>>(),
    ))
}

/// Page `index` painted for `look`: trimmed and turned as it asks.
fn page_for(pages: &dyn Pages, look: &Look, index: usize) -> Option<RgbaImage> {
    let (room_w, room_h) = look.room;
    // Sharp enough for some zoom: twice the room, within reason.
    let (w, h) = match look.fit {
        1 => (room_w * 2, room_h * 8),
        2 => (room_w * 8, room_h * 2),
        _ => (room_w * 2, room_h * 2),
    };
    let (w, h) = (w.min(4096), h.min(8192));
    let (w, h) = if look.rotation % 2 == 1 { (h, w) } else { (w, h) };
    let mut page = pages.paint(index, w, h)?;
    if look.crop {
        let bounds = colophon_comic::content_bounds(&page);
        if bounds.width > 16 && bounds.height > 16 {
            page = imageops::crop_imm(&page, bounds.x, bounds.y, bounds.width, bounds.height).to_image();
        }
    }
    Some(match look.rotation.rem_euclid(4) {
        1 => imageops::rotate90(&page),
        2 => imageops::rotate180(&page),
        3 => imageops::rotate270(&page),
        _ => page,
    })
}

fn cached(
    pages: &dyn Pages,
    look: &Look,
    index: usize,
    ready: &mut HashMap<usize, RgbaImage>,
) -> Option<RgbaImage> {
    if let Some(page) = ready.get(&index) {
        return Some(page.clone());
    }
    let page = page_for(pages, look, index)?;
    ready.insert(index, page.clone());
    Some(page)
}

/// Whether page `index` shares the screen with the next in two-page view:
/// not the cover, nor a page two pages wide, nor the last one alone.
fn pairs(pages: &dyn Pages, index: usize) -> bool {
    index > 0 && index + 1 < pages.count() && !pages.is_double(index) && !pages.is_double(index + 1)
}

/// The view of page `index`: alone, beside the next, or one of its panels.
fn compose(
    pages: &dyn Pages,
    look: &Look,
    index: usize,
    panel: Option<usize>,
    ready: &mut HashMap<usize, RgbaImage>,
) -> Shown {
    let page = cached(pages, look, index, ready);
    if look.layout == 1 && pairs(pages, index) {
        let next = cached(pages, look, index + 1, ready);
        if let (Some(a), Some(b)) = (&page, &next) {
            let (left, right) = if look.rtl { (b, a) } else { (a, b) };
            let height = left.height().max(right.height());
            let mut both =
                RgbaImage::from_pixel(left.width() + right.width(), height, image::Rgba([14, 14, 15, 255]));
            imageops::overlay(&mut both, left, 0, i64::from((height - left.height()) / 2));
            imageops::overlay(
                &mut both,
                right,
                i64::from(left.width()),
                i64::from((height - right.height()) / 2),
            );
            return Shown { image: Some(both), index, pages: vec![index, index + 1], panel: None };
        }
    }
    if look.guided
        && let Some(page) = &page
    {
        let panels = pages.panels(page, look.rtl);
        if panels.len() > 1 {
            let at = panel.unwrap_or(0).min(panels.len() - 1);
            let (x, y, w, h) = panels[at];
            // A little of the page around the panel.
            let margin = (w.min(h) / 24).max(4);
            let (x0, y0) = (x.saturating_sub(margin), y.saturating_sub(margin));
            let x1 = (x + w + margin).min(page.width());
            let y1 = (y + h + margin).min(page.height());
            let cut = imageops::crop_imm(page, x0, y0, x1 - x0, y1 - y0).to_image();
            return Shown { image: Some(cut), index, pages: vec![index], panel: Some((at, panels.len())) };
        }
    }
    Shown { image: page, index, pages: vec![index], panel: None }
}

/// Where a turn by `step` goes from page `index` (and its panel).
fn turned(
    pages: &dyn Pages,
    look: &Look,
    index: usize,
    panel: Option<usize>,
    shown: &[usize],
    step: i32,
    ready: &mut HashMap<usize, RgbaImage>,
) -> (usize, Option<usize>) {
    let count = pages.count();
    if look.guided {
        // Panel by panel, then the next page's first, or the last page's
        // last.
        let panels = cached(pages, look, index, ready).map_or(0, |p| pages.panels(&p, look.rtl).len());
        let at = panel.unwrap_or(0);
        if step > 0 && panels > 1 && at + 1 < panels {
            return (index, Some(at + 1));
        }
        if step < 0 && panels > 1 && at > 0 {
            return (index, Some(at - 1));
        }
        if step > 0 {
            return ((index + 1).min(count - 1), Some(0));
        }
        if index == 0 {
            return (0, Some(0));
        }
        let before = cached(pages, look, index - 1, ready).map_or(0, |p| pages.panels(&p, look.rtl).len());
        return (index - 1, Some(before.saturating_sub(1)));
    }
    if step > 0 {
        let last = shown.iter().copied().max().unwrap_or(index);
        ((last + 1).min(count - 1), None)
    } else if look.layout == 1 && index >= 2 && pairs(pages, index - 2) {
        (index - 2, None)
    } else {
        (index.saturating_sub(1), None)
    }
}

/// The strip: every page's place, painted near where the reader is.
fn strip(app: &App, at: usize) {
    let (ratios, rows) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let rows = Rc::new(VecModel::from(
            s.ratios.iter().map(|r| StripPage { picture: Image::default(), ratio: *r }).collect::<Vec<_>>(),
        ));
        s.strip_rows = Some(rows.clone());
        s.strip_loaded = vec![false; s.ratios.len()];
        (s.ratios.clone(), rows)
    });
    let viewer = app.global::<Viewer>();
    viewer.set_strip(ModelRc::from(rows));
    let top: f32 = ratios.iter().take(at).sum();
    viewer.set_strip_at(top);
    viewer.set_strip_moves(viewer.get_strip_moves() + 1);
    scrolled(app, top);
}

fn scrolled(app: &App, top: f32) {
    let scale = app.window().scale_factor();
    let (room_w, room_h) = ROOM.with(|r| *r.borrow());
    let width = room_w.min(900.0);
    // The screen's height, in widths.
    let screen = room_h / width;
    let (wanted, unload, index, count) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let mut y = 0.0;
        let mut first = None;
        let mut last = 0;
        for (i, ratio) in s.ratios.iter().enumerate() {
            if y + ratio >= top - screen && first.is_none() {
                first = Some(i);
            }
            if y <= top + screen * 2.0 {
                last = i;
            }
            y += ratio;
        }
        let first = first.unwrap_or(0);
        let range = first..=last.max(first);
        // The page at the middle of the screen is the one being read.
        let mut y = 0.0;
        let mut index = 0;
        for (i, ratio) in s.ratios.iter().enumerate() {
            if y + ratio > top + screen / 2.0 {
                index = i;
                break;
            }
            y += ratio;
            index = i;
        }
        let mut wanted = Vec::new();
        let mut unload = Vec::new();
        for i in 0..s.strip_loaded.len() {
            let near = range.contains(&i) || (i + 3 >= *range.start() && i <= range.end() + 3);
            if range.contains(&i) && !s.strip_loaded[i] {
                s.strip_loaded[i] = true;
                wanted.push(i);
            } else if !near && s.strip_loaded[i] {
                s.strip_loaded[i] = false;
                unload.push(i);
            }
        }
        s.index = index;
        (wanted, unload, index, s.count)
    });
    let rows = STATE.with(|s| s.borrow().strip_rows.clone());
    if let Some(rows) = rows {
        for i in unload {
            if let Some(mut row) = rows.row_data(i) {
                row.picture = Image::default();
                rows.set_row_data(i, row);
            }
        }
    }
    let viewer = app.global::<Viewer>();
    viewer.set_index(index as i32);
    viewer.set_knob(index as f32);
    viewer.set_where(where_text(&[index], None, count).into());
    if !wanted.is_empty() {
        send(Ask::Strip { pages: wanted, width: (width * scale) as u32 });
    }
}

fn strip_painted(app: &App, index: usize, picture: RgbaImage) {
    let rows = STATE.with(|s| {
        let s = s.borrow();
        s.strip_loaded.get(index).copied().unwrap_or(false).then(|| s.strip_rows.clone()).flatten()
    });
    if let Some(rows) = rows
        && let Some(mut row) = rows.row_data(index)
    {
        row.picture = image_of(picture);
        rows.set_row_data(index, row);
    }
    let _ = app;
}

/// The small pictures of every page, painted on a thread of their own.
fn start_thumbs(app: &App) {
    let Some((path, count, password)) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.thumbs_started {
            return None;
        }
        s.thumbs_started = true;
        Some((s.path.clone(), s.count, s.password.clone()))
    }) else {
        return;
    };
    let rows = Rc::new(VecModel::from(vec![Image::default(); count]));
    STATE.with(|s| s.borrow_mut().thumbs = Some(rows.clone()));
    app.global::<Viewer>().set_thumbs(ModelRc::from(rows));
    let weak = app.as_weak();
    let opened = OPENED.load(Ordering::Relaxed);
    std::thread::Builder::new()
        .name("thumbnails".into())
        .spawn(move || {
            let Ok(pages) = open_pages(&path, password.as_deref()) else { return };
            for index in 0..count {
                if OPENED.load(Ordering::Relaxed) != opened {
                    return;
                }
                let Some(thumb) = pages.paint(index, 200, 300) else { continue };
                let _ = weak.upgrade_in_event_loop(move |_app| {
                    if OPENED.load(Ordering::Relaxed) != opened {
                        return;
                    }
                    let rows = STATE.with(|s| s.borrow().thumbs.clone());
                    if let Some(rows) = rows
                        && index < rows.row_count()
                    {
                        rows.set_row_data(index, image_of(thumb));
                    }
                });
            }
        })
        .ok();
}

fn searched(app: &App, hits: Vec<(usize, String)>) {
    let viewer = app.global::<Viewer>();
    viewer.set_searching(false);
    viewer.set_hits(ModelRc::new(VecModel::from(
        hits.iter().map(|(page, text)| PageHit { page: *page as i32, text: text.into() }).collect::<Vec<_>>(),
    )));
    if hits.is_empty() {
        let text = if spanish() { "No se encontró." } else { "Not found." };
        crate::notify(app, text.into());
    }
    STATE.with(|s| s.borrow_mut().hits = hits);
}

/// The viewer closed: the place in the book is kept.
fn close(app: &App) {
    let viewer = app.global::<Viewer>();
    viewer.set_open(false);
    viewer.set_page(Image::default());
    viewer.set_strip(ModelRc::default());
    viewer.set_thumbs(ModelRc::default());
    viewer.set_highlights(ModelRc::default());
    viewer.set_notes(ModelRc::default());
    viewer.set_editing(false);
    OPENED.fetch_add(1, Ordering::Relaxed);
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    crate::ocr::closed(app);
    crate::tools::closed(app);
    let Some(book) = state.book else { return };
    let last = state.pages.iter().copied().max().unwrap_or(state.index);
    let progress = if state.count <= 1 { 1.0 } else { last as f32 / (state.count - 1) as f32 };
    with_state(|s| {
        if let Some(b) = s.books.get_mut(book) {
            b.progress = progress;
        }
    });
    crate::home::stopped(app, book, &state.key, Some(progress.max(0.0001)), true);
    crate::home::refresh(app);
}

pub fn connect(app: &App) {
    let viewer = app.global::<Viewer>();
    let weak = app.as_weak();
    viewer.on_turn(move |step| {
        if let Some(app) = weak.upgrade() {
            let viewer = app.global::<Viewer>();
            if viewer.get_layout() == 2 {
                // In the strip, a turn is a screen down or up.
                let index = STATE.with(|s| s.borrow().index) as i32 + step.signum();
                let count = viewer.get_count();
                go_to(&app, index.clamp(0, count - 1) as usize);
                return;
            }
            let look = look(&app);
            send(Ask::Turn { step, look });
        }
    });
    let weak = app.as_weak();
    viewer.on_go_to(move |index| {
        if let Some(app) = weak.upgrade() {
            go_to(&app, index.max(0) as usize);
        }
    });
    let weak = app.as_weak();
    viewer.on_changed(move || {
        if let Some(app) = weak.upgrade() {
            let (index, layout_was_strip) = STATE.with(|s| {
                let s = s.borrow();
                (s.index, s.strip_rows.is_some())
            });
            let viewer = app.global::<Viewer>();
            if viewer.get_layout() == 2 {
                if !layout_was_strip {
                    strip(&app, index);
                }
            } else {
                STATE.with(|s| s.borrow_mut().strip_rows = None);
                viewer.set_strip(ModelRc::default());
                show(&app, index, None);
            }
            crate::prefs::save(&app);
        }
    });
    let weak = app.as_weak();
    viewer.on_close(move || {
        if let Some(app) = weak.upgrade() {
            close(&app);
        }
    });
    let weak = app.as_weak();
    viewer.on_scrolled(move |top| {
        if let Some(app) = weak.upgrade() {
            scrolled(&app, top);
        }
    });
    let weak = app.as_weak();
    viewer.on_room(move |w, h| {
        let changed = ROOM.with(|r| {
            let mut r = r.borrow_mut();
            let differs = (r.0 - w).abs() > 2.0 || (r.1 - h).abs() > 2.0;
            *r = (w, h);
            differs
        });
        if changed
            && let Some(app) = weak.upgrade()
            && app.global::<Viewer>().get_open()
            && app.global::<Viewer>().get_layout() != 2
        {
            let index = STATE.with(|s| s.borrow().index);
            show(&app, index, None);
        }
    });
    let weak = app.as_weak();
    viewer.on_sheet_changed(move |sheet| {
        let Some(app) = weak.upgrade() else { return };
        match sheet {
            2 => start_thumbs(&app),
            5 => crate::ocr::sheet_opened(&app),
            _ => {}
        }
    });
    let weak = app.as_weak();
    viewer.on_search(move |query| {
        let Some(app) = weak.upgrade() else { return };
        let query = query.trim().to_string();
        STATE.with(|s| s.borrow_mut().query = query.clone());
        let viewer = app.global::<Viewer>();
        viewer.set_hits(ModelRc::default());
        if query.is_empty() {
            viewer.set_marks(ModelRc::default());
            return;
        }
        viewer.set_searching(true);
        send(Ask::Search { query: query.clone() });
        // The matches on the page shown, at once.
        let (index, pages) = STATE.with(|s| {
            let s = s.borrow();
            (s.index, s.pages.clone())
        });
        if plain(&viewer) && pages == [index] {
            send(Ask::Boxes { index, query });
        }
    });
    let weak = app.as_weak();
    viewer.on_go_to_hit(move |at| {
        if let Some(app) = weak.upgrade() {
            let page = STATE.with(|s| s.borrow().hits.get(at.max(0) as usize).map(|h| h.0));
            if let Some(page) = page {
                go_to(&app, page);
            }
        }
    });
    let weak = app.as_weak();
    viewer.on_select(move |x0, y0, x1, y1| {
        if let Some(app) = weak.upgrade() {
            let (index, pdf) = STATE.with(|s| {
                let s = s.borrow();
                (s.index, s.pdf)
            });
            // Selecting works on one page as it is.
            if pdf && plain(&app.global::<Viewer>()) {
                send(Ask::Select { index, from: (x0, y0), to: (x1, y1) });
            }
        }
    });
    let weak = app.as_weak();
    viewer.on_copied(move || {
        if let Some(app) = weak.upgrade() {
            let text = if spanish() { "Copiado." } else { "Copied." };
            crate::notify(&app, text.into());
        }
    });
    connect_marks(app);
}

/// Highlights and notes on PDF pages, and the password of a locked PDF.
fn connect_marks(app: &App) {
    let viewer = app.global::<Viewer>();
    let weak = app.as_weak();
    viewer.on_mark(move |color, underline| {
        if let Some(app) = weak.upgrade() {
            mark_selection(&app, color.max(0) as usize, underline);
        }
    });
    let weak = app.as_weak();
    viewer.on_note(move || {
        if let Some(app) = weak.upgrade() {
            let viewer = app.global::<Viewer>();
            let (color, underline) = (viewer.get_last_color().max(0) as usize, viewer.get_last_underline());
            if let Some(id) = mark_selection(&app, color, underline) {
                edit(&app, id);
            }
        }
    });
    let weak = app.as_weak();
    viewer.on_tapped_mark(move |id| {
        if let Some(app) = weak.upgrade() {
            edit(&app, id.max(0) as u64);
        }
    });
    let weak = app.as_weak();
    viewer.on_restyle(move |color, underline| {
        let Some(app) = weak.upgrade() else { return };
        let Some(id) = STATE.with(|s| s.borrow().editing) else { return };
        let viewer = app.global::<Viewer>();
        // The line again on a line: back to a highlight.
        let underline = underline && !(viewer.get_edit_underline() && viewer.get_edit_color() == color);
        crate::marks::restyle(id, color.max(0) as usize, underline);
        viewer.set_edit_color(color);
        viewer.set_edit_underline(underline);
        viewer.set_last_color(color);
        viewer.set_last_underline(underline);
        marks_changed(&app);
    });
    let weak = app.as_weak();
    viewer.on_save_note(move |text| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(id) = STATE.with(|s| s.borrow_mut().editing.take()) {
            crate::marks::set_note(id, &text);
        }
        app.global::<Viewer>().set_editing(false);
        list_notes(&app);
    });
    let weak = app.as_weak();
    viewer.on_remove_mark(move || {
        let Some(app) = weak.upgrade() else { return };
        if let Some(id) = STATE.with(|s| s.borrow_mut().editing.take()) {
            crate::marks::forget_mark(id);
        }
        app.global::<Viewer>().set_editing(false);
        marks_changed(&app);
    });
    let weak = app.as_weak();
    viewer.on_go_to_note(move |at| {
        let Some(app) = weak.upgrade() else { return };
        let page = STATE.with(|s| s.borrow().listed.get(at.max(0) as usize).map(|(_, page)| *page));
        if let Some(page) = page {
            go_to(&app, page);
        }
    });
    let weak = app.as_weak();
    viewer.on_remove_note(move |at| {
        let Some(app) = weak.upgrade() else { return };
        let id = STATE.with(|s| s.borrow().listed.get(at.max(0) as usize).map(|(id, _)| *id));
        if let Some(id) = id {
            crate::marks::forget_mark(id);
            marks_changed(&app);
        }
    });
    let weak = app.as_weak();
    viewer.on_export_notes(move |format| {
        let Some(app) = weak.upgrade() else { return };
        let (key, title, author) = STATE.with(|s| {
            let s = s.borrow();
            (s.key.clone(), s.title.clone(), s.author.clone())
        });
        crate::marks::export_pages(&app, &key, &title, &author, format);
    });
    let weak = app.as_weak();
    viewer.on_unlock(move |password, remember| {
        let Some(app) = weak.upgrade() else { return };
        if let Some(index) = LOCKED.with(|l| *l.borrow()) {
            open_with(&app, index, Some(password.to_string()), remember);
        }
    });
}

fn go_to(app: &App, index: usize) {
    let viewer = app.global::<Viewer>();
    if viewer.get_layout() == 2 {
        let top: f32 = STATE.with(|s| s.borrow().ratios.iter().take(index).sum());
        viewer.set_strip_at(top);
        viewer.set_strip_moves(viewer.get_strip_moves() + 1);
        scrolled(app, top);
    } else {
        show(app, index, None);
    }
}
