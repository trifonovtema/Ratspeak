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
- The sibling repositories (`../rsReticulum`, `../rsLXMF`, `../rsLXST`,
  `../lrgp-rs`) are upstream's, at the commits `release/dependency-set.json`
  pins (`make deps`). Do not change them for fork work without asking.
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
```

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
   After an upstream sync that raises `SCHEMA_VERSION`, revisit
   `FORK_LOCATIONS_SCHEMA_VERSION` (README, Keeping up with upstream).
4. Docs: update `docs/fork/README.md` when commands, platforms or the
   fork's features change.

## After every commit: staff review

After each commit, run the `staff-review` skill
(`.claude/skills/staff-review/SKILL.md`) in a **new subagent**. Fill in what
it cannot know: the base (the commit's parent, or `upstream/main` for the
whole branch), the goal of the commit in one or two sentences, which checks
apply, and what it cannot run (a phone, a board, a second device). Act on
the report: fix blockers and important findings in a follow-up commit and
review that too; tell the user what the review found.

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

- `staff-review` - after every commit (above).
- `ratspeak-devices` - build, install and check the app on Mac, iPhone and
  Android, and find out why a message is not delivered.
