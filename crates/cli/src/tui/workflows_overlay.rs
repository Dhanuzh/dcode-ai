//! `/workflows`: the session's `run_workflow` runs, live. Runs and their
//! tasks on the left, the selected one on the right; stop or restart a task
//! while the others go on. Alt-screen with its own input loop, like
//! `/timeline`.

use crate::tui::render_helpers::truncate_chars;
use crate::tui::state::TuiSessionState;
use crate::tui::theme;
use crossterm::{
    event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind, poll, read},
    execute,
};
use dcode_ai_core::tools::workflow_runs::{TaskRun, TaskState, WorkflowRun};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Padding, Paragraph, Wrap},
};
use std::io::stdout;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A row of the list.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    Run(usize),
    Stage(usize, usize),
    Task(usize, usize),
}

/// Every run's title; the tasks of the open ones below it.
fn rows(runs: &[WorkflowRun], open: Option<u32>) -> Vec<Row> {
    let mut out = Vec::new();
    for (r, run) in runs.iter().enumerate() {
        out.push(Row::Run(r));
        if open != Some(run.id) {
            continue;
        }
        for (s, _) in run.stages.iter().enumerate() {
            if run.stages.len() > 1 {
                out.push(Row::Stage(r, s));
            }
            for (t, _) in run.tasks.iter().enumerate().filter(|(_, t)| t.stage == s) {
                out.push(Row::Task(r, t));
            }
        }
    }
    out
}

fn mark(s: TaskState) -> (&'static str, ratatui::style::Color) {
    match s {
        TaskState::Waiting => ("·", theme::muted()),
        TaskState::Running => ("●", theme::accent()),
        TaskState::Done => ("✓", theme::success()),
        TaskState::Failed => ("✗", theme::error()),
        TaskState::Stopped => ("■", theme::warn()),
    }
}

fn clock(from: Instant, to: Option<Instant>) -> String {
    let s = to
        .unwrap_or_else(Instant::now)
        .saturating_duration_since(from)
        .as_secs();
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {}s", s / 60, s % 60)
    }
}

/// `3/12 done · 1 failed · 2 running`.
fn summary(run: &WorkflowRun) -> String {
    let mut s = format!("{}/{} done", run.count(TaskState::Done), run.tasks.len());
    for (state, word) in [
        (TaskState::Running, "running"),
        (TaskState::Failed, "failed"),
        (TaskState::Stopped, "stopped"),
    ] {
        let n = run.count(state);
        if n > 0 {
            s.push_str(&format!(" · {n} {word}"));
        }
    }
    s
}

fn row_line(runs: &[WorkflowRun], row: Row, selected: bool, width: usize) -> Line<'static> {
    let style = |c| {
        let s = Style::default().fg(c);
        if selected {
            s.bg(theme::surface()).add_modifier(Modifier::BOLD)
        } else {
            s
        }
    };
    let cursor = Span::styled(
        if selected { "❯ " } else { "  " },
        Style::default().fg(theme::accent()),
    );
    let room = width.saturating_sub(2);
    match row {
        Row::Run(r) => {
            let run = &runs[r];
            let state = match (run.finished, run.stopped) {
                (None, false) => "",
                (None, true) => " · stopping",
                (Some(_), true) => " · stopped",
                (Some(_), false) => " · finished",
            };
            let tail = format!("  {}{state}", summary(run));
            let name = truncate_chars(
                &format!("#{} {}", run.id, run.name),
                room.saturating_sub(tail.chars().count()).max(8),
            );
            Line::from(vec![
                cursor,
                Span::styled(name, style(theme::text())),
                Span::styled(tail, Style::default().fg(theme::muted())),
            ])
        }
        Row::Stage(r, s) => Line::from(vec![
            cursor,
            Span::styled(
                truncate_chars(&format!("  {}. {}", s + 1, runs[r].stages[s]), room),
                style(theme::accent()),
            ),
        ]),
        Row::Task(r, t) => {
            let task = &runs[r].tasks[t];
            let (m, color) = mark(task.state);
            let time = task
                .started
                .map(|a| format!(" {}", clock(a, task.finished)))
                .unwrap_or_default();
            let first = task.task.lines().next().unwrap_or("");
            Line::from(vec![
                cursor,
                Span::styled(format!("    {m} "), Style::default().fg(color)),
                Span::styled(
                    truncate_chars(first, room.saturating_sub(6 + time.len())),
                    style(theme::text()),
                ),
                Span::styled(time, Style::default().fg(theme::muted())),
            ])
        }
    }
}

fn task_detail(t: &TaskRun, doing: Option<String>) -> String {
    let mut s = match t.state {
        TaskState::Waiting => "waiting".to_string(),
        TaskState::Running => "running".into(),
        TaskState::Done => "done".into(),
        TaskState::Failed => "failed".into(),
        TaskState::Stopped => "stopped".into(),
    };
    if let Some(a) = t.started {
        s.push_str(&format!(" · {}", clock(a, t.finished)));
    }
    if let Some(b) = &t.branch {
        s.push_str(&format!(" · branch {b}"));
    }
    s.push_str(&format!("\n\n── task ──\n{}", t.task));
    if let Some(d) = doing.filter(|_| t.state == TaskState::Running) {
        s.push_str(&format!("\n\n── now ──\n{d}"));
    }
    if !t.report.is_empty() {
        s.push_str(&format!("\n\n── report ──\n{}", t.report));
    }
    s
}

fn detail(g: &TuiSessionState, runs: &[WorkflowRun], row: Option<Row>) -> (String, String) {
    match row {
        None => (
            "workflows".into(),
            "No workflow has run in this session.\n\nAsk for one, for example:\n  use a workflow to \
port every file in src/api to the new client, then review each change\n\nor run a saved one: \
/workflows run <name>"
                .into(),
        ),
        Some(Row::Run(r)) => {
            let run = &runs[r];
            let mut s = format!("{} · {}\n", summary(run), clock(run.started, run.finished));
            for (i, name) in run.stages.iter().enumerate() {
                let n = run.tasks.iter().filter(|t| t.stage == i).count();
                s.push_str(&format!("\n{}. {name} · {n} task(s)", i + 1));
            }
            s.push_str(&format!(
                "\n\nKeep it in the project: /workflows save <name> {}",
                if runs.len() > 1 {
                    format!("#{}", run.id)
                } else {
                    String::new()
                }
            ));
            (format!("#{} {}", run.id, run.name), s)
        }
        Some(Row::Stage(r, s)) => {
            let run = &runs[r];
            let list: Vec<String> = run
                .tasks
                .iter()
                .filter(|t| t.stage == s)
                .map(|t| format!("{} {}", mark(t.state).0, t.task.lines().next().unwrap_or("")))
                .collect();
            (run.stages[s].clone(), list.join("\n"))
        }
        Some(Row::Task(r, t)) => {
            let task = &runs[r].tasks[t];
            let doing = task.agent.as_ref().and_then(|id| {
                let row = g.subagents.iter().find(|s| &s.id == id)?;
                Some(row.log.iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join("\n"))
            });
            (format!("task {}", t + 1), task_detail(task, doing))
        }
    }
}

/// Run the screen until closed.
pub(crate) fn run_workflows_overlay(state: &Arc<Mutex<TuiSessionState>>) -> anyhow::Result<()> {
    use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen};
    execute!(
        stdout(),
        EnterAlternateScreen,
        crossterm::event::EnableMouseCapture
    )?;
    let mut term = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(stdout()))?;
    term.clear()?;
    let mut selected = 0usize;
    let mut scroll: u16 = 0;
    let mut said = String::new();
    let handle = state.lock().ok().and_then(|g| g.workflow_runs.clone());
    let runs_now = || handle.as_ref().map(|h| h.list()).unwrap_or_default();
    // The newest run starts open.
    let mut open = runs_now().first().map(|r| r.id);

    let res: anyhow::Result<()> = (|| {
        loop {
            let runs = runs_now();
            let list = rows(&runs, open);
            selected = selected.min(list.len().saturating_sub(1));
            let size = term.size()?;
            let area = Rect::new(0, 0, size.width, size.height);
            let split = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).split(area);
            let list_w = (area.width / 2).clamp(30, 90);
            let cols = Layout::horizontal([Constraint::Length(list_w), Constraint::Min(20)])
                .split(split[0]);
            let view_h = cols[0].height.saturating_sub(2) as usize;
            let (title, text) = {
                let g = state.lock().map_err(|e| anyhow::anyhow!("lock: {e}"))?;
                if !g.workflows_open {
                    return Ok(());
                }
                detail(&g, &runs, list.get(selected).copied())
            };
            let start = selected
                .saturating_sub(view_h / 2)
                .min(list.len().saturating_sub(view_h));
            let lines: Vec<Line> = list
                .iter()
                .enumerate()
                .skip(start)
                .take(view_h)
                .map(|(i, r)| row_line(&runs, *r, i == selected, list_w.saturating_sub(4) as usize))
                .collect();
            term.draw(|frame| {
                frame.render_widget(
                    Block::default().style(Style::default().bg(theme::bg())),
                    area,
                );
                let pane = |t: String| {
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(theme::border()))
                        .title(Span::styled(
                            format!(" {t} "),
                            Style::default()
                                .fg(theme::accent())
                                .add_modifier(Modifier::BOLD),
                        ))
                        .padding(Padding::horizontal(1))
                };
                frame.render_widget(
                    Paragraph::new(lines).block(pane("workflows".into())),
                    cols[0],
                );
                frame.render_widget(
                    Paragraph::new(text)
                        .wrap(Wrap { trim: false })
                        .scroll((scroll, 0))
                        .block(pane(title)),
                    cols[1],
                );
                let help = if said.is_empty() {
                    " ↑/↓ move · Enter open/close a run · s stop · r restart · J/K scroll · q close"
                        .to_string()
                } else {
                    format!(" {said}")
                };
                frame.render_widget(
                    Paragraph::new(help)
                        .style(Style::default().fg(theme::muted()).bg(theme::surface())),
                    split[1],
                );
            })?;

            if !poll(Duration::from_millis(250))? {
                continue;
            }
            let last = list.len().saturating_sub(1);
            let before = selected;
            match read()? {
                Event::Mouse(m) => match m.kind {
                    MouseEventKind::ScrollUp => selected = selected.saturating_sub(1),
                    MouseEventKind::ScrollDown => selected = (selected + 1).min(last),
                    _ => {}
                },
                Event::Key(key) if !matches!(key.kind, KeyEventKind::Release) => {
                    said.clear();
                    let ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    match key.code {
                        _ if ctrl_c => {
                            close(state);
                            return Ok(());
                        }
                        KeyCode::Esc | KeyCode::Char('q') => {
                            close(state);
                            return Ok(());
                        }
                        KeyCode::Up | KeyCode::Char('k') => selected = selected.saturating_sub(1),
                        KeyCode::Down | KeyCode::Char('j') => selected = (selected + 1).min(last),
                        KeyCode::PageUp => selected = selected.saturating_sub(view_h.max(1)),
                        KeyCode::PageDown => selected = (selected + view_h.max(1)).min(last),
                        KeyCode::Home => selected = 0,
                        KeyCode::End => selected = last,
                        KeyCode::Char('J') => scroll = scroll.saturating_add(3),
                        KeyCode::Char('K') => scroll = scroll.saturating_sub(3),
                        KeyCode::Enter => {
                            if let Some(Row::Run(r)) = list.get(selected) {
                                let id = runs[*r].id;
                                open = (open != Some(id)).then_some(id);
                            }
                        }
                        KeyCode::Char(c @ ('s' | 'r')) => {
                            if let (Some(h), Some(row)) = (&handle, list.get(selected)) {
                                let done = match (c, *row) {
                                    ('s', Row::Task(r, t)) => h.stop_task(runs[r].id, t),
                                    ('s', Row::Run(r) | Row::Stage(r, _)) => h.stop_run(runs[r].id),
                                    ('r', Row::Task(r, t)) => h.restart_task(runs[r].id, t),
                                    (_, Row::Run(r)) if runs[r].finished.is_some() => {
                                        if let Ok(mut g) = state.lock() {
                                            g.followup_queue
                                                .push_back(run_again_prompt(&runs[r].input, ""));
                                            g.touch_transcript();
                                        }
                                        close(state);
                                        return Ok(());
                                    }
                                    _ => Err("select a task to restart it".into()),
                                };
                                said = done.unwrap_or_else(|e| e);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            if selected != before {
                scroll = 0;
            }
        }
    })();

    let _ = execute!(
        stdout(),
        crossterm::event::DisableMouseCapture,
        LeaveAlternateScreen
    );
    res
}

fn close(state: &Arc<Mutex<TuiSessionState>>) {
    if let Ok(mut g) = state.lock() {
        g.workflows_open = false;
        g.touch_transcript();
    }
}

/// The message that runs a workflow from its kept input.
pub fn run_again_prompt(input: &serde_json::Value, extra: &str) -> String {
    let extra = extra.trim();
    let change = if extra.is_empty() {
        "Use this input exactly as it is".to_string()
    } else {
        format!("Use this input, changed only where this asks for it: {extra}")
    };
    format!(
        "Run this workflow with the `run_workflow` tool (load it with tool_search first). {change}. \
Then sum up the reports.\n\n```json\n{}\n```",
        serde_json::to_string_pretty(input).unwrap_or_default()
    )
}
