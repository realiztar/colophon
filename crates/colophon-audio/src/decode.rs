//! Audio to f32 samples: symphonia for MP3, AAC, ALAC, Vorbis, FLAC and
//! WAV; opus-decoder (feature `opus`) for the Opus packets symphonia's Ogg
//! reader gives.

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase, Timestamp};

/// Decoded audio: interleaved samples and where they start in the file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    pub samples: Vec<f32>,
    pub rate: u32,
    pub channels: u16,
    /// Seconds from the start of the file.
    pub start: f64,
}

impl Block {
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }
}

enum Codec {
    Symphonia(Box<dyn AudioDecoder>),
    #[cfg(feature = "opus")]
    Opus {
        decoder: Box<opus_decoder::OpusDecoder>,
        buffer: Vec<f32>,
        channels: u16,
    },
}

/// Reads and decodes one file's (or buffer's) default audio track.
pub(crate) struct Decoder {
    format: Box<dyn FormatReader>,
    track: u32,
    time_base: Option<TimeBase>,
    codec: Codec,
    rate: u32,
    duration: Option<f64>,
    /// Seconds of encoder delay the container leaves in its timestamps
    /// (Opus's pre-skip), dropped here.
    offset: f64,
    /// After a seek: drop what comes before this second.
    skip_until: Option<f64>,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder")
            .field("track", &self.track)
            .field("rate", &self.rate)
            .finish_non_exhaustive()
    }
}

impl Decoder {
    pub fn open(path: &Path) -> Result<Decoder, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let extension = path.extension().and_then(|e| e.to_str());
        Decoder::new(Box::new(file), extension).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Decodes a whole file held in memory (`extension` helps to tell its
    /// kind). For speech that comes as a file (cloud voices, Windows).
    #[cfg_attr(not(any(feature = "cloud", windows)), allow(dead_code))]
    pub fn from_bytes(bytes: Vec<u8>, extension: Option<&str>) -> Result<Decoder, String> {
        Decoder::new(Box::new(Cursor::new(bytes)), extension)
    }

    /// Decodes a file held in memory and shared: a book's narration, read
    /// from inside the book, opened again without a copy.
    pub fn from_shared(bytes: std::sync::Arc<[u8]>, extension: Option<&str>) -> Result<Decoder, String> {
        Decoder::new(Box::new(Cursor::new(bytes)), extension)
    }

    fn new(source: Box<dyn MediaSource>, extension: Option<&str>) -> Result<Decoder, String> {
        let stream = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(extension) = extension {
            hint.with_extension(extension);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
            .map_err(|e| e.to_string())?;
        let track = format.default_track(TrackType::Audio).ok_or("no audio track")?;
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("no audio track")?.clone();
        let rate = params.sample_rate.unwrap_or(0);
        let time_base = track.time_base;
        let duration = match (track.duration, time_base) {
            (Some(duration), Some(base)) => Some(duration.get() as f64 * f64::from(base)),
            _ => track.num_frames.filter(|_| rate > 0).map(|n| n as f64 / f64::from(rate)),
        };
        let id = track.id;
        let delay = track.delay.unwrap_or(0);
        let codec = make_codec(&params)?;
        // Symphonia's own decoders drop the delay themselves.
        let offset = if matches!(codec, Codec::Symphonia(_)) { 0.0 } else { f64::from(delay) / 48_000.0 };
        Ok(Decoder { format, track: id, time_base, codec, rate, duration, offset, skip_until: None })
    }

    /// The duration the container states.
    pub fn duration(&self) -> Option<f64> {
        self.duration.filter(|d| d.is_finite() && *d > 0.0)
    }

    fn seconds(&self, ts: Timestamp) -> f64 {
        match self.time_base {
            Some(base) => ts.get() as f64 * f64::from(base),
            None if self.rate > 0 => ts.get() as f64 / f64::from(self.rate),
            None => 0.0,
        }
    }

    /// The next block of audio; `None` at the end.
    pub fn next_block(&mut self) -> Result<Option<Block>, String> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(None),
                Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Ok(None);
                }
                Err(SymphoniaError::DecodeError(e)) => {
                    log::debug!("skipped a damaged packet: {e}");
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id != self.track {
                continue;
            }
            let mut start = self.seconds(packet.pts) - self.offset;
            let (mut samples, rate, channels) = match &mut self.codec {
                Codec::Symphonia(decoder) => match decoder.decode(&packet) {
                    Ok(buffer) => {
                        let spec = buffer.spec();
                        let (rate, channels) = (spec.rate(), spec.channels().count() as u16);
                        // Trimmed by the decoder (MP3's and Vorbis's delay).
                        start += packet.trim_start.get() as f64 / f64::from(rate.max(1));
                        let mut samples = Vec::with_capacity(buffer.samples_interleaved());
                        buffer.copy_to_vec_interleaved::<f32>(&mut samples);
                        (samples, rate, channels)
                    }
                    Err(SymphoniaError::DecodeError(e)) => {
                        log::debug!("skipped a damaged packet: {e}");
                        continue;
                    }
                    Err(SymphoniaError::IoError(e)) => {
                        log::debug!("skipped a packet: {e}");
                        continue;
                    }
                    Err(e) => return Err(e.to_string()),
                },
                #[cfg(feature = "opus")]
                Codec::Opus { decoder, buffer, channels } => {
                    let frames = match decoder.decode_float(&packet.data, buffer, false) {
                        Ok(frames) => frames,
                        Err(e) => {
                            log::debug!("skipped a damaged Opus packet: {e}");
                            continue;
                        }
                    };
                    let ch = usize::from(*channels);
                    let trim_start = (packet.trim_start.get() as usize).min(frames);
                    let trim_end = (packet.trim_end.get() as usize).min(frames - trim_start);
                    start += trim_start as f64 / 48_000.0;
                    (buffer[trim_start * ch..(frames - trim_end) * ch].to_vec(), 48_000, *channels)
                }
            };
            if channels == 0 || rate == 0 || samples.is_empty() {
                continue;
            }
            if start < -1e-9 {
                // The encoder's delay, before the first second.
                let frames = samples.len() / usize::from(channels);
                let drop = ((-start * f64::from(rate)).round() as usize).min(frames);
                samples.drain(..drop * usize::from(channels));
                start = (start + drop as f64 / f64::from(rate)).max(0.0);
                if samples.is_empty() {
                    continue;
                }
            }
            if let Some(target) = self.skip_until {
                let frames = samples.len() / usize::from(channels);
                let end = start + frames as f64 / f64::from(rate);
                if end <= target {
                    continue;
                }
                if start < target {
                    let drop = (((target - start) * f64::from(rate)).round() as usize).min(frames);
                    samples.drain(..drop * usize::from(channels));
                    start = target;
                }
                self.skip_until = None;
            }
            self.rate = rate;
            return Ok(Some(Block { samples, rate, channels, start }));
        }
    }

    /// Seeks to `seconds` from the start; the next block starts there.
    pub fn seek(&mut self, seconds: f64) -> Result<(), String> {
        let seconds = seconds.max(0.0);
        // Opus needs 80 ms before the target to settle.
        let preroll = if matches!(self.codec, Codec::Symphonia(_)) { 0.0 } else { 0.08 };
        let time = Time::try_from_secs_f64((seconds + self.offset - preroll).max(0.0)).ok_or("bad time")?;
        self.format
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.track) })
            .map_err(|e| e.to_string())?;
        match &mut self.codec {
            Codec::Symphonia(decoder) => decoder.reset(),
            #[cfg(feature = "opus")]
            Codec::Opus { decoder, .. } => decoder.reset(),
        }
        self.skip_until = Some(seconds);
        Ok(())
    }
}

fn make_codec(params: &AudioCodecParameters) -> Result<Codec, String> {
    if params.codec == CODEC_ID_OPUS {
        #[cfg(feature = "opus")]
        {
            let channels = params.channels.as_ref().map_or(2, |c| c.count()) as u16;
            if !(1..=2).contains(&channels) {
                return Err(format!("Opus with {channels} channels"));
            }
            let decoder =
                opus_decoder::OpusDecoder::new(48_000, usize::from(channels)).map_err(|e| e.to_string())?;
            let buffer = vec![0.0; decoder.max_frame_size_per_channel() * usize::from(channels)];
            return Ok(Codec::Opus { decoder: Box::new(decoder), buffer, channels });
        }
        #[cfg(not(feature = "opus"))]
        return Err("Opus needs the `opus` feature".into());
    }
    symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map(Codec::Symphonia)
        .map_err(|e| e.to_string())
}

/// A file's duration: as its container states it, else by decoding it all.
pub(crate) fn duration(path: &Path) -> Option<f64> {
    let mut decoder = Decoder::open(path).map_err(|e| log::info!("{e}")).ok()?;
    if let Some(duration) = decoder.duration() {
        return Some(duration);
    }
    let mut end: f64 = 0.0;
    while let Ok(Some(block)) = decoder.next_block() {
        end = end.max(block.start + block.frames() as f64 / f64::from(block.rate));
    }
    (end > 0.0).then_some(end)
}

/// Decodes a whole file in memory: interleaved samples, rate and channels.
#[cfg_attr(not(any(feature = "cloud", windows)), allow(dead_code))]
pub(crate) fn decode_all(bytes: Vec<u8>, extension: Option<&str>) -> Result<(Vec<f32>, u32, u16), String> {
    let mut decoder = Decoder::from_bytes(bytes, extension)?;
    let mut samples = Vec::new();
    let mut format = None;
    while let Some(block) = decoder.next_block()? {
        let (rate, channels) = *format.get_or_insert((block.rate, block.channels));
        if (rate, channels) != (block.rate, block.channels) {
            break;
        }
        samples.extend(block.samples);
    }
    let (rate, channels) = format.ok_or("no audio")?;
    Ok((samples, rate, channels))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A 16-bit PCM WAV file.
    pub(crate) fn wav(samples: &[i16], rate: u32, channels: u16) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    fn ramp(frames: usize, channels: u16) -> Vec<i16> {
        (0..frames * usize::from(channels)).map(|i| ((i / usize::from(channels)) % 30000) as i16).collect()
    }

    #[test]
    fn decodes_a_wav_in_memory() {
        let samples = ramp(8000, 2);
        let (decoded, rate, channels) = decode_all(wav(&samples, 8000, 2), Some("wav")).unwrap();
        assert_eq!((rate, channels, decoded.len()), (8000, 2, samples.len()));
        assert!((decoded[2 * 1000] - 1000.0 / 32768.0).abs() < 1e-6);
    }

    #[test]
    fn seeks_to_the_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ramp.wav");
        std::fs::write(&path, wav(&ramp(16000, 1), 8000, 1)).unwrap();
        let mut decoder = Decoder::open(&path).unwrap();
        assert_eq!(decoder.duration(), Some(2.0));
        decoder.seek(1.25).unwrap();
        let block = decoder.next_block().unwrap().unwrap();
        assert!((block.start - 1.25).abs() < 1e-9, "{}", block.start);
        assert!((block.samples[0] - 10000.0 / 32768.0).abs() < 1e-6, "{}", block.samples[0] * 32768.0);
        assert_eq!(duration(&path), Some(2.0));
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(decode_all(b"not audio at all, not at all".to_vec(), None).is_err());
    }

    /// One second of 440 Hz, made with `ffmpeg -f lavfi -i
    /// sine=frequency=440:duration=1:sample_rate=48000 -c:a libopus -b:a 12k
    /// -ac 1 tone.opus`: 312 frames of pre-skip before it.
    #[cfg(feature = "opus")]
    #[test]
    fn decodes_opus_without_its_pre_skip() {
        let bytes = include_bytes!("../testdata/tone.opus").to_vec();
        let (samples, rate, channels) = decode_all(bytes.clone(), Some("opus")).unwrap();
        assert_eq!((rate, channels), (48_000, 1));
        assert_eq!(samples.len(), 48_000);
        assert_eq!(crate::dsp::stretch::tests::dominant(&samples[4800..], 48_000, 400, 480), 440);

        let mut decoder = Decoder::from_bytes(bytes, Some("opus")).unwrap();
        decoder.seek(0.5).unwrap();
        let first = decoder.next_block().unwrap().unwrap();
        assert!((first.start - 0.5).abs() < 1e-6, "{}", first.start);
        let mut frames = first.frames();
        while let Some(block) = decoder.next_block().unwrap() {
            frames += block.frames();
        }
        assert_eq!(frames, 24_000);
    }
}
