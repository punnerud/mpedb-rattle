#!/bin/bash
# BENCH0 variant B: the same bt_search program built three ways, timed by CPU time (least of 5 runs):
#   baseline  rattle-mac/build.sh (the native --baseline arm64 generator, our stage-2 rattle)
#   llvm-O2/3 variant-b-llvm: the bootstrap compiler's `mir` step + mir2ll.py + clang (unproved)
#   rustc-O3  the same source under rustc -C opt-level=3, with a main shim
# Inputs from other runs are COPIED, never written: the variant-B study's bootstrap compiler, core's
# interface and MIR (/Volumes/StorSSD/rattle/scratch/variant-b, read only).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/../env.sh"
VB=/Volumes/StorSSD/rattle/scratch/variant-b
T=$RATTLE_SRC/tools/variant-b-llvm
W=$S/vb; mkdir -p "$W/iface" "$W/lib" "$W/bin" "$W/rt-cache"
[ -f "$W/bin/bootstrap" ] || cp "$VB/bin/bootstrap" "$W/bin/bootstrap"
for f in core.interface core.codegen-interface; do [ -f "$W/iface/$f" ] || cp "$VB/work/iface/$f" "$W/iface/"; done
[ -f "$W/lib/core.mir" ] || cp "$VB/work/lib/core.mir" "$W/lib/"
"$here/gen.sh"
cd "$W"
# 1. variant B
WORK=$W COMPILER=$W/bin/bootstrap IFACE=$W/iface "$T/mirstep.sh" btsearch.mir btsearch "$here/btsearch.rt" core
for o in O2 O3; do RT_CACHE=$W/rt-cache nice -n 10 "$T/build.sh" "llvm-$o" macos-arm64 $o lib/core.mir btsearch.mir; done
# 2. baseline
printf 'btsearch %s core\n' "$here/btsearch.rt" > btsearch.crates
nice -n 10 "$RATTLE_SRC/tools/rattle-mac/build.sh" btsearch.crates -o base --store "$RATTLE_STORE" --jobs 2 --lib none > base.log 2>&1 || { tail -20 base.log; exit 1; }
# 3. rustc
{ cat "$here/btsearch.rt" | sed 's/^fn main() -> u8 {/fn rattle_main() -> u8 {/'; echo 'fn main() { std::process::exit(rattle_main() as i32) }'; } > rs-btsearch.rs
nice -n 10 "$RUSTC" -C opt-level=3 -C target-cpu=apple-m1 --edition 2021 -A dead_code rs-btsearch.rs -o rustc-O3
# time: CPU seconds, interleaved, 5 runs; all must exit with the same status
python3 -I "$VB/bin/timeit.py" 5 "$W/base" "$W/llvm-O2" "$W/llvm-O3" "$W/rustc-O3"
