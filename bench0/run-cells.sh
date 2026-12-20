#!/bin/bash
# BENCH0 part 3: the head-to-head cells mpedb vs SQLite only, from mpedb-bench (patched copy, see
# mpedb-bench-cells.patch: a cell filter and a P/E core sample in the point loop), plus a `sample`
# profile of mpedb in each cell.
#
#   run-cells.sh night   nice 10, QoS background (E cores only), media under scratch/  (what BENCH0 ran)
#   run-cells.sh day     no nice, default QoS, --tmpfs on a RAM disk if RAMDISK=/Volumes/<ramdisk> is
#                        set (as mpedb's own RESULTS-macos file did), else under scratch/
#
# Point cells: none-class only (the commit-class ones are F_FULLFSYNC-bound, 3-7 ms per op on this SSD,
# per mpedb's own RESULTS file). Bulk: the none-class `--io` blob cell (256 MiB of 4 KiB values).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/env.sh"
mode=${1:-night}
W=$S/mpedb-work
B=$S/target-bench/release/mpedb-bench
if [ ! -x "$B" ]; then
  [ -d "$W" ] || { cp -Rc "$B0_ROOT/upstream" "$W"; git -C "$W" apply "$here/mpedb-bench-cells.patch"; }
  (cd "$W" && CARGO_TARGET_DIR=$S/target-bench nice -n 10 "$CARGO" build --release -j 2 --manifest-path crates/mpedb-bench/Cargo.toml)
fi
out=$S/runs/cells-$mode; mkdir -p "$out"
tmpfs=${RAMDISK:-$S/media-tmpfs}; disk=$S/media-disk; mkdir -p "$tmpfs" "$disk"
case $mode in
  night) run=(nice -n 10 taskpolicy -c background) ;;
  day)   run=() ;;
  *) echo "usage: run-cells.sh night|day" >&2; exit 2 ;;
esac
common=(--only mpedb,sqlite --tmpfs "$tmpfs" --disk "$disk")
if [ "${PROFILE_ONLY:-0}" != 1 ]; then
# 1. the three point cells, both engines, one process (the control group shares the run)
BENCH0_CELLS=point-insert,point-select,point-update BENCH0_CLASSES=none \
  ${run[@]+"${run[@]}"} "$B" "${common[@]}" --out "$out/points.md" > "$out/points.txt" 2> "$out/points.err"
# 2. the bulk blob cell, none-class
BENCH0_CELLS=none BENCH0_CLASSES=none \
  ${run[@]+"${run[@]}"} "$B" "${common[@]}" --io --out "$out/bulk.md" > "$out/bulk.txt" 2> "$out/bulk.err"
fi
# 3. profiles: mpedb alone, one cell per process, `sample` attached for the whole run (1 ms)
for cell in point-insert point-select point-update bulk; do
  if [ $cell = bulk ]; then env=(BENCH0_CELLS=none BENCH0_CLASSES=none); extra=(--io); eng=mpedb
  else env=(BENCH0_CELLS=$cell BENCH0_CLASSES=none); extra=(); eng=mpedb; fi
  env "${env[@]}" ${run[@]+"${run[@]}"} "$B" --only $eng --tmpfs "$tmpfs" --disk "$disk" ${extra[@]+"${extra[@]}"} \
    --out "$out/prof-$cell.md" > "$out/prof-$cell.txt" 2> "$out/prof-$cell.err" &
  pid=$!
  # wait for the exec chain (env, nice, taskpolicy) to reach the bench: sampling a pid before its
  # last exec yields an empty call graph
  until ps -p "$pid" -o comm= | grep -q mpedb-bench; do sleep 0.05; done
  /usr/bin/sample "$pid" 60 1 -mayDie -file "$out/prof-$cell.sample.txt" > /dev/null 2>&1 || true
  wait "$pid" || true
done
echo "results in $out"
