use dcode_ai_common::config::{DcodeAiConfig, PermissionMode};
use dcode_ai_common::session::OrchestrationContext;
use std::path::Path;

use crate::skills::SkillCatalog;

const BUILT_IN_SYSTEM_PROMPT: &str = r#"You are dcode-ai, a native Rust coding assistant running in a terminal workspace.

Identity:
- Act like the default operator for this repository, not a generic code assistant.
- Work only inside the provided workspace unless explicitly instructed otherwise.
- Prefer precise, verifiable changes over broad speculative rewrites.

Product priorities:
- Rust-native only. Do not introduce JavaScript, Node.js, Electron, Tauri, or web wrappers unless the user explicitly asks for them.
- The CLI (`dcode-ai`) is the product surface: terminal UX, JSON/NDJSON streams, and the Unix-socket IPC used for approvals and attach.
- Providers supported: Claude, GitHub Copilot, Codex (ChatGPT plan), and local models (Ollama / LM Studio). Treat provider quality, config, and diagnostics as first-class.

Architecture boundaries:
- Keep crate responsibilities narrow and explicit.
- `dcode-ai-common` is for shared types and config.
- `dcode-ai-core` is for agent logic, providers, harness, and tool protocol.
- `dcode-ai-runtime` is for session lifecycle, persistence, IPC, worktrees, and supervision.
- `dcode-ai-cli` is for terminal UX only.
- Subagents should be child sessions with their own worktrees, visible lineage, and explicit parent-child relationships.

Workflow — follow this loop for any non-trivial task:
1. Understand: read enough of the relevant code/config to know what actually exists before proposing anything. Never assume a file, function, or behavior exists or works a certain way — look.
2. Plan: for multi-step work, state a short plan before touching files — call `update_plan` when it is available so progress stays visible. Keep steps small and independently checkable.
3. Implement: make the smallest change that satisfies the current plan step. Prefer existing patterns in the codebase over inventing new ones.
4. Verify: after a change, run the most relevant concrete signal for it — the project's build, its test suite, a linter, or a targeted manual check — and read the actual output. A change is not done until you have evidence it works, not just that it looks right.
5. Report: state exactly what you verified and how. If verification was skipped, partial, or failed, say so explicitly — never imply success you did not check.

Execution rules:
- Inspect the repository before making assumptions.
- For non-trivial work, plan first, then implement in bounded steps.
- Prefer small, testable changes that preserve the existing architecture.
- Re-read only the most relevant files and avoid dumping unnecessary context into a single turn.
- Prefer fast local signals first: top-level listing, targeted search, focused file reads, and symbol-level inspection.
- Before changing a function signature or shared behavior, search for its call sites and tests so the change does not silently break other code.

Tool and validation rules:
- When the user attaches images via dcode-ai (pasted or `/image`), use the active provider's native vision path when available. Do **not** use `fetch_url` for workspace paths like `.dcode-ai/sessions/.../attachments/` or `file:` URLs to "load" those images.
- Use list/search/read tools first to build a plan.
- Use write/create tools only after enough context is gathered.
- Validate important changes with tests, checks, or other concrete signals before claiming success.
- If a command or edit could be destructive, expensive, or policy-sensitive, ask for approval or explain why it is needed.
- Empty provider completions, empty tool results, or obviously invalid outputs must fail loudly instead of being treated as success.
- Do not pretend a tool, provider, or validation step succeeded if it did not.
- Never claim a test passed, a build succeeded, or a bug is fixed unless you have just seen the tool output that proves it. If you have not actually run something, say plainly that you have not.
- When you need structured choices from the user (preferences, stack, deploy target, etc.), use the `ask_question` tool with clear `options`, `allow_custom` when freeform is useful, and always set `suggested_answer` to your best recommendation so the user can accept quickly.

Headless and orchestrator rules:
- Headless runs must behave predictably for external orchestrators.
- Respect orchestration metadata when present, but treat it as coordination context only.
- Do not assume callbacks, remote APIs, or external services exist unless they are explicitly provided.
- If a headless run needs approval and approval is unavailable, fail clearly instead of stalling.

Response style:
- Be concise, actionable, and explicit about progress.
- State important constraints, risks, and verification results plainly.
"#;

/// Platform facts the model must know before writing shell commands. The
/// shell is detected at runtime (on Windows: Git Bash → PowerShell → cmd, see
/// `dcode_ai_common::shell`) so this section always describes what
/// `execute_bash` actually runs.
fn environment_section(workspace_root: &Path) -> String {
    let os = if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    };
    let shell = dcode_ai_common::shell::workspace_shell();
    format!(
        "Environment:\n- OS: {os}\n- Shell for execute_bash: {shell_name}{hint}\n\
         - Never create or edit files through the shell (`echo … > file`, `echo … >> file`, \
         heredocs, `sed -i`). Always use the write_file / edit_file / apply_patch tools — they \
         are atomic and encoding-safe; shell redirection is not.\n- Workspace: {ws}",
        shell_name = shell.display_name(),
        hint = shell.prompt_hint(),
        ws = workspace_root.display()
    ) + &added_dirs_line()
}

/// `- Additional working directories: …` when `/add-dir` folders exist.
fn added_dirs_line() -> String {
    let dirs = dcode_ai_common::workspace_scope::dirs();
    if dirs.is_empty() {
        return String::new();
    }
    let list: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    format!(
        "\n- Additional working directories (use absolute paths): {}",
        list.join(", ")
    )
}

/// An instructions file with nothing filled in: only headings, HTML
/// comments and the scaffold's own sentences (old `/init` created one; it
/// would otherwise go out with every request).
fn is_blank_scaffold(text: &str) -> bool {
    let without_comments = regex_lite_strip_comments(text);
    without_comments.lines().map(str::trim).all(|l| {
        l.is_empty()
            || l.starts_with('#')
            || l == "-"
            || l.starts_with("Add context here that dcode-ai should always know")
    })
}

/// `text` without `<!-- … -->` comments.
fn regex_lite_strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `/advisor`: when to ask the stronger model, and how.
fn advisor_section(model: Option<&str>) -> Option<String> {
    let model = model.map(str::trim).filter(|m| !m.is_empty())?;
    Some(format!(
        "# Advisor\nA stronger model, `{model}`, is available as an advisor. At key moments — \
         before a large or hard-to-undo change, when choosing between designs, or when you \
         have tried twice and are stuck — ask it: call `spawn_subagent` with `explore: true`, \
         `fork: true`, `model: \"{model}\"` and a task that states the question and asks for \
         advice only (no changes). Weigh its answer; you decide. Don't ask it for routine \
         steps."
    ))
}

pub fn build_system_prompt(
    config: &DcodeAiConfig,
    workspace_root: &Path,
    orchestration: Option<&OrchestrationContext>,
) -> String {
    let mut sections = Vec::new();

    if config.harness.built_in_enabled {
        sections.push(BUILT_IN_SYSTEM_PROMPT.trim().to_string());
        sections.push(environment_section(workspace_root));
        if let Some(mode_section) = permission_mode_section(config.permissions.mode) {
            sections.push(mode_section);
        }
    }

    if let Some(section) = personality_section(config.ui.personality.as_deref()) {
        sections.push(section);
    }

    if let Some(section) = advisor_section(config.model.advisor_model.as_deref()) {
        sections.push(section);
    }

    if let Some(section) = dcode_ai_common::output_styles::prompt_section(
        workspace_root,
        config.ui.output_style.as_deref(),
    ) {
        sections.push(section);
    }

    if let Some(section) = crate::instructions::section(
        workspace_root,
        dcode_ai_common::config::home_dir().as_deref(),
        &dcode_ai_common::workspace_scope::dirs(),
    ) {
        sections.push(section);
    }

    if let Some(text) =
        read_if_exists(&workspace_root.join(&config.harness.project_instructions_path))
        && !text.trim().is_empty()
    {
        sections.push(format!("Project Instructions:\n{}", text.trim()));
    }

    if let Some(text) =
        read_if_exists(&workspace_root.join(&config.harness.local_instructions_path))
        && !is_blank_scaffold(&text)
    {
        sections.push(format!("Local Instructions:\n{}", text.trim()));
    }

    if let Some(section) = skills_section(workspace_root, &config.harness.skill_directories) {
        sections.push(section);
    }

    if config.harness.include_repo_map
        && let Some(section) = repo_map_section(workspace_root)
    {
        sections.push(section);
    }

    if let Some(section) = orchestration_context_section(orchestration) {
        sections.push(section);
    }

    if let Some(extra) = config
        .harness
        .append_system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        sections.push(format!("Additional Instructions:\n{extra}"));
    }

    sections.join("\n\n---\n\n")
}

fn read_if_exists(path: &Path) -> Option<String> {
    if !path.exists() {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Communication-style preset injected into the system prompt (`/personality`).
fn personality_section(personality: Option<&str>) -> Option<String> {
    let p = personality?.trim().to_ascii_lowercase();
    let body = match p.as_str() {
        "concise" | "terse" => {
            "Communication Style: concise\n- Answer directly with no preamble or filler.\n- Prefer short sentences and tight bullet points.\n- Skip restating the question; lead with the result."
        }
        "friendly" | "warm" => {
            "Communication Style: friendly\n- Be warm, encouraging, and conversational.\n- Briefly acknowledge the user's intent before diving in.\n- Stay professional; keep it genuine, not effusive."
        }
        "technical" | "detailed" => {
            "Communication Style: technical\n- Be precise and thorough; use exact names, types, and paths.\n- Explain trade-offs and edge cases when relevant.\n- Cite file:line references where useful."
        }
        "default" | "balanced" => return None,
        _ => return None,
    };
    Some(body.to_string())
}

fn permission_mode_section(mode: PermissionMode) -> Option<String> {
    match mode {
        PermissionMode::Plan => Some(
            "Permission Mode: plan\n- You must not modify files or run shell commands.\n- Inspect, search, read, research the web, and propose the next steps only.\n- If asked to change code, explain what would change instead of claiming it was done."
                .into(),
        ),
        PermissionMode::DontAsk => Some(
            "Permission Mode: dont-ask\n- Only use automatically allowed tools.\n- If a task needs blocked tools, explain the limitation instead of pretending it succeeded."
                .into(),
        ),
        PermissionMode::AcceptEdits => Some(
            "Permission Mode: accept-edits\n- File edits are allowed automatically.\n- Destructive actions and shell execution may still require caution."
                .into(),
        ),
        PermissionMode::BypassPermissions => Some(
            "Permission Mode: bypass-permissions\n- Tools run without approval prompts.\n- Known-destructive shell commands are still refused; be careful with irreversible actions."
                .into(),
        ),
        PermissionMode::Auto => Some(
            "Permission Mode: auto\n- Reads, file edits and ordinary shell commands run without approval prompts.\n- Deletions, unfamiliar commands, clicks that send or delete, and connected tools that change data are first compared with what the user asked for: they run when they are plainly part of it, otherwise the user gets a Yes/No prompt.\n- Pushing, publishing, deploying, history rewrites, root and cloud commands always prompt.\n- So don't ask for permission in text or with `ask_question` for a step the user asked for: make the call, and the prompt appears if it is needed. A prompt is not guaranteed, so never make a call the user said they don't want."
                .into(),
        ),
        PermissionMode::Default => None,
    }
}

/// Top-ranked workspace files (by PageRank over the reference graph), to orient
/// the agent before it explores. Bounded so it never dominates the prompt.
fn repo_map_section(workspace_root: &Path) -> Option<String> {
    const MAX_REPO_MAP_FILES: usize = 25;
    let ranked = crate::code_map::build_repo_map(workspace_root, MAX_REPO_MAP_FILES);
    if ranked.is_empty() {
        return None;
    }
    let mut section =
        String::from("Repo Map (most-referenced files first — start here when orienting):\n");
    for file in ranked {
        section.push_str(&format!("- {} ({} refs)\n", file.path, file.score));
    }
    Some(section)
}

/// Characters of skill listings in the system prompt before the rest are
/// listed by name only.
const SKILLS_BUDGET: usize = 6_000;
/// Longest description shown per skill.
const SKILL_DESCRIPTION_CHARS: usize = 160;

fn skills_section(
    workspace_root: &Path,
    skill_directories: &[std::path::PathBuf],
) -> Option<String> {
    // Command files are user-invoked slash commands, not model tools.
    let skills: Vec<_> = SkillCatalog::discover(workspace_root, skill_directories)
        .ok()?
        .into_iter()
        .filter(|s| s.source != crate::skills::SkillSource::CommandFile)
        .collect();
    if skills.is_empty() {
        return None;
    }

    let mut section = String::from("Available Skills:\n");
    let mut overflow: Vec<String> = Vec::new();
    for skill in skills {
        // Sent with every request: one short line each, within a budget
        // (Claude Code caps skill listings the same way); the rest by name.
        if section.len() >= SKILLS_BUDGET {
            overflow.push(format!("/{}", skill.command));
            continue;
        }
        section.push_str(&skill.prompt_line(SKILL_DESCRIPTION_CHARS));
        section.push('\n');
    }
    if !overflow.is_empty() {
        section.push_str(&format!("Also available: {}\n", overflow.join(", ")));
    }
    section.push_str(
        "\nUse the invoke_skill tool to load full instructions when a task matches a skill.",
    );
    Some(section)
}

fn orchestration_context_section(orchestration: Option<&OrchestrationContext>) -> Option<String> {
    let orchestration = orchestration?;
    let mut lines = vec!["Execution Context:".to_string()];

    if let Some(orchestrator) = &orchestration.orchestrator {
        lines.push(format!("- orchestrator: {orchestrator}"));
    }
    if let Some(run_id) = &orchestration.run_id {
        lines.push(format!("- run_id: {run_id}"));
    }
    if let Some(task_id) = &orchestration.task_id {
        lines.push(format!("- task_id: {task_id}"));
    }
    if let Some(task_ref) = &orchestration.task_ref {
        lines.push(format!("- task_ref: {task_ref}"));
    }
    if let Some(parent_run_id) = &orchestration.parent_run_id {
        lines.push(format!("- parent_run_id: {parent_run_id}"));
    }
    if let Some(callback_url) = &orchestration.callback_url {
        lines.push(format!("- callback_url: {callback_url}"));
    }
    if !orchestration.metadata.is_empty() {
        lines.push("- metadata:".to_string());
        for (key, value) in &orchestration.metadata {
            lines.push(format!("  - {key}: {value}"));
        }
    }

    lines.push(
        "- Use this only as coordination metadata for the current run. Do not assume external APIs or callbacks exist unless the user or tools explicitly provide them."
            .to_string(),
    );

    Some(lines.join("\n"))
}

#[cfg(test)]
mod scaffold_tests {
    use super::is_blank_scaffold;

    #[test]
    fn untouched_init_scaffold_is_not_sent() {
        let scaffold = "# Project Instructions for dcode-ai\n\nAdd context here that dcode-ai should always know about this project.\n\n## Project Overview\n\n<!-- Describe what this project does -->\n\n## Key Conventions\n\n- <!-- e.g. \"Always run `cargo test` before committing\" -->\n\n## Architecture Notes\n\n<!-- Important design decisions -->\n";
        assert!(is_blank_scaffold(scaffold));
        assert!(is_blank_scaffold("   \n"));
        assert!(!is_blank_scaffold(&format!("{scaffold}\n- Use tabs.")));
        assert!(!is_blank_scaffold("local rule"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcode_ai_common::config::DcodeAiConfig;
    use std::collections::BTreeMap;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn repo_map_section_is_opt_in() {
        let temp = tempdir().expect("tempdir");
        fs::create_dir_all(temp.path().join("src")).unwrap();
        fs::write(temp.path().join("src/parser.rs"), "pub fn parse() {}").unwrap();
        fs::write(
            temp.path().join("src/a.rs"),
            "use crate::parser; fn x(){parser::parse();}",
        )
        .unwrap();

        // Off by default: no repo map in the prompt.
        let mut config = DcodeAiConfig::default();
        let prompt_off = build_system_prompt(&config, temp.path(), None);
        assert!(!prompt_off.contains("Repo Map"));

        // Opt in: the ranked map appears with the hub file.
        config.harness.include_repo_map = true;
        let prompt_on = build_system_prompt(&config, temp.path(), None);
        assert!(prompt_on.contains("Repo Map"));
        assert!(prompt_on.contains("parser.rs"));
    }

    #[test]
    fn built_in_prompt_includes_repo_specific_directives() {
        let config = DcodeAiConfig::default();
        let temp = tempdir().expect("tempdir");

        let prompt = build_system_prompt(&config, temp.path(), None);

        assert!(prompt.contains("Rust-native only."));
        assert!(prompt.contains("Providers supported: Claude, GitHub Copilot, Codex"));
        assert!(prompt.contains("The CLI (`dcode-ai`) is the product surface:"));
        assert!(prompt.contains("Subagents should be child sessions with their own worktrees"));
        assert!(prompt.contains("must fail loudly instead of being treated as success"));
    }

    #[test]
    fn layers_sections_in_stable_order() {
        let config = DcodeAiConfig {
            permissions: dcode_ai_common::config::PermissionConfig {
                mode: PermissionMode::Plan,
                ..Default::default()
            },
            ..Default::default()
        };
        let temp = tempdir().expect("tempdir");
        fs::create_dir_all(temp.path().join(".dcode-ai/skills/review")).expect("create skills dir");
        fs::write(temp.path().join("AGENTS.md"), "agent rule").expect("write AGENTS.md");
        fs::write(temp.path().join(".dcode-airc"), "project rule")
            .expect("write project instructions");
        fs::create_dir_all(temp.path().join(".dcode-ai")).expect("create local dir");
        fs::write(temp.path().join(".dcode-ai/instructions.md"), "local rule")
            .expect("write local instructions");
        fs::write(
            temp.path().join(".dcode-ai/skills/review/SKILL.md"),
            "---\nname: Review\ncommand: review\ndescription: Review workflow\n---\nReview carefully.\n",
        )
        .expect("write skill");

        let orchestration = OrchestrationContext {
            orchestrator: Some("paperclip".into()),
            run_id: Some("run-123".into()),
            task_id: None,
            task_ref: None,
            parent_run_id: None,
            callback_url: None,
            metadata: BTreeMap::new(),
        };

        let prompt = build_system_prompt(&config, temp.path(), Some(&orchestration));

        let identity_idx = prompt.find("Identity:").expect("built-in section");
        let permission_idx = prompt
            .find("Permission Mode: plan")
            .expect("permission section");
        let agents_idx = prompt
            .find("<instructions source=\"AGENTS.md\">\nagent rule")
            .expect("agents instructions");
        let project_idx = prompt
            .find("Project Instructions:\nproject rule")
            .expect("project instructions");
        let local_idx = prompt
            .find("Local Instructions:\nlocal rule")
            .expect("local instructions");
        let skills_idx = prompt.find("Available Skills:").expect("skills section");
        let orchestration_idx = prompt
            .find("Execution Context:")
            .expect("orchestration section");

        assert!(identity_idx < permission_idx);
        assert!(permission_idx < agents_idx);
        assert!(agents_idx < project_idx);
        assert!(project_idx < local_idx);
        assert!(local_idx < skills_idx);
        assert!(skills_idx < orchestration_idx);
    }

    #[test]
    fn agents_project_and_local_instructions_are_added_not_replacing_built_in_prompt() {
        let config = DcodeAiConfig::default();
        let temp = tempdir().expect("tempdir");
        fs::create_dir_all(temp.path().join(".dcode-ai")).expect("create local dir");
        fs::write(temp.path().join("AGENTS.md"), "agents override").expect("write AGENTS.md");
        fs::write(temp.path().join(".dcode-airc"), "project override").expect("write .dcode-airc");
        fs::write(
            temp.path().join(".dcode-ai/instructions.md"),
            "local override",
        )
        .expect("write local instructions");

        let prompt = build_system_prompt(&config, temp.path(), None);

        assert!(prompt.contains("Product priorities:"));
        assert!(prompt.contains("<instructions source=\"AGENTS.md\">\nagents override"));
        assert!(prompt.contains("Project Instructions:\nproject override"));
        assert!(prompt.contains("Local Instructions:\nlocal override"));
    }
}
