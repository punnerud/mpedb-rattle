#!/bin/bash
# WLOCK1: export the wlock1 branch as patch 0006 on top of RFIX1's series (one commit, message from
# wlock1/msgs/0006, RFIX1's fixed date), then check: it applies alone to MPEDB_COMMIT, the series
# 0001-0006 applies in order, and the series applied with git am gives exactly the tested tree.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
R=/Volumes/StorSSD/mpedb-rattle
S=$R/scratch
W=$S/wlock1/work
base=$(tr -d '[:space:]' < "$R/MPEDB_COMMIT")
name=0006-macos-writer-lock-word.patch
export GIT_AUTHOR_NAME="$(git -C "$R" config user.name)" GIT_AUTHOR_EMAIL="$(git -C "$R" config user.email)"
export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME" GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"
export GIT_AUTHOR_DATE="2026-12-20T12:00:00+0100" GIT_COMMITTER_DATE="2026-12-20T12:00:00+0100"
mkdir -p "$S/tmp"
{ cat "$here/msgs/0006"; printf '\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\n'; } > "$S/tmp/msg6"
tree=$(git -C "$W" rev-parse "wlock1^{tree}")
c=$(git -C "$W" commit-tree "$tree" -p "$(git -C "$W" rev-parse series)" -F "$S/tmp/msg6")
git -C "$W" branch -f wlock1-6 "$c"
git -C "$W" format-patch -q -1 "$c" --subject-prefix="PATCH 6/6" --stdout > "$R/patches/$name"
rm -f "$S/tmp/msg6"
grep -qx "$name" "$R/patches/series" || echo "$name" >> "$R/patches/series"
chk=$S/wlock1/wt/patchcheck
git -C "$W" worktree remove --force "$chk" 2>/dev/null || true
git -C "$W" worktree add -q --detach "$chk" "$base"
git -C "$chk" apply --check "$R/patches/$name" && echo "alone ok: $name"
"$R/patches/apply.sh" --check --dir "$chk"
"$R/patches/apply.sh" --am --dir "$chk" > /dev/null
if [ "$(git -C "$chk" rev-parse 'HEAD^{tree}')" = "$(git -C "$W" rev-parse 'wlock1^{tree}')" ]; then
  echo "series 0001-0006 applied with git am == tested wlock1 tree"
else
  echo "MISMATCH: the series via git am differs from the tested wlock1 branch"; exit 1
fi
git -C "$W" worktree remove --force "$chk"
