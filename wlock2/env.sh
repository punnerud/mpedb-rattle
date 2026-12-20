# WLOCK2 build/test env: RFIX1's toolchain, with its own work copy, targets and test dir.
# Every job runs through `quiet`: E cores, low priority. One job at a time, -j 2.
R=$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)
source "$R/rfix1/env.sh"
export MPEDB_TEST_DIR=$S/wlock2/testdir
mkdir -p "$MPEDB_TEST_DIR" "$S/wlock2/logs" "$S/wlock2/bin" "$S/wlock2/tmp"
if [ -n "${MPEDB_RATTLE_CI:-}" ]; then quiet() { "$@"; }; else quiet() { nice -n 10 taskpolicy -b "$@"; }; fi
