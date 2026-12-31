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

## 20 hard Python exercises: 17 solved on the first try

dcode-ai 1.3.23 (a development build of it) with Claude Sonnet 5.6, measured
2026-12-31. The exercises are the 20 with the highest difficulty in
[Exercism's Python track](https://github.com/exercism/python), taken in list
order and not picked by hand.

| | |
| --- | --- |
| Solved | **17 of 20** |
| Median time | 26 s (fastest 11 s, slowest 4 min 23 s), three at a time |
| Tries | one each; nobody helped and nothing was run again |

The agent got the instructions and the empty starter file. It did **not** get
the tests, not even after a failure; they ran afterwards, outside its folder.

Not solved: `sgf-parsing` (22 of 23 tests; one error message had extra words),
`paasio` (21 of 25) and `baffling-birthdays` (expected dates, the tests pass
text; the instructions don't say which).

What this doesn't show: how dcode-ai compares with other agents, or how it does
on a big code base. The exercises are small and public, so the model may have
seen them in training. Most of the score is the model's; dcode-ai's part is that
all 20 runs ended normally without a question.

Repeat it (needs git, jq and python3, and uses your signed-in model):

```bash
MODEL=claude-sonnet-5-6 scripts/bench/exercism.sh
```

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
