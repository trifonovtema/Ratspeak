#!/usr/bin/env bash
# Build this Ratspeak fork as its own Mac app ("Tema Ratspeak.app",
# dev.tema.ratspeak), separate from the official Ratspeak in /Applications.
#
#   make mac  (or: bash fork/mac-build.sh)
#
# It keeps its data apart from the official app (its own bundle id). Run it:
#   make mac-run                         its own data
#   make mac-run-test                    a second copy on the test profile ../dev-data
#
# Optional: APP_ID=..., APP_NAME=...
set -euo pipefail

REPO=$(cd "$(dirname "$0")/.." && pwd)
APP_DIR=$REPO/src-tauri
# Apple bundle ids allow letters, digits, - and . only.
APP_ID=${APP_ID:-dev.$(id -un | tr -c 'A-Za-z0-9\n' -).ratspeak}
APP_NAME=${APP_NAME:-Tema Ratspeak}

cd "$APP_DIR"
bash ../dashboard/build-css.sh
unset TAURI_CONFIG TAURI_DEV_HOST
CONFIG=$(python3 -I -c 'import json,sys; print(json.dumps({"identifier": sys.argv[1], "productName": sys.argv[2]}))' "$APP_ID" "$APP_NAME")
cargo tauri build --debug --bundles app --config "$CONFIG" -- --locked
echo "App: $APP_DIR/target/debug/bundle/macos/$APP_NAME.app"
