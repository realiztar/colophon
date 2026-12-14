//! The audiobook player. It runs on a thread of its own and takes commands
//! from any thread; what happens comes back through the callback given to
//! [`Player::new`], called on the player's thread: hand it to the UI's event
//! loop (with Slint, `invoke_from_event_loop`).
//!
//! Speed goes from 0.5 to 3 without changing the pitch (WSOLA
//! time-stretching). The sleep timer pauses after some minutes of listening
//! or at the end of the chapter, fading out over its last seconds.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::audiobook::{AudioFile, Audiobook, Position};
use crate::decode::Decoder;
use crate::engine::{Command, Engine, Event, Next, Sleep, Source, SourceBlock};
use crate::output::{AudioOutput, default_output};

pub use crate::dsp::fade_gain;

/// How long the sleep timer's fade lasts.
pub const SLEEP_FADE: Duration = Duration::from_secs(crate::engine::SLEEP_FADE as u64);
/// The slowest and fastest speeds.
pub const SPEEDS: std::ops::RangeInclusive<f32> =
    crate::dsp::stretch::MIN_SPEED as f32..=crate::dsp::stretch::MAX_SPEED as f32;

/// When the sleep timer pauses the book.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SleepTimer {
    #[default]
    Off,
    /// After this much listening (paused time does not count).
    After(Duration),
    /// At the end of the chapter playing when it is set (or sought to).
    EndOfChapter,
}

/// Where the book is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub position: Position,
    /// Seconds from the start of the book.
    pub seconds: f64,
    pub duration: f64,
    /// Seconds of listening before the sleep timer pauses, when it is set.
    pub sleep_remaining: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// Playing (true) or paused (false).
    Playing(bool),
    /// Four times a second while playing, and after a load or a seek.
    Progress(Progress),
    /// Another chapter started playing.
    Chapter(usize),
    /// The book played to its end (and paused).
    Ended,
    /// The sleep timer paused the book.
    SleepTimerEnded,
    /// No sound device, a file that cannot be read...
    Error(String),
}

/// What the player and its callback know of the book.
#[derive(Debug, Default)]
struct Shared {
    starts: Vec<f64>,
    duration: f64,
    last: Option<Progress>,
}

/// Plays audiobooks. Dropping it stops the sound and its thread.
pub struct Player {
    engine: Engine,
    shared: Arc<Mutex<Shared>>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").finish_non_exhaustive()
    }
}

impl Player {
    /// A player on the system's default sound device.
    pub fn new(on_event: impl Fn(PlayerEvent) + Send + 'static) -> Player {
        Player::with_output(default_output(), on_event)
    }

    /// A player on `output`.
    pub fn with_output(
        output: Box<dyn AudioOutput>,
        on_event: impl Fn(PlayerEvent) + Send + 'static,
    ) -> Player {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let state = Arc::clone(&shared);
        let engine = Engine::new(
            "colophon-player",
            output,
            Box::new(move |event| {
                let event = match event {
                    Event::Playing(playing) => PlayerEvent::Playing(playing),
                    Event::Position { seconds, chapter, sleep } => {
                        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                        let start = state.starts.get(chapter).copied().unwrap_or(0.0);
                        let progress = Progress {
                            position: Position { chapter, seconds: (seconds - start).max(0.0) },
                            seconds,
                            duration: state.duration,
                            sleep_remaining: sleep,
                        };
                        state.last = Some(progress);
                        PlayerEvent::Progress(progress)
                    }
                    Event::Chapter(chapter) => PlayerEvent::Chapter(chapter),
                    Event::Mark(_) => return,
                    Event::Ended => PlayerEvent::Ended,
                    Event::SleepEnded => PlayerEvent::SleepTimerEnded,
                    Event::Error(e) => PlayerEvent::Error(e),
                };
                on_event(event);
            }),
        );
        Player { engine, shared }
    }

    fn shared(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Loads `book`, paused at `at`. The files are opened as they play.
    pub fn load(&self, book: &Audiobook, at: Position) {
        let starts = book.chapters.iter().map(|c| c.start).collect::<Vec<_>>();
        {
            let mut shared = self.shared();
            shared.starts.clone_from(&starts);
            shared.duration = book.duration;
            shared.last = None;
        }
        let source = BookSource { files: book.files.clone(), index: 0, decoder: None };
        self.engine.send(Command::Load {
            source: Box::new(source),
            start: book.seconds_at(at),
            chapters: starts,
            duration: book.duration,
        });
    }

    /// Stops and forgets the book.
    pub fn unload(&self) {
        self.engine.send(Command::Unload);
    }

    /// Plays from where it is; from the start once it has ended. The sound
    /// device opens on the first play.
    pub fn play(&self) {
        self.engine.send(Command::Play);
    }

    pub fn pause(&self) {
        self.engine.send(Command::Pause);
    }

    /// Goes to `seconds` from the start of the book.
    pub fn seek(&self, seconds: f64) {
        self.engine.send(Command::Seek(seconds));
    }

    /// Goes to a position (a bookmark).
    pub fn seek_to(&self, at: Position) {
        let shared = self.shared();
        let seconds = match shared.starts.get(at.chapter) {
            Some(start) => start + at.seconds.max(0.0),
            None => shared.duration,
        };
        drop(shared);
        self.seek(seconds);
    }

    /// Goes to the start of a chapter.
    pub fn seek_chapter(&self, chapter: usize) {
        self.seek_to(Position { chapter, seconds: 0.0 });
    }

    /// Moves `seconds` forward (or back, when negative).
    pub fn skip(&self, seconds: f64) {
        let at = self.progress().map_or(0.0, |p| p.seconds);
        self.seek(at + seconds);
    }

    /// The start of the next chapter.
    pub fn next_chapter(&self) {
        let chapter = self.progress().map_or(0, |p| p.position.chapter);
        if chapter + 1 < self.shared().starts.len() {
            self.seek_chapter(chapter + 1);
        }
    }

    /// The start of this chapter, or of the previous one in its first
    /// three seconds.
    pub fn previous_chapter(&self) {
        let Some(progress) = self.progress() else { return };
        let chapter = progress.position.chapter;
        let target = if progress.position.seconds < 3.0 { chapter.saturating_sub(1) } else { chapter };
        self.seek_chapter(target);
    }

    /// 0.5 to 3, without changing the pitch.
    pub fn set_speed(&self, speed: f32) {
        self.engine.send(Command::Speed(f64::from(speed)));
    }

    /// 0 to 1.
    pub fn set_volume(&self, volume: f32) {
        self.engine.send(Command::Volume(volume));
    }

    pub fn set_sleep_timer(&self, timer: SleepTimer) {
        self.engine.send(Command::Sleep(match timer {
            SleepTimer::Off => None,
            SleepTimer::After(duration) => Some(Sleep::After(duration.as_secs_f64())),
            SleepTimer::EndOfChapter => Some(Sleep::EndOfChapter),
        }));
    }

    /// The last position reported.
    pub fn progress(&self) -> Option<Progress> {
        self.shared().last
    }
}

/// An audiobook's files, decoded one after another; times are the book's.
struct BookSource {
    files: Vec<AudioFile>,
    index: usize,
    decoder: Option<Decoder>,
}

impl Source for BookSource {
    fn next(&mut self) -> Result<Next, String> {
        loop {
            let Some(file) = self.files.get(self.index) else { return Ok(Next::End) };
            if self.decoder.is_none() {
                match Decoder::open(&file.path) {
                    Ok(decoder) => self.decoder = Some(decoder),
                    Err(e) => {
                        log::warn!("skipped: {e}");
                        self.index += 1;
                        continue;
                    }
                }
            }
            let Some(decoder) = &mut self.decoder else { continue };
            match decoder.next_block() {
                Ok(Some(block)) => {
                    return Ok(Next::Block(SourceBlock {
                        samples: block.samples,
                        rate: block.rate,
                        channels: block.channels,
                        start: file.start + block.start,
                        marks: Vec::new(),
                    }));
                }
                Ok(None) => {}
                Err(e) => log::warn!("{}: {e}", file.path.display()),
            }
            self.decoder = None;
            self.index += 1;
        }
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, String> {
        let index = self.files.partition_point(|f| f.start <= seconds).saturating_sub(1);
        let Some(file) = self.files.get(index) else { return Ok(0.0) };
        if index != self.index || self.decoder.is_none() {
            self.decoder = Some(Decoder::open(&file.path)?);
            self.index = index;
        }
        let offset = (seconds - file.start).clamp(0.0, file.duration.max(0.0));
        if let Some(decoder) = &mut self.decoder {
            decoder.seek(offset)?;
        }
        Ok(file.start + offset)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Instant;

    use super::*;
    use crate::audiobook;
    use crate::decode::tests::wav;
    use crate::output::{NullOutput, OutputFormat};

    fn tone(seconds: f64, rate: u32) -> Vec<i16> {
        (0..(seconds * f64::from(rate)) as usize).map(|n| ((n as f32 * 0.07).sin() * 8000.0) as i16).collect()
    }

    fn collect_until(
        events: &mpsc::Receiver<PlayerEvent>,
        what: impl Fn(&PlayerEvent) -> bool,
    ) -> Vec<PlayerEvent> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            if let Ok(event) = events.recv_timeout(Duration::from_millis(50)) {
                let done = what(&event);
                seen.push(event);
                if done {
                    return seen;
                }
            }
        }
        panic!("timed out; got {seen:?}");
    }

    #[test]
    fn plays_a_folder_book_with_bookmarks_and_speed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("01.wav"), wav(&tone(1.0, 8000), 8000, 1)).unwrap();
        std::fs::write(dir.path().join("02.wav"), wav(&tone(1.5, 11025), 11025, 1)).unwrap();
        let book = audiobook::open(dir.path()).unwrap();
        assert_eq!(book.chapters.len(), 2);
        assert!((book.duration - 2.5).abs() < 1e-3, "{}", book.duration);

        let (send, events) = mpsc::channel();
        let output = NullOutput::with_pace(OutputFormat { sample_rate: 48_000, channels: 2 }, 10.0);
        let player = Player::with_output(Box::new(output), move |e| {
            let _ = send.send(e);
        });
        player.load(&book, Position { chapter: 1, seconds: 0.5 });
        let seen = collect_until(&events, |e| matches!(e, PlayerEvent::Progress(_)));
        let PlayerEvent::Progress(start) = seen.last().unwrap() else { unreachable!() };
        assert_eq!(start.position, Position { chapter: 1, seconds: 0.5 });
        assert!((start.seconds - 1.5).abs() < 1e-6);

        // Back to the first chapter, at double speed, to the end.
        player.seek_chapter(0);
        player.set_speed(2.0);
        player.play();
        let seen = collect_until(&events, |e| *e == PlayerEvent::Ended);
        assert!(seen.contains(&PlayerEvent::Playing(true)));
        assert!(seen.contains(&PlayerEvent::Chapter(1)), "{seen:?}");
        let last = player.progress().unwrap();
        assert!((last.seconds - 2.5).abs() < 0.05, "{last:?}");
        assert_eq!(last.position.chapter, 1);
    }

    #[test]
    fn a_missing_device_is_an_error() {
        struct NoDevice;
        impl AudioOutput for NoDevice {
            fn open(&mut self) -> Result<OutputFormat, String> {
                Err("no sound output device".into())
            }
            fn write(&mut self, _: &[f32]) -> usize {
                0
            }
            fn queued_frames(&self) -> usize {
                0
            }
            fn flush(&mut self) {}
            fn set_paused(&mut self, _: bool) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        std::fs::write(&path, wav(&tone(0.5, 8000), 8000, 1)).unwrap();
        let book = audiobook::open(&path).unwrap();
        let (send, events) = mpsc::channel();
        let player = Player::with_output(Box::new(NoDevice), move |e| {
            let _ = send.send(e);
        });
        player.load(&book, Position::default());
        player.play();
        let seen = collect_until(&events, |e| matches!(e, PlayerEvent::Error(_)));
        assert!(!seen.contains(&PlayerEvent::Playing(true)));
    }
}
