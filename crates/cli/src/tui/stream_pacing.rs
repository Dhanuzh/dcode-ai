//! How fast a streamed reply's finished lines appear (Codex's adaptive
//! chunking). Two gears: **Smooth** shows one waiting line per tick, so text
//! that arrives in big chunks still reads like typing; **CatchUp** shows
//! everything waiting at once when the queue gets deep or old. Hysteresis
//! keeps it from flipping between them.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Enter CatchUp at this many waiting lines…
const ENTER_QUEUE_DEPTH: usize = 8;
/// …or when the oldest has waited this long.
const ENTER_OLDEST_AGE: Duration = Duration::from_millis(120);
/// Leave CatchUp once at most this many wait…
const EXIT_QUEUE_DEPTH: usize = 2;
/// …and the oldest is younger than this,
const EXIT_OLDEST_AGE: Duration = Duration::from_millis(40);
/// …for this long.
const EXIT_HOLD: Duration = Duration::from_millis(250);
/// After leaving, don't re-enter for this long unless it's severe.
const REENTER_HOLD: Duration = Duration::from_millis(250);
const SEVERE_QUEUE_DEPTH: usize = 64;
const SEVERE_OLDEST_AGE: Duration = Duration::from_millis(300);
/// Smooth gear: at most one line per this interval.
pub const SMOOTH_TICK: Duration = Duration::from_millis(33);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gear {
    Smooth,
    CatchUp,
}

/// Pacing for one streamed reply.
#[derive(Debug, Clone)]
pub struct StreamPacer {
    /// Finished source lines shown so far.
    pub shown: usize,
    /// When each finished-but-not-shown line finished, oldest first.
    waiting: VecDeque<Instant>,
    /// Finished lines seen so far (shown + waiting).
    seen: usize,
    gear: Gear,
    /// CatchUp: since when the exit conditions have held.
    calm_since: Option<Instant>,
    /// When CatchUp last ended.
    left_catch_up_at: Option<Instant>,
    last_reveal: Option<Instant>,
}

impl Default for StreamPacer {
    fn default() -> Self {
        Self {
            shown: 0,
            waiting: VecDeque::new(),
            seen: 0,
            gear: Gear::Smooth,
            calm_since: None,
            left_catch_up_at: None,
            last_reveal: None,
        }
    }
}

impl StreamPacer {
    pub fn gear(&self) -> Gear {
        self.gear
    }

    /// `finished`: finished lines in the reply now. Returns whether `shown`
    /// changed.
    pub fn tick(&mut self, finished: usize, now: Instant) -> bool {
        if finished < self.seen {
            // A new reply (or the text was replaced): start over.
            *self = Self::default();
        }
        for _ in self.seen..finished {
            self.waiting.push_back(now);
        }
        self.seen = finished;
        let depth = self.waiting.len();
        if depth == 0 {
            self.gear = Gear::Smooth;
            self.calm_since = None;
            return false;
        }
        let oldest = self.waiting.front().map_or(Duration::ZERO, |t| now - *t);
        match self.gear {
            Gear::Smooth => {
                let severe = depth >= SEVERE_QUEUE_DEPTH || oldest >= SEVERE_OLDEST_AGE;
                let pressured = depth >= ENTER_QUEUE_DEPTH || oldest >= ENTER_OLDEST_AGE;
                let held = self
                    .left_catch_up_at
                    .is_some_and(|t| now - t < REENTER_HOLD);
                if severe || (pressured && !held) {
                    self.gear = Gear::CatchUp;
                    self.calm_since = None;
                }
            }
            Gear::CatchUp => {
                if depth <= EXIT_QUEUE_DEPTH && oldest < EXIT_OLDEST_AGE {
                    let since = *self.calm_since.get_or_insert(now);
                    if now - since >= EXIT_HOLD {
                        self.gear = Gear::Smooth;
                        self.calm_since = None;
                        self.left_catch_up_at = Some(now);
                    }
                } else {
                    self.calm_since = None;
                }
            }
        }
        let n = match self.gear {
            Gear::CatchUp => depth,
            Gear::Smooth => {
                if self.last_reveal.is_some_and(|t| now - t < SMOOTH_TICK) {
                    0
                } else {
                    1
                }
            }
        };
        if n == 0 {
            return false;
        }
        self.waiting.drain(..n);
        self.shown += n;
        self.last_reveal = Some(now);
        true
    }
}

/// Splits a streamed reply into its finished part — the first `lines`
/// finished lines, each ending in `\n` — and the unfinished last line (only
/// when every finished line is shown).
pub fn split_shown(text: &str, lines: usize) -> (&str, Option<&str>) {
    let mut end = 0;
    let mut count = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            if count == lines {
                return (&text[..end], None);
            }
            count += 1;
            end = i + 1;
        }
    }
    let rest = &text[end..];
    (&text[..end], (!rest.is_empty()).then_some(rest))
}

/// Finished lines in `text`.
pub fn finished_lines(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_reveals_one_line_per_tick() {
        let t0 = Instant::now();
        let mut p = StreamPacer::default();
        assert!(p.tick(3, t0));
        assert_eq!(p.shown, 1);
        // Too soon for the next.
        assert!(!p.tick(3, t0 + Duration::from_millis(10)));
        assert!(p.tick(3, t0 + SMOOTH_TICK));
        assert_eq!(p.shown, 2);
        assert_eq!(p.gear(), Gear::Smooth);
    }

    #[test]
    fn a_burst_catches_up_at_once_then_calms_down() {
        let t0 = Instant::now();
        let mut p = StreamPacer::default();
        p.tick(40, t0);
        assert_eq!(p.gear(), Gear::CatchUp);
        assert_eq!(p.shown, 40);
        // Quiet: stays in CatchUp until the hold passes.
        p.tick(40, t0 + Duration::from_millis(100));
        assert_eq!(p.gear(), Gear::Smooth, "empty queue resets to Smooth");
        // Old lines catch up even when few.
        let t1 = t0 + Duration::from_millis(200);
        p.tick(41, t1);
        p.tick(42, t1 + Duration::from_millis(5));
        assert_eq!(p.shown, 41);
        p.tick(42, t1 + Duration::from_millis(400));
        assert_eq!(p.shown, 42);
    }

    #[test]
    fn a_new_reply_starts_over() {
        let t0 = Instant::now();
        let mut p = StreamPacer::default();
        p.tick(2, t0);
        p.tick(0, t0 + Duration::from_millis(50));
        assert_eq!(p.shown, 0);
    }

    #[test]
    fn splits_finished_lines_from_the_unfinished_one() {
        assert_eq!(split_shown("a\nb\nc", 2), ("a\nb\n", Some("c")));
        assert_eq!(split_shown("a\nb\nc", 1), ("a\n", None));
        assert_eq!(split_shown("a\nb\n", 5), ("a\nb\n", None));
        assert_eq!(split_shown("abc", 0), ("", Some("abc")));
        assert_eq!(finished_lines("a\nb\nc"), 2);
    }
}
