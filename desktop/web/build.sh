#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
workspace="$PWD"
output="$workspace/../api/rune-web"

# Resolve the checkout pinned by Cargo, even when CARGO_HOME is customized.
metadata=$(cargo metadata --locked --format-version 1 --filter-platform wasm32-unknown-unknown)
rune=$(python3 -c 'import json, pathlib, sys
packages = json.load(sys.stdin)["packages"]
manifest = pathlib.Path(next(p["manifest_path"] for p in packages if p["name"] == "rune"))
print(manifest.parents[2])' <<< "$metadata")

required=$(awk '$0 == "name = \"wasm-bindgen\"" {getline; split($0, v, "\""); print v[2]; exit}' Cargo.lock)
if [[ $(wasm-bindgen --version 2>/dev/null || true) != "wasm-bindgen $required" ]]; then
    printf 'Install the matching CLI: cargo install wasm-bindgen-cli --version %s --locked\n' "$required" >&2
    exit 1
fi

bash "$rune/scripts/web-build.sh" media-desktop --out "$output" --no-html "$@"
gzip -n -c "$output/app_bg.wasm" > "$output/app_bg.wasm.gz"
cp web/index.html web/style.css web/start.js web/manifest.webmanifest web/icon-192.png web/icon-512.png ../web/public/icon.svg "$output/"
