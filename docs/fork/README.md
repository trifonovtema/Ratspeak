# This fork of Ratspeak

A fork of [ratspeak/Ratspeak](https://github.com/ratspeak/Ratspeak) that adds
location sharing with a map, an emergency SOS, setup codes, Russian, and the pieces needed to run
Ratspeak over LoRa through Heltec V4 boards. It builds as its own app,
**Tema Ratspeak** (`dev.<your user>.ratspeak`), which installs beside the
official Ratspeak and never touches its data.

Fork-only files: `docs/fork/`, `fork/`, `Makefile`, `AGENTS.md`, `CLAUDE.md`,
`.claude/skills/`. Everything else is upstream plus the commits on the work
branch.

- [Repositories and branches](#repositories-and-branches)
- [What the fork adds and why](#what-the-fork-adds-and-why)
- [How it fits together](#how-it-fits-together)
- [Version](#version)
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
the commits `release/dependency-set.json` pins. rsLXMF and lrgp-rs are
upstream's. rsReticulum is our fork, so a radio can report its board's
firmware (see [Board firmware version](#board-firmware-version)):

| rsReticulum remote | Repository | Role |
|---|---|---|
| `origin` | `github.com/ratspeak/rsReticulum` | upstream |
| `fork` | `github.com/trifonovtema/rsReticulum` | ours: branch `ratspeak-fork` = the commit upstream Ratspeak pinned plus our commits |

`release/dependency-set.json` names the fork as rsReticulum's repository and
pins a `ratspeak-fork` commit, so `make deps` fetches it from there. Its
`integrationTag` stays upstream's `ratspeak-v1.1.1`: upstream's
`qualify-release` and `verify-integration-tags` workflows, which check that
tag, are not run for the fork.

rsLXST is our fork the same way (`fork` = `github.com/trifonovtema/rsLXST`,
branch `ratspeak-fork` on upstream's pinned `19ac89e`), for calls over slow
radios: a caller starts its audio as soon as the callee's CONNECTING
arrives, instead of waiting for the callee's ESTABLISHED, which LoRa
delays or loses (the caller then sent and heard nothing, while Wi-Fi
worked); a hang-up repeats its LINKCLOSE at +1 s and +2.5 s, so the peer
hears it over a lossy radio, on a direct link and through relays alike
(each copy is encrypted afresh, so a relay that forwarded one does not drop
the next as a duplicate); a call ended from the other side says
whether the peer hung up or the Link was lost; and Codec2 1200, 1300, 1400
and 2400 encode and decode, a call plays every Codec2 mode it receives, and
a Codec2 call can send another mode or longer packets
(`SetCodec2Transmit`, for [Settings › Voice](#settings--voice)), and a
push-to-talk release still sends the speech queued before it, with a
shorter last packet; and a call's Link tells the path it learned (MTU and
round trip, `call_link_paths`) and a call can carry one signal of ours
(`SendSignal`), so a normal call stays off a radio
([Voice over LoRa](#voice-over-lora)). Its pin is rsLXST's
`repository` and `commit` in `release/dependency-set.json` and
`RATSPEAK_RSLXST_REF` in both workflows; it is kept up with upstream like
rsReticulum's (see [Keeping up with upstream](#keeping-up-with-upstream)).
Its API only adds to upstream's, so a checkout pinned to upstream's rsLXST
(the main checkout) still builds against `../rsLXST` on `ratspeak-fork`.
New variants of exhaustive enums (`lxst_codec2::Mode`,
`TelephonyControl`) are additive for constructors, not for exhaustive
matches: code matching them in full needs the new arms.

A clone `make deps` makes has the fork as `origin` and no branch checked
out. To work on it, set the remotes up as in the table and create the
branch:

```bash
cd ../rsReticulum
git remote rename origin fork
git remote add origin https://github.com/ratspeak/rsReticulum.git
git fetch fork && git fetch origin
git switch -c ratspeak-fork fork/ratspeak-fork
```

The main checkout (`../Ratspeak`, `feature/location-telemetry`) builds
against the same `../rsReticulum`. Until `feature/sos` is merged there, do
not run `make deps` in it: it moves `../rsReticulum` back to upstream's
`f6d0d69`, and app builds there and here silently lose the board firmware
line (this checkout's runtime tests stop compiling). If it happened, run
`make deps` here or `git -C ../rsReticulum switch ratspeak-fork`. The same
goes for `../rsLXST` (upstream's `19ac89e`) until `feature/voice` is merged
there: builds silently lose the radio call fixes;
`git -C ../rsLXST switch ratspeak-fork` brings them back.

The firmware fork for the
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
| SOS | a red SOS button (Home on a desktop, the middle tab on a phone), held 2 s then a 5 s countdown, alerts the emergency contacts chosen in Settings and shares an exact location with them every 5 minutes until "I'm safe", with the Map off too and after a restart; a saved contact's SOS (its marker; a plain text "SOS" stays a message) fills the screen, sounds an alarm and pulses red on the Map; see [SOS](#sos) | `crates/ratspeak-runtime/src/sos.rs`, `crates/ratspeak-tauri/src/commands/sos.rs`, `dashboard/static/js/sos.js` |
| Setup codes | servers, the Offline Inbox and options shared as a QR code, a `ratspeak://setup` link or text, reviewed before they apply | `dashboard/static/js/setup_code.js`, `src-tauri/src/setup_deep_link.rs` |
| Radio defaults | a new LoRa radio starts on the boards' settings: region Europe at 868.825 MHz, the "Heltec V4 boards" preset (125 kHz, SF7, CR7, 14 dBm); upstream: Americas 915 MHz, Medium Fast | `crates/ratspeak-core/src/radio.rs`, `dashboard/static/js/modals.js` |
| Bridging radio and internet | a new LoRa radio uses the Gateway interface mode (upstream: Roaming), and radios left in Roaming move to Gateway once on update; Relay for other devices is Automatic when never chosen (upstream: Off), and Automatic now also relays when a radio is connected (upstream: never), so a device with a board and Wi-Fi or a wired connection links the radio side to the internet; announces it relays onto the radio are capped at 2% of the radio's bitrate (Roaming sends them uncapped), and paths learned over the radio last 7 days instead of Roaming's 6 hours, until a failed delivery marks one unresponsive and the next announce replaces it; see [Over LoRa with Heltec V4 boards](#over-lora-with-heltec-v4-boards) | `crates/ratspeak-runtime/src/rns_config.rs`, `crates/ratspeak-runtime/src/lib.rs`, `crates/ratspeak-tauri/src/commands/interfaces.rs`, `dashboard/static/js/modals.js` |
| Incoming size | messages and attachments up to 128 MB arrive by default: Settings › General › Limit incoming messages to 1 MB is off unless turned on (upstream: on) | `crates/ratspeak-runtime/src/state.rs`, `crates/ratspeak-tauri/src/commands/interfaces.rs`, `dashboard/index.html` |
| Announces | auto-announce every 20 minutes by default (upstream: 1 hour), with 20 minutes in the list | `crates/ratspeak-runtime/src/lib.rs`, `dashboard/static/js/settings.js` |
| Board firmware | a LoRa radio's detail names the firmware of the board it talks to: `1.86-tema.1` for ours, `1.86` for others; needs our rsReticulum fork; see [Board firmware version](#board-firmware-version) | `crates/ratspeak-runtime/src/state.rs`, `dashboard/static/js/network_view.js`, `../rsReticulum` branch `ratspeak-fork` |
| Radio battery | a connected radio's battery (its CMD_STAT_BAT report, on its row in Network and beside its name in the radio's details) counts as low, red with an empty battery, below 30% (upstream: at 20% and below), so a node in the field gets charged in time | `dashboard/static/js/network_view.js` |
| Version | the app calls itself `1.1.1-tema.1` (upstream's version plus ours) in Settings > About, and Android shows it too; see [Version](#version) | `fork/VERSION`, `fork/version.sh` |
| About and support | Settings > About checks the fork's site for updates, never upstream's GitHub, and links to the fork's site and source, then the original project; Support and safety is the fork's own page, the other policies say above upstream's text that this is an unofficial build; support mail and channel reports go to the fork's maintainer; see [About and support](#about-and-support) | `dashboard/static/js/fork_config.js` |
| Voice over LoRa | a Radio call beside every Call: Codec2 700C push-to-talk that fits a LoRa channel, with "Peer is talking", a 10 s countdown, Space to talk and a diagnostics line; a call ended from the other side says "Peer hung up" or "Connection lost" (needs our rsLXST fork, which also fixes a radio caller that sent and heard nothing); Codec2 calls buffer a second of speech or more; Settings › Voice picks the codec of voice messages (Opus by default, Auto, or Codec2 700C to 3200, also from a long press on the microphone), of Calls (Opus, Codec2 3200 or 1600) and of Radio calls (Codec2 700C, 1200 or 1300, 400 ms to 1.2 s a packet); a Call to someone reached over a LoRa radio offers a Radio call instead, and one that arrives over a radio is declined (needs our rsLXST fork); see [Voice over LoRa](#voice-over-lora) and [Settings › Voice](#settings--voice) | `crates/ratspeak-runtime/src/voice/lora.rs` (and `lora/`), `crates/ratspeak-runtime/src/voice/guard.rs`, `crates/ratspeak-runtime/src/voice/settings.rs`, `crates/ratspeak-runtime/src/voice_memo/compact.rs`, `crates/ratspeak-tauri/src/commands/voice_radio.rs`, `dashboard/static/js/voice_radio.js`, `dashboard/static/js/voice_memo_format.js`, `dashboard/static/js/voice_settings.js` |
| Speaker or earpiece | on a phone, a button during a Call, a Radio call and a playing voice message puts the sound on the loud speaker or the earpiece; a Call starts at the ear, a Radio call and a voice message out loud, or as last chosen for each; headphones and Bluetooth take the sound, and the button can still force the speaker; calls and voice messages play louder, levelled and limited ([Loudness](#loudness)); answering or starting a call opens its chat ([A call runs in its chat](#a-call-runs-in-its-chat)); see [Speaker or earpiece](#speaker-or-earpiece) | `crates/ratspeak-runtime/src/voice/route.rs`, `crates/ratspeak-runtime/src/platform_ios.rs`, `RatspeakAudioRoute.kt`, `dashboard/static/js/voice_route.js` |
| Ringing on the iPhone | an incoming Call or Radio call rings like a phone call, with vibration, on the loud speaker and with the silent switch on, open or in the background while iOS keeps the app running (see Keeping running on the iPhone), until it is answered, declined or ends; in the background a notification "Incoming call from …" goes with it and goes away with the call; a message outside the open chat sounds and vibrates with the app open, and its notification has a sound; see [Ringing and alerts on the iPhone](#ringing-and-alerts-on-the-iphone) | `crates/ratspeak-runtime/src/alert_sound.rs`, `crates/ratspeak-runtime/src/platform_ios/alert.rs`, `crates/ratspeak-runtime/src/voice/ring.rs`, `dashboard/static/js/voice_ringtones.js` |
| Keeping running on the iPhone | the app keeps running off the screen, so calls ring and messages alert with it closed: it loops silence while in the background, mixed with other apps' sound; Settings › Notifications › Keep running in the background, on by default; see [Keeping the iPhone app running in the background](#keeping-the-iphone-app-running-in-the-background) | `crates/ratspeak-runtime/src/keep_running.rs`, `crates/ratspeak-runtime/src/platform_ios/keep_running.rs`, `dashboard/static/js/keep_running.js` |
| Russian | Settings › Appearance › Language: System, English or Русский; the page, notifications, the tray, Android's notification channels and background notification, and the iPhone's and Mac's permission prompts; upstream's English stays in the code and is translated as it is shown, so syncs bring no conflicts; see [Russian](#russian) | `dashboard/static/js/fork_i18n.js`, `fork/i18n/`, `crates/ratspeak-tauri/src/fork_i18n.rs`, `RatspeakLanguage.kt`, `ru.lproj/InfoPlist.strings` |
| Fixes | Save to Photos on iOS (links Photos.framework); a debug build can run beside another profile (`RATSPEAK_ALLOW_SECOND_INSTANCE`); data saved as schema 55 by early fork builds opens again | `src-tauri/`, `crates/ratspeak-db/src/db.rs` |

Shared-location tables are created on every start and carry no schema
version of their own, so the schema number stays upstream's. SOS state
lives in the `settings` table, so it needs no schema change either.

### SOS

On the wire an SOS is an ordinary LXMF message, so Sideband, MeshChat and
the boards show its text and point:

- The alarm: text `SOS <local time>`, `FIELD_TELEMETRY` (0x02) with the
  location as location sharing sends it (when the device knows one), and
  the marker: `FIELD_CUSTOM_TYPE` (0xFB) = `ratspeak.sos`,
  `FIELD_CUSTOM_DATA` (0xFC) = a msgpack map
  `{"state": "active", "started_at": <unix seconds>}`.
- Every 5 minutes, moved or not: an exact location-sharing update (empty
  text, telemetry) carrying the same marker. It goes through location
  sharing's retries and Offline Inbox.
- The end: text `SOS cancelled, I'm OK` with the marker, state `cancelled`.

A Ratspeak receiver raises the alarm only from the marker, and only from a
verified message of a saved, unblocked contact, so a stranger can neither
start a false alarm nor leave a cancel behind. A plain text "SOS" (a
board's preset, Sideband) arrives as a message, never as an alarm. The
alarm clears on the cancelled marker, or after 72 hours without an SOS
update. Sender times (start, send, fix) more than 10 minutes ahead of the
receiver's clock are pulled back for showing; one SOS is told from the next
by the sender's own `started_at`, so a fast clock raises no new alarm with
each update.

"I'm safe" needs messaging running: without it the SOS stays on and the
app says why, so the cancel is never lost. An alarm that reached no one is
said so; each update carries the marker, so the first update that goes out
raises the alarm anyway.

Settings keys: `sos_contacts.<identity>` (emergency contacts),
`sos_active` (our SOS, with the shares it took over, given back when it
ends) and `sos_alerts.<identity>` (contacts' alarms).

### About and support

The fork's addresses live in `dashboard/static/js/fork_config.js`
(`RS.fork`): the site `rns.trifonovtema.ru`, the source
`github.com/trifonovtema/Ratspeak`, and the contact `info@trifonovtema.ru`.
Upstream files call it at lines marked "This fork": `settings.js` (the
update check and its dialog), `legal_documents.js`, `channels.js` (the
report flow) and the module's `<script>` line in `index.html`. The About
links and the update row are changed by the module itself, so the one long
line of settings markup in `index.html` stays upstream's. The contact is
also in `src-tauri/src/lib.rs` (`FORK_SUPPORT_EMAIL`) and
`MainActivity.kt`, which open the support mail;
`scripts/dashboard/test_fork_config.js` keeps the three equal.

- **Check for updates** reads `https://rns.trifonovtema.ru/firmware/latest.json`
  (`{"manifest": "<release>/manifest.json"}`), then that manifest, and offers
  the highest `forkVersion` of its `apps` entry for this platform (`android`,
  `macos`) when it is newer than the running version. Download opens
  `https://rns.trifonovtema.ru/downloads`. iPhone, iPad, Windows and Linux
  have no build on the site: the row says updates come from the developer
  and checks nothing. The site must send `Access-Control-Allow-Origin: *`
  for `/firmware/*.json` (the webview's origin is `tauri://localhost` on
  macOS and iOS, `http://tauri.localhost` on Android), and the app's CSP
  (`src-tauri/tauri.conf.json`, `connect-src`) allows the site. Upstream's
  GitHub check stays in `settings.js`, unreached, so syncs merge cleanly.
- **Policies**: Licenses are upstream's, unchanged (the Reticulum License
  requires them). Privacy policy, Terms of use and Community guidelines keep
  upstream's text under a note: an unofficial build by an independent
  maintainer, not made or endorsed by Ratspeak LLC, with the fork's contact;
  their email buttons say "Email the maintainer". Support and safety is the
  fork's own short page.
- **Contacts**: support mail and channel reports go to
  `info@trifonovtema.ru`. Upstream's public hubs (`1/2/3.ratspeak.org`) stay
  in the server list.

### Russian

Upstream writes its words in English, inline, and has no translations. The
fork leaves them as they are and translates as the app shows them:

- **The page**: `dashboard/static/js/fork_i18n.js`, loaded first in
  `index.html`, watches the page and swaps every English text and text
  attribute (`title`, `aria-label`, `placeholder`, `alt`) it knows for its
  Russian, from `fork_i18n_ru.js`, which `fork/i18n/i18n.py build` makes from
  `fork/i18n/ru/*.json`. The engine loads that catalog itself, only for
  Russian, before the first paint; in English it neither loads the catalog
  nor watches the page. The key is the English as shown; text built from
  parts matches a template (`Purged {0} unverified {1}.`, with Russian
  plurals); text the app joins from separate sentences or `·` parts is
  translated part by part, and only when every part is known. Errors from
  Rust reach the page as toasts and are translated the same way. What people
  wrote is never translated: messages, channel text, quotes, a chat row's
  preview (only its "You:" is ours), names in `<bdi>`, thread labels, file
  names, call peers, hub, channel and identity names (`SKIP` in
  `fork_i18n.js` lists them), anything `translate="no"`. A template with
  fewer than 8 letters of its own (`{0} at {1}`, `Call {0}`) fills only with
  numbers or text already translated, so "meet at noon" stays as written; a
  name captured by a template is never translated. Unknown words stay
  English. Dates and times follow the language too: in Russian
  `RS.kit.time`, `formatConvTime`, `formatLastHeard`, `RS.relativeTimeFrom`
  and `Date`'s `toLocale*String` give Russian dates and a 24-hour clock
  (`в четверг в 12:49`, `8 дек.`, `23:39`); English keeps upstream's. Room for
  the longer words: `dashboard/static/css/11-i18n.css`.
  `fork/i18n/README.md` has the key format, the style and the glossary.
- **The choice**: Settings › Appearance › Language: System (the device's
  language: Russian if it comes first among Russian and English), English or
  Русский, kept in the page's `localStorage` (`ratspeak.fork.language`), so
  the first paint is already in the language. The page tells Rust
  (`set_ui_language`, setting `fork_ui_language`) and Android
  (`RatspeakAndroid.setUiLanguage`).
- **Notifications and the tray**: `crates/ratspeak-tauri/src/fork_i18n.rs`
  translates every notification in `TauriNotifier::notify`, on all
  platforms, by its kind (`Message from …`, `Incoming call from …`, `SOS
  from …`, channels, games), leaving names and previews as written, and the
  Windows and Linux tray menu. Its tests fail when ratspeak-runtime or
  ratspeak-core rewords one of the strings it matches.
- **Android**: `RatspeakLanguage.kt` renames the notification channels and
  translates the background notification (redrawn when the language changes)
  and share errors.
- **iPhone and Mac**: the permission prompts come from
  `src-tauri/gen/apple/ratspeak_iOS/ru.lproj/InfoPlist.strings` (in the
  Xcode project; the Mac bundle copies it through `tauri.macos.conf.json`).
  They follow the device's language, not the app's choice: iOS shows them in
  Russian when Russian comes first in Settings › General › Language or in
  Settings › Tema Ratspeak › Language.

Not translated: the macOS app menu, Rust's internal errors (shown only in
developer mode), and words the extractor cannot see until they are added to
`fork/i18n/ru/runtime.json` (`RS.i18n.missing()` in the page's console
lists what was shown in English).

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

## Version

The fork's builds are versioned **upstream's version + `-tema.N`**, e.g.
`1.1.1-tema.1`: upstream's from `VERSION`, ours from `fork/VERSION`, the
only place our release number lives. `bash fork/version.sh` prints it;
`make mac`, `make mac-release`, `make ios` and every `make android*` export
it as `RATSPEAK_DISPLAY_VERSION`, which `app_display_version()`
(`crates/ratspeak-tauri/src/commands/system.rs`) already honours.

| Where | What |
|---|---|
| Settings > About, under "Ratspeak" | `Version 1.1.1-tema.1 · Reticulum … · LXMF …` |
| Android, app info | versionName `1.1.1-tema.1` (versionCode stays upstream's) |
| Release APK | `../dist/Tema-Ratspeak-1.1.1-tema.1.apk` |
| Build output | `App: …  (version 1.1.1-tema.1)` and the like |

`VERSION`, the Cargo and Tauri versions, the macOS/iOS bundle version and
the Android versionCode stay upstream's, so syncing never conflicts on
them. "Check for updates" compares this with our releases on the site
([About and support](#about-and-support)): `1.1.1-tema.1` < `1.1.1-tema.2`
< `1.1.2-tema.1`. A plain `cargo` build or test without the scripts shows
upstream's `1.1.1`.

**A new release of ours:** raise N in `fork/VERSION` (`tema.1` ->
`tema.2`) in its own commit, `fork: Ratspeak 1.1.1-tema.2`, whose body
lists what changed, then build. N only grows, also when upstream's part
changes (`1.2.0-tema.3` follows `1.1.1-tema.2`). The board firmware counts
its own releases (`1.86-tema.N`, the firmware fork's `ratspeak/VERSION`).

When a site release ships the app, tag the released commit
`app-1.1.1-tema.N` (annotated: `git tag -a app-1.1.1-tema.2 -m "Ratspeak
1.1.1-tema.2"`) and push the tag with the branch. Only for a release that
shipped; a pushed tag is never moved. Upstream's `v1.1.1` tags are theirs:
ours always start with `app-`. The firmware's are `fw-1.86-tema.N`.

### Board firmware version

Our board firmware answers a KISS query with its version, e.g.
`1.86-tema.1` (`CMD_FORK_VERSION`, 0xEF; spec in the firmware fork's
`ratspeak/README.md`). Older and upstream firmware stays silent and only
reports `1.86` (`CMD_FW_VERSION`).

A connected radio's detail (Network, the radio) shows **Board firmware
1.86-tema.1**, or **Board firmware 1.86** for other firmware, from a
`firmware_version` key in the interface's radio stats
(`radio_firmware()` in `crates/ratspeak-runtime/src/state.rs`). The key
comes from `rns-interface`, which owns the link to the board, on our
rsReticulum branch `ratspeak-fork`: its detect sequence (USB, TCP and
Bluetooth on macOS, iOS and Android alike) sends the 0xEF query right
after `CMD_FW_VERSION`, every reply reaches the radio stats, and
`RNodeRadioStats` keeps `1.86` from the `CMD_FW_VERSION` reply and
replaces it with the 0xEF reply (1-32 printable ASCII bytes) when one
comes. Each `CMD_FW_VERSION` reply starts over, so a board reflashed with
other firmware shows `1.86` after it reconnects. Multi-radio boards
(`RNodeMultiInterface`) and boards on an Android phone's USB port keep no
such stats, so they show no line. Upstream rsReticulum has none of
this: built against it, the line does not appear.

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
make mac         # builds dist/debug/Tema Ratspeak.app
make mac-run     # starts it
make mac-release # a release build, to hand out (the website):
                 # dist/release/Tema Ratspeak.app
```

The app is copied out of Cargo's build folder into this checkout's `dist/`,
because that folder may be shared: a `.cargo/config.toml` in a parent folder
can point every checkout and worktree at one `target-dir`, so a new worktree
reuses the dependencies already built (each separate `target` takes 50-80 GB).
There, builds in two checkouts at once wait for each other, and the bundle in
the shared folder is whichever was built last; `dist/` keeps this checkout's.

`make mac-release` builds the same app (same name, bundle id and data) without
debug: smaller and faster, and slower to build. It is signed ad hoc only, not
with a Developer ID, and not notarized: on another Mac, macOS refuses it the
first time until it is allowed in System Settings, Privacy & Security (Open
Anyway).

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

### Ringing and alerts on the iPhone

Upstream rings an incoming call on iOS with Web Audio in the WKWebView.
That stays silent: Web Audio follows the ring/silent switch, its
AudioContext stays suspended until the screen is tapped, a call's
`PlayAndRecord` session left behind can put it on the earpiece, and the
page stops in the background. The fork rings natively instead:

- **The ring.** When an incoming call surfaces (`surface_incoming_call`
  in `voice.rs`), `voice/ring.rs` starts it: an `AVAudioPlayer` loops the
  same melody the page plays (synthesized into a WAV in
  `alert_sound.rs`, no recorded sound) on an `AVAudioSessionCategoryPlayback`
  session, so it is heard with the silent switch on and on the loud
  speaker (or connected headphones), whatever speaker a call would use;
  the phone vibrates twice a round (`kSystemSoundID_Vibrate`). It
  interrupts music as a phone call does; in the background, where iOS may
  refuse that, it mixes. It stops when the call is answered (before the
  call's own audio starts), declined, hung up, cancelled by the caller or
  timed out, when the voice service stops, and after 2 minutes at most;
  then the session it found is put back (category, mode, options), so the
  call's audio and the speaker/earpiece choice work as before. A call's
  session taking over ends the ring's claim, so a late stop never cuts the
  call's audio (`platform_ios/alert.rs`).
- **The page.** `voice_ringtones.js` asks for the ring on iOS through the
  command `voice_ringtone { args: { play } }` (answering `{ringing}`), as
  Android uses `RatspeakAndroid.playCallRingtone`; Rust rings only while a
  call really rings, so a page that wakes with an old call cannot start
  it. When Rust does not ring, the page falls back to Web Audio. The
  outgoing ringback and the timeout cue stay on Web Audio.
- **Notifications.** In the background the call also posts "Incoming call
  from …"; a tap opens the app, and the notification is withdrawn when
  the call stops ringing (`NativeNotifier::withdraw`, iOS only). While the
  app rings by itself it is silent; otherwise it plays the ring (25.6 s).
  Message notifications play a short chime. Both sounds are WAV files the
  app writes to its `Library/Sounds` on first use (`ratspeak-call.wav`,
  `ratspeak-message.wav`), because the notification plugin takes only a
  sound name, and the name `default` (upstream's) names no file. They are
  not time-sensitive: tauri-plugin-notification 2.3.3 cannot set an
  interruption level, and posting outside it would crash its tap handler.
- **Messages with the app open.** A message outside the open chat shows
  the toast as before, and on the iPhone also plays the chime as an alert
  sound (only a vibration with the silent switch on), at most once in 2 s,
  never for a muted chat, and not with notifications off in Settings
  (command `message_alert`).
- **Permission.** The app asks for notifications once at start (upstream).
  On the iPhone it asks again at a later start while iOS still reports the
  question unanswered; iOS shows it only once.

### Keeping the iPhone app running in the background

iOS suspends an app a few seconds after it leaves the screen unless
something keeps it running (a Bluetooth board connected, location
sharing, a call or sound playing). A suspended app receives nothing over
Wi-Fi or TCP, so no call rings and no message is notified until it is
opened. Waking it would need CallKit with VoIP push (PushKit) from a push
server, which Reticulum has not.

So the fork keeps it running: Settings › Notifications › **Keep running
in the background**, on the iPhone only and on by default
(`fork_keep_running`, command `keep_running`). While the app is in the
background (from iOS's did-enter-background to will-enter-foreground, so
not for Control Center or a system alert over the open app) a thread of
its own loops one second of silence through an
`AVAudioPlayer` on a `Playback` session that mixes with other apps
(`platform_ios/keep_running.rs`), under the `audio` background mode the
app already declares:

- music in other apps goes on, and no "Now Playing" appears;
- a call, a recording, the ring or a voice message takes the session as
  before (they keep the app running themselves); when it lets the session
  go (`deactivate_voice_audio_session`) the silence starts again at once,
  and every 2 s it checks that the silence still plays. All of them
  change the session under one lock (`session_lock`), so answering a call
  that rang in the background never has the silence take the call's
  session halfway;
- an interruption (a phone call, an app that takes the audio for itself),
  a route change or a reset of the media services is heard
  (`AVAudioSession` notifications) and the silence started again once iOS
  allows it;
- back on the screen it stops and puts back the session it found.

What it costs and cannot do: more battery, since the network stays awake.
An app swiped away in the app switcher, a restarted phone or an app iOS
ends for memory stays stopped until it is opened again. Off the iPhone
nothing changes: Android keeps its foreground service, a computer runs
anyway. An app built this way would not pass App Store review; this fork
is installed by hand.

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

About 3.9 kbit/s: text and voice messages get through; Opus calls
(16 kbit/s) do not, a Radio call does (below).

A phone or computer with a board and Wi-Fi or a wired connection relays
between the radio and the internet by itself (Relay for other devices:
Automatic, the radio in Gateway mode), so a phone that has only its board
reaches people on the internet through it. Announces relayed onto the radio
are held to 2% of its bitrate, which Roaming does not do; that is still
above the 0.1% duty cycle noted under Voice over LoRa, and each bridge in
range adds its own share. A photo over the radio is best sent Small (about
250 KB, minutes of airtime); larger ones take an hour or more, and with no
1 MB limit by default an internet sender can start one that the bridge's
radio cannot finish.

### Voice over LoRa

What the fork changes:

- **Radio call.** Wherever a call starts (the chat header, a person's
  sheet and page) there are two buttons: Call, as upstream (Opus, adapting to the link;
  Settings › Voice can make it Codec2 3200 or 1600),
  and Radio call: Codec2 700C (700 bit/s, 400 ms packets; Settings › Voice
  can make it send 1200 or 1300, or longer packets), push-to-talk,
  and never adapting up to Opus on that link. Nothing switches by
  itself. The callee follows the caller's codec; its incoming-call sheet
  says "Incoming radio call", and the call strip "Codec2 700C ·
  push-to-talk". Command `voice_radio_call` (same arguments as
  `voice_call`).
- **No normal call over a radio.** A Call (Opus, or Codec2 3200 or 1600)
  sends more than a LoRa channel carries (about 3 packets a second on the
  boards' preset) and would fill it for minutes, so it never runs when a
  hop of the path is a LoRa radio (`voice/guard.rs`). Radio calls and voice
  messages are never stopped.
  - *Before the call.* When the path to the contact leaves on a radio (the
    interface of its known path, or with no path yet a device whose only
    running interfaces are radios, as for voice messages' Auto), pressing
    Call opens "Reached over radio": the contact is reached over a LoRa
    radio, a normal call will not fit, with [Radio call] and [Cancel]; there
    is no "call anyway". Command `voice_call_route { hash }` answers
    `{radio_only}`; `voice_call` refuses such a call by itself too.
  - *A radio further along* (Wi-Fi to a hub, the hub to a board): only the
    call's Link sees it. Once the Link is up, before the caller identifies
    and so before the callee rings, the caller judges its path (rsLXST's
    `call_link_paths()`): a Link MTU over 564 means no radio hop (every
    relay lowers the request's offer to the interface it came in on, an
    RNode's 508, or drops it to 500 when the next interface cannot raise
    it); at 564 or less a handshake round trip of 450 ms or more means a
    radio (one LoRa hop on the boards' preset takes about 0.5 s of air time
    for the request and its proof), while a fast path through an old relay,
    UDP or a Bluetooth peer, which also leaves 500, calls as before. An I2P
    first hop explains a slow 500 by itself and is never stopped for it.
    The caller hangs up and shows the same dialog.
  - *The callee.* An incoming call whose Link shows a radio hop does not
    ring until the caller's profile arrives (one packet after RINGING): a
    Radio call rings, any other is declined with a fork-private LXST signal
    (`0x52`) and REJECTED, and the callee gets a toast ("Declined a call
    from …"). A profile that never comes rings after 10 s, as before. The
    caller's app shows the dialog on that signal; upstream Ratspeak, tema.3
    and older, and Python LXST (Sideband, MeshChat) ignore it and see an
    ordinary declined call. A tema.4 caller rarely gets that far: it judges
    the same Link first; only a callee whose own first hop is a radio on a
    faster preset knows more than its caller.
  - *What it cannot tell.* A faster LoRa preset (a hop under 450 ms) further
    along passes; a relay too old for Link MTU discovery that sends the
    request on over a radio leaves a large MTU and passes too; a slow path
    of MTU 500 without any radio (I2P past the first hop, a Bluetooth chain
    of several phones, a satellite link through an old relay) is stopped.
- **Push-to-talk.** One way at a time: while the peer's speech arrives
  (and 2.5 s after its last packet: packets come up to 1.5 s apart and
  play up to 1 s later) the talk button says "Peer is talking" and waits.
  A press counts down its 10 s ("Talking · 7 s left"). A ring round the
  call's avatar shows who talks; it flashes as talking or hearing starts
  and stops (with a haptic, when haptics are on), and screen readers
  hear "Peer is talking" / "You can talk". Holding Space talks on a
  keyboard while nothing focused (a text field, a button, a link) uses
  Space.
- **Both pressing.** The wait above is local: our first packet reaches
  the peer 0.7-1.5 s after a press (a 400 ms frame, then about 281 ms on
  air plus CSMA), so both can press within that window and talk over
  each other; their packets also collide on air. Nothing on the wire
  stops it. When the peer's speech arrives while we talk, the button
  turns red and says "Both talking — release" (with an error haptic and
  an announcement), so one of the two lets go.
- **Playout buffer.** A Codec2 talk spurt plays once 1 s of speech has
  arrived (or 1 s after its first packet; with packets over 667 ms,
  one and a half packets: 1.2 s for 800 ms packets, 1.8 s for 1.2 s ones),
  then each packet goes to the
  speaker just before the last one ends. A buffer that runs dry waits the
  full second again (or a second of speech) before playing on, by design:
  a radio that fell behind once tends to stay behind for the spurt, and
  one longer pause beats a gap at every packet. It holds at most three
  times that wait (3 s for 400 ms packets); a
  peer sending faster than real time (a Radio call over TCP) loses its
  oldest speech, counted in "Drop". It tells Codec2 frames (200-400 ms)
  from Opus frames (at most 120 ms) by their length; Opus keeps its
  120 ms. It sits in front of the speaker on every platform
  (CPAL on macOS and iOS, the AudioTrack on Android):
  `voice/lora/playout.rs`, `CODEC2_PLAYOUT_PREBUFFER_MS`.
  A frame is a whole packet, so a longer packet is one longer frame; the
  buffer hands it to the speaker 400 ms at a time, each piece just before
  the last ends, because CPAL's output queue holds one second and keeps
  only the newest second of anything longer (tema.3 and upstream have the
  same queue: see Who plays what).
- **Diagnostics.** An established Codec2 call shows, every 1.5 s,
  "Tx 24 · Rx 31 · Drop 0 · Gaps 1 · Buf 0.6/1.0 s": frames sent and
  received, received frames dropped (no room at the speaker, or past the
  3 s buffer), times playback ran dry while the peer talked, and speech
  buffered against the target: `voice_call_update` of type
  `radio_stats`. Its `sending` ("Codec2 1300 · 800 ms") is what a Radio
  call sends when Settings › Voice changed it; the call strip then shows
  that instead of "Codec2 700C". The counters go to the debug log on each refresh and to
  the info log when the call ends ("LXST call counters at the end").
- **Voice message format.** Opus by default, as upstream (which still
  picks 700C for an app that takes no compression). To change it, hold
  the microphone button for half a second (or right-click it, or press
  the context menu key or Shift+F10 on it), or open Settings › Voice: the
  same list, the same stored value (a change in one shows in the other at
  once), each with a line on what it is for. Auto is 700C when the path to
  the contact goes over a radio (the interface of its known path, or with
  no path yet a device whose only running interfaces are radios),
  otherwise Opus. Picking only remembers the format; a toast says what it
  means (for Auto, what it picks for this contact now). A long press never
  records: a short press records when it is released, and Enter or Space
  records at once. While the format is not Opus, a small badge on the
  microphone says "A", "700C", "1200" … "3200", and its name says the
  format. Its tooltip and screen-reader description say how to change it,
  for Opus too. The app decides again when recording starts. A 700C
  message is at most 15 s (as upstream's compact format), the other
  Codec2 ones a minute (`voice_memo/compact.rs`): the timer stops there
  for review, with a toast saying why. `voice_memos.js` hands its pointer
  press to `RS.voiceMemoFormat.press` (a line marked "This fork").

A 700C packet carries 400 ms of speech in about 116 bytes with
Reticulum's link encryption. Its time on air, with one talker sending
every 400 ms:

| Radio settings | On air per packet | Share of the channel |
|---|---|---|
| SF7, 125 kHz, CR 4/7 (the boards' preset) | about 281 ms | 70% |
| SF7, 125 kHz, CR 4/5 | about 212 ms | 53% |
| SF7, 250 kHz, CR 4/5 | about 116 ms | 29% |

Why push-to-talk only: on the boards' preset one talker already takes 70%
of the channel, before CSMA waits and Reticulum's own traffic; two talking
at once (full duplex) would need 140% and collide. Codec2 1600 and 3200
send bigger packets more often and need more than the whole channel; the
codec stays at 700C for the call.

#### Settings › Voice

A section of Settings (after Notifications), written in English like the
rest of the app ([Russian](#russian) translates it). Each row shows its choice and, under its name, what that choice
is for; its menu has a line on each choice.

| Setting | Choices | Default | In code and on the wire |
|---|---|---|---|
| Voice messages | Auto, Opus, Codec2 700C, 1200, 1300, 1600, 2400, 3200 | Opus | LXMF audio field, standard modes: 700C `0x03`, 1200 `0x04`, 1300 `0x05`, 1600 `0x07`, 2400 `0x08`, 3200 `0x09`, Opus `0x10`; headerless native Codec2 frames, as Sideband sends |
| Calls | Opus, Codec2 3200, Codec2 1600 | Opus | the profile a Call starts with: upstream's Opus (`QualityHigh`, adapting), LXST's `BandwidthLow` (3200, 200 ms packets) or `BandwidthVeryLow` (1600, 320 ms) |
| Radio calls | Codec2 700C, 1200, 1300 | 700C | profile `BandwidthUltraLow` as before; LXST packets keep their Codec2 mode header: 700C `0x00`, 1200 `0x01`, 1300 `0x02` |
| Sound per radio packet | 400 ms, 800 ms, 1.2 s (the last two tema.4+ only) | 400 ms | the native frames in one LXST packet: 10, 20 or 30 at 40 ms each |

Settings keys `fork_voice_memo_format` (`auto`, `opus`, `c2` = 700C as
tema.3 stored it, `c2_1200` … `c2_3200`), `fork_voice_call_codec`
(`opus`, `c2_3200`, `c2_1600`), `fork_voice_radio_codec` (`c2_700c`,
`c2_1200`, `c2_1300`) and `fork_voice_radio_packet_ms` (`400`, `800`,
`1200`); an unknown value reads as the default. Commands `voice_settings`
and `set_voice_setting { name, value }` (`name`: `memo`, `call`, `radio`,
`radio_packet_ms`), both answering with all four.

Who plays what:

- **Voice messages.** Tema Ratspeak tema.4 plays every mode from 700C to
  3200 (and 1400). Sideband plays 700C to 3200. Upstream Ratspeak and
  tema.3 play only 700C and Opus; 1200 to 3200 show there as
  "Unsupported audio".
- **Calls.** Every LXST client negotiates 3200 and 1600: the callee
  follows the caller's profile. The choice applies to calls this device
  starts. A Codec2 Call is push-to-talk and never adapts up to Opus, as
  upstream does for every Codec2 profile (`ptt.rs`); an Opus Call adapts
  as before.
- **Radio calls.** The callee follows ULBW as before, so any peer
  connects. The Radio call settings apply only to a Radio call this
  device starts: as the callee of a ULBW call (whose caller may be tema.3
  or upstream Ratspeak) it sends plain 700C in 400 ms packets, and an
  ordinary Call that lands on ULBW does the same (`load_radio_transmit`
  in `voice/lora.rs`). The receiver plays whatever mode and packet length
  arrive (rsLXST reads the mode from each packet's header and decodes
  every whole frame). 700C at 400 ms is tema.3's packet byte for byte and
  plays everywhere. 800 ms and 1.2 s packets are for Tema Ratspeak tema.4
  and later only, like 1200 and 1300, and the Settings lines say so:
  tema.3 decodes 700C at any length, but its speaker queue holds one
  second and keeps only the newest second of a 1.2 s packet, and the
  playout buffer hands a packet over ~100 ms before the last one ends, so
  some of each packet is lost; upstream Ratspeak has no playout buffer, so
  two 800 ms packets arriving together overflow the same queue. Python
  LXST plays them. 1200 and 1300 play on tema.4 and later and on Python
  LXST; tema.3 and upstream Ratspeak report each packet as an unsupported
  Codec2 mode (a call error toast) and play nothing, without crashing or
  playing noise.
- Longer packets add delay: the sender waits for the whole packet, and
  the receiver's playout buffer waits for one and a half packets once
  that is over a second. Against 400 ms packets, 800 ms adds about
  0.6 s (0.4 + 0.2) and 1.2 s about 1.6 s (0.8 + 0.8); the Settings
  lines compute it (`extraDelayMs` in `voice_settings.js`). The call
  screen holds "Peer is talking" for the buffer's wait plus the longest
  packet heard plus 1.1 s after the last packet arrives, at least 2.5 s
  (`rxHoldMs` in `voice_radio.js`, from `radio_stats`' `prebuffer_ms`
  and `packet_ms`), so neither end takes its turn while the other is
  still audible.
- Settings › Voice reads the Radio call settings when the call's audio
  starts; a change takes effect on the next call.
- Letting go of the button sends the end of the speech: what is left of
  an unfinished packet goes as a shorter last packet of whole native
  frames (the last one padded with silence), in every Codec2 call and at
  every packet length, 400 ms included (`send_speech_tail` in `voice.rs`,
  and rsLXST's `AudioTransmitGate::released`). Before, up to a packet of
  speech was lost. Every receiver plays a short packet: rsLXST (tema.3 and
  upstream included) and Python LXST decode each whole native frame, one
  is enough. A press that ran out (10 s, or a lapsed lease) sends nothing
  more.

Not offered, because the stack cannot carry them: Codec2 450 (the Codec2
port in rsLXST has no 450, C codec2 1.1 and later dropped it, and no LXMF
client plays it) and a Codec2 2400 Call (LXST has no 2400 profile, so the
peer could not negotiate it). Several frames per packet in the LXST
sense, firmware CSMA and radio presets are out of scope.

#### Speaker or earpiece

Phones only (iPhone and Android); a computer shows nothing new. The
button is in the call strip during a Call and a Radio call, and beside
the time of the voice message that is playing. Its icon and label say
where the sound plays now (speaker, earpiece, headphones, Bluetooth) and
what a tap does ("Sound on the earpiece. Use speaker").

| Sound | Starts on | Setting key |
|---|---|---|
| Call | the earpiece | `fork_voice_route_call` |
| Radio call | the loud speaker | `fork_voice_route_radio` |
| Voice message | the loud speaker | `fork_voice_route_memo` |

Each kind keeps the last choice (`speaker` or `earpiece`, in the
`settings` table; anything else reads as the default). Command
`voice_audio_route { kind, route, force_speaker }` stores a choice and,
with no arguments, answers with the three choices, the output now
(`speaker`, `earpiece`, `headphones`, `bluetooth`, `other`, or none on a
computer) and whether a voice message is forced to the speaker. A switch
during a call goes through `voice_restart_speaker` as before, which now
also stores the choice for the call's kind.

- **Headphones and Bluetooth.** Wired headphones, a USB headset, a
  Bluetooth headset or AirPods take the sound when connected, whatever the
  choice. The button then offers the speaker; that tap forces the speaker
  past them for the rest of this call or this message (Android: the
  route `speaker_forced`; iOS: `overrideOutputAudioPort` to the speaker).
  The force ends when the sound ends, when the button is tapped again,
  or when a headset is connected; unplugging falls back to the choice.
  The choice stored is still "speaker".
- **iOS.** A call uses `AVAudioSessionCategoryPlayAndRecord` with
  `VoiceChat`, `AllowBluetooth`, and `DefaultToSpeaker` on the speaker; a
  Radio call uses the default mode instead of `VoiceChat`: it is
  push-to-talk, so nothing plays while its microphone sends, and
  `VoiceChat` plays the loud speaker quieter. A switch changes the
  session in place, without restarting the call's audio. A voice message on the earpiece (or forced to the speaker) plays
  in `PlayAndRecord` with the default mode and `AllowBluetoothA2DP`; the
  microphone is never started for it, and the session found before it
  (category, mode, options) is put back when it stops. A voice message on
  the speaker without headphones plays in `Playback` as before.
- **Android.** A call uses `MODE_IN_COMMUNICATION` and, on Android 12 and
  later, `setCommunicationDevice` (speaker, headset or earpiece), with
  `setSpeakerphoneOn` before that; the mode goes back to normal when the
  call ends. A voice message on the earpiece plays as voice communication
  in the same mode, with the proximity sensor turning the screen off at
  the ear, and gives the mode back when it stops (unless a call holds
  it). A voice message on the speaker plays as media, as before. An
  `AudioDeviceCallback` follows headsets coming and going.
- A switch during a voice message restarts it where it was, on the new
  route (a short gap). Calls keep the proximity sensor as before.

#### Loudness

Every platform levels what it plays from a Call, a Radio call and (on a
phone) a voice message (`VoiceOutputLevel` in `voice.rs`): loud syllables
are lifted to -6 dBFS RMS, by 0 to +20 dB, the gain holding through
pauses and quieter blocks (under -40 dBFS) so noise is not pumped up, and a limiter keeps every peak at
-1 dBFS. Speech then plays at about -12 dBFS RMS. Before, every stream
played through a fixed +5.3 dB curve. The sender's AGC and noise gate step
every 60 ms whatever the frame; they stepped once per frame, so a Radio
call's 400 ms packets lifted a quiet microphone 7 times slower and a
press ended before it did. Measured on test speech through Codec2 700C
(`a_radio_call_plays_clearly_louder_without_clipping`): from a quiet
microphone (-30 dBFS) +12 dB louder than before (1600: +13.5 dB), at the
sender's AGC level (-17 dBFS) +2.5 dB, with no peak over -1 dBFS.

#### A call runs in its chat

Answering a call (the incoming-call sheet, the call strip, a person's
sheet) or starting one away from its chat (a person's sheet in Peers or
Contacts, the "Reached over radio" dialog) opens the conversation with
that person, so the call strip and its controls, Hold to talk in a Radio
call, are on screen. Nothing moves when that chat is already showing; a
caller whose LXMF address is not known has no chat to open and is
answered where the app is. On a phone, a chat opened from another chat
replaces it rather than stacking on it, so one Back leaves it.

Hardware test plan (two boards, Mac and iPhone, each on its own board):

1. Call setup: time from Radio call to "established" on both ends, five
   tries, with and without a known path.
2. Mouth to ear: clap near one end, record both ends (a third phone's
   video), measure the delay; expect about 1.5-2 s (400 ms frame, about
   281 ms on air, the 1 s buffer).
3. Loss: 2 minutes of counted speech each way; compare the strip's Tx
   with the other end's Rx, and note Drop and Gaps.
4. CSMA queue: with the debug firmware (`heltec32v4pa_urns_debug`,
   `#DBG` lines over USB every 2 s), watch `hostq`, `qh` and `tx` while
   one end talks 10 s at a time; the queue should drain between presses.
5. Repeat 3-4 with both boards on SF7, 250 kHz, CR 4/5 (all devices
   must share it).

Open items:

- The firmware widens its CSMA window as its own airtime grows
  (`update_airtime()` and `update_csma_parameters()` in
  `rnode-urns/RNode_Firmware/RNode_Firmware.ino`, about lines 2219 and
  3784-3800): at 70% airtime a talker's board backs off further and
  further, so packets queue up during a long press. Needs measuring
  (test 4), maybe a voice exception in the firmware.
- 800 ms or 1.2 s of 700C per packet (Settings › Voice) halves or
  thirds the per-packet overhead (one header and MAC for the packet);
  airtime and loss are unmeasured on the boards.
- On Apple, Bluetooth to the board writes 20 bytes at a time, each
  acknowledged (`ble_write_chunk_size` and `ble_write_type` in
  `rsReticulum/crates/rns-interface/src/ble_rnode.rs`): six round trips
  per 116-byte packet. Unmeasured whether that keeps up at one packet per
  400 ms.
- A radio preset for voice (250 kHz, CR 4/5) would cut airtime to 29%,
  at a shorter range; not added.
- Duty cycle: the boards' 868.825 MHz lies in the EU sub-band
  868.7-869.2 MHz, which as commonly summarized from ETSI EN 300 220
  allows 25 mW and a 0.1% duty cycle unless the device listens before
  talking with adaptive frequency agility. A call at 70% airtime would be
  far over 0.1%. Unverified: check the rules that apply before long calls.
- Android's AudioTrack holds 220 ms; a 400 ms Codec2 packet is written in
  parts. Unmeasured on a device.

## Checks

```bash
make check-quick   # minutes: format, translations, db and runtime unit tests, dashboard tests
make check         # CI's api, test, lint and iOS clippy jobs
```

`make check` leaves out CI's MSRV jobs (Rust 1.90 and 1.85; `make msrv`
runs them after `rustup toolchain install 1.90.0 1.85.0` and `rustup target
add --toolchain 1.85.0 thumbv7em-none-eabihf`, plus `aarch64-apple-ios-sim`
for 1.90), Android clippy and build checks, and the Linux and Windows
tests. GitHub runs none of CI for this fork: the workflows start only on
`main` and `release/*`, and they check out the sibling repositories from the
fork owner's account, which has only rsReticulum and rsLXST. Run `make msrv` before
offering a change upstream.

## Keeping up with upstream

```bash
make sync-upstream                    # report new upstream commits
bash fork/sync-upstream.sh --apply    # fast-forward main, rebase the work branch
make deps && make check
make i18n-check                       # strings upstream added or dropped
```

Upstream's new strings show in English until they are translated:
`make i18n-check` lists them by file and line (`new`) and the catalog's keys
no longer in the app (`gone`); translate them in `fork/i18n/ru/`, then `make
i18n` (`fork/i18n/README.md`, After an upstream sync).

`--apply` stops at the first conflict. It compares the work branch with
`upstream/main`, so after `git rebase --abort` it can simply run again.

Our rsReticulum pin is in four places that upstream changes whenever it
moves its own pin: rsReticulum's `repository` and `commit` in
`release/dependency-set.json`, and `RATSPEAK_RSRETICULUM_REF` in
`.github/workflows/ci.yml` and `build-desktop.yml`. In a conflict there,
take upstream's side for the other repositories and keep ours for
rsReticulum; if upstream moved rsReticulum, note its new commit and rebase
`ratspeak-fork` onto it (rsLXST's pin, `RATSPEAK_RSLXST_REF`, works the
same way, with `cargo test --workspace` and the same clippy in
`../rsLXST`):

```bash
cd ../rsReticulum      # remotes and branch set up as in "Repositories and branches"
git fetch origin && git fetch fork
git switch ratspeak-fork && git merge --ff-only fork/ratspeak-fork
NEW=<the rsReticulum commit upstream Ratspeak pins now>   # git -C ../Ratspeak show upstream/main:release/dependency-set.json
git tag ratspeak-fork-$(git rev-parse --short=9 HEAD)    # keeps the old pin fetchable
git rebase "$NEW"
# conflicts in api/snapshots or api/stability.json: take upstream's, then
python3 tools/check-api-baseline.py --update   # needs cargo-public-api and nightly-2026-08-01
cargo test -p rns-interface --all-features
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
python3 tools/check-api-baseline.py && python3 tools/check-api-compatibility.py
```

Then point Ratspeak at the new tip (`git -C ../rsReticulum rev-parse
ratspeak-fork`): rsReticulum's `commit` in `release/dependency-set.json` and
`RATSPEAK_RSRETICULUM_REF` in both workflows, in one commit of their own,
`build: pin rsReticulum <short tip> (ratspeak-fork on upstream <short NEW>)`;
`make check`. After the review, push in this order, since Ratspeak's pin
can only be fetched once the fork has it:

1. rsReticulum first:
   `git -C ../rsReticulum push --force-with-lease fork ratspeak-fork ratspeak-fork-<old short>`
   (no tag and no force without a rebase: `git push fork ratspeak-fork`).
2. Then Ratspeak (and the firmware, which does not depend on either).
`ratspeak-fork` holds our commits only, one per change, in upstream's
commit style, so the rebase stays small. Changes useful upstream are worth
offering there.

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
| iPhone: no ring or notification in the background | the app was swiped away or the phone restarted, "Keep running in the background" is off, or notifications are off | open the app once; turn the setting on in Settings › Notifications; allow notifications in iOS Settings; see [Keeping the iPhone app running in the background](#keeping-the-iphone-app-running-in-the-background) |
