#!/usr/bin/env python3
"""profile-summary.py SAMPLE.txt [ROOT_REGEX]: self time per function from a macOS `sample` call graph.

Takes the thread whose call graph contains ROOT_REGEX (default: the bench's measured loop), restricts
to the subtree under the first node matching ROOT_REGEX (so the seeding before the cell is left out),
and prints self samples per function and per category, as a % of that subtree. Self = a node's count
minus its direct children's counts. Run with python3 -I.
"""
import re
import sys
from collections import defaultdict

path = sys.argv[1]
root_re = re.compile(sys.argv[2] if len(sys.argv) > 2 else r"run_point|mpedb_bulk|sqlite_bulk")
text = open(path, errors="replace").read()
# Rust v0 symbols: `sample` leaves them mangled; Homebrew LLVM's llvm-cxxfilt demangles whole lines.
import os, subprocess
filt = "/opt/homebrew/opt/llvm/bin/llvm-cxxfilt"
if os.path.exists(filt):
    text = subprocess.run([filt], input=text, capture_output=True, text=True).stdout
lines = text.splitlines()

# split the call graph into threads
start = next(i for i, l in enumerate(lines) if l.startswith("Call graph:"))
end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith("Total number in stack")), len(lines))
node_re = re.compile(r"^([ +!:|]*)(\d+) (.*)$")
threads, cur = [], None
for l in lines[start + 1:end]:
    m = node_re.match(l)
    if not m:
        continue
    depth = len(m.group(1))
    if "Thread_" in m.group(3) and depth <= 4:
        cur = []
        threads.append(cur)
        continue
    if cur is not None:
        cur.append((depth, int(m.group(2)), m.group(3)))


def name_of(text):
    # "func  (in lib) + 123 [0x...]" or "func  (in lib) + 12  file.rs:34 [..]"
    m = re.match(r"(.*?)\s+\(in ([^)]+)\)", text)
    if not m:
        return text.strip(), "?"
    return m.group(1).strip(), m.group(2)


def subtree(nodes):
    for i, (d, c, t) in enumerate(nodes):
        if root_re.search(t):
            out = [(d, c, t)]
            for d2, c2, t2 in nodes[i + 1:]:
                if d2 <= d:
                    break
                out.append((d2, c2, t2))
            return out
    return None


pick = None
for th in threads:
    st = subtree(th)
    if st and (pick is None or st[0][1] > pick[0][1]):
        pick = st
if pick is None:
    sys.exit("no node matches %s" % root_re.pattern)

total = pick[0][1]
selfc = defaultdict(int)
for i, (d, c, t) in enumerate(pick):
    child = 0
    for d2, c2, _ in pick[i + 1:]:
        if d2 <= d:
            break
        # direct children: the next level down (first deeper depth seen)
    # find direct child depth
    dd = None
    for d2, c2, _ in pick[i + 1:]:
        if d2 <= d:
            break
        if dd is None:
            dd = d2
        if d2 == dd:
            child += c2
    selfc[name_of(t)] += c - child

CATS = [
    ("syscalls (libsystem_kernel)", lambda f, l: l == "libsystem_kernel.dylib"),
    ("malloc/free", lambda f, l: l == "libsystem_malloc.dylib" or re.search(r"\b(malloc|free|realloc|__rust_alloc|__rust_dealloc|_rjem)|^_?mi_", f)),
    ("memcpy/memset/memcmp", lambda f, l: l == "libsystem_platform.dylib"),
    ("pthread/locks", lambda f, l: l == "libsystem_pthread.dylib"),
    ("xxh3", lambda f, l: "xxh3" in f or "xxhash" in f),
    ("SQLite (bundled C)", lambda f, l: f.startswith("sqlite3") or f.startswith("pager") or f.startswith("btree") and l.startswith("mpedb-bench") and "::" not in f),
    ("mpedb-core btree", lambda f, l: "mpedb_core::btree" in f),
    ("mpedb-core shm/engine", lambda f, l: "mpedb_core::shm" in f or "mpedb_core::engine" in f or "mpedb_core::os" in f or "mpedb_core::pagestore" in f),
    ("mpedb-core row codec", lambda f, l: "mpedb_core::row" in f),
    ("mpedb-types (keycode, value, expr)", lambda f, l: "mpedb_types::" in f),
    ("mpedb-sql", lambda f, l: "mpedb_sql::" in f),
    ("mpedb facade/exec", lambda f, l: re.match(r"(<)?mpedb::", f) is not None),
    ("bench harness", lambda f, l: "mpedb_bench::" in f),
]
cat = defaultdict(int)
for (f, l), c in selfc.items():
    for name, test in CATS:
        if test(f, l):
            cat[name] += c
            break
    else:
        cat["other: " + l] += c

print("subtree %r: %d samples (1 ms each)" % (pick[0][2][:90], total))
print()
print("| category | self samples | % |")
print("|---|--:|--:|")
for k, v in sorted(cat.items(), key=lambda kv: -kv[1]):
    if v * 1000 >= total * 5:
        print("| %s | %d | %.1f |" % (k, v, 100.0 * v / total))
print()
print("| function (self) | library | samples | % |")
print("|---|---|--:|--:|")
for (f, l), c in sorted(selfc.items(), key=lambda kv: -kv[1])[:int(sys.argv[3]) if len(sys.argv) > 3 else 25]:
    print("| `%s` | %s | %d | %.1f |" % (f[:110].replace("|", "\\|"), l, c, 100.0 * c / total))
