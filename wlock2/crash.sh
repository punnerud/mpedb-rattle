#!/bin/bash
# WLOCK2: mpedb's macOS CI crash harnesses (the set of wlock1/crash.sh) on a debug mpedb built from
# scratch/wlock2/work, one after the other on the E cores.
#   crash.sh          small: fewer waves and seconds
#   crash.sh full     the sizes of wlock1/crash.sh, and the long differential against sqlite3
set -uo pipefail
source "$(cd "$(dirname "$0")" && pwd)/env.sh"
export CARGO_TARGET_DIR=$S/wlock2/target-test
log=$S/wlock2/logs/crash-${1:-small}.log
: > "$log"; bad=0
if [ "${1:-}" = full ]; then W=3 T=8 N=400; else W=2 T=3 N=120; fi
cd "$S/wlock2/work" || exit 1
quiet cargo build -j 2 -p mpedb-cli >> "$log" 2>&1 || { echo "build failed"; tail "$log"; exit 1; }
B=$CARGO_TARGET_DIR/debug/mpedb
run() {
  local d rc t0; d=$(mktemp -d "$S/wlock2/tmp/crash.XXXXXX"); t0=$(date +%s)
  echo "--- $*" >> "$log"
  quiet "$B" "$@" --dir "$d" >> "$log" 2>&1; rc=$?; [ $rc = 0 ] || bad=1
  echo "--- rc=$rc secs=$(( $(date +%s) - t0 )) : $*" | tee -a "$log"
  rm -rf "$d"
}
run crash --waves $W --children 4
run stress --workers 4 --secs $T --mode mixed
run stress --workers 8 --secs $T --mode incr
run stress --workers 8 --secs $T --mode incr --durability wal
run powerloss --rounds $W --workers 2 --durability wal
run powerloss --rounds $W --workers 2 --durability async
run queue-collide --secs $T
run mirror-collide --mode pull --writers 2 --secs $T
run collide --writers 4 --total $N --drop-rate 0 --durability commit
run collide --writers 4 --total $N --durability wal
run tier crash --waves $W
if [ "${1:-}" = full ]; then
  quiet cargo test -j 2 -p mpedb-testkit --release --test differential -- --nocapture --include-ignored \
    --test-threads 1 differential_ three_way_100 >> "$log" 2>&1; rc=$?; [ $rc = 0 ] || bad=1
  echo "--- rc=$rc differential" | tee -a "$log"
fi
exit $bad
