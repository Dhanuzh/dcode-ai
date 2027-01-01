# Eight improvements seen in other CLIs (v1.3.26)

Asked for on 2027-01-01, from the December release notes of Claude Code, Codex,
Copilot CLI and Crush. Own code, ideas only.

| # | What | How |
|---|------|-----|
| 1 | Smaller start prompt | The built-in prompt loses dcode-ai's own repository rules (they were sent to every project; this repository has them in AGENTS.md) and its repeats; more rarely used tools wait behind `tool_search`; shorter tool descriptions |
| 2 | Hard stop for deleting the home folder or a disk | `common/delete_guard.rs`: the command is checked before it runs (also against allow rules), and a small `rm` first on the agent's PATH checks again at run time, so scripts are covered with their variables filled in |
| 3 | Long commands in a few words | `core/command_summary.rs`, from the command itself: no model call, so it can't be talked into a friendlier text |
| 4 | Cloud metadata addresses | `fetch_url` refuses link-local and metadata addresses: in the URL, after a redirect, and when a name resolves to one |
| 5 | Progress of long MCP calls | `progressToken` with each call; progress shows under the running tool and keeps the call from timing out |
| 6 | Session open twice | Said when a session is resumed that another live process has open |
| 7 | New prompt counted before compaction | `maybe_compact_context(incoming)` |
| 8 | Copilot's folders | `.copilot/skills` (project and home), `.copilot/mcp-config.json` (project, under the folder-trust question) |

Limits of 2: it stops accidents, not a program that deletes files itself
(Python's `shutil.rmtree`, `/bin/rm` by full path in a script).
