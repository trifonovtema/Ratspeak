#!/usr/bin/env bash
# Print this fork's app version: upstream's version (VERSION) plus ours
# (fork/VERSION), e.g. 1.1.1-tema.1.
#
#   bash fork/version.sh
#
# The fork's build scripts export it as RATSPEAK_DISPLAY_VERSION, which the
# app shows in Settings > About (app_display_version() in
# crates/ratspeak-tauri/src/commands/system.rs) and Android uses as its
# versionName. Cargo, Tauri and VERSION keep upstream's number, so syncing
# with upstream never conflicts on it. Raise N in fork/VERSION for each
# release of ours (docs/fork/README.md, Version).
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
BASE=$(tr -d '[:space:]' < "$REPO/VERSION")
SUFFIX=$(tr -d '[:space:]' < "$REPO/fork/VERSION")
if ! [[ "$BASE" =~ ^[0-9]+\.[0-9]+\.[0-9]+ ]]; then
  echo "VERSION is '$BASE', expected an upstream version like 1.1.1" >&2
  exit 1
fi
if ! [[ "$SUFFIX" =~ ^tema\.[1-9][0-9]*$ ]]; then
  echo "fork/VERSION is '$SUFFIX', expected tema.N" >&2
  exit 1
fi
echo "$BASE-$SUFFIX"
