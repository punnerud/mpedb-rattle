"""WLOCK2: put the runs of several machines together.

Usage: python3 -I combine.py OUT DIR...   each DIR is one machine's final.sh output (runs.jsonl, setup.txt)

Writes OUT/runs.jsonl and OUT/setup.txt so that summarize.py reads them as one run: machine k's round r becomes
round 1000 k + r, so every ratio is still paired within one round on one machine. Prints, for the key measures,
each machine's median ratio and a bootstrap interval for the pooled median (rounds resampled within machines).
"""
import json, os, random, statistics, sys

out, dirs = sys.argv[1], sys.argv[2:]
os.makedirs(out, exist_ok=True)
runs, setups = [], []
for k, d in enumerate(dirs, 1):
    setup = open(os.path.join(d, "setup.txt")).read()
    if "smoke=1" in setup:
        sys.exit(f"{d} is a smoke test")
    setups.append(f"--- machine {k} ({d})\n{setup}")
    for line in open(os.path.join(d, "runs.jsonl")):
        r = json.loads(line)
        r["machine"], r["round"] = k, 1000 * k + r["round"]
        runs.append(r)
with open(os.path.join(out, "runs.jsonl"), "w") as f:
    f.writelines(json.dumps(r) + "\n" for r in runs)
with open(os.path.join(out, "setup.txt"), "w") as f:
    f.write(f"smoke=0 machines={len(dirs)}\n" + "".join(setups))

at = {(r["arm"], r["n"], r["round"]): r for r in runs if r["ok"]}
def ratios(a, b, n, key, machine=None):
    return [at[a, n, r][key] / at[b, n, r][key] for (x, m, r) in sorted(at) if x == a and m == n
            and (machine is None or r // 1000 == machine) and (b, n, r) in at and at[b, n, r][key]]
rng = random.Random(7)
def interval(a, b, n, key, times=2000):
    per = [ratios(a, b, n, key, k) for k in range(1, len(dirs) + 1)]
    per = [v for v in per if v]
    if not per:
        return None
    meds = sorted(statistics.median([x for v in per for x in rng.choices(v, k=len(v))]) for _ in range(times))
    return meds[int(0.025 * times)], meds[int(0.975 * times)]

ns = sorted({r["n"] for r in runs})
print(f"# {len(dirs)} machines, {len(runs)} runs, {sum(r['ok'] for r in runs)} ok\n")
print("Median over rounds of the ratio in each round, per machine, then pooled with a 95 % bootstrap interval.")
print("Lower is better for p99; higher is better for throughput.\n")
cols = [f"machine {k}" for k in range(1, len(dirs) + 1)]
print("| N | ratio | " + " | ".join(cols) + " | pooled [95 %] |\n|--:|---|" + "--:|" * (len(cols) + 1))
for n in ns:
    for a, b, key in (("0007", "flock", "p99"), ("0007", "0006", "p99"), ("0007", "0006", "ops_s"), ("0007", "flock", "ops_s")):
        per = [ratios(a, b, n, key, k) for k in range(1, len(dirs) + 1)]
        if not any(per):
            continue
        pooled = [x for v in per for x in v]
        ci = interval(a, b, n, key)
        cells = [f"{statistics.median(v):.2f}x" if v else "-" for v in per]
        print(f"| {n} | {a}/{b} {key} | " + " | ".join(cells) +
              f" | {statistics.median(pooled):.2f}x [{ci[0]:.2f}, {ci[1]:.2f}] |")
