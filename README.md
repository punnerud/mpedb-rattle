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

## Plan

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

## Licensing

Not decided yet. mpedb is `LicenseRef-mpedb-1.0` and Rattle is Apache-2.0; this repo keeps them apart.
