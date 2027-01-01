# Current Claude models (v1.3.25)

Problem: the default, the aliases and every saved config still name the 5.5 generation.
`/model` writes the full id into the config, so a new release never reaches existing users.

1. Defaults, aliases, auto routing, web list: Opus 5.6, Sonnet 5.6, Haiku 5.5, Fable 5.2.
2. `[model] generation`: a saved config without it predates 5.6. Its Claude model moves to the
   successor once (Opus 5.5 → 5.6, Sonnet 5.5 → 5.6, Fable 5.1 → 5.2). The TUI says so and records
   it; picking 5.5 afterwards sticks. Only the user's own files, never a project's `.dcode.toml`.
3. `/models` on the Claude Code backend lists the full ids instead of bare aliases.
4. Direct API: 5.6 answers 400 when earlier history changed (compaction does that). Ask the API to
   drop the affected thinking blocks instead (`block_binding`, api.anthropic.com only).
5. Prices: Fable 5.2, and the cheaper cache reads of the newer models.
