//! Reading aloud: the sentences that start on the pages on screen, one at
//! a time, the one being read marked on the page; after the last, the page
//! turns and the next ones are read. Turning pages by hand while it reads
//! goes on from the new page.
//!
//! A book with a narration of its own (EPUB 3 media overlays) offers it
//! beside the voice: see `narration`, which this hands the controls to
//! while the book's narration reads.
//!
//! The voice comes from one of three places, as the reader chooses in
//! Settings: the device's own voices (speech-dispatcher on Linux, the
//! Windows voices, Android's TextToSpeech), which is the default and sends
//! nothing anywhere; Piper, a voice that runs on the computer; or an
//! online speech service with the reader's own key, which is sent the
//! sentences being read, a few ahead, and only while reading aloud is on.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;

use colophon_audio::Speaker;
use colophon_audio::speech::{
    self, CloudVoice, PcmSpeaker, Piper, SpeechBackend, SpeechEvent, SpeechSettings, Utterance, Voice,
};
use colophon_epub::cfi::Cfi;
use colophon_spike_ui::pages::{Mark, Spoken};
use colophon_spike_ui::worker::PageCommand;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::ui::{Aloud, App, Marking};
use crate::{marks, secrets, with_state};

/// The id of the mark on the sentence being read, apart from the reader's
/// own highlights.
pub const MARK_ID: u64 = u64::MAX;

/// The paces the reader chooses from: 0.8×, 1×, 1.25×, 1.5×, 2×.
const RATES: [f32; 5] = [0.8, 1.0, 1.25, 1.5, 2.0];

/// The pitches: lower, the voice's own, higher.
const PITCHES: [f32; 3] = [0.85, 1.0, 1.18];

/// The online service's key, in the system's safe.
const ONLINE_KEY: &str = "speech-online";
/// What an empty field means for the online service: OpenAI's.
const ONLINE_URL: &str = "https://api.openai.com/v1";
const ONLINE_MODEL: &str = "gpt-4o-mini-tts";
const ONLINE_VOICE: &str = "alloy";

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
    /// The device voice chosen, by its id; none: by the book's language.
    voice: Option<String>,
    /// The ids of the device's voices as Settings lists them, after
    /// "automatic"; asked for once.
    voices: Vec<String>,
    voices_asked: bool,
    /// The Piper voice: its .onnx file.
    piper: Option<PathBuf>,
    /// Read from here (a CFI on the pages on screen): sentences before it
    /// are left out.
    from: Option<String>,
}

thread_local! {
    static LISTENING: RefCell<Listening> = RefCell::new(Listening::default());
}

fn spanish() -> bool {
    with_state(|s| s.lang.is_spanish()) == Some(true)
}

fn tr(english: &str, spanish_text: &str) -> String {
    if spanish() { spanish_text } else { english }.to_string()
}

/// The pace chosen: 0.8 to 2.
pub fn rate(app: &App) -> f32 {
    RATES[app.global::<Aloud>().get_rate().clamp(0, RATES.len() as i32 - 1) as usize]
}

fn settings(app: &App) -> SpeechSettings {
    let aloud = app.global::<Aloud>();
    let rate = rate(app);
    let pitch = PITCHES[aloud.get_pitch().clamp(0, PITCHES.len() as i32 - 1) as usize];
    let voice = if aloud.get_engine() == 0 { LISTENING.with(|l| l.borrow().voice.clone()) } else { None };
    SpeechSettings { rate, pitch, voice, ..SpeechSettings::default() }
}

/// Where the voice comes from, as the reader chose.
enum Choice {
    Device,
    Piper(PathBuf),
    Online(CloudVoice),
}

/// Piper runs as a program of its own: not on Android.
const PIPER_POSSIBLE: bool = cfg!(not(target_os = "android"));

/// What the settings say to read with, or why it cannot.
fn choice(app: &App) -> Result<Choice, String> {
    let aloud = app.global::<Aloud>();
    match aloud.get_engine() {
        1 if PIPER_POSSIBLE => {
            LISTENING.with(|l| l.borrow().piper.clone()).map(Choice::Piper).ok_or_else(|| {
                tr(
                    "Choose a Piper voice in Settings, under Reading.",
                    "Elegí una voz de Piper en Ajustes, en Lectura.",
                )
            })
        }
        2 => {
            let url = filled(&aloud.get_cloud_url(), ONLINE_URL);
            let key = secrets::load(ONLINE_KEY).unwrap_or_default();
            if key.is_empty() && !local(&url) {
                return Err(tr(
                    "The online voice needs your key: add it in Settings, under Reading.",
                    "La voz en línea necesita tu clave: agregala en Ajustes, en Lectura.",
                ));
            }
            let model = filled(&aloud.get_cloud_model(), ONLINE_MODEL);
            let voice = filled(&aloud.get_cloud_voice(), ONLINE_VOICE);
            Ok(Choice::Online(CloudVoice::new(url, key, model, voice)))
        }
        _ => Ok(Choice::Device),
    }
}

fn filled(text: &str, otherwise: &str) -> String {
    let text = text.trim();
    if text.is_empty() { otherwise } else { text }.to_string()
}

/// A service on this computer needs no key.
fn local(url: &str) -> bool {
    let rest = url.split("://").nth(1).unwrap_or(url);
    ["localhost", "127.", "[::1]"].iter().any(|host| rest.starts_with(host))
}

/// The `piper` program: on the PATH, or beside the voice (in its folder,
/// the one above, or a `piper` folder there), as Piper's downloads come.
fn piper_program(model: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "piper.exe" } else { "piper" };
    Piper::find().or_else(|| {
        let folder = model.parent()?;
        [Some(folder), folder.parent()]
            .into_iter()
            .flatten()
            .flat_map(|dir| [dir.join(name), dir.join("piper").join(name)])
            .find(|path| path.is_file())
    })
}

/// The speech engine for `choice`; on a thread, as some take a moment.
fn backend(choice: Choice) -> Result<Box<dyn SpeechBackend>, String> {
    match choice {
        Choice::Device => speech::system_backend().map_err(|e| {
            log::warn!("no voice to read aloud: {e}");
            tr(
                "There is no voice to read aloud with. Install one in your system (on Linux, speech-dispatcher with espeak-ng).",
                "No hay voces para leer en voz alta. Instalá una en el sistema (en Linux, speech-dispatcher con espeak-ng).",
            )
        }),
        Choice::Piper(model) => {
            let program = piper_program(&model).ok_or_else(piper_missing)?;
            let piper = Piper::with_program(program, model).map_err(|e| e.to_string())?;
            Ok(Box::new(PcmSpeaker::new(Box::new(piper))))
        }
        Choice::Online(voice) => Ok(Box::new(PcmSpeaker::new(Box::new(voice)))),
    }
}

fn piper_missing() -> String {
    tr(
        "Piper isn't installed: put the piper program on the PATH, or beside the voice file.",
        "Piper no está instalado: poné el programa piper en el PATH, o junto al archivo de la voz.",
    )
}

/// Reading aloud asked for: with a book that has its own narration, the
/// reader chooses it or the voice; else the voice reads.
fn start(app: &App) {
    let aloud = app.global::<Aloud>();
    if crate::narration::available() {
        aloud.set_voice_label(voice_label(app).into());
        aloud.set_choosing(!aloud.get_choosing());
        return;
    }
    start_voice(app);
}

/// The voice from Settings, by name, for the choice.
fn voice_label(app: &App) -> String {
    match app.global::<Aloud>().get_engine() {
        1 if PIPER_POSSIBLE => {
            let name = LISTENING.with(|l| {
                l.borrow()
                    .piper
                    .as_ref()
                    .and_then(|m| m.file_stem())
                    .map(|s| s.to_string_lossy().into_owned())
            });
            match name {
                Some(name) => format!("Piper · {name}"),
                None => "Piper".into(),
            }
        }
        2 => tr("The online voice", "La voz en línea"),
        _ => tr("The device's voice", "La voz del dispositivo"),
    }
}

/// Starts reading the pages on screen, finding a voice first.
fn start_voice(app: &App) {
    // One voice at a time: an audiobook playing waits, and so do the
    // book's narration and its sounds.
    crate::listening::pause();
    crate::media::stop();
    crate::narration::stop(app);
    let aloud = app.global::<Aloud>();
    aloud.set_choosing(false);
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

/// The chosen voice, on a thread: speech-dispatcher may need starting.
fn find_voice(app: &App) {
    let choice = match choice(app) {
        Ok(choice) => choice,
        Err(message) => {
            LISTENING.with(|l| l.borrow_mut().starting = false);
            stop(app);
            crate::notify(app, message);
            return;
        }
    };
    let weak = app.as_weak();
    let settings = settings(app);
    std::thread::spawn(move || {
        let found = backend(choice).map(|backend| {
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
                Err(message) => {
                    stop(&app);
                    crate::notify(&app, message);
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
    // Read from a sentence on: the ones before it go.
    let from = LISTENING.with(|l| l.borrow_mut().from.take());
    let sentences = match from {
        Some(from) => after(sentences, &from),
        None => sentences,
    };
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
        // A voice that makes its audio (Piper, online) failing on a sentence
        // fails on the next too: a missing key, a model that will not load.
        SpeechEvent::Error { id: Some(id), message } if aloud.get_engine() != 0 && ours(id).is_some() => {
            log::warn!("sentence {id}: {message}");
            stop(app);
            let text = if spanish() {
                format!("La voz no pudo leer: {message}")
            } else {
                format!("The voice could not read: {message}")
            };
            crate::notify(app, text);
        }
        SpeechEvent::Error { id: Some(id), message } => log::warn!("sentence {id}: {message}"),
        SpeechEvent::Word { .. } | SpeechEvent::Idle => {}
    }
}

/// The sentences that end after `from` (a CFI in their document): the one
/// it is in, and those after.
fn after(sentences: Vec<Spoken>, from: &str) -> Vec<Spoken> {
    let Ok(from) = from.parse::<Cfi>() else { return sentences };
    let ends_after = |s: &Spoken| {
        s.end
            .parse::<Cfi>()
            .map_or(true, |end| end.path.cmp_position(&from.path) == std::cmp::Ordering::Greater)
    };
    match sentences.iter().position(ends_after) {
        Some(first) => sentences[first..].to_vec(),
        None => sentences,
    }
}

/// "Read aloud from here", on a selection: with the book's narration, from
/// the clip there; with the voice, from the sentence.
fn from_selection(app: &App) {
    let Some(selected) = marks::selection() else { return };
    app.global::<Marking>().invoke_clear();
    let aloud = app.global::<Aloud>();
    let narrate = if aloud.get_on() { aloud.get_narrating() } else { crate::narration::available() };
    if narrate {
        let point = selected.rects.first().map(|r| (r[0] + 0.004, r[1] + r[3] / 2.0));
        crate::narration::start(app, point);
        return;
    }
    LISTENING.with(|l| l.borrow_mut().from = Some(selected.start.clone()));
    if aloud.get_on() && LISTENING.with(|l| l.borrow().speaker.is_some()) {
        aloud.set_playing(true);
        read_pages(app);
    } else {
        start_voice(app);
    }
}

/// Pauses, or goes on.
fn toggle(app: &App) {
    let aloud = app.global::<Aloud>();
    if aloud.get_narrating() {
        crate::narration::toggle(app);
        return;
    }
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
    crate::narration::stop(app);
    let aloud = app.global::<Aloud>();
    aloud.set_choosing(false);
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
    crate::media::page_shown(app);
    let aloud = app.global::<Aloud>();
    if aloud.get_narrating() {
        crate::narration::page_shown(app, location);
        return;
    }
    if !aloud.get_on() {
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
    aloud.on_speak(move || {
        if let Some(app) = weak.upgrade() {
            start_voice(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_narrate(move || {
        if let Some(app) = weak.upgrade() {
            crate::narration::start(&app, None);
        }
    });
    let weak = app.as_weak();
    aloud.on_previous(move || {
        if let Some(app) = weak.upgrade() {
            crate::narration::skip(&app, false);
        }
    });
    let weak = app.as_weak();
    aloud.on_next(move || {
        if let Some(app) = weak.upgrade() {
            crate::narration::skip(&app, true);
        }
    });
    let weak = app.as_weak();
    aloud.on_from_selection(move || {
        if let Some(app) = weak.upgrade() {
            from_selection(&app);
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
    aloud.set_piper_possible(PIPER_POSSIBLE);
    if LISTENING.with(|l| l.borrow().voice.is_none()) {
        let names = vec![SharedString::from(tr("Automatic", "Automática"))];
        let details = vec![SharedString::from(tr("By the book's language", "Según el idioma del libro"))];
        aloud.set_voice_names(ModelRc::new(VecModel::from(names)));
        aloud.set_voice_details(ModelRc::new(VecModel::from(details)));
    }
    let weak = app.as_weak();
    aloud.on_voice_changed(move || {
        if let Some(app) = weak.upgrade() {
            voice_changed(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_engine_changed(move || {
        if let Some(app) = weak.upgrade() {
            renew(&app);
            load_voices(&app);
            crate::prefs::save(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_load_voices(move || {
        if let Some(app) = weak.upgrade() {
            load_voices(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_choose_piper(move || {
        if let Some(app) = weak.upgrade() {
            choose_piper(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_save_cloud(move || {
        if let Some(app) = weak.upgrade() {
            let aloud = app.global::<Aloud>();
            let key = aloud.get_cloud_key().trim().to_string();
            if !key.is_empty() {
                secrets::save(ONLINE_KEY, &key);
                aloud.set_cloud_key(SharedString::new());
            }
            aloud.set_cloud_has_key(secrets::load(ONLINE_KEY).is_some());
            if aloud.get_engine() == 2 {
                renew(&app);
            }
            crate::prefs::save(&app);
        }
    });
    let weak = app.as_weak();
    aloud.on_forget_cloud_key(move || {
        if let Some(app) = weak.upgrade() {
            secrets::forget(ONLINE_KEY);
            let aloud = app.global::<Aloud>();
            aloud.set_cloud_has_key(false);
            if aloud.get_engine() == 2 {
                renew(&app);
            }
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
            crate::narration::set_rate(&app);
            crate::prefs::save(&app);
        }
    });
}

/// Pitch or voice changed: the speaker takes them from the next sentence.
fn voice_changed(app: &App) {
    let index = app.global::<Aloud>().get_voice();
    LISTENING.with(|l| {
        let mut l = l.borrow_mut();
        l.voice = usize::try_from(index - 1).ok().and_then(|i| l.voices.get(i).cloned());
    });
    let settings = settings(app);
    LISTENING.with(|l| {
        if let Some(speaker) = &l.borrow().speaker {
            speaker.set_settings(settings);
        }
    });
    crate::prefs::save(app);
}

/// Another engine, or its setup changed: the voice is found again, and
/// reading goes on with it if it was reading.
fn renew(app: &App) {
    let old = LISTENING.with(|l| {
        let mut l = l.borrow_mut();
        l.batch += 1;
        l.speaker.take()
    });
    if let Some(old) = old {
        old.stop();
        // Its thread may be waiting on a voice: let it end on its own.
        std::thread::spawn(move || drop(old));
    }
    let aloud = app.global::<Aloud>();
    if aloud.get_on() && !aloud.get_narrating() {
        marks::speaking(None);
        start_voice(app);
    }
}

/// Lists the device's voices for Settings, once; and how the key is kept.
fn load_voices(app: &App) {
    let aloud = app.global::<Aloud>();
    aloud.set_kept_where(secrets::where_kept(spanish()).into());
    aloud.set_cloud_has_key(secrets::load(ONLINE_KEY).is_some());
    show_piper(app);
    if aloud.get_engine() != 0
        || LISTENING.with(|l| std::mem::replace(&mut l.borrow_mut().voices_asked, true))
    {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let voices = speech::system_backend().and_then(|mut backend| backend.voices());
        let _ = weak.upgrade_in_event_loop(move |app| match voices {
            Ok(voices) => show_voices(&app, voices),
            Err(e) => {
                log::warn!("no voices to list: {e}");
                LISTENING.with(|l| l.borrow_mut().voices_asked = false);
            }
        });
    });
}

/// The voices in the order Settings shows them: the app's language first,
/// then by language and name. espeak-ng's variants of a voice ("English
/// (Caribbean)+Boris"), dozens for each language, are left out.
fn ordered(mut voices: Vec<Voice>, first: &str) -> Vec<Voice> {
    voices.retain(|v| !v.name.contains('+'));
    let primary = |v: &Voice| v.language.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    voices.sort_by(|a, b| {
        (primary(a) != first, a.language.to_ascii_lowercase(), a.name.to_lowercase()).cmp(&(
            primary(b) != first,
            b.language.to_ascii_lowercase(),
            b.name.to_lowercase(),
        ))
    });
    voices.dedup_by(|a, b| a.id == b.id);
    voices
}

fn show_voices(app: &App, voices: Vec<Voice>) {
    let first = if spanish() { "es" } else { "en" };
    let voices = ordered(voices, first);
    let mut names = vec![SharedString::from(tr("Automatic", "Automática"))];
    let mut details = vec![SharedString::from(tr("By the book's language", "Según el idioma del libro"))];
    for voice in &voices {
        names.push(voice.name.as_str().into());
        let online = if voice.local { String::new() } else { tr(" · online", " · en línea") };
        details.push(format!("{}{online}", voice.language).into());
    }
    let chosen = LISTENING.with(|l| {
        let mut l = l.borrow_mut();
        l.voices = voices.iter().map(|v| v.id.clone()).collect();
        l.voice.as_ref().and_then(|id| l.voices.iter().position(|v| v == id))
    });
    let aloud = app.global::<Aloud>();
    aloud.set_voice_names(ModelRc::new(VecModel::from(names)));
    aloud.set_voice_details(ModelRc::new(VecModel::from(details)));
    aloud.set_voice(chosen.map_or(0, |i| i as i32 + 1));
}

/// The Piper voice in Settings: its name, and what keeps it from speaking.
fn show_piper(app: &App) {
    let model = LISTENING.with(|l| l.borrow().piper.clone());
    let aloud = app.global::<Aloud>();
    let name = model.as_ref().and_then(|m| m.file_stem()).map(|s| s.to_string_lossy().into_owned());
    aloud.set_piper_voice(name.unwrap_or_default().into());
    let problem = match &model {
        Some(model) if !model.is_file() => tr("The voice file is gone.", "El archivo de la voz ya no está."),
        Some(model) if piper_program(model).is_none() => piper_missing(),
        _ => String::new(),
    };
    aloud.set_piper_problem(problem.into());
}

#[cfg(not(target_os = "android"))]
fn choose_piper(app: &App) {
    let weak = app.as_weak();
    let title = tr("Choose a Piper voice", "Elegí una voz de Piper");
    std::thread::spawn(move || {
        let picked = rfd::FileDialog::new().set_title(title).add_filter("Piper", &["onnx"]).pick_file();
        let Some(model) = picked else { return };
        let _ = weak.upgrade_in_event_loop(move |app| {
            LISTENING.with(|l| l.borrow_mut().piper = Some(model));
            show_piper(&app);
            if app.global::<Aloud>().get_engine() == 1 {
                renew(&app);
            }
            crate::prefs::save(&app);
        });
    });
}

#[cfg(target_os = "android")]
fn choose_piper(_app: &App) {}

/// The device voice kept in the settings file.
pub fn voice_id() -> String {
    LISTENING.with(|l| l.borrow().voice.clone()).unwrap_or_default()
}

/// The device voice from the settings file: shown by its id until the
/// voices are listed.
pub fn set_voice_id(app: &App, id: &str) {
    let id = id.trim();
    if id.is_empty() {
        return;
    }
    LISTENING.with(|l| l.borrow_mut().voice = Some(id.to_string()));
    let aloud = app.global::<Aloud>();
    let names = vec![SharedString::from(tr("Automatic", "Automática")), id.into()];
    let details =
        vec![SharedString::from(tr("By the book's language", "Según el idioma del libro")), "".into()];
    aloud.set_voice_names(ModelRc::new(VecModel::from(names)));
    aloud.set_voice_details(ModelRc::new(VecModel::from(details)));
    aloud.set_voice(1);
}

pub fn piper_model() -> String {
    LISTENING
        .with(|l| l.borrow().piper.as_ref().map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

pub fn set_piper_model(path: &str) {
    let path = path.trim();
    if !path.is_empty() {
        LISTENING.with(|l| l.borrow_mut().piper = Some(PathBuf::from(path)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(id: &str, language: &str) -> Voice {
        Voice { id: id.into(), name: id.into(), language: language.into(), local: true }
    }

    #[test]
    fn the_apps_language_comes_first() {
        let voices = vec![
            voice("b", "fr-FR"),
            voice("c", "es-ES"),
            voice("a", "en-US"),
            voice("a+Boris", "en-US"),
            voice("d", "es-MX"),
        ];
        let ids: Vec<String> = ordered(voices, "es").into_iter().map(|v| v.id).collect();
        assert_eq!(ids, ["c", "d", "a", "b"]);
    }

    #[test]
    fn local_services_need_no_key() {
        assert!(local("http://localhost:8880/v1"));
        assert!(local("http://127.0.0.1:5000/v1"));
        assert!(!local("https://api.openai.com/v1"));
        assert_eq!(filled("  ", ONLINE_URL), ONLINE_URL);
        assert_eq!(filled(" https://x/v1 ", ONLINE_URL), "https://x/v1");
    }
}
