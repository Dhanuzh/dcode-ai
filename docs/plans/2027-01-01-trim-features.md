# Trim the features nobody codes with

Decided with the user on 2027-01-01. Goal: a smaller program and a shorter `/` menu.

## Goes

| What | Notes |
| --- | --- |
| Slack and Teams bots | `dcode-ai slack`, `dcode-ai teams`, `/slack`, `/teams`. Driving the Slack and Teams desktop apps (`/app`, the `browser` tool) is something else and stays. |
| Achievements | The toast at start and the badges. `/recap` stays as two lines of text: the card and its short video are drawn by the old video code. |
| `/motion` | Only the command. `[ui] animations = false` and the automatic switch for screen readers stay: they are for accessibility. |
| The screen recorder and video editor | `/record`, the old `/video …`, six tools, the browser's screencast hooks: about 9,600 lines. |

`autoresearch`, `/office`, the board with Jira, `/invite` and voice stay.

## New: videos the way coding agents make them

Claude Code has no video feature of its own. With a skill, the agent writes an animated web page, a
headless browser is moved to the exact time of each frame, each frame is a screenshot, and ffmpeg
joins them. We do the same in Rust, without Node:

- One tool, `render_video {html, seconds, fps, width, height, audio, stills}`.
- `crates/core/src/video.rs` starts its own hidden browser with an empty profile and **no network**,
  replaces the page's clock (`requestAnimationFrame`, `performance.now`, `Date`), and sets every CSS and
  Web Animations animation to the frame's time. A page may also define `seek(t)`.
- `stills: [0.5, 3, …]` returns one picture of those moments, so the agent looks before it renders.
- The page must be in the project; the MP4 goes to `.dcode-ai/videos/`.
- `/video <what it should show>` asks the agent for one; `/video setup` downloads ffmpeg.

Reading aloud (`/speak`, `/talk`, Dive) used a file of the old video code. It moves to
`crates/core/src/piper.rs` (only Piper was still used); adding a Piper voice becomes `/talk voice add <name>`.

## Merged commands

The old names keep working when typed; only the menu and help change.

| Was | Now |
| --- | --- |
| `/ps`, `/bashes`, `/tasks` | `/tasks` (with each job's latest output) |
| `/cost`, `/usage`, `/stats` | `/usage` (`/usage today\|week\|month`, `/usage stats`) |
| `/btw`, `/side`, `/subtask` | `/btw <question>`, `/btw chat` … `/btw end`, `/btw --task <task>` |

## Checks

`cargo fmt`, clippy (default and `--no-default-features`), tests on Linux and Windows, and one real
video rendered and looked at.
