//! Speech engines that make audio (Piper, cloud voices, Windows' voices): a
//! [`Synthesizer`] turns an utterance into samples, and a [`PcmSpeaker`]
//! plays them through the player's engine, so speed, pause and volume work
//! as for audiobooks, and reports starts, words and ends as they are heard.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use super::text::words;
use super::{BackendEvent, EventSink, SpeakRequest, SpeechBackend, SpeechError, SpeechSettings, Voice};
use crate::dsp::Resampler;
use crate::dsp::stretch::Stretcher;
use crate::engine::{Command, Engine, Event, Mark, Next, Source, SourceBlock};
use crate::output::{AudioOutput, default_output};

/// Frames per block handed to the engine.
const BLOCK: usize = 4096;

/// One utterance to synthesize.
#[derive(Debug, Clone, Copy)]
pub struct SynthesisRequest<'a> {
    pub text: &'a str,
    pub lang: Option<&'a str>,
    pub voice: Option<&'a str>,
    /// 0.5 to 3; only for engines that [apply it](Synthesizer::applies_rate).
    pub rate: f32,
    pub pitch: f32,
}

/// When a word starts in the audio.
#[derive(Debug, Clone, PartialEq)]
pub struct WordTime {
    pub seconds: f64,
    /// Byte range in the request's text.
    pub range: Range<usize>,
}

/// Synthesized speech.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Synthesis {
    /// Interleaved, -1 to 1.
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
    /// Where each word starts, when the engine tells; else estimated.
    pub words: Option<Vec<WordTime>>,
}

/// An engine that turns text into audio. Called from one thread, the
/// speaker's synthesis thread.
pub trait Synthesizer: Send {
    fn voices(&mut self) -> Result<Vec<Voice>, SpeechError>;
    fn synthesize(&mut self, request: &SynthesisRequest<'_>) -> Result<Synthesis, SpeechError>;
    /// Whether it speaks at the requested rate itself; if not, the player
    /// stretches its audio to the rate.
    fn applies_rate(&self) -> bool {
        false
    }
    /// Whether it speaks at the requested pitch itself; if not, the
    /// speaker shifts its audio to the pitch.
    fn applies_pitch(&self) -> bool {
        false
    }
}

/// Where the words of `text` probably start in its audio: spread over the
/// part above silence by their length, with pauses at punctuation.
pub fn estimate_words(text: &str, samples: &[f32], sample_rate: u32, channels: u16) -> Vec<WordTime> {
    let channels = usize::from(channels.max(1));
    let frames = samples.len() / channels;
    if frames == 0 || sample_rate == 0 {
        return Vec::new();
    }
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let threshold = (peak * 0.05).max(0.003);
    let loud = |frame: &[f32]| frame.iter().any(|s| s.abs() > threshold);
    let first = samples.chunks_exact(channels).position(loud).unwrap_or(0);
    let last = samples.chunks_exact(channels).rposition(loud).map_or(frames, |i| i + 1);
    let (start, end) =
        (first as f64 / f64::from(sample_rate), last.max(first) as f64 / f64::from(sample_rate));
    let ranges = words(text);
    let weights: Vec<f64> = ranges
        .iter()
        .enumerate()
        .map(|(i, range)| {
            let gap_end = ranges.get(i + 1).map_or(text.len(), |next| next.start);
            let gap = &text[range.end..gap_end];
            let pause = if gap.contains(['.', '!', '?', ';', ':', '…']) {
                4.0
            } else if gap.contains([',', '—', '(', ')']) {
                2.0
            } else {
                1.0
            };
            text[range.clone()].chars().count() as f64 + pause
        })
        .collect();
    let total: f64 = weights.iter().sum();
    let mut at = start;
    ranges
        .into_iter()
        .zip(weights)
        .map(|(range, weight)| {
            let word = WordTime { seconds: at, range };
            at += (end - start) * weight / total.max(1.0);
            word
        })
        .collect()
}

/// A synthesized utterance waiting to play, or one that failed.
struct Clip {
    id: u64,
    samples: Vec<f32>,
    rate: u32,
    channels: u16,
    words: Vec<WordTime>,
    error: Option<String>,
}

#[derive(Default)]
struct Clips {
    queue: VecDeque<Clip>,
    /// The clip playing and its next frame.
    current: Option<(Clip, usize)>,
    /// Where the current clip (or the next) starts on the timeline.
    timeline: f64,
}

/// The engine's source: the clips one after another.
struct ClipSource(Arc<Mutex<Clips>>);

impl Source for ClipSource {
    fn next(&mut self) -> Result<Next, String> {
        let mut clips = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let start = clips.timeline;
        let (mut clip, at) = match clips.current.take() {
            Some(current) => current,
            None => {
                let Some(clip) = clips.queue.pop_front() else { return Ok(Next::Pending) };
                if let Some(error) = clip.error {
                    let marks = vec![(start, Mark::Failed(clip.id, error))];
                    return Ok(Next::Block(SourceBlock { start, marks, ..SourceBlock::default() }));
                }
                (clip, 0)
            }
        };
        let (rate, channels) = (clip.rate.max(1), clip.channels.max(1));
        let frames = clip.samples.len() / usize::from(channels);
        let n = BLOCK.min(frames.saturating_sub(at));
        let mut marks = Vec::new();
        if at == 0 {
            marks.push((start, Mark::Start(clip.id)));
            for word in std::mem::take(&mut clip.words) {
                marks.push((start + word.seconds.max(0.0), Mark::Word(clip.id, word.range)));
            }
        }
        let c = usize::from(channels);
        let samples = clip.samples[at * c..(at + n) * c].to_vec();
        let block_start = start + at as f64 / f64::from(rate);
        if at + n >= frames {
            let end = start + frames as f64 / f64::from(rate);
            marks.push((end, Mark::End(clip.id)));
            clips.timeline = end;
        } else {
            clips.current = Some((clip, at + n));
        }
        Ok(Next::Block(SourceBlock { samples, rate, channels, start: block_start, marks }))
    }

    fn seek(&mut self, _seconds: f64) -> Result<f64, String> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner).timeline)
    }
}

impl Clips {
    /// Drops everything; what comes next starts after all that was read.
    fn clear(&mut self) {
        if let Some((clip, _)) = self.current.take() {
            let frames = clip.samples.len() / usize::from(clip.channels.max(1));
            self.timeline += frames as f64 / f64::from(clip.rate.max(1));
        }
        self.queue.clear();
    }
}

struct Job {
    generation: u64,
    id: u64,
    text: String,
    lang: Option<String>,
    voice: Option<String>,
    rate: f32,
    pitch: f32,
}

enum Work {
    Job(Job),
    Voices(Sender<Result<Vec<Voice>, SpeechError>>),
}

/// What the speaker's parts share.
struct Shared {
    clips: Arc<Mutex<Clips>>,
    sink: Mutex<Option<EventSink>>,
    /// Utterances given and not yet ended, in order.
    outstanding: Mutex<VecDeque<u64>>,
    generation: AtomicU64,
}

impl Shared {
    fn sink(&self) -> Option<EventSink> {
        self.sink.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn outstanding(&self) -> MutexGuard<'_, VecDeque<u64>> {
        self.outstanding.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn clips(&self) -> MutexGuard<'_, Clips> {
        self.clips.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An utterance ended: no longer outstanding.
    fn ended(&self, id: u64) {
        self.outstanding().retain(|o| *o != id);
    }
}

/// A [`SpeechBackend`] for engines that make audio: synthesizes on a thread
/// of its own (the next utterance while one plays) and plays through the
/// player's engine.
pub struct PcmSpeaker {
    engine: Engine,
    shared: Arc<Shared>,
    work: Sender<Work>,
    worker: Option<JoinHandle<()>>,
    applies_rate: bool,
}

impl std::fmt::Debug for PcmSpeaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcmSpeaker").field("applies_rate", &self.applies_rate).finish_non_exhaustive()
    }
}

impl PcmSpeaker {
    /// Plays `synthesizer`'s audio on the default sound device.
    pub fn new(synthesizer: Box<dyn Synthesizer>) -> PcmSpeaker {
        PcmSpeaker::with_output(synthesizer, default_output())
    }

    pub fn with_output(synthesizer: Box<dyn Synthesizer>, output: Box<dyn AudioOutput>) -> PcmSpeaker {
        let shared = Arc::new(Shared {
            clips: Arc::default(),
            sink: Mutex::new(None),
            outstanding: Mutex::default(),
            generation: AtomicU64::new(0),
        });
        let events = Arc::clone(&shared);
        let engine = Engine::new(
            "colophon-speech-audio",
            output,
            Box::new(move |event| on_engine_event(&events, event)),
        );
        engine.send(Command::Load {
            source: Box::new(ClipSource(Arc::clone(&shared.clips))),
            start: 0.0,
            chapters: Vec::new(),
            duration: 0.0,
        });
        let applies_rate = synthesizer.applies_rate();
        let (work, jobs) = mpsc::channel();
        let worker_shared = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("colophon-synthesis".into())
            .spawn(move || synthesize_loop(synthesizer, &worker_shared, jobs))
            .map_err(|e| log::error!("no thread for synthesis: {e}"))
            .ok();
        PcmSpeaker { engine, shared, work, worker, applies_rate }
    }
}

fn on_engine_event(shared: &Shared, event: Event) {
    let Some(sink) = shared.sink() else { return };
    match event {
        Event::Mark(Mark::Start(id)) => sink.send(id, BackendEvent::Started),
        Event::Mark(Mark::Word(id, range)) => sink.send(id, BackendEvent::Word(range)),
        Event::Mark(Mark::End(id)) => {
            shared.ended(id);
            sink.send(id, BackendEvent::Finished);
        }
        Event::Mark(Mark::Failed(id, message)) => {
            shared.ended(id);
            sink.send(id, BackendEvent::Error(message));
        }
        Event::Error(message) => {
            // The sound device failed: so does everything given.
            shared.generation.fetch_add(1, Ordering::SeqCst);
            shared.clips().clear();
            let ids: Vec<u64> = shared.outstanding().drain(..).collect();
            for id in ids {
                sink.send(id, BackendEvent::Error(message.clone()));
            }
        }
        _ => {}
    }
}

fn synthesize_loop(mut synthesizer: Box<dyn Synthesizer>, shared: &Shared, work: Receiver<Work>) {
    for item in work {
        let job = match item {
            Work::Voices(reply) => {
                let _ = reply.send(synthesizer.voices());
                continue;
            }
            Work::Job(job) => job,
        };
        if job.generation != shared.generation.load(Ordering::SeqCst) {
            continue;
        }
        let request = SynthesisRequest {
            text: &job.text,
            lang: job.lang.as_deref(),
            voice: job.voice.as_deref(),
            rate: job.rate,
            pitch: job.pitch,
        };
        let clip = match synthesizer.synthesize(&request) {
            Ok(synthesis) => {
                let words = synthesis.words.unwrap_or_else(|| {
                    estimate_words(&job.text, &synthesis.samples, synthesis.sample_rate, synthesis.channels)
                });
                let samples = if synthesizer.applies_pitch() {
                    synthesis.samples
                } else {
                    shift_pitch(synthesis.samples, synthesis.sample_rate, synthesis.channels, job.pitch)
                };
                Clip {
                    id: job.id,
                    samples,
                    rate: synthesis.sample_rate,
                    channels: synthesis.channels,
                    words,
                    error: None,
                }
            }
            Err(e) => Clip {
                id: job.id,
                samples: Vec::new(),
                rate: 0,
                channels: 0,
                words: Vec::new(),
                error: Some(e.to_string()),
            },
        };
        let mut clips = shared.clips();
        // Not if the speech was stopped meanwhile.
        if job.generation == shared.generation.load(Ordering::SeqCst) {
            clips.queue.push_back(clip);
        }
    }
}

/// `samples` a `pitch` higher (2 an octave up, 0.5 one down) and as long
/// as before: stretched to `pitch` times their length, then played back
/// that much faster.
pub(crate) fn shift_pitch(samples: Vec<f32>, rate: u32, channels: u16, pitch: f32) -> Vec<f32> {
    let pitch = pitch.clamp(0.5, 2.0);
    if (pitch - 1.0).abs() < 0.01 || samples.is_empty() || rate == 0 {
        return samples;
    }
    let channels = usize::from(channels.max(1));
    let mut stretcher = Stretcher::new(rate, channels);
    stretcher.set_speed(1.0 / f64::from(pitch));
    stretcher.push(&samples);
    let mut longer = Vec::with_capacity((samples.len() as f32 * pitch) as usize + 1024);
    stretcher.pull(&mut longer);
    stretcher.finish(&mut longer);
    let from = (f64::from(rate) * f64::from(pitch)).round() as u32;
    let mut resampler = Resampler::new(from, rate, channels);
    let mut out = Vec::with_capacity(samples.len() + 1024);
    resampler.process(&longer, &mut out);
    // The last frames the resampler holds back, with silence after them.
    resampler.process(&vec![0.0; 4 * channels], &mut out);
    out.truncate(samples.len().div_ceil(channels) * channels);
    out
}

impl SpeechBackend for PcmSpeaker {
    fn voices(&mut self) -> Result<Vec<Voice>, SpeechError> {
        let (send, receive) = mpsc::channel();
        let _ = self.work.send(Work::Voices(send));
        receive
            .recv_timeout(Duration::from_secs(15))
            .map_err(|_| SpeechError::Unavailable("the voices did not come".into()))?
    }

    fn speak(&mut self, request: &SpeakRequest<'_>, events: &EventSink) -> Result<(), SpeechError> {
        *self.shared.sink.lock().unwrap_or_else(PoisonError::into_inner) = Some(events.clone());
        self.shared.outstanding().push_back(request.id);
        let job = Job {
            generation: self.shared.generation.load(Ordering::SeqCst),
            id: request.id,
            text: request.text.to_string(),
            lang: request.lang.map(str::to_string),
            voice: request.voice.map(str::to_string),
            rate: request.rate,
            pitch: request.pitch,
        };
        self.work.send(Work::Job(job)).map_err(|_| SpeechError::Failed("synthesis stopped".into()))?;
        self.engine.send(Command::Speed(if self.applies_rate { 1.0 } else { f64::from(request.rate) }));
        self.engine.send(Command::Volume(request.volume));
        // Nothing if it plays already; again after a device error.
        self.engine.send(Command::Play);
        Ok(())
    }

    fn stop(&mut self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.shared.clips().clear();
        self.shared.outstanding().clear();
        self.engine.send(Command::Pause);
        self.engine.send(Command::Flush);
    }

    fn pause(&mut self) -> bool {
        self.engine.send(Command::Pause);
        true
    }

    fn resume(&mut self) -> bool {
        self.engine.send(Command::Play);
        true
    }

    fn settings_changed(&mut self, settings: &SpeechSettings) {
        if !self.applies_rate {
            self.engine.send(Command::Speed(f64::from(settings.rate.clamp(0.5, 3.0))));
        }
        self.engine.send(Command::Volume(settings.volume.clamp(0.0, 1.0)));
    }

    fn queue_depth(&self) -> usize {
        2
    }
}

impl Drop for PcmSpeaker {
    fn drop(&mut self) {
        // Ends the synthesis thread once its job is done.
        let (work, _) = mpsc::channel();
        drop(std::mem::replace(&mut self.work, work));
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// Rising zero crossings a second, in the middle half of `samples`.
    fn frequency(samples: &[f32], rate: u32) -> f32 {
        let middle = &samples[samples.len() / 4..samples.len() * 3 / 4];
        let rising = middle.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        rising as f32 * rate as f32 / middle.len() as f32
    }

    #[test]
    fn a_higher_pitch_keeps_the_length() {
        let rate = 22_050;
        let tone: Vec<f32> = (0..rate)
            .map(|i| (2.0 * std::f32::consts::PI * 220.0 * i as f32 / rate as f32).sin() * 0.5)
            .collect();
        let higher = shift_pitch(tone.clone(), rate, 1, 1.5);
        assert_eq!(higher.len(), tone.len());
        let heard = frequency(&higher, rate);
        assert!((heard - 330.0).abs() < 12.0, "heard {heard} Hz");
        let lower = shift_pitch(tone.clone(), rate, 1, 0.8);
        assert_eq!(lower.len(), tone.len());
        let heard = frequency(&lower, rate);
        assert!((heard - 176.0).abs() < 10.0, "heard {heard} Hz");
        assert_eq!(shift_pitch(tone.clone(), rate, 1, 1.0), tone);
    }
    use crate::output::{NullOutput, OutputFormat};
    use crate::speech::{Speaker, SpeechEvent, Utterance};

    /// A "voice" that says each word as 0.1 s of tone.
    struct Beeper {
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl Synthesizer for Beeper {
        fn voices(&mut self) -> Result<Vec<Voice>, SpeechError> {
            Ok(vec![Voice { id: "beep".into(), name: "Beep".into(), language: "".into(), local: true }])
        }

        fn synthesize(&mut self, request: &SynthesisRequest<'_>) -> Result<Synthesis, SpeechError> {
            self.calls.lock().unwrap().push(request.text.to_string());
            if request.text.contains("FAIL") {
                return Err(SpeechError::Failed("no voice for that".into()));
            }
            let n = words(request.text).len();
            let samples = (0..1600 * n).map(|i| (i as f32 * 0.3).sin() * 0.5).collect();
            Ok(Synthesis { samples, sample_rate: 16_000, channels: 1, words: None })
        }
    }

    #[test]
    fn estimates_words_over_the_sound() {
        // 0.25 s of silence, 1 s of sound, 0.25 s of silence.
        let samples: Vec<f32> =
            (0..24_000).map(|i| if (4000..20_000).contains(&i) { 0.5 } else { 0.0 }).collect();
        let text = "Uno, dos tres.";
        let times = estimate_words(text, &samples, 16_000, 1);
        assert_eq!(times.iter().map(|w| &text[w.range.clone()]).collect::<Vec<_>>(), ["Uno", "dos", "tres"]);
        assert!((times[0].seconds - 0.25).abs() < 1e-6);
        // "Uno," weighs 3 + 2, "dos " 3 + 1, "tres." 4 + 4: 17 in all.
        assert!((times[1].seconds - (0.25 + 5.0 / 17.0)).abs() < 1e-6, "{}", times[1].seconds);
        assert!((times[2].seconds - (0.25 + 9.0 / 17.0)).abs() < 1e-6);
        assert!(estimate_words("", &samples, 16_000, 1).is_empty());
    }

    #[test]
    fn plays_utterances_with_their_words() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let output = NullOutput::with_pace(OutputFormat { sample_rate: 16_000, channels: 1 }, 8.0);
        let backend =
            PcmSpeaker::with_output(Box::new(Beeper { calls: Arc::clone(&calls) }), Box::new(output));
        let (send, events) = mpsc::channel();
        let speaker = Speaker::new(Box::new(backend), move |e| {
            let _ = send.send(e);
        });
        speaker.set_settings(SpeechSettings { rate: 1.5, ..SpeechSettings::default() });
        speaker.speak(vec![
            Utterance::new(7, "Una frase corta.", None),
            Utterance::new(8, "FAIL here", None),
            Utterance::new(9, "Y otra más.", None),
        ]);
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut got = Vec::new();
        while Instant::now() < deadline {
            if let Ok(event) = events.recv_timeout(Duration::from_millis(50)) {
                let idle = event == SpeechEvent::Idle;
                got.push(event);
                if idle {
                    break;
                }
            }
        }
        let text = "Una frase corta.";
        let expected_words: Vec<SpeechEvent> =
            words(text).into_iter().map(|range| SpeechEvent::Word { id: 7, range }).collect();
        assert_eq!(got[0], SpeechEvent::Started(7));
        assert_eq!(got[1..4], expected_words[..]);
        assert_eq!(got[4], SpeechEvent::Finished(7));
        assert_eq!(got[5], SpeechEvent::Error { id: Some(8), message: "no voice for that".into() });
        assert_eq!(got[6], SpeechEvent::Started(9));
        assert_eq!(got.last(), Some(&SpeechEvent::Idle));
        assert!(got.contains(&SpeechEvent::Finished(9)));
        assert_eq!(calls.lock().unwrap().len(), 3);
    }
}
