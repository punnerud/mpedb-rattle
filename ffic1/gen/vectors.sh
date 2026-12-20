#!/bin/bash
# Regenerate ffic1/rattle/kc/lemmas/Vectors.antt from the Rust mirror. usage: gen/vectors.sh [FFIC1_DIR]
set -euo pipefail
F=${1:-$(cd "$(dirname "$0")/.." && pwd)}
# a folder of its own: rustc names its object files after the output, so two runs would collide
d=$(mktemp -d "${TMPDIR:-/tmp}/ffic1-vectors.XXXXXX")
trap 'rm -rf "$d"' EXIT
out=$d/vectors
/opt/homebrew/bin/rustc -O --edition 2021 -o "$out" "$F/gen/vectors_main.rs"
"$out" | python3 -I "$F/gen/vectors.py" > "$F/rattle/kc/lemmas/Vectors.antt"
grep -c '^pub v' "$F/rattle/kc/lemmas/Vectors.antt"
