"""WLOCK2: summarize final.sh's runs. Usage: python3 -I summarize.py <run dir>"""
import json, os, statistics, sys

d = sys.argv[1]
runs = [json.loads(l) for l in open(os.path.join(d, "runs.jsonl"))]
setup = open(os.path.join(d, "setup.txt")).read()
good = [r for r in runs if r["ok"]]
arms = [a for a in ("flock", "0006", "0007", "sqlite") if any(r["arm"] == a for r in runs)]
ns = sorted({r["n"] for r in runs})
at = {(r["arm"], r["n"], r["round"]): r for r in good}
def vals(a, n, k):
    return [r[k] for r in good if r["arm"] == a and r["n"] == n and r[k] is not None]
def q(v, p):
    return statistics.quantiles(v, n=4, method="inclusive")[p] if len(v) > 1 else v[0]
def num(x):
    return f"{x:,.0f}" if x >= 100 else f"{x:.1f}"
def cell(v):
    """median [25th-75th percentile over rounds] (min-max)"""
    return f"{num(statistics.median(v))} [{num(q(v, 0))}-{num(q(v, 2))}] ({num(min(v))}-{num(max(v))})" if v else "-"

if "smoke=1" in setup:
    print("**SMOKE TEST: this only shows that the script runs. The numbers mean nothing.**\n")
print("```\n" + setup + "```\n")
bad = [r for r in runs if not r["ok"]]
print(f"{len(good)} of {len(runs)} runs ok" + "".join(f"; NOT ok: {r['arm']} N={r['n']} round {r['round']}" for r in bad) + "\n")
print(f"load average before a run: {min(r['load'] for r in runs):.1f} to {max(r['load'] for r in runs):.1f}\n")
print("Each cell: median over rounds [25th-75th percentile] (min-max).\n")
tables = [
    ("ops_s", "Throughput, ops/s"), ("p50", "p50, µs, over all operations of all processes"),
    ("p99", "p99, µs"), ("p999", "p99.9, µs"), ("max", "Longest operation, µs"),
    ("worst_child_p99", "The worst process's p99, µs (WLOCK1's measure)"),
]
for k, title in tables:
    print(f"## {title}\n\n| N | " + " | ".join(arms) + " |\n|--:|" + "--:|" * len(arms))
    for n in ns:
        print(f"| {n} | " + " | ".join(cell(vals(a, n, k)) for a in arms) + " |")
    print()
print("## Operations of the busiest process over the least busy one, median over rounds\n\n| N | " + " | ".join(arms) + " |\n|--:|" + "--:|" * len(arms))
for n in ns:
    row = []
    for a in arms:
        v = [r["child_ops_max"] / max(1, r["child_ops_min"]) for r in good if r["arm"] == a and r["n"] == n]
        row.append(f"{statistics.median(v):,.2f}" if v else "-")
    print(f"| {n} | " + " | ".join(row) + " |")
print("\n## Ratios paired by round: median [min, max], and rounds where the first is better\n")
pairs = [(a, b) for a, b in (("0007", "0006"), ("0007", "flock"), ("0007", "sqlite"), ("0006", "flock")) if a in arms and b in arms]
print("| N | measure | " + " | ".join(f"{a} / {b}" for a, b in pairs) + " |\n|--:|---|" + "--:|" * len(pairs))
for n in ns:
    for k, name, up in (("ops_s", "throughput", True), ("p99", "p99", False), ("p999", "p99.9", False)):
        row = []
        for a, b in pairs:
            v = [at[a, n, r][k] / at[b, n, r][k] for r in sorted({x["round"] for x in good})
                 if (a, n, r) in at and (b, n, r) in at and at[b, n, r][k]]
            win = sum((x > 1) == up and x != 1 for x in v)
            row.append(f"{statistics.median(v):.2f}x [{min(v):.2f}, {max(v):.2f}] {win}/{len(v)}" if v else "-")
        print(f"| {n} | {name} | " + " | ".join(row) + " |")
print("\nSQLite's busy handler sleeps, so at N > 1 one process does nearly all operations and the others"
      "\nwait for seconds: its pooled percentiles are that one writer's. Read them with the longest"
      "\noperation and the busiest/least-busy ratio.")
