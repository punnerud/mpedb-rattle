"""RFIX1: summarize run-ab.sh output. Usage: python3 -I summarize.py <run dir>"""
import collections, os, re, statistics, sys

d = sys.argv[1]
vals = collections.defaultdict(dict)   # (cell, arm) -> {round: value}
cores = collections.Counter()
for f in sorted(os.listdir(d)):
    m = re.match(r"(.+)-(\d+)\.(points|bulk)\.md$", f)
    if not m:
        continue
    arm, rnd, kind = m.group(1), int(m.group(2)), m.group(3)
    sec = None
    for line in open(os.path.join(d, f)):
        h = re.match(r"### (point-[a-z]+|none-class)", line)
        if h:
            sec = h.group(1)
            continue
        if line.startswith("## "):
            sec = None
        row = re.match(r"\| (mpedb|SQLite)", line)
        if not (sec and row) or (row.group(1) == "SQLite") != (arm == "sqlite"):
            continue
        c = [x.strip() for x in line.split("|")]
        if kind == "points":
            vals[(sec, arm)][rnd] = float(c[4])
        else:
            vals[("bulk-write", arm)][rnd] = float(c[3])
            vals[("bulk-scan", arm)][rnd] = float(c[5])
    err = os.path.join(d, f[:-3] + ".err")
    if os.path.exists(err):
        for e, p in re.findall(r"cores: (\d+) E / (\d+) P", open(err).read()):
            cores["E"] += int(e); cores["P"] += int(p)

cells = ["point-insert", "point-select", "point-update", "bulk-write", "bulk-scan"]
arms = [a for a in ["base", "fix1", "fix2", "fix3", "fix4", "fix5", "series"]
        if any((c, a) in vals for c in cells)]
med = lambda xs: statistics.median(xs)
print(f"run dir: {d}\n")
print(f"core samples (point cells): {cores['E']} E / {cores['P']} P\n")
print("## ops/s (points) and MiB/s (bulk): median [min-max] over rounds\n")
print("| cell | " + " | ".join(arms + ["sqlite"]) + " |")
print("|---|" + "--:|" * (len(arms) + 1))
for c in cells:
    row = []
    for a in arms + ["sqlite"]:
        v = list(vals.get((c, a), {}).values())
        row.append("-" if not v else "%.0f [%.0f-%.0f]" % (med(v), min(v), max(v)) if v[0] > 1000
                   else "-" if not v else "%.1f [%.1f-%.1f]" % (med(v), min(v), max(v)))
    print(f"| {c} | " + " | ".join(row) + " |")

print("\n## change against base, paired by round: median of (arm_r / base_r - 1) [min, max]\n")
print("Noise band = base's own spread over rounds, (max/min - 1).\n")
print("| cell | base noise | " + " | ".join(a for a in arms if a != "base") + " |")
print("|---|--:|" + "--:|" * (len(arms) - 1))
for c in cells:
    b = vals.get((c, "base"), {})
    if not b:
        continue
    noise = 100 * (max(b.values()) / min(b.values()) - 1)
    row = []
    for a in arms:
        if a == "base":
            continue
        v = vals.get((c, a), {})
        rs = [100 * (v[r] / b[r] - 1) for r in v if r in b]
        row.append("-" if not rs else "%+.1f %% [%+.1f, %+.1f]" % (med(rs), min(rs), max(rs)))
    print(f"| {c} | {noise:.1f} % | " + " | ".join(row) + " |")

def q(xs, f):
    xs = sorted(xs); k = (len(xs) - 1) * f; i = int(k)
    return xs[i] + (xs[min(i + 1, len(xs) - 1)] - xs[i]) * (k - i)

print("\n## the same paired change: median [25th-75th percentile], rounds up/total\n")
print("| cell | " + " | ".join(a for a in arms if a != "base") + " |")
print("|---|" + "--:|" * (len(arms) - 1))
for c in cells:
    b = vals.get((c, "base"), {})
    row = []
    for a in arms:
        if a == "base":
            continue
        v = vals.get((c, a), {})
        rs = [100 * (v[r] / b[r] - 1) for r in v if r in b]
        row.append("-" if not rs else "%+.1f %% [%+.1f, %+.1f] %d/%d" % (
            med(rs), q(rs, .25), q(rs, .75), sum(x > 0 for x in rs), len(rs)))
    print(f"| {c} | " + " | ".join(row) + " |")

print("\n## mpedb / SQLite, paired by round: median [min-max]\n")
print("| cell | " + " | ".join(arms) + " |")
print("|---|" + "--:|" * len(arms))
for c in cells:
    s = vals.get((c, "sqlite"), {})
    row = []
    for a in arms:
        v = vals.get((c, a), {})
        rs = [v[r] / s[r] for r in v if r in s]
        row.append("-" if not rs else "%.2fx [%.2f-%.2f]" % (med(rs), min(rs), max(rs)))
    print(f"| {c} | " + " | ".join(row) + " |")
print("\nrounds per arm:", {a: len(vals.get(("point-select", a), {})) for a in arms + ["sqlite"]})
