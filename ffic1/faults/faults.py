#!/usr/bin/env python3
"""FFIC1 fault injection: copy ffic1/ (and mpedb) into scratch, plant one fault, regenerate what is
generated, and run every part of the composition on the copy. Prints one row per fault.

    taskpolicy -b python3 -I ffic1/faults/faults.py [FAULT...]   (default: all)
    taskpolicy -b python3 -I ffic1/faults/faults.py --retest [FAULT...]
        only the test column again, on the copies of an earlier run, after a change to prog/src/main.rs

FFIC1_FAULTS_LANE=b gives a run its own folder (scratch/ffic1/faults-b), so that runs can go side by
side. Each fault has its own Cargo targets too. They can't be shared: Cargo gives the same package in
two copies of a workspace the same build folder, and then keeps the first copy's build script output,
which here is the first copy's Rattle object and its proof. Each row is fsynced when it is done.

Checkers (PASS = did not notice, FAIL = caught it, ERROR = gave no verdict, which counts as neither):
  rattle    ffic1/prove.sh on the copy: specs, the layout lens, the key-bytes lens, the mirror
            vectors, the contracts and the Rattle theorem (AnTT)
  rustc     the copy's Kani crate compiles (rustc, with the generated layout asserts)
  kani      the copy's Kani harnesses: the generated obligation, and the props at INT and BOOL
  build     the combined program builds with rattle-build, which proves the Rattle crate first
  test      the combined program's differential tests (--quick). If the proof stops the build, the
            program is built without it (FFIC1_PROVE=0), to see what the tests alone would notice
F0-control plants nothing: every checker has to say PASS on it.
"""
import os
import re
import shutil
import signal
import subprocess
import sys
import time

ROOT = "/Volumes/StorSSD/mpedb-rattle"
FF = f"{ROOT}/ffic1"
LANE = os.environ.get("FFIC1_FAULTS_LANE", "")
SUFFIX = f"-{LANE}" if LANE else ""
OUT = f"{ROOT}/scratch/ffic1/faults{SUFFIX}"
TOOLS = f"{ROOT}/scratch/tools/env.sh"


def edit(path, old, new, count=1):
    def apply(base):
        p = os.path.join(base, path)
        s = open(p, encoding="utf-8").read()
        if s.count(old) < 1:
            sys.exit(f"faults.py: {path}: no {old!r}")
        open(p, "w", encoding="utf-8").write(s.replace(old, new, count))
    apply.path = path
    return apply


FAULTS = {
    "F0-control": ("nothing planted", []),
    # 1. layout: Rust declares KeyPart's fields in the other order
    "F1-field-swap": ("Rust's KeyPart declares `word` before `kind`",
                      [edit("ffic1/rust/shim.rs", "pub struct KeyPart {\n    pub kind: u32,\n    pub word: u64,\n}",
                            "pub struct KeyPart {\n    pub word: u64,\n    pub kind: u32,\n}")]),
    # 2. layout: half of the 8-byte word does not cross (the BUGS1 class, in a declaration)
    "F2-lost-half": ("Rust's KeyPart has `word: u32`: the high half of the word is lost",
                     [edit("ffic1/rust/shim.rs", "pub struct KeyPart {\n    pub kind: u32,\n    pub word: u64,\n}",
                           "pub struct KeyPart {\n    pub kind: u32,\n    pub word: u32,\n}"),
                      edit("ffic1/rust/shim.rs", "let x = p.word as i64;", "let x = p.word as i32 as i64;", -1),
                      edit("ffic1/rust/shim.rs", "let p = |kind, word| Some(KeyPart { kind, word });",
                           "let p = |kind, word: u64| Some(KeyPart { kind, word: word as u32 });"),
                      edit("ffic1/prog/src/main.rs", "out.push(KeyPart { kind, word: x as u64 });",
                           "out.push(KeyPart { kind, word: x as u32 });"),
                      edit("ffic1/prog/src/main.rs", "out.push(KeyPart { kind, word: rng.next() });",
                           "out.push(KeyPart { kind, word: rng.next() as u32 });")]),
    # 3. the BUGS1 class proper: glue outside every proof loses the high half of a returned word
    "F3-glue-lost-half": ("the program's own declaration of `kc_decode` reads only the low half of `word`",
                          [edit("ffic1/prog/src/main.rs",
                                "fn rattle_decode(key: &[u8], ty: u32) -> Decoded {\n    unsafe { rattle::kc_decode(key.as_ptr(), key.len(), ty) }\n}",
                                "fn rattle_decode(key: &[u8], ty: u32) -> Decoded {\n    let mut d = unsafe { rattle::kc_decode(key.as_ptr(), key.len(), ty) };\n    d.part.word &= 0xffff_ffff; // planted: an adapter that moves one 32-bit half\n    d\n}")]),
    # 4. a wrong contract: the import promises 9 bytes for every value
    "F4-wrong-contract": ("the import's contract says every key is 9 bytes",
                          [edit("ffic1/rattle/kc/src/lib.rt",
                                "(result ≡ length (specs.enc part.kind part.word))\n            × (take",
                                "(result ≡ 9)\n            × (take")]),
    # 5. a mistranslation: the AnTT spec drops the sign flip, consistently in enc and dec
    "F5-spec-mistranslated": ("specs/Lib.antt's `flip` is the identity (the mirror keeps mpedb's flip)",
                              [edit("ffic1/rattle/kc/specs/Lib.antt", "flip word = (word + 2 ^ 63) % 2 ^ 64",
                                    "flip word = word % 2 ^ 64")]),
    # 6. off by one in mpedb's encoder: the last byte of an i64 is not written
    "F6-encoder-off-by-one": ("mpedb's encode_value writes 8 of the 9 bytes of an i64 key",
                              [edit("upstream/crates/mpedb-types/src/keycode.rs",
                                    "buf.extend_from_slice(&((*x as u64) ^ (1 << 63)).to_be_bytes());",
                                    "buf.extend_from_slice(&((*x as u64) ^ (1 << 63)).to_be_bytes()[..7]);")]),
    # 7. off by one in the Rattle decoder: an 8-byte key is read as a 9-byte one
    "F7-decoder-off-by-one": ("Rattle's decoder accepts an i64 key of 8 bytes",
                              [edit("ffic1/rattle/kc/src/lib.rt", "if key.len() < 9 {", "if key.len() < 8 {")]),
    # 8. the Rust caller breaks an export's requires
    "F8-caller-breaks-requires": ("Rust calls kc_roundtrip with a part in a column it doesn't fit",
                                  [edit("ffic1/kani/src/props.rs",
                                        "let d = kc_roundtrip_contract(p, ty_of(ty).unwrap());",
                                        "let d = kc_roundtrip_contract(p, ty_of(ty).unwrap() % 5 + 1);")]),
}

# The generated obligation, and each property at two of its five column types: an i64 one and BOOL,
# which between them reach every arm of the kernel. (All 21 harnesses run on the clean tree with
# ffic1/kani/run.sh; under `taskpolicy -b` the 21 take about 20 minutes per fault.)
KANI = ["obligations::obligation_mpedb_kc_encode"] + [
    f"props::{p}::{c}" for p in ("kc_decode_contract_is_mpedb_decode_value", "rust_caller_meets_kc_roundtrip_requires",
                                 "mpedb_encode_then_decode_is_identity", "mpedb_encode_preserves_order")
    for c in ("int", "boolean")]


LIMIT = 3600  # seconds for one command; reaching it is an ERROR, not a caught fault


def sh(cmd, log, env_file=None):
    start = time.time()
    full = f"set -o pipefail; {'. ' + env_file + ' && export CARGO_BUILD_JOBS=1 && ' if env_file else ''}{cmd}"
    with open(log, "w") as f:
        p = subprocess.Popen(["bash", "-c", full], stdout=f, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            rc = p.wait(timeout=LIMIT)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
            p.wait()
            rc = "timeout"
    return rc, time.time() - start, open(log, encoding="utf-8", errors="replace").read()


def rattle_verdict(rc, log):
    """FAIL only if a rattle step itself refused kc, with an error that it reported."""
    step = re.search(r"rattle-prove: the (\w+) step of kc failed", log)
    if rc == 0:
        return "PASS"
    if step and re.search(r"^\s*error: ", log, re.M):
        where = sorted(set(re.findall(r"rattle/kc/((?:src|specs|lemmas|proofs)/\w+\.\w+):\d+", log)))
        return f"FAIL: {step[1]} step ({', '.join(where)})"
    return f"ERROR: exit {rc}, see the log"


def build_command(base):
    return (f". {base}/ffic1/prog/env.sh && export CARGO_TARGET_DIR={base}/target-prog && cd {base}/ffic1/prog "
            f"&& nice -n 10 $CARGO build --release -j 1")


def test(base, how):
    rc, t, log = sh(f"nice -n 10 {base}/target-prog/release/ffic1-prog --quick", f"{base}/test.log")
    if re.search(r"^ffic1-prog: \d+ of 5 checks failed", log, re.M):
        failed = [m.strip() for m in re.findall(r"^FAIL  (.*?)\s{2,}", log, re.M)]
        return ("FAIL: " + ", ".join(failed) if failed else "PASS") + how, t
    if isinstance(rc, int) and (rc < 0 or rc >= 128):
        return f"FAIL: the program died (exit {rc})" + how, t
    return f"ERROR: exit {rc}" + how, t


def retest(name):
    """Only the test column, on the copy that an earlier run left, with today's prog/src/main.rs."""
    base, main_rs = f"{OUT}/{name}", "ffic1/prog/src/main.rs"
    shutil.copyfile(f"{ROOT}/{main_rs}", f"{base}/{main_rs}")
    for e in FAULTS[name][1]:
        if e.path == main_rs:
            e(base)
    unproved = os.path.exists(f"{base}/build-unproved.log")
    rc, _, _ = sh(("export FFIC1_PROVE=0 && " if unproved else "") + build_command(base), f"{base}/rebuild.log")
    if rc != 0:
        return {"test": (f"ERROR: the program does not build (exit {rc})", 0)}
    return {"test": test(base, " (built without the proof)" if unproved else "")}


def run(name):
    desc, edits = FAULTS[name]
    base = f"{OUT}/{name}"
    shutil.rmtree(base, ignore_errors=True)
    os.makedirs(base)
    subprocess.check_call(["cp", "-Rc", FF, f"{base}/ffic1"])
    subprocess.check_call(["cp", "-Rc", f"{ROOT}/upstream", f"{base}/upstream"])
    shutil.rmtree(f"{base}/upstream/target", ignore_errors=True)
    for e in edits:
        e(base)
    f = f"{base}/ffic1"
    row = {"what": desc}
    # regenerate what is generated, as a developer would after the edit
    rc, t, _ = sh(f"python3 -I {f}/gen/layout.py {f}/rattle/kc/src/lib.rt {f}/rust/shim.rs "
                  f"{f}/rattle/kc/lemmas/Layout.antt {f}/rust/layout_check.rs && "
                  f"python3 -I {f}/gen/obligations.py {f}/rattle/kc/src/lib.rt > {f}/kani/src/obligations.rs && "
                  f"TMPDIR={ROOT}/scratch/tmp {f}/gen/vectors.sh {f}", f"{base}/gen.log")
    if rc != 0:
        sys.exit(f"faults.py: {name}: regenerating failed (exit {rc}), so there is no row: see {base}/gen.log")
    row["gen"] = ("PASS", t)
    rc, t, log = sh(f"{FF}/prove.sh {f}/rattle/kc {base}/prove", f"{base}/rattle.log")
    row["rattle"] = (rattle_verdict(rc, log), t)

    kani = f"cd {f}/kani && CARGO_TARGET_DIR={base}/target-kani nice -n 10 cargo-kani -Z stubbing"
    rc, t, log = sh(f"{kani} --only-codegen", f"{base}/rustc.log", env_file=TOOLS)
    if rc == 0:
        row["rustc"] = ("PASS", t)
        caught, broken, t0 = [], [], time.time()
        for h in KANI:
            rc, _, log = sh(f"{kani} --output-format terse --harness {h} --exact", f"{base}/kani-{h}.log", env_file=TOOLS)
            if "VERIFICATION:- FAILED" in log and not re.search("unwinding assertion", log):
                caught.append(h)
            elif not (rc == 0 and "VERIFICATION:- SUCCESSFUL" in log):
                broken.append(f"{h} (exit {rc})")
        verdict = "FAIL: " + ", ".join(caught) if caught else "PASS"
        row["kani"] = (verdict + ("; ERROR: " + ", ".join(broken) if broken else ""), time.time() - t0)
    else:
        codes = sorted(set(re.findall(r"^error(?:\[E\d+\])?: .*", log, re.M)))
        row["rustc"] = ((f"FAIL: {codes[0]}" if codes else f"ERROR: exit {rc}"), t)
        row["kani"] = ("not run (does not compile)", 0)

    prog = build_command(base)
    rc, t, log = sh(prog, f"{base}/build.log")
    said = re.search(r"a proof failed, so the build stops\. rattle-prove said \((.*?/prove\.err)\)", log)
    if said:  # rattle-build cuts a long report short: judge by the whole one
        shutil.copyfile(said[1], f"{base}/build-prove.log")
        log = open(f"{base}/build-prove.log", encoding="utf-8", errors="replace").read()
    row["build"] = (rattle_verdict(rc, log), t)
    how = ""
    if rc != 0:
        how = " (built without the proof)"
        rc, _, _ = sh(f"export FFIC1_PROVE=0 && {prog}", f"{base}/build-unproved.log")
    if rc != 0:
        row["test"] = ("not run: the program does not build without the proof either", 0)
        return row
    row["test"] = test(base, how)
    return row


def main():
    again = sys.argv[1:2] == ["--retest"]
    names = sys.argv[2 if again else 1:] or list(FAULTS)
    for n in names:
        if n not in FAULTS:
            sys.exit(f"faults.py: no fault {n}")
    os.makedirs(OUT, exist_ok=True)
    with open(f"{OUT}/{'retest' if again else 'results'}.tsv", "a", encoding="utf-8") as res:
        for n in names:
            row = retest(n) if again else run(n)
            line = "\t".join([n] + [f"{k}={row[k][0]} ({row[k][1]:.0f} s)"
                                    for k in ("gen", "rattle", "rustc", "kani", "build", "test") if k in row])
            res.write(line + "\n")
            res.flush()
            os.fsync(res.fileno())
            print(line, flush=True)


if __name__ == "__main__":
    main()
