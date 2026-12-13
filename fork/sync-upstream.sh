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
#
# It also says whether our rsReticulum branch, ratspeak-fork, still sits on
# the rsReticulum commit upstream pins; if not, rebase it (docs/fork/README.md,
# Keeping up with upstream).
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
UP_RNS=$(git show upstream/main:release/dependency-set.json | python3 -I -c \
  'import json, sys; print(next(c["commit"] for c in json.load(sys.stdin)["components"] if c["id"] == "rsreticulum"))')
RNS_REF=
for ref in ratspeak-fork fork/ratspeak-fork origin/ratspeak-fork; do
  if git -C ../rsReticulum rev-parse --verify --quiet "$ref^{commit}" >/dev/null 2>&1; then
    RNS_REF=$ref
    break
  fi
done
if [ -z "$RNS_REF" ]; then
  echo "rsReticulum: ../rsReticulum has no ratspeak-fork branch; set it up as docs/fork/README.md (Repositories and branches) says."
elif ! git -C ../rsReticulum cat-file -e "$UP_RNS^{commit}" 2>/dev/null; then
  echo "rsReticulum: upstream pins ${UP_RNS:0:9}, which ../rsReticulum has not fetched; fetch upstream's rsReticulum and run this again."
elif git -C ../rsReticulum merge-base --is-ancestor "$UP_RNS" "$RNS_REF"; then
  echo "rsReticulum: $RNS_REF is on upstream's pin ${UP_RNS:0:9}."
else
  echo "rsReticulum: upstream pins ${UP_RNS:0:9}; rebase ratspeak-fork onto it (docs/fork/README.md, Keeping up with upstream)."
fi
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
