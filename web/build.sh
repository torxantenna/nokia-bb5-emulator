#!/bin/sh
# Builds web/pkg/bb5.wasm. Then serve the web folder, for example: python3 -m http.server -d web 8000
set -e
cd "$(dirname "$0")/.."
cargo build --profile web -p bb5-web --target wasm32-unknown-unknown
mkdir -p web/pkg
cp target/wasm32-unknown-unknown/web/bb5_web.wasm web/pkg/bb5.wasm
