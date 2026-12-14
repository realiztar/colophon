//! The book's lists beyond its contents: its pictures, tables and
//! equations, the pages of the printed edition it follows, and its
//! landmarks. Read on a thread of their own when a book opens, as finding
//! the pictures takes a pass over every document.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use colophon_epub::FigureKind;
use colophon_spike_ui::worker::Target;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{App, Guide, GuideEntry};

/// Where an entry leads: a document of the reading order, and an element
/// in it.
type Place = (usize, Option<String>);

thread_local! {
    /// The places of the three lists: pictures, printed pages, landmarks.
    static PLACES: RefCell<[Vec<Place>; 3]> = RefCell::default();
}

/// Each book opened: lists of an earlier one that arrive late are dropped.
static OPENED: AtomicU64 = AtomicU64::new(0);

fn entries(items: Vec<(String, String)>) -> ModelRc<GuideEntry> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(|(label, kind)| GuideEntry { label: label.into(), kind: kind.into() })
            .collect::<Vec<_>>(),
    ))
}

/// The lists of the book at `path`, which just opened.
pub fn opened(app: &App, path: PathBuf) {
    closed(app);
    let opened = OPENED.fetch_add(1, Ordering::Relaxed) + 1;
    let spanish = crate::with_state(|s| s.lang.is_spanish()) == Some(true);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Ok(book) = colophon_epub::Book::open(&path) else { return };
        let mut counts = [0usize; 6];
        let mut figures = Vec::new();
        let mut figure_places = Vec::new();
        // Pictures inside a book with hundreds of them (a picture book)
        // make a long list; the tables and figures with captions matter
        // most, so the first 400 will do.
        for figure in book.figures().into_iter().take(400) {
            let (slot, word) = match (figure.kind, spanish) {
                (FigureKind::Image, false) => (0, "Picture"),
                (FigureKind::Image, true) => (0, "Imagen"),
                (FigureKind::Figure, false) => (1, "Figure"),
                (FigureKind::Figure, true) => (1, "Figura"),
                (FigureKind::Table, false) => (2, "Table"),
                (FigureKind::Table, true) => (2, "Tabla"),
                (FigureKind::Equation, false) => (3, "Equation"),
                (FigureKind::Equation, true) => (3, "Ecuación"),
                (FigureKind::Audio, _) => (4, "Audio"),
                (FigureKind::Video, _) => (5, "Video"),
            };
            counts[slot] += 1;
            let kind = format!("{word} {}", counts[slot]);
            // Without a caption, its kind and number are its name.
            let caption = figure.label.trim();
            figures.push(if caption.is_empty() {
                (kind, String::new())
            } else {
                (caption.to_string(), kind)
            });
            figure_places.push((figure.spine_index, figure.id));
        }
        let mut pages = Vec::new();
        let mut page_places = Vec::new();
        for page in book.page_list() {
            let Some(document) = page.spine_index else { continue };
            let label =
                if spanish { format!("Página {}", page.label) } else { format!("Page {}", page.label) };
            pages.push((label, String::new()));
            page_places.push((document, page.fragment));
        }
        let mut landmarks = Vec::new();
        let mut landmark_places = Vec::new();
        for landmark in book.landmarks() {
            let Some(document) = landmark.spine_index else { continue };
            let label = if landmark.label.trim().is_empty() {
                landmark_name(&landmark.kind, spanish).to_string()
            } else {
                landmark.label.trim().to_string()
            };
            landmarks.push((label, String::new()));
            landmark_places.push((document, landmark.fragment));
        }
        let _ = weak.upgrade_in_event_loop(move |app| {
            if OPENED.load(Ordering::Relaxed) != opened || !app.get_reading() {
                return;
            }
            PLACES.with(|p| *p.borrow_mut() = [figure_places, page_places, landmark_places]);
            let guide = app.global::<Guide>();
            guide.set_figures(entries(figures));
            guide.set_pages(entries(pages));
            guide.set_landmarks(entries(landmarks));
        });
    });
}

/// A landmark without a label of its own, by what it is.
fn landmark_name(kind: &str, spanish: bool) -> &'static str {
    match (kind, spanish) {
        ("cover", false) => "Cover",
        ("cover", true) => "Tapa",
        ("titlepage", false) => "Title page",
        ("titlepage", true) => "Portada",
        ("toc", false) => "Contents",
        ("toc", true) => "Índice",
        ("bodymatter", false) => "Start of the text",
        ("bodymatter", true) => "Comienzo del texto",
        ("index", false) => "Index",
        ("index", true) => "Índice analítico",
        ("bibliography", false) => "Bibliography",
        ("bibliography", true) => "Bibliografía",
        ("glossary", false) => "Glossary",
        ("glossary", true) => "Glosario",
        ("loi", false) => "List of pictures",
        ("loi", true) => "Lista de imágenes",
        ("lot", false) => "List of tables",
        ("lot", true) => "Lista de tablas",
        (_, false) => "Section",
        (_, true) => "Sección",
    }
}

/// The book closed, or another opens: its lists go.
pub fn closed(app: &App) {
    PLACES.with(|p| *p.borrow_mut() = Default::default());
    let guide = app.global::<Guide>();
    guide.set_figures(ModelRc::default());
    guide.set_pages(ModelRc::default());
    guide.set_landmarks(ModelRc::default());
    guide.set_list(0);
}

pub fn connect(app: &App) {
    let weak = app.as_weak();
    app.global::<Guide>().on_go_to(move |list, index| {
        let Some(app) = weak.upgrade() else { return };
        let place = PLACES.with(|p| {
            let p = p.borrow();
            let list = usize::try_from(list - 1).ok()?;
            p.get(list)?.get(usize::try_from(index).ok()?).cloned()
        });
        if let Some((document, fragment)) = place {
            crate::reading::jump(&app, Target::Document { document, fragment });
        }
    });
}
