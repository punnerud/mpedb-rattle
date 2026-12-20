#!/bin/bash
# WLOCK2: clippy and tests of scratch/wlock2/work (patches 0001-0007). One job at a time, E cores.
#   check.sh          mpedb-types, mpedb-core, mpedb; the kill soak; the flock fallback
#   check.sh full     also the workspace and every other crate's tests (later, when the CPU is free)
#   WLOCK_KILL_SECS (default 10), WLOCK_KILL_WRITERS (default 6)
set -uo pipefail
source "$(cd "$(dirname "$0")" && pwd)/env.sh"
export CARGO_TARGET_DIR=$S/wlock2/target-test
log=$S/wlock2/logs/check-${1:-small}.log
cd "$S/wlock2/work" || exit 1
: > "$log"; bad=0
step() {
  local name=$1 t0 rc; shift; t0=$(date +%s)
  echo "=== $name: $*" >> "$log"
  quiet "$@" >> "$log" 2>&1; rc=$?; [ $rc = 0 ] || bad=1
  echo "=== $name rc=$rc secs=$(( $(date +%s) - t0 ))" | tee -a "$log"
}
soak=(env WLOCK_KILL_SECS=${WLOCK_KILL_SECS:-10} WLOCK_KILL_WRITERS=${WLOCK_KILL_WRITERS:-6})
step clippy cargo clippy -j 2 -p mpedb-types -p mpedb-core -p mpedb --all-targets -- -D warnings
step test-types cargo test -j 2 -p mpedb-types -- --test-threads 2
step test-core cargo test -j 2 -p mpedb-core -- --test-threads 2
step kill-soak "${soak[@]}" cargo test -j 2 -p mpedb-core --test wlock_kill -- --nocapture --test-threads 1
step flock-fallback env MPEDB_WLOCK_FLOCK=1 cargo test -j 2 -p mpedb-core --test multiproc_attach --test wlock_kill -- --test-threads 1
step test-mpedb cargo test -j 2 -p mpedb -- --test-threads 2
if [ "${1:-}" = full ]; then
  step clippy-ws cargo clippy -j 2 --workspace --exclude mpedb-py --all-targets -- -D warnings
  for c in cli mirror proc testkit; do step test-$c cargo test -j 2 -p mpedb-$c -- --test-threads 2; done
  step test-redis cargo test -j 2 --manifest-path crates/mpedb-redis/Cargo.toml -- --test-threads 2
fi
grep -hE "^test result|^wlock_kill|wlock_kill \(" "$log"
exit $bad
