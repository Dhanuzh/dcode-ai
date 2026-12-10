//! The split workspace: next to the conversation, the dashboard can show up
//! to three more panes — a sub-agent at work, or a side chat (`/btw`
//! questions kept as a thread). The one message box writes to the focused
//! pane: the conversation, the agent (it reads the message at its next
//! step), or the side chat. Ctrl+X then `|` splits right, `-` below, `o` or
//! the arrows move focus, `a` changes what a pane shows, `x` closes it.

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Padding, Paragraph, Wrap};
use serde::{Deserialize, Serialize};

use crate::tui::state::SubagentRow;
use crate::tui::theme;

/// Panes beside the conversation, at most.
pub const MAX_PANES: usize = 3;

/// What a split key or `/split` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAction {
    Right,
    Below,
    Close,
    Next,
    Prev,
    Show,
    /// A shell in a pane (`/term`, Alt+T).
    Term,
}

impl SplitAction {
    /// `/split <word>`.
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word.trim().to_ascii_lowercase().as_str() {
            "" | "right" | "r" | "|" => Self::Right,
            "below" | "down" | "b" | "-" => Self::Below,
            "close" | "x" | "off" => Self::Close,
            "next" | "n" | "o" => Self::Next,
            "prev" | "previous" | "p" => Self::Prev,
            "show" | "a" | "change" => Self::Show,
            "term" | "terminal" | "shell" | "t" => Self::Term,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneKind {
    /// A sub-agent's live activity (by id).
    Agent(String),
    /// The side chat.
    Side,
    /// A shell (`SplitWorkspace::term`).
    Terminal,
}

#[derive(Debug, Clone, Default)]
pub struct SplitWorkspace {
    pub panes: Vec<PaneKind>,
    /// Panes go below the conversation instead of to its right.
    pub below: bool,
    /// 0 = the conversation; `i + 1` = `panes[i]`.
    pub focus: usize,
    /// The side chat so far: (question, answer).
    pub side: Vec<(String, String)>,
    /// The shell behind a terminal pane; kept while the pane shows
    /// something else, ended when the pane closes.
    pub term: Option<std::sync::Arc<crate::tui::term_pane::TermSession>>,
    /// Alt+T switched from the inline view to the dashboard to show the
    /// terminal: hiding it goes back to inline.
    pub term_from_inline: bool,
}

/// What's kept between runs (`~/.dcode-ai/tui.json`): how many panes of
/// each kind, and where.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SplitPrefs {
    #[serde(default)]
    pub agent_panes: u8,
    #[serde(default)]
    pub side_pane: bool,
    #[serde(default)]
    pub below: bool,
}

impl SplitWorkspace {
    pub fn is_split(&self) -> bool {
        !self.panes.is_empty()
    }

    /// The focused pane (None = the conversation).
    pub fn focused(&self) -> Option<&PaneKind> {
        self.focus.checked_sub(1).and_then(|i| self.panes.get(i))
    }

    /// What a new pane shows: a sub-agent not shown yet (running ones
    /// first, newest first), else the side chat if it isn't open, else the
    /// newest agent.
    pub fn next_kind(&self, agents: &[SubagentRow]) -> PaneKind {
        let shown = |id: &str| {
            self.panes
                .iter()
                .any(|p| matches!(p, PaneKind::Agent(a) if a == id))
        };
        let pick = agents
            .iter()
            .rev()
            .filter(|a| !shown(&a.id))
            .max_by_key(|a| a.running)
            .map(|a| PaneKind::Agent(a.id.clone()));
        pick.unwrap_or_else(|| {
            if self.panes.contains(&PaneKind::Side) {
                agents
                    .last()
                    .map(|a| PaneKind::Agent(a.id.clone()))
                    .unwrap_or(PaneKind::Side)
            } else {
                PaneKind::Side
            }
        })
    }

    /// Shows the terminal pane and focuses it: the one already open, a
    /// free slot, or the focused pane (else the last) turned into it.
    pub fn show_terminal(&mut self, below: bool) {
        if let Some(i) = self.panes.iter().position(|p| *p == PaneKind::Terminal) {
            self.focus = i + 1;
            return;
        }
        if self.panes.len() < MAX_PANES {
            if self.panes.is_empty() {
                self.below = below;
            }
            self.panes.push(PaneKind::Terminal);
            self.focus = self.panes.len();
            return;
        }
        let i = self.focus.checked_sub(1).unwrap_or(self.panes.len() - 1);
        self.panes[i] = PaneKind::Terminal;
        self.focus = i + 1;
    }

    /// Whether the terminal pane is on screen with a live shell.
    pub fn terminal_shown(&self) -> bool {
        self.panes.contains(&PaneKind::Terminal) && self.term.as_ref().is_some_and(|t| !t.exited())
    }

    /// Takes the terminal pane off the screen; the shell keeps running and
    /// comes back with it (Alt+T). False when no terminal pane is shown.
    pub fn hide_terminal(&mut self) -> bool {
        let Some(i) = self.panes.iter().position(|p| *p == PaneKind::Terminal) else {
            return false;
        };
        self.panes.remove(i);
        self.focus = 0;
        true
    }

    /// Ends the shell and takes its pane away, shown or hidden. False when
    /// there is no terminal.
    pub fn close_terminal(&mut self) -> bool {
        let pane = self.panes.iter().position(|p| *p == PaneKind::Terminal);
        if pane.is_none() && self.term.is_none() {
            return false;
        }
        if let Some(i) = pane {
            self.panes.remove(i);
        }
        self.term = None;
        self.focus = 0;
        true
    }

    /// Adds a pane (right, or below) and focuses it. False when full.
    pub fn split(&mut self, below: bool, agents: &[SubagentRow]) -> bool {
        if self.panes.len() >= MAX_PANES {
            return false;
        }
        let kind = self.next_kind(agents);
        // Nothing new to show: no sub-agent without a pane, and the side
        // chat is already open (a second copy of it helps nobody).
        if self.panes.contains(&kind) {
            return false;
        }
        self.below = below;
        self.panes.push(kind);
        self.focus = self.panes.len();
        true
    }

    /// Closes the focused pane (the conversation can't be closed).
    pub fn close_focused(&mut self) -> bool {
        let Some(i) = self.focus.checked_sub(1) else {
            return false;
        };
        if i >= self.panes.len() {
            return false;
        }
        if self.panes.remove(i) == PaneKind::Terminal {
            self.term = None;
        }
        self.focus = self.focus.min(self.panes.len());
        true
    }

    /// Moves focus by `step` (wrapping over the conversation and panes).
    pub fn move_focus(&mut self, step: i32) {
        let n = self.panes.len() as i32 + 1;
        self.focus = (self.focus as i32 + step).rem_euclid(n) as usize;
    }

    /// The focused pane shows the next thing: the next sub-agent, then the
    /// side chat, round again.
    pub fn cycle_focused(&mut self, agents: &[SubagentRow]) {
        let Some(i) = self.focus.checked_sub(1) else {
            return;
        };
        let Some(cur) = self.panes.get(i).cloned() else {
            return;
        };
        let mut choices: Vec<PaneKind> = agents
            .iter()
            .map(|a| PaneKind::Agent(a.id.clone()))
            .collect();
        choices.push(PaneKind::Side);
        if self.term.is_some() && !self.panes.contains(&PaneKind::Terminal) {
            choices.push(PaneKind::Terminal);
        }
        let at = choices.iter().position(|c| *c == cur).unwrap_or(0);
        self.panes[i] = choices[(at + 1) % choices.len()].clone();
    }

    pub fn prefs(&self) -> SplitPrefs {
        SplitPrefs {
            agent_panes: self
                .panes
                .iter()
                .filter(|p| matches!(p, PaneKind::Agent(_)))
                .count() as u8,
            side_pane: self.panes.contains(&PaneKind::Side),
            below: self.below,
        }
    }

    /// The layout from last time (agent panes fill in as agents start).
    pub fn restore(p: &SplitPrefs) -> Self {
        let mut ws = SplitWorkspace {
            below: p.below,
            ..Default::default()
        };
        if p.side_pane {
            ws.panes.push(PaneKind::Side);
        }
        for _ in 0..p.agent_panes.min(MAX_PANES as u8) {
            if ws.panes.len() < MAX_PANES {
                ws.panes.push(PaneKind::Agent(String::new()));
            }
        }
        ws
    }

    /// Fills placeholder agent panes (restored, id unknown) with agents not
    /// shown yet.
    pub fn fill_placeholders(&mut self, agents: &[SubagentRow]) {
        for i in 0..self.panes.len() {
            if self.panes[i] == PaneKind::Agent(String::new()) {
                let next = self.next_kind(agents);
                if let PaneKind::Agent(id) = next
                    && !id.is_empty()
                {
                    self.panes[i] = PaneKind::Agent(id);
                }
            }
        }
    }
}

/// The conversation's area and each pane's, for `area`.
pub fn layout(area: Rect, ws: &SplitWorkspace) -> (Rect, Vec<Rect>) {
    if ws.panes.is_empty() {
        return (area, Vec::new());
    }
    let dir = if ws.below {
        Direction::Vertical
    } else {
        Direction::Horizontal
    };
    // The conversation keeps the larger share.
    let [main, rest] = Layout::default()
        .direction(dir)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .areas(area);
    let n = ws.panes.len() as u32;
    let panes = Layout::default()
        .direction(if ws.below {
            Direction::Horizontal
        } else {
            Direction::Vertical
        })
        .constraints((0..n).map(|_| Constraint::Ratio(1, n)))
        .split(rest)
        .to_vec();
    (main, panes)
}

fn pane_block(title: String, focused: bool) -> Block<'static> {
    let color = if focused {
        theme::accent()
    } else {
        theme::border()
    };
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(color))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ))
        .padding(Padding::horizontal(1))
        .style(Style::default().bg(theme::bg()))
}

fn short(id: &str) -> String {
    let seg = id
        .split('-')
        .filter(|s| s.chars().any(|c| c.is_ascii_digit()))
        .max_by_key(|s| s.len())
        .unwrap_or(id);
    let n = seg.chars().count();
    seg.chars().skip(n.saturating_sub(8)).collect()
}

/// A pane's lines: the agent's task, state and recent activity, or the side
/// chat thread with the answer being written.
pub fn pane_lines(
    kind: &PaneKind,
    agents: &[SubagentRow],
    side: &[(String, String)],
    live: Option<(&str, &str)>,
    focused: bool,
    width: usize,
) -> (String, Vec<Line<'static>>) {
    let muted = |t: String| Line::from(Span::styled(t, Style::default().fg(theme::muted())));
    match kind {
        PaneKind::Agent(id) => {
            let Some(a) = agents.iter().find(|a| &a.id == id) else {
                return (
                    "agent".into(),
                    vec![
                        muted("waiting for a sub-agent…".into()),
                        muted("Alt+A shows something else".into()),
                    ],
                );
            };
            let state = if a.running {
                "● working"
            } else {
                "○ finished"
            };
            let mut lines = vec![
                Line::from(Span::styled(
                    a.task.clone(),
                    Style::default()
                        .fg(theme::text())
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(vec![
                    Span::styled(
                        state.to_string(),
                        Style::default().fg(if a.running {
                            theme::accent()
                        } else {
                            theme::success()
                        }),
                    ),
                    Span::styled(
                        format!("  {} {}", a.phase, a.detail),
                        Style::default().fg(theme::muted()),
                    ),
                ]),
                Line::from(""),
            ];
            lines.extend(a.log.iter().map(|l| Line::from(format!("· {l}"))));
            if focused {
                lines.push(Line::from(""));
                lines.push(muted(if a.running {
                    "type to message this agent".into()
                } else {
                    "finished · /agents to continue it".into()
                }));
            }
            (format!("◇ {}", short(id)), lines)
        }
        PaneKind::Terminal => (
            "terminal".into(),
            vec![muted("the shell has ended — /term starts a new one".into())],
        ),
        PaneKind::Side => {
            let mut lines: Vec<Line<'static>> = Vec::new();
            if side.is_empty() && live.is_none() {
                lines.push(muted("Ask about the work without".into()));
                lines.push(muted("interrupting it — the agent keeps going.".into()));
                lines.push(Line::from(""));
                lines.push(muted("Answers come from the conversation so far;".into()));
                lines.push(muted("nothing here is added to it.".into()));
            }
            let w = width.max(16);
            let rule = Line::from(Span::styled(
                "─".repeat(w.min(60)),
                Style::default().fg(theme::border()),
            ));
            let mut first = true;
            let mut qa = |q: &str, a: Option<&str>| {
                if !first {
                    lines.push(rule.clone());
                }
                first = false;
                // The question, wrapped under a `›` marker.
                for (i, part) in textwrap::wrap(q.trim(), w.saturating_sub(2).max(8))
                    .into_iter()
                    .enumerate()
                {
                    lines.push(Line::from(vec![
                        Span::styled(
                            if i == 0 { "› " } else { "  " },
                            Style::default().fg(theme::accent()),
                        ),
                        Span::styled(
                            part.into_owned(),
                            Style::default()
                                .fg(theme::text())
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]));
                }
                lines.push(Line::from(""));
                match a {
                    // The answer as Markdown: headings, lists, bold, code.
                    Some(a) if !a.trim().is_empty() => {
                        let (md, _) = crate::tui::markdown::render_markdown_lines_with_hits(
                            a.trim(),
                            false,
                            w,
                        );
                        lines.extend(md);
                    }
                    _ => lines.push(Line::from(Span::styled(
                        "thinking…",
                        Style::default()
                            .fg(theme::muted())
                            .add_modifier(Modifier::ITALIC),
                    ))),
                }
                lines.push(Line::from(""));
            };
            for (q, a) in side {
                qa(q, Some(a));
            }
            if let Some((q, a)) = live {
                qa(q, Some(a).filter(|a| !a.is_empty()));
            }
            if focused {
                lines.push(muted("type a side question · Alt+W close".into()));
            }
            let title = if side.is_empty() {
                "side chat".to_string()
            } else {
                format!("side chat · {}", side.len())
            };
            (title, lines)
        }
    }
}

/// Draws pane `kind` in `rect`, showing its newest lines.
pub fn render_pane(
    frame: &mut ratatui::Frame<'_>,
    rect: Rect,
    kind: &PaneKind,
    agents: &[SubagentRow],
    side: &[(String, String)],
    live: Option<(&str, &str)>,
    focused: bool,
) {
    let block = pane_block(String::new(), focused);
    let inner = block.inner(rect);
    let (title, lines) = pane_lines(kind, agents, side, live, focused, inner.width as usize);
    let block = pane_block(title, focused);
    // Keep the bottom in view: estimate wrapped rows and scroll past the rest.
    let w = inner.width.max(1) as usize;
    let rows: usize = lines.iter().map(|l| l.width().max(1).div_ceil(w)).sum();
    let scroll = rows.saturating_sub(inner.height as usize) as u16;
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .block(block)
            .wrap(Wrap { trim: false })
            .scroll((scroll, 0)),
        rect,
    );
}

/// A terminal pane: the shell's screen inside the pane border, its name
/// and what the keys do in the title.
pub fn render_terminal(
    frame: &mut ratatui::Frame<'_>,
    rect: Rect,
    t: &crate::tui::term_pane::TermSession,
    focused: bool,
) {
    let name = std::path::Path::new(&t.shell)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| t.shell.clone());
    let exited = t.exited();
    let mut title = format!("▣ {name}");
    if exited {
        title.push_str(" · ended — Enter restarts");
    } else if focused {
        title.push_str(" · Alt+O leave · Alt+Z full screen · Shift+PgUp history");
    }
    // No side padding: programs expect every column.
    let block = pane_block(title.clone(), focused).padding(Padding::ZERO);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let scrolled = t.render(inner, frame.buffer_mut(), focused && !exited);
    if scrolled {
        let tag = " history · type to return ";
        let w = tag.chars().count() as u16;
        if inner.width > w {
            frame.buffer_mut().set_string(
                inner.x + inner.width - w,
                inner.y,
                tag,
                Style::default().fg(theme::bg()).bg(theme::accent()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiding_the_terminal_keeps_the_other_panes() {
        let mut w = SplitWorkspace::default();
        w.show_terminal(false);
        w.panes.push(PaneKind::Side);
        assert!(w.hide_terminal());
        assert_eq!(w.panes, vec![PaneKind::Side]);
        assert_eq!(w.focus, 0);
        assert!(!w.hide_terminal(), "nothing left to hide");
    }

    #[test]
    fn closing_the_terminal_ends_it_shown_or_hidden() {
        let mut w = SplitWorkspace::default();
        assert!(!w.close_terminal(), "no terminal yet");
        w.show_terminal(false);
        w.panes.push(PaneKind::Side);
        assert!(w.close_terminal());
        assert_eq!(w.panes, vec![PaneKind::Side]);
        assert!(w.term.is_none());
    }

    fn agent(id: &str, running: bool) -> SubagentRow {
        SubagentRow {
            id: id.into(),
            task: format!("task {id}"),
            phase: String::new(),
            detail: String::new(),
            running,
            skill: None,
            log: vec!["read_file src/a.rs".into()],
            ..Default::default()
        }
    }

    #[test]
    fn the_side_chat_draws_answers_as_markdown() {
        let side = vec![(
            "list the files".to_string(),
            "### Files **changed**\n1. **`src/a.rs`**\n   - Main host.".to_string(),
        )];
        let (title, lines) =
            pane_lines(&PaneKind::Side, &[], &side, Some(("next?", "")), false, 50);
        assert_eq!(title, "side chat · 1");
        let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        let all = text.join("\n");
        assert!(all.contains("› list the files"), "{all}");
        assert!(
            !all.contains("**") && !all.contains("###"),
            "raw markdown: {all}"
        );
        assert!(
            all.contains("Files changed") && all.contains("src/a.rs"),
            "{all}"
        );
        assert!(
            all.contains("› next?") && all.contains("thinking…"),
            "{all}"
        );
        assert!(all.contains("─"), "a rule between exchanges");
    }

    #[test]
    fn the_terminal_takes_a_slot_once_and_closing_it_ends_the_shell() {
        let mut ws = SplitWorkspace::default();
        ws.show_terminal(false);
        assert_eq!(ws.panes, vec![PaneKind::Terminal]);
        assert_eq!(ws.focus, 1);
        ws.move_focus(1);
        ws.show_terminal(false);
        assert_eq!(ws.panes, vec![PaneKind::Terminal], "not a second one");
        assert_eq!(ws.focus, 1, "focuses the one that's open");
        // Full: the focused pane turns into the terminal.
        let mut full = SplitWorkspace::default();
        let agents = [agent("a", true), agent("b", true)];
        full.split(false, &agents);
        full.split(false, &agents);
        full.split(false, &agents);
        full.focus = 2;
        full.show_terminal(false);
        assert_eq!(full.panes[1], PaneKind::Terminal);
        assert_eq!(full.focus, 2);
        assert_eq!(SplitAction::parse("term"), Some(SplitAction::Term));
        #[cfg(unix)]
        {
            ws.term = Some(
                crate::tui::term_pane::TermSession::spawn("/bin/sh", &std::env::temp_dir(), 20, 5)
                    .unwrap(),
            );
            assert!(ws.close_focused());
            assert!(ws.term.is_none(), "closing the pane ends the shell");
        }
    }

    #[test]
    fn split_words_parse() {
        assert_eq!(SplitAction::parse(""), Some(SplitAction::Right));
        assert_eq!(SplitAction::parse("below"), Some(SplitAction::Below));
        assert_eq!(SplitAction::parse("CLOSE"), Some(SplitAction::Close));
        assert_eq!(SplitAction::parse("next"), Some(SplitAction::Next));
        assert_eq!(SplitAction::parse("show"), Some(SplitAction::Show));
        assert_eq!(SplitAction::parse("sideways"), None);
    }

    #[test]
    fn splits_pick_agents_then_the_side_chat_and_stop_at_three() {
        let agents = vec![agent("a", false), agent("b", true)];
        let mut ws = SplitWorkspace::default();
        assert!(ws.split(false, &agents));
        assert_eq!(ws.panes[0], PaneKind::Agent("b".into()), "running first");
        assert!(ws.split(false, &agents));
        assert_eq!(ws.panes[1], PaneKind::Agent("a".into()));
        assert!(ws.split(true, &agents));
        assert_eq!(ws.panes[2], PaneKind::Side);
        assert!(ws.below);
        assert_eq!(ws.focus, 3);
        assert!(!ws.split(false, &agents), "at most three");
        // With no sub-agents, one side chat — not three copies of it.
        let mut solo = SplitWorkspace::default();
        assert!(solo.split(false, &[]));
        assert!(!solo.split(false, &[]), "no duplicate side chat");
        assert_eq!(solo.panes, vec![PaneKind::Side]);
    }

    #[test]
    fn focus_moves_wraps_and_closing_keeps_it_valid() {
        let mut ws = SplitWorkspace::default();
        ws.split(false, &[]);
        ws.split(false, &[agent("a", true)]);
        assert_eq!(ws.focus, 2);
        ws.move_focus(1);
        assert_eq!(ws.focus, 0, "wraps to the conversation");
        assert!(!ws.close_focused(), "the conversation stays");
        ws.move_focus(-1);
        assert!(ws.close_focused());
        assert_eq!(ws.panes, vec![PaneKind::Side]);
        assert_eq!(ws.focus, 1);
        assert_eq!(ws.focused(), Some(&PaneKind::Side));
    }

    #[test]
    fn a_pane_cycles_through_agents_and_the_side_chat() {
        let agents = vec![agent("a", true), agent("b", true)];
        let mut ws = SplitWorkspace {
            panes: vec![PaneKind::Agent("a".into())],
            focus: 1,
            ..Default::default()
        };
        ws.cycle_focused(&agents);
        assert_eq!(ws.panes[0], PaneKind::Agent("b".into()));
        ws.cycle_focused(&agents);
        assert_eq!(ws.panes[0], PaneKind::Side);
        ws.cycle_focused(&agents);
        assert_eq!(ws.panes[0], PaneKind::Agent("a".into()));
    }

    #[test]
    fn the_layout_is_kept_and_restored() {
        let mut ws = SplitWorkspace::default();
        ws.split(true, &[agent("a", true)]);
        ws.split(true, &[agent("a", true)]);
        let p = ws.prefs();
        assert_eq!(
            p,
            SplitPrefs {
                agent_panes: 1,
                side_pane: true,
                below: true
            }
        );
        let mut back = SplitWorkspace::restore(&p);
        assert_eq!(back.panes.len(), 2);
        back.fill_placeholders(&[agent("z", true)]);
        assert!(back.panes.contains(&PaneKind::Agent("z".into())));
    }

    #[test]
    fn panes_share_the_area_with_the_conversation() {
        let area = Rect::new(0, 0, 100, 40);
        let mut ws = SplitWorkspace::default();
        assert_eq!(layout(area, &ws).0, area);
        ws.split(false, &[]);
        ws.split(false, &[agent("a", true)]);
        let (main, panes) = layout(area, &ws);
        assert_eq!(panes.len(), 2);
        assert!(main.width >= 50 && main.height == 40);
        assert_eq!(panes[0].x, main.width);
        assert!(panes[1].y > panes[0].y);
    }

    #[test]
    fn an_agent_pane_shows_its_task_and_activity() {
        let (title, lines) = pane_lines(
            &PaneKind::Agent("session-1791887456044093-0".into()),
            &[agent("session-1791887456044093-0", true)],
            &[],
            None,
            true,
            60,
        );
        assert_eq!(title, "◇ 56044093");
        let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        assert!(text.iter().any(|l| l.contains("read_file src/a.rs")));
        assert!(
            text.iter()
                .any(|l| l.contains("type to message this agent"))
        );
    }
}
