//! Reading aloud with the system's voices (speech-dispatcher on Linux, the
//! Windows voices, Android's TextToSpeech): the sentences that start on the
//! pages on screen, one at a time, the one being read marked on the page;
//! after the last, the page turns and the next ones are read. Turning pages
//! by hand while it reads goes on from the new page. Nothing is sent
//! anywhere: the voices are the device's own.

use std::cell::RefCell;
use std::sync::mpsc::channel;

use colophon_audio::Speaker;
use colophon_audio::speech::{self, SpeechEvent, SpeechSettings, Utterance};
use colophon_spike_ui::pages::{Mark, Spoken};
use colophon_spike_ui::worker::PageCommand;
use slint::ComponentHandle;

use crate::ui::{Aloud, App};
use crate::{marks, with_state};

/// The id of the mark on the sentence being read, apart from the reader's
/// own highlights.
pub const MARK_ID: u64 = u64::MAX;

/// The paces the reader chooses from: 0.8×, 1×, 1.25×, 1.5×, 2×.
const RATES: [f32; 5] = [0.8, 1.0, 1.25, 1.5, 2.0];

/// The sentence being read: a soft amber behind it.
const COLOR: [u8; 3] = [255, 196, 92];

/// Utterance ids: the batch (the pages they came from) times this, plus
/// the sentence's place, so an event of pages left behind is told apart.
const BATCH: u64 = 100_000;

#[derive(Default)]
struct Listening {
    speaker: Option<Speaker>,
    /// The voice is being found.
    starting: bool,
    /// The sentences of the pages being read.
    sentences: Vec<Spoken>,
    batch: u64,
    /// The pages they are of: (document, page), counted from 1.
    pages: Option<(usize, usize)>,
    /// Pages arrived while paused: read when the reader goes on.
    waiting: bool,
}

thread_local! {
    static LISTENING: RefCell<Listening> = RefCell::new(Listening::default());
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

fn settings(app: &App) -> SpeechSettings {
    let rate = RATES[app.global::<Aloud>().get_rate().clamp(0, RATES.len() as i32 - 1) as usize];
    SpeechSettings { rate, ..SpeechSettings::default() }
}

/// Starts reading the pages on screen, finding a voice first.
fn start(app: &App) {
    let aloud = app.global::<Aloud>();
    aloud.set_on(true);
    aloud.set_playing(true);
    let pages = with_state(|s| s.location.map(|l| (l.0, l.2))).flatten();
    let has_speaker = LISTENING.with(|l| {
        let mut l = l.borrow_mut();
        l.pages = pages;
        l.waiting = false;
        if l.speaker.is_none() && !l.starting {
            l.starting = true;
            return Some(false);
        }
        l.speaker.is_some().then_some(true)
    });
    match has_speaker {
        Some(true) => read_pages(app),
        Some(false) => find_voice(app),
        // Still finding one: it reads once found.
        None => {}
    }
}

/// The system's voices, on a thread: speech-dispatcher may need starting.
fn find_voice(app: &App) {
    let weak = app.as_weak();
    let settings = settings(app);
    std::thread::spawn(move || {
        let found = speech::system_backend().map(|backend| {
            let events = weak.clone();
            let speaker = Speaker::new(backend, move |event| {
                let _ = events.upgrade_in_event_loop(move |app| heard(&app, event));
            });
            speaker.set_settings(settings);
            speaker
        });
        let _ = weak.upgrade_in_event_loop(move |app| {
            LISTENING.with(|l| l.borrow_mut().starting = false);
            match found {
                Ok(speaker) => {
                    LISTENING.with(|l| l.borrow_mut().speaker = Some(speaker));
                    if app.global::<Aloud>().get_on() {
                        read_pages(&app);
                    }
                }
                Err(e) => {
                    log::warn!("no voice to read aloud: {e}");
                    stop(&app);
                    let text = if spanish() {
                        "No hay voces para leer en voz alta. Instalá una en el sistema (en Linux, speech-dispatcher con espeak-ng)."
                    } else {
                        "There is no voice to read aloud with. Install one in your system (on Linux, speech-dispatcher with espeak-ng)."
                    };
                    crate::notify(&app, text.into());
                }
            }
        });
    });
}

/// Asks the pages for their sentences, and reads them.
fn read_pages(app: &App) {
    let (reply, answer) = channel();
    with_state(|s| s.pages.send(PageCommand::Sentences { reply }));
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let sentences = answer.recv().unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |app| speak(&app, sentences));
    });
}

fn speak(app: &App, sentences: Vec<Spoken>) {
    let aloud = app.global::<Aloud>();
    if !aloud.get_on() {
        return;
    }
    if sentences.is_empty() {
        // A page of pictures, or blank: on to the next.
        app.invoke_turn_page(1);
        return;
    }
    let sample: String = sentences.iter().take(6).map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    let lang = speech::detect_language(&sample);
    LISTENING.with(|l| {
        let mut l = l.borrow_mut();
        l.batch += 1;
        let batch = l.batch;
        let utterances = sentences
            .iter()
            .enumerate()
            .map(|(i, s)| Utterance::new(batch * BATCH + i as u64, s.text.clone(), lang.as_deref()))
            .collect();
        l.sentences = sentences;
        if let Some(speaker) = &l.speaker {
            if aloud.get_playing() {
                speaker.speak(utterances);
            } else {
                speaker.stop();
                l.waiting = true;
            }
        }
    });
}

/// What the voice says it is doing.
fn heard(app: &App, event: SpeechEvent) {
    let aloud = app.global::<Aloud>();
    if !aloud.get_on() {
        return;
    }
    let ours = |id: u64| LISTENING.with(|l| l.borrow().batch == id / BATCH).then_some((id % BATCH) as usize);
    match event {
        SpeechEvent::Started(id) => {
            let Some(at) = ours(id) else { return };
            let spoken = LISTENING.with(|l| l.borrow().sentences.get(at).cloned());
            if let Some(s) = spoken {
                marks::speaking(Some(Mark {
                    id: MARK_ID,
                    document: s.document,
                    start: s.start,
                    end: s.end,
                    color: COLOR,
                    underline: false,
                }));
            }
        }
        SpeechEvent::Finished(id) => {
            let Some(at) = ours(id) else { return };
            let last = LISTENING.with(|l| at + 1 >= l.borrow().sentences.len());
            if last {
                marks::speaking(None);
                app.invoke_turn_page(1);
            }
        }
        SpeechEvent::Error { id: None, message } => {
            log::warn!("reading aloud: {message}");
            stop(app);
            let text = if spanish() { "La voz dejó de funcionar." } else { "The voice stopped working." };
            crate::notify(app, text.into());
        }
        SpeechEvent::Error { id: Some(id), message } => log::warn!("sentence {id}: {message}"),
        SpeechEvent::Word { .. } | SpeechEvent::Idle => {}
    }
}

/// Pauses, or goes on.
fn toggle(app: &App) {
    let aloud = app.global::<Aloud>();
    let playing = !aloud.get_playing();
    aloud.set_playing(playing);
    let read = LISTENING.with(|l| {
        let mut l = l.borrow_mut();
        let Some(speaker) = &l.speaker else { return false };
        if !playing {
            speaker.pause();
            false
        } else if l.waiting {
            l.waiting = false;
            true
        } else {
            speaker.resume();
            false
        }
    });
    if read {
        read_pages(app);
    }
}

/// Stops reading aloud.
pub fn stop(app: &App) {
    let aloud = app.global::<Aloud>();
    aloud.set_on(false);
    aloud.set_playing(false);
    LISTENING.with(|l| {
        let mut l = l.borrow_mut();
        if let Some(speaker) = &l.speaker {
            speaker.stop();
        }
        l.batch += 1;
        l.sentences.clear();
        l.pages = None;
        l.waiting = false;
    });
    marks::speaking(None);
}

/// New pages on screen: read from them, if reading aloud. The same pages
/// painted again (with the mark moved) are not new.
pub fn page_shown(app: &App, location: (usize, usize, usize, usize)) {
    if !app.global::<Aloud>().get_on() {
        return;
    }
    let here = (location.0, location.2);
    let new = LISTENING.with(|l| {
        let mut l = l.borrow_mut();
        let new = l.pages != Some(here);
        l.pages = Some(here);
        new && l.speaker.is_some()
    });
    if new {
        read_pages(app);
    }
}

pub fn connect(app: &App) {
    let aloud = app.global::<Aloud>();
    let weak = app.as_weak();
    aloud.on_start(move || {
        if let Some(app) = weak.upgrade() {
            start(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_toggle(move || {
        if let Some(app) = weak.upgrade() {
            toggle(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_stop(move || {
        if let Some(app) = weak.upgrade() {
            stop(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_rate_changed(move || {
        if let Some(app) = weak.upgrade() {
            let settings = settings(&app);
            LISTENING.with(|l| {
                if let Some(speaker) = &l.borrow().speaker {
                    speaker.set_settings(settings);
                }
            });
            crate::prefs::save(&app);
        }
    });
}
