//! Bringing books in: the "Add books" file dialog, files or folders dropped
//! on the window on the desktop, and the system's picker and "Open with" on
//! Android.

use std::path::PathBuf;

use slint::ComponentHandle;

use crate::ui::App;
use crate::{books_imported, with_state};

#[cfg(not(target_os = "android"))]
pub use desktop::connect;

#[cfg(target_os = "android")]
pub fn connect(app: &App) {
    let weak = app.as_weak();
    app.on_import_books(move || {
        let Some(app) = weak.upgrade() else { return };
        if app.get_importing() {
            return;
        }
        let weak = app.as_weak();
        colophon_spike_ui::android_bridge::pick_books(move |paths| {
            let _ = weak.upgrade_in_event_loop(move |app| import_copies(&app, paths));
        });
    });
}

/// Books Android copied into the cache for the app: into the library, and
/// the copies go.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn import_copies(app: &App, paths: Vec<PathBuf>) {
    start(app, paths, true);
}

#[cfg(not(target_os = "android"))]
mod desktop {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::time::Duration;

    use slint::ComponentHandle;
    use slint::winit_030::{EventResult, WinitWindowAccessor, winit};

    use super::import;
    use crate::ui::App;
    use crate::with_state;

    thread_local! {
        /// Files dropped so far: winit hands them over one by one.
        static DROPPED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
        static GATHER: slint::Timer = slint::Timer::default();
    }

    pub fn connect(app: &App) {
        let weak = app.as_weak();
        app.on_import_books(move || {
            let Some(app) = weak.upgrade() else { return };
            if app.get_importing() {
                return;
            }
            let spanish = with_state(|s| s.lang.is_spanish()) == Some(true);
            let title = if spanish { "Agregar libros" } else { "Add books" };
            let weak = app.as_weak();
            std::thread::spawn(move || {
                let (books, all) =
                    if spanish { ("Libros", "Todos los archivos") } else { ("Books", "All files") };
                let picked = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter(books, crate::library::BOOK_EXTENSIONS)
                    .add_filter(all, &["*"])
                    .pick_files();
                if let Some(paths) = picked {
                    let _ = weak.upgrade_in_event_loop(move |app| import(&app, paths));
                }
            });
        });

        let weak = app.as_weak();
        app.window().on_winit_window_event(move |_, event| {
            let Some(app) = weak.upgrade() else { return EventResult::Propagate };
            match event {
                winit::event::WindowEvent::HoveredFile(_) => app.set_dropping(true),
                winit::event::WindowEvent::HoveredFileCancelled => app.set_dropping(false),
                winit::event::WindowEvent::DroppedFile(path) => {
                    app.set_dropping(false);
                    DROPPED.with(|d| d.borrow_mut().push(path.clone()));
                    // The rest of a drop arrives within a few milliseconds.
                    let weak = app.as_weak();
                    GATHER.with(|timer| {
                        timer.start(slint::TimerMode::SingleShot, Duration::from_millis(120), move || {
                            let paths = DROPPED.with(|d| std::mem::take(&mut *d.borrow_mut()));
                            if let Some(app) = weak.upgrade() {
                                import(&app, paths);
                            }
                        });
                    });
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }
}

/// Copies `paths` into the library on another thread, then shows them.
pub fn import(app: &App, paths: Vec<PathBuf>) {
    start(app, paths, false);
}

fn start(app: &App, paths: Vec<PathBuf>, remove: bool) {
    let Some((Some(library), first)) = with_state(|s| (s.library.clone(), s.books.len())) else { return };
    if paths.is_empty() || app.get_importing() {
        return;
    }
    app.set_importing(true);
    let weak = app.as_weak();
    std::thread::Builder::new()
        .name("import".into())
        .spawn(move || {
            let results = library.import(&paths, first);
            if remove {
                for path in &paths {
                    let _ = std::fs::remove_file(path);
                }
            }
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_importing(false);
                books_imported(&app, results);
            });
        })
        .expect("a thread to import");
}
