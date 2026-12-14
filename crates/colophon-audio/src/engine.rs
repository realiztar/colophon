//! The player's thread, shared by the audiobook player and the speech
//! engines that make their own audio: it pulls audio from a [`Source`],
//! stretches it to the speed, resamples it to the device, applies the
//! volume and the sleep timer's fade, and follows what is audible to report
//! the position, chapter changes and marks at the moment they are heard.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::dsp::stretch::Stretcher;
use crate::dsp::{Resampler, fade_gain, map_channels};
use crate::output::{AudioOutput, OutputFormat};

/// Audio queued on the device: 200 ms.
const QUEUE_SECONDS: f64 = 0.2;
/// How often the thread wakes while playing.
const TICK: Duration = Duration::from_millis(10);
/// How often the position is reported while playing.
const REPORT_EVERY: Duration = Duration::from_millis(250);
/// A gap in the source's times larger than this restarts the processing.
const GAP: f64 = 0.05;
/// The most time one fill takes, so positions and marks keep coming when
/// decoding barely keeps up.
const FILL_BUDGET: Duration = Duration::from_millis(20);
/// How long the sleep timer's fade lasts.
pub(crate) const SLEEP_FADE: f64 = 6.0;

/// Something to announce when the audio reaches a time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Mark {
    Start(u64),
    Word(u64, Range<usize>),
    End(u64),
    /// An utterance that could not be made into audio.
    Failed(u64, String),
}

/// Audio from a source, at `start` seconds on its timeline.
#[derive(Debug, Default)]
pub(crate) struct SourceBlock {
    pub samples: Vec<f32>,
    pub rate: u32,
    pub channels: u16,
    pub start: f64,
    pub marks: Vec<(f64, Mark)>,
}

pub(crate) enum Next {
    Block(SourceBlock),
    /// Nothing yet; maybe later (speech being synthesized).
    Pending,
    End,
}

pub(crate) trait Source: Send {
    fn next(&mut self) -> Result<Next, String>;
    /// Seeks to `seconds` on the timeline; where it got.
    fn seek(&mut self, seconds: f64) -> Result<f64, String>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Sleep {
    /// After this many seconds of playing.
    After(f64),
    EndOfChapter,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Event {
    Playing(bool),
    Position { seconds: f64, chapter: usize, sleep: Option<f64> },
    Chapter(usize),
    Mark(Mark),
    Ended,
    SleepEnded,
    Error(String),
}

pub(crate) enum Command {
    Load {
        source: Box<dyn Source>,
        start: f64,
        chapters: Vec<f64>,
        duration: f64,
    },
    Unload,
    Play,
    Pause,
    Seek(f64),
    Speed(f64),
    Volume(f32),
    Sleep(Option<Sleep>),
    /// Drops what is queued and pending, without seeking.
    Flush,
    Quit,
}

/// A handle on the thread; dropping it stops the thread.
pub(crate) struct Engine {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").finish_non_exhaustive()
    }
}

impl Engine {
    pub fn new(name: &str, output: Box<dyn AudioOutput>, on_event: Box<dyn FnMut(Event) + Send>) -> Engine {
        let (commands, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || Worker::new(output, on_event).run(receiver))
            .map_err(|e| log::error!("no thread for audio: {e}"))
            .ok();
        Engine { commands, thread }
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

/// The processing of one stretch of audio with one format.
struct Dsp {
    rate: u32,
    channels: u16,
    stretcher: Stretcher,
    resampler: Resampler,
    /// The timeline second where the stretch starts, and the frames since.
    origin: f64,
    pushed: u64,
}

impl Dsp {
    fn expected(&self) -> f64 {
        self.origin + self.pushed as f64 / f64::from(self.rate)
    }
}

struct SleepState {
    kind: Sleep,
    /// For `After`: seconds of playing left.
    left: f64,
    since: Instant,
    /// For `EndOfChapter`: where that chapter ends, fixed when the timer is
    /// set or the position moves (so a tick past it does not miss it).
    end: f64,
}

struct Worker {
    output: Box<dyn AudioOutput>,
    format: Option<OutputFormat>,
    on_event: Box<dyn FnMut(Event) + Send>,
    source: Option<Box<dyn Source>>,
    chapters: Vec<f64>,
    duration: f64,
    playing: bool,
    speed: f64,
    volume: f32,
    /// The gain of the last sample written, for smooth changes.
    gain: f32,
    sleep: Option<SleepState>,
    dsp: Option<Dsp>,
    /// Processed samples the device has not taken yet.
    pending: Vec<f32>,
    /// Frames written to the device, and produced (written + pending).
    written: u64,
    produced: u64,
    /// (produced frame, timeline second) at the end of each piece.
    checkpoints: VecDeque<(u64, f64)>,
    marks: VecDeque<(f64, Mark)>,
    source_done: bool,
    starved: bool,
    device_idle: bool,
    audible: f64,
    chapter: Option<usize>,
    last_report: Instant,
}

impl Worker {
    fn new(output: Box<dyn AudioOutput>, on_event: Box<dyn FnMut(Event) + Send>) -> Worker {
        Worker {
            output,
            format: None,
            on_event,
            source: None,
            chapters: Vec::new(),
            duration: f64::INFINITY,
            playing: false,
            speed: 1.0,
            volume: 1.0,
            gain: 1.0,
            sleep: None,
            dsp: None,
            pending: Vec::new(),
            written: 0,
            produced: 0,
            checkpoints: VecDeque::new(),
            marks: VecDeque::new(),
            source_done: false,
            starved: false,
            device_idle: false,
            audible: 0.0,
            chapter: None,
            last_report: Instant::now(),
        }
    }

    fn run(mut self, commands: Receiver<Command>) {
        'run: loop {
            let first = if self.playing {
                let tick = if self.device_idle { TICK * 4 } else { TICK };
                match commands.recv_timeout(tick) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match commands.recv() {
                    Ok(command) => Some(command),
                    Err(_) => break,
                }
            };
            if let Some(command) = first {
                if !self.handle(command) {
                    break;
                }
                while let Ok(command) = commands.try_recv() {
                    if !self.handle(command) {
                        break 'run;
                    }
                }
            }
            if self.playing {
                self.check_device();
                self.fill();
                self.update();
            }
        }
        self.output.close();
    }

    fn emit(&mut self, event: Event) {
        (self.on_event)(event);
    }

    /// False to stop the thread.
    fn handle(&mut self, command: Command) -> bool {
        match command {
            Command::Load { source, start, chapters, duration } => {
                self.source = Some(source);
                self.chapters = chapters;
                self.duration = if duration > 0.0 { duration } else { f64::INFINITY };
                self.chapter = None;
                self.seek(start);
            }
            Command::Unload => {
                self.pause();
                self.source = None;
                self.reset_queue();
            }
            Command::Play => self.play(),
            Command::Pause => self.pause(),
            Command::Seek(seconds) => self.seek(seconds),
            Command::Speed(speed) => {
                self.speed = speed.clamp(crate::dsp::stretch::MIN_SPEED, crate::dsp::stretch::MAX_SPEED);
                if let Some(dsp) = &mut self.dsp {
                    dsp.stretcher.set_speed(self.speed);
                }
            }
            Command::Volume(volume) => self.volume = volume.clamp(0.0, 1.0),
            Command::Sleep(sleep) => {
                let end = self.chapter_end(self.audible);
                self.sleep = sleep.map(|kind| SleepState {
                    kind,
                    left: if let Sleep::After(s) = kind { s } else { 0.0 },
                    since: Instant::now(),
                    end,
                });
                self.report();
            }
            Command::Flush => {
                self.reset_queue();
                let audible = self.audible;
                self.checkpoints.push_back((self.produced, audible));
            }
            Command::Quit => return false,
        }
        true
    }

    /// Drops everything queued and being processed.
    fn reset_queue(&mut self) {
        self.pending.clear();
        self.output.flush();
        self.produced = self.written;
        self.dsp = None;
        self.checkpoints.clear();
        self.marks.clear();
    }

    fn play(&mut self) {
        if self.source.is_none() || self.playing {
            return;
        }
        if self.format.is_none() {
            match self.output.open() {
                Ok(format) => {
                    self.format = Some(format);
                    // Built again for this device's format.
                    let at = self.audible;
                    self.seek(at);
                }
                Err(e) => {
                    self.emit(Event::Error(e));
                    return;
                }
            }
        }
        if self.source_done && self.pending.is_empty() && self.output.queued_frames() == 0 {
            // Played to the end: from the start again.
            self.seek(0.0);
        }
        self.playing = true;
        self.device_idle = false;
        self.output.set_paused(false);
        if let Some(sleep) = &mut self.sleep {
            sleep.since = Instant::now();
        }
        self.emit(Event::Playing(true));
        self.fill();
        self.update();
    }

    fn pause(&mut self) {
        if !self.playing {
            return;
        }
        self.playing = false;
        self.output.set_paused(true);
        self.update_audible();
        self.emit(Event::Playing(false));
        self.report();
    }

    fn seek(&mut self, seconds: f64) {
        let Some(source) = &mut self.source else { return };
        let target = seconds.clamp(0.0, self.duration);
        let actual = match source.seek(target) {
            Ok(actual) => actual,
            Err(e) => {
                self.emit(Event::Error(e));
                target
            }
        };
        self.reset_queue();
        self.checkpoints.push_back((self.produced, actual));
        self.source_done = false;
        self.starved = false;
        self.audible = actual;
        let end = self.chapter_end(actual);
        if let Some(sleep) = &mut self.sleep {
            sleep.end = end;
        }
        self.gain = self.volume * self.sleep_gain(actual, 0.0);
        self.report();
    }

    fn check_device(&mut self) {
        if let Some(e) = self.output.take_error() {
            log::warn!("audio device: {e}");
            self.update_audible();
            self.pause();
            self.output.close();
            self.format = None;
            self.emit(Event::Error(e));
        }
    }

    /// Keeps the device's queue full.
    fn fill(&mut self) {
        let Some(format) = self.format else { return };
        let channels = usize::from(format.channels.max(1));
        let target = (f64::from(format.sample_rate) * QUEUE_SECONDS) as usize;
        let started = Instant::now();
        loop {
            if !self.pending.is_empty() {
                let taken = self.output.write(&self.pending);
                self.pending.drain(..taken);
                self.written += (taken / channels) as u64;
                if !self.pending.is_empty() {
                    return;
                }
            }
            if self.source_done || self.output.queued_frames() >= target || started.elapsed() > FILL_BUDGET {
                return;
            }
            let Some(source) = &mut self.source else { return };
            match source.next() {
                Ok(Next::Block(block)) => {
                    self.starved = false;
                    if self.device_idle {
                        self.device_idle = false;
                        self.output.set_paused(false);
                    }
                    self.process(block, format);
                }
                Ok(Next::Pending) => {
                    // Let the end of what came so far be heard.
                    self.finish_dsp(format);
                    self.starved = true;
                    if !self.pending.is_empty() {
                        continue;
                    }
                    return;
                }
                Ok(Next::End) => {
                    self.finish_dsp(format);
                    self.source_done = true;
                }
                Err(e) => {
                    self.emit(Event::Error(e));
                    self.finish_dsp(format);
                    self.source_done = true;
                }
            }
        }
    }

    fn process(&mut self, block: SourceBlock, format: OutputFormat) {
        for (time, mark) in block.marks {
            let at = self.marks.partition_point(|(t, _)| *t <= time);
            self.marks.insert(at, (time, mark));
        }
        if block.samples.is_empty() || block.rate == 0 || block.channels == 0 {
            return;
        }
        let restart = match &self.dsp {
            None => true,
            Some(dsp) => {
                dsp.rate != block.rate
                    || dsp.channels != block.channels
                    || (dsp.expected() - block.start).abs() > GAP
            }
        };
        if restart {
            self.finish_dsp(format);
            let mut stretcher = Stretcher::new(block.rate, usize::from(block.channels));
            stretcher.set_speed(self.speed);
            self.dsp = Some(Dsp {
                rate: block.rate,
                channels: block.channels,
                stretcher,
                resampler: Resampler::new(block.rate, format.sample_rate, usize::from(block.channels)),
                origin: block.start,
                pushed: 0,
            });
            self.checkpoints.push_back((self.produced, block.start));
        }
        let Some(dsp) = &mut self.dsp else { return };
        dsp.stretcher.push(&block.samples);
        dsp.pushed += (block.samples.len() / usize::from(block.channels)) as u64;
        let mut stretched = Vec::new();
        dsp.stretcher.pull(&mut stretched);
        let time = dsp.origin
            + (dsp.stretcher.position() - dsp.resampler.pending() * self.speed).max(0.0)
                / f64::from(dsp.rate);
        self.output_samples(&stretched, time, format);
    }

    /// Lets out what the processing holds back, and ends it.
    fn finish_dsp(&mut self, format: OutputFormat) {
        let Some(mut dsp) = self.dsp.take() else { return };
        let mut stretched = Vec::new();
        dsp.stretcher.finish(&mut stretched);
        let end = dsp.expected();
        self.dsp = Some(dsp);
        self.output_samples(&stretched, end, format);
        self.dsp = None;
    }

    /// Resamples, maps and scales stretched samples, and queues them; they
    /// end at `time` on the timeline.
    fn output_samples(&mut self, stretched: &[f32], time: f64, format: OutputFormat) {
        let Some(dsp) = &mut self.dsp else { return };
        let mut resampled = Vec::with_capacity(stretched.len() * 2);
        dsp.resampler.process(stretched, &mut resampled);
        let mut mapped = Vec::with_capacity(resampled.len() * 2);
        map_channels(&resampled, usize::from(dsp.channels), usize::from(format.channels), &mut mapped);
        let channels = usize::from(format.channels.max(1));
        let frames = mapped.len() / channels;
        if frames == 0 {
            return;
        }
        let latency = (self.output.queued_frames() + self.pending.len() / channels + frames) as f64
            / f64::from(format.sample_rate);
        let target = self.volume * self.sleep_gain(time, latency);
        let from = self.gain;
        for (i, frame) in mapped.chunks_exact_mut(channels).enumerate() {
            let gain = from + (target - from) * (i + 1) as f32 / frames as f32;
            frame.iter_mut().for_each(|s| *s *= gain);
        }
        self.gain = target;
        self.pending.extend_from_slice(&mapped);
        self.produced += frames as u64;
        self.checkpoints.push_back((self.produced, time));
    }

    /// The sleep timer's gain for audio ending at `time`, heard `latency`
    /// seconds from now.
    fn sleep_gain(&self, time: f64, latency: f64) -> f32 {
        let Some(sleep) = &self.sleep else { return 1.0 };
        let remaining = match sleep.kind {
            Sleep::After(_) => sleep.left - latency,
            Sleep::EndOfChapter => (sleep.end - time) / self.speed,
        };
        fade_gain(remaining, SLEEP_FADE)
    }

    /// Where the chapter playing at `time` ends.
    fn chapter_end(&self, time: f64) -> f64 {
        let next = self.chapters.partition_point(|start| *start <= time + 1e-6);
        self.chapters.get(next).copied().unwrap_or(self.duration)
    }

    /// Seconds of listening before the sleep timer stops the audio.
    fn sleep_left(&self) -> Option<f64> {
        let sleep = self.sleep.as_ref()?;
        Some(match sleep.kind {
            Sleep::After(_) => sleep.left,
            Sleep::EndOfChapter => (sleep.end - self.audible) / self.speed,
        })
    }

    /// The timeline second being heard now, from the checkpoints.
    fn update_audible(&mut self) {
        let frame = self.written.saturating_sub(self.output.queued_frames() as u64);
        while self.checkpoints.len() > 1 && self.checkpoints[1].0 <= frame {
            self.checkpoints.pop_front();
        }
        self.audible = match (self.checkpoints.front(), self.checkpoints.get(1)) {
            (Some(&(f0, t0)), Some(&(f1, t1))) if frame >= f0 && f1 > f0 => {
                t0 + (t1 - t0) * (frame - f0) as f64 / (f1 - f0) as f64
            }
            (Some(&(_, t0)), _) => t0,
            (None, _) => self.audible,
        };
    }

    fn update(&mut self) {
        self.update_audible();
        let now = self.audible;
        while self.marks.front().is_some_and(|(t, _)| *t <= now + 1e-6) {
            if let Some((_, mark)) = self.marks.pop_front() {
                self.emit(Event::Mark(mark));
            }
        }
        if !self.chapters.is_empty() {
            let chapter = self.chapters.partition_point(|start| *start <= now + 1e-6).saturating_sub(1);
            if self.chapter != Some(chapter) {
                let first = self.chapter.is_none();
                self.chapter = Some(chapter);
                if !first {
                    self.emit(Event::Chapter(chapter));
                }
            }
        }
        if let Some(sleep) = &mut self.sleep {
            sleep.left -= sleep.since.elapsed().as_secs_f64();
            sleep.since = Instant::now();
        }
        if self.sleep_left().is_some_and(|left| left <= 0.0) {
            self.sleep = None;
            self.pause();
            // What was queued past this point was faded out: play it again
            // next time.
            self.seek(now);
            self.emit(Event::SleepEnded);
            return;
        }
        let queued = self.output.queued_frames();
        if self.playing && self.starved && self.pending.is_empty() && queued == 0 && !self.device_idle {
            self.device_idle = true;
            self.output.set_paused(true);
        }
        if self.source_done && self.pending.is_empty() && queued == 0 && self.playing {
            while let Some((_, mark)) = self.marks.pop_front() {
                self.emit(Event::Mark(mark));
            }
            self.playing = false;
            self.output.set_paused(true);
            self.emit(Event::Playing(false));
            self.report();
            self.emit(Event::Ended);
            return;
        }
        if self.last_report.elapsed() >= REPORT_EVERY {
            self.report();
        }
    }

    fn report(&mut self) {
        self.last_report = Instant::now();
        let chapter = self.chapters.partition_point(|start| *start <= self.audible + 1e-6).saturating_sub(1);
        let sleep = self.sleep_left().map(|left| left.max(0.0));
        // A container's duration can leave out an encoder's padding.
        let event = Event::Position { seconds: self.audible.min(self.duration), chapter, sleep };
        self.emit(event);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::output::NullOutput;

    /// A source of `seconds` of a tone at `rate`, mono, in 1000-frame blocks.
    pub(crate) struct Tone {
        pub rate: u32,
        pub frames: usize,
        pub at: usize,
    }

    impl Source for Tone {
        fn next(&mut self) -> Result<Next, String> {
            if self.at >= self.frames {
                return Ok(Next::End);
            }
            let n = 1000.min(self.frames - self.at);
            let start = self.at as f64 / f64::from(self.rate);
            let samples = (self.at..self.at + n).map(|i| ((i as f32) * 0.05).sin() * 0.5).collect();
            self.at += n;
            Ok(Next::Block(SourceBlock { samples, rate: self.rate, channels: 1, start, marks: Vec::new() }))
        }

        fn seek(&mut self, seconds: f64) -> Result<f64, String> {
            self.at = ((seconds * f64::from(self.rate)) as usize).min(self.frames);
            Ok(self.at as f64 / f64::from(self.rate))
        }
    }

    pub(crate) type Recorded = Arc<Mutex<Vec<Event>>>;

    pub(crate) fn recorder() -> (Recorded, Box<dyn FnMut(Event) + Send>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        (events, Box::new(move |e| sink.lock().unwrap().push(e)))
    }

    pub(crate) fn wait_for(events: &Mutex<Vec<Event>>, what: impl Fn(&Event) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if events.lock().unwrap().iter().any(&what) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn fast_output() -> Box<dyn AudioOutput> {
        Box::new(NullOutput::with_pace(OutputFormat { sample_rate: 8000, channels: 2 }, 20.0))
    }

    #[test]
    fn plays_to_the_end_through_chapters() {
        let (events, on_event) = recorder();
        let engine = Engine::new("test", fast_output(), on_event);
        let source = Tone { rate: 8000, frames: 8000 * 4, at: 0 };
        engine.send(Command::Load {
            source: Box::new(source),
            start: 0.0,
            chapters: vec![0.0, 1.0, 3.0],
            duration: 4.0,
        });
        engine.send(Command::Speed(2.0));
        engine.send(Command::Play);
        assert!(wait_for(&events, |e| *e == Event::Ended));
        let events = events.lock().unwrap();
        let chapters: Vec<_> =
            events.iter().filter_map(|e| if let Event::Chapter(c) = e { Some(*c) } else { None }).collect();
        assert_eq!(chapters, [1, 2]);
        let last = events
            .iter()
            .rev()
            .find_map(|e| if let Event::Position { seconds, .. } = e { Some(*seconds) } else { None });
        assert!((last.unwrap() - 4.0).abs() < 0.05, "{last:?}");
    }

    #[test]
    fn seeks_and_reports() {
        let (events, on_event) = recorder();
        let engine = Engine::new("test", fast_output(), on_event);
        let source = Tone { rate: 8000, frames: 8000 * 10, at: 0 };
        engine.send(Command::Load {
            source: Box::new(source),
            start: 2.0,
            chapters: vec![0.0, 5.0],
            duration: 10.0,
        });
        assert!(wait_for(
            &events,
            |e| matches!(e, Event::Position { seconds, chapter: 0, .. } if *seconds == 2.0)
        ));
        engine.send(Command::Seek(7.5));
        assert!(wait_for(
            &events,
            |e| matches!(e, Event::Position { seconds, chapter: 1, .. } if *seconds == 7.5)
        ));
    }

    #[test]
    fn the_sleep_timer_pauses_at_the_end_of_the_chapter() {
        let (events, on_event) = recorder();
        let engine = Engine::new("test", fast_output(), on_event);
        let source = Tone { rate: 8000, frames: 8000 * 20, at: 0 };
        engine.send(Command::Load {
            source: Box::new(source),
            start: 0.0,
            chapters: vec![0.0, 2.0, 10.0],
            duration: 20.0,
        });
        engine.send(Command::Sleep(Some(Sleep::EndOfChapter)));
        engine.send(Command::Play);
        assert!(wait_for(&events, |e| *e == Event::SleepEnded));
        let events = events.lock().unwrap();
        assert!(!events.contains(&Event::Ended));
        // Stopped where chapter 1 ends, give or take a tick.
        let at = events
            .iter()
            .rev()
            .find_map(|e| if let Event::Position { seconds, .. } = e { Some(*seconds) } else { None });
        assert!((at.unwrap() - 2.0).abs() < 0.3, "{at:?}");
    }
}
