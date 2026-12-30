//! `/video timeline edit`: move narration lines and zooms with the keys.
//! ↑/↓ picks one, ←/→ moves it 0.1 s (Shift: 1 s), Enter saves, Esc
//! cancels.

use std::path::PathBuf;

use dcode_ai_core::video::render::TimelineItem;
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Clear, Paragraph},
};

use crate::tui::layout::centered_rect;
use crate::tui::render_helpers::truncate_chars;
use crate::tui::theme;

#[derive(Debug, Clone, PartialEq)]
pub struct VideoTimelineEditor {
    pub id: String,
    pub dir: PathBuf,
    pub duration: f64,
    /// (item, where it was when opened).
    pub items: Vec<(TimelineItem, f64)>,
    pub index: usize,
}

/// A key for the editor (crossterm-decoupled).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimelineKey {
    Up,
    Down,
    /// Seconds to move the picked item.
    Move(f64),
    Save,
    Cancel,
}

/// What a key did.
#[derive(Debug, Clone, PartialEq)]
pub enum TimelineOutcome {
    Stay,
    /// Close and save these (target, new second); empty when nothing moved.
    Save(Vec<(String, f64)>),
    Cancel,
}

impl VideoTimelineEditor {
    pub fn new(id: String, dir: PathBuf, duration: f64, items: Vec<TimelineItem>) -> Self {
        Self {
            id,
            dir,
            duration,
            items: items.into_iter().map(|i| (i.clone(), i.at)).collect(),
            index: 0,
        }
    }

    pub fn key(&mut self, k: TimelineKey) -> TimelineOutcome {
        match k {
            TimelineKey::Up => self.index = self.index.saturating_sub(1),
            TimelineKey::Down => {
                self.index = (self.index + 1).min(self.items.len().saturating_sub(1))
            }
            TimelineKey::Move(d) => {
                if let Some((item, _)) = self.items.get_mut(self.index) {
                    item.at = ((item.at + d) * 10.0).round() / 10.0;
                    item.at = item.at.clamp(0.0, self.duration.max(0.0));
                }
            }
            TimelineKey::Save => return TimelineOutcome::Save(self.moved()),
            TimelineKey::Cancel => return TimelineOutcome::Cancel,
        }
        TimelineOutcome::Stay
    }

    /// The items whose time changed.
    pub fn moved(&self) -> Vec<(String, f64)> {
        self.items
            .iter()
            .filter(|(i, was)| (i.at - was).abs() > 1e-6)
            .map(|(i, _)| (i.target.clone(), i.at))
            .collect()
    }
}

fn clock(t: f64) -> String {
    format!("{}:{:04.1}", (t / 60.0).floor() as u64, t % 60.0)
}

pub fn render(frame: &mut ratatui::Frame<'_>, area: Rect, ed: &VideoTimelineEditor) {
    let h = (ed.items.len() as u16 + 7)
        .min(area.height.saturating_sub(2))
        .max(9);
    let popup = centered_rect(area, area.width.saturating_sub(4).min(110), h);
    frame.render_widget(Clear, popup);
    let inner_w = popup.width.saturating_sub(4) as usize;
    let track_w = (inner_w / 3).clamp(16, 60);
    let span = ed.duration.max(0.1);
    let pos = |t: f64| {
        ((t / span) * (track_w - 1) as f64)
            .round()
            .clamp(0.0, (track_w - 1) as f64) as usize
    };
    let mut lines = Vec::new();
    // The picked item's place on the whole recording.
    let mut track: Vec<char> = vec!['─'; track_w];
    for (i, _) in &ed.items {
        track[pos(i.at)] = '·';
    }
    if let Some((cur, _)) = ed.items.get(ed.index) {
        track[pos(cur.at)] = '◆';
    }
    lines.push(Line::from(vec![
        Span::styled("0:00 ", Style::default().fg(theme::muted())),
        Span::styled(
            track.iter().collect::<String>(),
            Style::default().fg(theme::accent()),
        ),
        Span::styled(
            format!(" {}", clock(ed.duration)),
            Style::default().fg(theme::muted()),
        ),
    ]));
    lines.push(Line::from(""));
    let rows = h.saturating_sub(5) as usize;
    let start = ed.index.saturating_sub(rows.saturating_sub(1));
    for (n, (item, was)) in ed.items.iter().enumerate().skip(start).take(rows) {
        let picked = n == ed.index;
        let moved = (item.at - was).abs() > 1e-6;
        let mark = if picked { "❯ " } else { "  " };
        let delta = if moved {
            format!(" ({:+.1} s)", item.at - was)
        } else {
            String::new()
        };
        let head = format!(
            "{mark}{:>7}  {:<10} ",
            clock(item.at),
            truncate_chars(&item.target, 10)
        );
        let room = inner_w.saturating_sub(head.chars().count() + delta.chars().count());
        let style = if picked {
            Style::default()
                .fg(theme::accent())
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::text())
        };
        lines.push(Line::from(vec![
            Span::styled(head, style),
            Span::styled(truncate_chars(&item.label, room), style),
            Span::styled(delta, Style::default().fg(theme::warn())),
        ]));
    }
    frame.render_widget(
        Paragraph::new(Text::from(lines)).block(crate::tui::popup::card(
            &format!("Video timeline · {}", ed.id),
            &crate::tui::popup::position(ed.index, ed.items.len()),
            "↑↓ pick · ←→ move 0.1 s (shift 1 s) · enter save · esc cancel",
            theme::accent(),
            popup.width,
        )),
        popup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(t: &str, at: f64) -> TimelineItem {
        TimelineItem {
            target: t.into(),
            label: t.into(),
            at,
        }
    }

    #[test]
    fn keys_pick_move_and_save_only_what_moved() {
        let mut ed = VideoTimelineEditor::new(
            "v1".into(),
            PathBuf::from("."),
            10.0,
            vec![item("intro", 1.0), item("zoom-1", 3.0), item("end", 8.0)],
        );
        assert_eq!(ed.key(TimelineKey::Down), TimelineOutcome::Stay);
        ed.key(TimelineKey::Move(0.1));
        ed.key(TimelineKey::Move(1.0));
        ed.key(TimelineKey::Down);
        ed.key(TimelineKey::Down); // stays on the last
        ed.key(TimelineKey::Move(5.0)); // clamped to the end
        match ed.key(TimelineKey::Save) {
            TimelineOutcome::Save(m) => {
                assert_eq!(
                    m,
                    vec![("zoom-1".to_string(), 4.1), ("end".to_string(), 10.0)]
                );
            }
            o => panic!("{o:?}"),
        }
        assert_eq!(ed.key(TimelineKey::Cancel), TimelineOutcome::Cancel);
    }

    #[test]
    fn moving_back_to_the_start_counts_as_unchanged() {
        let mut ed =
            VideoTimelineEditor::new("v".into(), PathBuf::new(), 5.0, vec![item("a", 2.0)]);
        ed.key(TimelineKey::Move(1.0));
        ed.key(TimelineKey::Move(-1.0));
        assert!(ed.moved().is_empty());
        ed.key(TimelineKey::Move(-9.0));
        assert_eq!(ed.moved(), vec![("a".to_string(), 0.0)]);
    }
}
