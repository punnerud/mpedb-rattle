#!/bin/bash
# WLOCK2: export scratch/wlock2/work (its working tree against patch 0006's tree) as
# patches/0007-macos-writer-lock-queue.patch, in mail form but without making any commit, then check:
# it applies on 0006, and the whole series gives exactly the tested tree (Cargo.lock aside: mpedb ignores it).
set -euo pipefail
source "$(cd "$(dirname "$0")" && pwd)/env.sh"
W=$S/wlock2/work
name=0007-macos-writer-lock-queue.patch
out=$R/patches/$name
base=$(tr -d '[:space:]' < "$R/MPEDB_COMMIT")
git -C "$W" add -N .
{
  echo "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001"
  echo "From: mpedb-rattle WLOCK2 <wlock2@localhost>"
  echo "Date: Sun, 20 Dec 2026 20:00:00 +0100"
  echo "Subject: [PATCH 7/7] $(head -1 "$R/wlock2/msgs/0007")"
  echo
  tail -n +3 "$R/wlock2/msgs/0007"
  echo; echo "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"; echo "---"
  git -C "$W" diff --stat HEAD; echo
  git -C "$W" diff HEAD
  echo "-- "; echo "wlock2"
} > "$out"
grep -qx "$name" "$R/patches/series" || echo "$name" >> "$R/patches/series"
chk=$S/wlock2/wt/check
git -C "$W" worktree remove --force "$chk" 2>/dev/null || true
git -C "$W" worktree add -q --detach "$chk" "$base"
"$R/patches/apply.sh" --check --dir "$chk" 0006-macos-writer-lock-word.patch "$name"
"$R/patches/apply.sh" --dir "$chk" > /dev/null
if diff -r -x .git -x target -x Cargo.lock "$chk" "$W" > /dev/null; then echo "0001-0007 applied == the tested tree"
else echo "MISMATCH: the series differs from scratch/wlock2/work"; diff -rq -x .git -x target -x Cargo.lock "$chk" "$W" | head; exit 1; fi
git -C "$W" worktree remove --force "$chk"
for p in 0001 0002 0003 0004 0005 0006; do git -C "$R" diff --quiet -- patches/$p-*.patch || { echo "$p changed!"; exit 1; }; done
wc -l "$out"
