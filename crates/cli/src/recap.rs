//! `/recap`: what you and the agent did today (sessions, commits, lines
//! changed, tokens and cost) and all-time numbers.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// Today's numbers.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Day {
    pub sessions: usize,
    pub requests: usize,
    pub commits: usize,
    pub added: usize,
    pub removed: usize,
    pub files: usize,
    pub tokens: u64,
    pub cost: f64,
}

/// All-time numbers.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Totals {
    /// Days in a row (up to today) with dcode-ai used.
    pub streak: usize,
    pub commits: usize,
    /// Commits whose subject says it fixed something.
    pub fixes: usize,
    pub days: usize,
}

fn git(ws: &Path, args: &[&str]) -> String {
    Command::new("git")
        .current_dir(ws)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn me(ws: &Path) -> String {
    git(ws, &["config", "user.email"]).trim().to_string()
}

/// Local dates (`YYYY-MM-DD`) of each usage-log entry, with its tokens,
/// cost and session.
fn usage() -> Vec<(String, u64, f64, String)> {
    let Some(f) = dcode_ai_common::config::dcode_ai_home_dir().map(|d| d.join("usage.jsonl"))
    else {
        return Vec::new();
    };
    std::fs::read_to_string(f)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).ok()?;
            let at = v["at"].as_str()?.parse::<jiff::Timestamp>().ok()?;
            Some((
                at.to_zoned_datetime(jiff::tz::TimeZone::system())
                    .strftime("%Y-%m-%d")
                    .to_string(),
                v["tokens"].as_u64().unwrap_or(0),
                v["cost_usd"].as_f64().unwrap_or(0.0),
                v["session"].as_str().unwrap_or("").to_string(),
            ))
        })
        .collect()
}

/// Days in a row ending today (or yesterday, when today has nothing yet).
pub fn streak(days: &BTreeSet<String>, today: jiff::civil::Date) -> usize {
    let has = |d: jiff::civil::Date| days.contains(&d.strftime("%Y-%m-%d").to_string());
    let mut d = if has(today) {
        today
    } else {
        today.yesterday().expect("a day before today")
    };
    let mut n = 0;
    while has(d) {
        n += 1;
        d = d.yesterday().expect("a day before this one");
    }
    n
}

pub fn today(ws: &Path) -> Day {
    let date = jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string();
    let entries: Vec<_> = usage().into_iter().filter(|e| e.0 == date).collect();
    let sessions: BTreeSet<&String> = entries.iter().map(|e| &e.3).collect();
    let author = me(ws);
    let author_arg = format!("--author={author}");
    let mut args = vec![
        "log",
        "--since=midnight",
        "--no-merges",
        "--pretty=format:%H",
    ];
    if !author.is_empty() {
        args.push(&author_arg);
    }
    let commits = git(ws, &args).lines().filter(|l| !l.is_empty()).count();
    let mut stat_args = vec![
        "log",
        "--since=midnight",
        "--no-merges",
        "--numstat",
        "--pretty=format:",
    ];
    if !author.is_empty() {
        stat_args.push(&author_arg);
    }
    let (mut added, mut removed) = (0, 0);
    let mut files = BTreeSet::new();
    for l in git(ws, &stat_args).lines() {
        let mut p = l.split('\t');
        if let (Some(a), Some(r), Some(f)) = (p.next(), p.next(), p.next()) {
            added += a.parse::<usize>().unwrap_or(0);
            removed += r.parse::<usize>().unwrap_or(0);
            files.insert(f.to_string());
        }
    }
    Day {
        sessions: sessions.len(),
        requests: entries.len(),
        commits,
        added,
        removed,
        files: files.len(),
        tokens: entries.iter().map(|e| e.1).sum(),
        // An empty sum is -0.
        cost: entries.iter().map(|e| e.2).sum::<f64>() + 0.0,
    }
}

pub fn totals(ws: &Path) -> Totals {
    let days: BTreeSet<String> = usage().into_iter().map(|e| e.0).collect();
    let author = me(ws);
    let author_arg = format!("--author={author}");
    let mut args = vec!["log", "--no-merges", "--pretty=format:%s"];
    if !author.is_empty() {
        args.push(&author_arg);
    }
    let subjects = git(ws, &args);
    let fix = |s: &str| {
        let s = s.to_ascii_lowercase();
        s.starts_with("fix") || s.contains(" fix") || s.contains("bug") || s.contains("fixed")
    };
    Totals {
        streak: streak(&days, jiff::ZonedDateTime::now().date()),
        commits: subjects.lines().filter(|l| !l.is_empty()).count(),
        fixes: subjects.lines().filter(|l| fix(l)).count(),
        days: days.len(),
    }
}

fn compact(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.1}k", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// Lines for the transcript.
pub fn lines(d: &Day, t: &Totals) -> Vec<String> {
    vec![
        format!(
            "today: {} session(s), {} request(s), {} commit(s), +{} −{} lines in {} file(s), {} tokens, ${:.2}",
            d.sessions,
            d.requests,
            d.commits,
            d.added,
            d.removed,
            d.files,
            compact(d.tokens),
            d.cost
        ),
        format!(
            "all time: {}-day streak, {} commits, {} bugs closed, {} days with dcode-ai",
            t.streak, t.commits, t.fixes, t.days
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaks_count_days_in_a_row() {
        let days: BTreeSet<String> = ["2026-11-15", "2026-11-16", "2026-11-17", "2026-11-10"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let d = |s: &str| s.parse::<jiff::civil::Date>().unwrap();
        assert_eq!(streak(&days, d("2026-11-17")), 3);
        // Nothing yet today: yesterday's streak still counts.
        assert_eq!(streak(&days, d("2026-11-18")), 3);
        assert_eq!(streak(&days, d("2026-11-20")), 0);
    }
}
