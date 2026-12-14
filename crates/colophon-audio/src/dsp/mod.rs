//! Signal processing for the player: time-stretching, resampling to the
//! device's rate, channel mapping and the sleep timer's fade.

pub(crate) mod stretch;

/// Streaming resampler: cubic (Catmull-Rom) interpolation. Plenty for
/// speech between the usual rates (16 to 48 kHz).
#[derive(Debug)]
pub(crate) struct Resampler {
    channels: usize,
    /// Input frames per output frame.
    step: f64,
    /// Read position in `buffer`, in frames; frame 0 is history.
    position: f64,
    buffer: Vec<f32>,
    passthrough: bool,
}

impl Resampler {
    pub fn new(from: u32, to: u32, channels: usize) -> Resampler {
        let channels = channels.max(1);
        Resampler {
            channels,
            step: f64::from(from) / f64::from(to.max(1)),
            position: 1.0,
            buffer: Vec::new(),
            passthrough: from == to,
        }
    }

    /// Input frames held back, waiting for the frames after them.
    pub fn pending(&self) -> f64 {
        if self.passthrough { 0.0 } else { (self.buffer.len() / self.channels) as f64 - self.position }
    }

    /// Resamples `input`, appending to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.passthrough {
            out.extend_from_slice(input);
            return;
        }
        let ch = self.channels;
        if self.buffer.is_empty() {
            // The first frame stands for the history before it.
            self.buffer.extend_from_slice(input.get(..ch).unwrap_or_default());
        }
        self.buffer.extend_from_slice(input);
        let frames = self.buffer.len() / ch;
        while (self.position as usize) + 2 < frames {
            let i = self.position as usize;
            let t = (self.position - i as f64) as f32;
            for c in 0..ch {
                let at = |k: usize| self.buffer[k * ch + c];
                let (xm1, x0, x1, x2) = (at(i - 1), at(i), at(i + 1), at(i + 2));
                let value = x0
                    + 0.5
                        * t
                        * (x1 - xm1
                            + t * (2.0 * xm1 - 5.0 * x0 + 4.0 * x1 - x2 + t * (3.0 * (x0 - x1) + x2 - xm1)));
                out.push(value);
            }
            self.position += self.step;
        }
        // Keep one frame before the read position.
        let drop = (self.position as usize).saturating_sub(1).min(frames);
        self.buffer.drain(..drop * ch);
        self.position -= drop as f64;
    }
}

/// Maps interleaved `input` with `from` channels to `to` channels: mono to
/// every channel, stereo down to mono by averaging, else channel by channel.
pub(crate) fn map_channels(input: &[f32], from: usize, to: usize, out: &mut Vec<f32>) {
    let from = from.max(1);
    if from == to {
        out.extend_from_slice(input);
        return;
    }
    for frame in input.chunks_exact(from) {
        match (from, to) {
            (1, _) => out.extend(std::iter::repeat_n(frame[0], to)),
            (_, 1) => out.push(frame.iter().sum::<f32>() / from as f32),
            _ => out.extend((0..to).map(|c| frame.get(c).copied().unwrap_or(0.0))),
        }
    }
}

/// The volume of the sleep timer's fade with `remaining` seconds to go out
/// of a fade of `fade` seconds: 1 before it, falling as a square (gentle at
/// first, as the ear hears it), 0 at the end.
pub fn fade_gain(remaining: f64, fade: f64) -> f32 {
    if remaining.is_nan() || fade <= 0.0 || remaining >= fade {
        return if remaining > 0.0 || remaining.is_nan() { 1.0 } else { 0.0 };
    }
    if remaining <= 0.0 {
        return 0.0;
    }
    let x = remaining / fade;
    (x * x) as f32
}

#[cfg(test)]
mod tests {
    use super::stretch::tests::{dominant, sine};
    use super::*;

    #[test]
    fn resamples_keeping_frequency_and_length() {
        for (from, to) in [(44_100, 48_000), (48_000, 44_100), (22_050, 48_000), (16_000, 44_100)] {
            let input = sine(440.0, from, 1.0, 1);
            let mut resampler = Resampler::new(from, to, 1);
            let mut out = Vec::new();
            for chunk in input.chunks(777) {
                resampler.process(chunk, &mut out);
            }
            let expected = input.len() as f64 * f64::from(to) / f64::from(from);
            // Less a few frames held back for the next input.
            let held = 3.0 * f64::from(to) / f64::from(from) + 1.0;
            assert!((out.len() as f64 - expected).abs() < held, "{from}→{to}: {} for {expected}", out.len());
            let freq = dominant(&out[out.len() / 4..], to, 400, 480);
            assert!((freq as i32 - 440).abs() <= 2, "{from}→{to}: {freq} Hz");
        }
    }

    #[test]
    fn resampling_stereo_keeps_channels_apart() {
        let input: Vec<f32> = (0..2000).flat_map(|n| [n as f32 / 2000.0, -1.0]).collect();
        let mut resampler = Resampler::new(8_000, 12_000, 2);
        let mut out = Vec::new();
        resampler.process(&input, &mut out);
        assert!(out.as_chunks::<2>().0.iter().all(|f| (f[1] + 1.0).abs() < 1e-6));
        // A ramp stays a ramp, at the new rate.
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        assert!(left.windows(2).skip(4).all(|w| w[1] > w[0]));
    }

    #[test]
    fn same_rate_passes_through() {
        let mut resampler = Resampler::new(44_100, 44_100, 2);
        let mut out = Vec::new();
        resampler.process(&[0.1, 0.2, 0.3, 0.4], &mut out);
        assert_eq!(out, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(resampler.pending(), 0.0);
    }

    #[test]
    fn maps_channels() {
        let mut out = Vec::new();
        map_channels(&[0.5, -0.5], 1, 2, &mut out);
        assert_eq!(out, [0.5, 0.5, -0.5, -0.5]);
        out.clear();
        map_channels(&[0.2, 0.4, 1.0, 0.0], 2, 1, &mut out);
        assert_eq!(out, [0.3_f32, 0.5]);
        out.clear();
        map_channels(&[0.1, 0.2], 2, 4, &mut out);
        assert_eq!(out, [0.1, 0.2, 0.0, 0.0]);
    }

    #[test]
    fn fade_math() {
        assert_eq!(fade_gain(30.0, 5.0), 1.0);
        assert_eq!(fade_gain(5.0, 5.0), 1.0);
        assert_eq!(fade_gain(2.5, 5.0), 0.25);
        assert_eq!(fade_gain(0.0, 5.0), 0.0);
        assert_eq!(fade_gain(-1.0, 5.0), 0.0);
        assert_eq!(fade_gain(3.0, 0.0), 1.0);
        assert_eq!(fade_gain(0.0, 0.0), 0.0);
        // Falling all the way.
        let gains: Vec<f32> = (0..=50).rev().map(|t| fade_gain(f64::from(t) / 10.0, 5.0)).collect();
        assert!(gains.windows(2).all(|w| w[1] <= w[0]));
    }
}
