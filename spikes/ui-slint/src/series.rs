//! Comics of a series, together. What each comic says of its series,
//! volume and number (its ComicInfo, or else the name of the file it came
//! from) is read once, on a thread, and kept in `series.tsv` in the
//! library's folder: key, series, volume, number, title.
//!
//! The library shows the comics of a series as one card, which opens the
//! series' page: its issues in order (volume, then number, then title),
//! how far each was read, and Continue, the first one not finished. At the
//! end of a comic, the page viewer offers the next issue.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use colophon_spike_ui::catalog::Kind;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::ui::{App, Series, SeriesCard, Viewer};
use crate::{home, with_state};

/// What a comic says of its place in a series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Issue {
    pub series: String,
    pub volume: Option<u32>,
    /// As written: "12", "12.5", "1a".
    pub number: Option<String>,
    pub title: String,
}

#[derive(Default)]
struct Shelf {
    file: Option<PathBuf>,
    /// What each comic says, by key; `None` for one in no series.
    issues: HashMap<String, Option<Issue>>,
    scanning: bool,
    /// The series whose page is open, folded.
    open: Option<String>,
    /// That page's first issue not finished.
    unfinished: Option<usize>,
    /// The issue after the comic in the page viewer.
    next: Option<usize>,
}

thread_local! {
    static SHELF: RefCell<Shelf> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut Shelf) -> R) -> R {
    SHELF.with(|s| f(&mut s.borrow_mut()))
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()).unwrap_or(false)
}

/// A series' name, to match: case, spaces and punctuation around it don't
/// count.
fn fold(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(['-', '–', ':', '.'])
        .trim()
        .to_lowercase()
}

/// Reads `series.tsv` in `dir`.
pub fn load(dir: &Path) {
    let file = dir.join("series.tsv");
    let issues = std::fs::read_to_string(&file).map(|text| parse(&text)).unwrap_or_default();
    with(|s| {
        s.file = Some(file);
        s.issues = issues;
    });
}

fn parse(text: &str) -> HashMap<String, Option<Issue>> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let key = fields.next()?.to_string();
            let series = fields.next().unwrap_or_default().to_string();
            let volume = fields.next().and_then(|v| v.parse().ok());
            let number = fields.next().filter(|n| !n.is_empty()).map(str::to_string);
            let title = fields.next().unwrap_or_default().to_string();
            let issue = (!series.is_empty()).then_some(Issue { series, volume, number, title });
            (!key.is_empty()).then_some((key, issue))
        })
        .collect()
}

fn text(issues: &HashMap<String, Option<Issue>>) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let mut lines: Vec<String> = issues
        .iter()
        .map(|(key, issue)| match issue {
            Some(i) => format!(
                "{key}\t{}\t{}\t{}\t{}",
                clean(&i.series),
                i.volume.map(|v| v.to_string()).unwrap_or_default(),
                clean(i.number.as_deref().unwrap_or_default()),
                clean(&i.title)
            ),
            None => format!("{key}\t\t\t\t"),
        })
        .collect();
    lines.sort();
    format!("# Colophon's comics in series: key, series, volume, number, title.\n{}\n", lines.join("\n"))
}

fn save() {
    let (file, text) = with(|s| (s.file.clone(), text(&s.issues)));
    let Some(file) = file else { return };
    let partial = file.with_extension("part");
    if let Err(e) = std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, &file)) {
        log::warn!("series: {e}");
    }
}

/// Reads, on a thread, what the library's comics not read yet say of
/// their series; the library shows them together once they are.
pub fn scan(app: &App) {
    if with(|s| s.scanning) {
        return;
    }
    let known: HashSet<String> = with(|s| s.issues.keys().cloned().collect());
    let comics: Vec<(String, PathBuf, Option<PathBuf>)> = with_state(|s| {
        s.books
            .iter()
            .filter(|b| b.kind() == Kind::Comic && !known.contains(&b.key))
            .filter_map(|b| Some((b.key.clone(), b.epub()?.to_path_buf())))
            .collect::<Vec<_>>()
    })
    .unwrap_or_default()
    .into_iter()
    .map(|(key, path)| {
        let source = crate::curate::notes(&key).source;
        (key, path, source)
    })
    .collect();
    if comics.is_empty() {
        return;
    }
    with(|s| s.scanning = true);
    let weak = app.as_weak();
    let spawned = std::thread::Builder::new().name("series".into()).spawn(move || {
        let read: Vec<(String, Option<Issue>)> = comics
            .into_iter()
            .map(|(key, path, source)| {
                let issue = read_issue(&path, &key, source.as_deref());
                (key, issue)
            })
            .collect();
        let _ = weak.upgrade_in_event_loop(move |app| {
            with(|s| {
                s.scanning = false;
                s.issues.extend(read);
            });
            save();
            crate::curate::refresh(&app);
            // Comics added while it read.
            scan(&app);
        });
    });
    if spawned.is_err() {
        with(|s| s.scanning = false);
    }
}

/// What the comic at `path` says of its series. The library names its
/// copies after their key, so what that name seems to say is not the
/// comic's: the name of the file it came from (`original`) is read instead.
fn read_issue(path: &Path, key: &str, original: Option<&Path>) -> Option<Issue> {
    let comic = match colophon_comic::Comic::open(path) {
        Ok(comic) => comic,
        Err(e) => {
            log::warn!("series: {}: {e}", path.display());
            return None;
        }
    };
    let mut info = comic.info().clone();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(key);
    let made_up = colophon_comic::Info::from_name(stem);
    if made_up.series.is_some() && info.series == made_up.series {
        info.series = None;
        if info.number == made_up.number {
            info.number = None;
        }
        if info.volume == made_up.volume {
            info.volume = None;
        }
    }
    if let Some(stem) = original.and_then(Path::file_stem).and_then(|s| s.to_str()) {
        info.complete_from_name(stem);
    }
    let series = info.series.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())?;
    Some(Issue { series, volume: info.volume, number: info.number, title: info.title.unwrap_or_default() })
}

/// Issues in reading order: by volume, then number, then title.
fn order(a: &Issue, b: &Issue) -> Ordering {
    let number = |x: &Option<String>, y: &Option<String>| match (x, y) {
        (Some(x), Some(y)) => colophon_comic::natural_order(x, y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    };
    a.volume
        .cmp(&b.volume)
        .then_with(|| number(&a.number, &b.number))
        .then_with(|| colophon_comic::natural_order(&a.title, &b.title))
}

/// A book of the library: its place, key, title and progress.
struct Member {
    id: usize,
    key: String,
    title: String,
    progress: f32,
}

/// The library's comics in series, each series' books in order.
fn series() -> HashMap<String, Vec<(Member, Issue)>> {
    let books: Vec<Member> = with_state(|s| {
        s.books
            .iter()
            .map(|b| Member { id: b.id, key: b.key.clone(), title: b.title.clone(), progress: b.progress })
            .collect()
    })
    .unwrap_or_default();
    let mut all: HashMap<String, Vec<(Member, Issue)>> = HashMap::new();
    with(|s| {
        for book in books {
            if let Some(Some(issue)) = s.issues.get(&book.key) {
                all.entry(fold(&issue.series)).or_default().push((book, issue.clone()));
            }
        }
    });
    for members in all.values_mut() {
        members.sort_by(|(a, x), (b, y)| order(x, y).then(a.id.cmp(&b.id)));
    }
    all
}

/// "5 issues · 2 read".
fn count_text(count: usize, read: usize, spanish: bool) -> String {
    match (spanish, count == 1) {
        (true, true) => format!("1 número · {read} leído"),
        (true, false) => format!("{count} números · {read} {}", if read == 1 { "leído" } else { "leídos" }),
        (false, true) => format!("1 issue · {read} read"),
        (false, false) => format!("{count} issues · {read} read"),
    }
}

/// What the grid shows of `shown`, the books in their order: the comics
/// of a series that shows two or more become one card, where the first
/// of them was. Returns the grid's entries (a book's place, or `-1 - card`
/// for a card) and, for each, the book whose cover it shows.
pub fn group(app: &App, shown: &[usize]) -> (Vec<i32>, Vec<usize>) {
    let all = series();
    let spanish = spanish();
    let by_id: HashMap<usize, &str> = all
        .iter()
        .flat_map(|(name, members)| members.iter().map(move |(m, _)| (m.id, name.as_str())))
        .collect();
    let mut shown_of: HashMap<&str, usize> = HashMap::new();
    for id in shown {
        if let Some(name) = by_id.get(id) {
            *shown_of.entry(name).or_default() += 1;
        }
    }
    let mut entries = Vec::with_capacity(shown.len());
    let mut covers = Vec::with_capacity(shown.len());
    let mut cards: Vec<SeriesCard> = Vec::new();
    let mut carded: HashMap<&str, usize> = HashMap::new();
    let mut folded = 0;
    for &id in shown {
        let name = by_id.get(&id).copied().filter(|name| shown_of.get(name).is_some_and(|n| *n >= 2));
        let Some(name) = name else {
            entries.push(id as i32);
            covers.push(id);
            continue;
        };
        folded += 1;
        if carded.contains_key(name) {
            continue;
        }
        let members = &all[name];
        let read = members.iter().filter(|(m, _)| m.progress >= home::FINISHED).count();
        let first = members[0].0.id;
        carded.insert(name, cards.len());
        entries.push(-1 - cards.len() as i32);
        covers.push(first);
        cards.push(SeriesCard {
            name: members[0].1.series.as_str().into(),
            first: first as i32,
            count: members.len() as i32,
            note: count_text(members.len(), read, spanish).into(),
        });
    }
    let global = app.global::<Series>();
    global.set_folded((folded - cards.len()) as i32);
    global.set_cards(ModelRc::new(VecModel::from(cards)));
    (entries, covers)
}

/// After the grid: the open series' page follows what changed (progress,
/// books in and out), and its covers are the ones asked for.
pub fn refresh_page(app: &App) {
    show_page(app);
}

/// "Vol. 2 · #3".
fn issue_text(issue: &Issue, spanish: bool) -> String {
    let mut parts = Vec::new();
    if let Some(volume) = issue.volume {
        parts.push(if spanish { format!("Tomo {volume}") } else { format!("Vol. {volume}") });
    }
    if let Some(number) = &issue.number {
        parts.push(format!("#{number}"));
    }
    parts.join(" · ")
}

/// The series' page, again: its issues, how far each was read, and the
/// first one to go on with.
fn show_page(app: &App) {
    let global = app.global::<Series>();
    let Some(open) = with(|s| s.open.clone()) else {
        global.set_open(false);
        return;
    };
    let all = series();
    let Some(members) = all.get(&open).filter(|m| !m.is_empty()) else {
        // Its comics left the library.
        with(|s| s.open = None);
        global.set_open(false);
        return;
    };
    let spanish = spanish();
    let read = members.iter().filter(|(m, _)| m.progress >= home::FINISHED).count();
    let unfinished = members.iter().find(|(m, _)| m.progress < home::FINISHED);
    let notes: Vec<SharedString> = members
        .iter()
        .map(|(m, issue)| {
            let place = issue_text(issue, spanish);
            // Just opened is 0%: the ribbon says it was started.
            let percent = (m.progress * 100.0).round() as i32;
            let state = if m.progress >= home::FINISHED {
                (if spanish { "Terminado" } else { "Finished" }).to_string()
            } else if percent > 0 {
                format!("{percent}%")
            } else {
                String::new()
            };
            [place, issue.title.clone(), state]
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
                .into()
        })
        .collect();
    global.set_name(members[0].1.series.as_str().into());
    global.set_note(count_text(members.len(), read, spanish).into());
    global.set_issues(ModelRc::new(VecModel::from(
        members.iter().map(|(m, _)| m.id as i32).collect::<Vec<_>>(),
    )));
    global.set_issue_notes(ModelRc::new(VecModel::from(notes)));
    // "Continue · #3", or "Start · #1" when none is started.
    let started = members.iter().any(|(m, _)| m.progress > 0.0);
    let label = unfinished.map(|(m, issue)| {
        let verb = match (spanish, started) {
            (true, true) => "Seguir",
            (true, false) => "Empezar",
            (false, true) => "Continue",
            (false, false) => "Start",
        };
        let which = match issue_text(issue, spanish) {
            text if text.is_empty() => m.title.clone(),
            text => text,
        };
        format!("{verb} · {which}")
    });
    global.set_next_label(label.unwrap_or_default().into());
    with(|s| s.unfinished = unfinished.map(|(m, _)| m.id));
    global.set_open(true);
    let ids: Vec<usize> = members.iter().map(|(m, _)| m.id).collect();
    with_state(|s| s.covers.set_order(&ids));
    crate::show_covers(app);
}

/// The series the comic with `key` is in, for the search.
pub fn name_of(key: &str) -> Option<String> {
    with(|s| s.issues.get(key).cloned().flatten().map(|i| i.series))
}

/// The reader left the book with `key`: if it is in a series, its card and
/// page say how far it was read.
pub fn stopped(app: &App, key: &str) {
    if name_of(key).is_some() {
        crate::curate::refresh(app);
    }
}

/// The comic open in the page viewer is book `index`: the issue after it,
/// if its series has one, is offered at its end.
pub fn opened(app: &App, index: usize) {
    let key = with_state(|s| s.books.get(index).map(|b| b.key.clone())).flatten().unwrap_or_default();
    let name = with(|s| s.issues.get(&key).cloned().flatten().map(|i| fold(&i.series)));
    let next = name.and_then(|name| {
        let all = series();
        let members = all.get(&name)?;
        let at = members.iter().position(|(m, _)| m.id == index)?;
        members.get(at + 1).map(|(m, _)| (m.id, m.title.clone()))
    });
    let global = app.global::<Series>();
    match next {
        Some((id, title)) => {
            with(|s| s.next = Some(id));
            global.set_next_issue(title.into());
        }
        None => {
            with(|s| s.next = None);
            global.set_next_issue("".into());
        }
    }
}

pub fn connect(app: &App) {
    let global = app.global::<Series>();
    let weak = app.as_weak();
    global.on_open_card(move |card| {
        let Some(app) = weak.upgrade() else { return };
        let cards = app.global::<Series>().get_cards();
        let Some(card) = usize::try_from(card).ok().and_then(|c| slint::Model::row_data(&cards, c)) else {
            return;
        };
        with(|s| s.open = Some(fold(&card.name)));
        show_page(&app);
    });
    let weak = app.as_weak();
    global.on_close(move || {
        let Some(app) = weak.upgrade() else { return };
        with(|s| s.open = None);
        app.global::<Series>().set_open(false);
        crate::curate::refresh(&app);
    });
    let weak = app.as_weak();
    global.on_read_next(move || {
        let Some(app) = weak.upgrade() else { return };
        if let Some(id) = with(|s| s.unfinished) {
            crate::open_reader(&app, id);
        }
    });
    let weak = app.as_weak();
    global.on_open_next_issue(move || {
        let Some(app) = weak.upgrade() else { return };
        let Some(id) = with(|s| s.next) else { return };
        // The one read is closed first: its place is kept.
        app.global::<Viewer>().invoke_close();
        crate::open_reader(&app, id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(series: &str, volume: Option<u32>, number: Option<&str>, title: &str) -> Issue {
        Issue { series: series.into(), volume, number: number.map(Into::into), title: title.into() }
    }

    #[test]
    fn orders_issues_and_keeps_them() {
        let mut issues = [
            issue("Saga", Some(2), Some("1"), ""),
            issue("Saga", Some(1), Some("10"), ""),
            issue("Saga", Some(1), Some("2"), ""),
            issue("Saga", Some(1), None, "Extra"),
            issue("Saga", Some(1), Some("2"), "B"),
        ];
        issues.sort_by(order);
        let seen: Vec<String> = issues.iter().map(|i| issue_text(i, false) + &i.title).collect();
        assert_eq!(seen, ["Vol. 1 · #2", "Vol. 1 · #2B", "Vol. 1 · #10", "Vol. 1Extra", "Vol. 2 · #1"]);

        let mut kept = HashMap::new();
        kept.insert("k1".to_string(), Some(issue("Saga", Some(1), Some("2"), "The\tFall")));
        kept.insert("k2".to_string(), None);
        let back = parse(&text(&kept));
        assert_eq!(back["k1"], Some(issue("Saga", Some(1), Some("2"), "The Fall")));
        assert_eq!(back["k2"], None);
        assert_eq!(fold("  The  Walking Dead - "), "the walking dead");
        assert_eq!(count_text(5, 2, false), "5 issues · 2 read");
        assert_eq!(count_text(3, 1, true), "3 números · 1 leído");
    }
}
