//! What the reader marks in a book: highlights in five colors or a line
//! under the words, each with a note if they want, and the list of them.
//!
//! They are kept in `highlights.json` in the library's folder, every book's
//! together, each with the book's key and its two ends as EPUB CFIs, so
//! they stay where they were whatever the font or the size of the window.
//! They stay on the computer; the list exports to Markdown, JSON or text.
//!
//! Selecting text asks the page worker where the words are; the bar over
//! the selection copies, marks, notes, looks words up or searches them.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::channel;

use colophon_spike_ui::pages::{Mark, Place, Selected};
use colophon_spike_ui::worker::{PageCommand, Target};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{App, MarkEntry, Marking, SelRect, Zoom};
use crate::with_state;

/// The colors of the bar, in its order, and their names for the exports.
const COLORS: [([u8; 3], &str); 5] = [
    ([0xf4, 0xcc, 0x45], "yellow"),
    ([0x98, 0xd4, 0x7c], "green"),
    ([0x86, 0xbd, 0xf0], "blue"),
    ([0xf3, 0xa0, 0xc4], "pink"),
    ([0xf5, 0xae, 0x66], "orange"),
];

/// A highlight, as `highlights.json` keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Saved {
    id: u64,
    /// The book's key.
    key: String,
    document: usize,
    start: String,
    end: String,
    text: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    color: usize,
    #[serde(default)]
    underline: bool,
    #[serde(default)]
    chapter: String,
    /// How far into the book, 0 to 1.
    #[serde(default)]
    progress: f32,
    /// When it was made, in seconds since 1970.
    #[serde(default)]
    created: i64,
    /// On a book of pages (a PDF): the page, counted from 0, and the boxes
    /// the words cover, in fractions of the page. EPUB highlights have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    boxes: Vec<[f32; 4]>,
}

impl Saved {
    fn rgb(&self) -> [u8; 3] {
        COLORS[self.color.min(COLORS.len() - 1)].0
    }

    fn mark(&self) -> Mark {
        Mark {
            id: self.id,
            document: self.document,
            start: self.start.clone(),
            end: self.end.clone(),
            color: self.rgb(),
            underline: self.underline,
        }
    }
}

#[derive(Default)]
struct Marks {
    file: Option<PathBuf>,
    all: Vec<Saved>,
    /// The open book's key.
    key: Option<String>,
    /// The selection on screen.
    selected: Option<Selected>,
    /// The highlight the bar is for, when a tap found one.
    editing: Option<u64>,
    /// The highlight the note editor writes to.
    noting: Option<u64>,
    /// A selection asked for while the worker answers the last one: only
    /// the newest is sent next.
    asking: bool,
    waiting: Option<(f32, f32, f32, f32, bool)>,
    /// The list on screen, the open book's highlights in the book's order.
    shown: Vec<u64>,
    model: Option<Rc<VecModel<MarkEntry>>>,
    /// The open book's highlights, as last sent to the pages.
    sent: Vec<Mark>,
    /// The sentence being read aloud, marked beside them.
    speaking: Option<Mark>,
}

thread_local! {
    static MARKS: RefCell<Marks> = RefCell::new(Marks::default());
}

/// Reads the highlights kept in `dir`.
pub fn load(dir: &Path) {
    let file = dir.join("highlights.json");
    let all: Vec<Saved> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).map_err(|e| log::warn!("highlights.json: {e}")).ok())
        .unwrap_or_default();
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.file = Some(file);
        m.all = all;
    });
}

fn save(m: &Marks) {
    let Some(file) = &m.file else { return };
    let written = serde_json::to_string_pretty(&m.all).map_err(|e| e.to_string()).and_then(|text| {
        let temp = file.with_extension("json.new");
        std::fs::write(&temp, text).and_then(|_| std::fs::rename(&temp, file)).map_err(|e| e.to_string())
    });
    if let Err(e) = written {
        log::error!("could not keep the highlights: {e}");
    }
}

/// A book opened: its highlights go to the pages and the list.
pub fn opened(app: &App, key: &str) {
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.key = Some(key.to_string());
        m.selected = None;
        m.editing = None;
    });
    hide(app);
    refresh(app);
}

pub fn closed(app: &App) {
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.key = None;
        m.selected = None;
        m.editing = None;
        m.sent.clear();
        m.speaking = None;
    });
    hide(app);
    let marking = app.global::<Marking>();
    marking.set_note_open(false);
    marking.set_lookup_open(false);
    app.global::<Zoom>().set_open(false);
}

/// A new page on screen: a selection on the old one goes.
pub fn page_changed(app: &App) {
    let selecting = MARKS.with(|m| {
        let mut m = m.borrow_mut();
        let any = m.selected.is_some() || m.editing.is_some();
        m.selected = None;
        m.editing = None;
        any
    });
    if selecting {
        hide(app);
    }
}

fn hide(app: &App) {
    let marking = app.global::<Marking>();
    marking.set_shown(false);
    marking.set_editing(false);
    marking.set_rects(ModelRc::default());
}

/// Sends the open book's highlights to the pages, and shows the list.
fn refresh(app: &App) {
    let (marks, entries) = MARKS.with(|m| {
        let mut m = m.borrow_mut();
        let key = m.key.clone().unwrap_or_default();
        let mut mine: Vec<&Saved> = m.all.iter().filter(|s| s.key == key).collect();
        mine.sort_by(|a, b| {
            (a.document, a.progress, a.created).partial_cmp(&(b.document, b.progress, b.created)).unwrap()
        });
        let marks: Vec<Mark> = mine.iter().map(|s| s.mark()).collect();
        let entries: Vec<MarkEntry> = mine
            .iter()
            .map(|s| {
                let [r, g, b] = s.rgb();
                MarkEntry {
                    text: s.text.as_str().into(),
                    note: s.note.as_str().into(),
                    chapter: s.chapter.as_str().into(),
                    r#where: format!("{:.0} %", s.progress * 100.0).into(),
                    color: slint::Color::from_rgb_u8(r, g, b),
                    underline: s.underline,
                }
            })
            .collect();
        m.shown = mine.iter().map(|s| s.id).collect();
        (marks, entries)
    });
    let marks = MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.sent = marks;
        m.sent.iter().cloned().chain(m.speaking.clone()).collect()
    });
    with_state(|s| s.pages.send(PageCommand::Highlights(marks)));
    let model =
        MARKS.with(|m| m.borrow_mut().model.get_or_insert_with(|| Rc::new(VecModel::default())).clone());
    model.set_vec(entries);
    app.global::<Marking>().set_marks(ModelRc::from(model));
}

/// Asks the worker for the text between two points, fractions of the page
/// image; `words` takes whole words, for a press that holds.
fn select(app: &App, from_x: f32, from_y: f32, to_x: f32, to_y: f32, words: bool) {
    let busy = MARKS.with(|m| {
        let mut m = m.borrow_mut();
        if m.asking {
            m.waiting = Some((from_x, from_y, to_x, to_y, words));
            return true;
        }
        m.asking = true;
        false
    });
    if busy {
        return;
    }
    let (reply, answer) = channel();
    let sent = with_state(|s| {
        if s.reading.is_none() {
            return false;
        }
        s.pages.send(PageCommand::Select { from: (from_x, from_y), to: (to_x, to_y), words, reply });
        true
    });
    if sent != Some(true) {
        MARKS.with(|m| m.borrow_mut().asking = false);
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let selected = answer.recv().ok().flatten();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let next = MARKS.with(|m| {
                let mut m = m.borrow_mut();
                m.asking = false;
                m.waiting.take()
            });
            selected_arrived(&app, selected);
            if let Some((a, b, c, d, words)) = next {
                select(&app, a, b, c, d, words);
            }
        });
    });
}

fn selected_arrived(app: &App, selected: Option<Selected>) {
    let marking = app.global::<Marking>();
    let Some(selected) = selected.filter(|s| !s.rects.is_empty() && !s.text.trim().is_empty()) else {
        return;
    };
    let rects: Vec<SelRect> =
        selected.rects.iter().map(|r| SelRect { x: r[0], y: r[1], w: r[2], h: r[3] }).collect();
    let left = selected.rects.iter().map(|r| r[0]).fold(f32::MAX, f32::min);
    let right = selected.rects.iter().map(|r| r[0] + r[2]).fold(f32::MIN, f32::max);
    let top = selected.rects.iter().map(|r| r[1]).fold(f32::MAX, f32::min);
    let bottom = selected.rects.iter().map(|r| r[1] + r[3]).fold(f32::MIN, f32::max);
    marking.set_rects(ModelRc::new(VecModel::from(rects)));
    marking.set_text(selected.text.as_str().into());
    marking.set_bar_x((left + right) / 2.0);
    marking.set_bar_top(top);
    marking.set_bar_bottom(bottom);
    marking.set_editing(false);
    marking.set_mark_color(-1);
    marking.set_mark_underline(false);
    marking.set_mark_has_note(false);
    marking.set_shown(true);
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.selected = Some(selected);
        m.editing = None;
    });
}

/// The text selected on the pages, if any.
pub fn selection() -> Option<Selected> {
    MARKS.with(|m| m.borrow().selected.clone())
}

/// A tap found highlight `id` at `x`, `y` (fractions of the page image):
/// the bar shows, to change it.
/// Marks the sentence being read aloud on the pages, or none.
pub fn speaking(mark: Option<Mark>) {
    let marks = MARKS.with(|m| {
        let mut m = m.borrow_mut();
        if m.speaking == mark {
            return None;
        }
        m.speaking = mark;
        Some(m.sent.iter().cloned().chain(m.speaking.clone()).collect())
    });
    if let Some(marks) = marks {
        with_state(|s| s.pages.send(PageCommand::Highlights(marks)));
    }
}

pub fn tapped(app: &App, id: u64, x: f32, y: f32, _side: i32) {
    let Some(saved) = MARKS.with(|m| m.borrow().all.iter().find(|s| s.id == id).cloned()) else { return };
    let marking = app.global::<Marking>();
    marking.set_rects(ModelRc::default());
    marking.set_text(saved.text.as_str().into());
    marking.set_bar_x(x);
    marking.set_bar_top((y - 0.02).max(0.0));
    marking.set_bar_bottom((y + 0.02).min(1.0));
    marking.set_editing(true);
    marking.set_mark_color(saved.color as i32);
    marking.set_mark_underline(saved.underline);
    marking.set_mark_has_note(!saved.note.is_empty());
    marking.set_shown(true);
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.selected = None;
        m.editing = Some(id);
    });
}

/// Keeps the selection as a highlight, or changes the one tapped; returns
/// its id.
fn mark(app: &App, color: usize, underline: bool) -> Option<u64> {
    let color = color.min(COLORS.len() - 1);
    let here = crate::reading::here();
    let id = MARKS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(id) = m.editing {
            let saved = m.all.iter_mut().find(|s| s.id == id)?;
            if underline && saved.underline && saved.color == color {
                // The line again: back to a highlight.
                saved.underline = false;
            } else {
                saved.color = color;
                saved.underline = underline;
            }
            save(&m);
            return Some(id);
        }
        let selected = m.selected.take()?;
        let (key, chapter, progress) = here.clone()?;
        let id = m.all.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let chapter = match crate::reading::chapter_of(selected.document) {
            name if name.is_empty() => chapter,
            name => name,
        };
        m.all.push(Saved {
            id,
            key,
            document: selected.document,
            start: selected.start,
            end: selected.end,
            text: selected.text,
            note: String::new(),
            color,
            underline,
            chapter,
            progress,
            created: chrono::Utc::now().timestamp(),
            page: None,
            boxes: Vec::new(),
        });
        save(&m);
        Some(id)
    })?;
    let marking = app.global::<Marking>();
    marking.set_last_color(color as i32);
    marking.set_last_underline(underline);
    refresh(app);
    Some(id)
}

fn clear(app: &App) {
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.selected = None;
        m.editing = None;
    });
    hide(app);
}

/// Opens the note editor for the highlight tapped, or for the selection,
/// kept first as a highlight.
fn note(app: &App) {
    let marking = app.global::<Marking>();
    let editing = MARKS.with(|m| m.borrow().editing);
    let id = match editing {
        Some(id) => Some(id),
        None => mark(app, marking.get_last_color().max(0) as usize, marking.get_last_underline()),
    };
    let Some(id) = id else { return };
    let Some(saved) = MARKS.with(|m| m.borrow().all.iter().find(|s| s.id == id).cloned()) else { return };
    MARKS.with(|m| m.borrow_mut().noting = Some(id));
    clear(app);
    marking.set_note_quote(saved.text.as_str().into());
    marking.set_note_draft(saved.note.as_str().into());
    marking.set_note_open(true);
}

fn save_note(app: &App, text: &str) {
    let text = text.trim().to_string();
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        let Some(id) = m.noting.take() else { return };
        if let Some(saved) = m.all.iter_mut().find(|s| s.id == id) {
            saved.note = text;
        }
        save(&m);
    });
    app.global::<Marking>().set_note_open(false);
    refresh(app);
}

fn remove(app: &App, id: u64) {
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.all.retain(|s| s.id != id);
        save(&m);
    });
    clear(app);
    refresh(app);
}

fn shown_id(index: i32) -> Option<u64> {
    MARKS.with(|m| m.borrow().shown.get(usize::try_from(index).ok()?).copied())
}

/// To highlight `index` of the list, in the book.
fn go_to(app: &App, index: i32) {
    let Some(id) = shown_id(index) else { return };
    let Some(saved) = MARKS.with(|m| m.borrow().all.iter().find(|s| s.id == id).cloned()) else { return };
    crate::reading::jump(app, Target::Place(Place { document: saved.document, cfi: saved.start }));
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

/// The open book's highlights in `format`: 0 Markdown, 1 JSON, 2 text.
fn export_text(format: i32) -> Option<(String, &'static str)> {
    let (title, author) = with_state(|s| {
        let book = s.reading.and_then(|i| s.books.get(i))?;
        Some((book.title.clone(), book.author.clone()))
    })
    .flatten()?;
    MARKS.with(|m| {
        let m = m.borrow();
        let mine: Vec<&Saved> = m.shown.iter().filter_map(|id| m.all.iter().find(|s| s.id == *id)).collect();
        listed(&title, &author, &mine, format, spanish())
    })
}

/// Where a highlight is, for the exports: its chapter, or its page.
fn place_of(s: &Saved, spanish: bool) -> String {
    match s.page {
        Some(page) if spanish => format!("Página {}", page + 1),
        Some(page) => format!("Page {}", page + 1),
        None => s.chapter.clone(),
    }
}

/// Highlights written out in `format`: 0 Markdown, 1 JSON, 2 text.
fn listed(
    title: &str,
    author: &str,
    mine: &[&Saved],
    format: i32,
    spanish: bool,
) -> Option<(String, &'static str)> {
    if mine.is_empty() {
        return None;
    }
    Some(match format {
        1 => {
            let list: Vec<serde_json::Value> = mine
                .iter()
                .map(|s| {
                    let mut entry = serde_json::json!({
                        "text": s.text,
                        "note": s.note,
                        "chapter": s.chapter,
                        "progress": (s.progress * 1000.0).round() / 1000.0,
                        "color": COLORS[s.color.min(COLORS.len() - 1)].1,
                        "style": if s.underline { "underline" } else { "highlight" },
                        "document": s.document,
                        "start": s.start,
                        "end": s.end,
                        "created": chrono::DateTime::from_timestamp(s.created, 0)
                            .map(|t| t.to_rfc3339())
                            .unwrap_or_default(),
                    });
                    if let Some(page) = s.page {
                        entry["page"] = serde_json::json!(page + 1);
                        entry["boxes"] = serde_json::json!(s.boxes);
                    }
                    entry
                })
                .collect();
            let all = serde_json::json!({ "title": title, "author": author, "highlights": list });
            (serde_json::to_string_pretty(&all).unwrap_or_default(), "json")
        }
        2 => {
            let mut out = format!("{title}\n{author}\n");
            for s in mine {
                let place = place_of(s, spanish);
                out.push_str(&format!("\n[{place}, {:.0} %]\n“{}”\n", s.progress * 100.0, s.text));
                if !s.note.is_empty() {
                    out.push_str(&format!("{}: {}\n", if spanish { "Nota" } else { "Note" }, s.note));
                }
            }
            (out, "txt")
        }
        _ => {
            let mut out = format!("# {title}\n\n*{author}*\n");
            let mut part = None;
            for s in mine {
                let place = place_of(s, spanish);
                if part.as_ref() != Some(&place) && !place.is_empty() {
                    out.push_str(&format!("\n## {place}\n"));
                    part = Some(place);
                }
                out.push_str(&format!("\n> {}\n", s.text.replace('\n', "\n> ")));
                if !s.note.is_empty() {
                    out.push_str(&format!("\n{}\n", s.note));
                }
            }
            (out, "md")
        }
    })
}

/// Saves the list where the reader chooses.
fn export(app: &App, format: i32) {
    let spanish = spanish();
    let Some((text, extension)) = export_text(format) else {
        let message = if spanish { "No hay subrayados para exportar." } else { "No highlights to export." };
        crate::notify(app, message.into());
        return;
    };
    let title = with_state(|s| s.reading.and_then(|i| s.books.get(i)).map(|b| b.title.clone())).flatten();
    save_list(app, &title.unwrap_or_default(), text, extension);
}

/// Saves a list of highlights of the book called `title`.
fn save_list(app: &App, title: &str, text: String, extension: &'static str) {
    let spanish = spanish();
    let stem: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let name = format!("{stem} - {}.{extension}", if spanish { "subrayados" } else { "highlights" });
    save_document(app, name, extension, text.into_bytes());
}

#[cfg(not(target_os = "android"))]
fn save_document(app: &App, name: String, extension: &'static str, bytes: Vec<u8>) {
    let weak = app.as_weak();
    let spanish = spanish();
    std::thread::spawn(move || {
        let kind = match extension {
            "md" => "Markdown",
            "json" => "JSON",
            _ => {
                if spanish {
                    "Texto"
                } else {
                    "Text"
                }
            }
        };
        let picked = rfd::FileDialog::new().set_file_name(&name).add_filter(kind, &[extension]).save_file();
        let Some(path) = picked else { return };
        let message = match std::fs::write(&path, bytes) {
            Ok(()) if spanish => format!("Guardado en {}", path.display()),
            Ok(()) => format!("Saved to {}", path.display()),
            Err(e) if spanish => format!("No se pudo guardar: {e}"),
            Err(e) => format!("Could not save: {e}"),
        };
        let _ = weak.upgrade_in_event_loop(move |app| crate::notify(&app, message));
    });
}

#[cfg(target_os = "android")]
fn save_document(app: &App, name: String, extension: &'static str, bytes: Vec<u8>) {
    let mime = match extension {
        "md" => "text/markdown",
        "json" => "application/json",
        _ => "text/plain",
    };
    let spanish = spanish();
    let weak = app.as_weak();
    colophon_spike_ui::android_bridge::save_document(&name, mime, bytes, move |saved| {
        let message = match (saved, spanish) {
            (true, true) => "Guardado",
            (true, false) => "Saved",
            (false, _) => return,
        };
        let _ = weak.upgrade_in_event_loop(move |app| crate::notify(&app, message.into()));
    });
}

/// A highlight on a page of a book of pages (a PDF), for the viewer.
#[derive(Debug, Clone)]
pub struct PageMark {
    pub id: u64,
    pub page: usize,
    pub boxes: Vec<[f32; 4]>,
    pub text: String,
    pub note: String,
    pub color: usize,
    pub rgb: [u8; 3],
    pub underline: bool,
}

/// The highlights on the pages of the book with `key`, in page order.
pub fn page_marks(key: &str) -> Vec<PageMark> {
    MARKS.with(|m| {
        let m = m.borrow();
        let mut mine: Vec<&Saved> = m.all.iter().filter(|s| s.key == key && s.page.is_some()).collect();
        mine.sort_by_key(|s| (s.page, s.created, s.id));
        mine.iter()
            .map(|s| PageMark {
                id: s.id,
                page: s.page.unwrap_or(0),
                boxes: s.boxes.clone(),
                text: s.text.clone(),
                note: s.note.clone(),
                color: s.color.min(COLORS.len() - 1),
                rgb: s.rgb(),
                underline: s.underline,
            })
            .collect()
    })
}

/// Keeps a highlight on page `page` of the book with `key`.
pub fn add_page_mark(
    key: &str,
    page: usize,
    boxes: Vec<[f32; 4]>,
    text: String,
    color: usize,
    underline: bool,
    progress: f32,
) -> u64 {
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        let id = m.all.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        m.all.push(Saved {
            id,
            key: key.to_string(),
            document: 0,
            start: String::new(),
            end: String::new(),
            text,
            note: String::new(),
            color: color.min(COLORS.len() - 1),
            underline,
            chapter: String::new(),
            progress,
            created: chrono::Utc::now().timestamp(),
            page: Some(page),
            boxes,
        });
        save(&m);
        id
    })
}

/// Changes highlight `id`'s color or line, its note, or removes it.
pub fn restyle(id: u64, color: usize, underline: bool) {
    change(id, |s| {
        s.color = color.min(COLORS.len() - 1);
        s.underline = underline;
    });
}

pub fn set_note(id: u64, note: &str) {
    change(id, |s| s.note = note.trim().to_string());
}

pub fn forget_mark(id: u64) {
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.all.retain(|s| s.id != id);
        save(&m);
    });
}

fn change(id: u64, f: impl FnOnce(&mut Saved)) {
    MARKS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(saved) = m.all.iter_mut().find(|s| s.id == id) {
            f(saved);
            save(&m);
        }
    });
}

/// Saves the page highlights of the book with `key` where the reader
/// chooses, in `format`: 0 Markdown, 1 JSON, 2 text.
pub fn export_pages(app: &App, key: &str, title: &str, author: &str, format: i32) {
    let listed = MARKS.with(|m| {
        let m = m.borrow();
        let mut mine: Vec<&Saved> = m.all.iter().filter(|s| s.key == key && s.page.is_some()).collect();
        mine.sort_by_key(|s| (s.page, s.created, s.id));
        listed(title, author, &mine, format, spanish())
    });
    match listed {
        Some((text, extension)) => save_list(app, title, text, extension),
        None => {
            let message =
                if spanish() { "No hay subrayados para exportar." } else { "No highlights to export." };
            crate::notify(app, message.into());
        }
    }
}

/// Shows picture `path` of the book large, to zoom in.
pub fn show_image(app: &App, path: &str) {
    let (reply, answer) = channel();
    let sent = with_state(|s| {
        s.pages.send(PageCommand::Resource { path: path.to_string(), reply });
        true
    });
    if sent != Some(true) {
        return;
    }
    let svg = path.to_ascii_lowercase().ends_with(".svg");
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Some(bytes) = answer.recv().ok().flatten() else { return };
        // Decoded here, off the event loop; SVG is drawn by Slint itself.
        let decoded = if svg {
            None
        } else {
            image::load_from_memory(&bytes).ok().map(|picture| {
                let rgba = picture.to_rgba8();
                let mut buffer =
                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(rgba.width(), rgba.height());
                buffer.make_mut_bytes().copy_from_slice(rgba.as_raw());
                buffer
            })
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            let picture = match decoded {
                Some(buffer) => slint::Image::from_rgba8(buffer),
                None => match slint::Image::load_from_svg_data(&bytes) {
                    Ok(picture) => picture,
                    Err(_) => return,
                },
            };
            let zoom = app.global::<Zoom>();
            zoom.set_picture(picture);
            zoom.set_open(true);
        });
    });
}

/// Connects the bar, the note editor and the list.
pub fn connect(app: &App) {
    let marking = app.global::<Marking>();
    let weak = app.as_weak();
    marking.on_select(move |a, b, c, d, words| {
        if let Some(app) = weak.upgrade() {
            select(&app, a, b, c, d, words);
        }
    });
    let weak = app.as_weak();
    marking.on_clear(move || {
        if let Some(app) = weak.upgrade() {
            clear(&app);
        }
    });
    let weak = app.as_weak();
    marking.on_mark(move |color, underline| {
        if let Some(app) = weak.upgrade() {
            mark(&app, color.max(0) as usize, underline);
            clear(&app);
        }
    });
    let weak = app.as_weak();
    marking.on_note(move || {
        if let Some(app) = weak.upgrade() {
            note(&app);
        }
    });
    let weak = app.as_weak();
    marking.on_save_note(move |text| {
        if let Some(app) = weak.upgrade() {
            save_note(&app, &text);
        }
    });
    let weak = app.as_weak();
    marking.on_remove(move || {
        if let Some(app) = weak.upgrade()
            && let Some(id) = MARKS.with(|m| m.borrow().editing)
        {
            remove(&app, id);
        }
    });
    let weak = app.as_weak();
    marking.on_remove_at(move |index| {
        if let Some(app) = weak.upgrade()
            && let Some(id) = shown_id(index)
        {
            remove(&app, id);
        }
    });
    let weak = app.as_weak();
    marking.on_copied(move || {
        if let Some(app) = weak.upgrade() {
            crate::notify(&app, if spanish() { "Copiado" } else { "Copied" }.into());
            clear(&app);
        }
    });
    let weak = app.as_weak();
    marking.on_go_to(move |index| {
        if let Some(app) = weak.upgrade() {
            go_to(&app, index);
        }
    });
    let weak = app.as_weak();
    marking.on_export(move |format| {
        if let Some(app) = weak.upgrade() {
            export(&app, format);
        }
    });
    let weak = app.as_weak();
    marking.on_search_text(move || {
        if let Some(app) = weak.upgrade() {
            let text = app.global::<Marking>().get_text().to_string();
            let query: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let query: String = query.chars().take(80).collect();
            clear(&app);
            app.global::<crate::ui::Finder>().set_query(query.as_str().into());
            app.set_reader_panel(2);
            crate::reading::search(&app, &query);
        }
    });
    let weak = app.as_weak();
    marking.on_look_up(move |tab| {
        if let Some(app) = weak.upgrade() {
            let text = app.global::<Marking>().get_text().to_string();
            if tab == 2 {
                app.global::<Marking>().set_lookup_open(false);
                clear(&app);
                crate::assistant::act_on_passage(&app, true, text);
            } else {
                crate::lookup::look_up(&app, tab, &text);
            }
        }
    });
    let weak = app.as_weak();
    marking.on_ask(move |_| {
        if let Some(app) = weak.upgrade() {
            let text = app.global::<Marking>().get_text().to_string();
            clear(&app);
            crate::assistant::act_on_passage(&app, false, text);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_page(page: usize, text: &str, note: &str) -> Saved {
        Saved {
            id: page as u64 + 1,
            key: "book".into(),
            document: 0,
            start: String::new(),
            end: String::new(),
            text: text.into(),
            note: note.into(),
            color: 2,
            underline: false,
            chapter: String::new(),
            progress: 0.5,
            created: 0,
            page: Some(page),
            boxes: vec![[0.1, 0.2, 0.3, 0.04]],
        }
    }

    #[test]
    fn page_highlights_list_by_page_in_markdown() {
        let a = on_page(0, "The keeper watched the sea.", "It matters later.");
        let b = on_page(4, "The fog came in.", "");
        let (text, extension) = listed("Lighthouse", "Ana", &[&a, &b], 0, false).unwrap();
        assert_eq!(extension, "md");
        assert!(text.starts_with("# Lighthouse\n\n*Ana*\n"));
        assert!(text.contains("\n## Page 1\n\n> The keeper watched the sea.\n\nIt matters later.\n"));
        assert!(text.contains("\n## Page 5\n\n> The fog came in.\n"));
        let (spanish, _) = listed("Lighthouse", "Ana", &[&a], 2, true).unwrap();
        assert!(spanish.contains("[Página 1, 50 %]"));
        assert!(spanish.contains("Nota: It matters later."));
    }

    #[test]
    fn page_highlights_keep_their_page_and_boxes_in_json() {
        let a = on_page(2, "The fog came in.", "");
        let (text, extension) = listed("Lighthouse", "Ana", &[&a], 1, false).unwrap();
        assert_eq!(extension, "json");
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let entry = &value["highlights"][0];
        assert_eq!(entry["page"], 3);
        assert_eq!(entry["color"], "blue");
        assert_eq!(entry["boxes"][0].as_array().unwrap().len(), 4);
    }

    #[test]
    fn nothing_to_list_is_nothing() {
        assert!(listed("Lighthouse", "Ana", &[], 0, false).is_none());
    }

    #[test]
    fn epub_highlights_read_without_pages() {
        let old = r#"{"id":1,"key":"k","document":3,"start":"/4/2","end":"/4/4","text":"Hi"}"#;
        let saved: Saved = serde_json::from_str(old).unwrap();
        assert_eq!(saved.page, None);
        assert!(saved.boxes.is_empty());
        let again = serde_json::to_string(&saved).unwrap();
        assert!(!again.contains("page") && !again.contains("boxes"));
    }
}
