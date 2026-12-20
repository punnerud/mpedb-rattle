#!/bin/bash
# WLOCK2: the final comparison. Run it when the machine is free; it refuses while it is busy.
#
#   wlock2/bench/build.sh && wlock2/bench/final.sh
#
# N writer processes, each incrementing a random one of 64 counters per transaction for SECS seconds,
# durability none (SQLite: journal_mode=MEMORY, synchronous=OFF), on the same directory as WLOCK1's
# runs. Arms: flock, 0006, 0007, SQLite. Every round runs every arm at every N, in an order that
# rotates, so drift hits all arms alike and ratios are paired by round.
#   REPS=15 SECS=5 NS="1 2 4 8 16" ARMS="flock 0006 0007 sqlite" OUT=<dir> MODE=day|night
#   final.sh --smoke   2 rounds, 0.. only to see that everything runs: SECS=1 NS="1 4", E cores, no
#                      load check. Its numbers mean nothing and the summary says so.
# MODE=day (default): P cores, no nice. night: nice 10, QoS background (E cores).
# Time: REPS * #NS * #ARMS * (SECS + ~1) s: 15 * 5 * 4 * 6 s = 30 minutes.
set -euo pipefail
source "$(cd "$(dirname "$0")/.." && pwd)/env.sh"
W=$S/wlock2
smoke=0; [ "${1:-}" = --smoke ] && smoke=1
if [ $smoke = 1 ]; then REPS=${REPS:-2} SECS=${SECS:-1} NS=${NS:-1 4} MODE=${MODE:-night}; fi
REPS=${REPS:-15} SECS=${SECS:-5} NS=${NS:-1 2 4 8 16} MODE=${MODE:-day}
read -r -a arms <<< "${ARMS:-flock 0006 0007 sqlite}"
OUT=${OUT:-$S/runs/wlock2-$([ $smoke = 1 ] && echo smoke || echo "$MODE")}
case $MODE in day) run=() ;; night) run=(nice -n 10 taskpolicy -c background) ;; *) echo "MODE=day|night" >&2; exit 2 ;; esac
for a in "${arms[@]}"; do
  [ "$a" = sqlite ] && b=$W/bin/sqlite-incr || b=$W/bin/$a/mpedb
  [ -x "$b" ] || { echo "missing $b: run wlock2/bench/build.sh" >&2; exit 1; }
done
load() { sysctl -n vm.loadavg | awk '{print $2}'; }
if [ $smoke = 0 ]; then
  awk -v l="$(load)" -v m="${MAXLOAD:-1.5}" 'BEGIN{exit !(l > m)}' \
    && { echo "load $(load) > ${MAXLOAD:-1.5}: other jobs are running, so the numbers would be wrong (MAXLOAD=... to override)" >&2; exit 1; }
  [ -n "${MPEDB_RATTLE_CI:-}" ] || pmset -g batt | grep -q "AC Power" || { echo "on battery: not comparable" >&2; exit 1; }
fi
[ -e "$OUT/runs.jsonl" ] && { echo "$OUT already has runs: move it, or set OUT" >&2; exit 1; }
mkdir -p "$OUT"
tmpfs=${RAMDISK:-$S/media-tmpfs}; mkdir -p "$tmpfs"
{ echo "smoke=$smoke mode=$MODE reps=$REPS secs=$SECS ns=$NS arms=${arms[*]}"; sw_vers -productVersion; sysctl -n machdep.cpu.brand_string
  for a in "${arms[@]}"; do [ "$a" = sqlite ] && b=$W/bin/sqlite-incr || b=$W/bin/$a/mpedb; echo "$a $(shasum -a 256 "$b" | cut -c1-16)"; done; } > "$OUT/setup.txt"
k=${#arms[@]}
for r in $(seq 1 "$REPS"); do
  for n in $NS; do
    for j in $(seq 0 $((k - 1))); do
      arm=${arms[$(( (j + r - 1) % k ))]}
      d=$(mktemp -d "$tmpfs/wlock2.XXXXXX"); mkdir "$d/lat" "$d/db"
      cmd=("$W/bin/sqlite-incr"); [ "$arm" = sqlite ] || cmd=("$W/bin/$arm/mpedb" stress --mode incr --durability none)
      l=$(load); rc=0
      WLOCK2_LAT_DIR=$d/lat ${run[@]+"${run[@]}"} "${cmd[@]}" --dir "$d/db" --workers "$n" --secs "$SECS" \
        > "$OUT/$arm-$n-$r.txt" 2>&1 || rc=$?
      python3 -I "$R/wlock2/bench/reduce.py" "$arm" "$n" "$r" "$rc" "$l" "$OUT/$arm-$n-$r.txt" "$d/lat" >> "$OUT/runs.jsonl"
      rm -rf "$d"
    done
  done
  echo "$(date +%T) round $r of $REPS done"
done
python3 -I "$R/wlock2/bench/summarize.py" "$OUT" | tee "$OUT/summary.md"
