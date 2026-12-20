#!/bin/bash
# WLOCK1: release builds of one arm (a branch of scratch/wlock1/work) for the benchmarks:
# mpedb-bench with bench0/mpedb-bench-cells.patch on top (cell filter + core sample, no measurement
# change), and the mpedb CLI (`mpedb stress --mode incr`, the multi-process contention cell).
# Same toolchain as BENCH0/RFIX1 (bench0/env.sh: Homebrew rustc 1.97.1, thin LTO), -j 2, nice 10.
#   build-arm.sh <branch> [<branch> ...]
set -euo pipefail
R=/Volumes/StorSSD/mpedb-rattle
source "$R/bench0/env.sh"
W=$S/wlock1/work
for arm in "$@"; do
  wt=$S/wlock1/wt/$arm
  if [ ! -d "$wt" ]; then
    git -C "$W" worktree add -q --detach "$wt" "$arm"
    git -C "$wt" apply "$R/bench0/mpedb-bench-cells.patch"
  else
    git -C "$wt" checkout -q -- . && git -C "$wt" checkout -q --detach "$arm" && git -C "$wt" apply "$R/bench0/mpedb-bench-cells.patch"
  fi
  echo "== $arm $(git -C "$wt" rev-parse --short HEAD)"
  export CARGO_TARGET_DIR=$S/wlock1/target-bench
  (cd "$wt" && nice -n 10 "$CARGO" build --release -j 2 --manifest-path crates/mpedb-bench/Cargo.toml) \
    > "$S/wlock1/logs/build-bench-$arm.log" 2>&1
  mkdir -p "$S/wlock1/bin/$arm"
  cp "$CARGO_TARGET_DIR/release/mpedb-bench" "$S/wlock1/bin/$arm/mpedb-bench"
  export CARGO_TARGET_DIR=$S/wlock1/target-cli
  (cd "$wt" && nice -n 10 "$CARGO" build --release -j 2 -p mpedb-cli) > "$S/wlock1/logs/build-cli-$arm.log" 2>&1
  cp "$CARGO_TARGET_DIR/release/mpedb" "$S/wlock1/bin/$arm/mpedb"
  shasum -a 256 "$S/wlock1/bin/$arm/mpedb-bench" "$S/wlock1/bin/$arm/mpedb" | cut -c1-16
done
