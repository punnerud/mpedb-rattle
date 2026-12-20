#!/bin/bash
# RFIX1: build mpedb-bench (release, the workspace's thin LTO) for each arm: the pinned commit,
# each patch alone, and the series, each with bench0/mpedb-bench-cells.patch on top (cell filter
# + P/E core sample; changes no measurement). Same toolchain as BENCH0 (bench0/env.sh).
set -euo pipefail
R=/Volumes/StorSSD/mpedb-rattle
source "$R/bench0/env.sh"
export CARGO_TARGET_DIR=$S/rfix1/target-bench
W=$S/rfix1/work
arms=${ARMS:-"base fix1 fix2 fix3 fix4 fix5 series"}
for arm in $arms; do
  wt=$S/rfix1/wt/$arm
  if [ ! -d "$wt" ]; then
    git -C "$W" worktree add -q --detach "$wt" "$arm"
    git -C "$wt" apply "$R/bench0/mpedb-bench-cells.patch"
  fi
  echo "== $arm $(git -C "$wt" rev-parse --short HEAD)"
  (cd "$wt" && nice -n 10 "$CARGO" build --release -j 2 --manifest-path crates/mpedb-bench/Cargo.toml) \
    > "$S/rfix1/logs/build-bench-$arm.log" 2>&1
  mkdir -p "$S/rfix1/bin/$arm"
  cp "$CARGO_TARGET_DIR/release/mpedb-bench" "$S/rfix1/bin/$arm/mpedb-bench"
  shasum -a 256 "$S/rfix1/bin/$arm/mpedb-bench" | cut -c1-16
done
