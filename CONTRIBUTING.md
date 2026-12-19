# Contributing to dcode-ai

Thanks for looking. Bug reports, small fixes and docs changes are all welcome.

## Before you start

- For anything bigger than a small fix, open an issue first so we can agree on
  the approach.
- Issues labelled `good first issue` are a good place to start.

## Build and test

Rust 1.91 or newer.

```bash
cargo build                       # debug build
cargo test -p dcode-ai-core       # test the crate you touched
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

The pre-commit hook (cargo-husky) runs fmt, clippy and the tests, so the
first commit takes a while.

The TUI has snapshot tests (insta) in two sets: the library
(`dcode_ai_cli__*`) and the binary (`dcode_ai__*`). When you change how
something renders, review and accept both with `cargo insta review`.

## Where things live

| Crate | What it holds |
| --- | --- |
| `crates/common` | shared types, config, auth stores |
| `crates/core` | the agent loop, providers, tools, MCP, hooks |
| `crates/runtime` | session lifecycle, IPC, sandbox |
| `crates/cli` | the `dcode-ai` binary: TUI, slash commands, subcommands |
| `crates/autoresearch` | autonomous research helpers |

See [docs/architecture.md](docs/architecture.md) for how they fit together.

## Ground rules

- Rust only: no Node, Electron or JavaScript tooling.
- No API-key-scraping, token extraction or reuse of another product's OAuth
  client. New sign-ins must use the provider's published flow.
- Keep each crate focused, and update README, docs and CHANGELOG when users
  will notice the change.

## About AI use

dcode-ai is built with heavy help from coding agents, including itself.
AI-assisted pull requests are fine. Say so in the description, and make sure
you have read, run and understood every line you submit.
