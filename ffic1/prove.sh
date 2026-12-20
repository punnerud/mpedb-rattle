#!/bin/bash
# Prove the Rattle crate `kc` (on core) for aarch64-macos, without a verdict (see docs/FFIC1.md §3).
# usage: ffic1/prove.sh [CRATE_DIR] [WORK]   (defaults: ffic1/rattle/kc, scratch/ffic1/prove)
set -euo pipefail
. "$(dirname "$0")/env.sh"
crate=${1:-$F/rattle/kc}
work=${2:-$S/prove}
rm -rf "$work"; mkdir -p "$work"
start=$(date +%s)
nice -n 10 "$PROVE" --threads 2 --prove-only --work "$work" --output "$work/kc" "kc=$crate,core"
status=$?
echo "prove.sh: exit $status in $(( $(date +%s) - start )) s"
