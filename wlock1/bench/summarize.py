"""WLOCK1: summarize run-ab.sh output. Usage: python3 -I summarize.py <run dir>"""
import collections, os, re, statistics, sys

d = sys.argv[1]
ops = collections.defaultdict(dict)   # (cell, arm) -> {round: ops/s}
p50 = collections.defaultdict(dict)
p99 = collections.defaultdict(dict)
bad = []
cores = collections.Counter()
for f in sorted(os.listdir(d)):
    m = re.match(r"(.+)-(\d+)\.(points\.md|mp(\d+)\.txt)$", f)
    if not m:
        continue
    arm, rnd = m.group(1), int(m.group(2))
    text = open(os.path.join(d, f)).read()
    if m.group(4):
        cell = "mp-%s" % m.group(4)
        t = re.search(r"throughput=(\d+) ops/s", text)
        l = re.search(r"latency: p50=(\d+)µs \(median child\) p99=(\d+)µs", text)
        if not (t and l and "verify: ok" in text) or "rc=" in text:
            bad.append(f)
            continue
        ops[(cell, arm)][rnd] = float(t.group(1))
        p50[(cell, arm)][rnd] = float(l.group(1))
        p99[(cell, arm)][rnd] = float(l.group(2))
        continue
    sec = None
    for line in text.splitlines():
        h = re.match(r"### (point-[a-z]+|contended-writes)", line)
        if h:
            sec = h.group(1)
            continue
        if line.startswith("## "):
            sec = None
        row = re.match(r"\| (mpedb|SQLite)", line)
        if not (sec and row) or (row.group(1) == "SQLite") != (arm == "sqlite"):
            continue
        c = [x.strip() for x in line.split("|")]
        ops[(sec, arm)][rnd] = float(c[4])
        p50[(sec, arm)][rnd] = float(c[5])
        p99[(sec, arm)][rnd] = float(c[6])
    err = os.path.join(d, f[:-3] + ".err")
    if os.path.exists(err):
        for e, p in re.findall(r"cores: (\d+) E / (\d+) P", open(err).read()):
            cores["E"] += int(e); cores["P"] += int(p)

cells = [c for c in ["point-insert", "point-update", "contended-writes", "mp-1", "mp-4", "mp-16", "mp-64"]
         if any((c, a) in ops for a in ("series", "wlock1", "sqlite"))]
arms = ["series", "wlock1", "sqlite"]
med = statistics.median
def fmt(v):
    return "%.0f [%.0f-%.0f]" % (med(v), min(v), max(v))
def paired(a, b):
    """median over rounds of a_r / b_r, [min, max]"""
    rs = sorted(set(a) & set(b))
    q = [a[r] / b[r] for r in rs if b[r]]
    return (med(q), min(q), max(q), len(q)) if q else None

print(f"run dir: {d}\n")
print(f"core samples (mpedb-bench point cells, both engines): {cores['E']} E / {cores['P']} P\n")
if bad:
    print("runs left out (no verify: ok, or a non-zero exit): " + ", ".join(bad) + "\n")
print("## throughput, ops/s: median [min-max] over rounds\n")
print("| cell | rounds | series | series+0006 | SQLite |")
print("|---|--:|--:|--:|--:|")
for c in cells:
    n = max(len(ops.get((c, a), {})) for a in arms)
    print(f"| {c} | {n} | " + " | ".join(fmt(list(ops[(c, a)].values())) if ops.get((c, a)) else "-" for a in arms) + " |")

print("\n## ratios, paired by round: median [min, max]\n")
print("| cell | series / SQLite | series+0006 / SQLite | series+0006 / series | series noise (max/min) |")
print("|---|--:|--:|--:|--:|")
for c in cells:
    row = []
    for a, b in (("series", "sqlite"), ("wlock1", "sqlite"), ("wlock1", "series")):
        r = paired(ops.get((c, a), {}), ops.get((c, b), {}))
        row.append("-" if not r else "%.2fx [%.2f, %.2f]" % r[:3])
    s = list(ops.get((c, "series"), {}).values())
    noise = "-" if not s else "%.0f %%" % (100 * (max(s) / min(s) - 1))
    print(f"| {c} | " + " | ".join(row) + f" | {noise} |")

print("\n## latency, µs: median over rounds of each round's p50 / p99\n")
print("Point cells: p50/p99 over every op of the cell. mp-N: the median child's p50 and the worst child's p99.\n")
print("| cell | series p50 | series p99 | series+0006 p50 | series+0006 p99 | SQLite p50 | SQLite p99 |")
print("|---|--:|--:|--:|--:|--:|--:|")
for c in cells:
    row = []
    for a in arms:
        for t in (p50, p99):
            v = list(t.get((c, a), {}).values())
            row.append("-" if not v else "%.0f" % med(v))
    print(f"| {c} | " + " | ".join(row) + " |")
