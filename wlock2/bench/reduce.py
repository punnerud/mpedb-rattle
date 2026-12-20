"""WLOCK2: one run's raw latencies (u64 ns, one file per child) to one line of JSON."""
import array, json, os, re, sys

arm, n, rnd, rc, load, out, lat = sys.argv[1:]
text = open(out).read()
pool, worst99, ops = array.array("Q"), 0.0, []
def pct(a, p):
    """nearest rank, in µs"""
    return a[min(len(a) - 1, max(0, -(-len(a) * p // 1000) - 1))] / 1e3 if a else None
for f in sorted(os.listdir(lat)):
    a = array.array("Q")
    a.frombytes(open(os.path.join(lat, f), "rb").read())
    ops.append(len(a))
    worst99 = max(worst99, pct(sorted(a), 990) or 0)
    pool.extend(a)
s = sorted(pool)
tp = re.search(r"throughput=(\d+) ops/s", text)
print(json.dumps({
    "arm": arm, "n": int(n), "round": int(rnd), "load": float(load.replace(",", ".")),
    "ok": rc == "0" and "verify: ok" in text and tp is not None and len(ops) == int(n),
    "ops_s": int(tp.group(1)) if tp else None, "ops": len(s),
    "p50": pct(s, 500), "p99": pct(s, 990), "p999": pct(s, 999), "max": pct(s, 1000),
    "worst_child_p99": worst99, "child_ops_min": min(ops, default=0), "child_ops_max": max(ops, default=0),
}))
