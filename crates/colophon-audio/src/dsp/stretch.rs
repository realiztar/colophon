//! Time-stretching without changing pitch: WSOLA (waveform-similarity
//! overlap-add). Each output step overlap-adds a Hann-windowed piece of the
//! input taken near where the speed says it should be, shifted (within a few
//! milliseconds) to where it best continues the previous piece. At speed 1
//! the pieces join exactly and the input comes out unchanged.

/// Output hop: 15 ms. Pieces are twice as long, with 50 % overlap.
const HOP_SECONDS: f64 = 0.015;
/// How far a piece may move to match: 10 ms, a pitch period of most voices.
const SEARCH_SECONDS: f64 = 0.010;
/// Input kept before the read position is dropped in chunks of this many
/// frames, rather than on every step.
const DRAIN_FRAMES: usize = 8192;

pub(crate) const MIN_SPEED: f64 = 0.5;
pub(crate) const MAX_SPEED: f64 = 3.0;

#[derive(Debug)]
pub(crate) struct Stretcher {
    channels: usize,
    hop: usize,
    window: Vec<f32>,
    radius: usize,
    speed: f64,
    /// Interleaved input from frame `base` on, and its mono mix.
    input: Vec<f32>,
    mono: Vec<f32>,
    base: usize,
    /// Where the next piece should come from (frames since the reset).
    ideal: f64,
    /// Where the previous piece would continue naturally.
    natural: Option<usize>,
    /// The second half of the previous windowed piece.
    tail: Vec<f32>,
}

impl Stretcher {
    pub fn new(rate: u32, channels: usize) -> Stretcher {
        let hop = ((f64::from(rate) * HOP_SECONDS).round() as usize).max(16);
        let len = 2 * hop;
        // Periodic Hann: overlapped by half, the windows sum to exactly 1.
        let window = (0..len)
            .map(|n| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / len as f64).cos()) as f32)
            .collect();
        Stretcher {
            channels: channels.max(1),
            hop,
            window,
            radius: ((f64::from(rate) * SEARCH_SECONDS).round() as usize).max(4),
            speed: 1.0,
            input: Vec::new(),
            mono: Vec::new(),
            base: 0,
            ideal: 0.0,
            natural: None,
            tail: vec![0.0; hop * channels.max(1)],
        }
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed.clamp(MIN_SPEED, MAX_SPEED);
    }

    /// Forgets all input; the next output starts with a short fade in.
    pub fn reset(&mut self) {
        self.input.clear();
        self.mono.clear();
        self.base = 0;
        self.ideal = 0.0;
        self.natural = None;
        self.tail.fill(0.0);
    }

    /// Input frames, from the reset, behind the output given so far.
    pub fn position(&self) -> f64 {
        self.ideal
    }

    /// Input frames given and not yet behind the output.
    #[cfg(test)]
    pub fn pending(&self) -> f64 {
        ((self.base + self.mono.len()) as f64 - self.ideal).max(0.0)
    }

    pub fn push(&mut self, samples: &[f32]) {
        let channels = self.channels;
        self.input.extend_from_slice(samples);
        let scale = 1.0 / channels as f32;
        self.mono.extend(samples.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() * scale));
    }

    /// Appends to `out` all the output the input given allows.
    pub fn pull(&mut self, out: &mut Vec<f32>) {
        while self.step(out) {}
        self.drain();
    }

    /// Appends the output for the rest of the input, as if silence followed.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        let end = (self.base + self.mono.len()) as f64;
        let silence = vec![0.0; (2 * self.hop + 2 * self.radius) * self.channels];
        self.push(&silence);
        while self.ideal < end - 0.5 && self.step(out) {}
        self.reset();
    }

    /// One output hop, if there is input enough.
    fn step(&mut self, out: &mut Vec<f32>) -> bool {
        let (hop, len, ch) = (self.hop, 2 * self.hop, self.channels);
        let end = self.base + self.mono.len();
        let ideal = self.ideal.round() as usize;
        if ideal + self.radius + len > end {
            return false;
        }
        let start = match self.natural {
            None => ideal,
            // At speed 1 the natural continuation is where the input goes on.
            Some(natural) if (self.speed - 1.0).abs() < 1e-6 => natural,
            Some(natural) => self.best_match(ideal, natural),
        };
        let at = start - self.base;
        let piece = &self.input[at * ch..(at + len) * ch];
        for n in 0..hop {
            let (w_in, w_out) = (self.window[n], self.window[n + hop]);
            for c in 0..ch {
                out.push(self.tail[n * ch + c] + piece[n * ch + c] * w_in);
                self.tail[n * ch + c] = piece[(n + hop) * ch + c] * w_out;
            }
        }
        self.natural = Some(start + hop);
        self.ideal += hop as f64 * self.speed;
        true
    }

    /// The start near `ideal` whose first half best matches the input at
    /// `natural` (normalized cross-correlation of the mono mix).
    fn best_match(&self, ideal: usize, natural: usize) -> usize {
        let hop = self.hop;
        let lo = ideal.saturating_sub(self.radius).max(self.base);
        let hi = ideal + self.radius;
        let template = &self.mono[natural - self.base..natural - self.base + hop];
        let score = |start: usize| {
            let candidate = &self.mono[start - self.base..start - self.base + hop];
            let (mut dot, mut energy) = (0.0f32, 1e-9f32);
            for n in (0..hop).step_by(2) {
                dot += candidate[n] * template[n];
                energy += candidate[n] * candidate[n];
            }
            dot / energy.sqrt()
        };
        // Coarse, then fine around the best.
        let mut best = ideal.clamp(lo, hi);
        let mut best_score = score(best);
        for start in (lo..=hi).step_by(3) {
            let s = score(start);
            if s > best_score {
                (best, best_score) = (start, s);
            }
        }
        for start in best.saturating_sub(2).max(lo)..=(best + 2).min(hi) {
            let s = score(start);
            if s > best_score {
                (best, best_score) = (start, s);
            }
        }
        best
    }

    /// Drops input that no later step can reach.
    fn drain(&mut self) {
        let keep_from =
            (self.ideal as usize).saturating_sub(self.radius + 1).min(self.natural.unwrap_or(usize::MAX));
        let drop = keep_from.saturating_sub(self.base);
        if drop >= DRAIN_FRAMES {
            self.input.drain(..drop * self.channels);
            self.mono.drain(..drop);
            self.base += drop;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sine(freq: f64, rate: u32, seconds: f64, channels: usize) -> Vec<f32> {
        let frames = (f64::from(rate) * seconds) as usize;
        (0..frames)
            .flat_map(|n| {
                let v = (0.5 * (2.0 * std::f64::consts::PI * freq * n as f64 / f64::from(rate)).sin()) as f32;
                std::iter::repeat_n(v, channels)
            })
            .collect()
    }

    /// The strongest frequency between `lo` and `hi` Hz, to 1 Hz (Goertzel).
    pub(crate) fn dominant(samples: &[f32], rate: u32, lo: u32, hi: u32) -> u32 {
        let power = |freq: u32| {
            let w = 2.0 * std::f64::consts::PI * f64::from(freq) / f64::from(rate);
            let (mut s1, mut s2) = (0.0f64, 0.0f64);
            for &x in samples {
                let s = f64::from(x) + 2.0 * w.cos() * s1 - s2;
                s2 = s1;
                s1 = s;
            }
            s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2
        };
        (lo..=hi).max_by(|a, b| power(*a).total_cmp(&power(*b))).unwrap()
    }

    fn stretch(input: &[f32], rate: u32, channels: usize, speed: f64) -> Vec<f32> {
        let mut stretcher = Stretcher::new(rate, channels);
        stretcher.set_speed(speed);
        let mut out = Vec::new();
        // In uneven chunks, as a decoder gives them.
        for chunk in input.chunks(1001 * channels) {
            stretcher.push(chunk);
            stretcher.pull(&mut out);
        }
        stretcher.finish(&mut out);
        out
    }

    #[test]
    fn keeps_pitch_and_scales_length() {
        let rate = 44_100;
        let input = sine(440.0, rate, 2.0, 1);
        for speed in [0.5, 0.75, 1.5, 2.0, 3.0] {
            let out = stretch(&input, rate, 1, speed);
            let expected = input.len() as f64 / speed;
            let error = (out.len() as f64 - expected).abs() / expected;
            assert!(error < 0.02, "speed {speed}: {} frames for {expected}", out.len());
            // Away from the fade in at the start and the silence at the end.
            let middle = &out[out.len() / 4..out.len() * 3 / 4];
            let freq = dominant(middle, rate, 300, 600);
            assert!((freq as i32 - 440).abs() <= 3, "speed {speed}: {freq} Hz");
        }
    }

    #[test]
    fn stretches_stereo_alike() {
        let rate = 22_050;
        let input = sine(300.0, rate, 1.0, 2);
        let out = stretch(&input, rate, 2, 1.7);
        assert_eq!(out.len() % 2, 0);
        assert!(out.as_chunks::<2>().0.iter().all(|f| f[0] == f[1]));
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let freq = dominant(&left[left.len() / 4..left.len() * 3 / 4], rate, 200, 400);
        assert!((freq as i32 - 300).abs() <= 3, "{freq} Hz");
    }

    #[test]
    fn speed_one_changes_nothing_after_the_fade_in() {
        let rate = 16_000;
        let input = sine(523.0, rate, 1.0, 1);
        let out = stretch(&input, rate, 1, 1.0);
        let hop = (f64::from(rate) * HOP_SECONDS).round() as usize;
        assert!(out.len() >= input.len() && out.len() < input.len() + hop + 1, "{}", out.len());
        for (i, (a, b)) in input.iter().zip(&out).enumerate().skip(hop) {
            assert!((a - b).abs() < 1e-5, "frame {i}: {a} vs {b}");
        }
    }

    #[test]
    fn position_follows_the_output() {
        let rate = 16_000;
        let mut stretcher = Stretcher::new(rate, 1);
        stretcher.set_speed(2.0);
        let mut out = Vec::new();
        stretcher.push(&sine(200.0, rate, 1.0, 1));
        stretcher.pull(&mut out);
        // Each output frame stands for two input frames.
        assert!((stretcher.position() - 2.0 * out.len() as f64).abs() < 1.0);
        assert!(stretcher.pending() > 0.0);
    }
}
