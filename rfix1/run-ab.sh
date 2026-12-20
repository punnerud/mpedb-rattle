#!/bin/bash
# RFIX1: base against patched, arms alternated, REPS rounds (the arm order rotates every round),
# mpedb-bench's none-class point cells and the bulk blob cell. SQLite runs once per round as the
# control group (both cell sets). Night: nice 10 + QoS background (E cores), as BENCH0.
#   run-ab.sh night|day     ARMS="base fix1 ..." REPS=5 OUT=<dir>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
R=/Volumes/StorSSD/mpedb-rattle
source "$R/bench0/env.sh"
mode=${1:-night}; REPS=${REPS:-5}
arms=(${ARMS:-base fix1 fix2 fix3 fix4 fix5 series})
case $mode in night) run=(nice -n 10 taskpolicy -c background) ;; day) run=() ;; *) exit 2 ;; esac
out=${OUT:-$S/runs/rfix1-$mode}; mkdir -p "$out"
tmpfs=${RAMDISK:-$S/media-tmpfs}; disk=$S/media-disk; mkdir -p "$tmpfs" "$disk"
bench() { # engine-binary only tag
  local b=$1 only=$2 tag=$3
  BENCH0_CELLS=point-insert,point-select,point-update BENCH0_CLASSES=none \
    ${run[@]+"${run[@]}"} "$b" --only "$only" --tmpfs "$tmpfs" --disk "$disk" \
    --out "$out/$tag.points.md" > /dev/null 2> "$out/$tag.points.err"
  BENCH0_CELLS=none BENCH0_CLASSES=none \
    ${run[@]+"${run[@]}"} "$b" --only "$only" --tmpfs "$tmpfs" --disk "$disk" --io \
    --out "$out/$tag.bulk.md" > /dev/null 2> "$out/$tag.bulk.err"
}
n=${#arms[@]}
for r in $(seq 1 "$REPS"); do
  for k in $(seq 0 $((n - 1))); do
    arm=${arms[$(( (k + r - 1) % n ))]}
    echo "$(date +%T) round $r $arm" >> "$out/progress.log"
    bench "$S/rfix1/bin/$arm/mpedb-bench" mpedb "$arm-$r"
  done
  echo "$(date +%T) round $r sqlite" >> "$out/progress.log"
  bench "$S/rfix1/bin/base/mpedb-bench" sqlite "sqlite-$r"
done
python3 -I "$here/summarize.py" "$out" > "$out/summary.md"
cat "$out/summary.md"
