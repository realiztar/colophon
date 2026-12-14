//! Reading along with the book's own narration (EPUB 3 Media Overlays):
//! the recording plays clip by clip, chapter after chapter, and the text of
//! each clip is marked on the page as it is heard, the way reading aloud
//! marks its sentence; the pages turn to follow it. A tap on narrated text
//! (or "Read aloud from here" on a selection) goes on from its clip, and
//! turning pages by hand goes on from the new page.
//!
//! The book's audio is read from inside the book; nothing is fetched.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use colophon_audio::narration::{self, Narrated, Narration, NarrationClip, NarrationEvent, Timeline};
use colophon_epub::{Book, Clip};
use colophon_spike_ui::pages::{Followed, Mark, MediaCommand};
use colophon_spike_ui::worker::PageCommand;
use slint::ComponentHandle;

use crate::ui::{Aloud, App};
use crate::{marks, with_state};

/// The narration's chapter: a document of the reading order, its clips,
/// and where each clip's text is.
struct Chapter {
    /// In the reading order, from 0.
    document: usize,
    ids: Vec<String>,
    /// Each clip's text, from CFI to CFI, to mark it.
    ranges: Vec<Option<(String, String)>>,
    timeline: Timeline,
    narrated: Narrated,
}

/// Where to start in a chapter once it is ready.
#[derive(Debug, Clone, Copy, PartialEq)]
enum At {
    Clip(usize),
    /// The first clip on the pages on screen.
    Shown,
    /// The clip under a point of the page image (fractions).
    Point(f32, f32),
}

#[derive(Default)]
struct Narrating {
    book: Option<Arc<Book>>,
    /// The documents with a narration, in reading order.
    narrated: Vec<usize>,
    player: Option<Narration>,
    chapter: Option<Chapter>,
    /// The load of the chapter playing, and the clip heard.
    load: u64,
    clip: Option<usize>,
    /// Where the narration stopped: the document, its clip, and the page
    /// on screen then; it goes on from there if that page is still shown.
    kept: Option<(usize, usize, (usize, usize))>,
    /// The pages on screen, last seen; and until when a new one is the
    /// narration's own turn, not the reader's.
    seen: Option<(usize, usize)>,
    ours_until: Option<Instant>,
    /// A clip running on past the pages on screen: turn the page this far
    /// (0 to 1) into it.
    turn_at: Option<(usize, f32)>,
}

thread_local! {
    static NARRATING: RefCell<Narrating> = RefCell::new(Narrating::default());
}

/// Each book opened, and each chapter asked for: what arrives for an older
/// one is dropped.
static OPENED: AtomicU64 = AtomicU64::new(0);
static PREPARING: AtomicU64 = AtomicU64::new(0);

/// How long a page shown after the narration turned it counts as its turn.
const OURS: Duration = Duration::from_millis(1500);

/// The sentence being read: as reading aloud marks it.
const COLOR: [u8; 3] = [255, 196, 92];

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

fn tr(english: &str, spanish_text: &str) -> String {
    if spanish() { spanish_text } else { english }.to_string()
}

/// The book at `path` opened: whether it has a narration, and audio or
/// video in its pages, read on a thread.
pub fn opened(app: &App, path: PathBuf) {
    closed(app);
    let opened = OPENED.fetch_add(1, Ordering::Relaxed) + 1;
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let Ok(book) = Book::open(&path) else { return };
        let features = book.features();
        let narrated: Vec<usize> = if features.has_media_overlays {
            (0..book.spine().len()).filter(|&d| book.has_media_overlay(d)).collect()
        } else {
            Vec::new()
        };
        let media = features.has_audio || features.has_video;
        let book = Arc::new(book);
        let _ = weak.upgrade_in_event_loop(move |app| {
            if OPENED.load(Ordering::Relaxed) != opened {
                return;
            }
            app.global::<Aloud>().set_narration_possible(!narrated.is_empty());
            crate::media::book_has_media(&app, media);
            NARRATING.with(|n| {
                let mut n = n.borrow_mut();
                n.book = Some(book);
                n.narrated = narrated;
            });
        });
    });
}

/// The reader closed: the narration stops and forgets the book.
pub fn closed(app: &App) {
    OPENED.fetch_add(1, Ordering::Relaxed);
    PREPARING.fetch_add(1, Ordering::Relaxed);
    let player = NARRATING.with(|n| {
        let mut n = n.borrow_mut();
        let player = n.player.take();
        *n = Narrating::default();
        player
    });
    if let Some(player) = player {
        player.unload();
        // Its thread ends when it is dropped: not on the event loop.
        std::thread::spawn(move || drop(player));
    }
    let aloud = app.global::<Aloud>();
    aloud.set_narration_possible(false);
    aloud.set_narrating(false);
    aloud.set_choosing(false);
}

/// Whether the book open has a narration of its own.
pub fn available() -> bool {
    NARRATING.with(|n| !n.borrow().narrated.is_empty())
}

/// Whether the narration is what reads aloud now.
fn active(app: &App) -> bool {
    let aloud = app.global::<Aloud>();
    aloud.get_on() && aloud.get_narrating()
}

/// The document and page on screen, from 0 and 1.
fn here() -> Option<(usize, usize)> {
    with_state(|s| s.location.map(|l| (l.0.saturating_sub(1), l.2))).flatten()
}

/// Starts the narration on the pages on screen (or where it stopped, if
/// they are still shown); `point`, a place on the page to start from.
pub fn start(app: &App, point: Option<(f32, f32)>) {
    // One voice at a time.
    crate::listening::pause();
    crate::media::stop();
    let aloud = app.global::<Aloud>();
    aloud.set_choosing(false);
    aloud.set_on(true);
    aloud.set_playing(true);
    aloud.set_narrating(true);
    let Some((document, page)) = here() else { return };
    let (kept, loaded) = NARRATING.with(|n| {
        let n = n.borrow();
        (n.kept, n.chapter.as_ref().map(|c| c.document))
    });
    let at = match (point, kept) {
        (Some((x, y)), _) => At::Point(x, y),
        (None, Some((d, clip, shown))) if d == document && shown == (document, page) => At::Clip(clip),
        _ => At::Shown,
    };
    NARRATING.with(|n| {
        let mut n = n.borrow_mut();
        n.kept = None;
        n.seen = Some((document, page));
    });
    if loaded == Some(document) {
        go_to(app, at);
        return;
    }
    let narrated = NARRATING.with(|n| n.borrow().narrated.clone());
    if narrated.contains(&document) {
        prepare(app, document, at);
        return;
    }
    // No narration here: the next part that has one.
    match narrated.iter().find(|&&d| d > document) {
        Some(&next) => prepare(app, next, At::Clip(0)),
        None => {
            crate::listen::stop(app);
            crate::notify(
                app,
                tr("The book has no narration from here on.", "El libro no tiene narración desde acá."),
            );
        }
    }
}

/// Reads chapter `document`'s narration on a thread, then plays it from `at`.
fn prepare(app: &App, document: usize, at: At) {
    let Some(book) = NARRATING.with(|n| n.borrow().book.clone()) else { return };
    let preparing = PREPARING.fetch_add(1, Ordering::Relaxed) + 1;
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let chapter = read_chapter(&book, document);
        let _ = weak.upgrade_in_event_loop(move |app| {
            if PREPARING.load(Ordering::Relaxed) != preparing || !active(&app) {
                return;
            }
            match chapter {
                Ok(chapter) => {
                    NARRATING.with(|n| n.borrow_mut().chapter = Some(chapter));
                    go_to(&app, at);
                }
                Err(e) => {
                    log::warn!("narration of document {document}: {e}");
                    crate::listen::stop(&app);
                    crate::notify(
                        &app,
                        tr(
                            "The book's narration could not be played.",
                            "No se pudo reproducir la narración del libro.",
                        ),
                    );
                }
            }
        });
    });
}

/// A chapter's clips, where their text is, and their audio, read.
fn read_chapter(book: &Book, document: usize) -> Result<Chapter, String> {
    let clips: Vec<Clip> = book.media_overlay(document).ok_or("no media overlay")?;
    if clips.is_empty() {
        return Err("a media overlay without clips".into());
    }
    let ids: Vec<String> = clips.iter().map(|c| c.text_fragment.clone()).collect();
    let ranges = book.fragment_ranges(document, &ids);
    let wanted = clips_to_play(&clips);
    let narrated = narration::prepare(&wanted, &mut |path| book.resource(path).map_err(|e| e.to_string()))?;
    let timeline = narrated.timeline().clone();
    Ok(Chapter { document, ids, ranges, timeline, narrated })
}

/// The clips as the player takes them.
fn clips_to_play(clips: &[Clip]) -> Vec<NarrationClip> {
    clips.iter().map(|c| NarrationClip { audio: c.audio_path.clone(), begin: c.begin, end: c.end }).collect()
}

/// Plays the chapter ready from `at`.
fn go_to(app: &App, at: At) {
    match at {
        At::Clip(clip) => play_from(app, clip),
        At::Shown => {
            let Some(ids) = NARRATING.with(|n| n.borrow().chapter.as_ref().map(|c| c.ids.clone())) else {
                return;
            };
            ask(
                app,
                |reply| MediaCommand::FirstShown { ids, reply },
                |app, found| {
                    play_from(app, found.flatten().unwrap_or(0));
                },
            );
        }
        At::Point(x, y) => {
            let Some(ids) = NARRATING.with(|n| n.borrow().chapter.as_ref().map(|c| c.ids.clone())) else {
                return;
            };
            ask(
                app,
                |reply| MediaCommand::At { x, y, ids, reply },
                |app, found| match found.flatten() {
                    Some(clip) => play_from(app, clip),
                    None => go_to(app, At::Shown),
                },
            );
        }
    }
}

/// Asks the pages something, and does `then` with the answer on the
/// event loop.
fn ask<T: Send + 'static>(
    app: &App,
    command: impl FnOnce(std::sync::mpsc::Sender<T>) -> MediaCommand,
    then: impl FnOnce(&App, Option<T>) + Send + 'static,
) {
    let (reply, answer) = channel();
    let sent = with_state(|s| {
        s.reading?;
        s.pages.send(PageCommand::Media(command(reply)));
        Some(())
    })
    .flatten();
    if sent.is_none() {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let found = answer.recv().ok();
        let _ = weak.upgrade_in_event_loop(move |app| then(&app, found));
    });
}

/// Plays the chapter ready from clip `clip`: loaded if it is not yet.
fn play_from(app: &App, clip: usize) {
    if !active(app) {
        return;
    }
    let speed = crate::listen::rate(app);
    let playing = app.global::<Aloud>().get_playing();
    let weak = app.as_weak();
    NARRATING.with(|n| {
        let mut n = n.borrow_mut();
        let n = &mut *n;
        let Some(chapter) = &n.chapter else { return };
        let player = n.player.get_or_insert_with(|| {
            Narration::new(move |load, event| {
                let _ = weak.upgrade_in_event_loop(move |app| heard(&app, load, event));
            })
        });
        let clip = clip.min(chapter.timeline.len().saturating_sub(1));
        n.load = player.load(chapter.narrated.clone(), clip);
        n.clip = None;
        n.turn_at = None;
        player.set_speed(speed);
        if playing {
            player.play();
        }
    });
}

/// What the narration says it is doing.
fn heard(app: &App, load: u64, event: NarrationEvent) {
    if !active(app) || NARRATING.with(|n| n.borrow().load) != load {
        return;
    }
    if !matches!(event, NarrationEvent::Position { .. }) {
        log::debug!("narration, load {load}: {event:?}");
    }
    match event {
        NarrationEvent::Clip(clip) => show(app, clip),
        NarrationEvent::Position { seconds, .. } => turn_within(app, seconds),
        NarrationEvent::Ended => next_chapter(app),
        NarrationEvent::Error(message) => {
            log::warn!("narration: {message}");
            crate::listen::stop(app);
            crate::notify(app, tr("The narration stopped working.", "La narración dejó de funcionar."));
        }
        // The card shows what the reader asked for: a chapter ending and
        // the next starting is no pause.
        NarrationEvent::Playing(_) => {}
    }
}

/// Clip `clip` is heard: its text marked, and its page shown.
fn show(app: &App, clip: usize) {
    let follow = NARRATING.with(|n| {
        let mut n = n.borrow_mut();
        n.clip = Some(clip);
        n.turn_at = None;
        let chapter = n.chapter.as_ref()?;
        let id = chapter.ids.get(clip)?.clone();
        let range = chapter.ranges.get(clip).cloned().flatten();
        Some((chapter.document, id, range))
    });
    let Some((document, fragment, range)) = follow else { return };
    marks::speaking(range.as_ref().map(|(start, end)| Mark {
        id: crate::listen::MARK_ID,
        document,
        start: start.clone(),
        end: end.clone(),
        color: COLOR,
        underline: false,
    }));
    let (start, end) = range.unwrap_or_default();
    NARRATING.with(|n| n.borrow_mut().ours_until = Some(Instant::now() + OURS));
    ask(
        app,
        |reply| MediaCommand::Follow { document, fragment, start, end, reply },
        move |app, followed| {
            let Some(Followed { share, .. }) = followed else { return };
            if !active(app) {
                return;
            }
            NARRATING.with(|n| {
                let mut n = n.borrow_mut();
                if n.clip == Some(clip) {
                    n.turn_at = share.filter(|s| *s > 0.0 && *s < 1.0).map(|s| (clip, s));
                }
            });
        },
    );
}

/// A clip that runs on past the pages on screen turns the page when the
/// narration is as far into it as the text on screen.
fn turn_within(app: &App, seconds: f64) {
    let turn = NARRATING.with(|n| {
        let mut n = n.borrow_mut();
        let (clip, share) = n.turn_at?;
        let chapter = n.chapter.as_ref()?;
        let start = chapter.timeline.start_of(clip)?;
        let end = chapter.timeline.start_of(clip + 1).unwrap_or(chapter.timeline.duration());
        let into = (seconds - start) / (end - start).max(0.001);
        if n.clip != Some(clip) || into < f64::from(share) {
            return None;
        }
        n.turn_at = None;
        n.ours_until = Some(Instant::now() + OURS);
        Some(())
    });
    if turn.is_some() {
        app.invoke_turn_page(1);
    }
}

/// The chapter ended: on to the next with a narration, or the end.
fn next_chapter(app: &App) {
    let next = NARRATING.with(|n| {
        let n = n.borrow();
        let document = n.chapter.as_ref()?.document;
        n.narrated.iter().copied().find(|&d| d > document)
    });
    match next {
        Some(document) => prepare(app, document, At::Clip(0)),
        None => {
            NARRATING.with(|n| n.borrow_mut().kept = None);
            crate::listen::stop(app);
            crate::notify(app, tr("The narration ended.", "Terminó la narración."));
        }
    }
}

/// Pauses, or goes on.
pub fn toggle(app: &App) {
    let aloud = app.global::<Aloud>();
    let playing = !aloud.get_playing();
    aloud.set_playing(playing);
    let loaded = NARRATING.with(|n| {
        let n = n.borrow();
        let player = n.player.as_ref().filter(|_| n.chapter.is_some())?;
        if playing {
            player.play();
        } else {
            player.pause();
        }
        Some(())
    });
    if loaded.is_none() && playing {
        start(app, None);
    }
}

/// The clip before (or, at the start of one, the one before that) or the
/// next one.
pub fn skip(app: &App, forward: bool) {
    let target = NARRATING.with(|n| {
        let n = n.borrow();
        let chapter = n.chapter.as_ref()?;
        let player = n.player.as_ref()?;
        let clip = n.clip.unwrap_or(0);
        let target = if forward {
            clip + 1
        } else {
            // Well into a long clip, back to its start; else the one before.
            let start = chapter.timeline.start_of(clip).unwrap_or(0.0);
            if player.seconds() - start > 2.0 { clip } else { clip.saturating_sub(1) }
        };
        Some((target, chapter.timeline.len()))
    });
    let Some((target, clips)) = target else { return };
    if target >= clips {
        next_chapter(app);
        return;
    }
    NARRATING.with(|n| {
        let n = n.borrow();
        if let (Some(player), Some(chapter)) = (&n.player, &n.chapter) {
            player.seek_clip(&chapter.timeline, target);
        }
    });
}

/// The pace changed.
pub fn set_rate(app: &App) {
    let speed = crate::listen::rate(app);
    NARRATING.with(|n| {
        if let Some(player) = &n.borrow().player {
            player.set_speed(speed);
        }
    });
}

/// Stops the narration, keeping its place for the next start.
pub fn stop(app: &App) {
    let aloud = app.global::<Aloud>();
    let was = aloud.get_narrating();
    aloud.set_narrating(false);
    PREPARING.fetch_add(1, Ordering::Relaxed);
    let here = here();
    NARRATING.with(|n| {
        let mut n = n.borrow_mut();
        if let Some(player) = &n.player {
            player.pause();
        }
        if was && let (Some(chapter), Some(clip), Some(here)) = (&n.chapter, n.clip, here) {
            n.kept = Some((chapter.document, clip, here));
        }
        n.turn_at = None;
        n.load += 1;
    });
}

/// New pages on screen: a turn by hand goes on from them.
pub fn page_shown(app: &App, location: (usize, usize, usize, usize)) {
    if !active(app) {
        return;
    }
    let here = (location.0.saturating_sub(1), location.2);
    let by_hand = NARRATING.with(|n| {
        let mut n = n.borrow_mut();
        let moved = n.seen != Some(here);
        n.seen = Some(here);
        let ours = n.ours_until.is_some_and(|until| Instant::now() < until);
        moved && !ours
    });
    if !by_hand {
        return;
    }
    let (loaded, narrated) = NARRATING.with(|n| {
        let n = n.borrow();
        (n.chapter.as_ref().map(|c| c.document), n.narrated.contains(&here.0))
    });
    if loaded == Some(here.0) {
        go_to(app, At::Shown);
    } else if narrated {
        prepare(app, here.0, At::Shown);
    } else {
        // Pages without a narration: it waits for the reader.
        let aloud = app.global::<Aloud>();
        aloud.set_playing(false);
        NARRATING.with(|n| {
            let mut n = n.borrow_mut();
            if let Some(player) = &n.player {
                player.pause();
            }
            n.chapter = None;
            n.load += 1;
        });
        marks::speaking(None);
        crate::notify(app, tr("This page has no narration.", "Esta página no tiene narración."));
    }
}

/// A tap on the page while the narration plays: from the clip under it.
/// False when the narration is not on (and no choice of voices is open),
/// for the tap to do what it does.
pub fn tapped(app: &App, x: f32, y: f32) -> bool {
    // The choice of voices, left open: a tap on the page closes it.
    let aloud = app.global::<Aloud>();
    if aloud.get_choosing() && !aloud.get_on() {
        aloud.set_choosing(false);
        return true;
    }
    if !active(app) || NARRATING.with(|n| n.borrow().chapter.is_none()) {
        return false;
    }
    let Some(ids) = NARRATING.with(|n| n.borrow().chapter.as_ref().map(|c| c.ids.clone())) else {
        return false;
    };
    let heard = NARRATING.with(|n| n.borrow().clip);
    ask(
        app,
        |reply| MediaCommand::At { x, y, ids, reply },
        move |app, found| match found.flatten() {
            // Another sentence: the narration goes there.
            Some(clip) if Some(clip) != heard => {
                let aloud = app.global::<Aloud>();
                aloud.set_playing(true);
                NARRATING.with(|n| {
                    let n = n.borrow();
                    if let (Some(player), Some(chapter)) = (&n.player, &n.chapter) {
                        player.seek_clip(&chapter.timeline, clip);
                        player.play();
                    }
                });
            }
            // Off the text, or on the sentence being read: the tools.
            _ => app.set_reader_chrome(!app.get_reader_chrome()),
        },
    );
    true
}
