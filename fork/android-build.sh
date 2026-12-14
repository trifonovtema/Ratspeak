#!/usr/bin/env bash
# Build this Ratspeak fork as its own Android app ("Tema Ratspeak",
# dev.tema.ratspeak), so it installs beside the official Ratspeak.
#
# It changes the tracked Gradle and resource files only for the build and
# puts them back afterwards.
#
#   make android            # debug APK
#   make android-release    # release APK to hand out
#   make android-install    # debug APK, installed with adb
#   (or run fork/android-build.sh with RELEASE=1 / INSTALL=1)
#
# A release APK is signed with ../keys/tema-ratspeak-release.jks (KEYS=...). Keep that file
# and keystore.properties safe: updates must be signed with the same key,
# or people have to delete the app and its data to install a new version.
# The finished release APK is copied to ../dist/ (DIST=...) under a readable name.
# The app (Settings > About) and Android (versionName) show the fork's
# version, e.g. 1.1.1-tema.1 (fork/version.sh); versionCode stays upstream's.
#
# Optional: APP_ID=..., APP_NAME=..., TARGET=aarch64 (or x86_64 for an Intel emulator)
set -euo pipefail

REPO=$(cd "$(dirname "$0")/.." && pwd)
APP_DIR=$REPO/src-tauri
# Each part of an Android id is a letter, then letters, digits or _.
APP_ID=${APP_ID:-dev.$(id -un | tr -c 'A-Za-z0-9_\n' _ | sed 's/^[0-9_]/u&/').ratspeak}
APP_NAME=${APP_NAME:-Tema Ratspeak}
TARGET=${TARGET:-aarch64}
RELEASE=${RELEASE:-0}
KEYS=${KEYS:-$REPO/../keys}
DIST=${DIST:-$REPO/../dist}
RATSPEAK_DISPLAY_VERSION=$(bash "$REPO/fork/version.sh")
export RATSPEAK_DISPLAY_VERSION
# No home-folder paths (and so no user name) in the binaries.
# The three links are the Tauri CLI's own Android flags, which this replaces.
. "$REPO/fork/remap-paths.sh"
fork_remap_paths -Clink-arg=-landroid -Clink-arg=-llog -Clink-arg=-lOpenSLES
if [ "$RELEASE" = 1 ] && [ ! -f "$KEYS/keystore.properties" ]; then
  echo "No release key found in $KEYS (tema-ratspeak-release.jks + keystore.properties)." >&2
  exit 1
fi
if [ "$RELEASE" = 1 ] && ! grep -Eq '^[[:space:]]*storeFile[[:space:]]*[=:][[:space:]]*/' "$KEYS/keystore.properties"; then
  echo "$KEYS/keystore.properties: storeFile must be an absolute path (docs/fork/README.md, Android)." >&2
  exit 1
fi

export ANDROID_HOME=${ANDROID_HOME:-/opt/homebrew/share/android-commandlinetools}
export NDK_HOME=${NDK_HOME:-$ANDROID_HOME/ndk/27.0.12077973}
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home}
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$PATH"

FILES=(
  gen/android/app/build.gradle.kts
  gen/android/app/src/main/res/values/strings.xml
)
BACKUP=$(mktemp -d)
for f in "${FILES[@]}"; do
  mkdir -p "$BACKUP/$(dirname "$f")"
  cp -p "$APP_DIR/$f" "$BACKUP/$f"
done
restore() {
  for f in "${FILES[@]}"; do cp -p "$BACKUP/$f" "$APP_DIR/$f"; done
  rm -f "$APP_DIR/gen/android/keystore.properties"
  rm -rf "$BACKUP"
}
trap restore EXIT

# Only the installed package id changes; the Kotlin namespace stays upstream's.
python3 -I - "$APP_DIR" "$APP_ID" "$APP_NAME" <<'PY'
import sys, re
from xml.sax.saxutils import escape
root, app_id, name = sys.argv[1:4]
p = root + "/gen/android/app/build.gradle.kts"
s = open(p).read()
s, n = re.subn(r'applicationId = "[^"]*"', 'applicationId = "%s"' % app_id, s)
assert n == 1, "applicationId not found"
open(p, "w").write(s)
p = root + "/gen/android/app/src/main/res/values/strings.xml"
s = open(p).read()
for key in ("app_name", "main_activity_title"):
    s, n = re.subn(r'(<string name="%s">)[^<]*(</string>)' % key, r'\g<1>%s\g<2>' % escape(name).replace("\\", "\\\\"), s)
    assert n == 1, key + " not found"
open(p, "w").write(s)
PY

cd "$APP_DIR"
bash ../dashboard/build-css.sh
unset TAURI_CONFIG TAURI_DEV_HOST
if [ "$RELEASE" = 1 ]; then
  # Gradle reads the signing key from here; the file is git-ignored and
  # removed again on exit.
  cp "$KEYS/keystore.properties" gen/android/keystore.properties
  cargo tauri android build --target "$TARGET" --apk -- --locked
  APK=gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk
  mkdir -p "$DIST"
  OUT="$DIST/$(echo "$APP_NAME" | tr ' ' '-')-$RATSPEAK_DISPLAY_VERSION.apk"
  cp "$APK" "$OUT"
  APK=$OUT
else
  cargo tauri android build --debug --target "$TARGET" --apk -- --locked
  APK=$APP_DIR/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
fi
echo "APK: $APK  ($APP_NAME, $APP_ID, version $RATSPEAK_DISPLAY_VERSION)"
if [ "${INSTALL:-0}" = 1 ]; then
  adb install -r "$APK"
  adb shell am start -n "$APP_ID/org.ratspeak.android.MainActivity" >/dev/null
fi
