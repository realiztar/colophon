//! Reading aloud with the system's voices, reporting what is being read.
//!
//! The app splits the text into [`Utterance`]s (sentences: see
//! [`sentences`]) and gives them to a [`Speaker`], which speaks them in
//! order through a [`SpeechBackend`] and reports [`SpeechEvent`]s: an
//! utterance started, a word (where the engine tells), an utterance
//! finished, an error. Pause and resume work with every backend: those that
//! cannot pause stop, and go on from the last word reported.
//!
//! Backends:
//! - Linux: `SpeechDispatcher`, speech-dispatcher through its socket.
//! - Windows: `WindowsVoices`, the system's (OneCore) voices through
//!   `Windows.Media.SpeechSynthesis`, played by a [`PcmSpeaker`].
//! - Android: TextToSpeech, through Java; the app installs it with
//!   [`install_system_backend`] (Colophon's is in its Android bridge).
//! - [`Piper`], a local neural voice, when installed; and a cloud voice
//!   ([`CloudVoice`], feature `cloud`) with the reader's own key. Both make
//!   audio that a [`PcmSpeaker`] plays.
//!
//! [`system_backend`] picks the system's one.

mod pcm;
mod piper;
mod text;

#[cfg(feature = "cloud")]
mod cloud;
#[cfg(unix)]
mod ssip;
#[cfg(windows)]
mod windows;

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(feature = "cloud")]
pub use cloud::{CloudFormat, CloudVoice, synthesize_cloud};
pub use pcm::{PcmSpeaker, Synthesis, SynthesisRequest, Synthesizer, WordTime, estimate_words};
pub use piper::Piper;
#[cfg(unix)]
pub use ssip::{Address, SpeechDispatcher};
pub use text::{detect_language, detect_language_among, sentences, utf16_range_to_utf8, words};
#[cfg(windows)]
pub use windows::WindowsVoices;

/// Something to say: a sentence, usually.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Utterance {
    /// The app's own number for it, reported back in the events.
    pub id: u64,
    pub text: String,
    /// BCP 47 language ("es", "en-GB"), to choose the voice.
    pub lang: Option<String>,
}

impl Utterance {
    pub fn new(id: u64, text: impl Into<String>, lang: Option<&str>) -> Utterance {
        Utterance { id, text: text.into(), lang: lang.map(str::to_string) }
    }
}

/// A voice the backend offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    /// What [`SpeechSettings::voice`] takes.
    pub id: String,
    pub name: String,
    /// BCP 47; empty for a voice that speaks any language (cloud voices).
    pub language: String,
    /// Whether it works offline.
    pub local: bool,
}

/// How to speak.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeechSettings {
    /// 0.5 to 3; 1 is the voice's normal rate.
    pub rate: f32,
    /// 0.5 to 2; 1 is the voice's own pitch.
    pub pitch: f32,
    /// 0 to 1.
    pub volume: f32,
    /// A voice id; `None` chooses by each utterance's language. A voice for
    /// another language than an utterance's gives way to one for its own.
    pub voice: Option<String>,
}

impl Default for SpeechSettings {
    fn default() -> Self {
        SpeechSettings { rate: 1.0, pitch: 1.0, volume: 1.0, voice: None }
    }
}

/// What a [`Speaker`] reports, from its own thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeechEvent {
    Started(u64),
    /// The word being spoken: a byte range in the utterance's text. Exact
    /// with speech-dispatcher, Windows and Android; estimated from the
    /// audio's length with Piper and cloud voices.
    Word {
        id: u64,
        range: Range<usize>,
    },
    Finished(u64),
    /// An utterance could not be spoken (`id`), or the backend failed.
    Error {
        id: Option<u64>,
        message: String,
    },
    /// Everything given has been spoken.
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpeechError {
    /// No such engine here: not installed, not running, not this system.
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Failed(String),
}

/// What a backend reports about an utterance it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendEvent {
    Started,
    /// A byte range in the text the backend was given.
    Word(Range<usize>),
    Finished,
    Error(String),
}

/// Where a backend sends its events, from any thread.
#[derive(Clone)]
pub struct EventSink(Arc<dyn Fn(u64, BackendEvent) + Send + Sync>);

impl std::fmt::Debug for EventSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EventSink")
    }
}

impl EventSink {
    pub fn new(f: impl Fn(u64, BackendEvent) + Send + Sync + 'static) -> EventSink {
        EventSink(Arc::new(f))
    }

    pub fn send(&self, id: u64, event: BackendEvent) {
        (self.0)(id, event);
    }
}

/// One utterance for a backend.
#[derive(Debug, Clone, Copy)]
pub struct SpeakRequest<'a> {
    /// The number to report its events under.
    pub id: u64,
    pub text: &'a str,
    pub lang: Option<&'a str>,
    /// A voice id from [`SpeechBackend::voices`], or `None` for the
    /// language's default.
    pub voice: Option<&'a str>,
    pub rate: f32,
    pub pitch: f32,
    pub volume: f32,
}

/// A speech engine. A [`Speaker`] calls it from its own thread only.
pub trait SpeechBackend: Send {
    fn voices(&mut self) -> Result<Vec<Voice>, SpeechError>;
    /// Queues an utterance after those given before; reports its events to
    /// `events`, in order: started, words, finished (or an error).
    fn speak(&mut self, request: &SpeakRequest<'_>, events: &EventSink) -> Result<(), SpeechError>;
    /// Stops and forgets everything queued; no more events for it.
    fn stop(&mut self);
    /// Pauses where it is, if the engine can; false if it cannot (then the
    /// speaker stops it and later speaks again from the last word).
    fn pause(&mut self) -> bool {
        false
    }
    fn resume(&mut self) -> bool {
        false
    }
    /// The settings changed: an engine that can apply them at once does.
    fn settings_changed(&mut self, _settings: &SpeechSettings) {}
    /// How many utterances to give it ahead (2 lets the next be prepared
    /// while one plays).
    fn queue_depth(&self) -> usize {
        1
    }
}

type BackendFactory = Box<dyn Fn() -> Result<Box<dyn SpeechBackend>, SpeechError> + Send + Sync>;

static SYSTEM_BACKEND: Mutex<Option<BackendFactory>> = Mutex::new(None);

/// Makes [`system_backend`] use `factory`: how the app brings in a backend
/// this crate cannot reach by itself (Android's TextToSpeech, which needs
/// the app's Java helper).
pub fn install_system_backend(
    factory: impl Fn() -> Result<Box<dyn SpeechBackend>, SpeechError> + Send + Sync + 'static,
) {
    *SYSTEM_BACKEND.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(factory));
}

/// The system's speech: the installed one (see [`install_system_backend`]),
/// else speech-dispatcher on Linux (started if need be, as its own clients
/// do) or the Windows voices.
pub fn system_backend() -> Result<Box<dyn SpeechBackend>, SpeechError> {
    if let Some(factory) = SYSTEM_BACKEND.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
        return factory();
    }
    #[cfg(windows)]
    return Ok(Box::new(PcmSpeaker::new(Box::new(WindowsVoices::new()?))));
    #[cfg(all(unix, not(target_os = "android")))]
    return SpeechDispatcher::connect_or_spawn().map(|s| Box::new(s) as Box<dyn SpeechBackend>);
    #[allow(unreachable_code)]
    Err(SpeechError::Unavailable("no system speech here: install a backend".into()))
}

/// The best voice for `lang` (BCP 47): the same tag, else the same
/// language, preferring the language's own country ("es-ES" for "es",
/// "en-US" for "en") and voices that work offline.
pub fn default_voice<'a>(voices: &'a [Voice], lang: &str) -> Option<&'a Voice> {
    let wanted = normalize(lang);
    let primary = text::primary(lang);
    if primary.is_empty() {
        return None;
    }
    let home = if primary == "en" { "en-us".to_string() } else { format!("{primary}-{primary}") };
    voices
        .iter()
        .filter_map(|voice| {
            let tag = normalize(&voice.language);
            let score = if tag == wanted {
                8
            } else if text::primary(&tag) == primary {
                if tag == home || tag.starts_with(&format!("{home}-")) { 6 } else { 4 }
            } else if tag.is_empty() {
                1
            } else {
                return None;
            };
            Some((score + 2 * i32::from(voice.local), voice))
        })
        // The first of the best.
        .fold(None::<(i32, &Voice)>, |best, (score, voice)| match best {
            Some((s, _)) if s >= score => best,
            _ => Some((score, voice)),
        })
        .map(|(_, voice)| voice)
}

fn normalize(tag: &str) -> String {
    tag.trim().replace('_', "-").to_ascii_lowercase()
}

enum Message {
    Speak(Vec<Utterance>, bool),
    Pause,
    Resume,
    Stop,
    Settings(SpeechSettings),
    Voices(Sender<Vec<Voice>>),
    Backend(u64, BackendEvent),
    Quit,
}

/// Reads utterances aloud, in order, on a thread of its own. Commands come
/// from any thread; events go to the callback, on the speaker's thread.
/// Dropping it stops the speech.
pub struct Speaker {
    messages: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Speaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Speaker").finish_non_exhaustive()
    }
}

impl Speaker {
    pub fn new(backend: Box<dyn SpeechBackend>, on_event: impl Fn(SpeechEvent) + Send + 'static) -> Speaker {
        let (messages, receiver) = mpsc::channel();
        let from_backend = messages.clone();
        let sink = EventSink::new(move |id, event| {
            let _ = from_backend.send(Message::Backend(id, event));
        });
        let thread = std::thread::Builder::new()
            .name("colophon-speech".into())
            .spawn(move || Controller::new(backend, Box::new(on_event), sink).run(receiver))
            .map_err(|e| log::error!("no thread for speech: {e}"))
            .ok();
        Speaker { messages, thread }
    }

    fn send(&self, message: Message) {
        let _ = self.messages.send(message);
    }

    /// Speaks these utterances, instead of anything still to be spoken.
    pub fn speak(&self, utterances: Vec<Utterance>) {
        self.send(Message::Speak(utterances, true));
    }

    /// Speaks these after those already given.
    pub fn enqueue(&self, utterances: Vec<Utterance>) {
        self.send(Message::Speak(utterances, false));
    }

    pub fn pause(&self) {
        self.send(Message::Pause);
    }

    pub fn resume(&self) {
        self.send(Message::Resume);
    }

    /// Stops and forgets what was to be spoken.
    pub fn stop(&self) {
        self.send(Message::Stop);
    }

    /// From the next utterance on (at once where the engine can).
    pub fn set_settings(&self, settings: SpeechSettings) {
        self.send(Message::Settings(settings));
    }

    /// The backend's voices (waits for them, a few seconds at most).
    pub fn voices(&self) -> Vec<Voice> {
        let (send, receive) = mpsc::channel();
        self.send(Message::Voices(send));
        receive.recv_timeout(Duration::from_secs(10)).unwrap_or_default()
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.send(Message::Quit);
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

/// An utterance waiting, maybe to go on from `offset` after a pause.
struct Waiting {
    utterance: Utterance,
    offset: usize,
    started: bool,
}

/// An utterance the backend has.
struct Given {
    id: u64,
    utterance: Utterance,
    offset: usize,
    started: bool,
    last_word: Option<usize>,
}

struct Controller {
    backend: Box<dyn SpeechBackend>,
    on_event: Box<dyn Fn(SpeechEvent) + Send>,
    sink: EventSink,
    waiting: VecDeque<Waiting>,
    given: VecDeque<Given>,
    next_id: u64,
    settings: SpeechSettings,
    paused: bool,
    paused_natively: bool,
    voices: Option<Vec<Voice>>,
}

impl Controller {
    fn new(
        backend: Box<dyn SpeechBackend>,
        on_event: Box<dyn Fn(SpeechEvent) + Send>,
        sink: EventSink,
    ) -> Self {
        Controller {
            backend,
            on_event,
            sink,
            waiting: VecDeque::new(),
            given: VecDeque::new(),
            next_id: 1,
            settings: SpeechSettings::default(),
            paused: false,
            paused_natively: false,
            voices: None,
        }
    }

    fn run(mut self, messages: Receiver<Message>) {
        for message in messages {
            match message {
                Message::Speak(utterances, replace) => {
                    if replace {
                        self.stop();
                    }
                    let waiting = utterances.into_iter().map(|utterance| Waiting {
                        utterance,
                        offset: 0,
                        started: false,
                    });
                    self.waiting.extend(waiting);
                    self.pump();
                }
                Message::Pause => self.pause(),
                Message::Resume => self.resume(),
                Message::Stop => self.stop(),
                Message::Settings(settings) => {
                    self.backend.settings_changed(&settings);
                    self.settings = settings;
                }
                Message::Voices(reply) => {
                    let voices = self.backend.voices().unwrap_or_else(|e| {
                        log::info!("no voices: {e}");
                        Vec::new()
                    });
                    self.voices = Some(voices.clone());
                    let _ = reply.send(voices);
                }
                Message::Backend(id, event) => self.backend_event(id, event),
                Message::Quit => break,
            }
        }
        self.backend.stop();
    }

    fn emit(&self, event: SpeechEvent) {
        (self.on_event)(event);
    }

    fn stop(&mut self) {
        if !self.given.is_empty() || self.paused_natively {
            self.backend.stop();
        }
        self.given.clear();
        self.waiting.clear();
        self.paused = false;
        self.paused_natively = false;
    }

    fn pause(&mut self) {
        if self.paused {
            return;
        }
        self.paused = true;
        if self.backend.pause() {
            self.paused_natively = true;
            return;
        }
        // Stop, and keep what was given to speak it again: the current one
        // from its last word.
        self.backend.stop();
        for (i, given) in std::mem::take(&mut self.given).into_iter().enumerate().rev() {
            let offset = if i == 0 { given.last_word.unwrap_or(given.offset) } else { given.offset };
            self.waiting.push_front(Waiting { utterance: given.utterance, offset, started: given.started });
        }
    }

    fn resume(&mut self) {
        if !self.paused {
            return;
        }
        self.paused = false;
        if self.paused_natively {
            self.paused_natively = false;
            self.backend.resume();
        }
        self.pump();
    }

    fn voices(&mut self) -> &[Voice] {
        if self.voices.is_none() {
            self.voices = Some(self.backend.voices().unwrap_or_default());
        }
        self.voices.as_deref().unwrap_or_default()
    }

    /// The voice for an utterance in `lang`.
    fn choose_voice(&mut self, lang: Option<&str>) -> Option<String> {
        let chosen = self.settings.voice.clone();
        let Some(lang) = lang.filter(|l| !text::primary(l).is_empty()) else { return chosen };
        let voices = self.voices();
        if let Some(id) = chosen {
            let fits = match voices.iter().find(|v| v.id == id) {
                Some(voice) => {
                    voice.language.is_empty() || text::primary(&voice.language) == text::primary(lang)
                }
                // Not listed: trust the app.
                None => true,
            };
            if fits {
                return Some(id);
            }
        }
        default_voice(voices, lang).map(|v| v.id.clone())
    }

    /// Gives the backend what it can take.
    fn pump(&mut self) {
        self.pump_after(false);
    }

    /// [`pump`](Self::pump), after an utterance ended (`ended`): reports
    /// `Idle` when nothing is left.
    fn pump_after(&mut self, mut ended: bool) {
        while !self.paused && self.given.len() < self.backend.queue_depth().max(1) {
            let Some(waiting) = self.waiting.pop_front() else { break };
            let Waiting { utterance, offset, started } = waiting;
            let offset = floor_boundary(&utterance.text, offset);
            let text = &utterance.text[offset..];
            if text.trim().is_empty() {
                if !started {
                    self.emit(SpeechEvent::Started(utterance.id));
                }
                self.emit(SpeechEvent::Finished(utterance.id));
                ended = true;
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            let voice = self.choose_voice(utterance.lang.as_deref());
            let request = SpeakRequest {
                id,
                text,
                lang: utterance.lang.as_deref(),
                voice: voice.as_deref(),
                rate: self.settings.rate.clamp(0.5, 3.0),
                pitch: self.settings.pitch.clamp(0.5, 2.0),
                volume: self.settings.volume.clamp(0.0, 1.0),
            };
            match self.backend.speak(&request, &self.sink) {
                Ok(()) => self.given.push_back(Given { id, utterance, offset, started, last_word: None }),
                Err(e) => {
                    self.emit(SpeechEvent::Error { id: Some(utterance.id), message: e.to_string() });
                    ended = true;
                }
            }
        }
        if ended && self.given.is_empty() && self.waiting.is_empty() {
            self.emit(SpeechEvent::Idle);
        }
    }

    fn backend_event(&mut self, id: u64, event: BackendEvent) {
        let Some(at) = self.given.iter().position(|g| g.id == id) else { return };
        match event {
            BackendEvent::Started => {
                let given = &mut self.given[at];
                if !given.started {
                    given.started = true;
                    let app_id = given.utterance.id;
                    self.emit(SpeechEvent::Started(app_id));
                }
            }
            BackendEvent::Word(range) => {
                let given = &mut self.given[at];
                let text = &given.utterance.text;
                let (start, end) = (range.start + given.offset, range.end + given.offset);
                if start <= end
                    && end <= text.len()
                    && text.is_char_boundary(start)
                    && text.is_char_boundary(end)
                {
                    given.last_word = Some(start);
                    let app_id = given.utterance.id;
                    if !given.started {
                        given.started = true;
                        self.emit(SpeechEvent::Started(app_id));
                    }
                    self.emit(SpeechEvent::Word { id: app_id, range: start..end });
                }
            }
            BackendEvent::Finished | BackendEvent::Error(_) => {
                // Those before it are done too (an engine that skipped them).
                for earlier in self.given.drain(..at).collect::<Vec<_>>() {
                    self.emit(SpeechEvent::Finished(earlier.utterance.id));
                }
                let Some(given) = self.given.pop_front() else { return };
                match event {
                    BackendEvent::Error(message) => {
                        self.emit(SpeechEvent::Error { id: Some(given.utterance.id), message });
                    }
                    _ => {
                        if !given.started {
                            self.emit(SpeechEvent::Started(given.utterance.id));
                        }
                        self.emit(SpeechEvent::Finished(given.utterance.id));
                    }
                }
                self.pump_after(true);
            }
        }
    }
}

/// The char boundary at or before `index`.
fn floor_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Instant;

    use super::*;

    /// A backend that speaks when the test says so.
    #[derive(Clone, Default)]
    pub(crate) struct Fake {
        pub log: Arc<Mutex<Vec<String>>>,
        pub sink: Arc<Mutex<Option<EventSink>>>,
        pub can_pause: bool,
        pub depth: usize,
    }

    impl SpeechBackend for Fake {
        fn voices(&mut self) -> Result<Vec<Voice>, SpeechError> {
            Ok(vec![
                Voice { id: "en-1".into(), name: "English".into(), language: "en-US".into(), local: true },
                Voice { id: "es-mx".into(), name: "México".into(), language: "es-MX".into(), local: true },
                Voice { id: "es-es".into(), name: "España".into(), language: "es-ES".into(), local: true },
            ])
        }

        fn speak(&mut self, request: &SpeakRequest<'_>, events: &EventSink) -> Result<(), SpeechError> {
            *self.sink.lock().unwrap() = Some(events.clone());
            self.log.lock().unwrap().push(format!(
                "speak {} {} [{}]",
                request.id,
                request.text,
                request.voice.unwrap_or("-")
            ));
            if request.text.contains("FAIL") {
                return Err(SpeechError::Failed("cannot".into()));
            }
            Ok(())
        }

        fn stop(&mut self) {
            self.log.lock().unwrap().push("stop".into());
        }

        fn pause(&mut self) -> bool {
            if self.can_pause {
                self.log.lock().unwrap().push("pause".into());
            }
            self.can_pause
        }

        fn resume(&mut self) -> bool {
            self.log.lock().unwrap().push("resume".into());
            self.can_pause
        }

        fn queue_depth(&self) -> usize {
            self.depth.max(1)
        }
    }

    impl Fake {
        fn send(&self, id: u64, event: BackendEvent) {
            let sink = self.sink.lock().unwrap().clone().unwrap();
            sink.send(id, event);
        }
    }

    fn speaker(fake: &Fake) -> (Speaker, Arc<Mutex<Vec<SpeechEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let speaker = Speaker::new(Box::new(fake.clone()), move |e| sink.lock().unwrap().push(e));
        (speaker, events)
    }

    fn settle<T: Clone>(what: &Mutex<Vec<T>>, len: usize) -> Vec<T> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && what.lock().unwrap().len() < len {
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_millis(20));
        what.lock().unwrap().clone()
    }

    #[test]
    fn speaks_in_order_and_reports() {
        let fake = Fake { depth: 2, ..Fake::default() };
        let (speaker, events) = speaker(&fake);
        speaker.speak(vec![
            Utterance::new(10, "Hola, mundo.", Some("es")),
            Utterance::new(11, "Hello.", Some("en")),
            Utterance::new(12, "Adiós.", None),
        ]);
        // Two given ahead; the Spanish one with Spain's voice.
        assert_eq!(settle(&fake.log, 2), ["speak 1 Hola, mundo. [es-es]", "speak 2 Hello. [en-1]"]);
        fake.send(1, BackendEvent::Started);
        fake.send(1, BackendEvent::Word(6..11));
        fake.send(1, BackendEvent::Finished);
        assert_eq!(settle(&fake.log, 3)[2], "speak 3 Adiós. [-]");
        fake.send(2, BackendEvent::Finished);
        fake.send(3, BackendEvent::Error("broken".into()));
        let got = settle(&events, 7);
        assert_eq!(
            got,
            [
                SpeechEvent::Started(10),
                SpeechEvent::Word { id: 10, range: 6..11 },
                SpeechEvent::Finished(10),
                SpeechEvent::Started(11),
                SpeechEvent::Finished(11),
                SpeechEvent::Error { id: Some(12), message: "broken".into() },
                SpeechEvent::Idle,
            ]
        );
    }

    #[test]
    fn pause_without_engine_support_resumes_from_the_last_word() {
        let fake = Fake::default();
        let (speaker, events) = speaker(&fake);
        speaker
            .speak(vec![Utterance::new(1, "Uno dos tres cuatro.", None), Utterance::new(2, "Cinco.", None)]);
        settle(&fake.log, 1);
        fake.send(1, BackendEvent::Started);
        fake.send(1, BackendEvent::Word(8..12));
        settle(&events, 2);
        speaker.pause();
        // Late events of the stopped utterance are ignored.
        settle(&fake.log, 2);
        fake.send(1, BackendEvent::Finished);
        speaker.resume();
        let log = settle(&fake.log, 3);
        assert_eq!(log, ["speak 1 Uno dos tres cuatro. [-]", "stop", "speak 2 tres cuatro. [-]"]);
        fake.send(2, BackendEvent::Started);
        fake.send(2, BackendEvent::Word(5..11));
        fake.send(2, BackendEvent::Finished);
        let got = settle(&events, 4);
        assert_eq!(
            got,
            [
                SpeechEvent::Started(1),
                SpeechEvent::Word { id: 1, range: 8..12 },
                // Not started again; the word in the original text.
                SpeechEvent::Word { id: 1, range: 13..19 },
                SpeechEvent::Finished(1),
            ]
        );
        assert_eq!(&fake.log.lock().unwrap()[3], "speak 3 Cinco. [-]");
    }

    #[test]
    fn native_pause_and_stop() {
        let fake = Fake { can_pause: true, ..Fake::default() };
        let (speaker, _events) = speaker(&fake);
        speaker.speak(vec![Utterance::new(1, "Uno.", None)]);
        speaker.pause();
        speaker.resume();
        speaker.stop();
        speaker.speak(vec![Utterance::new(2, "FAIL", None)]);
        let log = settle(&fake.log, 6);
        assert_eq!(log, ["speak 1 Uno. [-]", "pause", "resume", "stop", "speak 2 FAIL [-]"]);
    }

    #[test]
    fn a_chosen_voice_gives_way_to_the_language() {
        let fake = Fake { depth: 3, ..Fake::default() };
        let (speaker, _events) = speaker(&fake);
        speaker.set_settings(SpeechSettings { voice: Some("es-mx".into()), ..SpeechSettings::default() });
        speaker.speak(vec![
            Utterance::new(1, "Hola.", Some("es")),
            Utterance::new(2, "Hi.", Some("en-GB")),
            Utterance::new(3, "Sin idioma.", None),
        ]);
        let log = settle(&fake.log, 3);
        assert_eq!(log, ["speak 1 Hola. [es-mx]", "speak 2 Hi. [en-1]", "speak 3 Sin idioma. [es-mx]"]);
        assert_eq!(speaker.voices().len(), 3);
    }

    #[test]
    fn default_voices() {
        let voice = |id: &str, language: &str, local: bool| Voice {
            id: id.into(),
            name: id.into(),
            language: language.into(),
            local,
        };
        let voices = [
            voice("mx", "es-MX", true),
            voice("es-net", "es-ES", false),
            voice("es", "es_ES", true),
            voice("cloud", "", false),
            voice("gb", "en-GB", true),
            voice("us", "en-US", true),
        ];
        assert_eq!(default_voice(&voices, "es").unwrap().id, "es");
        assert_eq!(default_voice(&voices, "es-MX").unwrap().id, "mx");
        assert_eq!(default_voice(&voices, "en").unwrap().id, "us");
        assert_eq!(default_voice(&voices, "en-gb").unwrap().id, "gb");
        assert_eq!(default_voice(&voices, "fr").unwrap().id, "cloud");
        assert_eq!(default_voice(&voices[..3], "fr"), None);
        assert_eq!(default_voice(&voices, ""), None);
    }
}
