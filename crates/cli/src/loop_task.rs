//! `/loop`: run a prompt again and again inside the session — every fixed
//! interval, or when the model says to check next.

use std::time::{Duration, Instant};

/// Shortest and longest fixed interval.
const MIN_EVERY: Duration = Duration::from_secs(30);
const MAX_EVERY: Duration = Duration::from_secs(24 * 3600);
/// Bounds for a self-paced loop's next run, and its default.
const MIN_PACED: Duration = Duration::from_secs(60);
const MAX_PACED: Duration = Duration::from_secs(3600);
const DEFAULT_PACED: Duration = Duration::from_secs(600);
/// A loop ends by itself after this many runs.
pub const MAX_RUNS: u32 = 50;

#[derive(Debug, Clone)]
pub struct LoopTask {
    pub prompt: String,
    /// `None`: the model picks the next time.
    pub every: Option<Duration>,
    pub next_at: Instant,
    pub runs: u32,
    /// A run was sent and its turn has not been looked at yet.
    pub awaiting_reply: bool,
}

/// `/loop` arguments: `[interval] <prompt>`.
pub fn parse_args(rest: &str) -> Result<(Option<Duration>, String), String> {
    let rest = rest.trim();
    let (first, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    match parse_duration(first) {
        Some(d) if !tail.trim().is_empty() => {
            if d < MIN_EVERY {
                return Err("the shortest interval is 30s".into());
            }
            Ok((Some(d.min(MAX_EVERY)), tail.trim().to_string()))
        }
        Some(_) => Err("usage: /loop [interval] <prompt>".into()),
        None if rest.is_empty() => Err("usage: /loop [interval] <prompt>".into()),
        None => Ok((None, rest.to_string())),
    }
}

/// `30s`, `5m`, `1h`, `1h30m`, `90` (seconds).
pub fn parse_duration(s: &str) -> Option<Duration> {
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if let Ok(n) = s.parse::<u64>() {
        return Some(Duration::from_secs(n));
    }
    let mut total = 0u64;
    let mut num = String::new();
    let mut any = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let n: u64 = num.parse().ok()?;
        num.clear();
        total += n * match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            _ => return None,
        };
        any = true;
    }
    (any && num.is_empty()).then(|| Duration::from_secs(total))
}

pub fn fmt_duration(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 if s.is_multiple_of(60) => format!("{}m", s / 60),
        60..3600 => format!("{}m{:02}s", s / 60, s % 60),
        _ if s.is_multiple_of(3600) => format!("{}h", s / 3600),
        _ => format!("{}h{:02}m", s / 3600, (s % 3600) / 60),
    }
}

impl LoopTask {
    pub fn new(prompt: String, every: Option<Duration>) -> Self {
        Self {
            prompt,
            every,
            next_at: Instant::now(),
            runs: 0,
            awaiting_reply: false,
        }
    }

    /// The first run waits `delay` (one the agent asked for, after its turn).
    pub fn starting_in(mut self, delay: Duration) -> Self {
        self.next_at = Instant::now() + delay;
        self
    }

    /// The message sent for the next run.
    pub fn message(&self) -> String {
        let n = self.runs + 1;
        match self.every {
            Some(d) => format!(
                "{}\n\n(/loop run {n}, every {}. Report briefly what changed since the last run.)",
                self.prompt,
                fmt_duration(d)
            ),
            None => format!(
                "{}\n\n(/loop run {n}. Report briefly what changed since the last run. \
                 End your reply with one line `next check: <duration>` (like 2m, 15m, 1h) \
                 for when to look again, or `loop done` when there is nothing left to watch.)",
                self.prompt
            ),
        }
    }

    pub fn is_due(&self, now: Instant) -> bool {
        !self.awaiting_reply && now >= self.next_at
    }

    /// The run's turn ended with `reply` (the last assistant text). Returns
    /// `false` when the loop is over.
    pub fn after_run(&mut self, reply: &str, now: Instant) -> bool {
        self.awaiting_reply = false;
        self.runs += 1;
        if self.runs >= MAX_RUNS {
            return false;
        }
        let wait = match self.every {
            Some(d) => d,
            None => match paced_reply(reply) {
                Paced::Done => return false,
                Paced::In(d) => d.clamp(MIN_PACED, MAX_PACED),
                Paced::Unsaid => DEFAULT_PACED,
            },
        };
        self.next_at = now + wait;
        true
    }

    /// Footer text: "↻ loop · next 4m".
    pub fn label(&self, now: Instant) -> String {
        if self.awaiting_reply {
            return format!("↻ loop · run {}", self.runs + 1);
        }
        let left = self.next_at.saturating_duration_since(now);
        // Whole minutes past a minute, so the footer doesn't tick each second.
        let left = if left.as_secs() >= 60 {
            Duration::from_secs(left.as_secs().div_ceil(60) * 60)
        } else {
            left
        };
        format!("↻ loop · next {}", fmt_duration(left))
    }
}

#[derive(Debug, PartialEq)]
enum Paced {
    In(Duration),
    Done,
    Unsaid,
}

/// The model's `next check: 15m` or `loop done`, from its last lines.
fn paced_reply(reply: &str) -> Paced {
    for line in reply.lines().rev().take(4) {
        let l = line
            .trim()
            .trim_matches(|c: char| c == '`' || c == '*' || c == '_' || c == '.')
            .to_ascii_lowercase();
        if l.contains("loop done") {
            return Paced::Done;
        }
        if let Some(rest) = l.split("next check:").nth(1) {
            let word = rest.split_whitespace().next().unwrap_or_default();
            if let Some(d) = parse_duration(word.trim_matches(|c: char| !c.is_alphanumeric())) {
                return Paced::In(d);
            }
        }
    }
    Paced::Unsaid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_and_durations() {
        assert_eq!(parse_duration("90"), Some(Duration::from_secs(90)));
        assert_eq!(parse_duration("1h30m"), Some(Duration::from_secs(5400)));
        assert_eq!(parse_duration("check"), None);
        assert_eq!(parse_duration("5x"), None);
        assert_eq!(parse_duration("5m3"), None);
        let (every, prompt) = parse_args("5m check CI on main").unwrap();
        assert_eq!(every, Some(Duration::from_secs(300)));
        assert_eq!(prompt, "check CI on main");
        let (every, prompt) = parse_args("check the deploy").unwrap();
        assert_eq!((every, prompt.as_str()), (None, "check the deploy"));
        assert!(parse_args("10s check").is_err());
        assert!(parse_args("5m").is_err());
        assert!(parse_args("").is_err());
        assert_eq!(fmt_duration(Duration::from_secs(5400)), "1h30m");
        assert_eq!(fmt_duration(Duration::from_secs(300)), "5m");
    }

    #[test]
    fn a_fixed_loop_waits_its_interval() {
        let mut t = LoopTask::new("check".into(), Some(Duration::from_secs(300)));
        let now = Instant::now();
        assert!(t.is_due(now));
        assert!(t.message().contains("every 5m"));
        t.awaiting_reply = true;
        assert!(!t.is_due(now));
        assert!(t.after_run("loop done", now));
        assert_eq!(t.runs, 1);
        assert!(!t.is_due(now + Duration::from_secs(299)));
        assert!(t.is_due(now + Duration::from_secs(300)));
        assert_eq!(t.label(now), "↻ loop · next 5m");
    }

    #[test]
    fn a_paced_loop_follows_the_model() {
        let now = Instant::now();
        let mut t = LoopTask::new("watch CI".into(), None);
        assert!(t.message().contains("next check:"));
        assert!(t.after_run("Still running.\n\n**Next check: 15m**", now));
        assert_eq!(t.next_at, now + Duration::from_secs(900));
        // Clamped, and a default when it says nothing.
        assert!(t.after_run("next check: 10s", now));
        assert_eq!(t.next_at, now + MIN_PACED);
        assert!(t.after_run("no idea", now));
        assert_eq!(t.next_at, now + DEFAULT_PACED);
        assert!(!t.after_run("All green.\n`loop done`", now));
    }

    #[test]
    fn it_ends_after_max_runs() {
        let now = Instant::now();
        let mut t = LoopTask::new("x".into(), Some(Duration::from_secs(60)));
        t.runs = MAX_RUNS - 1;
        assert!(!t.after_run("", now));
    }
}
