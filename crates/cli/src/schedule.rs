//! Scheduled runs (`/schedule`): prompts that run on their own — the Jira
//! day every morning, the tests every night. Stored per project in
//! `.dcode-ai/schedules.json`; each run is a background session
//! (`dcode-ai run`), so it shows up in `/resume`.
//!
//! When: `daily 09:00`, `weekdays 09:00`, `mon 18:30` (or `monday`),
//! `every 30m` / `every 2h`, or a cron expression (`0 9 * * 1-5`). Times are
//! local.

use std::path::{Path, PathBuf};

use jiff::civil::{Date, Time as NaiveTime, Weekday};
use jiff::{SignedDuration as Duration, Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

/// When a schedule runs.
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    Daily(NaiveTime),
    Weekdays(NaiveTime),
    Weekly(Weekday, NaiveTime),
    Every(Duration),
    Cron(Cron),
}

/// A five-field cron expression: minute hour day-of-month month day-of-week.
#[derive(Debug, Clone, PartialEq)]
pub struct Cron {
    minutes: Vec<u32>,
    hours: Vec<u32>,
    days: Vec<u32>,
    months: Vec<u32>,
    weekdays: Vec<u32>,
    /// Day-of-month and day-of-week both restricted: either matches (cron's rule).
    either_day: bool,
}

fn parse_field(f: &str, lo: u32, hi: u32) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for part in f.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().ok().filter(|s| *s > 0)?),
            None => (part, 1),
        };
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().ok()?, b.parse().ok()?)
        } else {
            let v: u32 = range.parse().ok()?;
            (v, if part.contains('/') { hi } else { v })
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        out.extend((a..=b).step_by(step as usize));
    }
    out.sort_unstable();
    out.dedup();
    (!out.is_empty()).then_some(out)
}

impl Cron {
    pub fn parse(s: &str) -> Option<Self> {
        let f: Vec<&str> = s.split_whitespace().collect();
        if f.len() != 5 {
            return None;
        }
        // Sunday may be written 7.
        let mut weekdays = parse_field(f[4], 0, 7)?;
        if weekdays.contains(&7) {
            weekdays.retain(|d| *d != 7);
            weekdays.push(0);
            weekdays.sort_unstable();
            weekdays.dedup();
        }
        Some(Self {
            minutes: parse_field(f[0], 0, 59)?,
            hours: parse_field(f[1], 0, 23)?,
            days: parse_field(f[2], 1, 31)?,
            months: parse_field(f[3], 1, 12)?,
            weekdays,
            either_day: f[2] != "*" && f[4] != "*",
        })
    }

    fn day_matches(&self, t: &ZonedDateTime) -> bool {
        let dom = self.days.contains(&(t.day() as u32));
        let dow = self
            .weekdays
            .contains(&(t.weekday().to_sunday_zero_offset() as u32));
        if self.either_day {
            dom || dow
        } else {
            dom && dow
        }
    }

    /// The first matching minute after `from`.
    fn next_after(&self, from: &ZonedDateTime) -> Option<ZonedDateTime> {
        let mut t = from
            .checked_add(Duration::from_mins(1))
            .ok()?
            .with()
            .second(0)
            .subsec_nanosecond(0)
            .build()
            .ok()?;
        // A year of minutes at most (cron expressions that never match stop).
        for _ in 0..(366 * 24 * 60) {
            let month = self.months.contains(&(t.month() as u32));
            let hour = self.hours.contains(&(t.hour() as u32));
            if month && self.day_matches(&t) && hour && self.minutes.contains(&(t.minute() as u32))
            {
                return Some(t);
            }
            // Jump whole hours or days when they can't match.
            t = if !month || !self.day_matches(&t) {
                t.tomorrow().ok()?.start_of_day().ok()?
            } else if !hour {
                t.checked_add(Duration::from_hours(1))
                    .ok()?
                    .with()
                    .minute(0)
                    .build()
                    .ok()?
            } else {
                t.checked_add(Duration::from_mins(1)).ok()?
            };
        }
        None
    }
}

fn parse_time(s: &str) -> Option<NaiveTime> {
    let s = s.trim().to_ascii_lowercase();
    let (s, pm, am) = if let Some(x) = s.strip_suffix("pm") {
        (x.trim().to_string(), true, false)
    } else if let Some(x) = s.strip_suffix("am") {
        (x.trim().to_string(), false, true)
    } else {
        (s, false, false)
    };
    let (h, m) = match s.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None => (s.parse::<u32>().ok()?, 0),
    };
    let h = match (pm, am) {
        (true, _) if h < 12 => h + 12,
        (_, true) if h == 12 => 0,
        _ => h,
    };
    if h > 23 || m > 59 {
        return None;
    }
    NaiveTime::new(h as i8, m as i8, 0, 0).ok()
}

fn parse_weekday(s: &str) -> Option<Weekday> {
    Some(match s.to_ascii_lowercase().get(..3)? {
        "mon" => Weekday::Monday,
        "tue" => Weekday::Tuesday,
        "wed" => Weekday::Wednesday,
        "thu" => Weekday::Thursday,
        "fri" => Weekday::Friday,
        "sat" => Weekday::Saturday,
        "sun" => Weekday::Sunday,
        _ => return None,
    })
}

impl When {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Some(c) = Cron::parse(s) {
            return Some(When::Cron(c));
        }
        let words: Vec<&str> = s.split_whitespace().collect();
        match words.as_slice() {
            ["every", n] => {
                let n = n.to_ascii_lowercase();
                let (num, unit) = n.split_at(n.find(|c: char| !c.is_ascii_digit())?);
                let v: i64 = num.parse().ok().filter(|v| *v > 0)?;
                let d = match unit {
                    "m" | "min" | "mins" => Duration::from_mins(v),
                    "h" | "hr" | "hour" | "hours" => Duration::from_hours(v),
                    "d" | "day" | "days" => Duration::from_hours(24 * v),
                    _ => return None,
                };
                (d >= Duration::from_mins(5)).then_some(When::Every(d))
            }
            ["daily", t] | ["every", "day", t] => Some(When::Daily(parse_time(t)?)),
            ["weekdays", t] => Some(When::Weekdays(parse_time(t)?)),
            [day, t] => Some(When::Weekly(parse_weekday(day)?, parse_time(t)?)),
            _ => None,
        }
    }

    /// The next run after `from`.
    pub fn next_after(&self, from: &ZonedDateTime) -> Option<ZonedDateTime> {
        let at = |date: Date, t: NaiveTime| {
            date.to_datetime(t)
                .to_zoned_datetime(from.time_zone().clone())
                .ok()
        };
        match self {
            When::Every(d) => from.checked_add(*d).ok(),
            When::Cron(c) => c.next_after(from),
            When::Daily(t) | When::Weekdays(t) | When::Weekly(_, t) => {
                let mut date = from.date();
                for _ in 0..8 {
                    let ok = match self {
                        When::Weekdays(_) => {
                            !matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday)
                        }
                        When::Weekly(w, _) => date.weekday() == *w,
                        _ => true,
                    };
                    if ok
                        && let Some(dt) = at(date, *t)
                        && dt > *from
                    {
                        return Some(dt);
                    }
                    date = date.tomorrow().ok()?;
                }
                None
            }
        }
    }
}

/// One scheduled prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: u32,
    /// As written (`weekdays 09:00`).
    pub when: String,
    pub prompt: String,
    /// `plan` (read-only, the default) or `auto` (runs commands and edits;
    /// deletions and risky commands are still refused).
    #[serde(default = "plan")]
    pub mode: String,
    #[serde(default)]
    pub paused: bool,
    /// Instants. Older files wrote local times with an offset
    /// (`2026-11-17T07:00:00+05:30`); they still read as the same instant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<Timestamp>,
    /// The last run's session, for `/resume`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_session: Option<String>,
}

/// `Mon 17 Nov 07:00`, in local time.
pub fn local_time(t: Timestamp) -> String {
    t.to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%a %d %b %H:%M")
        .to_string()
}

fn plan() -> String {
    "plan".into()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Schedules {
    #[serde(default)]
    pub items: Vec<Schedule>,
}

pub fn path(ws: &Path) -> PathBuf {
    ws.join(".dcode-ai").join("schedules.json")
}

impl Schedules {
    pub fn load(ws: &Path) -> Self {
        std::fs::read_to_string(path(ws))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, ws: &Path) -> std::io::Result<()> {
        let p = path(ws);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(
            p,
            serde_json::to_string_pretty(self).map_err(std::io::Error::other)?,
        )
    }

    /// Adds one; its id, or why `when` doesn't read.
    pub fn add(
        &mut self,
        when: &str,
        prompt: &str,
        mode: &str,
        now: &ZonedDateTime,
    ) -> Result<u32, String> {
        let w = When::parse(when).ok_or_else(|| {
            format!("can't read “{when}” — daily 09:00 · weekdays 9am · mon 18:30 · every 2h · or cron like 0 9 * * 1-5")
        })?;
        let id = self.items.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.items.push(Schedule {
            id,
            when: when.trim().to_string(),
            prompt: prompt.trim().to_string(),
            mode: mode.to_string(),
            paused: false,
            next_run: w.next_after(now).map(|t| t.timestamp()),
            last_run: None,
            last_session: None,
        });
        Ok(id)
    }

    /// The schedules due at `now` (not paused, next run reached). A run
    /// missed while dcode-ai was closed counts once, not once per miss.
    pub fn due(&self, now: &ZonedDateTime) -> Vec<u32> {
        let now = now.timestamp();
        self.items
            .iter()
            .filter(|s| !s.paused && s.next_run.is_some_and(|n| n <= now))
            .map(|s| s.id)
            .collect()
    }

    /// Record that `id` started now; its next run is the next one after now.
    pub fn started(&mut self, id: u32, session: &str, now: &ZonedDateTime) {
        if let Some(s) = self.items.iter_mut().find(|s| s.id == id) {
            s.last_run = Some(now.timestamp());
            s.last_session = Some(session.to_string());
            s.next_run = When::parse(&s.when)
                .and_then(|w| w.next_after(now))
                .map(|t| t.timestamp());
        }
    }
}

/// Starts a scheduled run: a background `dcode-ai run` session in `ws` —
/// in a worktree of its own when it may change files (`--auto`) and `ws`
/// is a git repository, so your checkout is never touched. Returns its
/// session id, the process and the worktree's branch.
pub fn launch(
    ws: &Path,
    s: &Schedule,
) -> std::io::Result<(String, std::process::Child, Option<String>)> {
    let session_id = format!("session-{}", jiff::Timestamp::now().as_millisecond());
    let sessions = ws.join(".dcode-ai").join("sessions");
    std::fs::create_dir_all(&sessions)?;
    let log = std::fs::File::create(sessions.join(format!("{session_id}.spawn.log")))?;
    let err = log.try_clone()?;
    let prompt = format!(
        "(Scheduled run #{} — {}. Nobody is watching: finish on your own and end with a short summary.)\n\n{}",
        s.id, s.when, s.prompt
    );
    let mode = if s.mode == "auto" { "auto" } else { "plan" };
    let mut dir = ws.to_path_buf();
    let mut branch = None;
    if mode == "auto" {
        let mgr = dcode_ai_runtime::worktree::WorktreeManager::new(ws);
        if mgr.is_git_repo()
            && let Ok(info) = mgr.create_worktree(&session_id)
        {
            dir = info.worktree_path;
            branch = Some(info.branch_name);
        }
    }
    let child = std::process::Command::new(std::env::current_exe()?)
        .current_dir(&dir)
        .env("DCODE_AI_HISTORY_DIR", &sessions)
        .args([
            "run",
            "--prompt",
            &prompt,
            "--stream",
            "ndjson",
            "--session-id",
            &session_id,
        ])
        .args(["--permission-mode", mode, "--unattended"])
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(err)
        .spawn()?;
    Ok((session_id, child, branch))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(y: i16, m: i8, d: i8, h: i8, min: i8) -> ZonedDateTime {
        jiff::civil::date(y, m, d)
            .at(h, min, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .unwrap()
    }

    #[test]
    fn plain_forms() {
        // 2026-11-13 is a Friday.
        let fri_10 = local(2026, 11, 13, 10, 0);
        let w = When::parse("weekdays 09:00").unwrap();
        assert_eq!(
            w.next_after(&fri_10),
            Some(local(2026, 11, 16, 9, 0)),
            "over the weekend to Monday"
        );
        assert_eq!(
            When::parse("daily 9am").unwrap().next_after(&fri_10),
            Some(local(2026, 11, 14, 9, 0))
        );
        assert_eq!(
            When::parse("daily 6:30pm").unwrap().next_after(&fri_10),
            Some(local(2026, 11, 13, 18, 30))
        );
        assert_eq!(
            When::parse("mon 18:30").unwrap().next_after(&fri_10),
            Some(local(2026, 11, 16, 18, 30))
        );
        assert_eq!(
            When::parse("every 2h").unwrap().next_after(&fri_10),
            Some(local(2026, 11, 13, 12, 0))
        );
        assert!(When::parse("every 1m").is_none(), "too often");
        assert!(When::parse("sometimes").is_none());
    }

    #[test]
    fn cron_expressions() {
        let fri_10 = local(2026, 11, 13, 10, 0);
        let c = When::parse("0 9 * * 1-5").unwrap();
        assert_eq!(c.next_after(&fri_10), Some(local(2026, 11, 16, 9, 0)));
        let every15 = When::parse("*/15 * * * *").unwrap();
        assert_eq!(
            every15.next_after(&fri_10),
            Some(local(2026, 11, 13, 10, 15))
        );
        let first_of_month = When::parse("30 8 1 * *").unwrap();
        assert_eq!(
            first_of_month.next_after(&fri_10),
            Some(local(2026, 12, 1, 8, 30))
        );
        assert!(Cron::parse("61 * * * *").is_none());
    }

    #[test]
    fn missed_runs_count_once_and_move_on() {
        let mut s = Schedules::default();
        let mon_8 = local(2026, 11, 16, 8, 0);
        let id = s
            .add(
                "daily 07:00",
                "summarize",
                "plan",
                &local(2026, 11, 12, 8, 0),
            )
            .unwrap();
        // Closed for days: due once.
        assert_eq!(s.due(&mon_8), vec![id]);
        s.started(id, "session-1", &mon_8);
        assert!(s.due(&mon_8).is_empty());
        assert_eq!(
            s.items[0].next_run,
            Some(local(2026, 11, 17, 7, 0).timestamp())
        );
        s.items[0].paused = true;
        assert!(s.due(&local(2026, 11, 18, 8, 0)).is_empty());
    }

    #[test]
    fn store_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Schedules::default();
        s.add(
            "weekdays 09:00",
            "jira today",
            "plan",
            &ZonedDateTime::now(),
        )
        .unwrap();
        s.save(dir.path()).unwrap();
        assert_eq!(Schedules::load(dir.path()), s);
    }

    #[test]
    fn reads_times_written_before_jiff() {
        // chrono wrote local times with their offset.
        let old = r#"{"items":[{"id":1,"when":"daily 07:00","prompt":"p",
            "next_run":"2026-11-17T07:00:00+05:30","last_run":"2026-11-16T07:00:03.120+05:30"}]}"#;
        let s: Schedules = serde_json::from_str(old).unwrap();
        assert_eq!(
            s.items[0].next_run,
            Some("2026-11-17T01:30:00Z".parse().unwrap())
        );
        assert!(s.items[0].last_run.is_some());
    }
}
