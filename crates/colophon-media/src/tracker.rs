//! What the system was last told of the playback, to tell it again only
//! when that is no longer true. The systems move a playing position on by
//! themselves, at the speed they were given, so the player's four positions
//! a second are news only when they are not where the system has it.

use std::mem::discriminant;
use std::time::{Duration, Instant};

use crate::{Playback, PlaybackUpdate};

/// How far the position may be from where the system has it before it is
/// told again: more than the player's progress events and the sound
/// device's buffers make it wobble, less than a skip.
const TOLERANCE: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy)]
struct Known {
    playback: Playback,
    speed: f32,
    at: Instant,
}

impl Known {
    /// Where the playback is at `now`, moved on if it plays.
    fn at(&self, now: Instant) -> Playback {
        match self.playback {
            Playback::Playing { position } => {
                let elapsed = now.saturating_duration_since(self.at).mul_f64(f64::from(self.speed));
                Playback::Playing { position: position + elapsed }
            }
            other => other,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Tracker {
    /// What the system was last told.
    told: Option<Known>,
    /// What the app said last.
    latest: Option<Known>,
}

impl Tracker {
    /// Takes the app's latest playback, and says what is news in it.
    pub(crate) fn update(&mut self, playback: Playback, speed: f32, now: Instant) -> PlaybackUpdate {
        let known = Known { playback, speed, at: now };
        let (state_changed, jumped) = match self.told {
            None => (true, false),
            Some(told) => {
                let state_changed =
                    discriminant(&told.playback) != discriminant(&playback) || told.speed != speed;
                let expected = told.at(now).position();
                let jumped = match (expected, playback.position()) {
                    (Some(expected), Some(position)) => expected.abs_diff(position) > TOLERANCE,
                    _ => false,
                };
                (state_changed, jumped)
            }
        };
        if state_changed || jumped {
            self.told = Some(known);
        }
        self.latest = Some(known);
        PlaybackUpdate { playback, speed, state_changed, jumped }
    }

    /// Where the playback is at `now`, from what the app said last.
    pub(crate) fn current(&self, now: Instant) -> Option<Playback> {
        self.latest.map(|known| known.at(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    fn playing(s: f64) -> Playback {
        Playback::Playing { position: secs(s) }
    }

    fn paused(s: f64) -> Playback {
        Playback::Paused { position: secs(s) }
    }

    /// (state changed, jumped) for each playback, at its time.
    fn news(speed: f32, steps: &[(f64, Playback)]) -> Vec<(bool, bool)> {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        steps
            .iter()
            .map(|&(at, playback)| {
                let update = tracker.update(playback, speed, start + secs(at));
                (update.state_changed, update.jumped)
            })
            .collect()
    }

    #[test]
    fn steady_playing_is_no_news() {
        let steps: Vec<_> =
            (0..40).map(|i| (f64::from(i) * 0.25, playing(10.0 + f64::from(i) * 0.25))).collect();
        let news = news(1.0, &steps);
        assert_eq!(news[0], (true, false));
        assert!(news[1..].iter().all(|n| *n == (false, false)), "{news:?}");
    }

    #[test]
    fn playing_moves_at_the_speed() {
        // At 2×, ten seconds of the clock are twenty of the book.
        assert_eq!(news(2.0, &[(0.0, playing(0.0)), (10.0, playing(20.0))]), [(true, false), (false, false)]);
        assert_eq!(news(1.0, &[(0.0, playing(0.0)), (10.0, playing(20.0))]), [(true, false), (false, true)]);
    }

    #[test]
    fn seeks_and_chapters_jump() {
        let steps =
            [(0.0, playing(100.0)), (1.0, playing(131.0)), (2.0, playing(132.0)), (3.0, playing(0.2))];
        assert_eq!(news(1.0, &steps), [(true, false), (false, true), (false, false), (false, true)]);
    }

    #[test]
    fn small_wobbles_add_up_to_a_jump() {
        // Each step is a little short of the clock: after the tolerance is
        // used up, the system is told, and the count starts again from there.
        // 0.3 s a step: 1.2 s off at the fourth.
        let steps: Vec<_> = (0..10).map(|i| (f64::from(i), playing(f64::from(i) * 0.7))).collect();
        let jumps: Vec<usize> =
            news(1.0, &steps).iter().enumerate().filter(|(_, n)| n.1).map(|(i, _)| i).collect();
        assert_eq!(jumps, [4, 8]);
    }

    #[test]
    fn pauses_stay_put() {
        let steps = [(0.0, paused(50.0)), (30.0, paused(50.0)), (31.0, playing(50.0)), (60.0, paused(79.0))];
        assert_eq!(news(1.0, &steps), [(true, false), (false, false), (true, false), (true, false)]);
        assert_eq!(news(1.0, &[(0.0, paused(50.0)), (1.0, paused(80.0))]), [(true, false), (false, true)]);
        assert_eq!(
            news(1.0, &[(0.0, playing(5.0)), (1.0, Playback::Stopped)]),
            [(true, false), (true, false)]
        );
    }

    #[test]
    fn current_moves_on_from_the_latest() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.current(start), None);
        tracker.update(playing(10.0), 1.5, start);
        tracker.update(playing(10.4), 1.5, start + secs(0.25));
        assert_eq!(tracker.current(start + secs(2.25)), Some(playing(13.4)));
        tracker.update(paused(12.0), 1.5, start + secs(3.0));
        assert_eq!(tracker.current(start + secs(9.0)), Some(paused(12.0)));
    }
}
