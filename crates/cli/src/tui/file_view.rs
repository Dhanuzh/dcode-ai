//! A file shown in the dashboard's right rail, opened by clicking a path in
//! the transcript: numbered, syntax-coloured, scrolled to the line.

use crate::tui::theme;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::path::{Path, PathBuf};

/// Files larger than this are not shown (the editor is one key away).
const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub struct FileView {
    pub path: PathBuf,
    /// The path as shown (relative to the workspace when inside it).
    pub label: String,
    /// The line it was opened at (1-based).
    pub line: Option<u32>,
    lines: Vec<Line<'static>>,
    /// First row shown; `None` = not placed yet (centre on `line`).
    pub scroll: Option<usize>,
}

impl FileView {
    pub(crate) fn open(path: &Path, workspace: &Path, line: Option<u32>) -> Result<Self, String> {
        let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
        if meta.len() > MAX_BYTES {
            return Err(format!("{} KB is too big to show here", meta.len() / 1024));
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if bytes.iter().take(8192).any(|&b| b == 0) {
            return Err("a binary file".into());
        }
        let text = String::from_utf8_lossy(&bytes);
        let label = path
            .strip_prefix(workspace)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            path: path.to_path_buf(),
            label,
            line,
            lines: render(&text, path, line),
            scroll: None,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.lines.len()
    }

    /// The rows to draw in `height` rows (placing the view on first use).
    pub(crate) fn visible(&mut self, height: usize) -> &[Line<'static>] {
        let max = self.lines.len().saturating_sub(height);
        let top = *self.scroll.get_or_insert_with(|| {
            self.line
                .map(|l| (l as usize).saturating_sub(1 + height / 3))
                .unwrap_or(0)
        });
        let top = top.min(max);
        self.scroll = Some(top);
        &self.lines[top..(top + height).min(self.lines.len())]
    }

    pub(crate) fn scroll_by(&mut self, delta: isize) {
        let top = self.scroll.unwrap_or(0) as isize + delta;
        self.scroll = Some(top.clamp(0, self.lines.len().saturating_sub(1) as isize) as usize);
    }
}

/// Numbered, coloured lines; the opened line marked.
fn render(text: &str, path: &Path, mark: Option<u32>) -> Vec<Line<'static>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_string();
    let mut hl = crate::tui::markdown::DiffHighlighter::new(&ext);
    let count = text.lines().count().max(1);
    let width = count.to_string().len();
    text.lines()
        .enumerate()
        .map(|(i, raw)| {
            let n = i + 1;
            let here = mark == Some(n as u32);
            let raw = raw.replace('\t', "    ");
            let gutter = Style::default().fg(if here {
                theme::accent()
            } else {
                theme::border()
            });
            let mut spans = vec![Span::styled(
                format!("{}{n:>width$} ", if here { "▶" } else { " " }),
                gutter,
            )];
            let parts = hl
                .as_mut()
                .map(|h| h.line(&format!("{raw}\n")))
                .unwrap_or_default();
            if parts.is_empty() {
                spans.push(Span::styled(raw, Style::default().fg(theme::text())));
            } else {
                for (style, t) in parts {
                    let t = t.trim_end_matches('\n').to_string();
                    if !t.is_empty() {
                        spans.push(Span::styled(t, style));
                    }
                }
            }
            if here {
                for s in spans.iter_mut().skip(1) {
                    s.style = s.style.bg(theme::surface()).add_modifier(Modifier::BOLD);
                }
            }
            Line::from(spans)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_at_the_line_a_third_down() {
        let dir = tempfile::tempdir().unwrap();
        let text: String = (1..=100).map(|n| format!("let x{n} = {n};\n")).collect();
        let path = dir.path().join("a.rs");
        std::fs::write(&path, text).unwrap();
        let mut v = FileView::open(&path, dir.path(), Some(50)).unwrap();
        assert_eq!(v.label, "a.rs");
        assert_eq!(v.len(), 100);
        let rows: Vec<String> = v
            .visible(30)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert_eq!(rows.len(), 30);
        assert!(rows[10].starts_with("▶ 50 "), "{:?}", rows[10]);
        assert!(rows[10].contains("let x50 = 50;"));
        v.scroll_by(-1_000);
        assert_eq!(v.scroll, Some(0));
        std::fs::write(dir.path().join("b.bin"), [0u8, 1, 2]).unwrap();
        assert!(FileView::open(&dir.path().join("b.bin"), dir.path(), None).is_err());
    }
}
