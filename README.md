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
([`patches/`](patches)), which come before any Rattle work.

## Plan

0. **The Rust fixes first** ([docs/RFIX1.md](docs/RFIX1.md), [`patches/`](patches)). BENCH0 found
   that plain-Rust changes to mpedb buy more against SQLite than any Rattle kernel can today, so
   they come before any port: single-copy copy-on-write, an inline compare for the 9-byte key,
   fewer meta-slot checksums per read, key-only probes in the page search, and `getenv` off the
   write path. They are five patches against `MPEDB_COMMIT`, kept here and not sent upstream.
   Together they take mpedb from 2.09x to 2.65x SQLite on point-insert, 6.16x to 7.10x on
   point-select, 2.00x to 2.48x on point-update and 1.90x to 2.13x on bulk-write (E cores, 15
   alternating rounds).
   The Rattle steps below start from mpedb with these patches, since every kernel will be
   measured against it.
1. **Setup.** Pin mpedb (`MPEDB_COMMIT`, `tools/fetch-mpedb.sh`), get the native `rattle` from the fork's
   release, and build one empty kernel through `rattle-build` into a patched mpedb.
2. **First kernel** — one of:
   - the WAL record codec (`mpedb-core/src/shm.rs:726-950`): encode/decode with a round-trip contract;
   - the rRETL identity and sync kernel: the identity preimage and decode, and the §13.2 sync decision
     table, which `lean/` already models and whose inputs can all be tested (1,024 of them).
3. **Then** the B+tree page format (`btree.rs:56-420`) and the order-preserving key encoding
   (`mpedb-types/src/keycode.rs`).
4. **Each kernel** gets differential tests against mpedb's Rust code, and CI on `macos-latest` (unproved
   build) with proofs in a separate job (see STUDY.md §6).

Out of scope for now: shared memory across processes (mmap, robust mutexes, futexes), which Rattle can't
express yet, and the binding crates.

## Layout

| Path | What |
|---|---|
| `kernels/` | the Rattle kernels, one crate each |
| `MPEDB_COMMIT` | the mpedb commit this repo builds against |
| `tools/fetch-mpedb.sh` | clones that commit into `upstream/` (ignored) |
| `tools/inventory.py` | the study's counting script: `python3 -I tools/inventory.py upstream > docs/inventory.json` |
| `docs/STUDY.md` | the study |
| `docs/BENCH0.md`, `bench0/` | the measurements before porting, and their code and scripts |
| `patches/` | RFIX1: five plain-Rust speedups as patches to mpedb (`series`, `apply.sh`), under mpedb's licence |
| `docs/RFIX1.md`, `rfix1/` | RFIX1's tests and measurements against SQLite, and the scripts that made the patches and ran them |

## Licensing

Not decided yet. mpedb is `LicenseRef-mpedb-1.0` and Rattle is Apache-2.0; this repo keeps them apart. The
files in `patches/` are changes to mpedb and are under mpedb's licence.
