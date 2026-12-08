//! Clickable links (OSC 8) in what goes into the terminal's scrollback:
//! URLs, and file paths that exist in the workspace (`src/main.rs:42` opens
//! `src/main.rs`).
//!
//! Only for rows written with `insert_before`, which prints every cell in
//! order: the link's opening sequence rides in its first cell and the
//! closing one in its last, invisible to the cursor. The live pane is a
//! diffed buffer where a cell's symbol width matters, so it is left alone.

use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::buffer::Buffer;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Turn links on (`[ui] hyperlinks`) where the terminal can show them.
pub fn set_enabled(on: bool) {
    ENABLED.store(on && terminal_supports_links(), Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

fn terminal_supports_links() -> bool {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let term = var("TERM");
    if term == "dumb" || term == "linux" {
        return false;
    }
    if cfg!(windows) {
        // The old console host prints what it doesn't know; Windows
        // Terminal, VS Code and WezTerm show links.
        return !var("WT_SESSION").is_empty() || !var("TERM_PROGRAM").is_empty();
    }
    true
}

fn patterns() -> &'static (regex::Regex, regex::Regex) {
    static RE: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    RE.get_or_init(|| {
        (
            regex::Regex::new(r#"https?://[^\s<>"'`|\]\)]+"#).expect("url regex"),
            // `a/b.rs`, `./x`, `/abs/x`, `~/x`, `name.ext`, each with an
            // optional `:line[:col]`.
            regex::Regex::new(
                r"(?:~/|\.{1,2}/|/)?[A-Za-z0-9_\-.@]+(?:/[A-Za-z0-9_\-.@]+)*(?::\d+(?::\d+)?)?",
            )
            .expect("path regex"),
        )
    })
}

/// Where a path in the text points: a `file://` URL when it names a file or
/// folder that exists.
fn file_url(token: &str, workspace: &Path) -> Option<String> {
    // Drop `:line[:col]`.
    let mut path = token;
    for _ in 0..2 {
        if let Some((head, tail)) = path.rsplit_once(':')
            && !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
        {
            path = head;
        }
    }
    // A bare word ("the", "ok") isn't a path; a name needs a dot or a slash.
    if !path.contains('/') && !path.contains('.') {
        return None;
    }
    if path.chars().all(|c| c == '.' || c == '/') {
        return None;
    }
    let full = if let Some(rest) = path.strip_prefix("~/") {
        dcode_ai_common::config::home_dir()?.join(rest)
    } else if Path::new(path).is_absolute() {
        Path::new(path).to_path_buf()
    } else {
        workspace.join(path)
    };
    let full = full.canonicalize().ok()?;
    let s = full.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s).to_string();
    let s = s
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23");
    Some(if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    })
}

/// The links in one row of text: (byte range, target).
pub fn find_links(text: &str, workspace: &Path) -> Vec<(std::ops::Range<usize>, String)> {
    let (url_re, path_re) = patterns();
    let mut out: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for m in url_re.find_iter(text) {
        let trimmed = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if trimmed.len() > "https://".len() {
            out.push((m.start()..m.start() + trimmed.len(), trimmed.to_string()));
        }
    }
    for m in path_re.find_iter(text) {
        if out
            .iter()
            .any(|(r, _)| r.start < m.end() && m.start() < r.end)
        {
            continue;
        }
        // Not the middle of a word or a URL.
        if text[..m.start()]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == ':' || c == '/')
        {
            continue;
        }
        let token = m.as_str().trim_end_matches(['.', ',', ';', ':']);
        if let Some(url) = file_url(token, workspace) {
            out.push((m.start()..m.start() + token.len(), url));
        }
    }
    out.sort_by_key(|(r, _)| r.start);
    out
}

/// Wrap the links in `buf`'s rows in OSC 8. Call after the content is
/// rendered (and wide-character tails blanked), just before it is written
/// into the scrollback.
pub fn link_buffer(buf: &mut Buffer, workspace: &Path) {
    if !enabled() {
        return;
    }
    let area = buf.area;
    for y in area.top()..area.bottom() {
        // The row's text and, per byte, the cell it came from.
        let mut text = String::new();
        let mut cell_at: Vec<u16> = Vec::new();
        for x in area.left()..area.right() {
            let sym = buf[(x, y)].symbol();
            text.push_str(sym);
            cell_at.extend(std::iter::repeat_n(x, sym.len()));
        }
        if !text.contains(['/', '.']) {
            continue;
        }
        for (range, url) in find_links(&text, workspace) {
            if range.is_empty() {
                continue;
            }
            let first = cell_at[range.start];
            let last = cell_at[range.end - 1];
            // Reaching the right edge: it may go on in the next row (a
            // wrapped URL), so a link here could point to half of it.
            if last + 1 >= area.right() {
                continue;
            }
            let open = format!("\x1b]8;;{url}\x1b\\");
            let close = "\x1b]8;;\x1b\\";
            if first == last {
                let s = format!("{open}{}{close}", buf[(first, y)].symbol());
                buf[(first, y)].set_symbol(&s);
            } else {
                let s = format!("{open}{}", buf[(first, y)].symbol());
                buf[(first, y)].set_symbol(&s);
                let s = format!("{}{close}", buf[(last, y)].symbol());
                buf[(last, y)].set_symbol(&s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_urls_and_existing_paths() {
        let dir = std::env::temp_dir().join(format!("dcode-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "").unwrap();
        let text = "see https://example.com/a?b=1. and src/main.rs:42, not src/nope.rs or the end.";
        let links = find_links(text, &dir);
        assert_eq!(links.len(), 2, "{links:?}");
        assert_eq!(&text[links[0].0.clone()], "https://example.com/a?b=1");
        assert_eq!(links[0].1, "https://example.com/a?b=1");
        assert_eq!(&text[links[1].0.clone()], "src/main.rs:42");
        assert!(links[1].1.starts_with("file://"), "{}", links[1].1);
        assert!(links[1].1.ends_with("/src/main.rs"), "{}", links[1].1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wraps_link_cells_in_osc8() {
        ENABLED.store(true, Ordering::Relaxed);
        let mut buf = Buffer::empty(ratatui::layout::Rect::new(0, 0, 40, 1));
        buf.set_string(
            0,
            0,
            "go https://x.io now",
            ratatui::style::Style::default(),
        );
        link_buffer(&mut buf, Path::new("/nonexistent"));
        assert_eq!(buf[(3, 0)].symbol(), "\x1b]8;;https://x.io\x1b\\h");
        assert_eq!(buf[(14, 0)].symbol(), "o\x1b]8;;\x1b\\");
        assert_eq!(buf[(15, 0)].symbol(), " ");
    }
}
