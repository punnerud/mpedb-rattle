#!/bin/bash
# WLOCK1: series (RFIX1's five patches) against series + 0006 (the lock word), arms alternated, the
# order rotating every round, SQLite once per round as the control group. Two parts:
#   points: mpedb-bench's none-class point-insert, point-update and contended-writes (4 threads)
#   mp:     multi-process contention, `mpedb stress --mode incr --durability none` at N = 1 4 16 64
#           writer processes, against wlock1/bench/sqlite-incr in the same shape
# Night: nice 10 + QoS background (E cores), as BENCH0/RFIX1. Day: P cores, no nice.
#   run-ab.sh night|day [points|mp|both]   REPS=15 SECS=5 NS="1 4 16 64" OUT=<dir>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
R=/Volumes/StorSSD/mpedb-rattle
source "$R/bench0/env.sh"
mode=${1:-night}; part=${2:-both}; REPS=${REPS:-15}; SECS=${SECS:-5}; NS=${NS:-1 4 16 64}
arms=(series wlock1)
case $mode in night) run=(nice -n 10 taskpolicy -c background) ;; day) run=() ;; *) exit 2 ;; esac
out=${OUT:-$S/runs/wlock1-$mode}; mkdir -p "$out"
tmpfs=${RAMDISK:-$S/media-tmpfs}; disk=$S/media-disk; mkdir -p "$tmpfs" "$disk"
bin=$S/wlock1/bin
sq=$S/wlock1/bin/sqlite-incr
points() { # engine-binary only tag
  BENCH0_CELLS=point-insert,point-update,contended-writes BENCH0_CLASSES=none \
    ${run[@]+"${run[@]}"} "$1" --only "$2" --tmpfs "$tmpfs" --disk "$disk" \
    --out "$out/$3.points.md" > /dev/null 2> "$out/$3.points.err"
}
mp() { # tag n cmd...
  local tag=$1 n=$2; shift 2
  local d; d=$(mktemp -d "$tmpfs/wlock1-mp.XXXXXX")
  ${run[@]+"${run[@]}"} "$@" --dir "$d" --workers "$n" --secs "$SECS" > "$out/$tag.mp$n.txt" 2>&1 || echo "rc=$?" >> "$out/$tag.mp$n.txt"
  rm -rf "$d"
}
n=${#arms[@]}
for r in $(seq 1 "$REPS"); do
  if [ "$part" != mp ]; then
    for k in $(seq 0 $((n - 1))); do
      arm=${arms[$(( (k + r - 1) % n ))]}
      echo "$(date +%T) round $r points $arm" >> "$out/progress.log"
      points "$bin/$arm/mpedb-bench" mpedb "$arm-$r"
    done
    echo "$(date +%T) round $r points sqlite" >> "$out/progress.log"
    points "$bin/series/mpedb-bench" sqlite "sqlite-$r"
  fi
  if [ "$part" != points ]; then
    for w in $NS; do
      for k in $(seq 0 $((n - 1))); do
        arm=${arms[$(( (k + r - 1) % n ))]}
        echo "$(date +%T) round $r mp$w $arm" >> "$out/progress.log"
        mp "$arm-$r" "$w" "$bin/$arm/mpedb" stress --mode incr --durability none
      done
      echo "$(date +%T) round $r mp$w sqlite" >> "$out/progress.log"
      mp "sqlite-$r" "$w" "$sq"
    done
  fi
done
python3 -I "$here/summarize.py" "$out" > "$out/summary.md"
cat "$out/summary.md"
