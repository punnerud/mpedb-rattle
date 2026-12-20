#!/bin/bash
# WLOCK1 step 2, multi-process: `sample` one writer child of `mpedb stress --mode incr --durability
# none --workers N` for its whole run (1 ms interval), night mode (nice 10, QoS background).
#   profile-mp.sh <mpedb binary> <out dir> <N> [secs]
set -euo pipefail
B=$1; out=$2; n=$3; secs=${4:-8}
S=/Volumes/StorSSD/mpedb-rattle/scratch
export TMPDIR=$S/tmp
mkdir -p "$out" "$S/media-tmpfs"
d=$(mktemp -d "$S/media-tmpfs/wlock1-prof.XXXXXX")
nice -n 10 taskpolicy -c background "$B" stress --mode incr --durability none --workers "$n" --secs "$secs" \
  --dir "$d" > "$out/prof-mp$n.txt" 2>&1 &
pid=$!
kid=
until [ -n "$kid" ]; do kid=$(pgrep -P "$pid" | head -1 || true); sleep 0.02; done
/usr/bin/sample "$kid" $((secs + 2)) 1 -mayDie -file "$out/prof-mp$n.sample.txt" > /dev/null 2>&1 || true
wait "$pid" || true
rm -rf "$d"
