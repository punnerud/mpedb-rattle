#!/bin/bash
# WLOCK1 step 2: where the time goes in the write cells, BENCH0's method (`sample` attached to one
# mpedb-bench process per cell, 1 ms interval, for the whole run), night mode (nice 10, QoS
# background: E cores), media under scratch/.
#   profile.sh <mpedb-bench binary> <out dir> [cells]   cells default: point-insert point-update contended-writes
set -euo pipefail
B=$1; out=$2; shift 2
cells=${*:-point-insert point-update contended-writes}
S=/Volumes/StorSSD/mpedb-rattle/scratch
export TMPDIR=$S/tmp
mkdir -p "$out" "$S/media-tmpfs" "$S/media-disk"
for cell in $cells; do
  BENCH0_CELLS=$cell BENCH0_CLASSES=none nice -n 10 taskpolicy -c background "$B" --only mpedb \
    --tmpfs "$S/media-tmpfs" --disk "$S/media-disk" --out "$out/prof-$cell.md" \
    > "$out/prof-$cell.txt" 2> "$out/prof-$cell.err" &
  pid=$!
  until ps -p "$pid" -o comm= | grep -q mpedb-bench; do sleep 0.05; done
  /usr/bin/sample "$pid" 60 1 -mayDie -file "$out/prof-$cell.sample.txt" > /dev/null 2>&1 || true
  wait "$pid" || true
done
