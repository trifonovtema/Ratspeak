# AGENTS.md

Guidance for coding agents working in this fork of Ratspeak. Read
`docs/fork/README.md` first: what the fork adds, how it is laid out, how to
build and install it on every platform, and how it runs over LoRa.

## What this repository is

- `main` mirrors `upstream/main` (ratspeak/Ratspeak). Never commit to it.
- Work happens on `feature/location-telemetry` (or a branch from it).
- Fork-only files: `docs/fork/`, `fork/`, `Makefile`, `AGENTS.md`,
  `CLAUDE.md`, `.claude/skills/`. Keep changes to upstream files focused so
  rebasing onto upstream stays easy.
- The sibling repositories (`../rsLXMF`, `../lrgp-rs`) are
  upstream's, at the commits `release/dependency-set.json` pins (`make
  deps`). Do not change them for fork work without asking.
- `../rsReticulum` is our fork (`fork` remote, github.com/trifonovtema/rsReticulum)
  on branch `ratspeak-fork`: upstream's pinned commit plus our commits
  (the board firmware version). Commit there only on `ratspeak-fork`, in
  rsReticulum's own commit style, with its checks (docs/fork/README.md,
  Keeping up with upstream); then pin the new commit in
  `release/dependency-set.json` and `RATSPEAK_RSRETICULUM_REF` in
  `.github/workflows/ci.yml` and `build-desktop.yml` together, in a commit
  of their own. Push `ratspeak-fork` to the fork first, then Ratspeak: the
  pin cannot be fetched before.
- `../rsLXST` is our fork the same way (`fork` remote,
  github.com/trifonovtema/rsLXST, branch `ratspeak-fork`: the call fixes
  for slow radios), pinned by `RATSPEAK_RSLXST_REF`; same rules.
- The main checkout (`../Ratspeak`) builds against the same
  `../rsReticulum`. Until `feature/sos` is merged into its branch, do not
  run `make deps` there: it moves `../rsReticulum` to upstream's `f6d0d69`
  and app builds silently lose the board firmware line. If it happened, run
  `make deps` here or `git -C ../rsReticulum switch ratspeak-fork`.
- The Heltec V4 firmware is a separate fork in `../rnode-urns` with its own
  AGENTS.md.

## Commands

```bash
make help
make deps                 # sibling repositories at the pinned commits
make check-quick          # before every commit
make check                # before pushing: CI's api, test, lint, iOS clippy (long, background)
make mac / make mac-run   # Mac app
make ios                  # iPhone on the cable
make android-install      # Android over adb
bash fork/version.sh      # the fork's app version, e.g. 1.1.1-tema.1
```

The fork's version is upstream's `VERSION` plus `fork/VERSION` (`tema.N`);
the build scripts pass it to the app. Raise N for each release of ours and
never edit `VERSION` or the Cargo/Tauri versions for it (`docs/fork/README.md`,
Version). When a site release ships the app, tag the released commit
`app-1.1.1-tema.N` (annotated) and push the tag; never before it ships, and
never move a pushed tag. The board firmware's tags are `fw-1.86-tema.N`.

## Checks

1. `make check-quick` passes. Run `make check` before a push, and for
   changes to public crate APIs run `make api`: when it reports a difference
   that is intended, update the snapshots with
   `python3 tools/check-api-baseline.py --update` and commit them with an
   `api:` commit, as upstream does.
2. UI changes: run the app (`make mac`, `make mac-run`) and look at the
   change; dashboard behavior has tests in `scripts/dashboard/test_*.js`.
3. Schema changes: shared-location tables carry no schema version (see
   `init_schema` in `crates/ratspeak-db/src/db.rs`); do not bump
   `SCHEMA_VERSION` for fork tables, or data written by the fork becomes
   unreadable to upstream builds.
   `init_schema()` writes `fork_schema_mark` on every open: that is how data
   the early fork builds stamped 55 is told from a real 55 (README, Keeping
   up with upstream). Keep it.
4. Docs: update `docs/fork/README.md` when commands, platforms or the
   fork's features change.

## Before every push: staff review

Before each push to GitHub, run the `staff-review` skill
(`.claude/skills/staff-review/SKILL.md`) in a **new subagent** on everything
the push adds: base `origin/<branch>` (or `upstream/main` for a branch not
pushed yet). Fill in what it cannot know: the goal of those commits in one
or two sentences, which checks apply, and what it cannot run (a phone, a
board, a second device). Act on the report: fix blockers and important
findings in new commits, then push; tell the user what the review found.
Commits that only answer that review need no second review before the push.

## Rules

- Commit messages follow upstream: `area: present-tense sentence about
  what users get` (`location:`, `map:`, `setup:`, `db:`, `api:`, `ios:`,
  `android:`, `settings:`, `docs:`, `dev:`), one topic per commit, plus the
  co-author line your harness requires.
- Do not push or open pull requests unless the user asks.
- The working tree may hold the user's uncommitted work: never use
  `git stash`, `git reset --hard`, `git checkout -- <path>`, `git clean` or
  `git restore` here. To build or test another revision, use a worktree
  (`git worktree add ../verify-wt <rev>`).
- Never touch the official app or its data (`/Applications/Ratspeak.app`,
  `~/Library/Application Support/org.ratspeak.desktop`). The fork's app is
  `dev.<user>.ratspeak`; test identities go in `../dev-data`.
- Do not approve macOS or iOS permission prompts or Bluetooth pairing for
  the user; ask them.
- Never print or commit identity hashes, keys (`../keys`), real
  coordinates, or message contents from a user's database.
- Rust: the toolchain is 1.96.0 (`release/dependency-set.json`): run
  `rustup override set 1.96.0` once in a new checkout; outside it set
  `RUSTUP_TOOLCHAIN=1.96.0`. Machine setup: `docs/fork/README.md`.

## Skills

- `staff-review` - before every push (above).
- `ratspeak-devices` - build, install and check the app on Mac, iPhone and
  Android, and find out why a message is not delivered.
