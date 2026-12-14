#!/usr/bin/env bash
# Build this Ratspeak fork and install it on an iPhone connected by cable,
# signed with your own Apple ID (a free personal team works).
#
# It changes the tracked Xcode project files only for the build and puts
# them back afterwards.
#
#   make ios  (or: bash fork/ios-device.sh)
#
# The app shows the fork's version in Settings > About, e.g. 1.1.1-tema.1
# (fork/version.sh); the bundle's own version stays upstream's.
#
# Optional: TEAM=XXXXXXXXXX (Apple team ID), BUNDLE_ID=..., APP_NAME=..., NO_LAUNCH=1,
# KEEP_MULTICAST=1
# (only with a paid team that Apple approved for the multicast entitlement).
set -euo pipefail

REPO=$(cd "$(dirname "$0")/.." && pwd)
APP_DIR=$REPO/src-tauri
# Apple bundle ids allow letters, digits, - and . only.
BUNDLE_ID=${BUNDLE_ID:-dev.$(id -un | tr -c 'A-Za-z0-9\n' -).ratspeak}
APP_NAME=${APP_NAME:-Tema Ratspeak}
TEAM=${TEAM:-}
RATSPEAK_DISPLAY_VERSION=$(bash "$REPO/fork/version.sh")
export RATSPEAK_DISPLAY_VERSION
# No home-folder paths (and so no user name) in the binaries.
. "$REPO/fork/remap-paths.sh"
fork_remap_paths

if [ -z "$TEAM" ]; then
  TEAM=$({ defaults read com.apple.dt.Xcode IDEProvisioningTeamByIdentifier; defaults read com.apple.dt.Xcode IDEProvisioningTeams; } 2>/dev/null \
    | grep -m1 -o 'teamID = [A-Z0-9]*' | awk '{print $3}' || true)
fi
if [ -z "$TEAM" ]; then
  TEAM=$(security find-certificate -c "Apple Development" -p 2>/dev/null \
    | openssl x509 -noout -subject 2>/dev/null \
    | sed -n 's/.*OU *= *\([A-Z0-9]*\).*/\1/p' | head -1 || true)
fi
if [ -z "$TEAM" ]; then
  echo "No Apple team found. Add your Apple ID in Xcode > Settings > Accounts, then run again (or pass TEAM=XXXXXXXXXX)." >&2
  exit 1
fi

DEVICES_JSON=$(mktemp)
xcrun devicectl list devices --json-output "$DEVICES_JSON" >/dev/null 2>&1 || true
DEVICE_LINE=$(python3 -I - "$DEVICES_JSON" <<'PY'
import json, sys
try:
    devices = json.load(open(sys.argv[1]))["result"]["devices"]
except Exception:
    devices = []
for d in devices:
    hw = d.get("hardwareProperties", {})
    if hw.get("reality") != "simulated" and hw.get("platform") == "iOS":
        print(hw.get("udid", "") + "\t" + d.get("deviceProperties", {}).get("name", ""))
        break
PY
)
rm -f "$DEVICES_JSON"
UDID=${DEVICE_LINE%%$'\t'*}
DEVICE=${DEVICE_LINE#*$'\t'}
if [ -z "$DEVICE" ]; then
  echo "No iPhone found. Connect it by cable, unlock it and tap Trust." >&2
  exit 1
fi
echo "Team: $TEAM  Bundle id: $BUNDLE_ID  Name: $APP_NAME  Version: $RATSPEAK_DISPLAY_VERSION  iPhone: $DEVICE"
if xcrun devicectl device info details --device "$UDID" 2>&1 | grep -q "Developer Mode is turned off"; then
  echo "Turn on Developer Mode on the iPhone: Settings > Privacy & Security > Developer Mode." >&2
  exit 1
fi

# Back up the tracked files the Tauri CLI rewrites, and restore them on exit.
FILES=(
  gen/apple/ratspeak.xcodeproj/project.pbxproj
  gen/apple/ratspeak_iOS/ratspeak_iOS.entitlements
  gen/apple/ratspeak_iOS/Info.plist
  gen/apple/ExportOptions.plist
)
BACKUP=$(mktemp -d)
for f in "${FILES[@]}"; do
  mkdir -p "$BACKUP/$(dirname "$f")"
  cp -p "$APP_DIR/$f" "$BACKUP/$f"
done
restore() {
  for f in "${FILES[@]}"; do cp -p "$BACKUP/$f" "$APP_DIR/$f"; done
  rm -rf "$BACKUP"
}
trap restore EXIT

# A free personal team cannot sign the multicast entitlement.
if [ "${KEEP_MULTICAST:-0}" != 1 ]; then
  cat > "$APP_DIR/gen/apple/ratspeak_iOS/ratspeak_iOS.entitlements" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict/>
</plist>
PLIST
fi

# The name under the icon, so this build is not mistaken for the official app.
PLIST="$APP_DIR/gen/apple/ratspeak_iOS/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleDisplayName $APP_NAME" "$PLIST" 2>/dev/null \
  || /usr/libexec/PlistBuddy -c "Add :CFBundleDisplayName string $APP_NAME" "$PLIST"

cd "$APP_DIR"
touch "$BACKUP/started"

# A free team gets a signing profile only for devices registered with it.
# Building for this exact iPhone lets Xcode register it; the build itself is
# expected to stop at the Rust step, which needs the Tauri CLI around it.
echo "Registering the iPhone with your team..."
xcodebuild -project gen/apple/ratspeak.xcodeproj -scheme ratspeak_iOS \
  -configuration release -destination "id=$UDID" -allowProvisioningUpdates \
  DEVELOPMENT_TEAM="$TEAM" PRODUCT_BUNDLE_IDENTIFIER="$BUNDLE_ID" \
  build >"$BACKUP/register.log" 2>&1 || true
grep -E "error: (Communication|No profiles|.*[Dd]evice)" "$BACKUP/register.log" | head -3 || true

bash ../dashboard/build-css.sh
unset TAURI_CONFIG TAURI_DEV_HOST
# Tauri CLI 2.12.4 builds and signs the app, then its export step fails on a
# temp file it already removed. A cable install needs no export, so install
# the signed app straight from Xcode's build folder.
APPLE_DEVELOPMENT_TEAM="$TEAM" cargo tauri ios run --release "$DEVICE" \
  --config "{\"identifier\":\"$BUNDLE_ID\",\"bundle\":{\"iOS\":{\"developmentTeam\":\"$TEAM\"}}}" \
  -- --locked || true

APP=$(ls -dt "$HOME"/Library/Developer/Xcode/DerivedData/ratspeak-*/Build/Products/release-iphoneos/Ratspeak.app 2>/dev/null | head -1)
if [ -z "$APP" ] || [ ! "$APP/_CodeSignature/CodeResources" -nt "$BACKUP/started" ] || [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Info.plist")" != "$BUNDLE_ID" ]; then
  echo "Build failed; see the output above." >&2
  exit 1
fi
xcrun devicectl device install app --device "$UDID" "$APP"
[ "${NO_LAUNCH:-0}" = 1 ] && exit 0
xcrun devicectl device process launch --device "$UDID" "$BUNDLE_ID" \
  || echo "Installed. On the iPhone trust the developer: Settings > General > VPN & Device Management."
