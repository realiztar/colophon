//! Audio for Colophon, in parts that work alone:
//!
//! - [`audiobook`]: opens M4B/M4A, MP3, Ogg (Vorbis, Opus), FLAC and WAV
//!   files, or a folder of numbered files, and reads their title, author,
//!   narrator, cover, duration and chapters without decoding the audio.
//! - [`player`]: plays an audiobook on a thread of its own: play, pause, seek
//!   to a time or a chapter, speed 0.5–3 without changing the pitch, volume,
//!   and a sleep timer that fades out.
//! - [`narration`]: plays a book's own narration (EPUB 3 Media Overlays),
//!   clip by clip, telling which clip is heard so the app can highlight its
//!   text; and any audio file held in memory.
//! - [`speech`]: reads text aloud, sentence by sentence, with the system's
//!   voices (speech-dispatcher on Linux, Windows' own voices, Android's
//!   TextToSpeech through a backend the app installs), Piper, or an
//!   OpenAI-compatible service with the reader's own key, reporting what is
//!   being read so the app can highlight it.
//!
//! Sound goes out through an [`output::AudioOutput`]: cpal's by default
//! (feature `cpal`), or one the app gives.

pub mod audiobook;
mod decode;
mod dsp;
mod engine;
pub mod narration;
pub mod output;
pub mod player;
pub mod speech;

pub use audiobook::{Audiobook, Chapter, Position};
pub use narration::{Narration, NarrationClip, NarrationEvent};
pub use player::{Player, PlayerEvent, SleepTimer};
pub use speech::{Speaker, SpeechEvent, Utterance, Voice};
