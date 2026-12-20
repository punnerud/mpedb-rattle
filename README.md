# mpedb-rattle

Proved kernels for [mpedb](https://github.com/punnerud/mpedb), written in
[Rattle](https://github.com/punnerud/rattle/tree/arm64-macos) and linked into mpedb's Rust build on Apple
Silicon (M1 and newer).

mpedb stays a Rust project. This repo carries a few of its pure, byte-level kernels as Rattle code with
contracts, proves them, and lets mpedb use them behind a default-off Cargo feature. On every other target
mpedb builds exactly as before.

## Status

Planning. Nothing is ported yet. The read-only study that this plan comes from is in
[docs/STUDY.md](docs/STUDY.md) (mpedb at `70543d176049`), with its counts in `docs/inventory.json`.
[docs/BENCH0.md](docs/BENCH0.md) measures what Rattle kernels would do to mpedb's numbers against SQLite:
with today's baseline backend and call path every hot-path kernel is a net loss, and WAL decode is the
only kernel that is free (it is cold). An optimizing backend and a leaf-call ABI come first.
[docs/RFIX1.md](docs/RFIX1.md) turns BENCH0's plain-Rust speedups into five patches to mpedb
([`patches/`](patches)), which come before any Rattle work. [docs/WLOCK1.md](docs/WLOCK1.md) adds a
sixth patch: on macOS the writer lock becomes a word in the shared mapping instead of a `flock`
per transaction. It comes with a Lean proof of mutual exclusion, a bounded model checker and a
SIGKILL soak. [docs/FFIC1.md](docs/FFIC1.md) is a study, with a working experiment, of composing
proofs across the Rust/Rattle boundary on mpedb's key encoding: one contract in Rattle, its Rust
obligation generated and proved with Kani, and two rRETL lenses in AnTT for the representation.

## Plan

0. **The Rust fixes first** ([docs/RFIX1.md](docs/RFIX1.md), [`patches/`](patches)). BENCH0 found
   that plain-Rust changes to mpedb buy more against SQLite than any Rattle kernel can today, so
   they come before any port: single-copy copy-on-write, an inline compare for the 9-byte key,
   fewer meta-slot checksums per read, key-only probes in the page search, and `getenv` off the
   write path. They are five patches against `MPEDB_COMMIT`, kept here and not sent upstream.
   Together they take mpedb from 2.09x to 2.65x SQLite on point-insert, 6.16x to 7.10x on
   point-select, 2.00x to 2.48x on point-update and 1.90x to 2.13x on bulk-write (E cores, 15
   alternating rounds).
   - **WLOCK1** ([docs/WLOCK1.md](docs/WLOCK1.md), `patches/0006`) then replaces the macOS
     writer lock's `flock` pair with a CAS on a word in the lock area, `__ulock_wait` for waiting,
     and a takeover from an owner the kernel reports gone. `flock` stays as the fallback.
     - Measured on the P cores, 15 alternating rounds, against the series: mpedb/SQLite goes from
       2.39x to 2.83x on point-insert, 2.26x to 2.72x on point-update, 1.64x to 1.94x on
       contended-writes, and 1.43x to 1.85x with 4 writer processes.
     - Mutual exclusion is proved in Lean for any number of processes. The rest is checked over
       bounded configurations.
   - **WLOCK2** ([docs/WLOCK2.md](docs/WLOCK2.md), `patches/0007`, on top of 0006) adds an advisory
     queue behind the lock word, aimed at 0006's p99 with many writers: a release reserves the free
     lock for the next waiter that asks. The word itself changes exactly as in 0006, and the file
     format is unchanged.
     - Mutual exclusion is proved in Lean for any number of processes whatever the queue holds, and
       bounded bypass is checked for up to 3 processes. All tests and crash harnesses pass, and 14
       planted faults are caught.
     - Measured on four GitHub-hosted M1 runners, 60 paired rounds: at 16 writers p99 is 0.30x `flock`'s
       and 0.35x 0006's in every round, throughput unchanged within the noise; at 2 writers throughput is
       0.89x 0006's. Not yet measured on a Mac of our own.

   The Rattle steps below start from mpedb with these patches, since every kernel will be
   measured against it.
1. **Setup.** Pin mpedb (`MPEDB_COMMIT`, `tools/fetch-mpedb.sh`), get the native `rattle` from the fork's
   release, and build one empty kernel through `rattle-build` into a patched mpedb.
   - **FFIC1** ([docs/FFIC1.md](docs/FFIC1.md), [`ffic1/`](ffic1)) settles how a kernel's
     boundary is proved, before any kernel goes into mpedb. Its experiment builds the fixed-width
     part of the key encoding through `rattle-build` next to mpedb-types, in both directions:
     - the contract is written once in Rattle;
     - Kani proves mpedb's unmodified Rust against an obligation generated from that contract;
     - the layout and key-bytes lenses are AnTT lemmas beside the contracts.

     The join is a paper argument with a listed trusted base. On aarch64-macos there is no
     verdict, and on no target does a verdict cover a Rattle export that Rust calls.
2. **First kernel** — one of:
   - the WAL record codec (`mpedb-core/src/shm.rs:726-950`): encode/decode with a round-trip contract;
   - the rRETL identity and sync kernel: the identity preimage and decode, and the §13.2 sync decision
     table, which `lean/` already models and whose inputs can all be tested (1,024 of them).
3. **Then** the B+tree page format (`btree.rs:56-420`) and the order-preserving key encoding
   (`mpedb-types/src/keycode.rs`; FFIC1 has its fixed-width parts as an experiment, not wired into
   mpedb).
4. **Each kernel** gets differential tests against mpedb's Rust code, and CI on `macos-latest` (unproved
   build) with proofs in a separate job (see STUDY.md §6). Its boundary gets FFIC1's pieces: the
   import/export contracts, the generated Kani obligations (`ffic1/gen/obligations.py`), the
   generated layout lens (`ffic1/gen/layout.py`) and the mirror's `refl` vectors.

Out of scope for now: shared memory across processes (mmap, robust mutexes, futexes), which Rattle can't
express yet, and the binding crates. WLOCK1's lock word is plain Rust in mpedb for this reason; its
model and proof are in `wlock1/`.

## Layout

| Path | What |
|---|---|
| `kernels/` | the Rattle kernels, one crate each |
| `MPEDB_COMMIT` | the mpedb commit this repo builds against |
| `tools/fetch-mpedb.sh` | clones that commit into `upstream/` (ignored) |
| `tools/inventory.py` | the study's counting script: `python3 -I tools/inventory.py upstream > docs/inventory.json` |
| `docs/STUDY.md` | the study |
| `docs/BENCH0.md`, `bench0/` | the measurements before porting, and their code and scripts |
| `patches/` | patches to mpedb (`series`, `apply.sh`), under mpedb's licence: RFIX1's five plain-Rust speedups (0001-0005), WLOCK1's macOS writer lock word (0006) and WLOCK2's queue behind it (0007) |
| `docs/RFIX1.md`, `rfix1/` | RFIX1's tests and measurements against SQLite, and the scripts that made the patches and ran them |
| `docs/FFIC1.md`, `ffic1/` | FFIC1: composing proofs across the boundary. The Rattle crate `kc` with its contracts and lenses (`ffic1/rattle/kc`), the Rust side over mpedb (`ffic1/rust`), the generators (`ffic1/gen`), the Kani proofs (`ffic1/kani`), the combined program and its differential tests (`ffic1/prog`), the fault injection (`ffic1/faults`) |
| `docs/WLOCK1.md`, `wlock1/` | WLOCK1: the writer-lock study and design, the Lean proof (`wlock1/lean`), the model checker (`wlock1/model`), probes, test and benchmark scripts, and the 0006 commit message |
| `docs/WLOCK2.md`, `wlock2/` | WLOCK2: the wake-up trace and simulator, the Lean proof (`wlock2/lean`), the model checker (`wlock2/model`), tests, crash and planted-fault scripts, the benchmark (`wlock2/bench`, also as a GitHub workflow) and its results (`wlock2/results`) |

## Licensing

Not decided yet. mpedb is `LicenseRef-mpedb-1.0` and Rattle is Apache-2.0; this repo keeps them apart. The
files in `patches/` are changes to mpedb and are under mpedb's licence.
