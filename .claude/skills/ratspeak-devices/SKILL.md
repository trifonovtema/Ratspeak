---
name: ratspeak-devices
description: Build, install and check this Ratspeak fork on a Mac, an iPhone and Android, and find out why a message or voice message is not delivered between two devices (including over LoRa boards). Use whenever a task needs the app running on a real device.
---

# Ratspeak on devices

Full reference: `docs/fork/README.md`. Commands run from the repository root.

## Build and install

1. `make deps` once per checkout (and after a sync with upstream).
2. Long builds go in the background: `make mac`, `make ios`, `make android`
   each take minutes.
3. Mac: `make mac`, then quit the running copy of the fork's app (only that
   one, by its process id; never the official Ratspeak) and `make mac-run`.
4. iPhone: `make ios` with the phone on the cable and unlocked. "Unable to
   launch ... Locked" after "Installed" means it installed fine: ask the user
   to open the app. "No iPhone found": ask them to unlock it and tap Trust.
5. Android: `make android-install` with USB debugging on.
6. Ask the user to look at the screen when you cannot (permission prompts,
   pairing codes, error dialogs). Never approve them yourself.

## Where the data is

| Device | Database |
|---|---|
| Mac | `~/Library/Application Support/dev.<user>.ratspeak/.ratspeak/ratspeak.db` |
| Mac test profile | `../dev-data/.ratspeak/ratspeak.db` |
| iPhone | app container, `Library/Application Support/dev.<user>.ratspeak/.ratspeak/` |

Read a database only with `sqlite3 "file:<path>?mode=ro"`. Copy the iPhone's
off the phone to a scratch folder outside the repository (both the `.db` and
the `-wal` file):

```bash
xcrun devicectl device copy from --device <UDID> --domain-type appDataContainer \
  --domain-identifier dev.<user>.ratspeak \
  --source "Library/Application Support/dev.<user>.ratspeak/.ratspeak/ratspeak.db" \
  --destination <scratch>/ratspeak.db
# the same again with ratspeak.db-wal in --source and --destination
```

Never write to a database of a running app, and never print message
contents, identity hashes or coordinates to the user; report states and
times.

## A message is not delivered

1. Outbound side: `select substr(id,1,8), direction, state, delivery_method,
   audio_mode, datetime(timestamp,'unixepoch','localtime') from messages
   order by timestamp desc limit 10;` - `state` shows where it stopped
   (`sending_via_link`, `sent`, `delivered`, `failed`).
2. Inbound side: the same query on the other device; the message shows up as
   `direction = 'inbound'` when it arrived.
3. Over LoRa: check both boards with the firmware fork's `heltec-v4-boards`
   skill (`make rs-trace PORT=... SECS=30` in `../rnode-urns`; the trace needs the
   debug firmware, `make rs-flash-debug`): each app connected (`bt=3`),
   same radio settings, `rx` on one board following `tx` on the other.
4. Voice messages go as a Link plus Resource (~8 kbit/s Opus memo): over
   LoRa expect tens of seconds for a few seconds of audio. Live calls need
   16 kbit/s and do not work over LoRa.
5. If the app refuses to open its data ("Data version N, supported up to
   M"), a newer build wrote it: see Troubleshooting in the guide.

## Report

Which devices and builds, what each database and board showed (states and
times, not contents), and what you could not check.
