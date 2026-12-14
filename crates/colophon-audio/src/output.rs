//! Where the sound goes: an [`AudioOutput`] takes interleaved f32 samples
//! at the device's rate and plays them. [`CpalOutput`] (feature `cpal`) is
//! the system's default device; [`NullOutput`] plays nothing, in real time.

use std::time::Instant;

/// The device's sample format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// A sound device, driven from the player's thread.
pub trait AudioOutput: Send {
    /// Opens (or reopens) the device, paused; its format.
    fn open(&mut self) -> Result<OutputFormat, String>;
    /// Queues interleaved samples; how many it took (whole frames), maybe
    /// fewer than given when its buffer is full.
    fn write(&mut self, samples: &[f32]) -> usize;
    /// Frames queued and not yet played.
    fn queued_frames(&self) -> usize;
    /// Drops what is queued (on a seek).
    fn flush(&mut self);
    /// Stops or restarts the device, keeping what is queued.
    fn set_paused(&mut self, paused: bool);
    /// An error the device reported since the last call (it was unplugged,
    /// say): the player then pauses, and reopens it on the next play.
    fn take_error(&mut self) -> Option<String> {
        None
    }
    /// Closes the device.
    fn close(&mut self) {}
}

/// The output the player uses when the app gives none: cpal's default
/// device with the `cpal` feature, else [`NullOutput`]. `COLOPHON_AUDIO=null`
/// asks for the [`NullOutput`] too: silence at a real device's pace, for
/// machines whose device takes sound faster than it plays it (ALSA's null
/// device, in test machines).
pub fn default_output() -> Box<dyn AudioOutput> {
    let null = || Box::new(NullOutput::new(OutputFormat { sample_rate: 48_000, channels: 2 }));
    if std::env::var_os("COLOPHON_AUDIO").is_some_and(|v| v == "null") {
        return null();
    }
    #[cfg(feature = "cpal")]
    return Box::new(CpalOutput::new());
    #[cfg(not(feature = "cpal"))]
    return null();
}

/// Plays nothing, at the pace of a real device: for tests and machines
/// without sound.
#[derive(Debug)]
pub struct NullOutput {
    format: OutputFormat,
    capacity: usize,
    queued: usize,
    paused: bool,
    since: Instant,
    /// How many times faster than real time it plays (tests).
    pace: f64,
}

impl NullOutput {
    pub fn new(format: OutputFormat) -> NullOutput {
        NullOutput::with_pace(format, 1.0)
    }

    /// Plays `pace` times faster than real time.
    pub fn with_pace(format: OutputFormat, pace: f64) -> NullOutput {
        let capacity = format.sample_rate as usize / 5;
        NullOutput { format, capacity, queued: 0, paused: true, since: Instant::now(), pace }
    }

    fn advance(&mut self) {
        let now = Instant::now();
        if !self.paused {
            let played = (now - self.since).as_secs_f64() * f64::from(self.format.sample_rate) * self.pace;
            self.queued = self.queued.saturating_sub(played as usize);
        }
        self.since = now;
    }
}

impl AudioOutput for NullOutput {
    fn open(&mut self) -> Result<OutputFormat, String> {
        self.queued = 0;
        self.paused = true;
        Ok(self.format)
    }

    fn write(&mut self, samples: &[f32]) -> usize {
        self.advance();
        let channels = usize::from(self.format.channels.max(1));
        let frames = (samples.len() / channels).min(self.capacity.saturating_sub(self.queued));
        self.queued += frames;
        frames * channels
    }

    fn queued_frames(&self) -> usize {
        if self.paused {
            return self.queued;
        }
        let played = self.since.elapsed().as_secs_f64() * f64::from(self.format.sample_rate) * self.pace;
        self.queued.saturating_sub(played as usize)
    }

    fn flush(&mut self) {
        self.queued = 0;
    }

    fn set_paused(&mut self, paused: bool) {
        self.advance();
        self.paused = paused;
    }
}

#[cfg(feature = "cpal")]
pub use self::cpal_output::CpalOutput;

#[cfg(feature = "cpal")]
mod cpal_output {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, PoisonError};

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};

    use super::{AudioOutput, OutputFormat};

    /// What the device's callback and the player share.
    #[derive(Debug, Default)]
    struct Ring {
        samples: VecDeque<f32>,
        error: Option<String>,
        /// Paused, on a device that can't pause its stream: the callback
        /// plays silence and keeps the samples for later.
        held: bool,
    }

    /// The system's default output device, through cpal: ALSA on Linux,
    /// WASAPI on Windows, AAudio on Android.
    pub struct CpalOutput {
        ring: Arc<Mutex<Ring>>,
        stream: Option<Stream>,
        format: Option<OutputFormat>,
        /// Samples the ring holds at most: 250 ms.
        capacity: usize,
    }

    impl std::fmt::Debug for CpalOutput {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("CpalOutput").field("format", &self.format).finish_non_exhaustive()
        }
    }

    impl Default for CpalOutput {
        fn default() -> Self {
            Self::new()
        }
    }

    impl CpalOutput {
        pub fn new() -> CpalOutput {
            CpalOutput { ring: Arc::default(), stream: None, format: None, capacity: 0 }
        }

        fn ring(&self) -> std::sync::MutexGuard<'_, Ring> {
            self.ring.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    fn build<T>(device: &cpal::Device, config: StreamConfig, ring: Arc<Mutex<Ring>>) -> Result<Stream, String>
    where
        T: SizedSample + FromSample<f32>,
    {
        let errors = Arc::clone(&ring);
        device
            .build_output_stream(
                config,
                move |data: &mut [T], _| {
                    let mut ring = ring.lock().unwrap_or_else(PoisonError::into_inner);
                    let n = if ring.held { 0 } else { data.len().min(ring.samples.len()) };
                    for (out, sample) in data.iter_mut().zip(ring.samples.drain(..n)) {
                        *out = T::from_sample(sample);
                    }
                    // Underrun: silence.
                    for out in &mut data[n..] {
                        *out = T::EQUILIBRIUM;
                    }
                },
                move |e| {
                    errors.lock().unwrap_or_else(PoisonError::into_inner).error = Some(e.to_string());
                },
                None,
            )
            .map_err(|e| e.to_string())
    }

    impl AudioOutput for CpalOutput {
        fn open(&mut self) -> Result<OutputFormat, String> {
            self.close();
            let host = cpal::default_host();
            let device = host.default_output_device().ok_or("no sound output device")?;
            let supported = device.default_output_config().map_err(|e| e.to_string())?;
            let config = supported.config();
            let format = OutputFormat { sample_rate: config.sample_rate, channels: config.channels };
            *self.ring() = Ring::default();
            let ring = Arc::clone(&self.ring);
            let stream = match supported.sample_format() {
                SampleFormat::F32 => build::<f32>(&device, config, ring),
                SampleFormat::I16 => build::<i16>(&device, config, ring),
                SampleFormat::U16 => build::<u16>(&device, config, ring),
                SampleFormat::I32 => build::<i32>(&device, config, ring),
                SampleFormat::F64 => build::<f64>(&device, config, ring),
                SampleFormat::I8 => build::<i8>(&device, config, ring),
                SampleFormat::U8 => build::<u8>(&device, config, ring),
                other => Err(format!("unsupported sample format {other}")),
            }?;
            // Paused until the player has something to play.
            let _ = stream.pause();
            self.stream = Some(stream);
            self.format = Some(format);
            self.capacity = format.sample_rate as usize * usize::from(format.channels) / 4;
            Ok(format)
        }

        fn write(&mut self, samples: &[f32]) -> usize {
            let channels = self.format.map_or(1, |f| usize::from(f.channels.max(1)));
            let capacity = self.capacity;
            let mut ring = self.ring();
            let room = capacity.saturating_sub(ring.samples.len());
            let n = room.min(samples.len()) / channels * channels;
            ring.samples.extend(&samples[..n]);
            n
        }

        fn queued_frames(&self) -> usize {
            let channels = self.format.map_or(1, |f| usize::from(f.channels.max(1)));
            self.ring().samples.len() / channels
        }

        fn flush(&mut self) {
            self.ring().samples.clear();
        }

        fn set_paused(&mut self, paused: bool) {
            let Some(stream) = &self.stream else { return };
            if paused {
                // Some devices can't pause (ALSA's without the hardware's
                // pause): the stream goes on, silent, holding the samples.
                let held = stream.pause().is_err();
                self.ring().held = held;
            } else {
                self.ring().held = false;
                if let Err(e) = stream.play() {
                    self.ring().error = Some(e.to_string());
                }
            }
        }

        fn take_error(&mut self) -> Option<String> {
            self.ring().error.take()
        }

        fn close(&mut self) {
            self.stream = None;
            self.format = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_output_fills_and_drains() {
        let format = OutputFormat { sample_rate: 1000, channels: 2 };
        let mut out = NullOutput::with_pace(format, 1.0);
        assert_eq!(out.open().unwrap(), format);
        // 200 ms of room: 200 frames.
        assert_eq!(out.write(&[0.0; 1000]), 400);
        assert_eq!(out.queued_frames(), 200);
        // Paused: nothing plays.
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(out.queued_frames(), 200);
        out.set_paused(false);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(out.queued_frames() < 200);
        out.flush();
        assert_eq!(out.queued_frames(), 0);
    }
}
