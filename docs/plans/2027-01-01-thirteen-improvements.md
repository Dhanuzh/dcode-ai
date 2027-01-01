# Thirteen improvements (2027-01-01)

Goes out after 1.3.26's popup work (same release, if that is not out yet).

| # | What | How |
|---|---|---|
| 1 | `/delete` asks first | A choice prompt (keep is the default); `/delete yes` for scripts |
| 2 | Old model shortcuts | The aliases older versions wrote into `config.toml` are ignored when unchanged |
| 3 | Model and permission mode change at the next step | A shared cell the agent reads before each request, like the steering inbox; the setting is saved after the turn |
| 4 | `/memory`, `/doctor`, `/plugins`, `/rename`, `/export` during a turn | More of `repl/panels.rs` |
| 5 | Faster `/video` | One browser without the frame-rate limit: an 8 s clip went from 21 s to 9 s. Several browsers were tried: a little faster with the limit on, slower with it off (they share one GPU), so not kept |
| 6 | Narration and captions | `render_video` takes `narration: [{at, text}]`: Piper speaks, ffmpeg mixes, the page shows captions. Without `seconds` it only measures the lines |
| 7 | Daily advisory check | A scheduled workflow running cargo-deny |
| 8 | GitHub bot | `dcode-ai github-bot` writes a workflow: a collaborator's `/dcode <task>` comment runs the action; changes come back as a pull request |
| 9 | One setting for one run | `--set key=value` (`-c` is `--continue`); never written to a file |
| 10 | Codex skills | `.agents/skills`, `.codex/skills` in the project and the home folder are read as they are |
| 11 | Private run | `--private`: session files live in a folder removed at exit; no input history, usage log or automatic memory |
| 12 | Launch posts | Drafts brought up to date; the user posts them |
| 13 | README top | One sentence, the GIF, one install command; the rest below |

Limits worth stating: a private run does not change what the model provider
keeps. The bot never runs for strangers, gets no shell, and never sees pull
requests from forks as writable.
