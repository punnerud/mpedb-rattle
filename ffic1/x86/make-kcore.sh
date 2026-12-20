#!/bin/bash
# Make kcore (in DIR, default scratch/ffic1/x86/kcore) from ffic1/rattle/kc: the same crate with its
# exports turned into plain `pub fn`s, for a verdict (which refuses `extern "C" fn`).
set -euo pipefail
F=$(cd "$(dirname "$0")/.." && pwd)
D=${1:-/Volumes/StorSSD/mpedb-rattle/scratch/ffic1/x86/kcore}
rm -rf "$D"; mkdir -p "$(dirname "$D")"; cp -R "$F/rattle/kc" "$D"
python3 -I - "$D/src/lib.rt" <<'PY'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
for f in ("kc_decode", "kc_roundtrip"):
    old = f'#[unsafe(no_mangle)]\npub extern "C" fn {f}('
    assert old in s, f
    s = s.replace(old, f"pub fn {f}(")
open(p, "w", encoding="utf-8").write(s)
PY
# the crate is called kcore here, so its lemmas import kcore's specs
sed -i '' 's/Rattle\.kc\.specs/Rattle.kcore.specs/g' "$D"/lemmas/*.antt
grep -c 'extern "C" fn' "$D/src/lib.rt" || true
