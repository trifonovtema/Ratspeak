#!/usr/bin/env bash
# Show what upstream Ratspeak has that this fork lacks, and optionally move
# onto it.
#
#   make sync-upstream                       report only
#   bash fork/sync-upstream.sh --apply       fast-forward main to upstream/main,
#                                            then rebase the work branch onto it
#
# main is a plain mirror of upstream/main; the fork's work lives on
# feature/location-telemetry (BRANCH=... for another). --apply needs a clean
# working tree and stops at the first rebase conflict, leaving it to finish
# (git rebase --continue) or drop (git rebase --abort). Afterwards run
# make deps (upstream may pin new sibling commits) and make check. Nothing is
# pushed.
set -euo pipefail
cd "$(dirname "$0")/.."
MIRROR=main
BRANCH=${BRANCH:-feature/location-telemetry}
git fetch --quiet upstream
NEW=$(git rev-list --count "$MIRROR..upstream/main")
echo "upstream/main has $NEW commit(s) not in $MIRROR:"
git log --oneline -50 "$MIRROR..upstream/main"
echo
BEHIND=$(git rev-list --count "$BRANCH..upstream/main")
echo "$BRANCH is $BEHIND commit(s) behind upstream/main and carries $(git rev-list --count "upstream/main..$BRANCH") on top of it."
if [ "${1:-}" != --apply ] || [ "$BEHIND" = 0 ]; then
  exit 0
fi
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "The working tree has changes: commit them first." >&2
  exit 1
fi
git switch --quiet "$MIRROR"
git merge --ff-only upstream/main
git switch --quiet "$BRANCH"
git rebase "$MIRROR"
echo "Rebased $BRANCH onto the new $MIRROR. Next: make deps, make check, then push."
