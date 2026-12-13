#!/usr/bin/env bash
# Put the sibling repositories Ratspeak builds against (rsReticulum, rsLXMF,
# rsLXST, lrgp-rs) next to this one, at the commits release/dependency-set.json
# pins.
#
#   make deps   (or: bash fork/deps.sh)
#
# A missing repository is cloned. One with local changes is left alone and
# reported. One at another commit is moved to the pinned commit (detached
# HEAD), fetching first if needed: from the pinned repository, which for
# rsReticulum is our fork (branch ratspeak-fork, docs/fork/README.md), not
# the clone's origin.
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO"
python3 -I - "$REPO/release/dependency-set.json" <<'PY' | while IFS=$'\t' read -r name path url commit; do
import json, sys
for c in json.load(open(sys.argv[1]))["components"]:
    print("\t".join([c["name"], c["path"], c["repository"], c["commit"]]))
PY
  dir=$REPO/$path
  if [ ! -d "$dir/.git" ]; then
    echo "$name: cloning into $path"
    git clone --quiet "$url" "$dir"
  fi
  if [ -n "$(git -C "$dir" status --porcelain --untracked-files=no)" ]; then
    echo "$name: has local changes, left at $(git -C "$dir" rev-parse --short HEAD) (pinned ${commit:0:9})"
    continue
  fi
  if [ "$(git -C "$dir" rev-parse HEAD)" = "$commit" ]; then
    echo "$name: ok at ${commit:0:9}"
    continue
  fi
  git -C "$dir" cat-file -e "$commit^{commit}" 2>/dev/null \
    || git -C "$dir" fetch --quiet "$url" "$commit" \
    || git -C "$dir" fetch --quiet origin
  git -C "$dir" -c advice.detachedHead=false checkout --quiet "$commit"
  echo "$name: moved to ${commit:0:9}"
done
