//! Audiobooks: an M4B, an MP3 or a folder of tracks, played by
//! colophon-audio's player. The place is kept as the share of the book
//! heard, as for any book; bookmarks are kept in `audio-bookmarks.json` in
//! the library's folder, as seconds from the start of the book.
//!
//! Putting the player away leaves the book playing, with a mini player in
//! the window. The system's media controls (colophon-media) show the book
//! outside the app as long as it is loaded: the media keys, the lock
//! screen, and on Android the notification and the service that keep it
//! playing in the background.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use colophon_audio::player::Progress;
use colophon_audio::{Audiobook, Player, PlayerEvent, Position, SleepTimer};
use colophon_media::{Action, MediaControls, Metadata, Playback};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use crate::ui::{App, AudioChapter, AudioMark, Listening};
use crate::with_state;

/// The speeds the speed chip goes through.
const SPEEDS: [f32; 8] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

#[derive(Default)]
struct State {
    player: Option<Player>,
    book: Option<Audiobook>,
    /// The book's place in the library, and its key.
    index: usize,
    key: String,
    playing: bool,
    last: Option<Progress>,
    speed: usize,
    sleep: SleepTimer,
    /// Every book's bookmarks, and where they are kept.
    marks: HashMap<String, Vec<f64>>,
    file: Option<PathBuf>,
    chapters: Option<Rc<VecModel<AudioChapter>>>,
    /// The system's media controls, while a book is loaded.
    controls: Option<MediaControls>,
    /// The cover the controls show, as an image file's bytes.
    cover: Option<Vec<u8>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { speed: 1, ..State::default() });
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

fn tr(es: &str, en: &str) -> String {
    if spanish() { es.into() } else { en.into() }
}

/// Reads the bookmarks kept in `dir`.
pub fn load(dir: &Path) {
    let file = dir.join("audio-bookmarks.json");
    let marks = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| {
            serde_json::from_str(&text).map_err(|e| log::warn!("audio-bookmarks.json: {e}")).ok()
        })
        .unwrap_or_default();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.marks = marks;
        s.file = Some(file);
    });
}

fn save_marks(s: &State) {
    let Some(file) = &s.file else { return };
    let written = serde_json::to_string_pretty(&s.marks).map_err(|e| e.to_string()).and_then(|text| {
        let temp = file.with_extension("json.new");
        std::fs::write(&temp, text).and_then(|_| std::fs::rename(&temp, file)).map_err(|e| e.to_string())
    });
    if let Err(e) = written {
        log::error!("could not keep the bookmarks: {e}");
    }
}

/// "1:02:03" or "4:05".
fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// "3 h 20 min", "12 min".
fn span(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round().max(1.0) as u64;
    if minutes < 60 { format!("{minutes} min") } else { format!("{} h {} min", minutes / 60, minutes % 60) }
}

fn chapter_title(book: &Audiobook, index: usize) -> String {
    match book.chapters.get(index) {
        Some(c) if !c.title.trim().is_empty() => c.title.clone(),
        _ => format!("{} {}", tr("Capítulo", "Chapter"), index + 1),
    }
}

fn speed_text(speed: f32) -> String {
    let text = format!("{speed}×");
    if spanish() { text.replace('.', ",") } else { text }
}

/// Opens the audiobook at `index` of the library, where it was left. The
/// book already playing just shows its player again.
pub fn open(app: &App, index: usize) {
    let listening = app.global::<Listening>();
    if listening.get_open() {
        if STATE.with(|s| s.borrow().index) == index {
            app.set_reading(false);
            listening.set_shown(true);
            return;
        }
        close(app);
    }
    let Some((path, key, cover)) = with_state(|s| {
        let book = s.books.get(index)?;
        let cover = s.model.row_data(index).filter(|item| item.has_cover).map(|item| item.cover);
        Some((book.epub()?.to_path_buf(), book.key.clone(), cover))
    })
    .flatten() else {
        return;
    };
    let book = match colophon_audio::audiobook::open(&path) {
        Ok(book) => book,
        Err(e) => {
            crate::notify(app, format!("{}: {e}", tr("No se pudo abrir", "Couldn't open it")));
            return;
        }
    };
    let weak = app.as_weak();
    let player = Player::new(move |event| {
        let _ = weak.upgrade_in_event_loop(move |app| heard(&app, event));
    });
    // Where it was left: the share of the book heard.
    let at = crate::home::progress(&key)
        .filter(|p| *p > 0.0 && *p < 0.999)
        .map_or(Position::default(), |p| book.position_at(f64::from(p) * book.duration));
    player.load(&book, at);
    let speed = STATE.with(|s| s.borrow().speed);
    player.set_speed(SPEEDS[speed]);

    let listening = app.global::<Listening>();
    listening.set_title(book.title.clone().into());
    listening.set_author(book.author.clone().unwrap_or_default().into());
    listening.set_narrator(book.narrator.clone().unwrap_or_default().into());
    let cover = cover.or_else(|| book.cover.as_ref().and_then(|c| decode(&c.data)));
    let cover_file = book.cover.as_ref().map(|c| c.data.clone()).or_else(|| cover.as_ref().and_then(encode));
    listening.set_tint(cover.as_ref().map_or(slint::Color::from_rgb_u8(42, 38, 34), tint));
    listening.set_cover(cover.unwrap_or_default());
    listening.set_playing(false);
    listening.set_sheet(0);
    listening.set_speed(speed_text(SPEEDS[speed]).into());
    listening.set_sleep("".into());
    let chapters = Rc::new(VecModel::from(
        book.chapters
            .iter()
            .enumerate()
            .map(|(i, c)| AudioChapter {
                title: chapter_title(&book, i).into(),
                starts: clock(c.start).into(),
                length: clock(c.end - c.start).into(),
                current: i == at.chapter,
            })
            .collect::<Vec<_>>(),
    ));
    listening.set_chapters(ModelRc::from(chapters.clone()));
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.player = Some(player);
        s.book = Some(book);
        s.index = index;
        s.key = key.clone();
        s.playing = false;
        s.last = None;
        s.sleep = SleepTimer::Off;
        s.chapters = Some(chapters);
        s.cover = cover_file;
        s.controls = None;
    });
    show_marks(app);
    show_place(app, at.chapter, at.seconds);
    app.set_reading(false);
    listening.set_open(true);
    listening.set_shown(true);
    crate::home::started(&key, true);
    start_controls(app);
    show_chapter(at.chapter);
}

/// Puts the book in the system's media controls.
fn start_controls(app: &App) {
    let mut config = colophon_media::Config::new(if spanish() { "es" } else { "en" });
    config.window = window_handle(app);
    let weak = app.as_weak();
    let controls = MediaControls::new(&config, move |action| {
        let _ = weak.upgrade_in_event_loop(move |app| act(&app, action));
    });
    match controls {
        Ok(mut controls) => {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                controls.set_speed(SPEEDS[s.speed]);
                s.controls = Some(controls);
            });
        }
        Err(e) => log::info!("no media controls: {e}"),
    }
}

/// The window's handle, which Windows' media controls belong to.
#[cfg(windows)]
fn window_handle(app: &App) -> Option<isize> {
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    app.window()
        .with_winit_window(|window| match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
            _ => None,
        })
        .flatten()
}

#[cfg(not(windows))]
fn window_handle(_app: &App) -> Option<isize> {
    None
}

/// What the system's controls asked for.
fn act(app: &App, action: Action) {
    if !app.global::<Listening>().get_open() {
        return;
    }
    match action {
        Action::Play => with_player(Player::play),
        Action::Pause | Action::Stop => with_player(Player::pause),
        Action::Toggle => toggle(),
        Action::Next => with_player(Player::next_chapter),
        Action::Previous => with_player(Player::previous_chapter),
        Action::SeekBy(seconds) => with_player(|p| p.skip(seconds)),
        Action::SetPosition(at) => {
            let chapter = STATE.with(|s| s.borrow().last.map_or(0, |p| p.position.chapter));
            with_player(|p| p.seek_to(Position { chapter, seconds: at.as_secs_f64() }));
            show_place(app, chapter, at.as_secs_f64());
        }
    }
}

/// The chapter at `index`, as the system's controls show it.
fn show_chapter(index: usize) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let s = &mut *s;
        let (Some(book), Some(controls)) = (&s.book, &mut s.controls) else { return };
        let length = book.chapters.get(index).map(|c| c.end - c.start).filter(|l| *l > 0.0);
        controls.set_metadata(&Metadata {
            title: chapter_title(book, index),
            author: book.author.clone(),
            album: Some(book.title.clone()),
            cover: s.cover.clone(),
            duration: length.map(Duration::from_secs_f64),
        });
    });
}

/// Playing or paused, and where in the chapter, for the system's controls.
fn show_playback() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let position = Duration::from_secs_f64(s.last.map_or(0.0, |p| p.position.seconds.max(0.0)));
        let playback = if s.playing { Playback::Playing { position } } else { Playback::Paused { position } };
        if let Some(controls) = &mut s.controls {
            controls.set_playback(playback);
        }
    });
}

/// Plays if paused, pauses if playing.
fn toggle() {
    STATE.with(|s| {
        let s = s.borrow();
        if let Some(player) = &s.player {
            if s.playing { player.pause() } else { player.play() }
        }
    });
}

/// A cover drawn in the app, as a PNG for the system's controls.
fn encode(image: &Image) -> Option<Vec<u8>> {
    let buffer = image.to_rgba8()?;
    let image = image::RgbaImage::from_raw(buffer.width(), buffer.height(), buffer.as_bytes().to_vec())?;
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).ok()?;
    Some(bytes)
}

fn decode(bytes: &[u8]) -> Option<Image> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        image.as_raw(),
        image.width(),
        image.height(),
    );
    Some(Image::from_rgba8(buffer))
}

/// The cover's average color, dimmed, for the background.
fn tint(image: &Image) -> slint::Color {
    let Some(buffer) = image.to_rgba8() else { return slint::Color::from_rgb_u8(42, 38, 34) };
    let pixels = buffer.as_slice();
    let step = (pixels.len() / 2048).max(1);
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for p in pixels.iter().step_by(step) {
        r += u64::from(p.r);
        g += u64::from(p.g);
        b += u64::from(p.b);
        n += 1;
    }
    let n = n.max(1);
    slint::Color::from_rgb_u8((r / n) as u8, (g / n) as u8, (b / n) as u8)
}

/// The chapter and the seconds into it, on screen.
fn show_place(app: &App, chapter: usize, seconds: f64) {
    STATE.with(|s| {
        let s = s.borrow();
        let Some(book) = &s.book else { return };
        let Some(c) = book.chapters.get(chapter) else { return };
        let length = c.end - c.start;
        let listening = app.global::<Listening>();
        listening.set_chapter(chapter_title(book, chapter).into());
        listening.set_chapter_place(
            if spanish() {
                format!("{} de {}", chapter + 1, book.chapters.len())
            } else {
                format!("{} of {}", chapter + 1, book.chapters.len())
            }
            .into(),
        );
        listening.set_length(length.max(1.0) as f32);
        listening.set_knob(seconds.clamp(0.0, length) as f32);
        listening.set_elapsed(clock(seconds).into());
        listening.set_remaining(format!("-{}", clock(length - seconds)).into());
        let left = (book.duration - c.start - seconds).max(0.0) / f64::from(SPEEDS[s.speed]);
        listening.set_book_left(
            match (left >= 30.0, spanish()) {
                (false, _) => String::new(),
                (true, true) => format!("quedan {} en el libro", span(left)),
                (true, false) => format!("{} left in the book", span(left)),
            }
            .into(),
        );
        if let Some(model) = &s.chapters {
            for i in 0..model.row_count() {
                if let Some(mut row) = model.row_data(i)
                    && row.current != (i == chapter)
                {
                    row.current = i == chapter;
                    model.set_row_data(i, row);
                }
            }
        }
    });
}

/// What the player said.
fn heard(app: &App, event: PlayerEvent) {
    let listening = app.global::<Listening>();
    if !listening.get_open() {
        return;
    }
    match event {
        PlayerEvent::Playing(playing) => {
            listening.set_playing(playing);
            let was = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().playing, playing));
            if was && !playing {
                keep(app);
            }
            show_playback();
        }
        PlayerEvent::Progress(progress) => {
            STATE.with(|s| s.borrow_mut().last = Some(progress));
            // The knob waits while it is held.
            if !listening.get_held() {
                show_place(app, progress.position.chapter, progress.position.seconds);
            }
            show_playback();
            let sleep = match (STATE.with(|s| s.borrow().sleep), progress.sleep_remaining) {
                (SleepTimer::Off, _) => String::new(),
                (SleepTimer::EndOfChapter, _) => tr("Fin del capítulo", "End of chapter"),
                (SleepTimer::After(_), Some(left)) => span(left),
                (SleepTimer::After(_), None) => String::new(),
            };
            listening.set_sleep(sleep.into());
        }
        PlayerEvent::Chapter(index) => show_chapter(index),
        PlayerEvent::Ended => {
            listening.set_playing(false);
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.playing = false;
                if let Some(book) = &s.book {
                    let end = book.duration;
                    let last = book.chapters.len().saturating_sub(1);
                    s.last = Some(Progress {
                        position: Position { chapter: last, seconds: end - book.chapters[last].start },
                        seconds: end,
                        duration: end,
                        sleep_remaining: None,
                    });
                }
            });
            keep(app);
            show_playback();
        }
        PlayerEvent::SleepTimerEnded => {
            STATE.with(|s| s.borrow_mut().sleep = SleepTimer::Off);
            listening.set_sleep("".into());
            crate::notify(app, tr("El temporizador pausó el libro.", "The sleep timer paused the book."));
        }
        PlayerEvent::Error(e) => {
            log::warn!("player: {e}");
            crate::notify(app, format!("{}: {e}", tr("No se puede reproducir", "Can't play it")));
        }
    }
}

/// Keeps the place heard, as the share of the book.
fn keep(app: &App) {
    let Some((index, key, share)) = STATE.with(|s| {
        let s = s.borrow();
        let last = s.last?;
        let duration = s.book.as_ref()?.duration;
        (duration > 0.0).then(|| (s.index, s.key.clone(), (last.seconds / duration) as f32))
    }) else {
        return;
    };
    let share = share.clamp(0.0001, 1.0);
    with_state(|s| {
        if let Some(book) = s.books.get_mut(index) {
            book.progress = share;
        }
    });
    crate::home::stopped(app, index, &key, Some(share), true);
    crate::home::started(&key, true);
}

fn close(app: &App) {
    let listening = app.global::<Listening>();
    keep(app);
    let state = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.chapters = None;
        s.book = None;
        s.cover = None;
        (s.player.take(), s.controls.take())
    });
    drop(state);
    listening.set_open(false);
    listening.set_shown(false);
    listening.set_playing(false);
    listening.set_cover(Image::default());
    listening.set_chapters(ModelRc::default());
    listening.set_marks(ModelRc::default());
    let key = STATE.with(|s| std::mem::take(&mut s.borrow_mut().key));
    let index = STATE.with(|s| s.borrow().index);
    if !key.is_empty() {
        crate::home::stopped(app, index, &key, None, true);
    }
    crate::home::refresh(app);
}

/// Stops the book, if one plays (the app goes away, a book opens).
pub fn stop(app: &App) {
    if app.global::<Listening>().get_open() {
        close(app);
    }
}

fn with_player(f: impl FnOnce(&Player)) {
    STATE.with(|s| {
        if let Some(player) = &s.borrow().player {
            f(player);
        }
    });
}

fn show_marks(app: &App) {
    let rows = STATE.with(|s| {
        let s = s.borrow();
        let Some(book) = &s.book else { return Vec::new() };
        s.marks
            .get(&s.key)
            .map(|marks| {
                marks
                    .iter()
                    .map(|&at| {
                        let chapter = book.chapter_at(at);
                        AudioMark { time: clock(at).into(), chapter: chapter_title(book, chapter).into() }
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    app.global::<Listening>().set_marks(ModelRc::new(VecModel::from(rows)));
}

pub fn connect(app: &App) {
    let listening = app.global::<Listening>();
    let weak = app.as_weak();
    listening.on_close(move || {
        if let Some(app) = weak.upgrade() {
            close(&app);
        }
    });
    listening.on_toggle(toggle);
    listening.on_skip(|seconds| with_player(|p| p.skip(f64::from(seconds))));
    listening.on_previous(|| with_player(Player::previous_chapter));
    listening.on_next(|| with_player(Player::next_chapter));
    let weak = app.as_weak();
    listening.on_seek(move |seconds| {
        let chapter = STATE.with(|s| s.borrow().last.map_or(0, |p| p.position.chapter));
        with_player(|p| p.seek_to(Position { chapter, seconds: f64::from(seconds) }));
        if let Some(app) = weak.upgrade() {
            show_place(&app, chapter, f64::from(seconds));
        }
    });
    let weak = app.as_weak();
    listening.on_go_to_chapter(move |index| {
        let index = index.max(0) as usize;
        with_player(|p| p.seek_chapter(index));
        if let Some(app) = weak.upgrade() {
            show_place(&app, index, 0.0);
            app.global::<Listening>().set_sheet(0);
        }
    });
    let weak = app.as_weak();
    listening.on_faster(move || {
        let speed = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.speed = (s.speed + 1) % SPEEDS.len();
            let speed = s.speed;
            if let Some(controls) = &mut s.controls {
                controls.set_speed(SPEEDS[speed]);
            }
            speed
        });
        with_player(|p| p.set_speed(SPEEDS[speed]));
        if let Some(app) = weak.upgrade() {
            app.global::<Listening>().set_speed(speed_text(SPEEDS[speed]).into());
            crate::prefs::save(&app);
        }
    });
    let weak = app.as_weak();
    listening.on_sleep_after(move |minutes| {
        let timer = match minutes {
            0 => SleepTimer::Off,
            m if m < 0 => SleepTimer::EndOfChapter,
            m => SleepTimer::After(Duration::from_secs(m as u64 * 60)),
        };
        STATE.with(|s| s.borrow_mut().sleep = timer);
        with_player(|p| p.set_sleep_timer(timer));
        if let Some(app) = weak.upgrade() {
            let text = match timer {
                SleepTimer::Off => String::new(),
                SleepTimer::EndOfChapter => tr("Fin del capítulo", "End of chapter"),
                SleepTimer::After(d) => span(d.as_secs_f64()),
            };
            app.global::<Listening>().set_sleep(text.into());
        }
    });
    let weak = app.as_weak();
    listening.on_add_mark(move || {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let Some(at) = s.last.map(|p| p.seconds) else { return };
            let key = s.key.clone();
            let marks = s.marks.entry(key).or_default();
            if !marks.iter().any(|m| (m - at).abs() < 1.0) {
                marks.push(at);
                marks.sort_by(f64::total_cmp);
            }
            save_marks(&s);
        });
        if let Some(app) = weak.upgrade() {
            show_marks(&app);
            crate::notify(&app, tr("Marcador agregado.", "Bookmark added."));
        }
    });
    let weak = app.as_weak();
    listening.on_go_to_mark(move |index| {
        let at = STATE.with(|s| {
            let s = s.borrow();
            s.marks.get(&s.key).and_then(|m| m.get(index.max(0) as usize).copied())
        });
        let Some(at) = at else { return };
        let place = STATE.with(|s| s.borrow().book.as_ref().map(|b| b.position_at(at)));
        let Some(place) = place else { return };
        with_player(|p| p.seek_to(place));
        if let Some(app) = weak.upgrade() {
            show_place(&app, place.chapter, place.seconds);
            app.global::<Listening>().set_sheet(0);
        }
    });
    let weak = app.as_weak();
    listening.on_remove_mark(move |index| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let key = s.key.clone();
            if let Some(marks) = s.marks.get_mut(&key)
                && (index.max(0) as usize) < marks.len()
            {
                marks.remove(index.max(0) as usize);
            }
            save_marks(&s);
        });
        if let Some(app) = weak.upgrade() {
            show_marks(&app);
        }
    });
}

/// Pauses the book, if one plays: reading aloud is about to start.
pub fn pause() {
    if STATE.with(|s| s.borrow().playing) {
        with_player(Player::pause);
    }
}

/// The speed chosen, as prefs keeps it: an index into the speeds.
pub fn speed() -> usize {
    STATE.with(|s| s.borrow().speed)
}

pub fn set_speed(app: &App, index: usize) {
    let index = index.min(SPEEDS.len() - 1);
    STATE.with(|s| s.borrow_mut().speed = index);
    app.global::<Listening>().set_speed(speed_text(SPEEDS[index]).into());
}
