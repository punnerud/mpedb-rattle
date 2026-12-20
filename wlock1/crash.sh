#!/bin/bash
# WLOCK1: mpedb's macOS CI crash harnesses (RFIX1's crash.sh: the short set of
# .github/workflows/macos.yml) against a debug mpedb-cli built from one arm's tree, plus the long-haul
# differential against the bundled sqlite3.   crash.sh <arm>   (arm: a tree under scratch/wlock1/wt)
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/env.sh"
arm=${1:-wlock1}
export CARGO_TARGET_DIR=$S/wlock1/target-crash
wt=$S/wlock1/wt/$arm
log=$S/wlock1/logs/crash-$arm.log
: > "$log"
(cd "$wt" && nice -n 10 cargo build -j ${J:-2} -p mpedb-cli) >> "$log" 2>&1 || { echo "build failed"; exit 1; }
B=$CARGO_TARGET_DIR/debug/mpedb
run() {
  local d; d=$(mktemp -d "$S/tmp/crash.XXXXXX")
  local t0=$(date +%s)
  echo "--- $*" >> "$log"
  nice -n 10 taskpolicy -b "$B" "$@" --dir "$d" >> "$log" 2>&1
  local rc=$?
  echo "--- rc=$rc secs=$(( $(date +%s) - t0 )) : $*" >> "$log"
  echo "rc=$rc $*"
  rm -rf "$d"
}
run crash --waves 3 --children 4
run stress --workers 4 --secs 8 --mode mixed
run stress --workers 8 --secs 8 --mode incr
run powerloss --rounds 3 --workers 2 --durability wal
run powerloss --rounds 2 --workers 2 --durability async
run queue-collide --secs 8
run mirror-collide --mode pull --writers 2 --secs 8
run collide --writers 4 --total 400 --drop-rate 0 --durability commit
run collide --writers 4 --total 400 --durability wal
d=$(mktemp -d "$S/tmp/crash.XXXXXX"); echo "--- tier crash" >> "$log"
nice -n 10 taskpolicy -b "$B" tier crash --dir "$d" --waves 2 >> "$log" 2>&1; echo "rc=$? tier crash --waves 2"; rm -rf "$d"
# differential vs the bundled sqlite3: the default battery printed, then the 2000-program long haul
cd "$wt"
nice -n 10 cargo test -j ${J:-2} -p mpedb-testkit --release --test differential -- --nocapture --include-ignored differential_ three_way_100 \
  >> "$log" 2>&1; echo "rc=$? differential (release, 200 + 2000 programs, three_way_100)"
