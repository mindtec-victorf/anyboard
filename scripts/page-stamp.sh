#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
for f in page/Cargo.toml page/Cargo.lock page/agent-icons.json $(find page/src -name '*.rs' | LC_ALL=C sort); do
  printf '%s\n' "$f"
  tr -d '\r' < "$f"
done | sha256sum | cut -d' ' -f1
