//! Frame timing: each app records when it finishes drawing each frame (and
//! how long the drawing took) while a scripted scene runs, and this turns
//! the record into the numbers on the results screen.

use std::time::{Duration, Instant};

/// The frames of one scene: when each one ended, and how long it took to
/// draw. A scene can have pauses (an app draws nothing while nothing
/// moves): the time across a pause is not a frame interval.
#[derive(Debug, Clone, Default)]
pub struct FrameLog {
    last_end: Option<Instant>,
    intervals: Vec<f64>,
    draws: Vec<Duration>,
}

impl FrameLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// A frame finished drawing at `end`, after `draw` of work.
    pub fn record(&mut self, end: Instant, draw: Duration) {
        if let Some(last) = self.last_end {
            self.intervals.push((end - last).as_secs_f64() * 1000.0);
        }
        self.last_end = Some(end);
        self.draws.push(draw);
    }

    /// Nothing moves until the next frame: do not count the wait.
    pub fn pause(&mut self) {
        self.last_end = None;
    }

    pub fn len(&self) -> usize {
        self.draws.len()
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn summary(&self) -> FrameSummary {
        let intervals = &self.intervals;
        let draws: Vec<f64> = self.draws.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
        let span: f64 = intervals.iter().sum::<f64>() / 1000.0;
        FrameSummary {
            frames: self.draws.len(),
            fps: if span > 0.0 { intervals.len() as f64 / span } else { 0.0 },
            interval_p50: percentile(intervals, 50.0),
            interval_p95: percentile(intervals, 95.0),
            interval_p99: percentile(intervals, 99.0),
            draw_p50: percentile(&draws, 50.0),
            draw_p95: percentile(&draws, 95.0),
            // A frame that took more than two refreshes of a 60 Hz screen is
            // one the eye catches as a stutter.
            janks: intervals.iter().filter(|&&ms| ms > 33.4).count(),
        }
    }
}

/// The numbers of a [`FrameLog`]. Times in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameSummary {
    pub frames: usize,
    /// Frames per second over the scene.
    pub fps: f64,
    /// Time between the ends of consecutive frames.
    pub interval_p50: f64,
    pub interval_p95: f64,
    pub interval_p99: f64,
    /// Time spent drawing a frame (CPU side, up to presenting it).
    pub draw_p50: f64,
    pub draw_p95: f64,
    /// Frames that came more than 33 ms after the previous one.
    pub janks: usize,
}

impl FrameSummary {
    /// "58 fps · p95 18,2 ms · 2 tirones", or the English version.
    pub fn line(&self, spanish: bool) -> String {
        if self.frames < 2 {
            return if spanish { "sin cuadros".into() } else { "no frames".into() };
        }
        let ms = |v: f64| decimal(v, 1, spanish);
        if spanish {
            format!(
                "{:.0} fps · cuadro p95 {} ms · dibujo p50 {} ms · {} tirones",
                self.fps,
                ms(self.interval_p95),
                ms(self.draw_p50),
                self.janks
            )
        } else {
            format!(
                "{:.0} fps · frame p95 {} ms · draw p50 {} ms · {} janks",
                self.fps,
                ms(self.interval_p95),
                ms(self.draw_p50),
                self.janks
            )
        }
    }
}

/// The `p`th percentile of `values` (nearest rank), 0 when empty.
pub fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = ((p / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted[rank.min(sorted.len()) - 1]
}

/// `value` with `places` decimals, with a decimal comma in Spanish.
pub fn decimal(value: f64, places: usize, spanish: bool) -> String {
    let s = format!("{value:.places$}");
    if spanish { s.replace('.', ",") } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_by_nearest_rank() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&values, 50.0), 50.0);
        assert_eq!(percentile(&values, 95.0), 95.0);
        assert_eq!(percentile(&values, 100.0), 100.0);
        assert_eq!(percentile(&[], 50.0), 0.0);
        assert_eq!(percentile(&[7.0], 95.0), 7.0);
    }

    #[test]
    fn summary_of_steady_frames_with_one_stutter() {
        let start = Instant::now();
        let mut log = FrameLog::new();
        let mut t = start;
        for i in 0..61 {
            log.record(t, Duration::from_millis(4));
            t += Duration::from_micros(if i == 30 { 50_000 } else { 16_667 });
        }
        let s = log.summary();
        assert_eq!(s.frames, 61);
        assert_eq!(s.janks, 1);
        assert!((s.interval_p50 - 16.667).abs() < 0.01);
        assert!((s.draw_p95 - 4.0).abs() < 1e-9);
        assert!(s.fps > 50.0 && s.fps < 60.0, "{}", s.fps);
        assert!(s.line(true).contains("1 tirones"));
    }

    #[test]
    fn pauses_are_not_stutters() {
        let start = Instant::now();
        let mut log = FrameLog::new();
        for i in 0..10 {
            log.record(start + Duration::from_millis(16 * i), Duration::from_millis(2));
        }
        log.pause();
        for i in 0..10 {
            log.record(start + Duration::from_millis(5000 + 16 * i), Duration::from_millis(2));
        }
        let s = log.summary();
        assert_eq!(s.frames, 20);
        assert_eq!(s.janks, 0);
        assert!((s.fps - 62.5).abs() < 0.1, "{}", s.fps);
    }

    #[test]
    fn decimal_comma() {
        assert_eq!(decimal(18.25, 1, true), "18,2");
        assert_eq!(decimal(18.26, 1, false), "18.3");
    }
}
