#!/bin/bash
# WLOCK1: clippy + tests for a branch of scratch/wlock1/work (RFIX1's check.sh, plus the kill -9 soak).
#   check.sh <branch> [full]     WLOCK_KILL_SECS=30 for a longer soak
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/env.sh"
export CARGO_TARGET_DIR=$S/wlock1/target-test
br=$1; mode=${2:-min}
log=$S/wlock1/logs/check-$br.log
cd "$S/wlock1/work" || exit 1
git checkout -q "$br" || exit 1
: > "$log"
step() {
  local name=$1; shift
  local t0=$(date +%s)
  echo "=== [$br] $name: $*" >> "$log"
  nice -n 10 "$@" >> "$log" 2>&1
  local rc=$?
  echo "=== [$br] $name rc=$rc secs=$(( $(date +%s) - t0 ))" >> "$log"
  echo "$name rc=$rc"
}
step clippy cargo clippy -j 2 -p mpedb-types -p mpedb-core -p mpedb --all-targets -- -D warnings
step test-types cargo test -j 2 -p mpedb-types
step test-core cargo test -j 2 -p mpedb-core
step test-mpedb cargo test -j 2 -p mpedb
step wlock-kill-soak env WLOCK_KILL_SECS=${WLOCK_KILL_SECS:-30} WLOCK_KILL_WRITERS=8 cargo test -j 2 -p mpedb-core --release --test wlock_kill -- --nocapture
step fld2-fallback env MPEDB_WLOCK_FLOCK=1 cargo test -j 2 -p mpedb-core --test multiproc_attach --test wlock_kill
if [ "$mode" = full ]; then
  step clippy-ws cargo clippy -j 2 --workspace --exclude mpedb-py --all-targets -- -D warnings
  step clippy-ws-1.100 env PATH=$HOME/.rustup/toolchains/1.100.0-aarch64-apple-darwin/bin:$PATH cargo clippy -j 2 --workspace --exclude mpedb-py --all-targets -- -D warnings
  step clippy-redis cargo clippy -j 2 --manifest-path crates/mpedb-redis/Cargo.toml --all-targets -- -D warnings
  step test-cli cargo test -j 2 -p mpedb-cli
  step test-mirror cargo test -j 2 -p mpedb-mirror
  step test-proc cargo test -j 2 -p mpedb-proc
  step test-testkit cargo test -j 2 -p mpedb-testkit
  step test-redis cargo test -j 2 --manifest-path crates/mpedb-redis/Cargo.toml
fi
grep "^=== .* rc=" "$log"
