# MPEDB0: porting mpedb to Rattle, a read-only study

Date: 2026-12-20. mpedb at `70543d176049` ("Satisfy clippy 1.96 and 1.100 in five places.",
2026-11-22), cloned with `--filter=blob:none` into `src/`. Rattle fork at
the Rattle fork (`punnerud/rattle`), branch `arm64-macos`, HEAD `b48939b15`.

Nothing of mpedb was built or run. Everything here comes from reading the code, `grep`, and one
analysis script of my own (`tools/inventory.py`, run with `python3 -I`; its raw output is
`inventory.json`). Nothing was written into the Rattle repo. File:line references are into `src/` at
the commit above.

**Where this study has gaps** (also marked where they matter below):

- The counts come from regexes over `src/` with `//` comments stripped. They are good for ranking
  crates against each other, not as exact numbers. `/* */` comments and strings are not stripped.
- CARGO1 was still running while I read. `rattle/tools/cargo/` held only `rattle-build/src/machorename.py`
  and `examples/cli-parser`. What I say about CARGO1 comes from those two files and from the docs
  around them, and could change.
- I did not measure the cost of a call across the Rust-to-Rattle boundary, the speed of Rattle's
  baseline arm64 code on these kernels, or how long the proofs take. Every size and time below is an
  estimate.
- I did not check the GitHub runner sizes against GitHub's docs on this date. The numbers below are
  the published sizes as I know them, so check them before you plan CI around them.
- I read about 10 % of mpedb closely: the storage engine's shared-memory, WAL and B+tree layer, the
  rRETL identity and sync code, the RLS injection, the keycode and schema headers, and `lean/`. For
  the rest of mpedb I only read module headers and counts.

---

## 0. The answer in short

- **Size.** mpedb has 23 crates, 250 k lines of Rust in `src/` and 341 k with tests. Code that is
  hard to port in Rattle today sits almost only in `mpedb-core` (`os.rs`, `shm/*`, `wincompat.rs`,
  `wasmcompat.rs`): mmap, robust pthread mutexes, `flock`, futexes and atomics in shared memory. The
  other hard spots are the binding crates (`mpedb-capi`, `mpedb-py`, `mpedb-wasm`) and the tools
  that need crates.io clients.
- **lean/ proves a model of rRETL, not mpedb's code.** It checks the lens laws (`DESIGN-RRETL.md`
  §2–4), the §13.2 sync decision table, and the framing of compound identity keys: 76 theorems.
  Its own README says it does not prove that `rretl.rs` implements them. These properties map
  naturally onto Rattle contracts on the real functions. The lens laws themselves are about
  PySpell code that users write, so they stay checked at run time.
- **Fit.** The pure kernels are easy to medium in Rattle: byte formats, codecs and decision tables.
  Today these are blocked or out of reach: code-level proofs of the cross-process shared-memory
  protocols (Rattle has no mmap and models a single process, and nothing models a process that
  dies mid-protocol), the robust mutex and futex layer, and the bindings (pyo3 is proc macros,
  there is no wasm target, and the sqlite3 C shim is mostly raw pointers).
- **First targets**, in order:
  1. the WAL record codec (`shm.rs:726-950`);
  2. the B+tree node page format, including the observational-equivalence proof of `used_span` that
     today exists only as a comment (`btree.rs:381-404`);
  3. the rRETL identity preimage and the sync decision kernel (`lens.rs:213`,
     `rretl/identity.rs:23`, `rretl_map.rs:1161-1330`);
  4. later, the order-preserving key encoding (`mpedb-types/src/keycode.rs`).
- **Strategy: (c), a hybrid that leans on (a).** Extract pure kernels one at a time into Rattle
  crates inside mpedb's Cargo build through CARGO1, behind a feature that is off by default. Keep
  the Rust version of each one as the oracle. You need it anyway: Rattle has no target for
  Windows, wasm32, Linux on arm64 or Intel Macs, and mpedb ships on all of them. For the
  concurrency protocols, prove a model in Rattle, or keep Lean for them. A full rewrite (b) is not
  worth it, for the reasons in §5.
- **Where it lives.** §6 weighs a new repo, a branch or feature folder in mpedb, and a folder in
  the Rattle fork. On any of them, proving `core` cold does not fit a standard GitHub M1 runner, so
  CI has to build against a cached proof library. §6 has the details.

---

## 1. Inventory

### 1.1 Per crate

The columns count regex hits in `src/` (`tools/inventory.py`). "Lines" is `src/` / `tests/`
(+ examples or benches). An asterisk (\*) marks a crate outside the default workspace: its own
workspace or excluded, see `Cargo.toml:21-47`.

| crate | lines src / tests | internal deps | crates.io deps | unsafe blk / fn / impl | atomics (fence) | mmap | futex | file lock | threads / process | FFI | proc macros used | build.rs | async | generic fns / `dyn` |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| mpedb-types | 24 880 / 0 | none | blake3, serde, toml | 0/0/0 | 0 | 0 | 0 | 0 | 0/0 | none | serde derive (18, config.rs) | no | no | 15 / 5 |
| mpedb-core | 24 822 / 1 248 | types | libc, xxhash-rust; wasm: js-sys, wasmtimer (opt.) | 135/20/8 | 89 (4) | 34 | 4 | 25 | 18/7 | 1 (wasm stub) | none | no | no | 35 / 7 |
| mpedb-sql | 49 115 / 594 | types | blake3 | 0/0/0 | 2 | 0 | 0 | 0 | 2 (tests)/0 | none | none | no | no | 15 / 13 |
| mpedb-spell | 19 667 / 0 (+70) | types | blake3, rustpython-parser, syn, proc-macro2, num-bigint, num-integer, num-traits | 1 (test) | 0 | 0 | 0 | 0 | 5/0 | none | none (uses syn as a parser) | no | no | 1 / 2 |
| mpedb-sqlitefmt | 3 307 / 593 | none | libc (unix) | 5/0/0 | 0 | 0 | 0 | 12 (`lock.rs`) | 1/4 | none | none | no | no | 1 / 5 |
| mpedb (facade) | 49 466 / 59 645 (+5 620) | sqlitefmt, types, core, sql, spell | libc, blake3, toml, rusqlite (opt., `sqlite-checkpoint`) | 1/0/0 (`exec/gather.rs`) | 41 | 0 | 0 | 0 | 4/0 | none | none | no | no | 22 / 171 |
| mpedb-proc | 746 / 3 104 | mpedb, sql, types, spell | blake3 | 0 | 0 | 0 | 0 | 0 | 0/0 | none | none | no | no | 0 / 0 |
| mpedb-mirror | 18 475 / 6 547 | mpedb, core, types | xxhash-rust, blake3, serde, serde_json, getrandom, rusqlite, postgres, mysql, oracle-client (opt.), toml, libc | 1 | 3 | 0 | 0 | 0 | 4/7 | none | serde derive (7) | no | no | 15 / 21 |
| mpedb-cli | 12 358 / 2 941 | sqlitefmt, mpedb, core, proc, mirror, types | libc, postgres, rusqlite, rustyline, oracle-client (opt.) | 6 | 6 | 2 | 0 | 0 | 16/20 (re-spawns itself for crash tests) | none | none | no | no | 6 / 6 |
| mpedb-sdk | 306 / 0 | mpedb | none | 0 | 3 | 0 | 0 | 0 | 0 | none | none | no | no | 0 / 0 |
| mpedb-testkit | 5 564 / 379 | mpedb, sql, types | rusqlite, libc (unix) | 1 | 15 | 0 | 0 | 0 | 1/7 | none | none | no | no | 0 / 0 |
| mpedb-host | 912 / 670 | none | serde, toml, cap-std, getrandom, libc, reqwest/serde_json/url (opt., `http`) | 0 | 4 | 0 | 0 | 0 | 0 | none | serde derive (9) | no | no | 0 / 0 |
| mpedb-py | 4 291 / 0 | mpedb | pyo3, rusqlite, chrono | 2 | 0 | 0 | 0 | 0 | 10/0 | pyo3 (98) | pyo3 attributes (17) | no | no | 7 / 1 |
| mpedb-wasm | 1 119 / 122 | mpedb, types, sql | none | 0/4/0 | 0 | 0 | 0 | 0 | 0 | 16 hand-written wasm exports | none | no | no | 2 / 0 |
| mpedb-capi \* | 11 728 / 7 417 | mpedb, sqlitefmt | libc; build: cc | 11/156/6 | 6 | 0 | 0 | 3 | 2/0 | 233 (`sqlite3_*` exports), 364 raw-pointer types | none | **yes** (`cc`) | no | 12 / 4 |
| mpedb-pg \* | 6 580 / 1 725 | mpedb, sql, types | none | 3 | 4 | 0 | 0 | 0 | 1/3 | none | none | no | no | 2 / 0 |
| mpedb-redis \* | 4 974 / 63 | mpedb, core, types | serde, toml, zstd, mio, libc | 2 | 17 | 0 | 0 | 2 | 4/0 | 2 | serde derive (3) | no | no | 3 / 21 |
| mpedb-fs \* | 508 / 0 | mpedb | fuser, libc, flate2 | 2 | 0 | 0 | 0 | 0 | 0 | none | none | no | no | 0 / 0 |
| mpedb-bench \* | 7 627 / 0 | mpedb, core, types | libc, rusqlite, turso, tokio, postgres | 5 | 13 | 3 | 1 | 1 | 28/12 | none | none | no | **yes** (tokio, 8 hits) | 1 / 20 |
| mpedb-olapbench \* | 1 938 / 0 | mpedb, types | duckdb, rusqlite, postgres, mysql | 0 | 0 | 0 | 0 | 0 | 1/5 | none | none | no | no | 1 / 25 |
| mpedb-graphbench, -vecbench, -routebench | 808, 570, 484 | mpedb (routebench: + sql) | none | 0 | 0 | 0 | 0 | 0 | 0 | none | none | no | no | few |

Notes on the table:

- **Proc macros.** No crate defines one. `mpedb-spell` depends on `proc-macro2`/`syn`
  (`mpedb-spell/Cargo.toml:20`), but only to parse its Rust subset (`mpedb-spell/src/rs.rs:44-54`).
  The proc macros mpedb *uses* are serde's derive (config structs: `mpedb-types/src/config.rs:9,385`,
  `mpedb-host`, `mpedb-mirror`, `mpedb-redis`) and pyo3's attributes.
- **Async** appears only in `mpedb-bench` (tokio, to drive the `postgres`/`turso` clients). The
  engine and the facade are synchronous, so async does not affect the port.
- **Generics.** The B+tree is written against `S: PageStore + ?Sized` (`btree.rs:672-1610`,
  `pagestore.rs`). The facade and the executor lean on `dyn`: 171 hits in `mpedb`. There are no
  heavy trait hierarchies: 5 traits each in core and mpedb, 4 in types.
- **Where the unsafe code sits.** In `mpedb-core`: `os.rs` (56 blocks), `wincompat.rs` (29),
  `shm/open.rs` (19), `shm/pages.rs` (19). In `mpedb-capi`: `stmt.rs`/`ext.rs` (102 `unsafe fn`
  between them). `mpedb-types` and `mpedb-sql` have none.
- **mmap** has one call site: `shm/open.rs:294-304` (`MAP_SHARED`), plus emulations in
  `wasmcompat.rs:320` and `wincompat.rs:506`.
- **Futex.** Linux uses `SYS_futex` (`os.rs:424-465`). macOS has *no* ulock: it falls back to a
  polling park (`os.rs:12-14`, `os.rs:414`). Windows uses `WaitOnAddress`. The ring's per-slot wait
  is `ring.rs:104,129`.
- **Locks.** Linux: a robust, process-shared, error-checking `pthread_mutex_t` in the lock page
  (`DESIGN.md` §4.2, `shm.rs:200`). macOS: a sidecar `flock` plus a shared DIRTY word (`os.rs:6-15`,
  `design/DESIGN-MACOS-LOCK.md`). `sqlitefmt/src/lock.rs` uses fcntl locks, sqlite's own protocol.
- **Processes.** Reader liveness uses `kill(pid,0)` and the process start time (`readers.rs:334-366`,
  `os.rs` `proc_start_time` / `proc_pidinfo` on macOS). The crash harnesses re-spawn
  `current_exe()` (`mpedb-cli`).

### 1.2 Internal dependency graph

```
                         mpedb-types
                 ┌───────────┼──────────────┬───────────────┐
            mpedb-core    mpedb-sql     mpedb-spell     (mpedb-sqlitefmt: no internal deps)
                 └───────────┴──────┬───────┴───────────────┘
                                  mpedb  (facade: sqlitefmt + types + core + sql + spell)
        ┌──────────┬──────────┬─────┼──────┬──────────┬─────────┬──────────┬───────────┐
     mpedb-sdk  mpedb-py  mpedb-wasm │  mpedb-proc  mpedb-mirror  mpedb-testkit  mpedb-capi*  benches
                                     │  (+sql,spell) (+core)       (+sql)         (+sqlitefmt)
                               mpedb-cli (+core, proc, mirror, sqlitefmt)
   own workspaces: mpedb-pg* (+sql), mpedb-redis* (+core), mpedb-fs*, mpedb-bench*, mpedb-olapbench*
   independent:    mpedb-host (no internal deps)
```

This is the useful shape for a port. Everything sits on `mpedb-types`, and only `mpedb-core`
touches the OS. A Rattle kernel that replaces something inside `mpedb-core` or `mpedb-types` is
seen by every crate above it, the Python and C bindings included, without changing them.

---

## 2. What `lean/` proves today

`lean/rretl/` (Lean 4.36, 1 715 lines with JSON) is a check of the **laws in
`design/DESIGN-RRETL.md`**. There is nothing else in `lean/`. `kernel.json` names 31 theorems over
`Kernel.lean`, and `comparator.json` names 76 over `Kernel.lean` + `Defs.lean`. The README reports
both as accepted by `lake comparator --paranoid`, but with the sandbox off
(`--inadvisably-no-sandbox`, `lean/rretl/README.md:117-128`). I did not run Lean.

| Lean | What it is about | mpedb code it describes |
|---|---|---|
| `Lens`, `getPut`, `putRes`, `wellBehaved`, `comp_*`, `ofInverse`, `succLens`, `drift`, `collapse`, `vcounter`, `wrongInv`, `celsius` (`Kernel.lean:15-120`) | asymmetric lenses with complement; the laws are independent; composition keeps them | the *idea* behind `crates/mpedb/src/rretl.rs` and `lens.rs`; the lenses themselves are user PySpell pairs |
| `diagnose`, `roundTrip_first_never_collision`, `lens_collision_reports_roundTripFailed` (`Kernel.lean:125-145`) | checking the round trip first means "collision" can never be reported | the collision diagnostic in `rretl.rs:129-180, 969-1054` |
| `admitInPlace`, `lossy_in_place_refused` | an in-place Lossy run is refused | the apply gate in `rretl.rs` |
| `framed`, `readFramed`, `framed_injective` (`Defs.lean:9-38`) | length-framed collision keys are injective | `rretl.rs:164-180` (the framed hasher). Lean frames with unary lengths over `List Bool`, Rust with `u64` LE lengths over bytes (README says so) |
| `putbackRow`, `putbackBij`, `putback_*` (`Defs.lean:40-78`) | putback of one row: carried iff `forward(inverse(y,r)) = (y,r)` | `rretl_putback` (`rretl.rs:349`) |
| `classify` and 21 row theorems (`Defs.lean:80-117`) | the §13.2 two-sided sync decision table | `classify_p1` / `classify_p2`, `rretl_map.rs:1161-1330` |
| `sameFlt` (`Defs.lean:119-140`) | −0 ≠ +0 and all NaNs equal, as a hand-written table | `lens::same_value` (`lens.rs:269`) |
| `PLens`, `xorParam` (`Defs.lean:142-162`) | stage parameters | §6 parameters |
| `valueBits`, `identityPreimage`, `identity_roundtrip`, `identity_injective` (`Defs.lean:164-272`) | the preimage of a row identity (one scalar, or `0xff`‖count‖framed scalars) decodes back, so it is injective under `fits` | `lens::value_bits` (`lens.rs:213-260`) and `RowKey::reference` (`rretl/identity.rs:23-40`) |

In short, `lean/` proves facts about a **model written by reading the Rust**. The README says
plainly that it does not prove that `forward`/`rex`/`inverse` satisfy `Lens`, and does not tie
`Scalar` to `value_bits` (`README.md:22-37`). It does not cover the storage engine at all: no
MVCC, WAL, B+tree, freelist or locks.

**A gap I found while reading.** In `classify_p1`, the case where the row has no state yet and
both sides hold it is `(None, Some(ybs))`, which gives `AdoptB` or `Conflict`
(`rretl_map.rs:1179-1196`). In Lean that is `a = {was=false, now=true}`,
`b = {was=false, now=true}`, and Lean's `classify` returns `.unspecified` there
(`Defs.lean:103-117`, the final `else`). So the Lean table does not cover the adopt-or-conflict
path that the code takes. The same goes for the `verify_clean` divergence audit
(`rretl_map.rs:1203-1220`).

**Could these become Rattle contracts on the code itself?** Some of them could.

- **Yes, directly:** the identity preimage and framing. `value_bits` and the compound framing are
  total functions over bytes. A Rattle version gets `ensures { result ≡ specs.identityPreimage
  (model keys) }` plus a proved `decode` with `decode (preimage ks) ≡ some ks`, which gives
  injectivity. The specs would carry over the Lean definitions almost line by line: AnTT has a
  Mathlib translation and a list library. This closes exactly the gap the README names. The same
  holds for `sameFlt` once the real f64 bits are modelled; Rattle's `to_bits` and contracts on
  floats exist, though I did not check how far they reach.
- **Yes, after one small refactor:** the sync decision. Split `classify_p1`/`classify_p2` into a
  pure `decide(state_present, a_present, b_present, a_changed, b_changed, b_new_all_bijective,
  lossy_moved_on_b, forward_ok, agree, verify_clean) -> Action` plus Rust glue that computes the
  hashes, calls PySpell and builds the messages. The contract is the table, extended to cover the
  `AdoptB` row and the divergence audit. The domain is finite (10 bools), so exhaustive
  differential testing against the current Rust code is itself a proof that the two agree.
- **No, and no other tool could either:** the lens laws for *user* pairs. The lenses are user
  PySpell code run by the interpreter. Rattle could prove properties of the *interpreter*
  (`mpedb-spell/src/interp.rs`): budgeted termination and no panics on hostile IR. It cannot prove
  that a user's `forward`/`inverse` are mutual inverses. That stays a run-time check, as §5 and
  §10 of the design already say.
- **Model only:** `classify`'s full *transition* property (a push records both hashes, so the next
  sync sees a clean row). It spans SQL writes, so it can be stated over a model and not over one
  function.

---

## 3. Fit with Rattle, per crate

What Rattle offers on the Mac, as I read it in the fork:

- `rattle-mac/build.sh` builds natively for `aarch64-macos`, with `--baseline` code only: O3 and
  quick still emit x86-64 (`tools/rattle-mac/README.md`, "`--o3` is refused").
- Rust crates are a fallback through `extern "Rust"` or `extern "C"`. They are trusted code, and
  their contracts are axioms.
- `rattle-prove` proves crates without Bazel (M4.3). The proofs are MIR-level. The arm64 machine
  code is tested, not proved, and a verdict can only write x86-64 code.
- CARGO1 puts a Rattle crate behind a `build.rs`. Its example exports `#[unsafe(no_mangle)] pub
  extern "C" fn parse_numbers(text: &[u8], out: &mut [u32]) -> Parsed` with a `#[repr(C)]` result
  and `#![total]` (`tools/cargo/examples/cli-parser/rattle/parser/src/lib.rt`). `machorename.py`
  renames the Rattle object's `_main` to `_rattle_build_start`, "which the Rust side calls on a
  thread of its own".

The language and library facts that decide the fit (`docs/GUIDE.md`, `docs/REFERENCE.md:518-528`,
`compiler/backend/abi/ffi/README.md`, `library/core/README.md:162-172`, `library/std/README.md`):

- **Shared memory across processes: blocked at code level.** `os::linux` has no `mmap`
  (REFERENCE.md:521). `core`'s proof "assumes no threads or mapping" (core/README.md:13). Rattle
  verifies one process. Writes from another process are outside the model, the same way writes
  through `/proc` are (README.md, Security considerations). The mapping has to stay in Rust. A
  Rattle function can be handed a `&[u8]` or `&mut [u8]` into the mapping, and its proof then
  *assumes* that nobody else writes those bytes during the call. That is exactly mpedb's own
  invariant: committed pages are immutable under COW, and dirty pages belong to the writer
  (`shm.rs:5-11`, `DESIGN.md` §4.2). So the Rattle proof adds nothing against a hostile process,
  and mpedb's design never claims to defend against one either (`policy.rs:9-10`, DESIGN-MULTIDB §6).
- **Atomics in shared memory: blocked at code level, possible as a model.** Rattle has atomics,
  and `fence(SeqCst)` exists, acting as a SeqCst swap (`core/src/sync/atomic.rt:12-34`). But
  *every* read acquires and every write releases, so `Relaxed` is stronger than in Rust. An
  invariant over an atomic needs a hand proof through `history_row` (core/README.md:166).
  Pointing an `AtomicU64` at foreign memory needs a raw pointer from Rust and a hand-written
  separation-logic proof, and the other process still sits outside the model. What *is* possible:
  a Rattle **model** of the reader-pin / writer-scan protocol, with processes as threads, proved
  under Rattle's memory model. That is a proof of the protocol, not of `readers.rs`. It is also
  under a stronger model than the one LLVM compiles the Rust for, and it cannot express "a process
  dies at any instruction", which is half of mpedb's recovery story.
- **Rattle's memory model, more generally.** It is RustBelt-style (Iris, RustBelt Meets Relaxed
  Memory). Proofs end at an x86-TSO model, and on arm64 nothing is proved below MIR. So even a
  proved Rattle kernel on the Mac is "MIR proved, machine code tested".
- **File locking: partial.** `std::os::linux::flock` exists with IO contracts
  (`library/std/src/os/linux.rt:3885`), and the Darwin shim answers it. `pthread` robust mutexes,
  `EOWNERDEAD` and `pthread_mutex_consistent` have no equivalent: Rattle's `Mutex` is in-process.
  I did not check whether the shim maps `fsync` to `F_FULLFSYNC`, which mpedb relies on
  (`lib.rs:93-108`). Keep durability barriers in Rust.
- **crates.io dependencies Rattle can't compile.** In the core path these are `xxhash-rust` (the
  meta, WAL and content checksums), `blake3` (plan hashes, rRETL digests), `serde`+`toml` (config,
  derive macros), `libc`, `rustpython-parser`, `syn`, and `num-bigint`. All of them stay in Rust.
  The kernels I propose below are designed so that Rattle never calls a hash: Rattle produces or
  parses the bytes, and Rust hashes them. That keeps the Rattle crates free of axioms. The tools'
  dependencies (rusqlite, postgres, mysql, oracle, duckdb, turso, tokio, rustyline, mio, zstd,
  fuser, cap-std, reqwest) are irrelevant to the port: those crates stay Rust.
- **Async:** not used by anything worth porting.
- **Proc macros:** Rattle has none and no build scripts (REFERENCE.md:520). That rules out
  serde-derived config (`mpedb-types/src/config.rs`) and pyo3 (`mpedb-py`), which stay Rust.
- **Bindings.**
  - *Python* (pyo3): stays Rust. It gains the Rattle kernels for free, through `mpedb`.
  - *wasm*: Rattle has no wasm32 target. Variant B (MIR to LLVM) could reach it, but it is a study,
    unproved and outside the compiler. The wasm build has to keep the Rust kernels.
  - *C API* (`mpedb-capi`, the libsqlite3 shim): Rattle can export `extern "C"`. But this crate is
    hundreds of raw-pointer signatures with C-owned lifetimes, so there is little to prove and much
    to axiomatize. It stays Rust.
- **Interface rules across the boundary** (`abi/ffi/README.md`):
  - An export takes and returns only numbers, `bool`, references and slices (a slice is two C
    words), raw pointers, and `#[repr(C)]` structs without `align`.
  - It can't be generic. A panic aborts the process (SIGILL).
  - Memory must be freed by the heap that allocated it. So **no `Vec`/`String` crosses**: callers
    hand in buffers.
  - A verdict refuses a program with an `extern "C" fn`, so a CARGO1 kernel is proved per crate, at
    MIR level, and never gets a whole-program verdict.
  - **Make the kernels `core`-only.** Then `rattle-prove` needs only `core`'s proofs and not
    `std`'s: std costs another ~1 h cold natively, and 2.9 GiB of cache (M4.3).
- **Performance caveat (important for choosing targets).** The Mac backend emits *baseline* code,
  and variant B measured LLVM -O2/-O3 to be 2.6x to 140x faster than it (`variant-b-llvm/README.md`,
  table in Phase 5). There is also no LTO across the boundary for the native backend. So a Rattle
  kernel on a hot path (B+tree cell access, key encoding) will probably be slower than the Rust it
  replaces, until O3 emits arm64 (milestone M6). Kernels on cold paths (WAL recovery, meta
  validation, sync decisions, schema load) don't pay that cost. I did not measure the call
  overhead.
- **Platforms.** mpedb ships on Linux x86-64 (the reference), macOS arm64 *and Intel* (its CI
  matrix is `[macos-latest, macos-15-intel]`, `.github/workflows/macos.yml:49`), Windows and
  wasm32. Rattle targets x86_64-linux (upstream, with Bazel) and aarch64-macos (this fork). Every
  Rattle kernel therefore needs its Rust twin on the other targets.

### 3.1 Verdict per crate

| crate | fit | reasons |
|---|---|---|
| mpedb-types | **medium** (parts easy) | Pure, with no unsafe code. Easy parts: `keycode.rs` (order-preserving encoding, byte-level, a strong contract); `policy.rs` codec (`policy.rs:82-150`, bounds-checked decode); `ordkey.rs`; `ident.rs`; the schema canonical form. Stays Rust: `config.rs` (serde derive and toml). Large and slow to prove: the expression evaluator (`expr/*`, ~9 k lines with datetime, printf and json), because the library has few functional contracts for `String` and iterators (GUIDE "What is missing"). |
| mpedb-core | **hard overall; the pure parts are easy to medium** | *Blocked:* `os.rs`, `shm/open.rs` (mmap), the writer lock (robust mutex / flock + DIRTY), futex waits, `wincompat`/`wasmcompat`, msync/fsync, the reader-table CAS loops, the ring's slot CAS. *Easy to medium:* the WAL record codec (`shm.rs:726-950`); the B+tree node format (`btree.rs:56-404`); the row codec (`row.rs`, 574 lines, round trip); meta checksum preimage and slot selection (`shm/pages.rs:134-285`); pack/unpack of the reader word (`readers.rs:29-36`) and the ring header (`ring.rs:92-100`); the freelist reuse rule (`engine/freelist.rs:262`, `t <= oldest_pinned`). *Medium to hard:* the B+tree algorithms (insert, delete, merge, `btree.rs:1340-1600`) over `PageStore`, because they need a page-store abstraction across the boundary and are hot. |
| mpedb-sql | **medium, but large** | Pure, with no unsafe code, and only blake3. 49 k lines of tokenizer, parser, binder and planner: Box-heavy trees and Strings. It could first be built *unproved* through Rattle's Rust dialect as a stress test (about 75 % of dialect test programs also pass rustc, `variant-b-llvm` §3). Proofs of the planner's meaning would need a SQL semantics, and that is a project of its own. `CompiledPlan::decode` "fully re-validates" bytes from shared memory (`lib.rs` header), which makes it a good decoder target later. |
| mpedb-spell | **medium** (interpreter); parsers stay Rust | `interp.rs` (1 611) + `ir.rs` (1 868): a budgeted interpreter of content-hashed IR, the security boundary (`lib.rs` header). `#[total]` under a budget measure, and never panicking on hostile IR, fit Rattle well. The Python, Rust, PL/SQL and PL/pgSQL front ends depend on rustpython-parser and syn, so they stay Rust. Its `num-bigint` use would need a replacement or an axiom. |
| mpedb-sqlitefmt | **medium** | A read-only parser of hostile sqlite files: total and never panicking is the natural contract. `lock.rs` (fcntl locks in sqlite's protocol) stays Rust. Differentially tested against rusqlite already. |
| mpedb (facade) | **hard** | 49 k lines of src that touch everything: threads (`exec/parallel.rs`), 171 `dyn`, optional rusqlite, toml. Candidates for extraction: the rRETL identity and sync kernel, the RLS combinator. The rest stays Rust. |
| mpedb-proc, mpedb-sdk | stays Rust (thin glue) | Nothing there to prove. |
| mpedb-mirror | stays Rust; its codecs are easy | DB clients (postgres, mysql, oracle, rusqlite), serde_json. The `mir\0`/`cdc\0` sys-record codecs could move. |
| mpedb-cli, mpedb-testkit, the benches | stays Rust | Tools that spawn processes (Rattle std can't, REFERENCE.md:521), REPL (rustyline), clients, tokio. |
| mpedb-host | stays Rust; the ACL intersection is easy | cap-std, reqwest. The rule "allowed iff Environment ∧ Grants" is a small security contract, if wanted. |
| mpedb-pg | **medium** (protocol parser) | No crates.io dependencies; parses hostile v3 wire messages. Sockets arrive on an inherited fd. Not core to the DB. |
| mpedb-redis | stays Rust; the RESP parser is easy | mio, zstd. |
| mpedb-fs | **blocked** | fuser. |
| mpedb-py | **blocked** (stays Rust) | pyo3 proc macros. It benefits through `mpedb`. |
| mpedb-wasm | **blocked** (stays Rust) | No wasm target. Keeps the Rust kernels. |
| mpedb-capi | **blocked in practice** (stays Rust) | `build.rs` with `cc`, 233 C exports and raw pointers; the value would be all axioms. |

---

## 4. First targets

I picked these for the most value at the least effort, behind a narrow boundary. Of the candidates
you suggested:

- **MVCC visibility.** In mpedb this is not per-row: it is root pinning plus the freelist reuse
  rule. Its pure parts fold into target 4b below, and the protocol is only provable as a model.
- **Page/slot format and checksums.** These are targets 1 and 2.
- **Schema validation.** `schema/validate.rs` works over the whole `Schema` with Strings and
  formatted errors, which is a wide interface. It is worth doing later.
- **Row-level security.** `planner/rls.rs:36-60` builds predicate trees (`BExpr`). The contract
  that is easy to state ("empty permissive set means literal FALSE, default deny") is about
  combining trees, which needs `BExpr` to cross the boundary. It has small value, and the design
  itself calls in-file RLS cooperative (`policy.rs:9-10`).
- **Lock and WAL protocol.** The WAL *record format* is target 1. The lock protocol is blocked at
  code level (see §3).

### Target 1: the WAL record codec

- **Code today.**
  - `wal_checksum` `shm.rs:726-731`, and `append_wal_page_img` `shm.rs:803-826`, which picks FULL
    or SPLIT through `used_span`.
  - `encode_wal_record_into` `shm.rs:832-866`.
  - `decode_wal_record` `shm.rs:871-950`, called by recovery and checkpoint at `shm/wal.rs:387`
    and `:485`.
  - About 230 lines of Rust.
- **Why first.** It runs at recovery, which is cold, so there is no performance risk. It parses
  bytes that may be torn or hostile. It already has strong tests: `shm/tests.rs:385-760`, including
  `wal_torn_tail_truncation_at_every_offset`, `wal_orphan_record_beyond_wal_len` and offset
  binding. A wrong parse means lost or invented commits.
- **Split so that Rattle never hashes.** Rattle checks the structure, and Rust compares
  `xxh3(offset‖body)` with the stored sum. The result is the same `Option`, because the decode is
  pure and returns `None` if any check fails. The order of the checks can differ without changing
  the result. The differential test confirms it.
- **Proposed contracts, in plain words**, for `wal_parse(buf, page_count, out) -> Parsed`:
  - It never panics and always ends (`#![total]`), for any bytes.
  - If it returns OK:
    - magic = `WAL3`;
    - `n_pages ≤ page_count`;
    - `WAL_RECORD_FIXED ≤ rec_len ≤ WAL_RECORD_FIXED + n_pages·(9+4096)`;
    - `rec_len ≤ buf.len()`;
    - every page entry lies inside `buf[20 .. rec_len-40]`, entries are back to back in order, and
      each id is `< page_count`;
    - a SPLIT entry has `prefix_len ≤ suffix_start ≤ 4096` and `suffix_len = 4096 − suffix_start`;
    - the entries plus the 40-byte trailer account for exactly `rec_len`;
    - `n_pages ≤ out.len()`, and `out[..n_pages]` holds the decoded entries;
    - the four trailer roots and the stored checksum are the little-endian words at their offsets.
  - If it returns an error, `out` is unchanged past what was written, and the status names the
    first failed check.
  - Round trip: for every record value `r` that fits, `wal_parse(wal_layout(r))` gives back `r`'s
    fields and pages (given the zero-filled SPLIT semantics). This is proved against a spec
    function `specs.walBytes r` that both directions refer to.
- **Interface across the boundary:**
  - `extern "C" fn wal_parse(buf: &[u8], page_count: u64, out: &mut [WalEntry]) -> WalParsed`;
  - `extern "C" fn wal_encoded_len(spans: &[PageSpan]) -> usize`;
  - `extern "C" fn wal_write(dst: &mut [u8], header: WalHeader, pages: &[u8], spans: &[PageSpan])
    -> usize`. It writes everything except the last 8 bytes, and Rust appends the checksum;
  - `#[repr(C)]` structs:
    - `WalEntry { id: u64, enc: u32, data_off: usize, prefix_len: usize, suffix_start: usize,
      suffix_off: usize }`;
    - `WalParsed { status: u32, txn_id: u64, n_pages: u32, rec_len: usize, catalog_root,
      freelist_root, high_water, extent_map_root: u64, stored_sum: u64 }`.
  - The Rust wrapper rebuilds `WalRecord<'a>` / `WalPageImg<'a>` (`shm.rs:735-776`) from the
    offsets, so the borrows stay in Rust.
- **Size (estimate).** 250 to 350 lines of Rattle and 400 to 900 lines of AnTT (specs + proofs).
  `core` already has contracts for `to_le_bytes`/`from_le_bytes` (`library/core/src/num/bytes.rt:33-50`),
  which is most of the byte reasoning. About 1 to 2 weeks for someone who knows Rattle's proofs;
  more for the first module, since it also sets up CARGO1.
- **Equivalence testing.**
  1. Run the existing `shm/tests.rs` WAL tests with the feature on.
  2. A differential test that runs Rust `decode_wal_record` and the Rattle path on the same inputs
     and compares `Option<(fields, pages)>`: valid records from `encode_wal_record` with random
     pages; every truncation; every single-byte flip, as `tests.rs:412-425` already does; random
     bytes; and records with a hand-built SPLIT/FULL mix.
  3. Encode equivalence: the Rattle `wal_write` output plus the Rust checksum must equal
     `encode_wal_record` byte for byte.
  4. System level: `mpedb powerloss` and `crash --durability wal` from `mpedb-cli`, with the
     feature on (DESIGN.md §4.1a). mpedb has no proptest dependency, so a small xorshift
     generator in the test is enough.

### Target 2: the B+tree node page format, and `used_span`'s proof

- **Code today.**
  - Header accessors `btree.rs:56-90`.
  - `check_node` `btree.rs:96-109`, documented as "Hostile bytes in the shared mapping must yield
    `Error::Corrupt`, never an out-of-bounds panic".
  - `cell_bytes` `:112`, `leaf_cell` `:121-205`, `branch_cell`, `branch_child`,
    `free_space` / `used_cell_bytes` / `compact` / `insert_cell` / `remove_cell` / `fits`
    (`:296-381`).
  - `used_span` `:405-420`, whose comment `:381-404` is a hand proof "audited against every reader
    in this file".
  - About 350 lines of Rust.
- **Why.** Two of mpedb's own correctness arguments become theorems:
  - (a) no page content, however corrupt, can make a read go out of bounds;
  - (b) the lean WAL SPLIT encoding is safe: a page rebuilt as `p[..prefix_end] ++ zeros ++
    p[suffix_start..]` reads the same as `p` through every accessor.

  Today (b) is a comment, so the next edit to a reader can break it silently.
- **Proposed contracts.**
  - For any 4096-byte `p`, every accessor is total and never panics. Each returns `Corrupt` or a
    result whose slices lie inside `p`.
  - `check_node(p) = Ok` implies `HDR + 2·nkeys ≤ cell_start ≤ 4096`.
  - `used_span(p) = (a, b)` implies `a ≤ b ≤ 4096`.
  - **Observational equivalence:** for every `p` and every `i`, each accessor on `p` and on
    `rebuild(p, used_span p)` gives the same result. The accessors are `kind`, `nkeys`,
    `cell_start`, `extra`, `slot i` for `i < nkeys`, `leaf_cell i`, `branch_cell i`,
    `branch_child i`, `free_space`, `used_cell_bytes`, the `fits` decision and the overflow
    payload.
  - The mutators (`insert_cell`, `remove_cell`, `compact`) keep `check_node`'s invariant. They also
    keep the model: the sequence of (key, value) cells. For example, `insert_cell` puts the cell at
    index `i` of the list.
- **Interface.**
  - `p: &[u8]` / `&mut [u8]` (4096 bytes) and `usize` indices.
  - `#[repr(C)]` results: `LeafCell { status, key_off, key_len, vkind, a: u64, b: u64, c: u64,
    hash_lo: u64, hash_hi: u64 }`, where `a`/`b`/`c` carry the fields of `LeafVal`, and
    `BranchCell { status, key_off, key_len, child }`.
  - The Rust wrappers turn offsets back into `&[u8]` and `LeafVal<'_>`.
- **The structural part.** (b) covers "every reader" only if every page read goes through these
  accessors. `btree/cursor.rs` (371 lines) and the rest of `btree.rs` must call the Rattle
  accessors (or their Rust twins with the same signatures), never index pages directly. A grep
  check in CI can enforce that.
- **Performance.** These are the hottest functions in the engine. With baseline arm64 code and a
  call across the boundary per accessor, expect a slowdown. Measure it before you turn the feature
  on by default. Two uses are safe now: `used_span` (only in the WAL encode) and validating pages
  on WAL replay. The accessors can follow once there is O3 for arm64, or behind the feature.
- **Size (estimate).** 400 to 500 lines of Rattle and 1 000 to 2 000 lines of AnTT. The
  equivalence theorem is mostly case analysis, but `compact` and `insert_cell` need loop
  invariants over the slot array. About 2 to 4 weeks.
- **Equivalence testing.**
  1. Run the existing `btree/tests.rs` (680 lines) and the facade tests (`crates/mpedb/tests`,
     176 files) with the feature on.
  2. Differential accessors on random *and* adversarial pages: valid trees from the in-memory
     `PageStore` (`pagestore.rs`); headers with `nkeys` and `cell_start` at the boundaries;
     random bytes.
  3. For `used_span`, a differential "rebuild and compare every accessor" test, which is also the
     executable form of the theorem.

### Target 3: the rRETL row identity and the sync decision kernel

- **Code today.** `lens::value_bits` (`lens.rs:213-260`), `RowKey::reference` framing
  (`rretl/identity.rs:23-40`), `pk_ref` (`rretl.rs:191-193`), and `classify_p1`/`classify_p2`
  (`rretl_map.rs:1161-1330`). About 60 lines of bytes and about 170 of decision logic.
- **Why.** It turns `lean/`'s 27 identity and classify theorems from facts about a model into
  contracts on the code. It fixes the `.unspecified` gap from §2. It is small and cold, and it
  needs no hash: Rattle writes the preimage bytes, and Rust feeds them to blake3. The result is the
  same digest, because streaming `update`s equal hashing their concatenation.
- **Proposed contracts.**
  - `identity_preimage(keys, out) -> len`: total; `out[..len] ≡ specs.identityPreimage (model
    keys)`, which is the Lean definition translated.
  - `identity_decode(bytes) -> keys`: `decode (preimage ks) ≡ some ks` when `fits ks`. Injectivity
    follows.
  - `decide(bits) -> Action`: equal to `specs.classify` for every named row, *and* to the explicit
    rows for `AdoptB`/agree-conflict and the `verify_clean` divergence, which are new in the spec.
- **Interface.** Rust marshals `Value` into `#[repr(C)] KeyPart { tag: u8, word: u64, data_off:
  usize, data_len: usize }` over one byte arena (`&[u8]`). `Value::List` is refused on the Rust
  side, as `value_bits`'s debug arm shows today. `decide` takes a `#[repr(C)]` struct of 10 bools
  and returns a `u32` action.
- **Size (estimate).** 150 to 250 lines of Rattle and 300 to 700 lines of AnTT, much of it a
  translation of `Defs.lean:164-272`. About 1 to 2 weeks.
- **Equivalence testing.** `decide` is checked exhaustively: 2^10 inputs against a Rust
  re-expression of today's `classify_p1`/`classify_p2` match arms. For the identity, compare
  digests against `RowKey::reference` on generated keys over all ten tags, including the Lean
  README's partition examples (`["ab","c"]` against `["a","bc"]`, a blob against a compound).
  Run `crates/mpedb/tests/rretl_map.rs` and the rretl tests with the feature on.

### Target 4 (next, larger): the order-preserving key encoding, and the pure MVCC rules

- **4a. `keycode.rs`** (`mpedb-types/src/keycode.rs:26-110, 541-700`).
  - The contract is the module's first line: `encode_key(a) < encode_key(b)` bytewise iff `a < b`
    in SQL order (`keycode.rs:1-10`). Add prefix-freeness for composite keys and `decode ∘ encode =
    id`.
  - Start with ints, bools, timestamp/date/time, the 0x00-escaped text and blob encoding
    (`encode_bytes`, `:79-87`) and composites. Then floats (total order on the normalized bits).
    Numeric text (`encode_numeric`, `:361-414`) and collations come last.
  - An index corrupts silently if this is wrong, so it is high value. It is also on the hot path
    (see the performance caveat), and the proofs about order are harder.
  - Estimate: 400 to 700 lines of Rattle, 2 000+ lines of AnTT, 3 to 6 weeks.
  - Test with a differential encode on random value tuples, plus a comparison check:
    `cmp(enc(a), enc(b)) = sql_cmp(a, b)`.
- **4b. The pure rules of the MVCC snapshot machinery.**
  - `newest_meta_gated`'s choice (`shm/pages.rs:263-274`): the valid slot with the highest
    `txn ≤ gate`.
  - The checksum preimage (`:134-150`).
  - The reader-word `pack`/`unpack` and the claim, release and sweep transitions as a pure
    state-transition function (`readers.rs:29-36, 193-366`).
  - `compute_oldest_pinned` as a min over a snapshot, where `u64::MAX` means current
    (`readers.rs:369-399`).
  - The reuse rule `t ≤ oldest_pinned` (`freelist.rs:262`), proved against a small model of "a
    page freed by commit t is referenced only by snapshots < t". This is the `<` versus `≤` that
    `DESIGN.md` §4.5 says the doc got wrong until 2026-07-15.
  - The code-level part is small and of moderate value, because the real CAS loops stay in Rust.
    The valuable part is a **Rattle model** of the pin protocol (reader: store pin, SeqCst fence,
    re-read; writer: SeqCst fence, scan) with processes as threads, proved never to free a pinned
    page. Treat it as research: 4 to 8+ weeks, under Rattle's memory model, with no process death.

---

## 5. Strategy

**Recommendation: (c), a hybrid that is mostly (a).** Rattle kernels go into mpedb's Cargo build
through CARGO1, behind a cargo feature (`rattle`) that is off by default, one module at a time.
The Rust version stays, and it is more than a fallback: it is the differential oracle and the
implementation for the targets Rattle lacks. Where code-level proof is blocked (the cross-process
protocols), use a Rattle model, or extend `lean/` to them.

Why not (b), a full rewrite:

- **The platforms.** mpedb ships on Windows, wasm32 and Intel macOS. Rattle has none of them. A
  rewrite would need the Rust version anyway, which makes it (c) with extra work.
- **Blocked features.** mmap, robust process-shared mutexes, futex or ulock, process spawning,
  proc macros, build scripts, and the crates.io clients and parsers. Large parts would stay Rust,
  and they are the parts that hold the engine together.
- **Speed.** Baseline arm64 code is far slower than LLVM's (2.6x to 140x in variant B). A
  rewritten engine would be slower than today's until M6, and it would still only be "MIR proved,
  machine code tested" on the Mac.
- **Proof capacity.** 250 k lines of src is more than Rattle's proof tooling has shown it can
  carry. GUIDE "What is missing" says generated proofs are incomplete for some safe code, and
  "very large functions and crates can exceed AnTT's step limit". The library has few functional
  contracts on collections and iterators, which `mpedb-sql` and the executor use everywhere.
- **Moving target.** mpedb is active (last commit 2026-11-22). A rewrite forks it.

Why (a) alone is not enough: the properties worth proving most (MVCC pin safety, the writer lock's
owner-death recovery) can't be proved at code level today. (c) admits that, and puts model proofs
there.

### Phased plan

Each milestone is useful on its own. The sizes are estimates for one person who knows Rattle's
proofs. With the 2-core rule for local builds, proofs run slowly: the cold `core` proof took
4,844 s natively in M4.3 at 4 threads under load.

| Phase | Work | Size | Milestone, useful by itself |
|---|---|---|---|
| P0 | A `mpedb-rattle` crate: CARGO1 `build.rs`, one trivial `core`-only export, the `rattle` feature wired into `mpedb-core` on `aarch64-apple-darwin` only, a differential-test scaffold, a CI job that builds unproved, a separate proof job (§6) | 2 to 5 days, depending on CARGO1's state | The integration route is proved out on the real workspace, and `cargo build` works with and without Rattle |
| P1 | Target 1, the WAL codec | 1 to 2 weeks | Recovery parses through a proved parser on the Mac. The differential and crash or power-loss suites pass with the feature on |
| P2 | Target 3, identity and `decide` | 1 to 2 weeks | The Lean theorems hold of the code, and the `.unspecified` gap is closed (it can also be fixed in Lean) |
| P3 | Target 2, the node format and `used_span`. Turn on only the cold uses first | 2 to 4 weeks | The lean-WAL argument is a theorem, and corrupt pages provably can't go out of bounds |
| P4 | Benchmarks of the accessors and the call overhead. Decide on the hot-path use | 2 to 3 days | A measured answer for the engine's hot path |
| P5 | Target 4a, keycode | 3 to 6 weeks | Proved index order |
| P6 | Target 4b, the pure MVCC rules plus a model proof of the pin protocol | 4 to 8+ weeks (research) | A machine-checked argument for DESIGN §4.3, replacing review |
| P7 (optional) | PySpell `interp.rs`/`ir.rs` (total under budget, no panic on hostile IR), the `sqlitefmt` reader, the `CompiledPlan::decode` validator, the RLS combinator | months, à la carte | Each hardens a security boundary that mpedb names |

---

## 6. Where the project should live (the user decides)

What all three options share on GitHub's macOS runners:

- **Hardware.** As I know them, the standard arm64 runners (`macos-14`/`-15`/`latest`) are an M1
  with 3 vCPU, 7 GB RAM and 14 GB of disk. That is from memory and not checked today.
- **Proving the library cold does not fit.** It is heavier than the runner on every axis: about 81
  minutes, `core`'s theorem peaking at 10.3 GiB, and a 6.6 GiB cache for core and std, 3.3 GiB of
  it core's (M4.3 README).
- **A core-only kernel helps but doesn't solve it.** It still needs `core`'s 3.3 GiB entry.
- **So CI has three options:**
  - (i) build *unproved* on the runner, which is cheap: rattle-mac says the library build takes
    10 to 20 minutes the first time, then it is cached;
  - (ii) prove on a self-hosted or larger runner, or on Modal (M4.3 did it at $0.71 for 3 runs on
    x86 Linux). I did not check whether an x86 `rattle` can prove for `--target aarch64-macos`.
    M4.3 shows that the native one proves for `x86_64-linux`;
  - (iii) download a prebuilt proof cache. Rattle's README warns: "Do not share AnTT's or Bazel's
    cache with people or jobs that you do not trust". So produce it yourself, and pin it by
    sha256.
- **Runners Rattle can't build on.** The Intel macOS runner, Linux, Windows and the wasm and
  Python wheel jobs must build with the feature off.
- **Release.** CI downloads `rattle-native-aarch64-macos-2026-12-19` (sha256-checked) and needs
  Xcode's command line tools. Rust and Cargo are already there.

| | New repo (`mpedb-rattle`) | Branch, or feature folder, in mpedb | Folder in the Rattle fork |
|---|---|---|---|
| Access to the code it replaces | Indirect. Kernels such as the B+tree accessors and `encode_wal_record_into` are private, so mpedb still needs seams (a feature and a few `pub(crate)` hooks), or the repo carries a patched mpedb, a fork or `[patch]` | Direct. The seams land where they are used | Indirect, same as a new repo, with mpedb vendored or as a submodule |
| Drift | mpedb pinned by commit; you bump on purpose | A long-lived *branch* drifts from an active `main`. A default-off feature *on main* doesn't drift, but puts Rattle files into mpedb | Couples mpedb's tests to compiler changes on `arm64-macos` |
| CI | Its own workflow: download rattle, cache the store, differential tests on `macos-latest`, proofs in a separate job (ii or iii). mpedb's CI is untouched | Add an arm64-only job beside `macos.yml`'s matrix. The other jobs build the feature off. Public repo, so standard runners are free. The proof job as before | Reuse `arm64-macos.yml` (macos-15, 300 min timeout) and its rattle build, so compiler regressions show up as mpedb failures. Noisy for a language repo |
| Licensing | Clean: mpedb is `LicenseRef-mpedb-1.0`, Rattle Apache-2.0. A separate repo keeps them apart | mpedb's own license covers it | Mixes mpedb's custom licence into an Apache-2.0 fork whose `main` mirrors upstream. Needs a NOTICE, and confuses the fork's purpose |
| Who it suits | Exploration, papers, a showcase with no risk to mpedb | The real incremental port that ships the kernels | A CARGO1 showcase, or an integration test for Rattle itself |

---

## Files of this study

| Path | What |
|---|---|
| `README.md` | this file |
| `tools/inventory.py` | the counting script (`python3 -I tools/inventory.py src > inventory.json`) |
| `inventory.json` | its output: per crate lines, dependencies, counts and top files |
| `src/` | the mpedb clone (`70543d176049`), read only |
