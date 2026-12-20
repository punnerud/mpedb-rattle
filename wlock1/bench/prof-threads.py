#!/usr/bin/env python3
"""prof-threads.py ROOT_REGEX SAMPLE.txt...: like bench0/profile-summary.py, but sums self samples
over EVERY thread whose call graph contains ROOT_REGEX (the contended cells run several writer
threads or processes), and over several sample files. Waiting is split out: samples whose leaf is a
kernel wait (__psynch_mutexwait, __ulock_wait, __semwait, nanosleep, flock blocked in the kernel is
NOT separable from an uncontended flock and stays under `flock`). Run with python3 -I."""
import re, sys, os, subprocess
from collections import defaultdict
root_re = re.compile(sys.argv[1])
filt = "/opt/homebrew/opt/llvm/bin/llvm-cxxfilt"
node_re = re.compile(r"^([ +!:|]*)(\d+) (.*)$")
def name_of(t):
    m = re.match(r"(.*?)\s+\(in ([^)]+)\)", t)
    return (m.group(1).strip(), m.group(2)) if m else (t.strip(), "?")
selfc, total, nthreads = defaultdict(int), 0, 0
for path in sys.argv[2:]:
    text = open(path, errors="replace").read()
    if os.path.exists(filt):
        text = subprocess.run([filt], input=text, capture_output=True, text=True).stdout
    lines = text.splitlines()
    start = next(i for i, l in enumerate(lines) if l.startswith("Call graph:"))
    end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith("Total number in stack")), len(lines))
    threads, cur = [], None
    for l in lines[start + 1:end]:
        m = node_re.match(l)
        if not m:
            continue
        d = len(m.group(1))
        if "Thread_" in m.group(3) and d <= 4:
            cur = []; threads.append(cur); continue
        if cur is not None:
            cur.append((d, int(m.group(2)), m.group(3)))
    for th in threads:
        for i, (d, c, t) in enumerate(th):
            if root_re.search(t):
                sub = [(d, c, t)]
                for x in th[i + 1:]:
                    if x[0] <= d: break
                    sub.append(x)
                break
        else:
            continue
        nthreads += 1
        total += sub[0][1]
        for i, (d, c, t) in enumerate(sub):
            child, dd = 0, None
            for d2, c2, _ in sub[i + 1:]:
                if d2 <= d: break
                if dd is None: dd = d2
                if d2 == dd: child += c2
            selfc[name_of(t)] += c - child
WAIT = re.compile(r"__psynch_mutexwait|__ulock_wait|__semwait|__psynch_cvwait|nanosleep|__select|__wait4")
wait = sum(c for (f, l), c in selfc.items() if WAIT.search(f))
print(f"{len(sys.argv) - 2} file(s), {nthreads} thread(s) under /{root_re.pattern}/, {total} samples, "
      f"{wait} waiting ({100*wait/max(total,1):.1f} %), {total-wait} running\n")
print("| function (self), share of RUNNING samples | library | samples | % |\n|---|---|--:|--:|")
run = max(total - wait, 1)
for (f, l), c in sorted(selfc.items(), key=lambda kv: -kv[1])[:int(os.environ.get("TOP", "20"))]:
    tag = " (waiting)" if WAIT.search(f) else ""
    print(f"| `{f[:100]}`{tag} | {l} | {c} | {'' if tag else f'{100*c/run:.1f}'} |")
