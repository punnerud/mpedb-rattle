#!/bin/bash
# Run every FFIC1 Kani harness, one CBMC at a time, with a time limit each; print one line each.
# usage: ffic1/kani/run.sh [LOGDIR]
set -uo pipefail
cd "$(dirname "$0")"
. /Volumes/StorSSD/mpedb-rattle/scratch/tools/env.sh
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-/Volumes/StorSSD/mpedb-rattle/scratch/ffic1/target-kani}
logs=${1:-/Volumes/StorSSD/mpedb-rattle/scratch/ffic1/kani}
mkdir -p "$logs"
harnesses="obligations::obligation_mpedb_kc_encode"
for p in kc_decode_contract_is_mpedb_decode_value rust_caller_meets_kc_roundtrip_requires \
    mpedb_encode_then_decode_is_identity mpedb_encode_preserves_order; do
  for c in int timestamp date time boolean; do harnesses="$harnesses props::$p::$c"; done
done
for h in $harnesses; do
  log=$logs/${h//::/-}.log
  start=$(date +%s)
  timeout 1800 nice -n 10 cargo-kani -Z stubbing --output-format terse --harness "$h" --exact > "$log" 2>&1
  rc=$?
  echo "$h: exit $rc, $(( $(date +%s) - start )) s wall; $(grep -E 'failed \(' "$log" | tr -d '*' | xargs); $(grep 'Verification Time' "$log")"
done
