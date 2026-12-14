//! The library as the reader arranges it: what the grid shows (a search,
//! filters and an order), each book's menu, and the dialogs it opens. What
//! the reader set is kept by `organize`, in `shelves.json`.
//!
//! The library's `Book`s carry the titles and authors the reader sees, with
//! their edits; the file's own are kept here, and Connect knows a book by
//! them, or by the book the reader picked for it.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use colophon_spike_ui::catalog::Book;
use colophon_spike_ui::discover::{self as found, Cache, Filters, Shelf, Work};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use crate::organize::{Known, Notes, Shelves};
use crate::ui::{App, Organize, ShelfRow, TagRow, WorkRow};
use crate::{home, notify, with_state};

#[derive(Default)]
struct Curate {
    path: PathBuf,
    shelves: Shelves,
    /// The file's own title and author, by key.
    files: HashMap<String, (String, String)>,
    /// The tags the grid filters by, lowercased.
    tags: BTreeSet<String>,
    /// What Open Library found for the edit dialog.
    works: Vec<Work>,
    /// The book Connect will know the edited one by, once saved: `Some(None)`
    /// for the file's own again.
    known: Option<Option<Known>>,
    finding: u64,
    cache: Option<Cache>,
}

thread_local! {
    static CURATE: RefCell<Curate> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut Curate) -> R) -> R {
    CURATE.with(|c| f(&mut c.borrow_mut()))
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()).unwrap_or(false)
}

fn tr(es: &str, en: &str) -> String {
    if spanish() { es.to_string() } else { en.to_string() }
}

/// Reads `shelves.json` in `dir`, and shows the reader's titles and authors
/// over the files' own.
pub fn load(dir: &Path, books: &mut [Book]) {
    let path = dir.join("shelves.json");
    let shelves = Shelves::read(&path);
    with(|c| {
        for book in books.iter_mut() {
            c.files.insert(book.key.clone(), (book.title.clone(), book.author.clone()));
            show_edits(&shelves.notes(&book.key), book);
        }
        c.path = path;
        c.shelves = shelves;
    });
}

fn show_edits(notes: &Notes, book: &mut Book) {
    if let Some(title) = &notes.title {
        book.title.clone_from(title);
    }
    if let Some(author) = &notes.author {
        book.author.clone_from(author);
    }
}

/// A book came into the library, from the file at `from`.
pub fn adopt(book: &mut Book, from: Option<&Path>) {
    with(|c| {
        c.files.insert(book.key.clone(), (book.title.clone(), book.author.clone()));
        if let Some(from) = from {
            c.shelves.edit(&book.key, |n| n.source = Some(from.to_path_buf()));
        }
        show_edits(&c.shelves.notes(&book.key), book);
    });
    save();
}

/// The book with `key` left the library.
pub fn forget(key: &str) {
    with(|c| {
        c.shelves.forget(key);
        c.files.remove(key);
    });
    save();
}

fn save() {
    let (shelves, path) = with(|c| (c.shelves.clone(), c.path.clone()));
    if path.as_os_str().is_empty() {
        return;
    }
    if let Err(e) = shelves.write(&path) {
        log::error!("{}: {e}", path.display());
    }
}

/// The name Connect knows the book with `key` by: title, author, and Open
/// Library's work and cover when the reader picked one.
pub fn identity(key: &str) -> Option<(String, String, Option<String>, Option<u64>)> {
    with(|c| {
        if let Some(known) = c.shelves.books.get(key).and_then(|n| n.known.clone()) {
            return Some((known.title, known.author, known.work, known.cover));
        }
        c.files.get(key).map(|(title, author)| (title.clone(), author.clone(), None, None))
    })
}

/// Whether Connect sends and takes the book with `key`'s progress.
pub fn synced(key: &str) -> bool {
    with(|c| c.shelves.books.get(key).is_none_or(|n| !n.unsynced))
}

pub fn notes(key: &str) -> Notes {
    with(|c| c.shelves.notes(key))
}

/// What Home shows of the shelves: the favorites' keys, and each
/// collection with its books' keys.
pub fn home_lists() -> (Vec<String>, Vec<(String, Vec<String>)>) {
    with(|c| {
        let favorites = c.shelves.books.iter().filter(|(_, n)| n.favorite).map(|(k, _)| k.clone()).collect();
        let collections = c.shelves.collections.iter().map(|c| (c.name.clone(), c.books.clone())).collect();
        (favorites, collections)
    })
}

/// The collections the book with `key` is in, and the reader's notes on it.
pub fn kept(key: &str) -> (Vec<String>, Notes) {
    with(|c| (c.shelves.collections_of(key), c.shelves.notes(key)))
}

/// Lowercase, without accents: what a search compares.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

pub fn connect(app: &App, cache: PathBuf) {
    with(|c| c.cache = Some(Cache::new(cache)));
    let o = app.global::<Organize>();
    o.set_desktop(cfg!(not(target_os = "android")) && !app.get_test_library());
    o.set_sort(with(|c| c.shelves.sort));

    let weak = app.as_weak();
    o.on_view_changed(move || {
        if let Some(app) = weak.upgrade() {
            let sort = app.global::<Organize>().get_sort();
            if with(|c| std::mem::replace(&mut c.shelves.sort, sort)) != sort {
                save();
            }
            refresh(&app);
        }
    });
    let weak = app.as_weak();
    o.on_toggle_tag(move |tag| {
        let tag = tag.to_lowercase();
        with(|c| {
            if !c.tags.remove(&tag) {
                c.tags.insert(tag);
            }
        });
        if let Some(app) = weak.upgrade() {
            refresh(&app);
        }
    });
    let weak = app.as_weak();
    o.on_clear_filters(move || {
        let Some(app) = weak.upgrade() else { return };
        let o = app.global::<Organize>();
        o.set_query(SharedString::default());
        o.set_status(0);
        o.set_collection(-1);
        with(|c| c.tags.clear());
        refresh(&app);
    });
    let weak = app.as_weak();
    o.on_about(move |id| {
        if let Some(app) = weak.upgrade() {
            about(&app, id.max(0) as usize);
        }
    });
    let weak = app.as_weak();
    o.on_act(move |id, action| {
        if let Some(app) = weak.upgrade() {
            act(&app, id.max(0) as usize, &action);
        }
    });

    let weak = app.as_weak();
    o.on_toggle_collection(move |id, index| {
        let Some(key) = key_of(id) else { return };
        with(|c| c.shelves.toggle_collection(index.max(0) as usize, &key));
        changed(&weak, id);
    });
    let weak = app.as_weak();
    o.on_create_collection(move |name, id| {
        let made = with(|c| {
            let made = c.shelves.create_collection(&name)?;
            if let Some(key) = key_of(id)
                && !c.shelves.in_collection(made, &key)
            {
                c.shelves.toggle_collection(made, &key);
            }
            Some(made)
        });
        let Some(app) = weak.upgrade() else { return };
        if made.is_some() {
            save();
            refresh(&app);
            if id >= 0 {
                notify(&app, tr("Se agregó a la colección.", "Added to the collection."));
            }
        }
    });
    let weak = app.as_weak();
    o.on_rename_collection(move |index, name| {
        with(|c| c.shelves.rename_collection(index.max(0) as usize, &name));
        changed(&weak, -1);
    });
    let weak = app.as_weak();
    o.on_delete_collection(move |index| {
        with(|c| c.shelves.delete_collection(index.max(0) as usize));
        if let Some(app) = weak.upgrade() {
            app.global::<Organize>().set_collection(-1);
        }
        changed(&weak, -1);
    });
    let weak = app.as_weak();
    o.on_add_tag(move |id, tag| {
        let Some(key) = key_of(id) else { return };
        with(|c| c.shelves.add_tag(&key, &tag));
        changed(&weak, id);
    });
    let weak = app.as_weak();
    o.on_remove_tag(move |id, tag| {
        let Some(key) = key_of(id) else { return };
        with(|c| c.shelves.remove_tag(&key, &tag));
        changed(&weak, id);
    });

    let weak = app.as_weak();
    o.on_find_work(move |query| {
        if let Some(app) = weak.upgrade() {
            find_work(&app, query.trim());
        }
    });
    let weak = app.as_weak();
    o.on_pick_work(move |index| {
        let Some(app) = weak.upgrade() else { return };
        let Some(work) = with(|c| c.works.get(index.max(0) as usize).cloned()) else { return };
        let known = Known {
            title: work.title.clone(),
            author: work.author(),
            work: Some(work.key),
            cover: work.cover,
        };
        let o = app.global::<Organize>();
        o.set_known_title(known.title.as_str().into());
        o.set_known_author(known.author.as_str().into());
        o.set_known_work(known.work.clone().unwrap_or_default().into());
        o.set_works(ModelRc::default());
        o.set_find_note(SharedString::default());
        with(|c| {
            c.known = Some(Some(known));
            c.works.clear();
        });
    });
    let weak = app.as_weak();
    o.on_forget_work(move || {
        let Some(app) = weak.upgrade() else { return };
        let o = app.global::<Organize>();
        o.set_known_title(o.get_file_title());
        o.set_known_author(o.get_file_author());
        o.set_known_work(SharedString::default());
        with(|c| c.known = Some(None));
    });
    let weak = app.as_weak();
    o.on_save_edit(move || {
        if let Some(app) = weak.upgrade() {
            save_edit(&app);
        }
    });
    let weak = app.as_weak();
    o.on_recommend(move |id, to, note| {
        if let Some(app) = weak.upgrade() {
            crate::connect::recommend_to(&app, id.max(0) as usize, &to, &note);
        }
    });
}

fn key_of(id: i32) -> Option<String> {
    if id < 0 {
        return None;
    }
    with_state(|s| s.books.get(id as usize).map(|b| b.key.clone())).flatten()
}

/// The shelves changed: they are saved, and the grid, and the menu or
/// dialog about book `id`, show it.
fn changed(weak: &slint::Weak<App>, id: i32) {
    save();
    let Some(app) = weak.upgrade() else { return };
    refresh(&app);
    home::refresh(&app);
    if id >= 0 {
        about(&app, id as usize);
    }
}

/// A book of the grid, as the search and the filters see it.
struct Seen {
    id: usize,
    key: String,
    title: String,
    author: String,
    progress: f32,
}

/// What the grid shows, and the collections and tags around it.
pub fn refresh(app: &App) {
    crate::bookpage::refresh(app);
    let o = app.global::<Organize>();
    let words: Vec<String> = fold(&o.get_query()).split_whitespace().map(str::to_string).collect();
    let status = o.get_status();
    let sort = o.get_sort();
    let books: Vec<Seen> = with_state(|s| {
        s.books
            .iter()
            .map(|b| Seen {
                id: b.id,
                key: b.key.clone(),
                title: b.title.clone(),
                author: b.author.clone(),
                progress: b.progress,
            })
            .collect()
    })
    .unwrap_or_default();
    let total = books.len();
    let last = home::last();
    let mut collection = o.get_collection();
    let (shown, shelves, tags) = with(|c| {
        if collection >= c.shelves.collections.len() as i32 {
            collection = -1;
        }
        let tags = c.shelves.tags();
        // A tag no book has any more filters nothing.
        c.tags.retain(|t| tags.iter().any(|(name, _)| name.to_lowercase() == *t));
        let in_collection = usize::try_from(collection).ok().and_then(|i| c.shelves.collections.get(i));
        let mut shown: Vec<&Seen> = books
            .iter()
            .filter(|b| in_collection.is_none_or(|col| col.books.contains(&b.key)))
            .filter(|b| {
                let notes = c.shelves.books.get(&b.key);
                match status {
                    1 => b.progress > 0.0 && b.progress < home::FINISHED,
                    2 => b.progress <= 0.0,
                    3 => b.progress >= home::FINISHED,
                    4 => notes.is_some_and(|n| n.favorite),
                    _ => true,
                }
            })
            .filter(|b| c.tags.is_subset(&c.shelves.tag_set(&b.key)))
            .filter(|b| {
                if words.is_empty() {
                    return true;
                }
                let notes = c.shelves.notes(&b.key);
                let mut text = format!(
                    "{} {} {} {}",
                    b.title,
                    b.author,
                    notes.series.unwrap_or_default(),
                    crate::series::name_of(&b.key).unwrap_or_default()
                );
                for tag in &notes.tags {
                    text.push(' ');
                    text.push_str(tag);
                }
                for name in c.shelves.collections_of(&b.key) {
                    text.push(' ');
                    text.push_str(&name);
                }
                let text = fold(&text);
                words.iter().all(|w| text.contains(w.as_str()))
            })
            .collect();
        match sort {
            // The last one read first, then by when their progress moved.
            1 => shown.sort_by_key(|b| {
                let at = home::progress_stamped(&b.key).map_or(i64::MIN, |(_, at)| at);
                (
                    std::cmp::Reverse(last.as_deref() == Some(b.key.as_str())),
                    std::cmp::Reverse(at),
                    std::cmp::Reverse(b.id),
                )
            }),
            2 => shown.sort_by_cached_key(|b| (fold(&b.title), b.id)),
            3 => shown.sort_by_cached_key(|b| (fold(&b.author), fold(&b.title))),
            4 => shown.sort_by(|a, b| b.progress.total_cmp(&a.progress).then(b.id.cmp(&a.id))),
            // The last added first.
            _ => shown.sort_by_key(|b| std::cmp::Reverse(b.id)),
        }
        let shown: Vec<usize> = shown.into_iter().map(|b| b.id).collect();
        let shelves: Vec<ShelfRow> = c
            .shelves
            .collections
            .iter()
            .map(|col| ShelfRow {
                name: col.name.as_str().into(),
                count: col.books.iter().filter(|k| books.iter().any(|b| &b.key == *k)).count() as i32,
            })
            .collect();
        let tags: Vec<TagRow> = tags
            .into_iter()
            .map(|(name, count)| TagRow {
                on: c.tags.contains(&name.to_lowercase()),
                name: name.into(),
                count: count as i32,
            })
            .collect();
        (shown, shelves, tags)
    });
    o.set_collection(collection);
    let count = shown.len();
    o.set_shown_text(
        if spanish() {
            format!("{count} de {total} {}", if total == 1 { "libro" } else { "libros" })
        } else {
            format!("{count} of {total} {}", if total == 1 { "book" } else { "books" })
        }
        .into(),
    );
    o.set_collections(ModelRc::new(VecModel::from(shelves)));
    o.set_tags(ModelRc::new(VecModel::from(tags)));
    // The comics of a series show as one card.
    let (entries, covers) = crate::series::group(app, &shown);
    with_state(|s| s.covers.set_order(&covers));
    o.set_shown(ModelRc::new(VecModel::from(entries)));
    // A series' page open shows its own covers.
    crate::series::refresh_page(app);
    crate::show_covers(app);
}

/// What the menu and the dialogs show of book `id`.
fn about(app: &App, id: usize) {
    let Some((key, title, progress, own_cover)) = with_state(|s| {
        let b = s.books.get(id)?;
        Some((b.key.clone(), b.title.clone(), b.progress, s.thumbnails.has_own_cover(&b.key)))
    })
    .flatten() else {
        return;
    };
    let notes = notes(&key);
    let collections: Vec<bool> =
        with(|c| (0..c.shelves.collections.len()).map(|i| c.shelves.in_collection(i, &key)).collect());
    let o = app.global::<Organize>();
    o.set_book(id as i32);
    o.set_book_title(title.into());
    o.set_favorite(notes.favorite);
    o.set_unsynced(notes.unsynced);
    o.set_started(progress > 0.0);
    o.set_own_cover(own_cover);
    o.set_in_collections(ModelRc::new(VecModel::from(collections)));
    o.set_book_tags(ModelRc::new(VecModel::from(
        notes.tags.iter().map(|t| SharedString::from(t.as_str())).collect::<Vec<_>>(),
    )));
    let source = notes.source.filter(|p| p.is_file()).map(|p| p.display().to_string()).unwrap_or_default();
    o.set_source(source.into());
}

/// An action of book `id`'s menu.
fn act(app: &App, id: usize, action: &str) {
    let Some((key, book, library, thumbnails)) = with_state(|s| {
        let b = s.books.get(id)?.clone();
        Some((b.key.clone(), b, s.library.clone(), s.thumbnails.clone()))
    })
    .flatten() else {
        return;
    };
    match action {
        "edit" => open_edit(app, id, &book),
        "favorite" => {
            let on = !notes(&key).favorite;
            with(|c| c.shelves.edit(&key, |n| n.favorite = on));
            save();
            refresh(app);
            home::refresh(app);
            crate::connect::favorite_from_library(app, id, on);
            notify(
                app,
                match on {
                    true => tr("Se agregó a favoritos.", "Added to favorites."),
                    false => tr("Se quitó de favoritos.", "Removed from favorites."),
                },
            );
        }
        "unsync" => {
            let off = !notes(&key).unsynced;
            with(|c| c.shelves.edit(&key, |n| n.unsynced = off));
            save();
            notify(
                app,
                match off {
                    true => tr("Connect ya no sincroniza este libro.", "Connect no longer syncs this book."),
                    false => tr("Connect vuelve a sincronizar este libro.", "Connect syncs this book again."),
                },
            );
        }
        "recommend" => {
            crate::connect::load_friends_for(app);
            app.global::<Organize>().set_dialog(5);
        }
        "reset" => {
            home::reset(&key);
            set_progress(id, 0.0);
            home::refresh(app);
            refresh(app);
            notify(app, tr("El progreso volvió al principio.", "Progress is back at the start."));
        }
        "remove" => crate::remove_book(app, id),
        "delete-file" => {
            let source = notes(&key).source.filter(|p| p.is_file());
            if let Some(source) = source {
                match std::fs::remove_file(&source) {
                    Ok(()) => {
                        crate::remove_book(app, id);
                        notify(
                            app,
                            tr(
                                &format!("Se borró «{}» de este dispositivo.", book.title),
                                &format!("Deleted “{}” from this device.", book.title),
                            ),
                        );
                    }
                    Err(e) => notify(
                        app,
                        tr(
                            &format!("No se pudo borrar el archivo: {e}"),
                            &format!("Couldn't delete the file: {e}"),
                        ),
                    ),
                }
            }
        }
        "cover-reset" => {
            let weak = app.as_weak();
            std::thread::spawn(move || {
                let made = thumbnails.drop_own_cover(&book);
                let _ = weak.upgrade_in_event_loop(move |app| cover_changed(&app, id, made));
            });
        }
        #[cfg(not(target_os = "android"))]
        "cover" => {
            let (title, filter) = (tr("Elegí una portada", "Choose a cover"), tr("Imágenes", "Pictures"));
            let weak = app.as_weak();
            std::thread::spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter(filter, &["jpg", "jpeg", "png", "webp", "gif"])
                    .pick_file();
                let Some(path) = picked else { return };
                let made = thumbnails.set_own_cover(&book, &path);
                let _ = weak.upgrade_in_event_loop(move |app| cover_changed(&app, id, made));
            });
        }
        #[cfg(not(target_os = "android"))]
        "reveal" => {
            let path =
                notes(&key).source.filter(|p| p.is_file()).or_else(|| book.epub().map(Path::to_path_buf));
            if let Some(path) = path {
                reveal(&path);
            }
        }
        #[cfg(not(target_os = "android"))]
        "export" => {
            let Some(copy) = book.epub().map(Path::to_path_buf) else { return };
            let name = file_name(&book.title, &book.author);
            let title = tr("Exportar el libro", "Export the book");
            let weak = app.as_weak();
            std::thread::spawn(move || {
                let target = rfd::FileDialog::new()
                    .set_title(title)
                    .set_file_name(name)
                    .add_filter("EPUB", &["epub"])
                    .save_file();
                let Some(target) = target else { return };
                let copied = std::fs::copy(&copy, &target);
                let _ = weak.upgrade_in_event_loop(move |app| match copied {
                    Ok(_) => notify(&app, tr("Se exportó el libro.", "The book was exported.")),
                    Err(e) => notify(
                        &app,
                        tr(&format!("No se pudo exportar: {e}"), &format!("Couldn't export it: {e}")),
                    ),
                });
            });
        }
        #[cfg(not(target_os = "android"))]
        "replace" => {
            let Some(library) = library else { return };
            let title = tr("Elegí el archivo nuevo", "Choose the new file");
            let weak = app.as_weak();
            std::thread::spawn(move || {
                let picked =
                    rfd::FileDialog::new().set_title(title).add_filter("EPUB", &["epub"]).pick_file();
                let Some(path) = picked else { return };
                let replaced = library.replace(&key, &path).inspect(|new| {
                    if let Err(e) = thumbnails.remake(new) {
                        log::warn!("thumbnail {key}: {e}");
                    }
                });
                let _ = weak.upgrade_in_event_loop(move |app| match replaced {
                    Ok(new) => file_replaced(&app, id, new),
                    Err(e) => notify(
                        &app,
                        tr(
                            &format!("No se pudo usar ese archivo: {e}"),
                            &format!("Couldn't use that file: {e}"),
                        ),
                    ),
                });
            });
        }
        _ => {
            let _ = (library, thumbnails);
            log::warn!("book menu: {action}?");
        }
    }
}

fn set_progress(id: usize, progress: f32) {
    with_state(|s| {
        if let Some(b) = s.books.get_mut(id) {
            b.progress = progress;
        }
        if let Some(mut item) = s.model.row_data(id) {
            item.progress = progress;
            s.model.set_row_data(id, item);
        }
    });
}

/// Book `id`'s thumbnail was made again: the grid asks for it.
fn cover_changed(app: &App, id: usize, made: std::io::Result<()>) {
    if let Err(e) = made {
        notify(
            app,
            tr(&format!("No se pudo usar esa imagen: {e}"), &format!("Couldn't use that picture: {e}")),
        );
        return;
    }
    with_state(|s| {
        s.covers.forget(id);
        if let Some(mut item) = s.model.row_data(id) {
            item.cover = Image::default();
            item.has_cover = false;
            s.model.set_row_data(id, item);
        }
    });
    crate::show_covers(app);
    home::refresh(app);
}

/// Book `id` reads from another file now: its title and author are the new
/// file's, under the reader's own edits.
// Files are replaced and exported on the desktop alone.
#[cfg(not(target_os = "android"))]
fn file_replaced(app: &App, id: usize, new: Book) {
    crate::bookpage::forget(&new.key);
    let notes = notes(&new.key);
    with(|c| c.files.insert(new.key.clone(), (new.title.clone(), new.author.clone())));
    let mut shown = new.clone();
    show_edits(&notes, &mut shown);
    with_state(|s| {
        if let Some(b) = s.books.get_mut(id) {
            b.title.clone_from(&shown.title);
            b.author.clone_from(&shown.author);
            b.language = shown.language;
        }
        if let Some(mut item) = s.model.row_data(id) {
            item.title = shown.title.as_str().into();
            item.author = shown.author.as_str().into();
            s.model.set_row_data(id, item);
        }
    });
    // The old file's places don't fit the new one.
    home::forget_place(&new.key);
    cover_changed(app, id, Ok(()));
    crate::library_changed(app);
    notify(app, tr("Se reemplazó el archivo.", "The file was replaced."));
}

/// "Title - Author.epub", without what file names can't hold.
// Files are replaced and exported on the desktop alone.
#[cfg(not(target_os = "android"))]
fn file_name(title: &str, author: &str) -> String {
    let name = if author.trim().is_empty() { title.to_string() } else { format!("{title} - {author}") };
    let name: String =
        name.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}.epub", if name.is_empty() { "book" } else { &name })
}

/// Shows the file at `path` in the system's file manager.
#[cfg(not(target_os = "android"))]
fn reveal(path: &Path) {
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let result = std::process::Command::new("explorer")
                .raw_arg(format!("/select,\"{}\"", path.display()))
                .spawn();
            if let Err(e) = result {
                log::warn!("reveal {}: {e}", path.display());
            }
        }
        #[cfg(not(windows))]
        {
            // The file manager selects it, where it can; else its folder opens.
            let uri = format!("file://{}", encode_path(&path));
            let shown = std::process::Command::new("dbus-send")
                .args([
                    "--session",
                    "--dest=org.freedesktop.FileManager1",
                    "--type=method_call",
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1.ShowItems",
                    &format!("array:string:{uri}"),
                    "string:",
                ])
                .status()
                .is_ok_and(|s| s.success());
            if !shown
                && let Some(dir) = path.parent()
                && let Err(e) = std::process::Command::new("xdg-open").arg(dir).spawn()
            {
                log::warn!("reveal {}: {e}", path.display());
            }
        }
    });
}

#[cfg(all(not(windows), not(target_os = "android")))]
fn encode_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str()
        .as_bytes()
        .iter()
        .map(|&b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The edit dialog, with book `id`'s titles: the reader's, and the file's.
fn open_edit(app: &App, id: usize, book: &Book) {
    let notes = notes(&book.key);
    let (file_title, file_author) = with(|c| c.files.get(&book.key).cloned())
        .unwrap_or_else(|| (book.title.clone(), book.author.clone()));
    let metadata = book.epub().and_then(|p| colophon_epub::Book::open(p).ok()).map(|b| b.metadata().clone());
    let file_series = metadata.as_ref().and_then(|m| m.series.as_ref()).map(series_text).unwrap_or_default();
    let file_description =
        metadata.as_ref().and_then(|m| m.description.as_deref()).map(plain).unwrap_or_default();
    let (known_title, known_author, known_work, _) =
        identity(&book.key).unwrap_or((file_title.clone(), file_author.clone(), None, None));
    with(|c| {
        c.works.clear();
        c.known = None;
        c.finding += 1;
    });
    let o = app.global::<Organize>();
    o.set_book(id as i32);
    o.set_book_title(book.title.as_str().into());
    o.set_edit_title(book.title.as_str().into());
    o.set_edit_author(book.author.as_str().into());
    o.set_edit_series(notes.series.unwrap_or(file_series).into());
    o.set_edit_description(notes.description.unwrap_or(file_description).into());
    o.set_file_title(file_title.into());
    o.set_file_author(file_author.into());
    o.set_known_title(known_title.into());
    o.set_known_author(known_author.into());
    o.set_known_work(known_work.unwrap_or_default().into());
    o.set_works(ModelRc::default());
    o.set_finding(false);
    o.set_find_note(SharedString::default());
    o.set_dialog(1);
}

pub fn series_text(series: &colophon_epub::book::Series) -> String {
    match series.position {
        Some(at) if at.fract() == 0.0 => format!("{} #{}", series.name, at as i64),
        Some(at) => format!("{} #{at}", series.name),
        None => series.name.clone(),
    }
}

/// A description's text, without its HTML.
pub fn plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[start + 1..start + end].trim_start_matches('/').to_lowercase();
        if tag.starts_with("p") || tag.starts_with("br") || tag.starts_with("div") || tag.starts_with("li") {
            out.push('\n');
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    // Paragraphs one blank line apart, and lines without the spaces around.
    let mut text = String::new();
    for paragraph in out.split('\n').map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")) {
        if paragraph.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&paragraph);
    }
    text
}

fn save_edit(app: &App) {
    let o = app.global::<Organize>();
    let id = o.get_book().max(0) as usize;
    let Some((key, book)) = with_state(|s| s.books.get(id).map(|b| (b.key.clone(), b.clone()))).flatten()
    else {
        return;
    };
    let (file_title, file_author) =
        with(|c| c.files.get(&key).cloned()).unwrap_or_else(|| (book.title.clone(), book.author.clone()));
    let metadata = book.epub().and_then(|p| colophon_epub::Book::open(p).ok()).map(|b| b.metadata().clone());
    let file_series = metadata.as_ref().and_then(|m| m.series.as_ref()).map(series_text).unwrap_or_default();
    let file_description =
        metadata.as_ref().and_then(|m| m.description.as_deref()).map(plain).unwrap_or_default();
    // What differs from the file is the reader's.
    let own = |text: SharedString, file: &str, lines: bool| -> Option<String> {
        let text = if lines {
            text.trim().to_string()
        } else {
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        (!text.is_empty() && text != file).then_some(text)
    };
    let title = own(o.get_edit_title(), &file_title, false);
    let author = own(o.get_edit_author(), &file_author, false);
    let series = own(o.get_edit_series(), &file_series, false);
    let description = own(o.get_edit_description(), &file_description, true);
    let known = with(|c| c.known.take());
    with(|c| {
        c.shelves.edit(&key, |n| {
            n.title = title.clone();
            n.author = author.clone();
            n.series = series;
            n.description = description;
            if let Some(known) = known {
                n.known = known;
            }
        });
    });
    save();
    let (shown_title, shown_author) = (title.unwrap_or(file_title), author.unwrap_or(file_author));
    with_state(|s| {
        if let Some(b) = s.books.get_mut(id) {
            b.title.clone_from(&shown_title);
            b.author.clone_from(&shown_author);
        }
        if let Some(mut item) = s.model.row_data(id) {
            item.title = shown_title.as_str().into();
            item.author = shown_author.as_str().into();
            s.model.set_row_data(id, item);
        }
    });
    crate::library_changed(app);
    home::refresh(app);
    crate::connect::library_renamed(app);
    notify(app, tr("Se guardaron los cambios.", "Changes saved."));
}

/// Looks for `query` in Open Library, for the book Connect knows this one by.
fn find_work(app: &App, query: &str) {
    if query.is_empty() {
        return;
    }
    let Some(cache) = with(|c| c.cache.clone()) else { return };
    let spanish = spanish();
    let generation = with(|c| {
        c.finding += 1;
        c.finding
    });
    let o = app.global::<Organize>();
    o.set_finding(true);
    o.set_find_note(SharedString::default());
    let year = chrono::Datelike::year(&chrono::Local::now());
    let url = Shelf::Search(query.to_string()).url(spanish, &Filters::default(), 0, 8, year);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let answer =
            cache.text(&url, Duration::from_secs(24 * 3600)).and_then(|t| found::parse_list(&t, spanish));
        let _ = weak.upgrade_in_event_loop(move |app| {
            if with(|c| c.finding) != generation {
                return;
            }
            let o = app.global::<Organize>();
            o.set_finding(false);
            match answer {
                Ok((works, _)) => {
                    let rows: Vec<WorkRow> = works
                        .iter()
                        .map(|w| WorkRow {
                            title: w.title.as_str().into(),
                            author: w.author().into(),
                            year: w.year.map(|y| y.to_string()).unwrap_or_default().into(),
                        })
                        .collect();
                    if rows.is_empty() {
                        o.set_find_note(tr("No se encontró nada con eso.", "Nothing found for that.").into());
                    }
                    o.set_works(ModelRc::new(VecModel::from(rows)));
                    with(|c| c.works = works);
                }
                Err(e) => {
                    log::warn!("find a work: {e}");
                    o.set_find_note(
                        tr("No se pudo buscar: ¿tenés conexión?", "Couldn't search: are you online?").into(),
                    );
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_and_cleans() {
        assert_eq!(fold("Cien Años de Soledad"), "cien anos de soledad");
        assert_eq!(plain("<p>One &amp; <i>two</i>.</p><p>Three<br/>four</p>"), "One & two.\n\nThree\n\nfour");
        assert_eq!(file_name("Dune: Messiah", "Frank Herbert"), "Dune Messiah - Frank Herbert.epub");
        assert_eq!(
            series_text(&colophon_epub::book::Series { name: "Dune".into(), position: Some(2.0) }),
            "Dune #2"
        );
    }
}
