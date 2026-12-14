//! Windows' own voices through WinRT's `Windows.Media.SpeechSynthesis`.
//!
//! Chosen over SAPI 5 because it offers the voices Windows installs per
//! language today (the OneCore voices in Settings, Time & language,
//! Speech), not only the few desktop SAPI voices; because it gives each
//! word's position in the text and time in the audio (so the app can
//! highlight words) without SAPI's COM event sinks; and because the
//! `windows` crate wraps it without `unsafe` (it starts the COM apartment
//! it needs by itself). It makes a WAV, which a
//! [`PcmSpeaker`](super::PcmSpeaker) plays, so pause, volume and the
//! player's sound device work as for everything else.

use windows::Media::Core::SpeechCue;
use windows::Media::SpeechSynthesis::{SpeechSynthesisStream, SpeechSynthesizer};
use windows::Storage::Streams::DataReader;
use windows::core::{HSTRING, Interface};

use super::pcm::{Synthesis, SynthesisRequest, Synthesizer, WordTime};
use super::text::utf16_range_to_utf8;
use super::{SpeechError, Voice};

fn failed(e: windows::core::Error) -> SpeechError {
    SpeechError::Failed(format!("Windows speech: {}", e.message()))
}

/// The system's voices.
pub struct WindowsVoices {
    synthesizer: SpeechSynthesizer,
    /// The id of the voice set, if one was.
    voice: Option<String>,
}

impl std::fmt::Debug for WindowsVoices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsVoices").field("voice", &self.voice).finish_non_exhaustive()
    }
}

impl WindowsVoices {
    pub fn new() -> Result<WindowsVoices, SpeechError> {
        let unavailable =
            |e: windows::core::Error| SpeechError::Unavailable(format!("Windows speech: {}", e.message()));
        let synthesizer = SpeechSynthesizer::new().map_err(unavailable)?;
        synthesizer.Options().and_then(|o| o.SetIncludeWordBoundaryMetadata(true)).map_err(unavailable)?;
        Ok(WindowsVoices { synthesizer, voice: None })
    }

    fn set_voice(&mut self, id: Option<&str>) -> Result<(), SpeechError> {
        let id = match id {
            Some(id) => id.to_string(),
            None => SpeechSynthesizer::DefaultVoice().and_then(|v| v.Id()).map_err(failed)?.to_string(),
        };
        if self.voice.as_deref() == Some(id.as_str()) {
            return Ok(());
        }
        let all = SpeechSynthesizer::AllVoices().map_err(failed)?;
        let voice = (&all).into_iter().find(|v| v.Id().is_ok_and(|v| v == id));
        let voice = voice.ok_or_else(|| SpeechError::Failed(format!("no Windows voice {id}")))?;
        self.synthesizer.SetVoice(&voice).map_err(failed)?;
        self.voice = Some(id);
        Ok(())
    }
}

impl Synthesizer for WindowsVoices {
    fn voices(&mut self) -> Result<Vec<Voice>, SpeechError> {
        let all = SpeechSynthesizer::AllVoices().map_err(failed)?;
        let mut voices = Vec::new();
        for voice in &all {
            voices.push(Voice {
                id: voice.Id().map_err(failed)?.to_string(),
                name: voice.DisplayName().map_err(failed)?.to_string(),
                language: voice.Language().map_err(failed)?.to_string(),
                local: true,
            });
        }
        Ok(voices)
    }

    fn synthesize(&mut self, request: &SynthesisRequest<'_>) -> Result<Synthesis, SpeechError> {
        self.set_voice(request.voice)?;
        let options = self.synthesizer.Options().map_err(failed)?;
        options.SetSpeakingRate(f64::from(request.rate.clamp(0.5, 3.0))).map_err(failed)?;
        options.SetAudioPitch(f64::from(request.pitch.clamp(0.0, 2.0))).map_err(failed)?;
        let stream = self
            .synthesizer
            .SynthesizeTextToStreamAsync(&HSTRING::from(request.text))
            .and_then(|operation| operation.join())
            .map_err(failed)?;
        let bytes = read_all(&stream).map_err(failed)?;
        let words = word_times(&stream, request.text);
        let (samples, sample_rate, channels) = crate::decode::decode_all(bytes, Some("wav"))
            .map_err(|e| SpeechError::Failed(format!("Windows speech: {e}")))?;
        Ok(Synthesis { samples, sample_rate, channels, words })
    }

    fn applies_rate(&self) -> bool {
        true
    }

    fn applies_pitch(&self) -> bool {
        true
    }
}

/// The stream's bytes: a WAV file.
fn read_all(stream: &SpeechSynthesisStream) -> windows::core::Result<Vec<u8>> {
    let size = u32::try_from(stream.Size()?).unwrap_or(u32::MAX);
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let loaded = reader.LoadAsync(size)?.join()?;
    let mut bytes = vec![0; loaded as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

/// Where each word starts, from the stream's word boundaries (positions
/// in UTF-16 units, the end included).
fn word_times(stream: &SpeechSynthesisStream, text: &str) -> Option<Vec<WordTime>> {
    let mut words = Vec::new();
    for track in &stream.TimedMetadataTracks().ok()? {
        if track.Id().ok()? != "SpeechWord" {
            continue;
        }
        for cue in &track.Cues().ok()? {
            let Ok(cue) = cue.cast::<SpeechCue>() else { continue };
            let (Ok(start), Ok(end), Ok(time)) = (
                cue.StartPositionInInput().and_then(|v| v.Value()),
                cue.EndPositionInInput().and_then(|v| v.Value()),
                cue.StartTime(),
            ) else {
                continue;
            };
            let (Ok(start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) else { continue };
            if let Some(range) = utf16_range_to_utf8(text, start..end + 1) {
                words.push(WordTime { seconds: time.Duration as f64 / 1e7, range });
            }
        }
    }
    (!words.is_empty()).then_some(words)
}
