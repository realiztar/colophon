//! A book's own narration (EPUB 3 Media Overlays), and any audio file held
//! in memory: clips, each a stretch of a file from one second to another,
//! played one after another as one timeline, with the same speed (pitch
//! kept), pause and seeking as the audiobook player.
//!
//! Clips that cut one file into many pieces play from one decoder: a clip
//! that starts where the one before ended just goes on, and one elsewhere
//! in the same file seeks in it. A file is opened again only when the
//! clips move to another.
//!
//! The app reads the files ([`prepare`], on a thread of its own: it may
//! have to measure a file), then [`Narration::load`]s them. What is heard
//! comes back through the callback: the clip being heard
//! ([`NarrationEvent::Clip`]), at the moment it is heard.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::decode::{Block, Decoder};
use crate::engine::{Command, Engine, Event, Next, Source, SourceBlock};
use crate::output::{AudioOutput, default_output};

/// A clip to play: `audio` (the app's name for a file, its path in the
/// book) from `begin` to `end` seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct NarrationClip {
    pub audio: String,
    pub begin: f64,
    /// `f64::INFINITY` to the end of the file.
    pub end: f64,
}

/// A clip on the timeline: its file (an index into the files), where it is
/// in the file, and where it starts on the timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placed {
    file: usize,
    begin: f64,
    end: f64,
    start: f64,
}

impl Placed {
    fn length(&self) -> f64 {
        self.end - self.begin
    }
}

/// The clips laid end to end.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timeline {
    clips: Vec<Placed>,
    files: Vec<String>,
    duration: f64,
}

impl Timeline {
    /// Lays out `clips`. `length(audio)` is a file's length in seconds: asked
    /// for once per file, and only for clips that run to the end of theirs.
    /// A clip whose file has no length, or that ends before it begins, takes
    /// no time (it is skipped).
    pub fn new(clips: &[NarrationClip], length: &mut dyn FnMut(&str) -> Option<f64>) -> Timeline {
        let mut files: Vec<String> = Vec::new();
        let mut lengths: Vec<Option<Option<f64>>> = Vec::new();
        let mut placed = Vec::with_capacity(clips.len());
        let mut start = 0.0;
        for clip in clips {
            let file = match files.iter().position(|f| *f == clip.audio) {
                Some(file) => file,
                None => {
                    files.push(clip.audio.clone());
                    lengths.push(None);
                    files.len() - 1
                }
            };
            let begin = clip.begin.max(0.0);
            let end = if clip.end.is_finite() {
                clip.end
            } else {
                let known = *lengths[file].get_or_insert_with(|| length(&clip.audio));
                known.unwrap_or(begin)
            };
            let end = end.max(begin);
            placed.push(Placed { file, begin, end, start });
            start += end - begin;
        }
        Timeline { clips: placed, files, duration: start }
    }

    /// How many clips.
    pub fn len(&self) -> usize {
        self.clips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// The seconds the clips take, end to end.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// Where clip `clip` starts on the timeline.
    pub fn start_of(&self, clip: usize) -> Option<f64> {
        self.clips.get(clip).map(|c| c.start)
    }

    /// The clip heard at `seconds`: the last one starting at or before it
    /// (clips that take no time are passed over). `None` past the end.
    pub fn clip_at(&self, seconds: f64) -> Option<usize> {
        if seconds >= self.duration || self.clips.is_empty() {
            return None;
        }
        Some(self.clips.partition_point(|c| c.start <= seconds + 1e-9).saturating_sub(1))
    }

    /// The files, in the order the clips first name them.
    pub fn files(&self) -> &[String] {
        &self.files
    }
}

/// Clips and the files they play, read and ready to load.
#[derive(Clone)]
pub struct Narrated {
    timeline: Timeline,
    /// The bytes of each file of the timeline.
    files: Vec<Arc<[u8]>>,
}

impl std::fmt::Debug for Narrated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Narrated").field("timeline", &self.timeline).finish_non_exhaustive()
    }
}

impl Narrated {
    pub fn timeline(&self) -> &Timeline {
        &self.timeline
    }
}

/// Reads the files of `clips` with `read` (once each) and lays the clips
/// out; a file's length is measured when a clip runs to its end. Takes a
/// moment with long files: call it off the interface's thread.
pub fn prepare(
    clips: &[NarrationClip],
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Narrated, String> {
    let mut files: Vec<(String, Arc<[u8]>)> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut error = None;
    for clip in clips {
        if files.iter().any(|(name, _)| *name == clip.audio) || failed.contains(&clip.audio) {
            continue;
        }
        match read(&clip.audio) {
            Ok(bytes) => files.push((clip.audio.clone(), Arc::from(bytes))),
            Err(e) => {
                log::warn!("narration {}: {e}", clip.audio);
                failed.push(clip.audio.clone());
                error = Some(e);
            }
        }
    }
    if files.is_empty() {
        return Err(error.unwrap_or_else(|| "no clips".into()));
    }
    let bytes_of = |name: &str| files.iter().find(|(n, _)| n == name).map(|(_, b)| Arc::clone(b));
    let timeline = Timeline::new(clips, &mut |name| {
        let bytes = bytes_of(name)?;
        file_length(bytes, extension(name))
    });
    // A file that could not be read gives no bytes: its clips play silence
    // of no length (skipped), as `Timeline::new` made them when it had no
    // length; those with a fixed end are skipped by the source.
    let files =
        timeline.files.iter().map(|name| bytes_of(name).unwrap_or_else(|| Arc::from(Vec::new()))).collect();
    Ok(Narrated { timeline, files })
}

/// The extension of a file name, to tell its kind.
fn extension(name: &str) -> Option<&str> {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.').map(|(_, e)| e)
}

/// A file's length: as its container states it, else by decoding it all.
fn file_length(bytes: Arc<[u8]>, extension: Option<&str>) -> Option<f64> {
    let mut decoder = Decoder::from_shared(bytes, extension).map_err(|e| log::info!("{e}")).ok()?;
    if let Some(duration) = decoder.duration() {
        return Some(duration);
    }
    let mut end: f64 = 0.0;
    while let Ok(Some(block)) = decoder.next_block() {
        end = end.max(block.start + block.frames() as f64 / f64::from(block.rate));
    }
    (end > 0.0).then_some(end)
}

/// Positions closer than this (seconds) are the same: a clip that starts
/// where the last ended goes on without a seek.
const SAME_PLACE: f64 = 0.005;

/// A file open for decoding, and the second of it the next audio starts at.
struct Open {
    file: usize,
    decoder: Decoder,
    at: f64,
}

/// The clips, decoded in order, on one timeline.
struct ClipSource {
    timeline: Timeline,
    files: Vec<Arc<[u8]>>,
    /// The clip playing, and whether the decoder is placed in it.
    index: usize,
    entered: bool,
    open: Option<Open>,
    /// Audio decoded past the end of the last clip: where the next goes on
    /// from, if it starts there.
    carry: Option<Block>,
    /// Files opened, and seeks inside one (for the tests).
    opened: usize,
    seeks: usize,
    /// Which load this is, and where the callback reads which load is
    /// playing: set when the engine takes this source.
    load: u64,
    current: Arc<AtomicU64>,
}

impl ClipSource {
    fn new(narrated: Narrated, load: u64, current: Arc<AtomicU64>) -> ClipSource {
        ClipSource {
            timeline: narrated.timeline,
            files: narrated.files,
            index: 0,
            entered: false,
            open: None,
            carry: None,
            opened: 0,
            seeks: 0,
            load,
            current,
        }
    }

    /// Readies the decoder to give the audio of `file` from second `at`:
    /// as it is if it is there already, with a seek in the file if it is
    /// open, else opening it.
    fn place(&mut self, file: usize, at: f64) -> Result<(), String> {
        if let Some(open) = &mut self.open
            && open.file == file
        {
            if (open.at - at).abs() <= SAME_PLACE {
                return Ok(());
            }
            self.carry = None;
            self.seeks += 1;
            open.decoder.seek(at)?;
            open.at = at;
            return Ok(());
        }
        self.carry = None;
        self.open = None;
        let bytes = self.files.get(file).cloned().ok_or("no such file")?;
        let name = self.timeline.files.get(file).map(String::as_str).unwrap_or_default();
        let mut decoder = Decoder::from_shared(bytes, extension(name))?;
        self.opened += 1;
        if at > 0.0 {
            decoder.seek(at)?;
        }
        self.open = Some(Open { file, decoder, at });
        Ok(())
    }

    /// The next block of the open file: what was carried over, or newly
    /// decoded. `None` at the end of the file.
    fn decoded(&mut self) -> Result<Option<Block>, String> {
        if let Some(block) = self.carry.take() {
            return Ok(Some(block));
        }
        let Some(open) = &mut self.open else { return Ok(None) };
        open.decoder.next_block()
    }

    fn next_clip(&mut self) {
        self.index += 1;
        self.entered = false;
    }
}

impl Source for ClipSource {
    fn next(&mut self) -> Result<Next, String> {
        loop {
            let Some(clip) = self.timeline.clips.get(self.index).copied() else { return Ok(Next::End) };
            if clip.length() <= 1e-6 {
                self.next_clip();
                continue;
            }
            if !self.entered {
                if let Err(e) = self.place(clip.file, clip.begin) {
                    log::warn!("narration: {e}");
                    self.open = None;
                    self.next_clip();
                    continue;
                }
                self.entered = true;
            }
            let block = match self.decoded() {
                Ok(Some(block)) => block,
                Ok(None) => {
                    // The file ended before the clip.
                    self.open = None;
                    self.next_clip();
                    continue;
                }
                Err(e) => {
                    log::warn!("narration: {e}");
                    self.open = None;
                    self.next_clip();
                    continue;
                }
            };
            let Some(cut) = cut(block, clip.begin, clip.end) else { continue };
            if let Some(open) = &mut self.open {
                open.at = cut.at;
            }
            self.carry = cut.after;
            if cut.ends_clip {
                self.next_clip();
            }
            let Some(inside) = cut.inside else { continue };
            return Ok(Next::Block(SourceBlock {
                start: clip.start + (inside.start - clip.begin),
                samples: inside.samples,
                rate: inside.rate,
                channels: inside.channels,
                marks: Vec::new(),
            }));
        }
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, String> {
        // The engine seeks a source it was just given first: from here on,
        // what it reports is of this load.
        self.current.store(self.load, Ordering::Release);
        let Some(index) = self.timeline.clip_at(seconds.max(0.0)) else {
            self.index = self.timeline.clips.len();
            self.entered = false;
            return Ok(self.timeline.duration);
        };
        let clip = self.timeline.clips[index];
        let offset = (seconds - clip.start).clamp(0.0, clip.length());
        self.index = index;
        self.place(clip.file, clip.begin + offset)?;
        self.entered = true;
        Ok(clip.start + offset)
    }
}

/// A decoded block cut at a clip's ends.
#[derive(Debug, PartialEq)]
struct Cut {
    /// The part inside the clip.
    inside: Option<Block>,
    /// The part after its end, for the next clip.
    after: Option<Block>,
    /// The block reached the clip's end.
    ends_clip: bool,
    /// The second of the file the next audio starts at.
    at: f64,
}

/// Cuts `block` (seconds of its file) to the clip from `begin` to `end`.
/// `None` when it all comes before the clip (decoded before a seek landed).
fn cut(block: Block, begin: f64, end: f64) -> Option<Cut> {
    let rate = f64::from(block.rate.max(1));
    let channels = usize::from(block.channels.max(1));
    let frames = block.frames();
    let block_end = block.start + frames as f64 / rate;
    if block_end <= begin + 1e-9 {
        return None;
    }
    let frame_at = |t: f64| (((t - block.start) * rate).round().max(0.0) as usize).min(frames);
    let from = frame_at(begin);
    let to = frame_at(end);
    if to <= from {
        // All of it after the clip: the next one's.
        let at = block.start;
        return Some(Cut { inside: None, after: Some(block), ends_clip: true, at });
    }
    let piece = |a: usize, b: usize| Block {
        samples: block.samples[a * channels..b * channels].to_vec(),
        rate: block.rate,
        channels: block.channels,
        start: block.start + a as f64 / rate,
    };
    let inside = piece(from, to);
    let after = (to < frames).then(|| piece(to, frames));
    let ends_clip = to < frames || block_end >= end - 1e-9;
    let at = block.start + to as f64 / rate;
    Some(Cut { inside: Some(inside), after, ends_clip, at })
}

/// What a [`Narration`] reports, from its own thread.
#[derive(Debug, Clone, PartialEq)]
pub enum NarrationEvent {
    /// Playing (true) or paused (false).
    Playing(bool),
    /// Clip `n` of those loaded is heard now: when it starts, and after a
    /// load or a seek.
    Clip(usize),
    /// Seconds from the start of the clips loaded, and how long they take:
    /// four times a second while playing, and after a load or a seek.
    Position { seconds: f64, duration: f64 },
    /// The last clip played to its end (and the narration paused).
    Ended,
    /// No sound device, a file that cannot be read...
    Error(String),
}

#[derive(Debug, Default)]
struct Shared {
    duration: f64,
    clip: Option<usize>,
    seconds: f64,
}

/// Plays clips. Dropping it stops the sound and its thread.
pub struct Narration {
    engine: Engine,
    shared: Arc<Mutex<Shared>>,
    /// The last load given, and the one the engine plays.
    loads: AtomicU64,
    current: Arc<AtomicU64>,
}

impl std::fmt::Debug for Narration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Narration").finish_non_exhaustive()
    }
}

impl Narration {
    /// On the system's default sound device. `on_event` gets each event
    /// with the number of the load it is of (as [`load`](Self::load)
    /// returns it): events of an earlier load can still come after a new
    /// one is given.
    pub fn new(on_event: impl Fn(u64, NarrationEvent) + Send + 'static) -> Narration {
        Narration::with_output(default_output(), on_event)
    }

    pub fn with_output(
        output: Box<dyn AudioOutput>,
        on_event: impl Fn(u64, NarrationEvent) + Send + 'static,
    ) -> Narration {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let current = Arc::new(AtomicU64::new(0));
        let state = Arc::clone(&shared);
        let playing = Arc::clone(&current);
        let engine = Engine::new(
            "colophon-narration",
            output,
            Box::new(move |event| {
                let load = playing.load(Ordering::Acquire);
                let mut events = Vec::new();
                {
                    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                    match event {
                        Event::Playing(playing) => events.push(NarrationEvent::Playing(playing)),
                        Event::Position { seconds, chapter, .. } => {
                            if state.clip != Some(chapter) {
                                state.clip = Some(chapter);
                                events.push(NarrationEvent::Clip(chapter));
                            }
                            state.seconds = seconds;
                            events.push(NarrationEvent::Position { seconds, duration: state.duration });
                        }
                        Event::Chapter(chapter) => {
                            if state.clip != Some(chapter) {
                                state.clip = Some(chapter);
                                events.push(NarrationEvent::Clip(chapter));
                            }
                        }
                        Event::Mark(_) | Event::SleepEnded => {}
                        Event::Ended => events.push(NarrationEvent::Ended),
                        Event::Error(e) => events.push(NarrationEvent::Error(e)),
                    }
                }
                for event in events {
                    on_event(load, event);
                }
            }),
        );
        Narration { engine, shared, loads: AtomicU64::new(0), current }
    }

    fn shared(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Loads `narrated`, paused at the start of clip `at`; the number of
    /// this load, which its events come with.
    pub fn load(&self, narrated: Narrated, at: usize) -> u64 {
        let load = self.loads.fetch_add(1, Ordering::AcqRel) + 1;
        let start = narrated.timeline.start_of(at).unwrap_or(0.0);
        let chapters = narrated.timeline.clips.iter().map(|c| c.start).collect();
        let duration = narrated.timeline.duration;
        {
            let mut shared = self.shared();
            shared.duration = duration;
            shared.clip = None;
            shared.seconds = start;
        }
        let source = ClipSource::new(narrated, load, Arc::clone(&self.current));
        self.engine.send(Command::Load { source: Box::new(source), start, chapters, duration });
        load
    }

    /// Stops and forgets the clips.
    pub fn unload(&self) {
        self.engine.send(Command::Unload);
    }

    /// Plays from where it is; from the start once it has ended.
    pub fn play(&self) {
        self.engine.send(Command::Play);
    }

    pub fn pause(&self) {
        self.engine.send(Command::Pause);
    }

    /// Goes to `seconds` from the start of the clips loaded.
    pub fn seek(&self, seconds: f64) {
        self.engine.send(Command::Seek(seconds));
    }

    /// Goes to the start of clip `clip` of a load. (Their starts are kept
    /// apart from the load's, as the app may ask before the load is taken.)
    pub fn seek_clip(&self, timeline: &Timeline, clip: usize) {
        if let Some(start) = timeline.start_of(clip) {
            self.seek(start);
        }
    }

    /// 0.5 to 3, without changing the pitch.
    pub fn set_speed(&self, speed: f32) {
        self.engine.send(Command::Speed(f64::from(speed)));
    }

    /// 0 to 1.
    pub fn set_volume(&self, volume: f32) {
        self.engine.send(Command::Volume(volume));
    }

    /// The clip heard last reported.
    pub fn clip(&self) -> Option<usize> {
        self.shared().clip
    }

    /// The position last reported, in seconds from the start of the clips.
    pub fn seconds(&self) -> f64 {
        self.shared().seconds
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::decode::tests::wav;
    use crate::output::{NullOutput, OutputFormat};

    /// A WAV of `seconds` at `rate`, mono, whose every sample tells the
    /// second it is at: its value is the frame's index / 32768 (a ramp up
    /// to 32767 frames).
    fn ramp(frames: usize, rate: u32) -> Vec<u8> {
        let samples: Vec<i16> = (0..frames).map(|i| (i % 32_768) as i16).collect();
        wav(&samples, rate, 1)
    }

    fn clip(audio: &str, begin: f64, end: f64) -> NarrationClip {
        NarrationClip { audio: audio.into(), begin, end }
    }

    fn narrated(clips: &[NarrationClip], files: &[(&str, Vec<u8>)]) -> Narrated {
        prepare(clips, &mut |name| {
            files.iter().find(|(n, _)| *n == name).map(|(_, b)| b.clone()).ok_or_else(|| "missing".into())
        })
        .unwrap()
    }

    #[test]
    fn lays_clips_end_to_end() {
        let clips =
            [clip("a", 1.0, 2.5), clip("b", 0.0, f64::INFINITY), clip("a", 3.0, 3.0), clip("a", 4.0, 5.0)];
        let mut asked = Vec::new();
        let timeline = Timeline::new(&clips, &mut |name| {
            asked.push(name.to_string());
            Some(10.0)
        });
        assert_eq!(asked, ["b"], "only open-ended clips need a length");
        assert_eq!(timeline.files(), ["a", "b"]);
        assert_eq!(timeline.len(), 4);
        assert_eq!(timeline.duration(), 1.5 + 10.0 + 0.0 + 1.0);
        assert_eq!(timeline.start_of(1), Some(1.5));
        assert_eq!(timeline.start_of(3), Some(11.5));
        assert_eq!(timeline.clip_at(0.0), Some(0));
        assert_eq!(timeline.clip_at(1.49), Some(0));
        assert_eq!(timeline.clip_at(1.5), Some(1));
        // The clip of no length is passed over.
        assert_eq!(timeline.clip_at(11.5), Some(3));
        assert_eq!(timeline.clip_at(12.5), None);
        // A file of unknown length: its open-ended clip takes no time.
        let timeline = Timeline::new(&[clip("x", 2.0, f64::INFINITY), clip("y", 0.0, 1.0)], &mut |_| None);
        assert_eq!(timeline.duration(), 1.0);
        assert_eq!(timeline.clip_at(0.5), Some(1));
    }

    #[test]
    fn cuts_blocks_at_the_ends_of_a_clip() {
        let block = |start: f64, frames: usize| Block {
            samples: (0..frames).map(|i| i as f32).collect(),
            rate: 10,
            channels: 1,
            start,
        };
        // A block across the clip's end: the rest is kept for the next.
        let cut1 = cut(block(1.0, 10), 1.0, 1.5).unwrap();
        assert_eq!(cut1.inside.as_ref().unwrap().samples, [0.0, 1.0, 2.0, 3.0, 4.0]);
        let after = cut1.after.unwrap();
        assert_eq!((after.start, after.samples[0]), (1.5, 5.0));
        assert!(cut1.ends_clip);
        assert!((cut1.at - 1.5).abs() < 1e-9);
        // A block across its start (decoded from before it): from the start.
        let cut2 = cut(block(0.5, 10), 1.0, 9.0).unwrap();
        assert_eq!(cut2.inside.unwrap().samples[0], 5.0);
        assert!(!cut2.ends_clip && cut2.after.is_none());
        // All before the clip, or all after it.
        assert_eq!(cut(block(0.0, 5), 1.0, 2.0), None);
        let late = cut(block(3.0, 5), 1.0, 2.0).unwrap();
        assert!(late.inside.is_none() && late.ends_clip && late.after.is_some());
        // Ending exactly at the clip's end.
        let exact = cut(block(1.0, 10), 1.0, 2.0).unwrap();
        assert!(exact.ends_clip && exact.after.is_none());
    }

    /// Runs a source to its end: the blocks' starts and first samples.
    fn drain(source: &mut ClipSource) -> Vec<(f64, f32, usize)> {
        let mut out = Vec::new();
        while let Next::Block(block) = source.next().unwrap() {
            out.push((block.start, block.samples[0], block.samples.len()));
        }
        out
    }

    #[test]
    fn plays_one_file_cut_in_many_clips_without_reopening_it() {
        let rate = 8000;
        let file = ramp(rate as usize * 3, rate);
        // Three clips one after another in the file, then one back at its
        // start, then the first again: as a SMIL that cuts one recording.
        let clips = [
            clip("ch1.wav", 0.5, 1.0),
            clip("ch1.wav", 1.0, 1.25),
            clip("ch1.wav", 1.25, 2.0),
            clip("ch1.wav", 0.0, 0.25),
            clip("ch1.wav", 0.5, 0.75),
        ];
        let narrated = narrated(&clips, &[("ch1.wav", file)]);
        assert_eq!(narrated.timeline().duration(), 0.5 + 0.25 + 0.75 + 0.25 + 0.25);
        let mut source = ClipSource::new(narrated, 1, Arc::new(AtomicU64::new(0)));
        assert_eq!(source.seek(0.0).unwrap(), 0.0);
        let blocks = drain(&mut source);
        assert_eq!(source.opened, 1, "one file, opened once");
        // Seeks only where a clip does not go on from the last: to the
        // first clip, back to the file's start, and forward again.
        assert_eq!(source.seeks, 2);
        let total: usize = blocks.iter().map(|b| b.2).sum();
        assert_eq!(total, (rate as f64 * 2.0) as usize);
        // Each block's start on the timeline, and the sample there, agree.
        let mut expected_start = 0.0;
        for (start, _, frames) in &blocks {
            assert!((start - expected_start).abs() < 1e-6, "{blocks:?}");
            expected_start += *frames as f64 / f64::from(rate);
        }
        let sample_at = |seconds: f64| (seconds * f64::from(rate)) as f32 / 32_768.0;
        // The fourth clip starts at the file's first sample.
        let fourth = blocks.iter().find(|b| (b.0 - 1.5).abs() < 1e-6).expect("a block at 1.5 s");
        assert!((fourth.1 - sample_at(0.0)).abs() < 1e-6, "{fourth:?}");
        let second = blocks.iter().find(|b| (b.0 - 0.5).abs() < 1e-6).expect("a block at 0.5 s");
        assert!((second.1 - sample_at(1.0)).abs() < 1e-6, "{second:?}");
    }

    #[test]
    fn seeks_to_a_clip_in_the_middle() {
        let rate = 8000;
        let clips = [clip("a.wav", 0.0, 1.0), clip("b.wav", 0.25, 0.75), clip("a.wav", 2.0, f64::INFINITY)];
        let narrated = narrated(
            &clips,
            &[("a.wav", ramp(rate as usize * 3, rate)), ("b.wav", ramp(rate as usize, rate))],
        );
        let timeline = narrated.timeline().clone();
        assert_eq!(timeline.duration(), 1.0 + 0.5 + 1.0);
        let mut source = ClipSource::new(narrated, 7, Arc::new(AtomicU64::new(0)));
        // Into the second clip, a little way in.
        let at = source.seek(1.25).unwrap();
        assert!((at - 1.25).abs() < 1e-9);
        assert_eq!(source.current.load(Ordering::Acquire), 7);
        let Next::Block(first) = source.next().unwrap() else { panic!("audio") };
        assert!((first.start - 1.25).abs() < 1e-6);
        // b.wav at 0.5 s.
        assert!((first.samples[0] - 4000.0 / 32_768.0).abs() < 1e-6, "{}", first.samples[0] * 32_768.0);
        let rest = drain(&mut source);
        let last = rest.last().unwrap();
        assert!((last.0 + last.2 as f64 / f64::from(rate) - 2.5).abs() < 1e-6, "{rest:?}");
        // Past the end.
        assert_eq!(source.seek(99.0).unwrap(), 2.5);
        assert!(matches!(source.next().unwrap(), Next::End));
    }

    #[test]
    fn plays_and_tells_the_clip_heard() {
        let rate = 8000;
        let clips = [clip("a.wav", 0.0, 0.5), clip("a.wav", 0.5, 1.0), clip("a.wav", 1.0, 1.5)];
        let narrated = narrated(&clips, &[("a.wav", ramp(rate as usize * 2, rate))]);
        let (send, events) = mpsc::channel();
        let output = NullOutput::with_pace(OutputFormat { sample_rate: 48_000, channels: 2 }, 10.0);
        let narration = Narration::with_output(Box::new(output), move |load, e| {
            let _ = send.send((load, e));
        });
        let load = narration.load(narrated, 1);
        narration.set_speed(1.5);
        narration.play();
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            if let Ok((from, event)) = events.recv_timeout(Duration::from_millis(50)) {
                assert_eq!(from, load);
                let ended = event == NarrationEvent::Ended;
                seen.push(event);
                if ended {
                    break;
                }
            }
        }
        let clips: Vec<usize> = seen
            .iter()
            .filter_map(|e| if let NarrationEvent::Clip(c) = e { Some(*c) } else { None })
            .collect();
        assert_eq!(clips, [1, 2], "{seen:?}");
        assert!(seen.contains(&NarrationEvent::Ended));
        assert_eq!(narration.clip(), Some(2));
    }
}
