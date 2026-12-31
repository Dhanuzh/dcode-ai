#!/bin/sh
# Write the ACP registry entry (https://github.com/agentclientprotocol/registry)
# for a published release:
#   scripts/acp-registry.sh 1.3.13 [out-dir]
# Produces <out-dir>/dcode-ai/agent.json and icon.svg (default out-dir:
# target/acp-registry). Checksums come from the release's .sha256 assets, so
# the release must already be published. Copy the folder into a fork of the
# registry and open a PR; the registry bumps versions by itself afterwards.
set -e
cd "$(dirname "$0")/.."
version="$1"
out="${2:-target/acp-registry}"
case "$version" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "usage: scripts/acp-registry.sh <x.y.z> [out-dir]" >&2; exit 2 ;;
esac
repo="https://github.com/Dhanuzh/dcode-ai"
base="$repo/releases/download/v$version"

sha() {
  s=$(curl -fsSL "$base/dcode-ai-$1.sha256") || {
    echo "no checksum for $1 in v$version (is the release published?)" >&2
    exit 1
  }
  echo "$s" | awk '{print $1}'
}

entry() { # platform target ext cmd
  printf '      "%s": {\n        "archive": "%s/dcode-ai-%s.%s",\n        "sha256": "%s",\n        "cmd": "%s",\n        "args": ["acp"]\n      }' \
    "$1" "$base" "$2" "$3" "$(sha "$2.$3")" "$4"
}

mkdir -p "$out/dcode-ai"
{
  cat <<EOF
{
  "id": "dcode-ai",
  "name": "dcode-ai",
  "version": "$version",
  "description": "Open-source Rust coding agent: run agents in parallel and keep the best diff, rewind any change, sandboxed shell. Sign in with Claude, GitHub Copilot, ChatGPT, OpenRouter, or use a local model.",
  "repository": "$repo",
  "website": "https://dcode-ai.pages.dev",
  "authors": ["Dhanuzh"],
  "license": "MIT",
  "license_url": "$repo/blob/main/LICENSE",
  "distribution": {
    "binary": {
EOF
  entry darwin-aarch64 aarch64-apple-darwin tar.gz ./dcode-ai; echo ,
  entry darwin-x86_64 x86_64-apple-darwin tar.gz ./dcode-ai; echo ,
  entry linux-aarch64 aarch64-unknown-linux-gnu tar.gz ./dcode-ai; echo ,
  entry linux-x86_64 x86_64-unknown-linux-gnu tar.gz ./dcode-ai; echo ,
  entry windows-x86_64 x86_64-pc-windows-msvc zip dcode-ai.exe; echo
  cat <<EOF
    }
  }
}
EOF
} > "$out/dcode-ai/agent.json"
cp docs/assets/acp-icon.svg "$out/dcode-ai/icon.svg"
python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$out/dcode-ai/agent.json"
echo "wrote $out/dcode-ai/agent.json and icon.svg"
