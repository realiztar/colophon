//! The audio and video inside a book's pages. An `<audio>` gets a small
//! player over its place on the page, which plays its file from the book;
//! a `<video>` shows its picture, and opens in the system's player (the app
//! decodes no video). Only files inside the book play: one on the web is
//! never fetched.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;

use colophon_audio::narration::{self, Narration, NarrationClip, NarrationEvent};
use colophon_spike_ui::pages::{MediaCommand, MediaElement, MediaKind};
use colophon_spike_ui::worker::PageCommand;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::ui::{Aloud, App, Media, MediaBox};
use crate::with_state;

/// The audio element loaded in the player: which, and where it is.
#[derive(Debug, Clone, PartialEq)]
struct Loaded {
    document: usize,
    src: String,
    load: u64,
    playing: bool,
    seconds: f64,
    duration: f64,
}

#[derive(Default)]
struct InPages {
    /// The book has audio or video in its pages.
    has_media: bool,
    /// The elements on screen, and their rows.
    elements: Vec<MediaElement>,
    rows: Option<Rc<VecModel<MediaBox>>>,
    /// Pictures of videos, by their path in the book.
    posters: HashMap<String, slint::Image>,
    player: Option<Narration>,
    loaded: Option<Loaded>,
}

thread_local! {
    static IN_PAGES: RefCell<InPages> = RefCell::new(InPages::default());
}

/// Each book opened, and each element asked to load: what arrives for an
/// older one is dropped.
static BOOK: AtomicU64 = AtomicU64::new(0);
static LOADING: AtomicU64 = AtomicU64::new(0);

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

fn tr(english: &str, spanish_text: &str) -> String {
    if spanish() { spanish_text } else { english }.to_string()
}

pub fn connect(app: &App) {
    let media = app.global::<Media>();
    let weak = app.as_weak();
    media.on_toggle(move |index| {
        if let Some(app) = weak.upgrade() {
            toggle(&app, index);
        }
    });
    let weak = app.as_weak();
    media.on_seek(move |index, share| {
        if let Some(app) = weak.upgrade() {
            seek(&app, index, share);
        }
    });
    let weak = app.as_weak();
    media.on_open(move |index| {
        if let Some(app) = weak.upgrade() {
            open(&app, index);
        }
    });
}

/// Whether the book just opened has audio or video in its pages: only
/// then are the pages asked for them.
pub fn book_has_media(app: &App, has: bool) {
    IN_PAGES.with(|m| m.borrow_mut().has_media = has);
    if has {
        page_shown(app);
    }
}

/// The reader closed: the sound stops and the book is forgotten.
pub fn closed(app: &App) {
    BOOK.fetch_add(1, Ordering::Relaxed);
    LOADING.fetch_add(1, Ordering::Relaxed);
    let player = IN_PAGES.with(|m| {
        let mut m = m.borrow_mut();
        let player = m.player.take();
        *m = InPages::default();
        player
    });
    if let Some(player) = player {
        player.unload();
        // Its thread ends when it is dropped: not on the event loop.
        std::thread::spawn(move || drop(player));
    }
    app.global::<Media>().set_boxes(ModelRc::default());
}

/// Pauses the sound playing in the pages: another voice starts.
pub fn stop() {
    LOADING.fetch_add(1, Ordering::Relaxed);
    IN_PAGES.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(player) = &m.player {
            player.pause();
        }
        if let Some(loaded) = &mut m.loaded {
            loaded.playing = false;
        }
    });
    refresh();
}

/// New pages on screen (or the same, painted again): where their audio and
/// video are.
pub fn page_shown(app: &App) {
    if !IN_PAGES.with(|m| m.borrow().has_media) {
        return;
    }
    let (reply, answer) = channel();
    let sent = with_state(|s| {
        s.reading?;
        s.pages.send(PageCommand::Media(MediaCommand::Elements { reply }));
        Some(())
    })
    .flatten();
    if sent.is_none() {
        return;
    }
    let book = BOOK.load(Ordering::Relaxed);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Ok(elements) = answer.recv() else { return };
        let _ = weak.upgrade_in_event_loop(move |app| {
            if BOOK.load(Ordering::Relaxed) == book {
                shown(&app, elements);
            }
        });
    });
}

/// The elements on screen arrived.
fn shown(app: &App, elements: Vec<MediaElement>) {
    let same = IN_PAGES.with(|m| m.borrow().elements == elements);
    if same {
        return;
    }
    // A sound whose player left the screen stops: nothing would show it.
    let gone = IN_PAGES.with(|m| {
        let m = m.borrow();
        let loaded = m.loaded.as_ref()?;
        let still =
            elements.iter().any(|e| e.document == loaded.document && e.src.as_ref() == Some(&loaded.src));
        (!still && loaded.playing).then_some(())
    });
    if gone.is_some() {
        stop();
    }
    let posters: Vec<String> = elements.iter().filter_map(|e| e.poster.clone()).collect();
    let rows = Rc::new(VecModel::from(elements.iter().map(|e| row(e, None, None)).collect::<Vec<_>>()));
    IN_PAGES.with(|m| {
        let mut m = m.borrow_mut();
        m.elements = elements;
        m.rows = Some(Rc::clone(&rows));
    });
    app.global::<Media>().set_boxes(ModelRc::from(rows));
    refresh();
    for poster in posters {
        load_poster(app, poster);
    }
}

/// An element's row: where it is, and the sound's state if it is loaded.
fn row(element: &MediaElement, poster: Option<&slint::Image>, loaded: Option<&Loaded>) -> MediaBox {
    let [x, y, w, h] = element.rect;
    let (playing, position, progress) = match loaded {
        Some(loaded) => (
            loaded.playing,
            format!("{} / {}", clock(loaded.seconds), clock(loaded.duration.round())).into(),
            if loaded.duration > 0.0 { (loaded.seconds / loaded.duration) as f32 } else { 0.0 },
        ),
        None => (false, Default::default(), 0.0),
    };
    MediaBox {
        x,
        y,
        w,
        h,
        video: element.kind == MediaKind::Video,
        title: element.title.clone().unwrap_or_default().into(),
        playable: element.src.is_some(),
        poster: poster.cloned().unwrap_or_default(),
        has_poster: poster.is_some(),
        playing,
        position,
        progress,
    }
}

/// Minutes and seconds, whole ones gone by: "1:05", or with hours "1:02:03".
fn clock(seconds: f64) -> String {
    let total = if seconds.is_finite() { seconds.max(0.0).floor() as u64 } else { 0 };
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// Writes the rows again from the elements, the pictures and the sound.
fn refresh() {
    IN_PAGES.with(|m| {
        let m = m.borrow();
        let Some(rows) = &m.rows else { return };
        for (index, element) in m.elements.iter().enumerate() {
            let poster = element.poster.as_ref().and_then(|p| m.posters.get(p));
            let loaded = m
                .loaded
                .as_ref()
                .filter(|l| l.document == element.document && element.src.as_ref() == Some(&l.src));
            let new = row(element, poster, loaded);
            if rows.row_data(index).as_ref() != Some(&new) {
                rows.set_row_data(index, new);
            }
        }
    });
}

/// Reads a video's picture from the book, once.
fn load_poster(app: &App, path: String) {
    if IN_PAGES.with(|m| m.borrow().posters.contains_key(&path)) {
        return;
    }
    let (reply, answer) = channel();
    let sent = with_state(|s| s.pages.send(PageCommand::Resource { path: path.clone(), reply }));
    if sent.is_none() {
        return;
    }
    let book = BOOK.load(Ordering::Relaxed);
    let svg = path.to_ascii_lowercase().ends_with(".svg");
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Some(bytes) = answer.recv().ok().flatten() else { return };
        // Decoded here, off the event loop; SVG is drawn by Slint itself.
        let decoded = if svg {
            None
        } else {
            let Ok(picture) = image::load_from_memory(&bytes) else { return };
            let rgba = picture.to_rgba8();
            let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(rgba.width(), rgba.height());
            buffer.make_mut_bytes().copy_from_slice(rgba.as_raw());
            Some(buffer)
        };
        let _ = weak.upgrade_in_event_loop(move |_| {
            if BOOK.load(Ordering::Relaxed) != book {
                return;
            }
            let picture = match decoded {
                Some(buffer) => slint::Image::from_rgba8(buffer),
                None => match slint::Image::load_from_svg_data(&bytes) {
                    Ok(picture) => picture,
                    Err(_) => return,
                },
            };
            IN_PAGES.with(|m| m.borrow_mut().posters.insert(path, picture));
            refresh();
        });
    });
}

/// The element at `index` on screen.
fn element(index: i32) -> Option<MediaElement> {
    let index = usize::try_from(index).ok()?;
    IN_PAGES.with(|m| m.borrow().elements.get(index).cloned())
}

/// Whether `element` is the one in the player.
fn is_loaded(element: &MediaElement) -> bool {
    IN_PAGES.with(|m| {
        m.borrow()
            .loaded
            .as_ref()
            .is_some_and(|l| l.document == element.document && element.src.as_ref() == Some(&l.src))
    })
}

/// What to do once an element's sound is loaded.
#[derive(Debug, Clone, Copy)]
enum Then {
    Play,
    Seek(f32),
}

/// Plays or pauses the audio element at `index`.
fn toggle(app: &App, index: i32) {
    let Some(element) = element(index) else { return };
    if element.src.is_none() {
        crate::notify(
            app,
            tr(
                "This sound is not inside the book, so it does not play.",
                "Este sonido no está dentro del libro: no se reproduce.",
            ),
        );
        return;
    }
    if !is_loaded(&element) {
        load(app, element, Then::Play);
        return;
    }
    let playing = IN_PAGES.with(|m| m.borrow().loaded.as_ref().is_some_and(|l| l.playing));
    if playing {
        stop();
    } else {
        play(app);
    }
}

/// Goes to a share (0 to 1) of the audio element at `index`.
fn seek(app: &App, index: i32, share: f32) {
    let Some(element) = element(index) else { return };
    if element.src.is_none() {
        return;
    }
    if !is_loaded(&element) {
        load(app, element, Then::Seek(share));
        return;
    }
    IN_PAGES.with(|m| {
        let mut m = m.borrow_mut();
        let m = &mut *m;
        let (Some(player), Some(loaded)) = (&m.player, &mut m.loaded) else { return };
        loaded.seconds = f64::from(share.clamp(0.0, 1.0)) * loaded.duration;
        player.seek(loaded.seconds);
    });
    refresh();
}

/// Plays the sound loaded: the other voices pause.
fn play(app: &App) {
    crate::listening::pause();
    if app.global::<Aloud>().get_on() {
        crate::listen::stop(app);
    }
    IN_PAGES.with(|m| {
        let mut m = m.borrow_mut();
        let m = &mut *m;
        let (Some(player), Some(loaded)) = (&m.player, &mut m.loaded) else { return };
        player.play();
        loaded.playing = true;
    });
    refresh();
}

/// Reads an audio element's file from the book, loads it in the player,
/// and plays it or goes to a place in it.
fn load(app: &App, element: MediaElement, then: Then) {
    let Some(src) = element.src.clone() else { return };
    let (reply, answer) = channel();
    let sent = with_state(|s| s.pages.send(PageCommand::Resource { path: src.clone(), reply }));
    if sent.is_none() {
        return;
    }
    let loading = LOADING.fetch_add(1, Ordering::Relaxed) + 1;
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let clip = NarrationClip { audio: src.clone(), begin: 0.0, end: f64::INFINITY };
        let prepared = match answer.recv().ok().flatten() {
            Some(bytes) => {
                let mut bytes = Some(bytes);
                narration::prepare(&[clip], &mut |_| bytes.take().ok_or_else(|| "read twice".to_string()))
            }
            None => Err("not in the book".to_string()),
        };
        let _ = weak.upgrade_in_event_loop(move |app| {
            if LOADING.load(Ordering::Relaxed) != loading {
                return;
            }
            let narrated = match prepared {
                Ok(narrated) => narrated,
                Err(e) => {
                    log::warn!("audio {src}: {e}");
                    crate::notify(
                        &app,
                        tr("This sound could not be played.", "No se pudo reproducir este sonido."),
                    );
                    return;
                }
            };
            let duration = narrated.timeline().duration();
            let weak = app.as_weak();
            IN_PAGES.with(|m| {
                let mut m = m.borrow_mut();
                let m = &mut *m;
                let player = m.player.get_or_insert_with(|| {
                    Narration::new(move |load, event| {
                        let _ = weak.upgrade_in_event_loop(move |_| heard(load, event));
                    })
                });
                let load = player.load(narrated, 0);
                let seconds = match then {
                    Then::Play => 0.0,
                    Then::Seek(share) => f64::from(share.clamp(0.0, 1.0)) * duration,
                };
                if seconds > 0.0 {
                    player.seek(seconds);
                }
                m.loaded =
                    Some(Loaded { document: element.document, src, load, playing: false, seconds, duration });
            });
            match then {
                Then::Play => play(&app),
                Then::Seek(_) => refresh(),
            }
        });
    });
}

/// What the player says it is doing.
fn heard(load: u64, event: NarrationEvent) {
    let changed = IN_PAGES.with(|m| {
        let mut m = m.borrow_mut();
        let loaded = m.loaded.as_mut().filter(|l| l.load == load)?;
        match event {
            NarrationEvent::Position { seconds, duration } => {
                loaded.seconds = seconds;
                if duration > 0.0 {
                    loaded.duration = duration;
                }
            }
            NarrationEvent::Ended => {
                loaded.playing = false;
                loaded.seconds = loaded.duration;
            }
            NarrationEvent::Error(message) => {
                log::warn!("audio {}: {message}", loaded.src);
                loaded.playing = false;
            }
            NarrationEvent::Playing(_) | NarrationEvent::Clip(_) => return None,
        }
        Some(())
    });
    if changed.is_some() {
        refresh();
    }
}

/// Opens the video at `index` in the system's player: its file is written
/// out of the book for it.
fn open(app: &App, index: i32) {
    let Some(element) = element(index) else { return };
    let Some(src) = element.src else {
        crate::notify(
            app,
            tr(
                "This video is not inside the book, so it does not play.",
                "Este video no está dentro del libro: no se reproduce.",
            ),
        );
        return;
    };
    // Only a known video type leaves the book (see `mime_type`).
    if mime_type(&file_name(&src)).is_none() {
        crate::notify(
            app,
            tr(
                "This file is not a video Colophon knows, so it stays in the book.",
                "Este archivo no es un video que Colophon conozca: se queda en el libro.",
            ),
        );
        return;
    }
    // Another voice would talk over it.
    stop();
    crate::listening::pause();
    if app.global::<Aloud>().get_on() {
        crate::listen::stop(app);
    }
    let (reply, answer) = channel();
    let sent = with_state(|s| s.pages.send(PageCommand::Resource { path: src.clone(), reply }));
    if sent.is_none() {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let opened = match answer.recv().ok().flatten() {
            Some(bytes) => open_outside(&file_name(&src), &bytes),
            None => Err("not in the book".to_string()),
        };
        if let Err(e) = opened {
            log::warn!("video {src}: {e}");
            let _ = weak.upgrade_in_event_loop(|app| {
                crate::notify(
                    &app,
                    tr(
                        "No app to play this video was found.",
                        "No se encontró una app para reproducir este video.",
                    ),
                );
            });
        }
    });
}

/// The name a media file gets out of the book: its own, in letters, digits
/// and a few signs.
fn file_name(src: &str) -> String {
    let base = src.rsplit('/').next().unwrap_or(src);
    let name: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    let name = name.trim_start_matches('.');
    if name.is_empty() { "video".to_string() } else { name.to_string() }
}

/// A video's type, by its file's extension; `None` for anything that is
/// not a known video type. Only those leave the book: the system opens a
/// file by its extension, and a ".bat" or ".exe" would run, not play.
fn mime_type(name: &str) -> Option<&'static str> {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    Some(match extension.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogv" | "ogg" => "video/ogg",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "3gp" => "video/3gpp",
        _ => return None,
    })
}

/// Hands `bytes`, named `name`, to the app that plays videos.
#[cfg(target_os = "android")]
fn open_outside(name: &str, bytes: &[u8]) -> Result<(), String> {
    let kind = mime_type(name).ok_or("not a known video type")?;
    if colophon_spike_ui::android_bridge::open_media(name, kind, bytes) {
        Ok(())
    } else {
        Err("no activity took it".into())
    }
}

/// Writes `bytes` to a temporary file named `name`, and opens it with the
/// system's handler for its type.
#[cfg(not(target_os = "android"))]
fn open_outside(name: &str, bytes: &[u8]) -> Result<(), String> {
    let dir = std::env::temp_dir().join("colophon-media");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let kind = mime_type(name).ok_or("not a known video type")?;
    let path = dir.join(name);
    log::debug!("opening {} ({kind})", path.display());
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let (opener, result) =
        ("start", std::process::Command::new("cmd").args(["/C", "start", ""]).arg(&path).spawn());
    #[cfg(target_os = "macos")]
    let (opener, result) = ("open", std::process::Command::new("open").arg(&path).spawn());
    #[cfg(all(unix, not(target_os = "macos")))]
    let (opener, result) = ("xdg-open", std::process::Command::new("xdg-open").arg(&path).spawn());
    let mut child = result.map_err(|e| format!("{opener}: {e}"))?;
    // xdg-open and open end once the player starts; a failure shows in
    // their exit status. The wait is on this thread, not the event loop.
    match child.wait() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{opener} ended with {status}")),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks_read_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(clock(f64::NAN), "0:00");
    }

    #[test]
    fn media_files_get_plain_names_and_types() {
        assert_eq!(file_name("video/My clip (1).mp4"), "My_clip__1_.mp4");
        assert_eq!(file_name("../.hidden.webm"), "hidden.webm");
        assert_eq!(file_name("a/"), "video");
        assert_eq!(mime_type("clip.MP4"), Some("video/mp4"));
        assert_eq!(mime_type("clip.ogv"), Some("video/ogg"));
        assert_eq!(mime_type("clip"), None);
        // Files the system would run, not play, never leave the book.
        assert_eq!(mime_type(&file_name("video/setup.exe")), None);
        assert_eq!(mime_type(&file_name("video/play.bat")), None);
        assert_eq!(mime_type(&file_name("video/clip.mp4.cmd")), None);
    }
}
