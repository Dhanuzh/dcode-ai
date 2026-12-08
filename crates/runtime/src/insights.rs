//! `/insights`: what the agent did across this workspace's sessions, from
//! their event logs — per-tool calls, failures and durations; turns,
//! approvals and errors.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// One tool's numbers.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ToolStats {
    pub calls: u32,
    pub failures: u32,
    /// Milliseconds of each call that has both a start and an end time.
    pub durations_ms: Vec<u64>,
}

impl ToolStats {
    pub fn median_ms(&self) -> Option<u64> {
        let mut d = self.durations_ms.clone();
        if d.is_empty() {
            return None;
        }
        d.sort_unstable();
        Some(d[d.len() / 2])
    }

    pub fn max_ms(&self) -> Option<u64> {
        self.durations_ms.iter().copied().max()
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Insights {
    pub sessions: u32,
    pub turns: u32,
    pub tool_calls: u32,
    pub approvals_asked: u32,
    pub approvals_denied: u32,
    pub errors: u32,
    pub tools: BTreeMap<String, ToolStats>,
    /// The slowest single calls: (ms, tool, a short look at its input).
    pub slowest: Vec<(u64, String, String)>,
}

const KEEP_SLOWEST: usize = 5;

impl Insights {
    /// Add one session's event log (JSON lines of `EventEnvelope`).
    pub fn add_log(&mut self, log: &str) {
        self.sessions += 1;
        // call id → (tool, start ms, input preview)
        let mut open: HashMap<String, (String, Option<i64>, String)> = HashMap::new();
        for line in log.lines() {
            // Cheap filter before parsing: most lines are other events.
            let kind = [
                "\"ToolCallStarted\"",
                "\"ToolCallCompleted\"",
                "\"ApprovalRequested\"",
                "\"ApprovalResolved\"",
                "\"MessageReceived\"",
                "\"Error\"",
            ]
            .into_iter()
            .find(|k| line.contains(k));
            if kind.is_none() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let ts = v
                .get("ts")
                .and_then(|t| t.as_str())
                .and_then(|t| t.parse::<jiff::Timestamp>().ok())
                .map(|t| t.as_millisecond());
            let ev = &v["event"];
            match ev["type"].as_str().unwrap_or_default() {
                "ToolCallStarted" => {
                    let tool = ev["tool"].as_str().unwrap_or("?").to_string();
                    let id = ev["call_id"].as_str().unwrap_or_default().to_string();
                    self.tool_calls += 1;
                    self.tools.entry(tool.clone()).or_default().calls += 1;
                    open.insert(id, (tool, ts, preview(&ev["input"])));
                }
                "ToolCallCompleted" => {
                    let id = ev["call_id"].as_str().unwrap_or_default();
                    let Some((tool, start, input)) = open.remove(id) else {
                        continue;
                    };
                    let stats = self.tools.entry(tool.clone()).or_default();
                    if ev["output"]["success"].as_bool() == Some(false) {
                        stats.failures += 1;
                    }
                    if let (Some(a), Some(b)) = (start, ts)
                        && b >= a
                    {
                        let ms = (b - a) as u64;
                        stats.durations_ms.push(ms);
                        self.note_slow(ms, tool, input);
                    }
                }
                "ApprovalRequested" => self.approvals_asked += 1,
                "ApprovalResolved" if ev["approved"].as_bool() == Some(false) => {
                    self.approvals_denied += 1
                }
                "MessageReceived" if ev["role"].as_str() == Some("user") => self.turns += 1,
                "Error" => self.errors += 1,
                _ => {}
            }
        }
    }

    fn note_slow(&mut self, ms: u64, tool: String, input: String) {
        if self.slowest.len() < KEEP_SLOWEST || self.slowest.last().is_some_and(|s| ms > s.0) {
            self.slowest.push((ms, tool, input));
            self.slowest.sort_by_key(|s| std::cmp::Reverse(s.0));
            self.slowest.truncate(KEEP_SLOWEST);
        }
    }

    /// Every `*.events.jsonl` in `sessions_dir`, or only `only` (a session id).
    pub fn from_dir(sessions_dir: &Path, only: Option<&str>) -> Self {
        let mut me = Self::default();
        let Ok(entries) = std::fs::read_dir(sessions_dir) else {
            return me;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".events.jsonl") else {
                continue;
            };
            if only.is_some_and(|o| o != id) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(e.path()) {
                me.add_log(&text);
            }
        }
        me
    }

    /// The report, for the info modal.
    pub fn lines(&self, scope: &str) -> Vec<String> {
        let mut out = vec![format!(
            "{scope}: {} session{} · {} turn{} · {} tool call{}",
            self.sessions,
            plural(self.sessions),
            self.turns,
            plural(self.turns),
            self.tool_calls,
            plural(self.tool_calls)
        )];
        if self.approvals_asked > 0 || self.errors > 0 {
            out.push(format!(
                "approvals asked {} (denied {}) · errors {}",
                self.approvals_asked, self.approvals_denied, self.errors
            ));
        }
        if self.tools.is_empty() {
            out.push(String::new());
            out.push("No tool calls recorded yet.".into());
            return out;
        }
        out.push(String::new());
        out.push(format!(
            "{:<24} {:>6} {:>8} {:>9} {:>9}",
            "tool", "calls", "failed", "median", "slowest"
        ));
        let mut tools: Vec<(&String, &ToolStats)> = self.tools.iter().collect();
        tools.sort_by(|a, b| b.1.calls.cmp(&a.1.calls).then(a.0.cmp(b.0)));
        for (name, s) in tools.iter().take(15) {
            let failed = if s.failures == 0 {
                "—".to_string()
            } else {
                format!("{}%", (s.failures * 100).div_ceil(s.calls.max(1)))
            };
            out.push(format!(
                "{:<24} {:>6} {:>8} {:>9} {:>9}",
                clip(name, 24),
                s.calls,
                failed,
                s.median_ms().map(duration).unwrap_or_else(|| "—".into()),
                s.max_ms().map(duration).unwrap_or_else(|| "—".into()),
            ));
        }
        if tools.len() > 15 {
            out.push(format!("… {} more tools", tools.len() - 15));
        }
        // Tools that fail often enough to look at.
        let flaky: Vec<String> = tools
            .iter()
            .filter(|(_, s)| s.calls >= 5 && s.failures * 4 >= s.calls)
            .map(|(n, s)| format!("{n} ({}/{})", s.failures, s.calls))
            .collect();
        if !flaky.is_empty() {
            out.push(String::new());
            out.push(format!(
                "Fails a quarter of the time or more: {}",
                flaky.join(", ")
            ));
        }
        if !self.slowest.is_empty() {
            out.push(String::new());
            out.push("Slowest calls:".into());
            for (ms, tool, input) in &self.slowest {
                out.push(format!("  {:>8}  {tool}  {input}", duration(*ms)));
            }
        }
        out
    }
}

fn plural(n: u32) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max - 1).collect();
        t.push('…');
        t
    }
}

/// A one-line look at a tool's input: its command, path or pattern.
fn preview(input: &serde_json::Value) -> String {
    let pick = [
        "command",
        "path",
        "file_path",
        "pattern",
        "query",
        "url",
        "task",
    ]
    .iter()
    .find_map(|k| input.get(*k).and_then(|v| v.as_str()))
    .map(str::to_string)
    .unwrap_or_default();
    clip(pick.lines().next().unwrap_or_default(), 60)
}

pub fn duration(ms: u64) -> String {
    match ms {
        0..1_000 => format!("{ms}ms"),
        1_000..60_000 => format!("{:.1}s", ms as f64 / 1000.0),
        _ => format!("{}m{:02}s", ms / 60_000, (ms / 1000) % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(ts: &str, event: serde_json::Value) -> String {
        serde_json::json!({"schema_version":1,"id":1,"ts":ts,"event":event}).to_string()
    }

    #[test]
    fn counts_calls_failures_and_durations() {
        let log = [
            line(
                "2026-12-08T10:00:00Z",
                serde_json::json!({"type":"MessageReceived","role":"user","content":"go"}),
            ),
            line(
                "2026-12-08T10:00:01Z",
                serde_json::json!({"type":"ToolCallStarted","call_id":"a","tool":"bash","input":{"command":"cargo test\nmore"}}),
            ),
            line(
                "2026-12-08T10:01:31Z",
                serde_json::json!({"type":"ToolCallCompleted","call_id":"a","output":{"call_id":"a","success":false,"output":""}}),
            ),
            line(
                "2026-12-08T10:01:32Z",
                serde_json::json!({"type":"ToolCallStarted","call_id":"b","tool":"read_file","input":{"path":"a.rs"}}),
            ),
            line(
                "2026-12-08T10:01:32.250Z",
                serde_json::json!({"type":"ToolCallCompleted","call_id":"b","output":{"call_id":"b","success":true,"output":"x"}}),
            ),
            line(
                "2026-12-08T10:01:33Z",
                serde_json::json!({"type":"ApprovalResolved","call_id":"c","approved":false}),
            ),
            "not json".to_string(),
        ]
        .join("\n");
        let mut i = Insights::default();
        i.add_log(&log);
        assert_eq!((i.sessions, i.turns, i.tool_calls), (1, 1, 2));
        assert_eq!(i.approvals_denied, 1);
        let bash = &i.tools["bash"];
        assert_eq!((bash.calls, bash.failures), (1, 1));
        assert_eq!(bash.median_ms(), Some(90_000));
        assert_eq!(i.tools["read_file"].max_ms(), Some(250));
        assert_eq!(i.slowest[0].1, "bash");
        assert_eq!(i.slowest[0].2, "cargo test");
        let text = i.lines("This workspace").join("\n");
        assert!(text.contains("1 session · 1 turn · 2 tool calls"), "{text}");
        assert!(text.contains("1m30s"), "{text}");
        assert!(text.contains("250ms"), "{text}");
        assert!(text.contains("100%"), "{text}");
    }

    #[test]
    fn reads_a_sessions_folder() {
        let dir = tempfile::tempdir().unwrap();
        let ev = line(
            "2026-12-08T10:00:00Z",
            serde_json::json!({"type":"MessageReceived","role":"user","content":"hi"}),
        );
        std::fs::write(dir.path().join("s1.events.jsonl"), &ev).unwrap();
        std::fs::write(dir.path().join("s2.events.jsonl"), &ev).unwrap();
        std::fs::write(dir.path().join("s2.json"), "{}").unwrap();
        assert_eq!(Insights::from_dir(dir.path(), None).sessions, 2);
        let one = Insights::from_dir(dir.path(), Some("s1"));
        assert_eq!((one.sessions, one.turns), (1, 1));
        assert!(one.lines("x").join("\n").contains("No tool calls"));
    }
}
