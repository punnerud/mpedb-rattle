#!/bin/bash
# BENCH0 part 4: what removing checks (or redundant work) would buy, end to end, in mpedb-bench's
# none-class point cells. One binary (mpedb-nochecks.patch on top of mpedb-bench-cells.patch), arms
# chosen by environment variables read once per process, arms alternated, REPS rounds:
#   base                 as shipped
#   BENCH0_TRUST_PAGES   check_node passes; key_at skips value validation and bounds checks
#   BENCH0_CHEAP_RECHECK claim_and_pin's recheck reads the two raw txn ids instead of a 2nd
#                        checksum-validated newest_meta (2 of the 6 meta xxh3 per read)
#   BENCH0_COW_ONECOPY   cow: no zero-fill, one copy instead of memset + two copies
#   BENCH0_CACHE_ENV     SP_TRACE read once instead of getenv per tree_root/set_tree_root
#   all                  all four
# SQLite runs once per round as the control group. Night: nice 10 + QoS background (E cores).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/env.sh"
W=$S/mpedb-nochk
B=$S/target-bench-nochk/release/mpedb-bench
if [ ! -x "$B" ]; then
  [ -d "$W" ] || { cp -Rc "$B0_ROOT/upstream" "$W"; git -C "$W" apply "$here/mpedb-bench-cells.patch" "$here/mpedb-nochecks.patch"; }
  (cd "$W" && CARGO_TARGET_DIR=$S/target-bench-nochk nice -n 10 "$CARGO" build --release -j 2 --manifest-path crates/mpedb-bench/Cargo.toml)
fi
mode=${1:-night}; REPS=${REPS:-3}
case $mode in night) run=(nice -n 10 taskpolicy -c background) ;; day) run=() ;; esac
out=$S/runs/nochecks-$mode; mkdir -p "$out" "$S/media-tmpfs" "$S/media-disk"
arms="base BENCH0_TRUST_PAGES BENCH0_CHEAP_RECHECK BENCH0_COW_ONECOPY BENCH0_CACHE_ENV all"
for r in $(seq 1 "$REPS"); do
  for arm in $arms; do
    case $arm in
      base) e=() ;;
      all) e=(BENCH0_TRUST_PAGES=1 BENCH0_CHEAP_RECHECK=1 BENCH0_COW_ONECOPY=1 BENCH0_CACHE_ENV=1) ;;
      *) e=("$arm=1") ;;
    esac
    env ${e[@]+"${e[@]}"} BENCH0_CELLS=point-insert,point-select,point-update BENCH0_CLASSES=none \
      ${run[@]+"${run[@]}"} "$B" --only mpedb --tmpfs "$S/media-tmpfs" --disk "$S/media-disk" \
      --out "$out/$arm-$r.md" > /dev/null 2> "$out/$arm-$r.err"
  done
  BENCH0_CELLS=point-insert,point-select,point-update BENCH0_CLASSES=none \
    ${run[@]+"${run[@]}"} "$B" --only sqlite --tmpfs "$S/media-tmpfs" --disk "$S/media-disk" \
    --out "$out/sqlite-$r.md" > /dev/null 2> "$out/sqlite-$r.err"
done
# median ops/s per arm and cell, and the change against base
python3 -I - "$out" <<'PY'
import sys, os, re, statistics, collections
d = collections.defaultdict(list)
for f in sorted(os.listdir(sys.argv[1])):
    if not f.endswith(".md"): continue
    arm = f[:-3].rsplit("-", 1)[0]; cell = None
    for line in open(os.path.join(sys.argv[1], f)):
        m = re.match(r"### (point-[a-z]+)", line)
        if m: cell = m.group(1); continue
        if cell and re.match(r"\| (mpedb|SQLite)", line):
            d[(cell, arm)].append(float(line.split("|")[4]))
arms = ["base","BENCH0_TRUST_PAGES","BENCH0_CHEAP_RECHECK","BENCH0_COW_ONECOPY","BENCH0_CACHE_ENV","all","sqlite"]
print("| cell | " + " | ".join(arms) + " |"); print("|---|" + "--:|" * len(arms))
for c in sorted({c for c, _ in d}):
    base = statistics.median(d[(c, "base")])
    row = []
    for a in arms:
        v = d.get((c, a))
        if not v: row.append("-"); continue
        m = statistics.median(v)
        row.append("%.0f" % m if a in ("base", "sqlite") else "%.0f (%+.1f%%)" % (m, 100 * (m / base - 1)))
    print("| %s | %s |" % (c, " | ".join(row)))
print(); print("runs per arm:", {a: len(d[("point-select", a)]) for a in arms})
PY
