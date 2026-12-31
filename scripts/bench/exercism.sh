#!/usr/bin/env bash
# The 20 hardest Python exercises of Exercism, one try each.
#
# The agent gets the instructions and the empty starter file, not the tests.
# The tests run afterwards, outside the agent's folder. Needs git, jq and
# python3, and uses your signed-in model: about 20 short tasks.
#
#   MODEL=claude-sonnet-5-6 JOBS=3 scripts/bench/exercism.sh [exercise…]
set -euo pipefail

BIN=${BIN:-dcode-ai}
MODEL=${MODEL:-claude-sonnet-5-6}
JOBS=${JOBS:-3}
LIMIT=${LIMIT:-600}
OUT=${OUT:-$(mktemp -d)}
# The exercises as they were when the published score was measured.
COMMIT=${COMMIT:-333c3c770f54b009f49701d587ecef52b31f29b6}

mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
if [ ! -d "$OUT/exercism" ]; then
  git init -q "$OUT/exercism"
  git -C "$OUT/exercism" fetch -q --depth 1 https://github.com/exercism/python "$COMMIT"
  git -C "$OUT/exercism" checkout -q FETCH_HEAD
fi

one() {
  local e=$1 src=$OUT/exercism/exercises/practice/$1 work=$OUT/work/$1
  local file start secs ran=yes result=FAIL
  file=$(jq -r '.files.solution[0]' "$src/.meta/config.json")
  rm -rf "$work"
  mkdir -p "$work"
  cp "$src/$file" "$work/"
  cat "$src"/.docs/introduction.md "$src"/.docs/instructions.md \
    "$src"/.docs/instructions.append.md 2>/dev/null >"$work/INSTRUCTIONS.md" || true
  git -C "$work" init -q
  start=$SECONDS
  (cd "$work" && timeout "$LIMIT" "$BIN" run --permission-mode auto --model "$MODEL" --json \
    --prompt "Read INSTRUCTIONS.md and write the solution in $file. Keep the names and signatures that are there. Work only in this folder and don't look the exercise up online." \
    </dev/null >"$OUT/$e.json" 2>"$OUT/$e.err") || ran=no
  secs=$((SECONDS - start))
  mkdir -p "$OUT/check/$e"
  # The tests and their helpers, then the agent's solution over the starter.
  cp "$src"/*.py "$OUT/check/$e/"
  cp "$work/$file" "$OUT/check/$e/"
  if (cd "$OUT/check/$e" && timeout 60 python3 -m unittest ./*_test.py >"$OUT/$e.test" 2>&1); then
    result=PASS
  fi
  printf '%s\t%s\t%ss\tended normally: %s\n' "$result" "$e" "$secs" "$ran" | tee -a "$OUT/results.tsv"
}
export -f one
export BIN MODEL LIMIT OUT

if [ $# -eq 0 ]; then
  # Highest difficulty first, then the order of Exercism's own list.
  mapfile -t names < <(jq -r '[.exercises.practice[] | select(.status != "deprecated")]
    | sort_by(-.difficulty) | .[:20][].slug' "$OUT/exercism/config.json")
  set -- "${names[@]}"
fi
: >"$OUT/results.tsv"
printf '%s\n' "$@" | xargs -P "$JOBS" -I{} bash -c 'one "$1"' _ {}
echo "$(grep -c ^PASS "$OUT/results.tsv" || true) of $# passed · $MODEL · $("$BIN" --version) · details in $OUT"
