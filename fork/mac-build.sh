#!/usr/bin/env bash
# Build this Ratspeak fork as its own Mac app ("Tema Ratspeak.app",
# dev.tema.ratspeak), separate from the official Ratspeak in /Applications.
#
#   make mac          debug build  (or: bash fork/mac-build.sh)
#   make mac-release  release build, to hand out (or: bash fork/mac-build.sh release)
#
# The app lands in dist/debug/ or dist/release/ of this checkout.
#
# It keeps its data apart from the official app (its own bundle id). Run it:
#   make mac-run                         its own data
#   make mac-run-test                    a second copy on the test profile ../dev-data
#
# The app shows the fork's version, e.g. 1.1.1-tema.1 (fork/version.sh).
#
# Optional: APP_ID=..., APP_NAME=...
set -euo pipefail

case "${1:-debug}" in
  debug) PROFILE=debug; BUILD_FLAGS=(--debug) ;;
  release) PROFILE=release; BUILD_FLAGS=() ;;
  *) echo "usage: $0 [debug|release]" >&2; exit 2 ;;
esac

REPO=$(cd "$(dirname "$0")/.." && pwd)
APP_DIR=$REPO/src-tauri
# Apple bundle ids allow letters, digits, - and . only.
APP_ID=${APP_ID:-dev.$(id -un | tr -c 'A-Za-z0-9\n' -).ratspeak}
APP_NAME=${APP_NAME:-Tema Ratspeak}
RATSPEAK_DISPLAY_VERSION=$(bash "$REPO/fork/version.sh")
export RATSPEAK_DISPLAY_VERSION
# No home-folder paths (and so no user name) in the binaries.
. "$REPO/fork/remap-paths.sh"
fork_remap_paths

cd "$APP_DIR"
bash ../dashboard/build-css.sh
unset TAURI_CONFIG TAURI_DEV_HOST
CONFIG=$(python3 -I -c 'import json,sys; print(json.dumps({"identifier": sys.argv[1], "productName": sys.argv[2]}))' "$APP_ID" "$APP_NAME")
cargo tauri build ${BUILD_FLAGS[@]+"${BUILD_FLAGS[@]}"} --bundles app --config "$CONFIG" -- --locked

# Cargo's build folder may be shared by several checkouts (a target-dir in a
# parent folder's .cargo/config.toml), where the next build elsewhere replaces
# the bundle. Keep this checkout's own copy in dist/<profile>/.
TARGET_DIR=$(cargo metadata --format-version 1 --no-deps --locked |
  python3 -I -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
BUNDLE=$TARGET_DIR/$PROFILE/bundle/macos/$APP_NAME.app
OUT=$REPO/dist/$PROFILE/$APP_NAME.app
mkdir -p "$(dirname "$OUT")"
rm -rf "$OUT"
ditto "$BUNDLE" "$OUT"
echo "App: $OUT  (version $RATSPEAK_DISPLAY_VERSION)"
