#!/bin/bash
# RFIX1: clippy + tests for one branch of scratch/rfix1/work. Usage: check.sh <branch> [full]
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/env.sh"
export CARGO_TARGET_DIR=$S/rfix1/target-test
br=$1; mode=${2:-min}
log=$S/rfix1/logs/check-$br.log
cd "$S/rfix1/work" || exit 1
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
