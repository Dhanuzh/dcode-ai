use super::{
    TuiCmd, apply_selected_at_completion, completed_at_mention_range_before_cursor, composer_line,
    delete_completed_at_mention, escape_cancels_active_turn, is_click_jitter, mouse_scroll_step,
    parse_approval_verdict, pasted_lines_token, request_turn_cancel, stage_pasted_image_paths,
    transcript_lines_and_hits,
};
use crate::tui::branch_picker::{branch_picker_enter_command, filtered_branch_indices};
use crate::tui::diff_hunk::parse_diff_hunks;
use crate::tui::markdown::{parse_md_line, render_markdown_lines, render_markdown_lines_with_hits};
use crate::tui::state::TuiSessionState;
use crossterm::event::KeyModifiers;
use dcode_ai_common::event::BusyState;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicBool};
use tempfile::tempdir;

#[test]
fn parses_yes_with_punctuation_and_synonyms() {
    assert_eq!(parse_approval_verdict("yes"), Some(true));
    assert_eq!(parse_approval_verdict("yes but slower"), None);
    assert_eq!(parse_approval_verdict("Yes."), Some(true));
    assert_eq!(parse_approval_verdict("  OK! "), Some(true));
    assert_eq!(parse_approval_verdict("approve"), Some(true));
    assert_eq!(parse_approval_verdict("/approve"), Some(true));
    assert_eq!(parse_approval_verdict("/y"), Some(true));
}

#[test]
fn parses_no_and_deny() {
    assert_eq!(parse_approval_verdict("n"), Some(false));
    assert_eq!(parse_approval_verdict("no."), Some(false));
    assert_eq!(parse_approval_verdict("deny"), Some(false));
    assert_eq!(parse_approval_verdict("/deny"), Some(false));
}

#[test]
fn rejects_unknown() {
    assert_eq!(parse_approval_verdict("maybe"), None);
    assert_eq!(parse_approval_verdict("nope"), None);
    assert_eq!(parse_approval_verdict(""), None);
}

#[test]
fn branch_picker_switches_exact_match_from_typed_query() {
    let branches = vec![
        "interactive-question".into(),
        "main".into(),
        "self-autoresearch".into(),
    ];
    let cmd = branch_picker_enter_command(&branches, "main", 0);
    assert!(matches!(cmd, Some(TuiCmd::SwitchBranch(name)) if name == "main"));
}

#[test]
fn branch_picker_creates_only_with_slash_prefix() {
    let branches = vec!["main".into()];
    let cmd = branch_picker_enter_command(&branches, "/feature-x", 0);
    assert!(matches!(cmd, Some(TuiCmd::CreateBranch(name)) if name == "feature-x"));
}

#[test]
fn branch_picker_filters_case_insensitively() {
    let branches = vec!["Main".into(), "feature/login".into()];
    assert_eq!(filtered_branch_indices(&branches, "main"), vec![0]);
    assert_eq!(filtered_branch_indices(&branches, "LOGIN"), vec![1]);
}

#[test]
fn branch_picker_switches_selected_filtered_branch_by_name() {
    let branches = vec!["alpha".into(), "main".into(), "main-fix".into()];
    let cmd = branch_picker_enter_command(&branches, "mai", 1);
    assert!(matches!(cmd, Some(TuiCmd::SwitchBranch(name)) if name == "main-fix"));
}

#[test]
fn mouse_scroll_step_uses_modifier_acceleration() {
    assert_eq!(mouse_scroll_step(KeyModifiers::NONE, 20, 3), 3);
    assert_eq!(mouse_scroll_step(KeyModifiers::SHIFT, 20, 3), 20);
    assert_eq!(mouse_scroll_step(KeyModifiers::CONTROL, 20, 3), 60);
}

#[test]
fn click_jitter_allows_single_column_drift() {
    let sel = crate::tui::mouse_select::Selection {
        anchor: crate::tui::mouse_select::VisualPos { row: 4, col: 10 },
        cursor: crate::tui::mouse_select::VisualPos { row: 4, col: 11 },
        scroll_from_top: 0,
    };
    assert!(is_click_jitter(&sel));

    let sel_row_change = crate::tui::mouse_select::Selection {
        anchor: crate::tui::mouse_select::VisualPos { row: 4, col: 10 },
        cursor: crate::tui::mouse_select::VisualPos { row: 5, col: 10 },
        scroll_from_top: 0,
    };
    assert!(!is_click_jitter(&sel_row_change));
}

#[test]
fn enter_accepts_selected_at_mention_without_submitting() {
    let workspace_files = vec![
        "crates/cli/src/file_mentions.rs".into(),
        "crates/cli/src/tui/app.rs".into(),
    ];
    let buffer = "check @crates/cli/src/t";
    let cursor_char_idx = buffer.chars().count();

    let (next_buffer, next_cursor_char_idx) =
        apply_selected_at_completion(&workspace_files, buffer, cursor_char_idx, 0, true)
            .expect("active mention should be selectable");

    assert_eq!(next_buffer, "check @crates/cli/src/tui/app.rs ");
    assert_eq!(next_cursor_char_idx, next_buffer.chars().count());
}

#[test]
fn backspace_deletes_completed_at_mention_and_space() {
    let buffer = "check @crates/cli/src/tui/app.rs ";
    let cursor_char_idx = buffer.chars().count();

    let (next_buffer, next_cursor_char_idx) = delete_completed_at_mention(buffer, cursor_char_idx)
        .expect("completed mention should delete as one token");

    assert_eq!(next_buffer, "check ");
    assert_eq!(next_cursor_char_idx, "check ".chars().count());
}

#[test]
fn mention_range_includes_inserted_trailing_space() {
    let buffer = "check @crates/cli/src/tui/app.rs ";
    let cursor_char_idx = buffer.chars().count();

    assert_eq!(
        completed_at_mention_range_before_cursor(buffer, cursor_char_idx),
        Some((6, buffer.chars().count()))
    );
}

#[test]
fn composer_line_styles_completed_mentions() {
    let line = composer_line("see @README.md ", 15);
    let mention_span = line
        .spans
        .iter()
        .find(|span| span.content.contains("@README.md"))
        .expect("mention span should exist");

    assert_eq!(mention_span.style.bg, Some(super::theme::mention_bg()));
}

#[test]
fn escape_cancels_active_turn_states_including_approval() {
    let mut state = TuiSessionState::new(
        "session".into(),
        "model".into(),
        "@build".into(),
        "AcceptEdits".into(),
        PathBuf::from("."),
        false,
    );
    assert!(!escape_cancels_active_turn(&state));

    state.set_busy_state(BusyState::Thinking);
    assert!(escape_cancels_active_turn(&state));

    state.set_busy_state(BusyState::Streaming);
    assert!(escape_cancels_active_turn(&state));

    state.set_busy_state(BusyState::ToolRunning);
    assert!(escape_cancels_active_turn(&state));

    state.set_busy_state(BusyState::ApprovalPending);
    assert!(escape_cancels_active_turn(&state));
}

#[test]
fn parse_md_line_styles_inline_code_and_bold() {
    let line = parse_md_line("Use `cargo test` and **fix it**");
    let code = line
        .spans
        .iter()
        .find(|s| s.content == "cargo test")
        .expect("inline code span");
    assert_eq!(code.style.bg, Some(super::theme::surface()));

    let bold = line
        .spans
        .iter()
        .find(|s| s.content == "fix it")
        .expect("bold span");
    assert!(
        bold.style
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD)
    );
}

#[test]
fn parse_md_line_styles_heading_and_list_marker() {
    let heading = parse_md_line("## Heading");
    assert_eq!(heading.spans[0].content, "Heading");

    let list = parse_md_line("- item");
    assert_eq!(list.spans[0].content, "• ");
}

#[test]
fn markdown_event_renderer_renders_heading_and_link() {
    let lines = render_markdown_lines("## Title\nSee [docs](https://example.com)");
    assert_eq!(lines[0].spans[0].content, "Title");
    let link_line = &lines[1];
    let link_span = link_line
        .spans
        .iter()
        .find(|s| s.content == "docs")
        .expect("link label");
    assert!(
        link_span
            .style
            .add_modifier
            .contains(ratatui::style::Modifier::UNDERLINED)
    );
}

#[test]
fn parse_md_line_quote_hides_heading_marker() {
    let quoted_heading = parse_md_line("> ### Hidden marker");
    let rendered = quoted_heading
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect::<String>();
    assert_eq!(rendered, "▎ Hidden marker");
}

#[test]
fn markdown_event_renderer_renders_list_and_code_fence() {
    let lines = render_markdown_lines("- one\n- two\n\n```rust\nlet x = 1;\n```");
    assert_eq!(lines[0].spans[0].content, "• ");
    assert_eq!(lines[1].spans[0].content, "• ");
    assert!(lines.iter().any(|line| {
        line.spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect::<String>()
            .contains("let x = 1;")
    }));
}

#[test]
fn markdown_event_renderer_renders_table() {
    let lines =
        render_markdown_lines("| Name | Score |\n| --- | ---: |\n| Alice | 10 |\n| Bob | 7 |");
    let flat = lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(flat.contains("Alice"));
    assert!(!flat.contains("┌"));
}

#[test]
fn markdown_event_renderer_supports_code_line_numbers_and_copy_hits() {
    let (lines, hits) = render_markdown_lines_with_hits("```rs\nlet x = 1;\n```", true, 80);
    assert!(lines.iter().any(|line| {
        line.spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect::<String>()
            .contains("1 │")
    }));
    assert!(
        hits.iter()
            .any(|h| matches!(h, Some(super::LineClickHit::CopyText(_))))
    );
}

#[test]
fn markdown_event_renderer_styles_diff_lanes() {
    let (lines, _hits) =
        render_markdown_lines_with_hits("```diff\n+add line\n-del line\n@@ hunk\n```", false, 80);
    let flat = lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(flat.contains("▌ +add line"));
    assert!(flat.contains("▌ -del line"));
}

/// Helper: flatten rendered lines to one string per line.
fn flatten_md(lines: &[ratatui::text::Line<'static>]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect()
}

#[test]
fn diff_change_counts_ignores_headers() {
    let diff =
        "--- before/x\n+++ after/x\n@@ -1,2 +1,3 @@\n ctx\n-old line\n+new line\n+extra line\n";
    assert_eq!(
        crate::tui::render::tool_detail::diff_change_counts(diff),
        (2, 1)
    );
}

#[test]
fn markdown_collapses_consecutive_blank_lines() {
    let lines = render_markdown_lines("alpha\n\n\n\nbravo");
    // No two adjacent fully-empty lines should survive.
    let mut prev_empty = false;
    for line in &lines {
        let empty = line.spans.is_empty();
        assert!(
            !(empty && prev_empty),
            "two consecutive blank lines rendered"
        );
        prev_empty = empty;
    }
    let flat = flatten_md(&lines).join("\n");
    assert!(flat.contains("alpha") && flat.contains("bravo"));
}

#[test]
fn markdown_blockquote_renders_quote_marker() {
    let lines = render_markdown_lines("> quoted text");
    let flat = flatten_md(&lines).join("\n");
    assert!(flat.contains("quoted text"), "quote text missing: {flat}");
    assert!(flat.contains('▎'), "quote marker missing: {flat}");
}

#[test]
fn markdown_nested_list_keeps_both_items() {
    let lines = render_markdown_lines("- outer\n    - inner");
    let flat = flatten_md(&lines).join("\n");
    assert!(flat.contains("outer"), "outer item missing: {flat}");
    assert!(flat.contains("inner"), "inner item missing: {flat}");
}

/// Build a minimal session state for transcript-render tests.
fn transcript_test_state() -> TuiSessionState {
    TuiSessionState::new(
        "session".into(),
        "model".into(),
        "@build".into(),
        "AcceptEdits".into(),
        PathBuf::from("."),
        false,
    )
}

#[test]
fn transcript_renders_user_system_and_error_text() {
    let mut state = transcript_test_state();
    state
        .blocks
        .push(super::DisplayBlock::User("ask me this".into()));
    state
        .blocks
        .push(super::DisplayBlock::System("a system note".into()));
    state
        .blocks
        .push(super::DisplayBlock::ErrorLine("boom failure".into()));

    let (lines, _hits) = transcript_lines_and_hits(&state, 80);
    let flat = flatten_md(&lines).join("\n");
    assert!(flat.contains("ask me this"), "user text missing: {flat}");
    assert!(
        flat.contains("a system note"),
        "system text missing: {flat}"
    );
    assert!(flat.contains("boom failure"), "error text missing: {flat}");
}

#[test]
fn transcript_renders_tool_done_status_and_detail() {
    let mut state = transcript_test_state();
    state.push_block(super::DisplayBlock::ToolDone {
        name: "execute_bash".into(),
        call_id: "call-1".into(),
        input: String::new(),
        ok: true,
        detail: "ls -la".into(),
    });

    let (lines, _hits) = transcript_lines_and_hits(&state, 80);
    let flat = flatten_md(&lines).join("\n");
    // The header shows a ● status dot; the body shows the command detail.
    assert!(flat.contains("●"), "status chip missing: {flat}");
    assert!(flat.contains("ls -la"), "tool detail missing: {flat}");
}

#[test]
fn transcript_line_and_hit_counts_match() {
    // Every flattened line must have a parallel hit entry — the indices are
    // used together by mouse-click handling, so a mismatch is a real bug.
    let mut state = transcript_test_state();
    state.push_block(super::DisplayBlock::User("hi".into()));
    state
        .blocks
        .push(super::DisplayBlock::Assistant("hello there".into()));
    state
        .blocks
        .push(super::DisplayBlock::System("note".into()));

    let (lines, hits) = transcript_lines_and_hits(&state, 80);
    assert_eq!(lines.len(), hits.len(), "lines and hits must stay aligned");
}

#[test]
fn pasted_lines_token_counts_multiline_input() {
    assert_eq!(
        pasted_lines_token("a\nb\nc", 1),
        Some("[Pasted text #1 +3 lines]".into())
    );
    assert_eq!(pasted_lines_token("single line", 1), None);
}

#[test]
fn stage_pasted_image_paths_imports_single_path_line() {
    let workspace = tempdir().expect("temp workspace");
    let src_dir = workspace.path().join("assets");
    fs::create_dir_all(&src_dir).expect("create src dir");
    let src = src_dir.join("drop-test.png");
    fs::write(&src, b"not-really-a-png").expect("write source image");

    let mut state = TuiSessionState::new(
        "s-test".into(),
        "model".into(),
        "@build".into(),
        "AcceptEdits".into(),
        workspace.path().to_path_buf(),
        false,
    );

    let staged = stage_pasted_image_paths(&mut state, "./assets/drop-test.png", true)
        .expect("staging should not error");
    assert_eq!(staged, 1);
    assert_eq!(state.staged_image_attachments.len(), 1);
    // Claude-style placeholder in the composer instead of the path.
    assert_eq!(state.input_buffer, "[Image #1] ");

    let rel = state.staged_image_attachments[0].attachment.path.clone();
    assert!(workspace.path().join(&rel).is_file());

    // Deleting the placeholder drops the image from the message.
    state.backspace_input(); // trailing space
    state.backspace_input(); // whole token
    assert_eq!(state.input_buffer, "");
    assert!(state.take_images_for_message("hello").is_empty());
}

#[test]
fn request_turn_cancel_is_idempotent() {
    let mut state = TuiSessionState::new(
        "session".into(),
        "model".into(),
        "@build".into(),
        "AcceptEdits".into(),
        PathBuf::from("."),
        false,
    );
    state.set_busy_state(BusyState::Streaming);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<TuiCmd>();
    let cancel = Arc::new(AtomicBool::new(false));

    request_turn_cancel(&mut state, Some(&cancel), &tx);
    request_turn_cancel(&mut state, Some(&cancel), &tx);

    let first = rx.try_recv().ok();
    let second = rx.try_recv().ok();
    assert!(matches!(first, Some(TuiCmd::CancelTurn)));
    assert!(second.is_none());
    let cancel_msgs = state
        .blocks
        .iter()
        .filter(|b| matches!(b, super::DisplayBlock::System(s) if s == "Cancelling current run..."))
        .count();
    assert_eq!(cancel_msgs, 1);
}

#[test]
fn cancel_puts_unsent_messages_back_in_the_prompt() {
    let mut state = TuiSessionState::new(
        "session".into(),
        "model".into(),
        "@build".into(),
        "AcceptEdits".into(),
        PathBuf::from("."),
        false,
    );
    state.steer_inbox = Some(Default::default());
    state.set_busy_state(BusyState::Streaming);
    assert!(state.steer("use tabs".into()));
    state.followup_queue.push_back("then run tests".into());
    assert_eq!(state.unsent_count(), 2);
    state.set_input_text("draft");
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<TuiCmd>();
    let cancel = Arc::new(AtomicBool::new(false));
    request_turn_cancel(&mut state, Some(&cancel), &tx);
    assert_eq!(state.input_buffer, "use tabs\nthen run tests\ndraft");
    assert_eq!(state.unsent_count(), 0);
}

#[test]
fn ctrl_c_clears_the_prompt_then_asks_before_exiting() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut g = TuiSessionState::new(
        "session".into(),
        "model".into(),
        "@build".into(),
        "Default".into(),
        PathBuf::from("."),
        false,
    );
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<TuiCmd>();
    let mut cache = super::TranscriptRenderCache::default();
    let mut scroll = crate::tui::scroll_buffer::ScrollBuffer::default();
    let mut history: Vec<String> = Vec::new();
    let mut history_index = None;
    let mut draft = String::new();
    let mut armed = None;
    let mut press = |g: &mut TuiSessionState, armed: &mut Option<std::time::Instant>| {
        super::handle_key_event(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            g,
            None,
            &[],
            &[],
            &mut cache,
            &mut scroll,
            3,
            &mut history,
            &mut history_index,
            &mut draft,
            armed,
            &tx,
            None,
            None,
            None,
        )
    };
    g.set_input_text("half-typed idea");
    assert_eq!(press(&mut g, &mut armed), super::KeyFlow::Continue);
    assert!(g.input_buffer.is_empty());
    assert!(g.exit_hint.is_none());
    assert_eq!(press(&mut g, &mut armed), super::KeyFlow::Continue);
    assert_eq!(g.exit_hint.map(|h| h.1), Some("Press Ctrl-C again to exit"));
    assert!(g.blocks.is_empty(), "the hint lives in the footer");
    assert_eq!(press(&mut g, &mut armed), super::KeyFlow::Exit);
    assert_eq!(history, vec!["half-typed idea".to_string()]);
}

// ── Snapshot tests (insta) ─────────────────────────────────────────

fn lines_to_text(lines: &[ratatui::text::Line<'_>]) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn snapshot_transcript_user_and_assistant() {
    let mut st = TuiSessionState::new(
        "test-snap".into(),
        "test-model".into(),
        "@build".into(),
        "default".into(),
        PathBuf::from("/tmp"),
        false,
    );
    st.blocks
        .push(super::DisplayBlock::User("Hello world".into()));
    st.blocks.push(super::DisplayBlock::Assistant(
        "Hi! How can I help you today?".into(),
    ));
    st.touch_transcript();
    let (lines, _hits) = transcript_lines_and_hits(&st, 60);
    insta::assert_snapshot!("transcript_user_assistant", lines_to_text(&lines));
}

#[test]
fn long_user_message_shows_marker_only_on_first_row() {
    let mut st = TuiSessionState::new(
        "test-wrap".into(),
        "test-model".into(),
        "@build".into(),
        "default".into(),
        PathBuf::from("/tmp"),
        false,
    );
    let long = "one paragraph pasted by the user that easily wraps across \
                several transcript rows at a narrow terminal width because \
                it just keeps going and going without a newline";
    st.blocks.push(super::DisplayBlock::User(long.into()));
    st.touch_transcript();
    let (lines, _hits) = transcript_lines_and_hits(&st, 40);
    let texts: Vec<String> = lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    let marker_rows = texts.iter().filter(|t| t.starts_with("> ")).count();
    let continuation_rows = texts
        .iter()
        .filter(|t| t.starts_with("  ") && !t.trim().is_empty())
        .count();
    assert_eq!(marker_rows, 1, "exactly one `>` marker: {texts:#?}");
    assert!(
        continuation_rows >= 2,
        "wrapped continuations indented: {texts:#?}"
    );
}

#[test]
fn snapshot_transcript_tool_done() {
    let mut st = TuiSessionState::new(
        "test-snap".into(),
        "test-model".into(),
        "@build".into(),
        "default".into(),
        PathBuf::from("/tmp"),
        false,
    );
    st.blocks.push(super::DisplayBlock::ToolDone {
        name: "execute_bash".into(),
        call_id: "call-1".into(),
        input: String::new(),
        ok: true,
        detail: "hello world\nexit code: 0".into(),
    });
    st.touch_transcript();
    let (lines, _hits) = transcript_lines_and_hits(&st, 60);
    insta::assert_snapshot!("transcript_tool_done", lines_to_text(&lines));
}

#[test]
fn snapshot_markdown_code_block() {
    let md =
        "Here's some code:\n\n```rust\nfn main() {\n    println!(\"hello\");\n}\n```\n\nThat's it.";
    let lines = render_markdown_lines(md);
    insta::assert_snapshot!("markdown_code_block", lines_to_text(&lines));
}

#[test]
fn snapshot_markdown_table() {
    let md = "| Name | Value |\n|------|-------|\n| foo  | 42    |\n| bar  | 99    |";
    let lines = render_markdown_lines(md);
    insta::assert_snapshot!("markdown_table", lines_to_text(&lines));
}

#[test]
fn snapshot_composer_with_mention() {
    let line = composer_line("check @src/main.rs for errors", 30);
    let text = line
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect::<String>();
    insta::assert_snapshot!("composer_mention", text);
}

#[test]
fn snapshot_context_gauge() {
    use crate::tui::widgets::status_bar::context_gauge_spans;
    let spans = context_gauge_spans(64_000, "gpt-4o");
    let text: String = spans.iter().map(|s| s.content.as_ref()).collect();
    insta::assert_snapshot!("context_gauge_50pct", text);
}

#[test]
fn snapshot_diff_hunks() {
    let old = "line1\nline2\nline3\nline4\nline5\n";
    let new = "line1\nmodified2\nline3\nnew_line\nline4\nline5\n";
    let hunks = parse_diff_hunks(old, new);
    let text: String = hunks
        .iter()
        .map(|h| {
            let lines: String = h
                .lines
                .iter()
                .map(|(s, t)| format!("{s}{t}"))
                .collect::<Vec<_>>()
                .join("\n");
            format!("{}\n{}", h.header, lines)
        })
        .collect::<Vec<_>>()
        .join("\n---\n");
    insta::assert_snapshot!("diff_hunks", text);
}
