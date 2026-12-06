#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$root/skills/devboard/web/pkg"
cargo build --manifest-path "$root/page/Cargo.toml" --release --target wasm32-unknown-unknown
wasm-bindgen --target web --weak-refs --no-typescript --remove-name-section --remove-producers-section --out-dir "$out" --out-name page \
  "$root/page/target/wasm32-unknown-unknown/release/page.wasm"
sed -i -E '\#^[[:space:]]*//#d' "$out/page.js"
cargo run -q --manifest-path "$root/Cargo.toml" --example page_stamp > "$out/source.sha"
echo "page built: $(du -h "$out/page_bg.wasm" | cut -f1) wasm"
