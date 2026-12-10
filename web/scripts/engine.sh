#!/usr/bin/env bash
# Builds Trillo's engine for the browser (crates/trillo-web) into
# src/engine/pkg: the WebAssembly file and the JavaScript that loads it.
set -euo pipefail

web=$(cd "$(dirname "$0")/.." && pwd)
root=$(cd "$web/.." && pwd)
cd "$root"

cargo build -p trillo-web --target wasm32-unknown-unknown --profile web

# wasm-bindgen's tool must be the very version of the library in Cargo.lock.
version=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/[^0-9.]/, ""); print; exit }' Cargo.lock)
bindgen=""
for candidate in "${WASM_BINDGEN:-}" "$(command -v wasm-bindgen || true)" \
    "$HOME"/.cache/worker-build/wasm-bindgen-*-"$version"/wasm-bindgen \
    "$root/target/tools/bin/wasm-bindgen"; do
    if [ -n "$candidate" ] && [ -x "$candidate" ] && "$candidate" --version | grep -qF " $version"; then
        bindgen=$candidate
        break
    fi
done
if [ -z "$bindgen" ]; then
    echo "wasm-bindgen $version non trovato: lo installo in target/tools" >&2
    cargo install --quiet --locked wasm-bindgen-cli --version "$version" --root "$root/target/tools"
    bindgen=$root/target/tools/bin/wasm-bindgen
fi

out=$web/src/engine/pkg
mkdir -p "$out"
"$bindgen" --target web --omit-default-module-path --out-dir "$out" \
    "$root/target/wasm32-unknown-unknown/web/trillo_web.wasm"

# Smaller to download, and without names and debug sections.
"$web/node_modules/.bin/wasm-opt" -Os --strip-debug --strip-producers \
    -o "$out/trillo_web_bg.wasm" "$out/trillo_web_bg.wasm"
ls -l "$out/trillo_web_bg.wasm"
