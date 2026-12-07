//! `/board`: the project's task board full screen, as a kanban:
//! Backlog · To do · In progress · Review · Done, each card in its own box.
//!
//! Two spaces, kept apart: **Personal** (this computer only) and **Jira**
//! (the linked project's tickets, synced through its MCP server). `t` or Tab
//! switches. Cards move with Shift+←/→ (or `<` `>`); `n` adds to the space
//! you're in, `e` renames, `p` priority, `g` review gate, `b` blockers, `x`
//! twice deletes, Enter shows a card in full, `o` opens its Jira ticket, `s`
//! syncs now, `r` asks the agent to run the board (the head agent), `q`
//! closes.
//!
//! The mouse: click a tab to switch spaces, a card to select it (again to
//! show it in full), drag a card to another column to move it, the wheel
//! scrolls the column under the pointer, a click closes the details.
//!
//! The board lives in `.dcode-ai/board/board.json`; it's re-read twice a
//! second, so the agent's and Jira's changes show up live.

use crate::tui::app::TuiCmd;
use crate::tui::state::TuiSessionState;
use crate::tui::theme;
use crossterm::{
    event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind, poll, read},
    execute,
};
use dcode_ai_common::board::{Board, Card, NewCard, Priority, Push, Space, Status};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph, Wrap},
};
use std::io::stdout;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

/// What the bottom line is typing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Typing {
    NewCard,
    Rename(String),
    Blockers(String),
    Describe(String),
    Assignee(String),
    /// A workflow move picked by hand (its number, or its name).
    Transition(String),
    /// A comment for the ticket; `internal`: a service-desk internal note.
    Comment {
        key: String,
        internal: bool,
    },
    /// A comment answering the ticket's newest one.
    Reply(String),
    /// Time to log on the ticket: `2h 30m [what you did]`.
    Worklog(String),
    /// Which attachment to download: a number, or `all`.
    Download(String),
    /// `/`: search the cards.
    Search,
}

/// The board view's state while it's open.
#[derive(Debug)]
pub struct BoardUi {
    space: Space,
    col: usize,
    row: usize,
    typing: Option<(Typing, String)>,
    /// `x` pressed once on this card: `x` again deletes.
    confirm_delete: Option<String>,
    detail: bool,
    /// Lines scrolled in the card's full view (↑↓ / the wheel).
    detail_scroll: u16,
    message: Option<String>,
    /// The left button is down on this card.
    press: Option<Press>,
    /// While dragging a card: the column it would land in.
    drop_col: Option<usize>,
    /// `/` search: cards mentioning this (live while typing).
    query: String,
    /// `f`: which cards show.
    filter: CardFilter,
    /// `l`: cards grouped by parent/epic (or milestone) in each column.
    lanes: bool,
}

/// What `f` cycles through.
#[derive(Debug, Clone, PartialEq, Default)]
enum CardFilter {
    #[default]
    All,
    Unassigned,
    Assignee(String),
    Label(String),
}

impl CardFilter {
    fn keeps(&self, c: &Card) -> bool {
        match self {
            CardFilter::All => true,
            CardFilter::Unassigned => c.assignee.is_none(),
            CardFilter::Assignee(a) => c.assignee.as_deref() == Some(a.as_str()),
            CardFilter::Label(l) => c
                .remote
                .as_ref()
                .is_some_and(|r| r.labels.iter().any(|x| x == l)),
        }
    }

    fn label(&self) -> String {
        match self {
            CardFilter::All => String::new(),
            CardFilter::Unassigned => "unassigned".into(),
            CardFilter::Assignee(a) => format!("@{a}"),
            CardFilter::Label(l) => format!("#{l}"),
        }
    }

    /// The next filter: everyone → unassigned → each assignee → each label.
    fn next(&self, cards: &[&Card]) -> CardFilter {
        let mut options = vec![CardFilter::All, CardFilter::Unassigned];
        let mut people: Vec<String> = cards.iter().filter_map(|c| c.assignee.clone()).collect();
        people.sort();
        people.dedup();
        options.extend(people.into_iter().map(CardFilter::Assignee));
        let mut labels: Vec<String> = cards
            .iter()
            .filter_map(|c| c.remote.as_ref())
            .flat_map(|r| r.labels.clone())
            .collect();
        labels.sort();
        labels.dedup();
        options.extend(labels.into_iter().map(CardFilter::Label));
        let i = options.iter().position(|o| o == self).unwrap_or(0);
        options[(i + 1) % options.len()].clone()
    }
}

/// Whether a card mentions `q` (key, title, description, assignee, labels,
/// Jira status).
fn card_matches(c: &Card, q: &str) -> bool {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let mut hay = format!(
        "{} {} {} {}",
        c.shown_key(),
        c.title,
        c.description,
        c.assignee.as_deref().unwrap_or("")
    );
    if let Some(r) = &c.remote {
        hay.push(' ');
        hay.push_str(&r.status);
        hay.push(' ');
        hay.push_str(&r.labels.join(" "));
        hay.push(' ');
        hay.push_str(&r.parent);
    }
    let hay = hay.to_lowercase();
    q.split_whitespace().all(|w| hay.contains(w))
}

/// A left-button press on a card, until the button comes up.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Press {
    key: String,
    col: usize,
    /// The card was already selected: releasing on it shows it in full.
    was_selected: bool,
}

/// Where things were drawn in the last frame, for the mouse.
#[derive(Debug, Default)]
struct Hits {
    /// (rect, column, index in the column).
    cards: Vec<(Rect, usize, usize)>,
    /// Each column's rect by status index (zero-sized when not shown).
    cols: Vec<Rect>,
    tabs: Vec<(Rect, Space)>,
    detail: Option<Rect>,
}

fn inside(r: &Rect, col: u16, row: u16) -> bool {
    r.width > 0
        && col >= r.x
        && col < r.x.saturating_add(r.width)
        && row >= r.y
        && row < r.y.saturating_add(r.height)
}

impl Hits {
    fn card_at(&self, col: u16, row: u16) -> Option<(usize, usize)> {
        self.cards
            .iter()
            .find(|(r, _, _)| inside(r, col, row))
            .map(|(_, c, i)| (*c, *i))
    }
    fn col_at(&self, col: u16, row: u16) -> Option<usize> {
        self.cols.iter().position(|r| inside(r, col, row))
    }
}

/// What a mouse event asks the board for, beyond moving the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MouseAct {
    Nothing,
    /// The space tab was clicked.
    Space,
    /// A card was dropped on another column.
    Move(String, Status),
}

/// Applies a mouse event to the view; `columns` are the shown space's cards.
fn on_mouse(
    ui: &mut BoardUi,
    hits: &Hits,
    columns: &[Vec<Card>],
    m: crossterm::event::MouseEvent,
) -> MouseAct {
    let (x, y) = (m.column, m.row);
    // Typing on the bottom line owns the input.
    if ui.typing.is_some() {
        return MouseAct::Nothing;
    }
    let left_down = m.kind == MouseEventKind::Down(MouseButton::Left);
    if ui.confirm_delete.is_some() && left_down {
        ui.confirm_delete = None;
        ui.message = Some("kept it".into());
        return MouseAct::Nothing;
    }
    if ui.detail {
        match m.kind {
            MouseEventKind::ScrollDown => ui.detail_scroll = ui.detail_scroll.saturating_add(3),
            MouseEventKind::ScrollUp => ui.detail_scroll = ui.detail_scroll.saturating_sub(3),
            _ if left_down && !hits.detail.is_some_and(|r| inside(&r, x, y)) => ui.detail = false,
            _ => {}
        }
        return MouseAct::Nothing;
    }
    match m.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            ui.message = None;
            if let Some((_, space)) = hits.tabs.iter().find(|(r, _)| inside(r, x, y)) {
                if ui.space != *space {
                    ui.space = *space;
                    ui.row = 0;
                }
                return MouseAct::Space;
            }
            if let Some((ci, i)) = hits.card_at(x, y) {
                let was_selected = ui.col == ci && ui.row == i;
                ui.col = ci;
                ui.row = i;
                ui.press = columns.get(ci).and_then(|c| c.get(i)).map(|c| Press {
                    key: c.key.clone(),
                    col: ci,
                    was_selected,
                });
            } else if let Some(ci) = hits.col_at(x, y)
                && ui.col != ci
            {
                ui.col = ci;
                ui.row = 0;
            }
            MouseAct::Nothing
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            ui.drop_col = match &ui.press {
                Some(p) => hits.col_at(x, y).filter(|c| *c != p.col),
                None => None,
            };
            MouseAct::Nothing
        }
        MouseEventKind::Up(MouseButton::Left) => {
            ui.drop_col = None;
            let Some(p) = ui.press.take() else {
                return MouseAct::Nothing;
            };
            match hits.col_at(x, y) {
                Some(ci) if ci != p.col => MouseAct::Move(p.key, Status::ALL[ci]),
                _ => {
                    let same = hits.card_at(x, y) == Some((ui.col, ui.row));
                    if same && p.was_selected {
                        ui.detail = true;
                    }
                    MouseAct::Nothing
                }
            }
        }
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            // The column under the pointer scrolls, focused or not.
            if let Some(ci) = hits.col_at(x, y)
                && ci != ui.col
            {
                ui.col = ci;
                ui.row = 0;
            }
            let len = columns.get(ui.col).map_or(0, Vec::len);
            ui.row = if m.kind == MouseEventKind::ScrollDown {
                (ui.row + 1).min(len.saturating_sub(1))
            } else {
                ui.row.saturating_sub(1)
            };
            MouseAct::Nothing
        }
        _ => MouseAct::Nothing,
    }
}

/// Moves card `key` to column `to` and selects it there.
fn move_card_to(ws: &std::path::Path, key: &str, to: Status, board: &mut Board, ui: &mut BoardUi) {
    let _ = Board::update(ws, |b| {
        if let Some(c) = b.card_mut(key) {
            c.set_status(to, "you");
        }
    });
    *board = Board::load(ws);
    ui.col = to.index();
    ui.row = board
        .column(to)
        .iter()
        .filter(|c| c.space == ui.space)
        .position(|c| c.key == key)
        .unwrap_or(0);
    ui.message = Some(format!("{key} → {}", to.label()));
}

impl Default for BoardUi {
    fn default() -> Self {
        Self {
            space: Space::Personal,
            // Start on To do: where new cards go and work is picked from.
            col: Status::Todo.index(),
            row: 0,
            typing: None,
            confirm_delete: None,
            detail: false,
            detail_scroll: 0,
            message: None,
            press: None,
            drop_col: None,
            query: String::new(),
            filter: CardFilter::All,
            lanes: false,
        }
    }
}

/// The end of `s`, at most `n` characters (what's being typed is at the end).
fn tail(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        s.to_string()
    } else {
        format!("…{}", s.chars().skip(count - n).collect::<String>())
    }
}

/// Puts a comment in the ticket's outbox; false when the card has no ticket.
fn queue_comment(
    ws: &std::path::Path,
    key: &str,
    body: String,
    internal: bool,
) -> std::io::Result<bool> {
    Board::update(ws, |b| {
        let Some(c) = b.card_mut(key) else {
            return false;
        };
        let Some(r) = c.remote.as_mut() else {
            return false;
        };
        r.outbox
            .push(dcode_ai_common::board::OutComment { body, internal });
        c.updated = jiff::Timestamp::now();
        true
    })
}

fn priority_chip(p: Priority) -> Span<'static> {
    let (text, color) = match p {
        Priority::Urgent => ("⏫ urgent", theme::error()),
        Priority::High => ("▲ high", theme::warn()),
        Priority::Medium => ("■ med", theme::muted()),
        Priority::Low => ("▽ low", theme::muted()),
    };
    Span::styled(text, Style::default().fg(color))
}

fn status_color(s: Status) -> Color {
    match s {
        Status::Backlog => theme::muted(),
        Status::Todo => theme::text(),
        Status::InProgress => theme::accent(),
        Status::Review => theme::warn(),
        Status::Done => theme::success(),
    }
}

fn truncate(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(w.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

/// The title in at most two lines of `w`.
fn title_rows(title: &str, w: usize) -> Vec<String> {
    let w = w.max(4);
    let mut rows: Vec<String> = vec![String::new()];
    for word in title.split_whitespace() {
        let n = rows.len();
        let cur = &mut rows[n - 1];
        if cur.is_empty() {
            cur.push_str(word);
        } else if cur.chars().count() + 1 + word.chars().count() <= w || n >= 2 {
            cur.push(' ');
            cur.push_str(word);
        } else {
            rows.push(word.to_string());
        }
    }
    rows.into_iter().map(|r| truncate(&r, w)).collect()
}

/// A card's inside lines (its box adds the border), `w` wide.
fn card_lines(board: &Board, c: &Card, w: usize) -> Vec<Line<'static>> {
    let blockers = board.open_blockers(c);
    let blocked = !blockers.is_empty() && c.status != Status::Done;
    let key = c.shown_key().to_string();
    let chip = priority_chip(c.priority);
    let pad = w.saturating_sub(key.chars().count() + chip.content.chars().count());
    let mut lines = vec![Line::from(vec![
        Span::styled(
            key,
            Style::default()
                .fg(theme::accent())
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(pad)),
        chip,
    ])];
    let title_style = if blocked {
        Style::default().fg(theme::muted())
    } else {
        Style::default().fg(theme::text())
    };
    for r in title_rows(&c.title, w) {
        lines.push(Line::from(Span::styled(r, title_style)));
    }
    // The details line: who, where it stands, what holds it.
    let mut meta: Vec<Span<'static>> = Vec::new();
    let add = |s: Span<'static>, meta: &mut Vec<Span<'static>>| {
        if !meta.is_empty() {
            meta.push(Span::styled(" · ", Style::default().fg(theme::border())));
        }
        meta.push(s);
    };
    match c.push {
        Some(Push::Create) => add(
            Span::styled("⟳ making ticket", Style::default().fg(theme::warn())),
            &mut meta,
        ),
        Some(Push::Status) => add(
            Span::styled("⟳ moving", Style::default().fg(theme::warn())),
            &mut meta,
        ),
        None => {}
    }
    if let Some(act) = c
        .remote
        .as_ref()
        .map(|r| r.activity.as_str())
        .filter(|a| !a.is_empty())
    {
        add(
            Span::styled(
                format!("● {}", truncate(act, 18)),
                Style::default()
                    .fg(theme::accent())
                    .add_modifier(Modifier::BOLD),
            ),
            &mut meta,
        );
    }
    if let Some(a) = &c.assignee {
        add(
            Span::styled(
                format!("@{}", truncate(a, 12)),
                Style::default().fg(theme::muted()),
            ),
            &mut meta,
        );
    }
    if let Some(r) = &c.remote
        && !r.status.is_empty()
        && !r.status.eq_ignore_ascii_case(c.status.label())
    {
        add(
            Span::styled(truncate(&r.status, 14), Style::default().fg(theme::muted())),
            &mut meta,
        );
    }
    if blocked {
        add(
            Span::styled(
                format!("⛓ {}", truncate(&blockers.join(","), 14)),
                Style::default().fg(theme::error()),
            ),
            &mut meta,
        );
    }
    if c.gate {
        add(
            Span::styled("◆ gate", Style::default().fg(theme::warn())),
            &mut meta,
        );
    }
    if let Some(m) = c
        .milestone
        .as_deref()
        .and_then(|m| board.milestone_title(m))
    {
        add(
            Span::styled(
                format!("⚑ {}", truncate(m, 12)),
                Style::default().fg(theme::muted()),
            ),
            &mut meta,
        );
    }
    if !meta.is_empty() {
        lines.push(Line::from(meta));
    }
    lines
}

/// The header's sync note.
fn sync_line(board: &Board, g: &TuiSessionState) -> String {
    let Some(link) = &board.jira else {
        return "Jira not linked · /board jira <PROJECT>".into();
    };
    let status = g.board_syncer.as_ref().map(|s| s.status());
    let when = link.last_sync.map(|t| {
        t.to_zoned_datetime(jiff::tz::TimeZone::system())
            .strftime("%H:%M")
            .to_string()
    });
    match (status, when) {
        (Some(s), _) if s.starts_with("syncing") => "⇄ syncing…".into(),
        (Some(s), Some(w)) if s.contains('⚠') => format!("⇄ {w} · {s}"),
        (_, Some(w)) => format!("⇄ synced {w}"),
        (Some(s), None) => format!("⇄ {s}"),
        (None, None) => "⇄ not synced yet · s syncs".into(),
    }
}

/// `o`: the selected card's Jira ticket in the browser.
fn open_remote(selected: &Option<Card>, ui: &mut BoardUi) {
    ui.message = Some(match selected.as_ref().and_then(|c| c.remote.as_ref()) {
        Some(r) if !r.url.is_empty() => match crate::tui::app::open_link_in_system(&r.url) {
            Ok(()) => format!("opened {}", r.key),
            Err(e) => format!("couldn't open {}: {e}", r.url),
        },
        Some(r) => format!("{} has no link yet", r.key),
        None => "this card isn't a Jira ticket".into(),
    });
}

/// Run the board until closed. `r` sends the head-agent prompt through
/// `cmd_tx`.
pub(crate) fn run_board_overlay(
    state: &Arc<Mutex<TuiSessionState>>,
    cmd_tx: &UnboundedSender<TuiCmd>,
) -> anyhow::Result<()> {
    use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen};
    execute!(
        stdout(),
        EnterAlternateScreen,
        crossterm::event::EnableMouseCapture
    )?;
    let backend = ratatui::backend::CrosstermBackend::new(stdout());
    let mut term = ratatui::Terminal::new(backend)?;
    term.clear()?;
    let ws = state
        .lock()
        .map(|g| g.workspace_root.clone())
        .unwrap_or_else(|_| PathBuf::from("."));
    let mut board = Board::load(&ws);
    let mut loaded = Instant::now();
    let mut ui = BoardUi::default();
    // A linked board with no personal cards opens on Jira.
    if board.jira.is_some() && board.in_space(Space::Personal).next().is_none() {
        ui.space = Space::Jira;
    }
    let kick = |state: &Arc<Mutex<TuiSessionState>>| {
        if let Ok(g) = state.lock()
            && let Some(s) = &g.board_syncer
        {
            s.kick();
        }
    };
    // Where things were drawn, for the mouse.
    let mut hits = Hits::default();

    let res: anyhow::Result<()> = (|| {
        loop {
            if loaded.elapsed() > Duration::from_millis(500) && ui.typing.is_none() {
                board = Board::load(&ws);
                loaded = Instant::now();
            }
            let (open, sync_text) = state
                .lock()
                .map(|g| (g.board_open, sync_line(&board, &g)))
                .unwrap_or((false, String::new()));
            if !open {
                return Ok(());
            }
            let space = ui.space;
            // Live while typing the search.
            let query = match &ui.typing {
                Some((Typing::Search, buf)) => buf.clone(),
                _ => ui.query.clone(),
            };
            let columns: Vec<Vec<Card>> = Status::ALL
                .iter()
                .map(|s| {
                    let mut col: Vec<Card> = board
                        .column(*s)
                        .into_iter()
                        .filter(|c| c.space == space)
                        .filter(|c| ui.filter.keeps(c) && card_matches(c, &query))
                        .cloned()
                        .collect();
                    if ui.lanes {
                        // Stable: each lane keeps the column's order;
                        // cards without a lane go last.
                        col.sort_by_key(|c| {
                            let l = board.lane_of(c);
                            (l.is_empty(), l)
                        });
                    }
                    col
                })
                .collect();
            ui.col = ui.col.min(Status::ALL.len() - 1);
            ui.row = ui.row.min(columns[ui.col].len().saturating_sub(1));
            let selected: Option<Card> = columns[ui.col].get(ui.row).cloned();
            // Opening a card is reading what happened to it.
            if ui.detail
                && let Some(c) = &selected
                && c.remote.as_ref().is_some_and(|r| !r.activity.is_empty())
            {
                let key = c.key.clone();
                let _ = Board::update(&ws, |b| {
                    if let Some(r) = b.card_mut(&key).and_then(|c| c.remote.as_mut()) {
                        r.activity.clear();
                    }
                });
            }

            let size = term.size()?;
            let area = Rect::new(0, 0, size.width, size.height);
            let rows = Layout::vertical([
                Constraint::Length(2),
                Constraint::Min(4),
                Constraint::Length(1),
            ])
            .split(area);
            // Narrow terminals show three columns around the selected one.
            let visible: Vec<usize> = if area.width >= 100 {
                (0..Status::ALL.len()).collect()
            } else {
                let start = ui.col.saturating_sub(1).min(Status::ALL.len() - 3);
                (start..start + 3).collect()
            };
            let cols = Layout::horizontal(
                visible
                    .iter()
                    .map(|_| Constraint::Ratio(1, visible.len() as u32))
                    .collect::<Vec<_>>(),
            )
            .spacing(1)
            .split(rows[1]);
            hits = Hits {
                cols: vec![Rect::default(); Status::ALL.len()],
                ..Default::default()
            };

            // The header: the two spaces as tabs, counts, the sync note.
            let personal = board.in_space(Space::Personal).count();
            let jira_n = board.in_space(Space::Jira).count();
            let tab = |label: String, on: bool| -> Span<'static> {
                if on {
                    Span::styled(
                        format!(" {label} "),
                        Style::default()
                            .fg(theme::on_accent())
                            .bg(theme::accent())
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::styled(format!(" {label} "), Style::default().fg(theme::muted()))
                }
            };
            let jira_label = match &board.jira {
                Some(l) => {
                    let mut t = format!("Jira {}", l.project);
                    if let Some(v) = l.active_view() {
                        t = format!("Jira {}", v.name);
                    }
                    if let Some(a) = l.assignee.as_ref().filter(|_| l.active_view().is_none()) {
                        t.push_str(&format!(" · {a}"));
                    }
                    if l.sprint {
                        t.push_str(" · sprint");
                    }
                    format!("{t} · {jira_n}")
                }
                None => "Jira".into(),
            };
            let total: usize = columns.iter().map(Vec::len).sum();
            let ready = board.ready().iter().filter(|c| c.space == space).count();
            let done = columns[Status::Done.index()].len();
            let mut head = vec![
                Span::styled(
                    " ▦ Board  ",
                    Style::default()
                        .fg(theme::text())
                        .add_modifier(Modifier::BOLD),
                ),
                tab(format!("Personal · {personal}"), space == Space::Personal),
                Span::raw(" "),
                tab(jira_label, space == Space::Jira),
                Span::styled(
                    format!("   {total} cards · {ready} ready · {done} done"),
                    Style::default().fg(theme::muted()),
                ),
            ];
            // The tabs are clickable.
            let x_of = |n: usize| -> u16 { head[..n].iter().map(|s| s.width() as u16).sum() };
            hits.tabs = vec![
                (
                    Rect::new(rows[0].x + x_of(1), rows[0].y, head[1].width() as u16, 1),
                    Space::Personal,
                ),
                (
                    Rect::new(rows[0].x + x_of(3), rows[0].y, head[3].width() as u16, 1),
                    Space::Jira,
                ),
            ];
            // What narrows the board right now.
            let mut narrowing = Vec::new();
            if !ui.query.is_empty() {
                narrowing.push(format!("“{}”", ui.query));
            }
            if ui.filter != CardFilter::All {
                narrowing.push(ui.filter.label());
            }
            if ui.lanes {
                narrowing.push("lanes".into());
            }
            if !narrowing.is_empty() {
                head.push(Span::styled(
                    format!(" · {}", narrowing.join(" · ")),
                    Style::default().fg(theme::accent()),
                ));
            }
            let right = format!("{sync_text}  ");
            let used: usize = head.iter().map(|s| s.content.chars().count()).sum();
            let pad = (area.width as usize).saturating_sub(used + right.chars().count());
            head.push(Span::raw(" ".repeat(pad)));
            head.push(Span::styled(
                right,
                Style::default().fg(if sync_text.contains('⚠') {
                    theme::warn()
                } else {
                    theme::muted()
                }),
            ));

            let footer = match (&ui.typing, &ui.message, &ui.confirm_delete) {
                (Some((Typing::Search, buf)), _, _) => format!(
                    " Search cards: {buf}▏   Enter keeps it · Esc clears"
                ),
                (Some((Typing::NewCard, buf)), _, _) => format!(
                    " New {} card in {}: {buf}▏   Enter adds · Esc cancels",
                    if space == Space::Jira {
                        "Jira"
                    } else {
                        "personal"
                    },
                    Status::ALL[ui.col].label()
                ),
                (Some((Typing::Rename(k), buf)), _, _) => format!(" Rename {k}: {buf}▏"),
                (Some((Typing::Blockers(k), buf)), _, _) => {
                    format!(" {k} is blocked by (keys or numbers, comma separated): {buf}▏")
                }
                (Some((Typing::Describe(k), buf)), _, _) => format!(" {k} description: {buf}▏"),
                (Some((Typing::Assignee(k), buf)), _, _) => {
                    format!(" {k} assignee (blank clears it): {buf}▏")
                }
                (Some((Typing::Transition(k), buf)), _, _) => {
                    let can = board
                        .card(k)
                        .and_then(|c| c.remote.as_ref())
                        .map(|r| {
                            r.transitions
                                .iter()
                                .enumerate()
                                .map(|(i, t)| format!("{} {}", i + 1, t.label()))
                                .collect::<Vec<_>>()
                                .join(" · ")
                        })
                        .unwrap_or_default();
                    if can.is_empty() {
                        format!(" Move {k} — transition or status name (s syncs to list them): {buf}▏")
                    } else {
                        format!(" Move {k}: {can} — number or name: {buf}▏")
                    }
                }
                (Some((Typing::Comment { key, internal }, buf)), _, _) => format!(
                    " {} on {key}: {}▏   Enter sends · Esc cancels",
                    if *internal { "Internal note" } else { "Comment" },
                    tail(buf, 120)
                ),
                (Some((Typing::Worklog(k), buf)), _, _) => format!(
                    " Log time on {k} (e.g. 2h 30m reviewed the PR): {}▏   Enter logs · Esc cancels",
                    tail(buf, 120)
                ),
                (Some((Typing::Download(k), buf)), _, _) => {
                    let list = board
                        .card(k)
                        .and_then(|c| c.remote.as_ref())
                        .map(|r| {
                            r.attachments
                                .iter()
                                .enumerate()
                                .map(|(i, a)| format!("{} {}", i + 1, a.filename))
                                .collect::<Vec<_>>()
                                .join(" · ")
                        })
                        .unwrap_or_default();
                    format!(" Download from {k}: {list} — number or `all`: {buf}▏")
                }
                (Some((Typing::Reply(k), buf)), _, _) => {
                    let to = board
                        .card(k)
                        .and_then(|c| c.remote.as_ref())
                        .and_then(|r| r.comments.first())
                        .map(|c| c.author.clone())
                        .unwrap_or_default();
                    format!(" Reply to {to} on {k}: {}▏   Enter sends · Esc cancels", tail(buf, 120))
                }
                (None, _, Some(k)) => {
                    format!(" Delete {k}? x again deletes, any other key keeps it")
                }
                (None, Some(m), None) => format!(" {m}"),
                _ => " t Personal/Jira · ←→↑↓ · ⇧←/→ move card · n new · e edit · p priority · b blockers · g gate · ⏎ details · / search · f filter · w lanes · o open in Jira · s sync · v view · r run · q close".into(),
            };

            term.draw(|frame| {
                frame.render_widget(
                    Block::default().style(Style::default().bg(theme::bg())),
                    area,
                );
                frame.render_widget(
                    Paragraph::new(vec![Line::from(head.clone()), Line::default()]),
                    rows[0],
                );
                for (slot, &ci) in visible.iter().enumerate() {
                    let rect = cols[slot];
                    hits.cols[ci] = rect;
                    let status = Status::ALL[ci];
                    let cards = &columns[ci];
                    let focused = ci == ui.col;
                    let drop_here = ui.drop_col == Some(ci);
                    let col_block = Block::default()
                        .borders(Borders::TOP)
                        .border_type(BorderType::Thick)
                        .border_style(Style::default().fg(if drop_here {
                            theme::accent()
                        } else if focused {
                            status_color(status)
                        } else {
                            theme::border()
                        }))
                        .title(Line::from(vec![
                            Span::styled(
                                format!(" {} ", status.label()),
                                Style::default()
                                    .fg(status_color(status))
                                    .add_modifier(Modifier::BOLD),
                            ),
                            match board.wip_limit(status) {
                                // Over the limit: the count in the error colour.
                                Some(limit) => {
                                    let n = board
                                        .column(status)
                                        .iter()
                                        .filter(|c| c.space == space)
                                        .count();
                                    Span::styled(
                                        format!("{n}/{limit} "),
                                        Style::default().fg(if n as u32 > limit {
                                            theme::error()
                                        } else {
                                            theme::muted()
                                        }),
                                    )
                                }
                                None => Span::styled(
                                    format!("{} ", cards.len()),
                                    Style::default().fg(theme::muted()),
                                ),
                            },
                        ]));
                    let inner = col_block.inner(rect);
                    frame.render_widget(col_block, rect);
                    if cards.is_empty() {
                        let hint = if ci == Status::Todo.index() && total == 0 {
                            match space {
                                Space::Personal => " n adds a card · /board plan <goal>",
                                Space::Jira if board.jira.is_none() => {
                                    " /board jira <PROJECT> links Jira"
                                }
                                Space::Jira => " n makes a Jira ticket · s syncs",
                            }
                        } else {
                            ""
                        };
                        frame.render_widget(
                            Paragraph::new(Span::styled(hint, Style::default().fg(theme::muted())))
                                .wrap(Wrap { trim: true }),
                            inner,
                        );
                        continue;
                    }
                    let w = inner.width.saturating_sub(4) as usize;
                    let blocks: Vec<Vec<Line>> =
                        cards.iter().map(|c| card_lines(&board, c, w)).collect();
                    // Swimlanes: a heading row above the first card of each.
                    let lane_heads: Vec<Option<String>> = (0..cards.len())
                        .map(|i| {
                            if !ui.lanes {
                                return None;
                            }
                            let l = board.lane_of(&cards[i]);
                            let prev = (i > 0).then(|| board.lane_of(&cards[i - 1]));
                            (prev.as_deref() != Some(l.as_str())).then(|| {
                                if l.is_empty() {
                                    "no parent".to_string()
                                } else {
                                    l
                                }
                            })
                        })
                        .collect();
                    // Scroll so the selected card shows.
                    let height =
                        |i: usize| blocks[i].len() as u16 + 2 + u16::from(lane_heads[i].is_some());
                    let mut start = 0usize;
                    if focused {
                        let last = ui.row.min(blocks.len() - 1);
                        while start < last
                            && (start..=last).map(height).sum::<u16>() + 1 > inner.height
                        {
                            start += 1;
                        }
                    }
                    let bottom = inner.y + inner.height;
                    let mut y = inner.y;
                    if start > 0 {
                        frame.render_widget(
                            Paragraph::new(Span::styled(
                                format!(" ↑ {start} more"),
                                Style::default().fg(theme::muted()),
                            )),
                            Rect::new(inner.x, y, inner.width, 1),
                        );
                        y += 1;
                    }
                    for (i, lines) in blocks.into_iter().enumerate().skip(start) {
                        let h = lines.len() as u16 + 2;
                        let head = u16::from(lane_heads[i].is_some());
                        if y + h + head > bottom {
                            if y < bottom {
                                frame.render_widget(
                                    Paragraph::new(Span::styled(
                                        format!(" ↓ {} more", cards.len() - i),
                                        Style::default().fg(theme::muted()),
                                    )),
                                    Rect::new(inner.x, y, inner.width, 1),
                                );
                            }
                            break;
                        }
                        if let Some(lane) = &lane_heads[i] {
                            frame.render_widget(
                                Paragraph::new(Span::styled(
                                    truncate(&format!("▸ {lane}"), inner.width as usize),
                                    Style::default()
                                        .fg(theme::accent())
                                        .add_modifier(Modifier::BOLD),
                                )),
                                Rect::new(inner.x, y, inner.width, 1),
                            );
                            y += 1;
                        }
                        let r = Rect::new(inner.x, y, inner.width, h);
                        let sel = focused && i == ui.row;
                        let border = if sel {
                            theme::accent()
                        } else if cards[i].status == Status::Done {
                            theme::success()
                        } else {
                            theme::border()
                        };
                        let mut b = Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .border_style(Style::default().fg(border))
                            .padding(Padding::horizontal(1));
                        if sel {
                            b = b.style(Style::default().bg(theme::surface()));
                        }
                        frame.render_widget(Paragraph::new(Text::from(lines)).block(b), r);
                        hits.cards.push((r, ci, i));
                        y += h;
                    }
                }
                if !ui.detail {
                    ui.detail_scroll = 0;
                }
                if ui.detail
                    && let Some(c) = &selected
                {
                    let w = (area.width * 4 / 5).clamp(44.min(area.width), 120.min(area.width));
                    let h = (rows[1].height * 9 / 10).max(12).min(rows[1].height);
                    let r = Rect::new(
                        area.width.saturating_sub(w) / 2,
                        rows[1].y + rows[1].height.saturating_sub(h) / 2,
                        w,
                        h,
                    );
                    hits.detail = Some(r);
                    frame.render_widget(Clear, r);
                    let block = Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(theme::accent()))
                        .style(Style::default().bg(theme::bg()))
                        .title(Span::styled(
                            format!(" {} ", c.shown_key()),
                            Style::default()
                                .fg(theme::accent())
                                .add_modifier(Modifier::BOLD),
                        ))
                        .padding(Padding::new(2, 2, 1, 0));
                    let inner = block.inner(r);
                    frame.render_widget(block, r);
                    // The body scrolls; the key hints stay at the bottom.
                    let parts =
                        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(inner);
                    let lines =
                        crate::tui::card_view::card_view_lines(&board, c, parts[0].width as usize);
                    let max_scroll = (lines.len() as u16).saturating_sub(parts[0].height);
                    ui.detail_scroll = ui.detail_scroll.min(max_scroll);
                    let more = ui.detail_scroll < max_scroll;
                    frame.render_widget(
                        Paragraph::new(Text::from(lines))
                            .scroll((ui.detail_scroll, 0))
                            .style(Style::default().fg(theme::text()).bg(theme::bg())),
                        parts[0],
                    );
                    let mut hint = crate::tui::card_view::hints(
                        c.remote.is_some(),
                        parts[1].width.saturating_sub(4) as usize,
                    );
                    if more {
                        hint.spans
                            .push(Span::styled("↓ more", Style::default().fg(theme::warn())));
                    }
                    frame.render_widget(
                        Paragraph::new(hint).style(Style::default().bg(theme::bg())),
                        parts[1],
                    );
                }
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        truncate(&footer, area.width as usize),
                        Style::default().fg(
                            if ui.typing.is_some() || ui.confirm_delete.is_some() {
                                theme::text()
                            } else {
                                theme::muted()
                            },
                        ),
                    )))
                    .style(Style::default().bg(theme::surface())),
                    rows[2],
                );
            })?;

            if !poll(Duration::from_millis(250))? {
                continue;
            }
            let ev = read()?;
            match ev {
                Event::Mouse(m) => match on_mouse(&mut ui, &hits, &columns, m) {
                    MouseAct::Nothing => {}
                    MouseAct::Space => {
                        if ui.space == Space::Jira && board.jira.is_none() {
                            ui.message = Some(
                                "Jira isn't linked yet — close the board and run /board jira <PROJECT-KEY>"
                                    .into(),
                            );
                        }
                    }
                    MouseAct::Move(key, to) => {
                        move_card_to(&ws, &key, to, &mut board, &mut ui);
                        if space == Space::Jira {
                            kick(state);
                        }
                    }
                },
                Event::Key(key) if !matches!(key.kind, KeyEventKind::Release) => {
                    ui.message = None;
                    // Typing on the bottom line.
                    if let Some((what, mut buf)) = ui.typing.take() {
                        match key.code {
                            // Esc on the search clears it.
                            KeyCode::Esc if what == Typing::Search => {
                                ui.query.clear();
                                ui.row = 0;
                            }
                            KeyCode::Esc => {}
                            KeyCode::Enter if what == Typing::Search => {
                                ui.query = buf.trim().to_string();
                                ui.row = 0;
                                ui.message = Some(if ui.query.is_empty() {
                                    "showing every card".into()
                                } else {
                                    format!("cards matching “{}” · / then Esc clears", ui.query)
                                });
                            }
                            KeyCode::Enter => {
                                let text = buf.trim().to_string();
                                let result = match &what {
                                    Typing::NewCard if !text.is_empty() => {
                                        let status = Status::ALL[ui.col];
                                        let r = Board::update(&ws, |b| {
                                            b.add(
                                                NewCard {
                                                    title: text.clone(),
                                                    status: Some(if status == Status::Done {
                                                        Status::Todo
                                                    } else {
                                                        status
                                                    }),
                                                    space,
                                                    ..Default::default()
                                                },
                                                "you",
                                            )
                                        });
                                        if space == Space::Jira {
                                            kick(state);
                                        }
                                        r.map(|k| match space {
                                            Space::Jira => {
                                                format!("added {k} — making its Jira ticket…")
                                            }
                                            Space::Personal => format!("added {k}"),
                                        })
                                    }
                                    Typing::Rename(k) if !text.is_empty() => {
                                        Board::update(&ws, |b| {
                                            if let Some(c) = b.card_mut(k) {
                                                c.title = text.chars().take(200).collect();
                                                c.edited();
                                            }
                                        })
                                        .map(|_| format!("renamed {k}"))
                                    }
                                    Typing::Blockers(k) => Board::update(&ws, |b| {
                                        let keys: Vec<String> = text
                                            .split([',', ' '])
                                            .filter(|x| !x.trim().is_empty())
                                            .filter_map(|x| b.resolve_key(x))
                                            .filter(|x| x != k)
                                            .collect();
                                        if let Some(c) = b.card_mut(k) {
                                            c.blocked_by = keys.clone();
                                            c.updated = jiff::Timestamp::now();
                                        }
                                        keys
                                    })
                                    .map(|keys| {
                                        if keys.is_empty() {
                                            format!("{k} isn't blocked")
                                        } else {
                                            format!("{k} is blocked by {}", keys.join(", "))
                                        }
                                    }),
                                    Typing::Describe(k) => Board::update(&ws, |b| {
                                        if let Some(c) = b.card_mut(k) {
                                            c.description = text.chars().take(4000).collect();
                                            c.edited();
                                        }
                                    })
                                    .map(|_| format!("{k}: description updated")),
                                    Typing::Transition(k) if !text.is_empty() => {
                                        let r = Board::update(&ws, |b| {
                                            let r = b.card_mut(k)?.remote.as_mut()?;
                                            let want = match text.parse::<usize>() {
                                                Ok(n) if n >= 1 && n <= r.transitions.len() => {
                                                    r.transitions[n - 1].id.clone()
                                                }
                                                _ => text.clone(),
                                            };
                                            let label = r
                                                .transitions
                                                .iter()
                                                .find(|t| t.matches(&want))
                                                .map(|t| t.label())
                                                .unwrap_or_else(|| want.clone());
                                            r.want_transition = want;
                                            Some(label)
                                        });
                                        kick(state);
                                        r.map(|l| match l {
                                            Some(l) => format!("{k}: {l} — sending to Jira…"),
                                            None => format!("{k} isn't a Jira ticket"),
                                        })
                                    }
                                    Typing::Comment { key: k, internal } if !text.is_empty() => {
                                        let internal = *internal;
                                        let r = queue_comment(&ws, k, text.clone(), internal);
                                        kick(state);
                                        r.map(|ok| {
                                            if ok {
                                                format!(
                                                    "{k}: {} sending…",
                                                    if internal {
                                                        "internal note"
                                                    } else {
                                                        "comment"
                                                    }
                                                )
                                            } else {
                                                format!("{k} isn't a Jira ticket")
                                            }
                                        })
                                    }
                                    Typing::Worklog(k) if !text.is_empty() => {
                                        match crate::jira_sync::parse_worklog(&text) {
                                            None => Ok(format!(
                                                "say how long first, e.g. 2h 30m {text}"
                                            )),
                                            Some(w) => {
                                                let shown = format!("{} {}", w.time, w.comment)
                                                    .trim()
                                                    .to_string();
                                                let r = Board::update(&ws, |b| {
                                                    let r = b.card_mut(k)?.remote.as_mut()?;
                                                    r.worklogs.push(w);
                                                    Some(())
                                                });
                                                kick(state);
                                                r.map(|o| match o {
                                                    Some(()) => format!("{k}: logging {shown}…"),
                                                    None => format!("{k} isn't a Jira ticket"),
                                                })
                                            }
                                        }
                                    }
                                    Typing::Download(k) if !text.is_empty() => {
                                        let r = Board::update(&ws, |b| {
                                            let r = b.card_mut(k)?.remote.as_mut()?;
                                            let ids: Vec<String> = if text
                                                .eq_ignore_ascii_case("all")
                                            {
                                                r.attachments.iter().map(|a| a.id.clone()).collect()
                                            } else {
                                                text.split([',', ' '])
                                                    .filter_map(|n| n.trim().parse::<usize>().ok())
                                                    .filter_map(|n| {
                                                        r.attachments.get(n.wrapping_sub(1))
                                                    })
                                                    .map(|a| a.id.clone())
                                                    .collect()
                                            };
                                            let n = ids.len();
                                            for id in ids {
                                                if !r.downloads.contains(&id) {
                                                    r.downloads.push(id);
                                                }
                                            }
                                            Some(n)
                                        });
                                        kick(state);
                                        r.map(|n| match n {
                                            Some(0) => "no such attachment".to_string(),
                                            Some(n) => {
                                                format!("{k}: downloading {n} attachment(s)…")
                                            }
                                            None => format!("{k} isn't a Jira ticket"),
                                        })
                                    }
                                    Typing::Reply(k) if !text.is_empty() => {
                                        let quote = board
                                            .card(k)
                                            .and_then(|c| c.remote.as_ref())
                                            .and_then(|r| r.comments.first())
                                            .map(|c| {
                                                let first: String = c
                                                    .body
                                                    .lines()
                                                    .next()
                                                    .unwrap_or("")
                                                    .chars()
                                                    .take(160)
                                                    .collect();
                                                format!("> {}: {first}\n\n", c.author)
                                            })
                                            .unwrap_or_default();
                                        let r =
                                            queue_comment(&ws, k, format!("{quote}{text}"), false);
                                        kick(state);
                                        r.map(|ok| {
                                            if ok {
                                                format!("{k}: reply sending…")
                                            } else {
                                                format!("{k} isn't a Jira ticket")
                                            }
                                        })
                                    }
                                    Typing::Assignee(k) => Board::update(&ws, |b| {
                                        if let Some(c) = b.card_mut(k) {
                                            c.assignee = (!text.is_empty()).then(|| text.clone());
                                            c.updated = jiff::Timestamp::now();
                                        }
                                    })
                                    .map(|_| {
                                        if text.is_empty() {
                                            format!("{k}: assignee cleared")
                                        } else {
                                            format!("{k}: assigned to {text}")
                                        }
                                    }),
                                    _ => Ok(String::new()),
                                };
                                ui.message = Some(match result {
                                    Ok(m) if m.is_empty() => "nothing changed".into(),
                                    Ok(m) => m,
                                    Err(e) => format!("could not save the board: {e}"),
                                });
                                board = Board::load(&ws);
                            }
                            KeyCode::Backspace => {
                                buf.pop();
                                ui.typing = Some((what, buf));
                            }
                            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                                let max = match what {
                                    Typing::Comment { .. }
                                    | Typing::Reply(_)
                                    | Typing::Worklog(_) => 4000,
                                    _ => 200,
                                };
                                if buf.chars().count() < max {
                                    buf.push(c);
                                }
                                ui.typing = Some((what, buf));
                            }
                            _ => ui.typing = Some((what, buf)),
                        }
                        continue;
                    }
                    if let Some(k) = ui.confirm_delete.take() {
                        if key.code == KeyCode::Char('x') {
                            let _ = Board::update(&ws, |b| b.remove(&k));
                            board = Board::load(&ws);
                            ui.message = Some(if space == Space::Jira {
                                format!("removed {k} from the board — the Jira ticket itself stays")
                            } else {
                                format!("deleted {k}")
                            });
                        }
                        continue;
                    }
                    if ui.detail {
                        match key.code {
                            KeyCode::Esc | KeyCode::Char('q') => ui.detail = false,
                            KeyCode::Down | KeyCode::Char('j') => {
                                ui.detail_scroll = ui.detail_scroll.saturating_add(1)
                            }
                            KeyCode::Up | KeyCode::Char('k') => {
                                ui.detail_scroll = ui.detail_scroll.saturating_sub(1)
                            }
                            KeyCode::PageDown | KeyCode::Char(' ') => {
                                ui.detail_scroll = ui.detail_scroll.saturating_add(10)
                            }
                            KeyCode::PageUp => {
                                ui.detail_scroll = ui.detail_scroll.saturating_sub(10)
                            }
                            KeyCode::Char('w') | KeyCode::Char('a')
                                if selected.as_ref().is_some_and(|c| c.remote.is_some()) =>
                            {
                                let c = selected.as_ref().expect("checked");
                                let k = c.key.clone();
                                let attachments =
                                    c.remote.as_ref().map_or(0, |r| r.attachments.len());
                                if key.code == KeyCode::Char('w') {
                                    ui.typing = Some((Typing::Worklog(k), String::new()));
                                } else if attachments == 0 {
                                    ui.message = Some(format!(
                                        "{k} has no attachments (s syncs to read them)"
                                    ));
                                } else if attachments == 1 {
                                    ui.typing = Some((Typing::Download(k), "1".into()));
                                } else {
                                    ui.typing = Some((Typing::Download(k), String::new()));
                                }
                            }
                            KeyCode::Char('t')
                            | KeyCode::Char('c')
                            | KeyCode::Char('C')
                            | KeyCode::Char('R') => {
                                match selected.as_ref().filter(|c| c.remote.is_some()) {
                                    None => {
                                        ui.message = Some(
                                            "only a Jira ticket can be moved or commented on"
                                                .into(),
                                        )
                                    }
                                    Some(c) => {
                                        let k = c.key.clone();
                                        ui.typing = Some((
                                            match key.code {
                                                KeyCode::Char('t') => Typing::Transition(k),
                                                KeyCode::Char('c') => Typing::Comment {
                                                    key: k,
                                                    internal: false,
                                                },
                                                KeyCode::Char('C') => Typing::Comment {
                                                    key: k,
                                                    internal: true,
                                                },
                                                _ => Typing::Reply(k),
                                            },
                                            String::new(),
                                        ));
                                    }
                                }
                            }
                            KeyCode::Char('o') => open_remote(&selected, &mut ui),
                            KeyCode::Char('e') => {
                                if let Some(c) = &selected {
                                    ui.typing = Some((
                                        Typing::Describe(c.key.clone()),
                                        c.description.clone(),
                                    ));
                                }
                            }
                            KeyCode::Char('u') => {
                                if let Some(c) = &selected {
                                    ui.typing = Some((
                                        Typing::Assignee(c.key.clone()),
                                        c.assignee.clone().unwrap_or_default(),
                                    ));
                                }
                            }
                            KeyCode::Char('p') => {
                                if let Some(c) = &selected {
                                    let key = c.key.clone();
                                    let _ = Board::update(&ws, |b| {
                                        if let Some(c) = b.card_mut(&key) {
                                            c.priority = c.priority.next();
                                            c.updated = jiff::Timestamp::now();
                                        }
                                    });
                                    board = Board::load(&ws);
                                }
                            }
                            KeyCode::Right | KeyCode::Char('>') | KeyCode::Char('.') => {
                                if let Some(c) = &selected {
                                    let to = c.status.step(1);
                                    if to != c.status {
                                        move_card_to(&ws, &c.key, to, &mut board, &mut ui);
                                        if space == Space::Jira {
                                            kick(state);
                                        }
                                    }
                                }
                            }
                            KeyCode::Left | KeyCode::Char('<') | KeyCode::Char(',') => {
                                if let Some(c) = &selected {
                                    let to = c.status.step(-1);
                                    if to != c.status {
                                        move_card_to(&ws, &c.key, to, &mut board, &mut ui);
                                        if space == Space::Jira {
                                            kick(state);
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }
                    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
                    let move_card = |step: i32, board: &mut Board, ui: &mut BoardUi| {
                        let Some(c) = &selected else { return };
                        let to = c.status.step(step);
                        if to != c.status {
                            move_card_to(&ws, &c.key, to, board, ui);
                        }
                    };
                    let step = match key.code {
                        KeyCode::Right if shift => Some(1),
                        KeyCode::Left if shift => Some(-1),
                        KeyCode::Char('>') | KeyCode::Char('.') => Some(1),
                        KeyCode::Char('<') | KeyCode::Char(',') => Some(-1),
                        _ => None,
                    };
                    if let Some(step) = step {
                        move_card(step, &mut board, &mut ui);
                        if space == Space::Jira {
                            kick(state);
                        }
                        continue;
                    }
                    match key.code {
                        KeyCode::Esc | KeyCode::Char('q') => {
                            if let Ok(mut g) = state.lock() {
                                g.board_open = false;
                            }
                            return Ok(());
                        }
                        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                            if let Ok(mut g) = state.lock() {
                                g.board_open = false;
                            }
                            return Ok(());
                        }
                        KeyCode::Char('t') | KeyCode::Tab | KeyCode::BackTab => {
                            ui.space = match ui.space {
                                Space::Personal => Space::Jira,
                                Space::Jira => Space::Personal,
                            };
                            ui.row = 0;
                            if ui.space == Space::Jira && board.jira.is_none() {
                                ui.message = Some(
                                    "Jira isn't linked yet — close the board and run /board jira <PROJECT-KEY>"
                                        .into(),
                                );
                            }
                        }
                        KeyCode::Right | KeyCode::Char('l') => {
                            ui.col = (ui.col + 1).min(Status::ALL.len() - 1);
                            ui.row = 0;
                        }
                        KeyCode::Left | KeyCode::Char('h') => {
                            ui.col = ui.col.saturating_sub(1);
                            ui.row = 0;
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            ui.row = (ui.row + 1).min(columns[ui.col].len().saturating_sub(1))
                        }
                        KeyCode::Up | KeyCode::Char('k') => ui.row = ui.row.saturating_sub(1),
                        KeyCode::Char('n') | KeyCode::Char('a') => {
                            if space == Space::Jira && board.jira.is_none() {
                                ui.message =
                                    Some("link Jira first: /board jira <PROJECT-KEY>".into());
                            } else {
                                ui.typing = Some((Typing::NewCard, String::new()));
                            }
                        }
                        KeyCode::Char('e') => {
                            if let Some(c) = &selected {
                                ui.typing = Some((Typing::Rename(c.key.clone()), c.title.clone()));
                            }
                        }
                        KeyCode::Char('b') => {
                            if let Some(c) = &selected {
                                ui.typing = Some((
                                    Typing::Blockers(c.key.clone()),
                                    c.blocked_by.join(", "),
                                ));
                            }
                        }
                        KeyCode::Char('p') => {
                            if let Some(c) = &selected {
                                let key = c.key.clone();
                                let _ = Board::update(&ws, |b| {
                                    if let Some(c) = b.card_mut(&key) {
                                        c.priority = c.priority.next();
                                        c.updated = jiff::Timestamp::now();
                                    }
                                });
                                board = Board::load(&ws);
                            }
                        }
                        KeyCode::Char('g') => {
                            if let Some(c) = &selected {
                                let key = c.key.clone();
                                let _ = Board::update(&ws, |b| {
                                    if let Some(c) = b.card_mut(&key) {
                                        c.gate = !c.gate;
                                        c.updated = jiff::Timestamp::now();
                                    }
                                });
                                board = Board::load(&ws);
                                ui.message = Some(match board.card(&key).map(|c| c.gate) {
                                    Some(true) => format!(
                                        "{key} has a review gate: it waits in Review for you"
                                    ),
                                    _ => format!("{key}: no review gate"),
                                });
                            }
                        }
                        KeyCode::Char('x') | KeyCode::Delete => {
                            if let Some(c) = &selected {
                                ui.confirm_delete = Some(c.key.clone());
                            }
                        }
                        KeyCode::Char('o') => open_remote(&selected, &mut ui),
                        KeyCode::Char('s') => {
                            if board.jira.is_some() {
                                kick(state);
                                ui.message = Some("syncing with Jira…".into());
                            } else {
                                ui.message = Some(
                                    "nothing to sync: /board jira <PROJECT-KEY> links Jira".into(),
                                );
                            }
                        }
                        KeyCode::Enter => ui.detail = selected.is_some(),
                        KeyCode::Char('/') => {
                            ui.typing = Some((Typing::Search, ui.query.clone()));
                        }
                        KeyCode::Char('f') => {
                            let cards: Vec<&Card> = board.in_space(space).collect();
                            ui.filter = ui.filter.next(&cards);
                            ui.row = 0;
                            ui.message = Some(match &ui.filter {
                                CardFilter::All => "showing every card".into(),
                                f => format!("showing {} · f for the next filter", f.label()),
                            });
                        }
                        KeyCode::Char('w') => {
                            ui.lanes = !ui.lanes;
                            ui.message = Some(if ui.lanes {
                                "swimlanes: cards grouped by parent / milestone".into()
                            } else {
                                "swimlanes off".into()
                            });
                        }
                        KeyCode::Char('v') => {
                            let r = Board::update(&ws, |b| {
                                let l = b.jira.as_mut()?;
                                if l.views.is_empty() {
                                    return Some(None);
                                }
                                // default → each view → default
                                let next = match l.active_view().map(|v| v.name.clone()) {
                                    None => Some(l.views[0].name.clone()),
                                    Some(cur) => {
                                        let i =
                                            l.views.iter().position(|v| v.name == cur).unwrap_or(0);
                                        l.views.get(i + 1).map(|v| v.name.clone())
                                    }
                                };
                                l.view = next.clone();
                                b.drop_synced();
                                Some(Some(next.unwrap_or_else(|| "default".into())))
                            });
                            board = Board::load(&ws);
                            ui.message = Some(match r {
                                Ok(Some(Some(name))) => {
                                    kick(state);
                                    format!("view: {name} — syncing…")
                                }
                                Ok(Some(None)) => {
                                    "no saved views — /board jira view add <name> <JQL>".into()
                                }
                                Ok(None) => "Jira isn't linked".into(),
                                Err(e) => format!("could not save the board: {e}"),
                            });
                        }
                        KeyCode::Char('r') => {
                            let _ = cmd_tx.send(TuiCmd::Submit("/board run".into()));
                            if let Ok(mut g) = state.lock() {
                                g.board_open = false;
                            }
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                _ => {}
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

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[Line]) -> String {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    #[test]
    fn a_card_shows_its_key_priority_blockers_and_gate() {
        let mut b = Board::new("DCO");
        b.add(
            NewCard {
                title: "API".into(),
                ..Default::default()
            },
            "",
        );
        b.add(
            NewCard {
                title: "Checkout page with Stripe and a long title that wraps".into(),
                blocked_by: vec!["DCO-1".into()],
                gate: true,
                milestone: Some("Launch".into()),
                priority: Some(Priority::High),
                ..Default::default()
            },
            "",
        );
        let c = b.card("DCO-2").unwrap().clone();
        let t = text(&card_lines(&b, &c, 26));
        assert!(t.starts_with("DCO-2"), "{t}");
        assert!(t.lines().next().unwrap().ends_with("▲ high"), "{t}");
        assert!(t.contains("◆ gate") && t.contains("⛓ DCO-1") && t.contains("⚑ Launch"));
        assert!(t.lines().count() <= 4, "{t}");
    }

    #[test]
    fn a_jira_card_waiting_for_its_ticket_says_so() {
        let mut b = Board::new("DCO");
        b.add(
            NewCard {
                title: "Apple Pay".into(),
                space: Space::Jira,
                ..Default::default()
            },
            "",
        );
        let c = b.card("DCO-1").unwrap().clone();
        assert!(text(&card_lines(&b, &c, 30)).contains("⟳ making ticket"));
    }

    fn ev(kind: MouseEventKind, column: u16, row: u16) -> crossterm::event::MouseEvent {
        crossterm::event::MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// Two columns (To do at x 0..20, In progress at 20..40), two cards in To do.
    fn layout() -> (Hits, Vec<Vec<Card>>) {
        let mut b = Board::new("DCO");
        for t in ["one", "two"] {
            b.add(
                NewCard {
                    title: t.into(),
                    ..Default::default()
                },
                "",
            );
        }
        let todo = Status::Todo.index();
        let doing = Status::InProgress.index();
        let mut columns = vec![Vec::new(); Status::ALL.len()];
        columns[todo] = b.column(Status::Todo).into_iter().cloned().collect();
        let mut cols = vec![Rect::default(); Status::ALL.len()];
        cols[todo] = Rect::new(0, 2, 20, 20);
        cols[doing] = Rect::new(20, 2, 20, 20);
        let hits = Hits {
            cards: vec![
                (Rect::new(0, 3, 20, 4), todo, 0),
                (Rect::new(0, 7, 20, 4), todo, 1),
            ],
            cols,
            tabs: vec![
                (Rect::new(10, 0, 8, 1), Space::Personal),
                (Rect::new(19, 0, 6, 1), Space::Jira),
            ],
            detail: None,
        };
        (hits, columns)
    }

    const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
    const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);
    const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);

    #[test]
    fn clicking_a_tab_switches_space() {
        let (hits, columns) = layout();
        let mut ui = BoardUi::default();
        assert_eq!(
            on_mouse(&mut ui, &hits, &columns, ev(DOWN, 20, 0)),
            MouseAct::Space
        );
        assert_eq!(ui.space, Space::Jira);
        on_mouse(&mut ui, &hits, &columns, ev(DOWN, 12, 0));
        assert_eq!(ui.space, Space::Personal);
    }

    #[test]
    fn click_selects_and_a_second_click_shows_the_card() {
        let (hits, columns) = layout();
        let mut ui = BoardUi::default();
        on_mouse(&mut ui, &hits, &columns, ev(DOWN, 5, 8));
        on_mouse(&mut ui, &hits, &columns, ev(UP, 5, 8));
        assert_eq!(
            (ui.col, ui.row, ui.detail),
            (Status::Todo.index(), 1, false)
        );
        on_mouse(&mut ui, &hits, &columns, ev(DOWN, 5, 8));
        on_mouse(&mut ui, &hits, &columns, ev(UP, 5, 8));
        assert!(ui.detail);
        // A click outside the details closes them.
        let hits = Hits {
            detail: Some(Rect::new(30, 5, 10, 5)),
            ..hits
        };
        on_mouse(&mut ui, &hits, &columns, ev(DOWN, 1, 1));
        assert!(!ui.detail);
    }

    #[test]
    fn dragging_a_card_to_another_column_moves_it() {
        let (hits, columns) = layout();
        let mut ui = BoardUi::default();
        on_mouse(&mut ui, &hits, &columns, ev(DOWN, 5, 4));
        on_mouse(&mut ui, &hits, &columns, ev(DRAG, 25, 6));
        assert_eq!(ui.drop_col, Some(Status::InProgress.index()));
        let act = on_mouse(&mut ui, &hits, &columns, ev(UP, 25, 6));
        assert_eq!(act, MouseAct::Move("DCO-1".into(), Status::InProgress));
        assert_eq!(ui.drop_col, None);
        // Released in the same column: nothing moves.
        on_mouse(&mut ui, &hits, &columns, ev(DOWN, 5, 4));
        assert_eq!(
            on_mouse(&mut ui, &hits, &columns, ev(UP, 5, 15)),
            MouseAct::Nothing
        );
    }

    #[test]
    fn the_wheel_scrolls_the_column_under_the_pointer() {
        let (hits, columns) = layout();
        let mut ui = BoardUi::default();
        on_mouse(
            &mut ui,
            &hits,
            &columns,
            ev(MouseEventKind::ScrollDown, 5, 10),
        );
        assert_eq!(ui.row, 1);
        on_mouse(
            &mut ui,
            &hits,
            &columns,
            ev(MouseEventKind::ScrollDown, 5, 10),
        );
        assert_eq!(ui.row, 1, "stops at the last card");
        on_mouse(
            &mut ui,
            &hits,
            &columns,
            ev(MouseEventKind::ScrollUp, 25, 10),
        );
        assert_eq!((ui.col, ui.row), (Status::InProgress.index(), 0));
    }

    #[test]
    fn the_mouse_leaves_typing_alone() {
        let (hits, columns) = layout();
        let mut ui = BoardUi {
            typing: Some((Typing::NewCard, "half".into())),
            ..Default::default()
        };
        on_mouse(&mut ui, &hits, &columns, ev(DOWN, 25, 6));
        assert_eq!(ui.col, Status::Todo.index());
        assert!(ui.typing.is_some());
    }

    #[test]
    fn search_filters_and_lanes() {
        use dcode_ai_common::board::{NewCard, Remote};
        let mut b = Board::new("BSI");
        let a = b.add(
            NewCard {
                title: "Release notes page".into(),
                assignee: Some("Dhanush".into()),
                ..Default::default()
            },
            "you",
        );
        let c = b.add(
            NewCard {
                title: "Fix login".into(),
                ..Default::default()
            },
            "you",
        );
        b.card_mut(&a).unwrap().remote = Some(Remote {
            key: "BSI-9".into(),
            labels: vec!["sharepoint".into()],
            parent: "BSI-476 Release Management".into(),
            ..Default::default()
        });
        let card = |k: &str| b.card(k).unwrap().clone();
        // Search: words anywhere (key, title, labels, parent).
        assert!(card_matches(&card(&a), "release sharepoint"));
        assert!(card_matches(&card(&a), "bsi-9"));
        assert!(!card_matches(&card(&c), "release"));
        // Filters cycle: everyone → unassigned → each person → each label.
        let all: Vec<Card> = vec![card(&a), card(&c)];
        let refs: Vec<&Card> = all.iter().collect();
        let f = CardFilter::All.next(&refs);
        assert_eq!(f, CardFilter::Unassigned);
        assert!(f.keeps(&card(&c)) && !f.keeps(&card(&a)));
        let f = f.next(&refs);
        assert_eq!(f, CardFilter::Assignee("Dhanush".into()));
        let f = f.next(&refs);
        assert_eq!(f, CardFilter::Label("sharepoint".into()));
        assert_eq!(f.next(&refs), CardFilter::All);
        // Lanes: the parent, else nothing.
        assert_eq!(b.lane_of(&card(&a)), "BSI-476 Release Management");
        assert_eq!(b.lane_of(&card(&c)), "");
    }
}
