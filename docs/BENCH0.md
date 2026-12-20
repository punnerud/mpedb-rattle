# BENCH0: can Rattle kernels help mpedb's numbers against SQLite on Apple Silicon?

Date: 2026-12-20, at night. mpedb at `70543d176049` (`MPEDB_COMMIT`), the Rattle fork at `c45c24890`
(branch `arm64-macos`, read only). Nothing was ported. Everything here was measured, and every number
is copied from a run whose output is kept under `scratch/runs/` (ignored by git). The code and scripts
are in [`bench0/`](../bench0).

## 0. The answer in short

Measured at night on an M3 Pro, with the STDPROOF prover running beside. Part 1 and 2 numbers are
on P cores unless marked; part 3 and 4 numbers are on E cores, which keeps ratios but not absolutes
(see "Machine").

- **One call into Rattle costs 7.8-10.9 ns** (p50; p99 9.8-11.9 ns). A Rust `extern "C"` no-op costs
  0.74-0.81 ns. On E cores it is ~19 ns against 1.1 ns, and the first call on a new thread costs
  10-127 µs. That is 1.6 % of a 0.51 µs point-select per call and 0.2 % of a 4.3 µs point-insert.
  One call per operation is affordable, one per page is not (three pages: ~5 %).
- **The Rattle baseline backend is 8-14x slower than mpedb's Rust on compute kernels**:
  - keycode 11x, page search 10-14x;
  - WAL encode 55-150x, because it has no `memcpy`;
  - WAL decode only 1.6-3.8x, because the shared xxh3 dominates.

  All results were checked equal, including on corrupt inputs. **Variant B (LLVM) makes the page
  search 23-26x faster, at rustc's speed.**
- **In the cells against SQLite** (ratios as published: 1.96x insert, 5.95x select, 1.98x update),
  the profiles show:
  - only point-select has a large pure kernel: B+tree page search and cell access, ~50 %;
  - insert and update go to page copies in copy-on-write (memmove + memset, 22-33 %), the writer
    `flock` (15 %), the B+tree (16-21 %) and the engine (13-14 %);
  - keycode is 1-2 %. The WAL codec does not appear in the none-class cells.
- **Checks and redundant work cost more than any kernel could save.** Switched off in a local copy,
  end to end:
  - page validation: **+23 % point-select**. It defends against hostile bytes in the shared file,
    so a proof of mpedb's code can't remove it, but two thirds of its in-page cost needs no proof;
  - a single-copy COW without the zero fill: **+11-12 % insert/update**;
  - all four switches: +23-28 % on every cell.

  Most of this is plain Rust. Proofs would buy about 2 % (in-page bounds checks) plus a protocol-level
  claim about the meta recheck.
- **Recommendation: port nothing to a hot path yet.**
  - Prerequisites: an optimizing backend (variant B) and a leaf-call ABI without the adapter spills,
    the TLS lookup and the stack switch.
  - The only kernel that is free today is WAL decode, which is cold.
  - The fastest way to better numbers against SQLite is the plain-Rust list in §5.4.


---

## Machine, cores and night limits

- **Machine:** Apple M3 Pro, 11 cores (5 P, `hw.perflevel0`; 6 E, `hw.perflevel1`), 36 GiB, macOS 26.7.2
  (25G332). The E cores are cpu numbers 0-5 and the P cores 6-10: a run at QoS background only ever
  reported cpus 0-5 (`pthread_cpu_number_np`).
- **Toolchain:** Homebrew rustc 1.97.1 (LLVM 22.1.8), rustup's cargo 1.96.0 (Homebrew's cargo does not
  start here: `libllhttp`), Homebrew clang 22.1.8 for variant B, Apple clang 21 for the runtime's C half.
- **Rattle:** a copy of `rattle/scratch/m4-2/stage2/rattle` (sha256 `5da56f7c9996…`) in
  `scratch/bin/rattle`. The library objects came from a `cp -Rc` clone of CARGO1's store (same rattle
  sha256), so `core` was not recompiled. Variant B used a copy of the variant-B study's bootstrap
  compiler and its `core` interface and MIR (copied, not written).
- **Load:** the STDPROOF prover (`rattle theorem --crate-name std`, nice 10) ran the whole time at
  200-400 % CPU, load average 4-7. That matters for the core class: see below.
- **Rules followed:** everything under `nice -n 10`, cargo `-j 2`, temp files and `TMPDIR` under
  `scratch/`, each measurement capped at 1.5 s (0.25 s in `--quick`), no Docker, no Rosetta, nothing
  installed.

**Which cores ran.** macOS has no hard affinity. `taskpolicy -c background` (or QoS background) keeps a
thread on the E cores, and then the E cluster runs at a low and changing clock. Nothing forces the
P cores: QoS user-interactive prefers them, but with the prover holding P cores, a nice'd process was
moved to the E cores after one to three seconds. So `bench0` reads the core after every batch and
every row says where its batches ran (`P`, `E` or the share on E), and the tables below only compare
rows of the same class:

- **P class**: short processes (`--p --quick`, one section each), and only the rows marked `P`.
- **E class**: one full run with QoS background (`--e`); all rows `E`. The E cores' clock moves under
  them, so p50 and min differ by up to 4x within one row; ratios between rows of one run hold up
  better than the absolute values.

**Timing method.** The macOS clock ticks at 24 MHz (41.7 ns), too coarse for one call. Every number is
the time of a batch divided by its size (10,000 calls; 4,096 keys or probes; 64 WAL records), and p50,
p99 and min are over the batches. "Same results checked" means: the program asserts before timing
that the Rattle kernel and mpedb's Rust give identical outputs on the timed inputs and on adversarial
ones (listed with each kernel).

---

## 1. The cost of one call across the boundary

`bench0 call`: an empty Rattle export `b0_noop()`, `b0_xor(u64,u64)` and `b0_len(&[u8])`, through the
CARGO1 wrapper (`k::b0_noop()`, which first calls `rattle_runtime::init()`, a `Once`) and through the
raw `k::ffi` declaration, against a Rust `extern "C"` function with `#[inline(never)]` (an empty `asm!`
inside, so LLVM can't delete the call) and an inlined Rust function.

P class (rows marked P from `scratch/runs/micro/p-call-1.md`, `bench0-p-quick.md` and two earlier P runs;
range over the runs):

| call | p50 ns | p99 ns | min ns |
|---|--:|--:|--:|
| Rust, inlined (`a ^ b` inside a `black_box` chain) | 2.7-3.0 | 3.4-3.6 | 2.7-2.8 |
| loop with `black_box` only (the floor of the two rows above) | 1.3-2.0 | 1.3-2.6 | 1.3-1.8 |
| Rust `extern "C"` no-op, `#[inline(never)]` | **0.74-0.81** | 0.76-1.08 | 0.74-0.80 |
| Rust `extern "C"` `len(ptr, len)` | 0.76-0.96 | 0.82-1.03 | 0.75-0.95 |
| Rattle `b0_noop()` through the CARGO1 wrapper | **8.3-10.9** | 9.8-11.9 | 7.8-10.5 |
| Rattle `b0_noop()` raw `ffi` (after `init`) | 7.9-10.5 | 8.8-11.4 | 7.8-10.1 |
| Rattle `b0_xor(u64, u64)` | 8.5-9.6 | 9.8-12.2 | 8.4-9.1 |
| Rattle `b0_len(&[u8])` | 9.2-10.4 | 10.7-11.4 | 9.1-10.4 |
| first Rattle call on a new thread (spawn+call+join minus spawn+join) | 9.6-12.4 µs | | |

E class (`scratch/runs/micro/e-all.md`): Rust no-op 1.10 ns p50 / 1.09 min; Rattle no-op 20.4-72.6 ns
p50 / 19.3-19.5 min; `b0_xor` 87.7 / 24.7; `b0_len` 97.1 / 27.1; first call on a thread 41-127 µs.

So **one call into Rattle costs about 7.5-9 ns more than a Rust call on a P core (about 30-36 cycles),
and about 18 ns more on an E core**, whatever the arguments. The `Once` in the wrapper is free
(wrapper and raw `ffi` are the same). The cost is in the export itself, which I disassembled
(`otool -tv` of the linked `rattle.o`):

1. the symbol `_b0_noop` is a `b` to `k::b0_noop::adapter`;
2. the adapter stores all eight integer and eight FP argument registers to its frame (whatever the
   signature) and branches to `_enter`;
3. `_enter` saves six callee-saved registers, calls `pthread_getspecific` for the thread's Rattle
   state (and `_adopt_thread` on the first call: that is the 10 µs), finds the caller is not on a
   Rattle stack, takes the thread's cached borrowed 8 MiB stack, switches `sp`, reloads the
   arguments, calls the function through a register, then switches back and restores;
4. the function itself has the baseline prologue: a stack-limit check against `x27` and a frame.

**Against mpedb's budget.** The point-select cell runs at 1.98 M ops/s on this machine
(`RESULTS-macos-apple-m3-pro-11c.md`), 0.51 µs per op; point-insert at 231 k ops/s, 4.3 µs. One
Rattle call is 1.6 % of a point-select and 0.2 % of a point-insert. A point-select descends three
B+tree pages (the users tree of 50,000 rows has a root, 11 branches and 995 leaves), so a Rattle page
search would cost 3 calls, 25 ns, 5 % of the operation, before any kernel work. The call path alone
is affordable for one call per operation and not for one call per page or per key.

---

## 2. Kernel speed: Rattle against mpedb's own Rust

`bench0/rattle/k/src/lib.rt` holds faithful, unproved translations of three kernels, and
`bench0/src/main.rs` times them against mpedb's own code on the same inputs:

- **keycode** (`mpedb-types/src/keycode.rs:37-87`): `kc_encode_int` (`Value::Int`), `kc_encode_bytes`
  (TEXT/BLOB with the 0x00/0xff escape) and `kc_encode_ints` (a batch of 4,096 keys in one call).
  Against `mpedb_types::keycode::encode_value` itself, and against a Rust twin with the same
  slice-in/slice-out shape as the Rattle code (so codegen is compared alone). Checked equal on the
  4,096 timed ints, the 4,096 timed e-mails, an empty string and `00 00 01 00 ff 00`.
- **B+tree page search** (`btree.rs:56-445`): `bt_search(page, key)` = `check_node` + the binary search
  with `key_at`, which validates each probed cell's value part as `leaf_cell` does. Against verbatim
  copies of mpedb's private accessors (`bench0/src/rref.rs`, generated by `bench0/gen-rref.sh`). The
  pages are real: a users-shaped tree of 50,000 int keys with ~40-byte rows built by mpedb's own
  `btree::insert` on its `TestStore`. Checked equal on 19,320 (page, key) pairs: every timed probe, and
  a real leaf with one byte flipped (0x01, 0x80, 0xff) at every 7th offset, so header, slots, cells and
  value kinds are all corrupted somewhere. `bt_used_span` against the public `btree::used_span` on all
  1,006 node pages.
- **WAL record codec** (`shm.rs:803-950`): `wal_encode` (everything up to the trailer, with
  `used_span` per page; Rust appends the xxh3) and `wal_parse` (the structure; Rust checks the xxh3).
  Against the public `encode_wal_record` and `decode_wal_record`. Three records: a point write (root,
  branch and leaf of the users tree, 4,436 bytes, all SPLIT), 32 node pages (66,520 bytes), and 16 full
  overflow pages (65,740 bytes, FULL). Checked: the Rattle encoding plus the Rust checksum is
  byte-identical to `encode_wal_record`; decode agrees (valid or not, and every field and every
  rebuilt page image) on the record, on every truncation and on a byte flip at every third offset
  (136,696 truncations and 45,567 flips in all).

### P class

Rows marked P only (`scratch/runs/micro/p-*.md` and `scratch/runs/bench0-p-quick.md`). ns per key,
probe or record:

| kernel | mpedb Rust (as shipped) | Rust, Rattle's shape | Rattle baseline | Rattle / mpedb |
|---|--:|--:|--:|--:|
| keycode int, one call per key | 2.3-2.5 | 0.73-0.81 | 26.6-28.2 | **11x** |
| keycode int, 4,096 keys per call | | 0.73-0.81 | 21.3-23.3 | 9x (27x vs the twin) |
| keycode text, 19-byte e-mail | 10.6-12.0 | 9.5-10.4 | 94.5-102 | **8-9x** |
| leaf page: check_node + search | 59-66 | | 604-665 | **10x** |
| branch page: check_node + search | 39 | | 560 | **14x** |
| whole `btree::get` on the TestStore (3 pages, returns a `Vec`) | 220 | | | |
| WAL encode, point write (incl. xxh3 130 ns) | 318-327 | | 17,600-18,500 | **55x** |
| WAL decode, point write (incl. xxh3 130 ns) | 163-164 | | 602-607 | **3.7x** (structure alone: 450 vs ~33, 14x) |

### E class

One run, `scratch/runs/micro/e-all.md` (p50 / min):

| kernel | mpedb Rust | Rattle baseline | Rattle / mpedb (min) |
|---|--:|--:|--:|
| keycode int, per call | 19.4 / 9.7 | 402 / 103 | 11x |
| keycode text | 94 / 27 | 1,190 / 322 | 12x |
| leaf search | 314 / 104 | 7,079 / 2,730 | 26x |
| branch search | 304 / 78 | 5,547 / 2,928 | 38x |
| `used_span` | 39 / 20 | 578 / 163 | 8x |
| WAL encode, point write | 3,053 / 860 | 184,279 / 56,460 | 66x |
| WAL encode, 32 node pages | 36,575 / 10,262 | 2,357,423 / 1,530,766 | 149x |
| WAL encode, 16 overflow pages | 34,037 / 9,518 | 2,283,992 / 1,237,716 | 130x |
| WAL decode, point write | 1,397 / 515 | 7,174 / 1,954 | 3.8x |
| WAL decode, 32 node pages | 17,968 / 5,038 | 48,160 / 13,506 | 2.7x |
| WAL decode, 16 overflow pages | 17,506 / 4,911 | 11,352 / 8,051 | 1.6x |

**Why.** The baseline generator keeps every local in memory (`stur`/`ldur` around each operation,
visible in the disassembly of `k::b0_xor`), does not unroll, vectorize or inline across functions,
and has no `memcpy`/`memcmp`: the WAL encoder's page copies are byte loops, where mpedb's
`extend_from_slice` is a NEON `memcpy`. That is why encode is 55-150x slower and decode, which copies
nothing, only 1.6-4x (its time is dominated by the xxh3 that both sides compute in Rust). The
ratios are similar on P and E, a little worse on E.

### Variant B (LLVM) on the B+tree search

`bench0/vb/run.sh` builds one program three ways: the B+tree section of `lib.rt` verbatim (generated
by `bench0/vb/gen.sh`) plus a `main` that searches a 60-cell users-shaped leaf with 120 keys (half
hits), 10,000 rounds, 1.2 M searches, with a byte of the page and the key order changed each round so
nothing can be hoisted. All builds exit with the same status (131). CPU seconds, least and median of
5 interleaved runs (`timeit.py` from the variant-B study):

| build | E cores (`taskpolicy -c background`) min / median | default QoS min / median | first run (default) min |
|---|--:|--:|--:|
| Rattle baseline (`rattle-mac/build.sh`) | 6.994 / 8.097 s | 7.493 / 7.793 s | 0.869 s |
| variant B, LLVM -O2 | 0.287 / 0.314 s | 0.153 / 0.256 s | 0.034 s |
| variant B, LLVM -O3 | 0.301 / 0.310 s | 0.104 / 0.270 s | 0.033 s |
| rustc -O3, same source | 0.326 / 0.357 s | 0.115 / 0.343 s | 0.076 s |

**An optimizing backend makes this kernel 23-26x faster, which is as fast as rustc on the same source
(0.9-1.1x of rustc on the E cores, 0.4-0.9x in the default runs).** On the P core the baseline is 724
ns per search, in line with `bench0`'s 604-665 ns; variant B is about 27 ns. Variant B is unproved
and outside the compiler (its README says so): this is a measurement of what an optimizing arm64
backend could give, not something to ship. Variant B also needs a whole program from `main`, so it
was not linked into `bench0`, and the 8 ns call would still come on top.

---

## 3. Where mpedb's time goes in the cells against SQLite

`bench0/run-cells.sh night` builds mpedb-bench (`--release`, the workspace's `lto = "thin"`) from a
scratch copy of `upstream/` with `bench0/mpedb-bench-cells.patch`. The patch adds two filters and
changes no measurement: `BENCH0_CELLS` (which workloads run) and `BENCH0_CLASSES` (`none`/`commit`,
which classes run). It also records the cpu every 1,024 operations in a point cell and prints the
E/P share. The script then runs:

- the three point cells for mpedb and SQLite only (`--only mpedb,sqlite`), none-class;
- the bulk cell (`--io`, 256 MiB of 4,096-byte values);
- one profile per cell, of mpedb alone, with `/usr/bin/sample <pid> 60 1` attached for the whole run
  (1 ms interval).

PostgreSQL and Turso were not run. The commit class was not run: its time is the drive's `F_FULLFSYNC`,
which no kernel changes, and a fsync storm at night is what the fan rule is about.

**Media.** The harness wants a RAM disk for `--tmpfs` (`/Volumes/ramdisk` in the published run).
There is none on this machine, and making one (`hdiutil`/`diskutil`) is a system change. So
`--tmpfs` and `--disk` are directories under `scratch/` on the APFS SSD, and the harness says so
("cannot verify the filesystem ... ensure it is RAM-backed"). In the none-class cells that should
matter little, because nothing is synced and the files are in the page cache. Even so, these runs
are not the published configuration.

**Cores.** Night mode runs everything under `nice -n 10 taskpolicy -c background`. Every sample in
every cell was on an E core (`[BENCH0 cores: 751 E / 0 P samples]` and so on, in
`scratch/runs/cells-night/points.err`).

### The cells (`scratch/runs/cells-night/points.md`, `bulk.md`)

| cell (none-class) | mpedb ops/s | SQLite ops/s | mpedb / SQLite | published, M3 Pro (`RESULTS-macos-apple-m3-pro-11c.md`) |
|---|--:|--:|--:|--:|
| point-insert | 27,210 (p50 38 µs) | 13,916 (74 µs) | **1.96x** | 230,660 / 115,491 = 2.00x |
| point-select | 249,775 (4 µs) | 41,994 (24 µs) | **5.95x** | 1,975,698 / 320,201 = 6.17x |
| point-update | 30,971 (35 µs) | 15,621 (68 µs) | **1.98x** | 275,111 / 143,400 = 1.92x |
| bulk write, MiB/s | 300.0 | 170.4 | 1.76x | (no bulk table in that file) |
| bulk scan, MiB/s | 956.6 | 959.7 | 1.00x | |

**The night limits distort the absolute numbers by about 8x:** E cores at QoS background, nice 10,
and the prover beside them. The ratios to SQLite (the control group) are within 3-4 % of the
published daytime run. So the conclusions below rest on ratios and on profile shares, not on
absolute times. `run-cells.sh day` reruns the same thing without nice and taskpolicy, and honours
`RAMDISK=/Volumes/<ramdisk>` (see the commands at the end).

### Profiles (`scratch/runs/cells-night/prof-*.sample.txt`, summarized by `bench0/profile-summary.py`)

Self time inside the measured loop (`run_point`, or `run_bulk` for the mpedb write phase), as a
share of that subtree. The function names are demangled. Inlined code is charged to its caller.

**point-select** (684 samples), where mpedb is 6x ahead:

| where | % | the functions |
|---|--:|---|
| B+tree page search and cell access | **~50** | `leaf_cell` 14.3, `search` 8.9, `cell_bytes` 8.9, `_platform_memcmp` 6.6 (the 9-byte key compare), `branch_cell` 6.1, `btree::get` 2.2, `check_node` 1.5, `read_leaf_val` 1.2 |
| snapshot pin (meta slots) | **~15** | `Shm::read_meta_slot` 9.8 (the xxh3 of a 112-byte slot, inlined), `newest_meta_gated` 2.9, `claim_and_pin` 2.0, `claim_slot` 0.7 |
| SQL front end and executor | ~17 | `exec_select` 4.8, `run_plan` 2.0, `resolve_params` 1.6, `validate_enum_inputs` 1.6, `validate_policy_read` 1.0, two `select_has_*_call` 1.7, others |
| malloc/free (mimalloc), memmove | 7.6 | `mi_free` 3.2, `mi_malloc_aligned` 1.8, `_platform_memmove` 2.5 |
| row decode, keycode | 3.6 | `decode_column` 1.3, `mpedb-types` 2.3 |

**point-insert** (768 samples) and **point-update** (1,419 samples), where mpedb is 2x ahead:

| where | insert % | update % | the functions |
|---|--:|--:|---|
| page copies in copy-on-write | **33.0** | **22.0** | `_platform_memmove` 19.8 / 15.7 and `_platform_memset` 13.2 / 6.3, nearly all called from `pagestore::cow` (below) |
| the writer lock | **15.2** | **15.4** | `flock` (libsystem_kernel), the per-transaction `LOCK_EX`/`LOCK_UN` of `shm/os.rs` |
| B+tree | 16.4 | 20.6 | `leaf_cell`, `branch_cell`, `cell_bytes`, `search`, `check_node`, `insert_cell`, ... |
| shm/engine (commit, freelist, meta write) | 13.3 | 14.2 | `WriteTxn::commit` 2.1 / 2.0, `freelist_plan` 1.6 / 1.5, `write_meta_slot`, `read_meta_slot` |
| `getenv` | 3.3 | 3.7+ | `__findenv_locked` 2.6 / 3.7, `std::env::_var_os`: `SP_TRACE` is looked up with `std::env::var_os` on every `tree_root` and `set_tree_root` (`engine/write.rs:457-477`) |
| malloc/free | 5.3 | 6.9 | mimalloc |
| keycode | 1.0 | 1.6 | `keycode::encode_value` |

**bulk write** (169 samples of the mpedb insert phase): `btree::write_overflow` 37 % self (filling
fresh overflow pages: the inlined copies plus first-touch page faults, which `sample` charges to the
faulting instruction), `_platform_memmove` 9.5 %, `__findenv_locked` 6.5 %, the rest spread thin. The
scan ties SQLite at the same MiB/s, and both reach 20 % of raw `read`.

**Not in any profile: the WAL record codec.** `encode_wal_record`/`decode_wal_record` had 0 samples in
the none-class cells. They run only with a WAL durability mode, where one record is encoded per commit
next to an `F_FULLFSYNC`. **keycode** is 1-2 % at most.

### What this says about Rattle kernels

- **A pure, Rattle-shaped kernel is a large share in exactly one cell: point-select,** where page
  search and cell access are about half the time. It is also the cell where mpedb is already 6x
  ahead of SQLite. In insert and update the same code is 16-21 %.
- **The rest is not kernel-shaped.**
  - Page copies are `memcpy`/`memset`, already NEON in libsystem, and the Rattle baseline has no
    `memcpy`.
  - The lock is a syscall.
  - The meta checksum is xxh3, which mpedb calls from a crate.
  - The SQL front end and allocator are wide code, not a leaf.
- **Price of the obvious port.** Replace the page search with the measured Rattle kernel at today's
  backend, and on a P core:
  - per page: 600 ns plus a 9 ns call, instead of about 60 ns;
  - for the three pages of one point-select: about +1.6 µs on an op that takes 0.51 µs, so about
    4x slower;
  - mpedb would fall from 6x ahead of SQLite to about 1.5x.

  With a variant-B-class backend, the kernel matches rustc (part 2). What is left is three calls of
  8-9 ns, about 5 % of a point-select. That is a net loss of a few per cent, not a gain.


---

## 4. Where a proof could buy speed: the checks on the hot paths

What I looked for:
- runtime checks that a proved invariant would make unnecessary;
- re-validation of data mpedb itself wrote;
- the same checksum verified more than once.

Each candidate was priced alone (`bench0 misc` and `bench0 btree`, P class) and, where possible,
switched off in a local copy and run end to end.

**The local copy.** `scratch/mpedb-nochk` is `upstream/` plus `bench0/mpedb-bench-cells.patch` and
`bench0/mpedb-nochecks.patch`. It is one binary with four switches, each read once per process from
the environment:

| switch | what it turns off | file |
|---|---|---|
| `BENCH0_TRUST_PAGES=1` | `check_node` returns `Ok`; `key_at` reads the key without bounds checks and without validating the cell's value part | `btree.rs` |
| `BENCH0_CHEAP_RECHECK=1` | `claim_and_pin`'s second `newest_meta` (after the `SeqCst` fence, two xxh3-checked meta slots) becomes a read of the two raw `M_TXN_ID` words; durability `none` only | `shm/readers.rs` |
| `BENCH0_COW_ONECOPY=1` | `pagestore::cow` allocates with `alloc_raw` (no 4 KiB zero fill) and copies once, instead of `alloc` (memset) + copy to a stack buffer + copy back | `pagestore.rs` |
| `BENCH0_CACHE_ENV=1` | `SP_TRACE` read once, not `getenv` on every `tree_root`/`set_tree_root`/savepoint | `engine/write.rs`, `write/savepoint.rs` |

`bench0/run-nochecks.sh night` runs the three none-class point cells for each arm, alternating the
arms, 3 rounds, with SQLite once per round as the control. All 63 runs were on E cores only. The
output is in `scratch/runs/nochecks-night/`.

### End to end: median ops/s of 3 runs, change against `base`

| cell | base | TRUST_PAGES | CHEAP_RECHECK | COW_ONECOPY | CACHE_ENV | all four | SQLite |
|---|--:|--:|--:|--:|--:|--:|--:|
| point-insert | 29,770 | 31,001 (+4.1 %) | 29,095 (-2.3 %) | 32,981 (**+10.8 %**) | 29,752 (-0.1 %) | 38,037 (**+27.8 %**) | 13,202 |
| point-select | 272,723 | 335,532 (**+23.0 %**) | 287,494 (+5.4 %) | 277,892 (+1.9 %) | 272,501 (-0.1 %) | 335,770 (**+23.1 %**) | 44,161 |
| point-update | 31,227 | 32,391 (+3.7 %) | 29,925 (-4.2 %) | 35,036 (**+12.2 %**) | 31,640 (+1.3 %) | 38,589 (**+23.6 %**) | 15,688 |

**Noise.** The three base runs of point-select spread 271.7k-301.6k, which is 11 %. So with three runs
an effect below about 5 % is not resolved, and the signs of the small ones (CHEAP_RECHECK on writes,
CACHE_ENV) mean nothing.

The clear effects, where all three runs of the arm beat all three base runs:
- TRUST_PAGES on point-select;
- COW_ONECOPY on point-insert, and barely on point-update;
- "all four" on every cell.

"All four" on insert (+28 %) is more than the sum of its parts (+12 %). One of its runs was 59k, and
the median of three cannot settle this. A daytime run with `REPS=7` should.

### Each check priced alone (P class, ns)

| check | as shipped | without | per point-select | share of a 0.51 µs point-select |
|---|--:|--:|---|--:|
| xxh3_64 of one 112-byte meta slot (`read_meta_slot`) | 7.3 | 0 | 6 slot checks per read: 2 in `gate_cache_on_schema`, then 2 + 2 in `claim_and_pin` (pin, then recheck) | ~44 ns, **~9 %** |
| leaf `check_node` + search, all probed cells validated | 63-67 | | | |
| leaf `check_node` + search, probes check only the key's bounds (`check_and_search_keyonly`) | 47-48 | -17 | 1 leaf | ~3 % |
| leaf search with nothing checked (`search_trusted`) | 38-40 | -26 | 1 leaf + 2 branches (branch: 39 → 25) | ~10 % |
| 9-byte key compare, `<[u8]>::cmp` (a `memcmp` call) | 2.9-4.5 | | about 6 per leaf, 5-7 per branch | |
| 9-byte key compare as `(u8, u64 big-endian)`, inlined | 1.1-1.4 | -2 to -3 | about 18 compares | ~40 ns, **~8 %** |

The 9-byte compare isn't a check, but the profile put `_platform_memcmp` at 6.6 % of point-select,
so it is listed with the checks. It is plain Rust and needs no proof.

### Which checks a proof can remove, and which it cannot

1. **Page validation (`check_node`, `cell_bytes`, `leaf_cell`): +23 % on point-select end to end, about
   +4 % on the writes.** mpedb's own comment on `check_node` gives the reason for it: "Hostile bytes
   in the shared mapping must yield `Error::Corrupt`, never an out-of-bounds panic". The checks guard
   against a damaged file and against any other process that maps it.
   - **A proof of mpedb's writers cannot remove this part.** It covers only the code it proves, not
     the bytes in a shared file. Removing it means changing the threat model, not adding a proof.
   - **About two thirds of the in-page cost needs no proof at all.** `search` calls `key_at`, which
     calls `leaf_cell`, so every probed cell's value part is validated, though only the found cell's
     value is used. A key-only probe stays memory-safe: a bad offset or key length still gives
     `Corrupt`. It saved 17 of the 26 ns per leaf. On the corrupt pages it missed 15 value-part
     corruptions that full validation reports; every one of them sits in a cell the search does not
     return.
   - **What a proof can do:** take out the remaining bounds checks inside the search once
     `check_node` has bounded `nkeys` and `cell_start`. That is a Rattle-style invariant, "every
     slot read is inside the page", worth the last ~9 ns per leaf (~2 %).
2. **The meta checksum (~9 % of a point-select at 6 xxh3 per read).** This is the "checked more than
   once" case. One read verifies both slots up to three times inside about a microsecond. Measured:
   CHEAP_RECHECK, which removes 2 of the 6, gave +5.4 %, inside the noise.

   The slots protect against torn writes (`design/DESIGN.md`, lines 159-187), so the first
   check of each slot must stay. The recheck only asks "is my pin still the newest commit?". My
   argument that a raw `txn_id` compare answers it is this:
   - a torn slot can only make the reader retry;
   - it can never hide a newer, complete commit.

   That is a claim about the commit protocol, the kind of thing a model or protocol proof covers. I
   argued it here and did not prove it. The other redundant check, the second `newest_meta` in
   `gate_cache_on_schema`, can reuse the slot the pin read. That is a plain refactor.
3. **Copy-on-write page copy: +11-12 % on insert and update.** Not a check, but a cost that only
   exists for safety. `cow` zero-fills a fresh page (`alloc`) and then overwrites all of it. It also
   copies through a stack buffer, because `page()` and `page_mut()` both borrow the store.
   - `alloc_raw` already exists, and mpedb's own comment in `write_overflow` calls the memset
     "thrown away on the hot path".
   - The single copy needs two facts: source and target are different pages, and `page_mut` does
     not move the source. A safe `PageStore::copy_page(src, dst)` method gives the same result
     without a proof.
4. **`getenv` on the write path:** 3.3-3.7 % of the insert and update profiles (`__findenv_locked`).
   The A/B could not resolve it. This is a plain fix (a `OnceLock`, as other mpedb flags already
   use), not a proof.
5. **Others seen, not measured alone:**
   - `CompiledPlan::validate_enum_inputs` 1.6 % and `validate_policy_read` 1.0 % per execution in
     point-select. These check the parameters, not the plan. The plan blob's full `decode`
     validation happens once per thread (cached), so it is not hot.
   - The WAL record xxh3 is computed once on encode and once on decode (130 ns each on P), and
     decode runs only on recovery and catch-up. It is not verified twice anywhere I found.


---

## 5. Recommendation

**No Rattle kernel should go into a hot path of mpedb now. Today, every one I measured would make a
cell against SQLite worse, and in point-select a lot worse.**

1. **The kernel candidates, one by one.**
   - **B+tree page search.** This is the only pure kernel that is a large share of a cell: about
     50 % of point-select, 16-21 % of insert and update. With the baseline backend it is 10-14x
     slower than mpedb's Rust (600 ns against 60 ns per leaf). Ported now, point-select would run
     about 4x slower, and mpedb's lead over SQLite would fall from 6x to about 1.5x. With an
     optimizing backend (variant B, which matched rustc on this kernel) it breaks even with the Rust
     kernel before the call. The three calls per lookup then cost about 5 % of the operation. It
     becomes a candidate only once there is an optimizing backend and a cheap call.
   - **keycode.** 1-2 % of the profiles. Even free, it can't move a cell, and today it is 8-11x
     slower. Not worth porting for speed.
   - **WAL record codec.** Not in the none-class profiles at all. It runs once per durable commit,
     next to an `F_FULLFSYNC` of milliseconds (published commit-class point-insert p50: 3.0 ms with `durability=wal`, 7.0 ms with `commit`).
     Decode at 3.7x slower (+440 ns per record) is noise there, and recovery reads records once.
     Encode at 55-150x is not: 18 µs per point record, up to 2.3 ms for a 64 KiB record on E,
     because the baseline has no `memcpy`. So **WAL decode is the one place a Rattle kernel would
     cost nothing measurable today**. It is the right first kernel if the goal is a proved
     component rather than speed. Encode needs a real `memcpy` first.
2. **The Rattle prerequisites, in order.**
   1. **An optimizing backend.** Variant B: 23-26x over the baseline, at rustc's speed. Without it
      no kernel is fast enough for any hot path, and copies need a `memcpy`/`memmove` intrinsic that
      lowers to libsystem's.
   2. **A cheaper call.** Today it costs 8-9 ns on P and ~19 ns on E, 10x a Rust call. The
      disassembly shows where it goes:
      - an adapter that spills 16 argument registers;
      - `pthread_getspecific`;
      - a switch to the borrowed stack and back;
      - the stack-limit check.

      A **leaf-call ABI** would cut it to about the cost of a Rust `extern "C"` call (~1 ns). It
      applies to a proved, non-allocating, non-recursive function with bounded stack, called on the
      caller's stack: no adapter, no TLS lookup, no stack switch. Page search, keycode and WAL decode
      are all such leaves.
   3. **Or batch the boundary.** One call per operation, not per page. Example: a whole
      `btree::get` descent over page pointers that the Rust side supplies. That needs Rattle to see
      the page store, so it is a bigger port.
3. **What would make Rattle kernels a net loss.** Any of these:
   - the baseline backend on any hot path;
   - a call per page, per key or per cell, or a call on a thread's first use (10-127 µs to adopt
     the thread) in short-lived threads;
   - byte loops where mpedb now has NEON `memcpy` (page copy, WAL encode, overflow writes);
   - porting code that is 1-2 % of a cell, which can only add call cost.
4. **What buys points against SQLite now, in plain Rust, no Rattle or proof needed.** Measured or
   priced above, on this machine:
   - single-copy COW without the zero fill: **+11-12 % insert/update**;
   - probing only the keys in a page search, and validating only the cell that is returned:
     ~3 % point-select;
   - an inlined 9-byte key compare instead of `memcmp`: ~8 % point-select;
   - one meta-slot check per slot per read instead of three: up to ~6 % point-select;
   - `getenv` out of the write path: ~3 % insert/update in the profile.

   The writer `flock` (15 % of insert and update) is a syscall per transaction. Replacing it with a
   shared-memory lock word with crash-safe recovery is a protocol change. That is where a **model
   proof** (not a kernel) would earn its keep.
5. **Where proofs buy speed.** Small amounts, and only inside a page whose header has been checked,
   where a proof removes the bounds checks the header check already implies: ~2 % of a point-select.
   The large check costs (+23 % end to end) defend against hostile or damaged bytes in the shared
   file. A proof of mpedb's own code cannot remove those; only a weaker threat model can. A protocol
   proof of the meta-slot handshake would make the recheck cheap (the measured +5 % is inside the
   noise). Proofs are therefore not a speed lever here, except as a by-product of a leaf-call ABI
   that needs proved stack bounds anyway.


---

## 6. Exact commands

All from `/Volumes/StorSSD/mpedb-rattle`. `bench0/env.sh` sets:
- `TMPDIR=scratch/tmp`, `CARGO_TARGET_DIR=scratch/target`, `CARGO_BUILD_JOBS=2`;
- `RUSTC=/opt/homebrew/bin/rustc` and rustup's stable `cargo`;
- `RATTLE_BIN=scratch/bin/rattle` (a copy of the stage-2 rattle) and `RATTLE_STORE=scratch/rattle-store`.

```sh
tools/fetch-mpedb.sh                       # upstream/ at MPEDB_COMMIT
cp /Volumes/StorSSD/rattle/scratch/m4-2/stage2/rattle scratch/bin/rattle
cp -Rc /Volumes/StorSSD/rattle/scratch/cargo1/store scratch/rattle-store   # same rattle sha, core cached

# parts 1, 2 and the in-page prices of part 4 (bench0 = CARGO1 crate, unproved Rattle kernels)
bench0/gen-rref.sh                         # verbatim copies of mpedb's private btree accessors (ignored; run-micro.sh runs it)
bench0/run-micro.sh scratch/runs/micro     # P class: each section 3x as `bench0 <section> --p --quick`
                                           # E class: `bench0 all --e`; every row prints P / E / % E
#   single sections:  nice -n 10 scratch/target/release/bench0 {call|keycode|btree|misc|wal0|wal1|wal2} [--p|--e] [--quick]

# part 2, variant B (LLVM) on the page search
bench0/vb/run.sh                           # baseline vs variant B -O2/-O3 vs rustc -O3, timeit.py 5 runs
taskpolicy -c background bench0/vb/run.sh  # the E-core column

# part 3: mpedb vs SQLite cells + `sample` profiles (builds scratch/mpedb-work, target scratch/target-bench)
bench0/run-cells.sh night                  # nice 10 + taskpolicy -c background; media under scratch/
python3 -I bench0/profile-summary.py scratch/runs/cells-night/prof-point-select.sample.txt run_point 30
python3 -I bench0/profile-summary.py scratch/runs/cells-night/prof-bulk.sample.txt run_bulk 25

# part 4: the four switches, alternating, SQLite as control (builds scratch/mpedb-nochk)
REPS=3 bench0/run-nochecks.sh night
```

Inside the scripts the mpedb-bench calls are exactly:

```sh
BENCH0_CELLS=point-insert,point-select,point-update BENCH0_CLASSES=none \
  nice -n 10 taskpolicy -c background scratch/target-bench/release/mpedb-bench \
  --only mpedb,sqlite --tmpfs scratch/media-tmpfs --disk scratch/media-disk --out <run>/points.md
BENCH0_CELLS=none BENCH0_CLASSES=none \
  nice -n 10 taskpolicy -c background scratch/target-bench/release/mpedb-bench \
  --only mpedb,sqlite --tmpfs scratch/media-tmpfs --disk scratch/media-disk --io --out <run>/bulk.md
# profiles: the same with --only mpedb, one cell per process, then
/usr/bin/sample <pid> 60 1 -mayDie -file <run>/prof-<cell>.sample.txt
```

**Daytime rerun.** Use a quiet machine with no prover, and optionally a RAM disk as in mpedb's own
macOS run:

```sh
# optional RAM disk (a system change, so not done at night): 2 GiB
#   diskutil erasevolume APFS ramdisk $(hdiutil attach -nomount ram://4194304)
RAMDISK=/Volumes/ramdisk bench0/run-cells.sh day    # no nice, default QoS -> scratch/runs/cells-day
REPS=7 bench0/run-nochecks.sh day                   # -> scratch/runs/nochecks-day
bench0/run-micro.sh scratch/runs/micro-day          # P rows should then be P throughout
```

Expect the absolute numbers of part 3 to grow about 8x, back to the published 1.98 M point-selects/s.
The ratios against SQLite should stay where they are, and the part 4 percentages should get tighter.

