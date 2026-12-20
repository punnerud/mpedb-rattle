#!/bin/bash
# WLOCK2: release builds for the final comparison. Three mpedb arms, the same stress-lat.patch on each
# (latencies written out; no change to what is timed), and the SQLite control. -j 2, E cores.
#   flock   0001-0005         the sidecar flock per transaction
#   0006    0001-0006         the lock word
#   0007    0001-0007         the lock word and the queue; built from the patch file in patches/
set -euo pipefail
source "$(cd "$(dirname "$0")/.." && pwd)/env.sh"
source "$R/bench0/env.sh"   # BENCH0's release toolchain
W=$S/wlock2
commit=$(tr -d '[:space:]' < "$R/MPEDB_COMMIT")
series=(); while read -r p; do case $p in ''|'#'*) ;; *) series+=("$R/patches/$p") ;; esac; done < "$R/patches/series"
export CARGO_TARGET_DIR=$W/target-bench
for arm in ${ARMS:-flock 0006 0007}; do
  case $arm in flock) n=5 ;; 0006) n=6 ;; 0007) n=7 ;; *) echo "unknown arm $arm" >&2; exit 2 ;; esac
  [ ${#series[@]} -ge "$n" ] || { echo "patches/series has only ${#series[@]} patches" >&2; exit 1; }
  # one tree for all arms, so that cargo rebuilds only what differs
  wt=$W/wt/bench
  [ -d "$wt" ] || git -C "$W/work" worktree add -q --detach "$wt" "$commit"
  git -C "$wt" checkout -q -f --detach "$commit" && git -C "$wt" clean -qfd
  git -C "$wt" apply "${series[@]:0:$n}"
  git -C "$wt" apply "$R/wlock2/bench/stress-lat.patch"
  (cd "$wt" && quiet "$CARGO" build --release -j "${JOBS:-2}" -p mpedb-cli) > "$W/logs/build-bench-$arm.log" 2>&1 \
    || { tail -20 "$W/logs/build-bench-$arm.log" >&2; exit 1; }
  mkdir -p "$W/bin/$arm" && cp "$CARGO_TARGET_DIR/release/mpedb" "$W/bin/$arm/mpedb"
  echo "$arm $(shasum -a 256 "$W/bin/$arm/mpedb" | cut -c1-16)"
done
export CARGO_TARGET_DIR=$W/target-sqlite
net=--offline; [ -z "${MPEDB_RATTLE_CI:-}" ] || net=--locked   # CI fetches the crates, at Cargo.lock's versions
(cd "$R/wlock2/bench/sqlite-incr" && quiet "$CARGO" build --release "$net" -j "${JOBS:-2}") > "$W/logs/build-bench-sqlite.log" 2>&1 \
  || { tail -20 "$W/logs/build-bench-sqlite.log" >&2; exit 1; }
cp "$CARGO_TARGET_DIR/release/sqlite-incr" "$W/bin/sqlite-incr"
echo "sqlite $(shasum -a 256 "$W/bin/sqlite-incr" | cut -c1-16)"
