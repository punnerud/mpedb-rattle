#!/bin/bash
# RFIX1: one commit per fix on top of MPEDB_COMMIT (tree of the fixN branch, message from msgs/),
# exported with git format-patch into patches/, then checked: each alone, and the series in order.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
R=/Volumes/StorSSD/mpedb-rattle
S=$R/scratch
W=$S/rfix1/work
base=$(tr -d '[:space:]' < "$R/MPEDB_COMMIT")
names=(cow-single-copy btree-inline-key-compare meta-fewer-checksums btree-key-only-probes sp-trace-once)
export GIT_AUTHOR_NAME="$(git -C "$R" config user.name)" GIT_AUTHOR_EMAIL="$(git -C "$R" config user.email)"
export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME" GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"
export GIT_AUTHOR_DATE="2026-12-20T12:00:00+0100" GIT_COMMITTER_DATE="2026-12-20T12:00:00+0100"
: > "$R/patches/series"
for i in 1 2 3 4 5; do
  n=${names[$((i - 1))]}
  tree=$(git -C "$W" rev-parse "fix$i^{tree}")
  { cat "$here/msgs/fix$i"; printf '\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\n'; } > "$S/tmp/msg$i"
  c=$(git -C "$W" commit-tree "$tree" -p "$base" -F "$S/tmp/msg$i")
  git -C "$W" branch -f "rfix1-$i" "$c"
  git -C "$W" format-patch -q -1 "$c" --subject-prefix="PATCH $i/5" --stdout > "$R/patches/000$i-$n.patch"
  echo "000$i-$n.patch" >> "$R/patches/series"
  rm -f "$S/tmp/msg$i"
done
# checks, in a throwaway worktree at MPEDB_COMMIT
chk=$S/rfix1/wt/patchcheck
git -C "$W" worktree remove --force "$chk" 2>/dev/null || true
git -C "$W" worktree add -q --detach "$chk" "$base"
for p in $(cat "$R/patches/series"); do
  git -C "$chk" apply --check "$R/patches/$p" && echo "alone ok: $p"
done
"$R/patches/apply.sh" --check --dir "$chk"
# the series, applied in order, must give exactly the tree of the tested series branch
"$R/patches/apply.sh" --am --dir "$chk" > /dev/null
if [ "$(git -C "$chk" rev-parse 'HEAD^{tree}')" = "$(git -C "$W" rev-parse 'series^{tree}')" ]; then
  echo "series applied with git am == tested series tree"
else
  echo "MISMATCH: series via git am differs from the tested series branch"; exit 1
fi
git -C "$W" worktree remove --force "$chk"
