# This fork of Ratspeak

A fork of [ratspeak/Ratspeak](https://github.com/ratspeak/Ratspeak) that adds
location sharing with a map, setup codes, and the pieces needed to run
Ratspeak over LoRa through Heltec V4 boards. It builds as its own app,
**Tema Ratspeak** (`dev.<your user>.ratspeak`), which installs beside the
official Ratspeak and never touches its data.

Fork-only files: `docs/fork/`, `fork/`, `Makefile`, `AGENTS.md`, `CLAUDE.md`,
`.claude/skills/`. Everything else is upstream plus the commits on the work
branch.

- [Repositories and branches](#repositories-and-branches)
- [What the fork adds and why](#what-the-fork-adds-and-why)
- [How it fits together](#how-it-fits-together)
- [Set up a machine](#set-up-a-machine)
- [Mac](#mac)
- [iPhone](#iphone)
- [Android](#android)
- [Windows and Linux](#windows-and-linux)
- [Over LoRa with Heltec V4 boards](#over-lora-with-heltec-v4-boards)
- [Checks](#checks)
- [Keeping up with upstream](#keeping-up-with-upstream)
- [Troubleshooting](#troubleshooting)

## Repositories and branches

| Remote | Repository | Role |
|---|---|---|
| `origin` | `github.com/trifonovtema/Ratspeak` | this fork |
| `upstream` | `github.com/ratspeak/Ratspeak` | the app |

- `main` mirrors `upstream/main`. Never commit to it.
- `feature/location-telemetry` is `main` plus the fork's commits.

Ratspeak builds against sibling repositories that must sit next to it, at
the commits `release/dependency-set.json` pins. The firmware fork for the
boards (`RNode_Firmware_URNS`, guide in its `ratspeak/README.md`) lives
beside them too; `make deps` does not fetch it:

```bash
git clone git@github.com:trifonovtema/RNode_Firmware_URNS.git ../rnode-urns   # private
```

```
ratspeak/
  Ratspeak/        this repository
  rsReticulum/     \
  rsLXMF/           |  make deps puts them here
  rsLXST/           |
  lrgp-rs/         /
  rnode-urns/      firmware for the Heltec V4 boards
  keys/            Android release key (never in git)
  dist/            release APKs
  dev-data/        a test profile for make mac-run-test
```

## What the fork adds and why

`git log --oneline upstream/main..` lists every commit. By area:

| Area | What users get | Main files |
|---|---|---|
| Location sharing | contacts share their location in LXMF telemetry, the way Sideband sends it, so it works with Sideband too; missed updates are retried and left in the Offline Inbox (a few points for a long-absent contact, not every one) | `crates/ratspeak-runtime/src/location.rs`, `crates/ratspeak-db/src/locations.rs`, `crates/ratspeak-tauri/src/commands/location.rs` |
| Background location | shares keep going with the app in the background: Core Location on Apple, the foreground service on Android | `src-tauri/src/device_location.rs`, `RatspeakService.kt` |
| Map | a Map page with where contacts are, on an offline world map plus detailed tiles and saved areas; a sheet on the phone; turning the Map off ends every share and forgets every pin | `dashboard/static/js/map_view.js`, `crates/ratspeak-tauri/src/commands/map_tiles.rs`, `src-tauri/src/map_tile_scheme.rs` |
| Setup codes | servers, the Offline Inbox and options shared as a QR code, a `ratspeak://setup` link or text, reviewed before they apply | `dashboard/static/js/setup_code.js`, `src-tauri/src/setup_deep_link.rs` |
| Radio defaults | a new LoRa radio starts on the boards' settings: region Europe at 868.825 MHz, the "Heltec V4 boards" preset (125 kHz, SF7, CR7, 14 dBm); upstream: Americas 915 MHz, Medium Fast | `crates/ratspeak-core/src/radio.rs`, `dashboard/static/js/modals.js` |
| Announces | auto-announce every 20 minutes by default (upstream: 1 hour), with 20 minutes in the list | `crates/ratspeak-runtime/src/lib.rs`, `dashboard/static/js/settings.js` |
| Fixes | Save to Photos on iOS (links Photos.framework); a debug build can run beside another profile (`RATSPEAK_ALLOW_SECOND_INSTANCE`); data saved as schema 55 by early fork builds opens again | `src-tauri/`, `crates/ratspeak-db/src/db.rs` |

Shared-location tables are created on every start and carry no schema
version of their own, so the schema number stays upstream's.

## How it fits together

- `crates/ratspeak-db` - SQLite schema and queries.
- `crates/ratspeak-runtime` - the Reticulum/LXMF node, messages, voice,
  announces, location sharing.
- `crates/ratspeak-tauri` - Tauri commands the UI calls.
- `dashboard/` - the UI (plain JS and CSS, no bundler); `index.html`,
  `static/js/*.js`, CSS built by `dashboard/build-css.sh`.
- `src-tauri/` - the app shell; `gen/apple` and `gen/android` hold the
  generated iOS and Android projects.
- `api/snapshots/` - recorded public API of the crates; CI fails when the
  code and the snapshots differ (`make api`).

## Set up a machine

Versions come from `release/dependency-set.json` (`toolchains`).

| Tool | Version | For |
|---|---|---|
| Rust (rustup) | 1.96.0, pinned for this checkout: `rustup override set 1.96.0` | everything |
| Rust targets | `rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-linux-android` | iPhone, `make check`, Android |
| cargo-public-api | 0.52.0 (`cargo install cargo-public-api --version 0.52.0 --locked`) with `rustup toolchain install nightly-2026-08-01` | `make api`, `make check` |
| Tauri CLI | 2.12.4 (`cargo install tauri-cli --version 2.12.4 --locked`) | everything |
| Node.js | 22.22.0 (`brew install node@22`; newer works for the dashboard tests) | CSS build, dashboard tests |
| Xcode | 27.2 with an Apple ID added (Settings, Accounts) | Mac, iPhone |
| Java | 17 (`brew install openjdk@17`; else set `JAVA_HOME`) | Android |
| Android SDK + NDK | `brew install --cask android-commandlinetools`, then `sdkmanager "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;27.0.12077973"` (else set `ANDROID_HOME`) | Android |

```bash
make deps        # clone or move the sibling repositories to the pinned commits
make help
```

`make deps` leaves a sibling repository with local changes where it is and
says so.

## Mac

```bash
make mac         # builds src-tauri/target/debug/bundle/macos/Tema Ratspeak.app
make mac-run     # starts it
```

Its data lives in `~/Library/Application Support/dev.<user>.ratspeak/.ratspeak/`,
apart from the official app (`org.ratspeak.desktop`). To try a second
identity, `make mac-run-test` starts another copy on `../dev-data`.

After a rebuild macOS may ask again for Bluetooth access: allow it, or the
app cannot reach a board.

## iPhone

Connect the iPhone by cable, unlock it, tap Trust, and turn on Developer
Mode (Settings, Privacy & Security). Then:

```bash
make ios
```

It signs with your Apple ID (a free personal team works), registers the
phone, builds, installs and starts the app. The first time, the iPhone
asks you to trust the developer: Settings, General, VPN & Device
Management. If the phone is locked, the install succeeds but the start
does not: open the app yourself.

With a free team the app stops opening after 7 days: run `make ios` again
(data stays).

## Android

```bash
make android            # debug APK: src-tauri/gen/android/app/build/outputs/apk/universal/debug/
make android-install    # and install it with adb (USB debugging on)
make android-release    # signed release APK into ../dist/ to hand out
```

A release APK is signed with `../keys/tema-ratspeak-release.jks` and
`../keys/keystore.properties`. Keep both safe and out of git: an update
signed with another key cannot install over the old app. To make them once:

```bash
mkdir -p ../keys && "$(brew --prefix openjdk@17)/bin/keytool" -genkeypair -v -keystore ../keys/tema-ratspeak-release.jks \
  -alias ratspeak -keyalg RSA -keysize 4096 -validity 10000
```

and `../keys/keystore.properties` (`storeFile` must be an absolute path):

```
storeFile=/absolute/path/to/keys/tema-ratspeak-release.jks
storePassword=...
keyAlias=ratspeak
keyPassword=...
```

## Windows and Linux

Not set up in this fork yet. Upstream's
[building from source](https://docs.ratspeak.org/docs/reference/building-from-source)
guide covers them; the fork's changes are platform-neutral apart from
background location.

## Over LoRa with Heltec V4 boards

Each phone or computer connects by Bluetooth to its own board running the
firmware fork; the boards talk over LoRa and keep relaying when a phone
leaves. Board setup and flashing: the firmware fork's `ratspeak/README.md`.

In Ratspeak add a LoRa radio (RNode) interface, pick the board over
Bluetooth and type the code the board shows. The defaults (region Europe,
preset "Heltec V4 boards") are already the settings every device must share:

| Frequency | Bandwidth | Spreading factor | Coding rate | TX power |
|---|---|---|---|---|
| 868.825 MHz | 125 kHz | 7 | 7 | 14 dBm (25 mW, the limit for 868.7-869.2 MHz) |

About 3.9 kbit/s: text and voice messages get through; live calls (Opus,
16 kbit/s) do not.

## Checks

```bash
make check-quick   # minutes: format, db and runtime unit tests, dashboard tests
make check         # CI's api, test, lint and iOS clippy jobs
```

`make check` leaves out CI's MSRV jobs (Rust 1.90 and 1.85; `make msrv`
runs them after `rustup toolchain install 1.90.0 1.85.0` and `rustup target
add --toolchain 1.85.0 thumbv7em-none-eabihf`, plus `aarch64-apple-ios-sim`
for 1.90), Android clippy and build checks, and the Linux and Windows
tests. GitHub runs none of CI for this fork: the workflows start only on
`main` and `release/*`, and they check out the sibling repositories from the
fork owner's account, which has none. Run `make msrv` before offering a
change upstream.

## Keeping up with upstream

```bash
make sync-upstream                    # report new upstream commits
bash fork/sync-upstream.sh --apply    # fast-forward main, rebase the work branch
make deps && make check
```

`--apply` stops at the first conflict. It compares the work branch with
`upstream/main`, so after `git rebase --abort` it can simply run again.

Older fork builds (the APK of Dec 10 among them) stamped their data schema
55 with the shared-location tables but without any upstream 55. Every fork
build since writes its schema version into the `fork_schema_mark` table, and
`is_fork_locations_version()` in `crates/ratspeak-db/src/db.rs` reads a 55
with location tables and no mark at 55 or above as 54. So when upstream
raises `SCHEMA_VERSION`, that old data still gets upstream's migrations from
54, and data a newer fork build left at 55 is not touched. Nothing to change
at sync time; keep writing the mark in `init_schema()`.

Fixes useful upstream are worth offering there: every one accepted is one
less commit to carry.

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| "Update Ratspeak - Data version N, supported up to M" | the data was opened by a newer build | build the newer code, or restore the data from before |
| The Mac app never connects to its board | Bluetooth access not allowed after a rebuild, or the board is off | allow Bluetooth in System Settings, Privacy & Security; power the board |
| Messages stay "sending" over LoRa | boards on different radio settings, or no board connected | check settings on every device; the firmware guide's Debugging section |
| `make ios`: "No iPhone found" | cable, lock, trust | unlock, Trust, Developer Mode |
| iPhone app does not open after a week | free-team profile expired | `make ios` |
