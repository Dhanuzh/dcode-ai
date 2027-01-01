//! Opening, closing and key handling of the popups (pickers, modals,
//! find), and which one owns the keyboard: `active_modal`.

use super::*;

impl TuiSessionState {
    /// Apply one key to the open history-search overlay, returning `true` (the
    /// key is always consumed while the overlay is open). The crossterm→key
    /// mapping stays in the event loop; the state machine lives here so it can
    /// be unit-tested without a terminal.
    pub fn apply_history_search_key(&mut self, key: HistorySearchKey, history: &[String]) -> bool {
        let matches = self.history_search_matches(history);
        match key {
            HistorySearchKey::Cancel => self.close_history_search(),
            HistorySearchKey::Backspace => {
                self.composer_history_search_query.pop();
                self.composer_history_search_index = 0;
            }
            HistorySearchKey::Up => {
                if !matches.is_empty() {
                    self.composer_history_search_index =
                        self.composer_history_search_index.saturating_sub(1);
                }
            }
            HistorySearchKey::Down => {
                if !matches.is_empty() {
                    self.composer_history_search_index = (self.composer_history_search_index + 1)
                        .min(matches.len().saturating_sub(1));
                }
            }
            HistorySearchKey::Accept => {
                if !matches.is_empty() {
                    let pick = self
                        .composer_history_search_index
                        .min(matches.len().saturating_sub(1));
                    if let Some(entry) = matches.get(pick) {
                        self.set_input_text(entry.clone());
                    }
                }
                self.close_history_search();
            }
            HistorySearchKey::Char(c) => {
                self.composer_history_search_query.push(c);
                self.composer_history_search_index = 0;
            }
        }
        true
    }

    /// Apply one key to the open branch-picker overlay. Returns a [`TuiCmd`] to
    /// dispatch (switch/create) when the selection is accepted, else `None`.
    /// As with history search, the crossterm mapping stays in the event loop so
    /// these transitions are unit-testable without a terminal.
    pub fn apply_branch_picker_key(&mut self, key: BranchPickerKey) -> Option<TuiCmd> {
        match key {
            BranchPickerKey::Cancel => self.close_branch_picker(),
            BranchPickerKey::Up => {
                if !filtered_branch_indices(&self.branch_picker_branches, &self.branch_picker_query)
                    .is_empty()
                {
                    self.branch_picker_index = self.branch_picker_index.saturating_sub(1);
                }
            }
            BranchPickerKey::Down => {
                let n = filtered_branch_indices(
                    &self.branch_picker_branches,
                    &self.branch_picker_query,
                )
                .len();
                if n > 0 {
                    self.branch_picker_index = (self.branch_picker_index + 1).min(n - 1);
                }
            }
            BranchPickerKey::Accept => {
                let cmd = branch_picker_enter_command(
                    &self.branch_picker_branches,
                    &self.branch_picker_query,
                    self.branch_picker_index,
                );
                self.close_branch_picker();
                return cmd;
            }
            BranchPickerKey::Backspace => {
                self.branch_picker_query.pop();
                let filtered = filtered_branch_indices(
                    &self.branch_picker_branches,
                    &self.branch_picker_query,
                );
                self.branch_picker_index = self
                    .branch_picker_index
                    .min(filtered.len().saturating_sub(1));
            }
            BranchPickerKey::Char(c) => {
                self.branch_picker_query.push(c);
                self.branch_picker_index = 0;
            }
        }
        None
    }

    /// Apply one key to the open interactive-question modal. Navigation/cancel
    /// mutate state in place; an accepted option is returned for the loop to
    /// route to the right answer channel.
    pub fn apply_question_modal_key(&mut self, key: QuestionModalKey) -> QuestionModalOutcome {
        let Some(q) = self.active_question.clone() else {
            return QuestionModalOutcome::Stay;
        };
        let rows = QuestionRows::of(&q);
        if self.question_checked.len() != q.options.len() {
            self.question_checked = vec![false; q.options.len()];
        }
        let idx = self.question_modal_index.min(rows.total - 1);
        let on_custom = rows.custom == Some(idx);
        let answer = |selection| QuestionModalOutcome::Answer {
            question_id: q.question_id.clone(),
            selection,
        };
        match key {
            QuestionModalKey::Cancel => {
                if q.allow_custom {
                    // Fall back to the composer; the question stays active.
                    self.close_question_modal();
                    let mut hint = String::from("Question still waiting — answer in the prompt: ");
                    let picks: Vec<String> = q
                        .options
                        .iter()
                        .enumerate()
                        .map(|(i, o)| format!("{} {}", i + 1, o.label))
                        .collect();
                    hint.push_str(&picks.join(" · "));
                    hint.push_str(", or type your own answer.");
                    self.push_block(DisplayBlock::System(hint));
                    QuestionModalOutcome::CloseKeepActive
                } else {
                    QuestionModalOutcome::Stay
                }
            }
            QuestionModalKey::Up => {
                self.question_modal_index = idx.saturating_sub(1);
                QuestionModalOutcome::Stay
            }
            QuestionModalKey::Down => {
                self.question_modal_index = (idx + 1).min(rows.total - 1);
                QuestionModalOutcome::Stay
            }
            QuestionModalKey::Backspace => {
                if on_custom {
                    self.question_custom.pop();
                }
                QuestionModalOutcome::Stay
            }
            QuestionModalKey::Char(c) if on_custom => {
                self.question_custom.push(c);
                QuestionModalOutcome::Stay
            }
            QuestionModalKey::Char(c) => {
                if let Some(n) = c.to_digit(10).map(|d| d as usize)
                    && (1..=q.options.len()).contains(&n)
                {
                    self.question_modal_index = n - 1;
                    if q.multi_select {
                        self.question_checked[n - 1] ^= true;
                        return QuestionModalOutcome::Stay;
                    }
                    self.close_question_modal();
                    return answer(QuestionSelection::Option {
                        option_id: q.options[n - 1].id.clone(),
                    });
                }
                match c {
                    ' ' if q.multi_select && idx < q.options.len() => {
                        self.question_checked[idx] ^= true;
                    }
                    'k' => self.question_modal_index = idx.saturating_sub(1),
                    'j' => self.question_modal_index = (idx + 1).min(rows.total - 1),
                    // Typing anywhere else starts a written answer.
                    c if rows.custom.is_some() && !c.is_control() => {
                        self.question_modal_index = rows.custom.unwrap_or(idx);
                        self.question_custom.push(c);
                    }
                    _ => {}
                }
                QuestionModalOutcome::Stay
            }
            QuestionModalKey::Accept => {
                if on_custom {
                    let text = self.question_custom.trim().to_string();
                    if text.is_empty() {
                        return QuestionModalOutcome::Stay;
                    }
                    self.close_question_modal();
                    return answer(QuestionSelection::Custom { text });
                }
                if q.multi_select {
                    if idx < q.options.len() {
                        self.question_checked[idx] ^= true;
                        return QuestionModalOutcome::Stay;
                    }
                    // The Submit row.
                    let option_ids: Vec<String> = q
                        .options
                        .iter()
                        .zip(&self.question_checked)
                        .filter(|(_, on)| **on)
                        .map(|(o, _)| o.id.clone())
                        .collect();
                    let custom = self.question_custom.trim().to_string();
                    self.close_question_modal();
                    if option_ids.is_empty() && !custom.is_empty() {
                        return answer(QuestionSelection::Custom { text: custom });
                    }
                    return answer(QuestionSelection::Options { option_ids });
                }
                self.close_question_modal();
                answer(QuestionSelection::Option {
                    option_id: q.options[idx].id.clone(),
                })
            }
        }
    }

    /// Apply one key to the open model picker. On Accept, returns the chosen
    /// [`ModelPickerAction`] for the loop to route; nav/search mutate in place.
    pub fn apply_model_picker_key(&mut self, key: ModelPickerKey) -> Option<ModelPickerAction> {
        let filter = self.model_picker_search.to_ascii_lowercase();
        let is_match = |e: &ModelPickerEntry| {
            !e.is_header
                && (filter.is_empty()
                    || e.label.to_ascii_lowercase().contains(&filter)
                    || e.detail.to_ascii_lowercase().contains(&filter))
        };
        let selectable_count = self
            .model_picker_entries
            .iter()
            .filter(|e| is_match(e))
            .count();
        match key {
            ModelPickerKey::Cancel => self.close_model_picker(),
            ModelPickerKey::Up => {
                if selectable_count > 0 {
                    self.model_picker_index = self
                        .model_picker_index
                        .saturating_sub(1)
                        .min(selectable_count - 1);
                }
            }
            ModelPickerKey::Down => {
                if selectable_count > 0 {
                    self.model_picker_index =
                        (self.model_picker_index + 1).min(selectable_count - 1);
                }
            }
            ModelPickerKey::Accept => {
                let action = {
                    let selectable: Vec<&ModelPickerEntry> = self
                        .model_picker_entries
                        .iter()
                        .filter(|e| is_match(e))
                        .collect();
                    let pick = self
                        .model_picker_index
                        .min(selectable.len().saturating_sub(1));
                    selectable.get(pick).map(|e| e.action.clone())
                };
                if let Some(action) = action {
                    self.close_model_picker();
                    return Some(action);
                }
            }
            ModelPickerKey::Backspace => {
                self.model_picker_search.pop();
                self.model_picker_index = 0;
                self.model_picker_scroll = 0;
            }
            ModelPickerKey::Char(c) => {
                self.model_picker_search.push(c);
                self.model_picker_index = 0;
                self.model_picker_scroll = 0;
            }
        }
        None
    }

    /// Apply one key to the open connect-provider modal. On Accept, returns the
    /// selected [`ConnectAction`] for the loop to route (it needs `AuthStore`
    /// I/O); nav/search and the "ignore the opening Enter" guard mutate in place.
    pub fn apply_connect_modal_key(&mut self, key: ConnectModalKey) -> Option<ConnectAction> {
        let rows = build_connect_rows(&self.connect_search);
        let n_sel = selectable_row_indices(&rows).len();
        match key {
            ConnectModalKey::Cancel => {
                if !self.onboarding_mode {
                    self.close_connect_modal();
                }
            }
            ConnectModalKey::Up => {
                self.connect_modal_ignore_enter_once = false;
                if n_sel > 0 {
                    self.connect_menu_index =
                        self.connect_menu_index.saturating_sub(1).min(n_sel - 1);
                }
            }
            ConnectModalKey::Down => {
                self.connect_modal_ignore_enter_once = false;
                if n_sel > 0 {
                    self.connect_menu_index = (self.connect_menu_index + 1).min(n_sel - 1);
                }
            }
            ConnectModalKey::Accept => {
                if self.connect_modal_ignore_enter_once {
                    // Swallow the same Enter that opened the modal.
                    self.connect_modal_ignore_enter_once = false;
                    return None;
                }
                if let Some((_p, _title, action)) =
                    provider_at_selection(&rows, self.connect_menu_index)
                {
                    self.close_connect_modal();
                    return Some(action);
                }
            }
            ConnectModalKey::Backspace => {
                self.connect_modal_ignore_enter_once = false;
                self.connect_search.pop();
                self.connect_menu_index = 0;
                self.connect_modal_scroll = 0;
                let rows2 = build_connect_rows(&self.connect_search);
                self.connect_menu_index = clamp_selection(self.connect_menu_index, &rows2);
            }
            ConnectModalKey::Char(c) => {
                self.connect_modal_ignore_enter_once = false;
                self.connect_search.push(c);
                self.connect_menu_index = 0;
                self.connect_modal_scroll = 0;
                let rows2 = build_connect_rows(&self.connect_search);
                self.connect_menu_index = clamp_selection(self.connect_menu_index, &rows2);
            }
        }
        None
    }

    /// Apply one key to the open pinned-notes modal. Returns `true` if the user
    /// requested a copy of the selected note — the loop performs the clipboard
    /// write and status message (the only side effect this overlay needs).
    pub fn apply_pins_modal_key(&mut self, key: PinsModalKey) -> bool {
        match key {
            PinsModalKey::Close => self.close_pins_modal(),
            PinsModalKey::Up => {
                self.pins_modal_index = self.pins_modal_index.saturating_sub(1);
            }
            PinsModalKey::Down => {
                if !self.pinned_notes.is_empty() {
                    self.pins_modal_index =
                        (self.pins_modal_index + 1).min(self.pinned_notes.len().saturating_sub(1));
                }
            }
            PinsModalKey::Delete => {
                let idx = self.pins_modal_index;
                if idx < self.pinned_notes.len() {
                    self.pinned_notes.remove(idx);
                    self.pins_modal_index = self
                        .pins_modal_index
                        .min(self.pinned_notes.len().saturating_sub(1));
                }
                if self.pinned_notes.is_empty() {
                    self.close_pins_modal();
                }
            }
            // Put the pinned text in the prompt, to send or edit.
            PinsModalKey::Accept => {
                let body = self
                    .pinned_notes
                    .get(self.pins_modal_index)
                    .map(|n| n.body.clone());
                self.close_pins_modal();
                if let Some(body) = body {
                    self.set_input_text(body);
                }
            }
            PinsModalKey::Copy => return true,
        }
        false
    }

    /// Apply one key to the open session picker. On Accept, returns the session
    /// id to resume; nav/search mutate in place.
    pub fn apply_session_picker_key(&mut self, key: SessionPickerKey) -> Option<String> {
        let filter = self.session_picker_search.clone();
        let is_match = |e: &SessionPickerEntry| e.search(&filter).is_some();
        let count = self
            .session_picker_entries
            .iter()
            .filter(|e| is_match(e))
            .count();
        match key {
            SessionPickerKey::Cancel => self.close_session_picker(),
            SessionPickerKey::Up => {
                self.session_picker_index = self.session_picker_index.saturating_sub(1);
            }
            SessionPickerKey::Down => {
                if count > 0 {
                    self.session_picker_index =
                        (self.session_picker_index + 1).min(count.saturating_sub(1));
                }
            }
            SessionPickerKey::Accept => {
                let id = {
                    let filtered: Vec<&SessionPickerEntry> = self
                        .session_picker_entries
                        .iter()
                        .filter(|e| is_match(e))
                        .collect();
                    let pick = self
                        .session_picker_index
                        .min(filtered.len().saturating_sub(1));
                    filtered.get(pick).map(|e| {
                        // Found by what was said (not its title): show it.
                        let inside = matches!(e.search(&filter), Some(Some(_)));
                        (e.id.clone(), inside)
                    })
                };
                if let Some((id, inside)) = id {
                    self.find_after_resume = inside.then(|| filter.trim().to_string());
                    self.close_session_picker();
                    return Some(id);
                }
            }
            SessionPickerKey::Backspace => {
                self.session_picker_search.pop();
                self.session_picker_index = 0;
                self.session_picker_scroll = 0;
            }
            SessionPickerKey::Char(c) => {
                self.session_picker_search.push(c);
                self.session_picker_index = 0;
                self.session_picker_scroll = 0;
            }
        }
        None
    }

    /// Newest-first one-line labels for the backtrack picker.
    pub fn backtrack_labels(&self) -> Vec<String> {
        self.user_block_positions()
            .iter()
            .rev()
            .map(|&i| {
                let text = match &self.blocks[i] {
                    DisplayBlock::User(t) => t.as_str(),
                    _ => "",
                };
                let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let mut label: String = one_line.chars().take(72).collect();
                if one_line.chars().count() > 72 {
                    label.push('…');
                }
                label
            })
            .collect()
    }

    /// Apply one key to the open backtrack picker. `Accept` truncates the
    /// visible transcript at the chosen user message, prefills the composer
    /// with its text, and returns the rewind request for the runtime.
    pub fn apply_backtrack_key(&mut self, key: BacktrackKey) -> Option<BacktrackRewind> {
        let count = self.user_block_positions().len();
        match key {
            BacktrackKey::Cancel => {
                self.close_backtrack();
                None
            }
            BacktrackKey::Up => {
                self.backtrack_index = self.backtrack_index.saturating_sub(1);
                None
            }
            BacktrackKey::Down => {
                if count > 0 {
                    self.backtrack_index = (self.backtrack_index + 1).min(count - 1);
                }
                None
            }
            BacktrackKey::Accept => {
                let positions = self.user_block_positions();
                if positions.is_empty() {
                    self.close_backtrack();
                    return None;
                }
                let pick = self.backtrack_index.min(positions.len() - 1);
                // Picker is newest-first; positions are chronological.
                let block_idx = positions[positions.len() - 1 - pick];
                let text = match &self.blocks[block_idx] {
                    DisplayBlock::User(t) => t.clone(),
                    _ => return None,
                };
                // Second step: what to restore.
                self.close_backtrack();
                self.rewind_pending = Some(RewindPending {
                    user_index_from_end: pick,
                    block_idx,
                    text,
                    index: 0,
                    preview: None,
                });
                None
            }
        }
    }

    /// Apply one key to the rewind scope step. `Accept` returns the request;
    /// restoring the conversation truncates the transcript at the message
    /// and puts its text back in the composer.
    pub fn apply_rewind_scope_key(&mut self, key: BacktrackKey) -> Option<BacktrackRewind> {
        let pending = self.rewind_pending.as_mut()?;
        match key {
            BacktrackKey::Cancel => {
                self.rewind_pending = None;
                None
            }
            BacktrackKey::Up => {
                pending.index = pending.index.saturating_sub(1);
                None
            }
            BacktrackKey::Down => {
                pending.index = (pending.index + 1).min(RewindScope::ALL.len() - 1);
                None
            }
            BacktrackKey::Accept => {
                let pending = self.rewind_pending.take()?;
                let scope = RewindScope::ALL[pending.index.min(RewindScope::ALL.len() - 1)];
                if scope.conversation() {
                    // Truncate the visible transcript at (and including) the
                    // chosen message; force a scrollback purge + re-flush since
                    // flushed lines can't be edited in place.
                    self.blocks.truncate(pending.block_idx);
                    self.flushed_block_count = 0;
                    self.request_clear = true;
                    self.input_buffer = pending.text.clone();
                    self.cursor_char_idx = self.input_buffer.chars().count();
                    self.touch_transcript();
                }
                Some(BacktrackRewind {
                    user_index_from_end: pending.user_index_from_end,
                    text: pending.text,
                    scope,
                })
            }
        }
    }

    /// Apply one key to the open read-only info modal (scroll/close only).
    pub fn apply_info_modal_key(&mut self, key: InfoModalKey) {
        match key {
            InfoModalKey::Close => self.close_info_modal(),
            InfoModalKey::ScrollUp => {
                self.info_modal_scroll = self.info_modal_scroll.saturating_sub(1);
            }
            InfoModalKey::ScrollDown => {
                let max_vis = self.info_modal_view_rows.max(1);
                let max_scroll = self.info_modal_lines.len().saturating_sub(max_vis);
                self.info_modal_scroll = (self.info_modal_scroll + 1).min(max_scroll);
            }
            InfoModalKey::ScrollLeft => {
                self.info_modal_hscroll = self.info_modal_hscroll.saturating_sub(4);
            }
            InfoModalKey::ScrollRight => {
                self.info_modal_hscroll = self.info_modal_hscroll.saturating_add(4);
            }
            InfoModalKey::Home => {
                self.info_modal_scroll = 0;
                self.info_modal_hscroll = 0;
            }
            InfoModalKey::End => {
                let max_vis = self.info_modal_view_rows.max(1);
                self.info_modal_scroll = self.info_modal_lines.len().saturating_sub(max_vis);
                let max_line_chars = self
                    .info_modal_lines
                    .iter()
                    .map(|line| line.chars().count())
                    .max()
                    .unwrap_or(0);
                self.info_modal_hscroll =
                    max_line_chars.saturating_sub(self.info_modal_view_cols.max(1));
            }
        }
    }

    /// Apply one key to the open command palette. On Accept, the selected
    /// command's slash text is loaded into the composer. All effects are on
    /// state, so this is unit-testable without a terminal.
    pub fn apply_command_palette_key(&mut self, key: CommandPaletteKey) {
        match key {
            CommandPaletteKey::Cancel => self.close_command_palette(),
            CommandPaletteKey::Up => {
                if self.palette_index > 0 {
                    self.palette_index -= 1;
                }
            }
            CommandPaletteKey::Down => {
                let filtered =
                    filter_palette_rows(&self.command_palette_query, &self.palette_sources);
                let selectable = palette_selectable_indices(&filtered);
                if !selectable.is_empty() {
                    self.palette_index =
                        (self.palette_index + 1).min(selectable.len().saturating_sub(1));
                }
            }
            CommandPaletteKey::Accept => {
                let filtered =
                    filter_palette_rows(&self.command_palette_query, &self.palette_sources);
                let selectable = palette_selectable_indices(&filtered);
                let pick = self.palette_index.min(selectable.len().saturating_sub(1));
                if let Some(&abs_idx) = selectable.get(pick) {
                    match &filtered[abs_idx] {
                        PaletteRow::Entry { label, .. } => {
                            let cmd = palette_command_for_label(label);
                            // One Enter runs it; a command that needs words
                            // is typed out.
                            if cmd.ends_with(' ') {
                                self.set_input_text(cmd.to_string());
                            } else {
                                self.palette_run = Some(cmd.to_string());
                            }
                        }
                        PaletteRow::Found { insert, .. }
                            if crate::tui::palette::jump_target(insert).is_some() =>
                        {
                            self.transcript_jump = crate::tui::palette::jump_target(insert);
                            self.transcript_overlay_open = true;
                        }
                        PaletteRow::Found { insert, run, .. } => {
                            crate::tui::palette::record_pick(insert);
                            if *run {
                                self.palette_run = Some(insert.trim().to_string());
                            } else {
                                self.set_input_text(insert.clone());
                            }
                        }
                        PaletteRow::Section(_) => {}
                    }
                }
                self.close_command_palette();
            }
            CommandPaletteKey::Backspace => {
                self.command_palette_query.pop();
                self.refresh_palette_text_hits();
                self.clamp_palette_index();
            }
            CommandPaletteKey::Char(c) => {
                self.command_palette_query.push(c);
                self.refresh_palette_text_hits();
                self.clamp_palette_index();
            }
        }
    }

    pub fn open_theme_picker(&mut self, entries: Vec<String>, current_index: usize) {
        self.theme_picker_open = true;
        self.theme_picker_entries = entries;
        self.theme_picker_index = current_index;
        self.theme_picker_original = Some(crate::tui::theme::current().name.to_string());
    }

    pub fn close_theme_picker(&mut self) {
        self.theme_picker_open = false;
        self.theme_picker_index = 0;
    }

    #[allow(dead_code)]
    pub fn open_pins_modal(&mut self) {
        self.pins_modal_open = true;
        self.pins_modal_index = self
            .pins_modal_index
            .min(self.pinned_notes.len().saturating_sub(1));
    }

    pub fn close_pins_modal(&mut self) {
        self.pins_modal_open = false;
        self.pins_modal_index = 0;
    }

    pub fn open_subagent_modal(&mut self) {
        self.subagent_modal_open = true;
        self.subagent_modal_index = self
            .subagent_modal_index
            .min(self.subagents.len().saturating_sub(1));
    }

    pub fn close_subagent_modal(&mut self) {
        self.subagent_modal_open = false;
        self.subagent_modal_index = 0;
    }

    /// Whether `m` is open (whatever else is open too).
    pub fn modal_is_open(&self, m: Modal) -> bool {
        match m {
            Modal::Sudo => self.sudo_prompt.is_some(),
            Modal::Setup => self.setup_picker.is_some(),
            Modal::McpPanel => self.mcp_panel.is_some(),
            Modal::PluginBrowser => self.plugin_browser.is_some(),
            Modal::Approval => self.active_approval.is_some(),
            Modal::AnthropicOauth => self.anthropic_oauth_modal_open,
            Modal::CommandPalette => self.command_palette_open,
            Modal::Info => self.info_modal_open,
            Modal::ModelPicker => self.model_picker_open,
            Modal::Connect => self.connect_modal_open,
            Modal::ProjectPicker => self.project_picker_open,
            Modal::BranchPicker => self.branch_picker_open,
            Modal::Btw => self.btw.is_some() && !self.side_pane_open(),
            Modal::Choice => self.input_buffer.is_empty() && self.active_choice().is_some(),
            Modal::Question => self.question_modal_open,
            Modal::PermissionPicker => self.permission_picker_open,
            Modal::ThemePicker => self.theme_picker_open,
            Modal::AgentPicker => self.agent_picker_open,
            Modal::Backtrack => self.backtrack_open,
            Modal::PlanExit => self.plan_exit_index.is_some(),
            Modal::Rewind => self.rewind_pending.is_some(),
            Modal::SessionPicker => self.session_picker_open,
            Modal::Pins => self.pins_modal_open,
            Modal::SubAgents => self.subagent_modal_open,
            Modal::Find => self.transcript_search_open,
            Modal::HistorySearch => self.composer_history_search_open,
        }
    }

    /// The popup that owns the keyboard and the screen right now: the first
    /// open one in [`Modal`]'s priority order.
    pub fn active_modal(&self) -> Option<Modal> {
        Modal::ALL.into_iter().find(|&m| self.modal_is_open(m))
    }

    /// Lines of the conversation matching the find query (case-insensitive),
    /// in order: the block each is in, which match it is in that block, who
    /// said it, and the line.
    pub fn transcript_matches(&self) -> Vec<FindMatch> {
        let needle = self.transcript_search_query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<FindMatch> = Vec::new();
        let mut push = |block: usize, who: &'static str, text: String| {
            let nth = out.iter().rev().take_while(|m| m.block == block).count();
            out.push(FindMatch {
                block,
                nth,
                who,
                text,
            });
        };
        for (block, b) in self.blocks.iter().enumerate() {
            let (who, text): (&'static str, &str) = match b {
                DisplayBlock::User(t) => ("you", t),
                DisplayBlock::Assistant(t) => ("reply", t),
                DisplayBlock::Thinking(t) => ("thinking", t),
                DisplayBlock::System(t) | DisplayBlock::TurnSummary { text: t, .. } => ("note", t),
                DisplayBlock::ErrorLine(t) => ("error", t),
                DisplayBlock::Notice { text, .. } => ("note", text),
                DisplayBlock::ToolDone {
                    name,
                    input,
                    detail,
                    ..
                } => {
                    for line in std::iter::once(input.as_str()).chain(detail.lines()) {
                        if line.to_lowercase().contains(&needle) {
                            push(block, "tool", format!("{name} · {}", line.trim()));
                        }
                    }
                    continue;
                }
                DisplayBlock::ToolRunning {
                    name,
                    input,
                    output,
                    ..
                } => {
                    for line in std::iter::once(input.as_str()).chain(output.lines()) {
                        if line.to_lowercase().contains(&needle) {
                            push(block, "tool", format!("{name} · {}", line.trim()));
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            let text = crate::tui::team::strip_todo_block(text);
            for line in text.lines() {
                if line.to_lowercase().contains(&needle) {
                    push(block, who, line.trim().to_string());
                }
            }
        }
        out
    }

    /// `Enter` in the find box: close it and open the full transcript at the
    /// selected match, every match highlighted (`n` / `N` step through them).
    /// After resuming a session found by its content: go to the text that
    /// matched (the whole query, else its first word).
    pub fn show_find_after_resume(&mut self) {
        let Some(q) = self.find_after_resume.take() else {
            return;
        };
        let first = q.split_whitespace().next().unwrap_or("").to_string();
        for needle in [q, first] {
            self.transcript_search_query = needle;
            self.transcript_search_index = 0;
            if !self.transcript_matches().is_empty() {
                self.jump_to_transcript_match();
                return;
            }
        }
        self.transcript_search_query.clear();
    }

    pub fn jump_to_transcript_match(&mut self) {
        let matches = self.transcript_matches();
        let pick = self
            .transcript_search_index
            .min(matches.len().saturating_sub(1));
        let Some(m) = matches.get(pick) else {
            return;
        };
        self.transcript_jump = Some(m.block);
        self.transcript_jump_nth = m.nth;
        self.transcript_find = Some(self.transcript_search_query.trim().to_lowercase());
        // The dashboard scrolls its pane to the match (app/frame.rs); inline,
        // finished messages are in the terminal's scrollback, so the full
        // transcript opens at it.
        if self.view_mode != crate::tui::state::ViewMode::Dashboard {
            self.transcript_overlay_open = true;
        }
        // Keep the query and selection: Ctrl+F again resumes where you were.
        self.transcript_search_open = false;
    }

    pub fn open_connect_modal(&mut self) {
        self.connect_modal_open = true;
        self.connect_search.clear();
        self.connect_menu_index = 0;
        self.connect_modal_scroll = 0;
        self.connect_modal_ignore_enter_once = false;
    }

    pub fn close_connect_modal(&mut self) {
        self.connect_modal_open = false;
        self.connect_search.clear();
        self.connect_menu_index = 0;
        self.connect_modal_scroll = 0;
        self.connect_modal_ignore_enter_once = false;
    }

    pub fn open_anthropic_oauth_modal(&mut self, url: String, code_verifier: String) {
        self.anthropic_oauth_modal_open = true;
        self.anthropic_oauth_url = url;
        self.anthropic_oauth_code_verifier = code_verifier;
        self.anthropic_oauth_code_input.clear();
    }

    pub fn close_anthropic_oauth_modal(&mut self) {
        self.anthropic_oauth_modal_open = false;
        self.anthropic_oauth_url.clear();
        self.anthropic_oauth_code_verifier.clear();
        self.anthropic_oauth_code_input.clear();
    }

    pub fn open_info_modal(&mut self, title: impl Into<String>, lines: Vec<String>) {
        self.info_modal_open = true;
        self.info_modal_title = title.into();
        self.info_modal_lines = lines;
        self.info_modal_scroll = 0;
        self.info_modal_hscroll = 0;
        self.info_modal_view_rows = 16;
        self.info_modal_view_cols = 80;
    }

    pub fn close_info_modal(&mut self) {
        self.info_modal_open = false;
        self.info_modal_title.clear();
        self.info_modal_lines.clear();
        self.info_modal_scroll = 0;
        self.info_modal_hscroll = 0;
        self.info_modal_view_rows = 16;
        self.info_modal_view_cols = 80;
    }

    pub fn open_model_picker(&mut self, entries: Vec<ModelPickerEntry>) {
        self.model_picker_open = true;
        self.model_picker_search.clear();
        self.model_picker_index = 0;
        self.model_picker_scroll = 0;
        self.model_picker_entries = entries;
    }

    pub fn close_model_picker(&mut self) {
        self.model_picker_open = false;
        self.model_picker_search.clear();
        self.model_picker_index = 0;
        self.model_picker_scroll = 0;
        self.model_picker_entries.clear();
    }

    pub fn open_permission_picker(&mut self, current_index: usize) {
        self.permission_picker_open = true;
        self.permission_picker_index = current_index;
    }

    pub fn close_permission_picker(&mut self) {
        self.permission_picker_open = false;
        self.permission_picker_index = 0;
    }

    pub fn open_agent_picker(&mut self, current_index: usize) {
        self.agent_picker_open = true;
        self.agent_picker_index = current_index;
    }

    pub fn close_agent_picker(&mut self) {
        self.agent_picker_open = false;
        self.agent_picker_index = 0;
    }

    pub fn open_question_modal(&mut self) {
        self.question_modal_open = true;
        // Start on the recommended option so Enter accepts it.
        let (index, count) = self
            .active_question
            .as_ref()
            .map(|q| {
                (
                    q.options
                        .iter()
                        .position(|o| o.id == q.suggested_answer || o.label == q.suggested_answer)
                        .unwrap_or(0),
                    q.options.len(),
                )
            })
            .unwrap_or((0, 0));
        self.question_modal_index = index;
        self.question_modal_scroll = 0;
        self.question_checked = vec![false; count];
        self.question_custom.clear();
        self.touch_transcript();
    }

    pub fn close_question_modal(&mut self) {
        self.question_modal_open = false;
        self.question_modal_index = 0;
        self.question_modal_scroll = 0;
        self.question_checked.clear();
        self.question_custom.clear();
        self.touch_transcript();
    }

    pub fn open_session_picker(&mut self, entries: Vec<SessionPickerEntry>, current: &str) {
        self.session_picker_open = true;
        self.session_picker_search.clear();
        self.session_picker_index = entries.iter().position(|e| e.id == current).unwrap_or(0);
        // Searching from `Ctrl+F`: start with the query, best match first.
        if let Some(q) = self.session_picker_preset.take() {
            self.session_picker_search = q;
            self.session_picker_index = 0;
        }
        self.session_picker_entries = entries;
        self.session_picker_scroll = 0;
    }

    pub fn close_session_picker(&mut self) {
        self.session_picker_open = false;
        self.session_picker_search.clear();
        self.session_picker_index = 0;
        self.session_picker_entries.clear();
        self.session_picker_scroll = 0;
    }

    pub fn open_project_picker(&mut self) {
        self.project_picker_open = true;
        self.project_picker_index = self
            .connected_projects
            .iter()
            .position(|p| p.active)
            .unwrap_or(0);
    }

    pub fn close_project_picker(&mut self) {
        self.project_picker_open = false;
        self.project_picker_index = 0;
    }

    pub fn apply_project_picker_key(&mut self, key: ProjectPickerKey) -> Option<usize> {
        let n = self.connected_projects.len();
        match key {
            ProjectPickerKey::Cancel => {
                self.close_project_picker();
            }
            ProjectPickerKey::Up => {
                if n > 0 {
                    self.project_picker_index = self.project_picker_index.saturating_sub(1);
                }
            }
            ProjectPickerKey::Down => {
                if n > 0 {
                    self.project_picker_index = (self.project_picker_index + 1).min(n - 1);
                }
            }
            ProjectPickerKey::Accept => {
                self.close_project_picker();
                if n > 0 {
                    return Some(self.project_picker_index.min(n - 1));
                }
            }
            ProjectPickerKey::Add => {}
            ProjectPickerKey::Remove => {
                if n > 0 {
                    let idx = self.project_picker_index.min(n - 1);
                    self.remove_project(idx);
                    self.project_picker_index = self
                        .project_picker_index
                        .min(self.connected_projects.len().saturating_sub(1));
                }
            }
        }
        None
    }

    pub fn open_branch_picker(&mut self, branches: Vec<String>, current: &str) {
        self.branch_picker_branches = branches;
        self.branch_picker_query.clear();
        self.branch_picker_index = self
            .branch_picker_branches
            .iter()
            .position(|b| b == current)
            .unwrap_or(0);
        self.branch_picker_open = true;
    }

    pub fn close_branch_picker(&mut self) {
        self.branch_picker_open = false;
        self.branch_picker_query.clear();
        self.branch_picker_branches.clear();
        self.branch_picker_index = 0;
    }
}
