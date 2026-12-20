#!/usr/bin/env python3
"""prof-agg.py DIR CELL: sum bench0/profile-summary.py's self-sample tables over every
DIR/*/prof-CELL.sample.txt (one run each) and print functions and categories as a % of the total.
Run with python3 -I."""
import re, subprocess, sys, glob, os
from collections import Counter
here = os.path.dirname(os.path.abspath(__file__))
summ = os.path.join(here, "..", "..", "bench0", "profile-summary.py")
d, cell = sys.argv[1], sys.argv[2]
root = sys.argv[3] if len(sys.argv) > 3 else None
files = sorted(glob.glob(f"{d}/*/prof-{cell}.sample.txt"))
fun, cat, tot = Counter(), Counter(), 0
row = re.compile(r"^\| (.+?) \| (\d+) \| [\d.]+ \|$")
frow = re.compile(r"^\| `(.+?)` \| (.+?) \| (\d+) \| [\d.]+ \|$")
for f in files:
    args = ["python3", "-I", summ, f] + ([root] if root else [])
    out = subprocess.run(args, capture_output=True, text=True).stdout
    m = re.search(r"': (\d+) samples", out)
    if not m:
        continue
    tot += int(m.group(1))
    for l in out.splitlines():
        fm = frow.match(l)
        if fm:
            fun[(fm.group(1), fm.group(2))] += int(fm.group(3))
            continue
        cm = row.match(l)
        if cm and cm.group(1) not in ("category",):
            cat[cm.group(1)] += int(cm.group(2))
print(f"{cell}: {len(files)} runs, {tot} samples in the measured subtree\n")
print("| category | self samples | % |\n|---|--:|--:|")
for k, v in cat.most_common():
    print(f"| {k} | {v} | {100*v/tot:.1f} |")
print("\n| function (self) | library | samples | % |\n|---|---|--:|--:|")
for (k, lib), v in fun.most_common(25):
    print(f"| `{k[:100]}` | {lib} | {v} | {100*v/tot:.1f} |")
