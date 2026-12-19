# Benchmarks

## Measured numbers

dcode-ai 1.3.11, the installed release binary, Linux x86_64 (WSL2),
measured 2026-12-19. Each row says how it was measured, so you can repeat it.

| What | Result | How |
| --- | --- | --- |
| Binary size | **58 MB** (57,605,472 bytes) | `stat -c %s $(command -v dcode-ai)`. Includes on-device Whisper speech, peer-to-peer invites and the embedded JS engine; `--no-default-features` drops the first two. |
| Process start | **5.5 ms** median, 4.4 ms best (20 runs) | `dcode-ai --version` |
| Peak memory at start | **13 MB** | max RSS of the runs above |

Not measured yet: idle memory of a full TUI session, tokens per task against
other agents, and a Terminal-Bench / SWE-bench score.

## Measure it yourself

Use these commands to capture local performance baselines before and after a
change.

## Criterion benches

Token counting and context budgeting:

```bash
cargo bench -p dcode-ai-runtime --bench token_count
```

TUI transcript rendering and event-log replay:

```bash
cargo bench -p dcode-ai-cli --bench tui_perf
```

Criterion writes reports under `target/criterion/`.

## CLI startup and command latency

The hyperfine script measures release-binary startup and common noninteractive
commands:

```bash
scripts/bench/hyperfine_baseline.sh
```

Dry-run the command list without executing:

```bash
scripts/bench/hyperfine_baseline.sh --dry-run
```

Override run count and output directory:

```bash
RUNS=50 WARMUP=5 OUT_DIR=docs/benchmarks scripts/bench/hyperfine_baseline.sh
```
