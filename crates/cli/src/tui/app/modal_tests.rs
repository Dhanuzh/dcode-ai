//! Every popup that owns the keyboard (`Modal`) must answer Esc and Enter:
//! Esc closes it, Enter does something (picks, submits, closes). A popup
//! where one of them silently does nothing is the "key does nothing" bug
//! (Ctrl+F Enter, v1.1.3).

use super::*;
use crate::tui::btw::BtwView;
use crate::tui::state::{ApprovalRequest, Modal, RewindPending, SessionPickerEntry};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn state() -> TuiSessionState {
    let mut g = TuiSessionState::new(
        "session".into(),
        "model".into(),
        "@build".into(),
        "Default".into(),
        PathBuf::from("."),
        false,
    );
    g.blocks = vec![
        DisplayBlock::User("first question".into()),
        DisplayBlock::Assistant("first answer".into()),
        DisplayBlock::User("second question".into()),
        DisplayBlock::Assistant("second answer".into()),
    ];
    g
}

/// What a key visibly changed: the popup on top, the prompt, the transcript.
fn fingerprint(g: &TuiSessionState) -> String {
    format!(
        "{:?}|{}|{}|{:?}",
        g.active_modal(),
        g.input_buffer,
        g.blocks.len(),
        g.toast.as_ref().map(|t| t.message.clone()),
    )
}

/// Press `code` in `g`; true when anything changed or a command was sent.
fn press(g: &mut TuiSessionState, code: KeyCode) -> bool {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<TuiCmd>();
    let (qtx, mut qrx) = tokio::sync::mpsc::unbounded_channel();
    let (atx, mut arx) = tokio::sync::mpsc::unbounded_channel();
    let mut cache = TranscriptRenderCache::default();
    let mut scroll = crate::tui::scroll_buffer::ScrollBuffer::default();
    let mut history: Vec<String> = Vec::new();
    let mut history_index = None;
    let mut draft = String::new();
    let mut armed = None;
    let before = fingerprint(g);
    handle_key_event(
        KeyEvent::new(code, KeyModifiers::NONE),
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
        &mut armed,
        &tx,
        Some(&qtx),
        Some(&atx),
        None,
    );
    fingerprint(g) != before
        || rx.try_recv().is_ok()
        || qrx.try_recv().is_ok()
        || arx.try_recv().is_ok()
}

/// Open `m` on `g`. `None`: the popup can't be built without the
/// filesystem, the network or a config, with the reason.
fn open(g: &mut TuiSessionState, m: Modal) -> Result<(), &'static str> {
    match m {
        Modal::Sudo => {
            g.sudo_prompt = Some(Box::new(crate::tui::sudo_prompt::SudoPrompt::new(
                "password for sudo",
                None,
            )))
        }
        Modal::Setup => return Err("reads the providers config"),
        Modal::McpPanel => return Err("reads .mcp.json from disk"),
        Modal::PluginBrowser => return Err("reads the plugin marketplace"),
        Modal::VideoTimeline => return Err("needs a recorded video"),
        Modal::Approval => {
            g.active_approval = Some(ApprovalRequest {
                call_id: "c1".into(),
                tool: "execute_bash".into(),
                description: "run ls".into(),
                input: r#"{"command":"ls"}"#.into(),
            })
        }
        Modal::CommandPalette => g.command_palette_open = true,
        Modal::Info => g.open_info_modal("Info", vec!["line".into()]),
        Modal::ModelPicker => return Err("entries come from the provider"),
        Modal::Connect => g.open_connect_modal(),
        Modal::ProjectPicker => g.open_project_picker(),
        Modal::Btw => {
            g.btw = Some(BtwView {
                question: "why?".into(),
                answer: "because".into(),
                done: true,
                error: None,
                scroll: 0,
            })
        }
        Modal::Choice => g
            .choice_prompts
            .push_back(crate::tui::choice::ChoicePrompt {
                title: "Apply?".into(),
                body: vec![],
                options: vec!["apply".into(), "cancel".into()],
                index: 0,
                esc_index: 1,
                hint: None,
                action: crate::tui::choice::ChoiceAction::DoctorFix { fixes: vec![] },
            }),
        Modal::Question => {
            g.active_question = Some(
                serde_json::from_value(serde_json::json!({
                    "question_id": "q1",
                    "call_id": "c1",
                    "prompt": "Which one?",
                    "options": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}],
                    "suggested_answer": "a",
                }))
                .expect("question payload"),
            );
            g.open_question_modal();
        }
        Modal::ThemePicker => g.open_theme_picker(vec!["claude".into(), "dark".into()], 0),
        Modal::AgentPicker => g.open_agent_picker(0),
        Modal::Backtrack => {
            assert!(g.open_backtrack(), "two prompts to rewind to");
        }
        Modal::PlanExit => g.plan_exit_index = Some(0),
        Modal::Rewind => {
            g.rewind_pending = Some(RewindPending {
                user_index_from_end: 0,
                block_idx: 2,
                text: "second question".into(),
                index: 0,
                preview: Some(vec![]),
            })
        }
        Modal::SessionPicker => g.open_session_picker(
            vec![SessionPickerEntry {
                id: "s2".into(),
                label: "older session".into(),
                meta: "1h ago".into(),
                search_text: "older session".into(),
                content: String::new(),
                preview: String::new(),
            }],
            "session",
        ),
        Modal::Pins => {
            g.pinned_notes = vec![crate::tui::state::PinnedNote {
                title: "a".into(),
                body: "pinned reply".into(),
            }];
            g.open_pins_modal();
        }
        Modal::Find => {
            g.open_transcript_search();
            g.transcript_search_query = "answer".into();
        }
        Modal::AnthropicOauth => {
            g.open_anthropic_oauth_modal("https://example.invalid/auth".into(), "v".into());
            g.anthropic_oauth_code_input = "code".into();
        }
        Modal::BranchPicker => g.open_branch_picker(vec!["main".into(), "dev".into()], "main"),
        Modal::PermissionPicker => g.open_permission_picker(0),
        Modal::SubAgents => {
            g.subagents.push(crate::tui::state::SubagentRow {
                id: "child-1".into(),
                task: "look around".into(),
                running: true,
                ..Default::default()
            });
            g.open_subagent_modal();
        }
        Modal::HistorySearch => {
            // As Ctrl+R opens it.
            g.composer_history_search_open = true;
            g.composer_history_search_items = vec!["fix the parser".into()];
        }
    }
    Ok(())
}

#[test]
fn every_popup_closes_on_esc_and_acts_on_enter() {
    let mut failures = Vec::new();
    for m in Modal::ALL {
        let mut g = state();
        if open(&mut g, m).is_err() {
            continue;
        }
        assert_eq!(g.active_modal(), Some(m), "{m:?} did not open");
        press(&mut g, KeyCode::Esc);
        if g.modal_is_open(m) {
            failures.push(format!("{m:?}: Esc left it open"));
        }

        let mut g = state();
        open(&mut g, m).expect("opened above");
        if m == Modal::Sudo {
            // An empty password is not sent: type one first.
            press(&mut g, KeyCode::Char('x'));
        }
        if !press(&mut g, KeyCode::Enter) {
            failures.push(format!("{m:?}: Enter did nothing"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Popups drawn somewhere other than the composer's place.
fn drawn_elsewhere(m: Modal) -> bool {
    matches!(
        m,
        // Centered popups (app/frame.rs) and the full-screen panels.
        Modal::Sudo
            | Modal::Setup
            | Modal::McpPanel
            | Modal::PluginBrowser
            | Modal::VideoTimeline
            | Modal::CommandPalette
            | Modal::Info
            | Modal::ModelPicker
            | Modal::Connect
            | Modal::ProjectPicker
            | Modal::AgentPicker
            // Replaces the composer (app/frame.rs).
            | Modal::SessionPicker
            // The background agents panel highlights the selected agent.
            | Modal::SubAgents
    )
}

#[test]
fn every_popup_that_opens_is_drawn() {
    // The bug of v1.1.3: seven popups opened, took no keys and showed
    // nothing. Whatever is open now shows in the composer's place unless
    // it is drawn elsewhere.
    for m in Modal::ALL {
        let mut g = state();
        if open(&mut g, m).is_err() || drawn_elsewhere(m) {
            continue;
        }
        assert!(
            crate::tui::render::prompt_box::active_prompt_box(&g, 80).is_some(),
            "{m:?} is open but nothing draws it"
        );
    }
}

/// The inline view at `w` × `h`, as text.
fn screen(g: &mut TuiSessionState, w: u16, h: u16) -> Vec<String> {
    use ratatui::{Terminal, backend::TestBackend};
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    let entries = load_slash_entries(std::path::Path::new("."), &[], &[], &[]);
    let slash = filter_slash_entries(&entries, &g.input_buffer);
    let mut cache = TranscriptRenderCache::default();
    term.draw(|f| draw_inline_frame(f, g, &slash, &[], 0, &mut cache))
        .unwrap();
    let buf = term.backend().buffer().clone();
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

#[test]
fn every_popup_is_the_same_card_at_any_size() {
    for m in Modal::ALL {
        if matches!(m, Modal::SubAgents) {
            continue;
        }
        for (w, h) in [(100, 40), (60, 24), (34, 12), (12, 6)] {
            let mut g = state();
            if open(&mut g, m).is_err() {
                break;
            }
            let rows = screen(&mut g, w, h);
            let all = rows.join("\n");
            if w == 100 {
                // `--nocapture` shows them all.
                println!("{m:?}\n{all}");
                assert!(rows.iter().any(|r| r.contains("╭ ")), "{m:?}\n{all}");
                let bottom = rows.iter().rev().find(|r| r.contains('╰'));
                let bottom = bottom.unwrap_or_else(|| panic!("{m:?} has no edge\n{all}"));
                assert!(
                    bottom.contains("esc") || bottom.contains("enter"),
                    "{m:?} says no keys on its edge\n{all}"
                );
            }
        }
    }
}

#[test]
fn the_slash_panel_rows_match_what_a_click_picks() {
    let mut g = state();
    g.set_input_text("/che");
    let rows = screen(&mut g, 80, 40);
    let top = rows.iter().position(|r| r.contains("╭ Commands")).unwrap();
    let entries = load_slash_entries(std::path::Path::new("."), &[], &[], &[]);
    let shown = filter_slash_entries(&entries, "/che");
    assert!(!g.panel_rows.is_empty());
    let mut last = usize::MAX;
    for (k, &i) in g.panel_rows.iter().enumerate() {
        if i != last {
            let cmd = shown[i].command_str();
            assert!(
                rows[top + 1 + k].contains(cmd.as_str()),
                "{}",
                rows.join("\n")
            );
        }
        last = i;
    }
    // Click the second command.
    let row = g.panel_rows.iter().position(|&i| i == 1).unwrap();
    let click = crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 10,
        row: (top + 1 + row) as u16,
        modifiers: KeyModifiers::NONE,
    };
    assert!(mouse::click_panel_row(click, &mut g, &entries, &[]));
    assert_eq!(g.input_buffer, shown[1].completion());
    // The panel is gone: a click there is nobody's.
    g.set_input_text("");
    screen(&mut g, 80, 40);
    assert!(!mouse::click_panel_row(click, &mut g, &entries, &[]));
}

#[test]
fn the_start_card_lines_up_at_any_width() {
    let info = StartInfo {
        model: "claude-opus-5-5".into(),
        workspace: "/a/very/long/folder/name/that/does/not/fit/in/the/card/acme-shop".into(),
        branch: "feature/日本語-branch".into(),
        last_session: Some((
            "fix the login bug that shows up only on Mondays, in every browser".into(),
            "3h ago".into(),
        )),
    };
    for w in [20, 40, 60, 120] {
        let lines = banner_lines(&info, w);
        let widths: Vec<usize> = lines
            .iter()
            .filter(|l| {
                l.spans
                    .first()
                    .is_some_and(|s| ["╭", "╰", "│ "].contains(&s.content.as_ref()))
            })
            .map(|l| l.width())
            .collect();
        assert!(widths.len() > 8);
        assert!(widths.iter().all(|n| *n == widths[0]), "{w}: {widths:?}");
        for l in &lines {
            println!("{l}");
        }
    }
}

#[test]
fn a_key_does_not_close_the_popup_it_belongs_to() {
    // Each popup survives an arrow key (they used to be force-closed by
    // any key before their handler ran).
    for m in Modal::ALL {
        let mut g = state();
        if open(&mut g, m).is_err() || matches!(m, Modal::SubAgents) {
            // SubAgents: ↑ on the first agent goes back to the prompt.
            continue;
        }
        press(&mut g, KeyCode::Down);
        assert!(g.modal_is_open(m), "{m:?} closed on ↓");
    }
}

#[test]
fn approval_wins_over_an_open_picker_for_keys_and_screen() {
    let mut g = state();
    open(&mut g, Modal::ThemePicker).unwrap();
    open(&mut g, Modal::Approval).unwrap();
    assert_eq!(g.active_modal(), Some(Modal::Approval));
    let pb = crate::tui::render::prompt_box::active_prompt_box(&g, 80).expect("a prompt box");
    assert_ne!(pb.title, "Theme");
    // `n` answers the approval; the theme picker is back on top.
    answer(&mut g, 'n');
    assert!(g.active_approval.is_none());
    assert_eq!(g.active_modal(), Some(Modal::ThemePicker));
}

#[test]
fn the_drawn_prompt_box_is_the_popup_that_takes_keys() {
    // Find and the theme picker both open: the theme picker is first in
    // `Modal`'s order, so it is drawn and takes the keys.
    let mut g = state();
    open(&mut g, Modal::Find).unwrap();
    open(&mut g, Modal::ThemePicker).unwrap();
    assert_eq!(g.active_modal(), Some(Modal::ThemePicker));
    let pb = crate::tui::render::prompt_box::active_prompt_box(&g, 80).expect("a prompt box");
    assert_ne!(pb.title, "Find in conversation");
}

/// Press an answer key and let it stand alone.
fn answer(g: &mut TuiSessionState, c: char) {
    press(g, KeyCode::Char(c));
    assert!(
        g.active_approval.is_some(),
        "answered before it stood alone"
    );
    g.approval_guard.age();
    let key = approval_guard::due(g).expect("an answer");
    press(g, key.code);
}

fn type_text(g: &mut TuiSessionState, s: &str) {
    for c in s.chars() {
        press(g, KeyCode::Char(c));
    }
}

#[test]
fn a_message_typed_at_a_permission_prompt_is_not_an_answer() {
    // v1.3.17: "change: …" typed while it worked hit `a`, always allow.
    for msg in ["change: add 5", "add coffee", "yes but slower", "2 more"] {
        let mut g = state();
        let inbox = Arc::new(std::sync::Mutex::new(Vec::new()));
        g.steer_inbox = Some(inbox.clone());
        open(&mut g, Modal::Approval).unwrap();
        type_text(&mut g, msg);
        assert!(g.active_approval.is_some(), "{msg}");
        assert_eq!(g.input_buffer, msg);
        press(&mut g, KeyCode::Enter);
        assert!(g.active_approval.is_some(), "{msg}: Enter answered");
        assert_eq!(*inbox.lock().unwrap(), vec![msg.to_string()]);
        // The prompt still takes its answer afterwards.
        g.approval_guard.age();
        answer(&mut g, 'y');
        assert!(g.active_approval.is_none());
    }
}

#[test]
fn a_prompt_opening_mid_word_does_not_take_the_next_keys() {
    let mut g = state();
    type_text(&mut g, "banan");
    open(&mut g, Modal::Approval).unwrap();
    press(&mut g, KeyCode::Char('a'));
    g.approval_guard.age();
    assert!(approval_guard::due(&mut g).is_none());
    assert!(g.active_approval.is_some());
    // Esc says no and gives the whole message back.
    press(&mut g, KeyCode::Esc);
    g.sync_prompt_draft();
    assert!(g.active_approval.is_none());
    assert_eq!(g.input_buffer, "banana");

    // Enter right after typing doesn't pick "Yes".
    let mut g = state();
    type_text(&mut g, "ok go");
    open(&mut g, Modal::Approval).unwrap();
    press(&mut g, KeyCode::Enter);
    assert!(g.active_approval.is_some());
}

#[test]
fn an_answer_right_after_sending_a_message_counts() {
    let mut g = state();
    type_text(&mut g, "create the note");
    g.take_input_text(); // sent
    open(&mut g, Modal::Approval).unwrap();
    answer(&mut g, '1');
    assert!(g.active_approval.is_none());
}

#[test]
fn the_dive_panels_buttons_answer_only_their_own_prompt() {
    use crate::dive_panel::Choice;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut g = state();
    open(&mut g, Modal::Approval).unwrap();
    // A click on a prompt that is gone must not approve the next one.
    g.panel_answer = Some(("c0".into(), Choice::Yes));
    approval_guard::from_panel(&mut g, Some(&tx));
    assert!(g.active_approval.is_some() && g.panel_answer.is_none());
    assert!(rx.try_recv().is_err());

    for choice in [Choice::Yes, Choice::Always, Choice::No] {
        let mut g = state();
        open(&mut g, Modal::Approval).unwrap();
        g.panel_answer = Some(("c1".into(), choice));
        approval_guard::from_panel(&mut g, Some(&tx));
        assert!(g.active_approval.is_none());
        let sent = rx.try_recv().expect("an answer");
        let right = match (choice, &sent) {
            (Choice::Always, ApprovalAnswer::AllowPattern { call_id, pattern }) => {
                call_id == "c1" && pattern == "execute_bash:ls*"
            }
            (Choice::Yes, ApprovalAnswer::Verdict { approved, .. }) => *approved,
            (Choice::No, ApprovalAnswer::Verdict { approved, .. }) => !approved,
            _ => false,
        };
        assert!(right, "{choice:?} sent {sent:?}");
    }
}
