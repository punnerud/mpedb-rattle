#!/usr/bin/env python3
"""WLOCK2: the tests of 0007 against deliberately broken versions of it.

    python3 -I wlock2/mutants.py [--jobs N] [--keep] [name ...]

Each mutant is one textual change; the test named must catch it. First the unchanged code is built
once, and every test used must pass on it within LIMIT. Each mutant then gets its own APFS clone of
that source and target folder, and its own log (scratch/wlock2/logs/mutants/<name>.log).

Outcomes:
  killed    the test ran and failed by its own assertion (a wait without end is one: `bounded`)
  hung      the test did not end within LIMIT, and the unchanged code passes it within LIMIT
  SURVIVED  the test passed
  BROKEN    the pattern was not found, the mutant did not build, or the test died without an assertion
killed and hung count as caught. Each test runs in a process group of its own, which is killed
afterwards in every case. Everything runs on the E cores (taskpolicy -b).

Lost wake-ups are races a test cannot hit on purpose; the model checker has those (wlock2/model, "BUG").
"""
import argparse, concurrent.futures as cf, json, os, re, shutil, signal, subprocess, sys, time

R = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
W = os.path.join(R, "scratch/wlock2")
ROOT, LOGS = os.path.join(W, "mutants"), os.path.join(W, "logs/mutants")
LIMIT = 150          # seconds for one test; the slowest takes a few on the unchanged code
BUILD_LIMIT = 900
Q, OS = "crates/mpedb-core/src/os/word_queue.rs", "crates/mpedb-core/src/os.rs"
UQ, US = "os::word_queue::tests::", "shm::tests::wlock1::"

# name, file, old, new, test binary, test
MUTANTS = [
    # WLOCK1's rules, on the paths 0007 rewrote
    ("release-clobbers", Q, "            Err(_) => return,\n        }\n        // Still the owner.",
     "            Err(_) => { h.word.store(0, Ordering::Release); return; }\n        }\n        // Still the owner.",
     "lib", UQ + "release_leaves_another_owners_word_alone"),
    ("no-takeover", Q, "if word_lock::owner_dead(held) {", "if word_lock::owner_dead(held) && me == 0 {",
     "lib", US + "a_dead_owner_is_taken_over_and_dirty_decides_recovery"),
    # the queue's
    ("handoff", Q, "if h.word.compare_exchange(me | WAIT, 0, Ordering::SeqCst, Ordering::Relaxed).is_err() {",
     "if h.word.compare_exchange(me | WAIT, asker.map_or(0, |i| self.slots[i].id.load(Ordering::Acquire) | WAIT), "
     "Ordering::SeqCst, Ordering::Relaxed).is_err() {", "wlock_kill", "a_stopped_waiter_blocks_nobody"),
    ("no-patience", Q, "since.elapsed() >= PATIENCE,", "since.elapsed() >= PATIENCE * 1_000_000,",
     "lib", UQ + "a_waiter_that_never_comes_blocks_nobody"),
    ("overdue-keeps-its-turn", Q, "if overdue {\n                h.asked", "if overdue && slot == Some(SLOTS) {\n                h.asked",
     "lib", UQ + "a_waiter_that_never_comes_blocks_nobody"),
    ("no-purge", Q, "if id != 0 && id != me && !word_lock::image_gone(id) {", "if id != 0 && id != me {",
     "lib", UQ + "a_dead_asker_is_cleared_away"),
    ("owner-blind", Q, "if h.asked.load(Ordering::SeqCst) != 0 {", "if h.asked.load(Ordering::SeqCst) == u64::MAX {",
     "lib", UQ + "an_owner_sees_the_askers"),
    ("ignore-reserved", Q, "if others && !overdue {", "if others && !overdue && slot == Some(SLOTS) {",
     "lib", UQ + "a_release_reserves_for_the_next_asker_in_turn"),
    ("no-give-back", Q, "if now != 0 && slot.is_none_or", "if now == u64::MAX && slot.is_none_or",
     "lib", UQ + "a_lock_reserved_meanwhile_is_given_back"),
    ("no-cursor", Q, "let from = (from % SLOTS as u64) as u32;", "let from = (from % 1) as u32;",
     "lib", UQ + "a_release_reserves_for_the_next_asker_in_turn"),
    ("poke-no-bump", Q, "(cur | 1).wrapping_add(1), Ordering::AcqRel", "cur & !1, Ordering::AcqRel",
     "lib", UQ + "a_poke_changes_what_the_waiter_sleeps_on"),
    ("steal-live-claim", Q, "id != 0 && !claimed && word_lock::image_gone(id) && take(i, id)", "id != 0 && !claimed && take(i, id)",
     "lib", UQ + "a_half_made_claim_is_taken_over_when_the_table_is_full"),
    ("gone-ignores-image", OS, "Some(v) => u64::from(v) & IDV_MASK != idv_of(w),\n            None => std::io",
     "Some(_) => false,\n            None => std::io", "lib", UQ + "image_gone_only_when_definite"),
    ("try-keeps-reservation", OS, "                        queue.taken(None, false);", "",
     "lib", US + "a_trylock_settles_the_reservation"),
]


def run(cmd, cwd, env, log, limit):
    """Returns (exit code or None on timeout, seconds). The whole process group is dead afterwards."""
    t0 = time.monotonic()
    with open(log, "a") as out:
        print("$", " ".join(cmd), file=out, flush=True)
        p = subprocess.Popen(cmd, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=out, start_new_session=True)
        try:
            rc = p.wait(limit)
        except subprocess.TimeoutExpired:
            rc = None
        finally:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass  # nobody left in it
            p.wait()
    return rc, time.monotonic() - t0


def env_for(d):
    out = subprocess.check_output(["bash", "-c", f'source "{R}/wlock2/env.sh" >/dev/null; env -0'])
    e = dict(x.split("=", 1) for x in out.decode().split("\0") if "=" in x)
    e.update(CARGO_TARGET_DIR=f"{d}/target", MPEDB_TEST_DIR=f"{d}/testdir")
    os.makedirs(f"{d}/testdir", exist_ok=True)
    return e


def build(d, log, jobs):
    """The two test binaries of the copy in `d`, or None."""
    env = env_for(d)
    cmd = ["nice", "-n", "10", "taskpolicy", "-b", "cargo", "test", "--no-run", "--offline", "-j", str(jobs), "-p", "mpedb-core",
           "--lib", "--test", "wlock_kill", "--message-format", "json-render-diagnostics"]
    start = os.path.getsize(log) if os.path.exists(log) else 0
    rc, _ = run(cmd, f"{d}/src", env, log, BUILD_LIMIT)
    if rc != 0:
        return None, env
    exe = {}
    with open(log) as f:
        f.seek(start)
        for line in f:
            if line.startswith('{"reason":"compiler-artifact"'):
                m = json.loads(line)
                if m.get("executable"):
                    exe["lib" if "lib" in m["target"]["kind"] else m["target"]["name"]] = m["executable"]
    return exe, env


def test(d, exe, env, log, name):
    cmd = ["nice", "-n", "10", "taskpolicy", "-b", exe, "--exact", name, "--test-threads", "1"]
    return run(cmd, f"{d}/src/crates/mpedb-core", env, log, LIMIT)


def ran(log, start, word):
    with open(log) as f:
        f.seek(start)
        text = f.read()
    return re.search(rf"^test result: {word}\. {'1 passed' if word == 'ok' else '0 passed; 1 failed'}", text, re.M), text


def mutant(m):
    name, file, old, new, binary, tname = m
    log, d = f"{LOGS}/{name}.log", f"{ROOT}/{name}"
    open(log, "w").close()
    try:
        subprocess.check_call(["cp", "-cRp", f"{ROOT}/base", d])
        path = f"{d}/src/{file}"
        s = open(path).read()
        if s.count(old) != 1:
            return name, "BROKEN", f"pattern found {s.count(old)} times"
        open(path, "w").write(s.replace(old, new))
        exe, env = build(d, log, 1)
        if not exe or not exe.get(binary, "").startswith(d + "/"):
            return name, "BROKEN", "did not build"
        start = os.path.getsize(log)
        rc, secs = test(d, exe[binary], env, log, tname)
        if rc is None:
            return name, "hung", f"no end within {LIMIT} s: {tname}"
        if rc == 0:
            return name, ("SURVIVED" if ran(log, start, "ok")[0] else "BROKEN"), tname
        hit, text = ran(log, start, "FAILED")
        why = re.search(r"panicked at [^\n]*\n([^\n]*)", text)
        if not hit or not why:
            return name, "BROKEN", f"exit {rc} without an assertion: {tname}"
        return name, "killed", f"{secs:.1f} s: {why[1][:120]}"
    finally:
        if not KEEP:
            shutil.rmtree(d, ignore_errors=True)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("names", nargs="*")
    a = ap.parse_args()
    KEEP = a.keep
    todo = [m for m in MUTANTS if not a.names or m[0] in a.names]
    shutil.rmtree(ROOT, ignore_errors=True)
    os.makedirs(ROOT + "/base"); os.makedirs(LOGS, exist_ok=True)
    base, log = ROOT + "/base", LOGS + "/base.log"
    open(log, "w").close()
    subprocess.check_call(["rsync", "-a", "--exclude", ".git", "--exclude", "target", f"{W}/work/", f"{base}/src/"])
    exe, env = build(base, log, 2)
    if not exe:
        sys.exit(f"the unchanged code does not build: {log}")
    bad = 0
    for binary, t in sorted({(m[4], m[5]) for m in todo}):
        start = os.path.getsize(log)
        rc, secs = test(base, exe[binary], env, log, t)
        ok = rc == 0 and ran(log, start, "ok")[0]
        print(f"unchanged  {'passes' if ok else 'FAILS '} {secs:6.1f} s  {t}", flush=True)
        bad += not ok
    if bad:
        sys.exit("the unchanged code must pass every test first")
    tally = {}
    with cf.ThreadPoolExecutor(a.jobs) as pool:
        for f in cf.as_completed([pool.submit(mutant, m) for m in todo]):
            name, what, detail = f.result()
            tally[what] = tally.get(what, 0) + 1
            print(f"{what:9}  {name}: {detail}", flush=True)
    if not KEEP:
        shutil.rmtree(ROOT, ignore_errors=True)
    caught = tally.get("killed", 0) + tally.get("hung", 0)
    print(f"{caught} of {len(todo)} caught: " + ", ".join(f"{v} {k}" for k, v in sorted(tally.items())))
    sys.exit(caught != len(todo))
