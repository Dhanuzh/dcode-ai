//! `@path` file-mention parsing and expansion.
//!
//! Lives in `common` so every prompt entry point shares one implementation:
//! the TUI/REPL expand before `run_turn`, and the runtime's service loop
//! expands prompts arriving over IPC (web chat, `serve`, spawned sessions) —
//! which previously didn't expand at all, so the model saw a literal `@path`.
//!
//! Expansion turns each `@rel/path` into a fenced ` ```file:rel/path ` block
//! with the file contents; the transcript preview compacts it back to `@path`
//! (see `MessageContent::user_event_preview`).

use std::path::{Component, Path, PathBuf};

pub const DEFAULT_MAX_FILE_BYTES: usize = 512 * 1024;

/// True when a `@` at this position starts a mention (start of line, after
/// whitespace, or after an opening bracket/quote).
pub fn is_at_mention_boundary(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(c) => c.is_whitespace() || matches!(c, '(' | '[' | '{' | '<' | '"' | '\'' | '`'),
    }
}

fn is_path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':' | '\\')
}

/// Byte range and path string for one `@mention` (path does not include `@`).
pub fn parse_at_mentions(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (byte_idx, c) = chars[i];
        if c == '@' {
            let prev = i.checked_sub(1).map(|j| chars[j].1);
            if is_at_mention_boundary(prev) {
                let start = byte_idx;
                i += 1;
                let path_start = i;
                while i < chars.len() && is_path_char(chars[i].1) {
                    i += 1;
                }
                // `#7`, `#7-20`, `#7-`, `#L7-L20`: only those lines.
                if i > path_start && i < chars.len() && chars[i].1 == '#' {
                    let rest: String = chars[i..].iter().map(|(_, ch)| *ch).collect();
                    let len = range_suffix_len(&rest);
                    i += len;
                }
                if i > path_start {
                    let end_byte = if i < chars.len() {
                        chars[i].0
                    } else {
                        text.len()
                    };
                    let path: String = chars[path_start..i].iter().map(|(_, ch)| *ch).collect();
                    let path = path.replace('\\', "/");
                    if !path.is_empty() && !path.starts_with('@') {
                        out.push((start, end_byte, path));
                    }
                }
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Length in chars of a valid `#range` at the start of `s` (0 if none):
/// `#` `L`? digits, then optionally `-` and (`L`? digits)?.
fn range_suffix_len(s: &str) -> usize {
    let b = s.as_bytes();
    // `L`? digits starting at `i`: the index after them, if any digits.
    let number = |mut i: usize| {
        if b.get(i) == Some(&b'L') {
            i += 1;
        }
        let start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        (i > start).then_some(i)
    };
    if b.first() != Some(&b'#') {
        return 0;
    }
    let Some(mut i) = number(1) else {
        return 0;
    };
    if b.get(i) == Some(&b'-') {
        i = number(i + 1).unwrap_or(i + 1);
    }
    i // ASCII only, so bytes == chars
}

/// Split `path#7-20` into the path and its 1-based inclusive line range
/// (`None` end = to the end of the file).
pub fn split_line_range(mention: &str) -> (&str, Option<(usize, Option<usize>)>) {
    let Some((path, range)) = mention.rsplit_once('#') else {
        return (mention, None);
    };
    let num = |t: &str| t.trim_start_matches('L').parse::<usize>().ok();
    let parsed = match range.split_once('-') {
        None => num(range).map(|a| (a, Some(a))),
        Some((a, "")) => num(a).map(|a| (a, None)),
        Some((a, b)) => num(a).zip(num(b)).map(|(a, b)| (a, Some(b))),
    };
    match parsed {
        Some((a, b)) => (path, Some((a.max(1), b.map(|b| b.max(a.max(1)))))),
        None => (mention, None),
    }
}

/// Lines `start..=end` of `content`, numbered, and a note saying which.
fn numbered_lines(content: &str, start: usize, end: Option<usize>) -> String {
    let total = content.lines().count();
    if start > total {
        return format!(
            "[dcode-ai: the file has only {total} lines; line {start} is past the end]"
        );
    }
    let end = end.unwrap_or(total).min(total);
    let width = end.to_string().len();
    let mut out = String::new();
    for (i, line) in content.lines().enumerate().take(end).skip(start - 1) {
        out.push_str(&format!("{:>width$}  {line}\n", i + 1));
    }
    out.push_str(&format!("(lines {start}–{end} of {total})"));
    out
}

fn normalize_join(workspace: &Path, rel: &str) -> PathBuf {
    let rel = rel.trim_start_matches("./");
    let mut base = workspace.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(s) => base.push(s),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return PathBuf::new();
            }
        }
    }
    base
}

/// Expand each `@rel/path` into a fenced code block with file contents (or an error note).
pub fn expand_at_file_mentions(
    text: &str,
    workspace: &Path,
    max_file_bytes: usize,
) -> anyhow::Result<String> {
    let mentions = parse_at_mentions(text);
    if mentions.is_empty() {
        return Ok(text.to_string());
    }

    let mut inserts: Vec<(usize, usize, String)> = Vec::new();
    for (start, end, mention) in mentions {
        let (path, range) = split_line_range(&mention);
        let rel = mention.as_str();
        let full = normalize_join(workspace, path);
        if full.as_os_str().is_empty() || !full.starts_with(workspace) {
            inserts.push((
                start,
                end,
                format!("[dcode-ai: skipped unsafe path @{rel}]"),
            ));
            continue;
        }
        match std::fs::read(&full) {
            Ok(bytes) => {
                let n = bytes.len().min(max_file_bytes);
                let slice = &bytes[..n];
                let content = String::from_utf8_lossy(slice);
                if let Some((a, b)) = range {
                    let body = numbered_lines(&content, a, b);
                    inserts.push((start, end, format!("\n\n```file:{rel}\n{body}\n```\n\n")));
                    continue;
                }
                let note = if bytes.len() > max_file_bytes {
                    format!(
                        "\n… truncated ({} bytes, showing first {})\n",
                        bytes.len(),
                        n
                    )
                } else {
                    String::new()
                };
                let block = format!("\n\n```file:{rel}\n{}{}\n```\n\n", content, note);
                inserts.push((start, end, block));
            }
            Err(e) => {
                inserts.push((
                    start,
                    end,
                    format!("[dcode-ai: could not read @{rel}: {e}]"),
                ));
            }
        }
    }

    inserts.sort_by_key(|(s, _, _)| *s);
    let mut offset: isize = 0;
    let mut result = text.to_string();
    for (start, end, replacement) in inserts {
        let s = ((start as isize) + offset).max(0) as usize;
        let e = ((end as isize) + offset).max(0) as usize;
        if s <= e && e <= result.len() {
            result.replace_range(s..e, &replacement);
            offset += replacement.len() as isize - (end - start) as isize;
        }
    }
    Ok(result)
}

/// Expand mentions with default size limit.
pub fn expand_at_file_mentions_default(text: &str, workspace: &Path) -> anyhow::Result<String> {
    expand_at_file_mentions(text, workspace, DEFAULT_MAX_FILE_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_boundary_and_path_chars() {
        let mentions = parse_at_mentions("see @src/main.rs and (@docs/a.md) but not user@host");
        let paths: Vec<&str> = mentions.iter().map(|(_, _, p)| p.as_str()).collect();
        assert_eq!(paths, vec!["src/main.rs", "docs/a.md"]);
    }

    #[test]
    fn expands_file_into_fenced_block() {
        let dir = std::env::temp_dir().join(format!("dcode-mentions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hello.txt"), "hi there").unwrap();

        let out = expand_at_file_mentions_default("read @hello.txt please", &dir).unwrap();
        assert!(out.contains("```file:hello.txt\nhi there\n```"), "{out}");
        assert!(out.starts_with("read "));
        assert!(out.trim_end().ends_with("please"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn traversal_is_refused_and_missing_files_noted() {
        let dir = std::env::temp_dir();
        let out = expand_at_file_mentions_default("@../../etc/passwd", &dir).unwrap();
        assert!(out.contains("skipped unsafe path"), "{out}");
        let out = expand_at_file_mentions_default("@definitely-not-here.xyz", &dir).unwrap();
        assert!(out.contains("could not read"), "{out}");
    }

    #[test]
    fn a_line_range_is_part_of_the_mention() {
        let paths: Vec<String> =
            parse_at_mentions("@a.rs#7-20 @b.rs#3 @c.rs#L4-L9 @d.rs#5- @e.rs#x @f.rs#2-, ok")
                .into_iter()
                .map(|(_, _, p)| p)
                .collect();
        assert_eq!(
            paths,
            [
                "a.rs#7-20",
                "b.rs#3",
                "c.rs#L4-L9",
                "d.rs#5-",
                "e.rs",
                "f.rs#2-"
            ]
        );
        assert_eq!(split_line_range("a.rs#7-20"), ("a.rs", Some((7, Some(20)))));
        assert_eq!(split_line_range("c.rs#L4-L9"), ("c.rs", Some((4, Some(9)))));
        assert_eq!(split_line_range("b.rs#3"), ("b.rs", Some((3, Some(3)))));
        assert_eq!(split_line_range("d.rs#5-"), ("d.rs", Some((5, None))));
        assert_eq!(split_line_range("e.rs"), ("e.rs", None));
    }

    #[test]
    fn a_range_attaches_only_those_lines() {
        let dir = tempfile::tempdir().unwrap();
        let text: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        std::fs::write(dir.path().join("f.txt"), text).unwrap();
        let out = expand_at_file_mentions_default("see @f.txt#9-11", dir.path()).unwrap();
        assert!(
            out.contains(
                "```file:f.txt#9-11\n 9  line 9\n10  line 10\n11  line 11\n(lines 9–11 of 30)\n```"
            ),
            "{out}"
        );
        assert!(!out.contains("line 12"));
        let out = expand_at_file_mentions_default("@f.txt#29-", dir.path()).unwrap();
        assert!(
            out.contains("29  line 29\n30  line 30\n(lines 29–30 of 30)"),
            "{out}"
        );
        let out = expand_at_file_mentions_default("@f.txt#40", dir.path()).unwrap();
        assert!(
            out.contains("only 30 lines; line 40 is past the end"),
            "{out}"
        );
        // The transcript shows the mention as typed.
        let msg = crate::message::MessageContent::Text(out);
        assert_eq!(msg.user_event_preview(), "@f.txt#40");
    }
}
