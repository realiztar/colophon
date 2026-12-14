//! Fonts the reader brings: TrueType, OpenType, WOFF or WOFF2 files. Each
//! is copied into `fonts/` in the library's folder and added to the layout
//! engine, so the reader can choose it in the text panel and in Settings,
//! and a book whose CSS names its family finds it. Colophon ships none of
//! them: the reader adds their own, under their own license.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use colophon_spike_ui::AddedFonts;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{App, Fonts, OwnFont};
use crate::with_state;

/// The kinds of font file taken, by extension.
pub const EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "otc", "woff", "woff2"];

/// A file of `fonts/` and what it added.
struct Kept {
    file: PathBuf,
    added: AddedFonts,
}

#[derive(Default)]
struct Shelf {
    dir: Option<PathBuf>,
    kept: Vec<Kept>,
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

fn tr(es: &str, en: &str) -> String {
    if spanish() { es.to_string() } else { en.to_string() }
}

/// Adds a font to the layouts, and to the fonts Slint draws the app's own
/// text with, so that its sample shows in it.
fn add(data: Vec<u8>) -> Result<AddedFonts, colophon_spike_ui::FontError> {
    let added = colophon_spike_ui::add_font(data)?;
    slint::fontique_012::shared_collection().register_fonts(added.blob(), None);
    Ok(added)
}

fn is_font(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(e)))
}

/// Adds the fonts kept in `fonts/` in `dir`, and shows them.
pub fn load(app: &App, dir: &Path) {
    let dir = dir.join("fonts");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|entries| entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| is_font(p)).collect())
        .unwrap_or_default();
    files.sort();
    let kept: Vec<Kept> = files
        .into_iter()
        .filter_map(|file| {
            let data = std::fs::read(&file).ok()?;
            match add(data) {
                Ok(added) => Some(Kept { file, added }),
                Err(e) => {
                    log::warn!("fonts: {}: {e}", file.display());
                    None
                }
            }
        })
        .collect();
    if !kept.is_empty() {
        log::info!("fonts: {} of the reader's own", kept.len());
    }
    with(|s| {
        s.dir = Some(dir);
        s.kept = kept;
    });
    // A font chosen and gone since: the book's own fonts.
    if app.get_reading_font() == 3 && !has(&app.global::<Fonts>().get_chosen()) {
        app.set_reading_font(0);
    }
    show(app);
}

/// The families kept, each once, with how many files it has.
fn families() -> Vec<(String, usize)> {
    with(|s| {
        let mut families: Vec<(String, usize)> = Vec::new();
        for family in s.kept.iter().flat_map(|k| &k.added.families) {
            match families.iter_mut().find(|(name, _)| name == family) {
                Some((_, count)) => *count += 1,
                None => families.push((family.clone(), 1)),
            }
        }
        families.sort_by_key(|(name, _)| name.to_lowercase());
        families
    })
}

/// Settings' and the text panel's list again, in the current language.
pub fn show(app: &App) {
    let spanish = spanish();
    let list: Vec<OwnFont> = families()
        .into_iter()
        .map(|(family, count)| OwnFont {
            note: match (spanish, count) {
                (true, 1) => "1 archivo".into(),
                (true, n) => format!("{n} archivos").into(),
                (false, 1) => "1 file".into(),
                (false, n) => format!("{n} files").into(),
            },
            family: family.into(),
        })
        .collect();
    app.global::<Fonts>().set_list(ModelRc::new(VecModel::from(list)));
}

/// Whether `family` is one of the reader's fonts.
pub fn has(family: &str) -> bool {
    with(|s| s.kept.iter().any(|k| k.added.families.iter().any(|f| f == family)))
}

/// Copies the font files at `paths` into `fonts/` and adds them; says
/// which could not be read as fonts.
fn add_files(app: &App, paths: Vec<PathBuf>) {
    let Some(dir) = with(|s| s.dir.clone()) else { return };
    let mut refused = Vec::new();
    let mut first = None;
    for path in paths {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let added = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|data| add(data).map_err(|e| e.to_string()));
        let added = match added {
            Ok(added) => added,
            Err(e) => {
                log::warn!("fonts: {}: {e}", path.display());
                refused.push(name);
                continue;
            }
        };
        let file = free_name(&dir, &name);
        let copied = std::fs::create_dir_all(&dir).and_then(|()| std::fs::copy(&path, &file));
        if let Err(e) = copied {
            log::warn!("fonts: copying {}: {e}", path.display());
            colophon_spike_ui::remove_fonts(&added);
            refused.push(name);
            continue;
        }
        first = first.or_else(|| added.families.first().cloned());
        with(|s| s.kept.push(Kept { file, added }));
    }
    show(app);
    let fonts = app.global::<Fonts>();
    fonts.set_adding(false);
    fonts.set_problem(match refused.len() {
        0 => "".into(),
        1 => tr(
            &format!("“{}” no es una fuente que Colophon pueda leer.", refused[0]),
            &format!("“{}” is not a font Colophon can read.", refused[0]),
        )
        .into(),
        n => tr(
            &format!("{n} archivos no son fuentes que Colophon pueda leer."),
            &format!("{n} files are not fonts Colophon can read."),
        )
        .into(),
    });
    if let Some(family) = first {
        crate::notify(app, tr(&format!("Fuente agregada: {family}"), &format!("Font added: {family}")));
    }
}

/// A name for a copy of `name` in `dir` that no file has, with an extension
/// that says it is a font (the data says which kind).
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let name = if name.is_empty() { "font".to_string() } else { name.to_string() };
    let name = if is_font(Path::new(&name)) { name } else { format!("{name}.ttf") };
    let path = Path::new(&name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("font");
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("ttf");
    let mut file = dir.join(&name);
    let mut n = 2;
    while file.exists() {
        file = dir.join(format!("{stem}-{n}.{extension}"));
        n += 1;
    }
    file
}

/// Removes every file of `family` from `fonts/` and from the layouts. If
/// the reader was reading in it, the book's own fonts come back.
fn remove(app: &App, family: &str) {
    let gone: Vec<Kept> = with(|s| {
        let (gone, kept) = std::mem::take(&mut s.kept)
            .into_iter()
            .partition(|k| k.added.families.iter().any(|f| f == family));
        s.kept = kept;
        gone
    });
    for kept in gone {
        colophon_spike_ui::remove_fonts(&kept.added);
        if let Err(e) = std::fs::remove_file(&kept.file) {
            log::warn!("fonts: removing {}: {e}", kept.file.display());
        }
    }
    show(app);
    let fonts = app.global::<Fonts>();
    if app.get_reading_font() == 3 && fonts.get_chosen() == family {
        app.set_reading_font(0);
        app.invoke_reading_changed();
    }
    crate::notify(app, tr(&format!("Fuente quitada: {family}"), &format!("Font removed: {family}")));
}

pub fn connect(app: &App) {
    let fonts = app.global::<Fonts>();
    let weak = app.as_weak();
    fonts.on_add(move || {
        let Some(app) = weak.upgrade() else { return };
        let fonts = app.global::<Fonts>();
        if fonts.get_adding() {
            return;
        }
        fonts.set_adding(true);
        fonts.set_problem("".into());
        let weak = app.as_weak();
        pick(tr("Agregar una fuente", "Add a font"), move |paths| {
            let _ = weak.upgrade_in_event_loop(move |app| {
                if paths.is_empty() {
                    app.global::<Fonts>().set_adding(false);
                    return;
                }
                add_files(&app, paths.clone());
                // Android's copies in the cache go once they are in `fonts/`.
                if cfg!(target_os = "android") {
                    for path in paths {
                        let _ = std::fs::remove_file(path);
                    }
                }
            });
        });
    });
    let weak = app.as_weak();
    fonts.on_remove(move |family| {
        if let Some(app) = weak.upgrade() {
            remove(&app, &family);
        }
    });
}

/// The system's dialog for font files; `then` gets the chosen ones, or
/// none, on another thread.
#[cfg(not(target_os = "android"))]
fn pick(title: String, then: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
    let all = tr("Todos los archivos", "All files");
    let fonts = tr("Fuentes", "Fonts");
    std::thread::spawn(move || {
        let picked = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(fonts, EXTENSIONS)
            .add_filter(all, &["*"])
            .pick_files();
        then(picked.unwrap_or_default());
    });
}

/// The system's document picker, for font files: Android copies them into
/// the app's cache first.
#[cfg(target_os = "android")]
fn pick(_title: String, then: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
    colophon_spike_ui::android_bridge::pick_fonts(then);
}
