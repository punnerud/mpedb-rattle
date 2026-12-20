#!/bin/bash
# BENCH0 micro-benchmarks (parts 1, 2 and the in-page part of 4). Night rules: nice 10, short runs.
#   P class: each section in its own short process with QoS user-interactive (--p --quick), 3 times,
#            because under load macOS moves a long-running nice'd process to the E cores; every row
#            says where its batches ran, and only rows marked P belong in a P-class comparison.
#   E class: one full run with QoS background (--e), which keeps every thread on the E cores.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/env.sh"
"$here/gen-rref.sh"
cd "$here" && nice -n 10 "$CARGO" build --release -j 2 2>&1 | tail -1
bin=$CARGO_TARGET_DIR/release/bench0
out=${1:-$S/runs}; mkdir -p "$out"
for rep in 1 2 3; do
  for w in call keycode btree misc wal0 wal1 wal2; do
    nice -n 10 "$bin" "$w" --p --quick > "$out/p-$w-$rep.md" 2> "$out/p-$w-$rep.err"
  done
done
nice -n 10 "$bin" all --e > "$out/e-all.md" 2> "$out/e-all.err"
echo "results in $out"
