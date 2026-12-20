# RFIX1 patches to mpedb

Five plain-Rust speedups that [BENCH0](../docs/BENCH0.md) §4-§5 measured or priced, turned into
patches against mpedb at `MPEDB_COMMIT` (`70543d176049`). Commands and the raw numbers are in
[docs/RFIX1.md](../docs/RFIX1.md).

**Licence.** These patches are changes to mpedb and are under mpedb's licence
(`LicenseRef-mpedb-1.0`, the `LICENSE` file of mpedb). They are not covered by anything else in
this repository. They are kept here, in the private repo, and have not been sent upstream.

| patch | what | files |
|---|---|---|
| `0001-cow-single-copy.patch` | copy-on-write copies a page once, without zero-filling it first | `pagestore.rs`, `engine/freelist.rs`, `engine/tests.rs` |
| `0002-btree-inline-key-compare.patch` | the 9-byte key (an INT primary key) is compared inline, not with `memcmp` | `btree.rs`, `btree/tests.rs` |
| `0003-meta-fewer-checksums.patch` | one meta-slot xxh3 per `newest_meta` instead of two, none in the pin recheck | `shm/pages.rs`, `shm/readers.rs`, `shm/tests.rs` |
| `0004-btree-key-only-probes.patch` | page search probes check the key only; the match is decoded whole | `btree.rs`, `btree/tests.rs` |
| `0005-sp-trace-once.patch` | `SP_TRACE` is read once per process, not with `getenv` on every root lookup | `engine/write.rs`, `engine/write/savepoint.rs` |

Every patch applies to `MPEDB_COMMIT` on its own, and `series` lists them in an order in which they
also apply one after the other (any order works: no two patches touch the same lines or each
other's context). `apply.sh` applies them to `upstream/`:

```sh
tools/fetch-mpedb.sh                  # upstream/ at MPEDB_COMMIT
patches/apply.sh --check              # all of `series`, check only
patches/apply.sh                      # apply as working-tree changes
patches/apply.sh 0003-meta-fewer-checksums.patch   # one patch alone
patches/apply.sh --am --dir <checkout>             # as commits, into another checkout
```

## Results

Measured with BENCH0's `mpedb-bench` cells on the E cores of an M3 Pro. Each arm was built
separately: the pinned commit, each patch alone, and the series. There were 15 rounds with the arms
alternating, paired by round. Medians are shown, with [25th-75th percentile] and the number of
rounds in which the arm beat base. Commands, every table and the noise are in
[docs/RFIX1.md](../docs/RFIX1.md) §3.

| cell | mpedb / SQLite, base | mpedb / SQLite, series | series | 0001 | 0002 | 0003 | 0004 | 0005 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| point-insert | 2.09x | **2.65x** | +25.6 % [+20.8, +29.3] 15/15 | **+13.0 %** 15/15 | +0.8 % 8/15 | -1.8 % 5/15 | -2.6 % 6/15 | +4.9 % 12/15 |
| point-select | 6.16x | **7.10x** | +17.9 % [+13.2, +28.4] 14/15 | -1.8 % 5/15 | +2.4 % 11/15 | **+7.2 %** 11/15 | **+6.7 %** 13/15 | -2.0 % 7/15 |
| point-update | 2.00x | **2.48x** | +22.5 % [+17.5, +27.0] 14/15 | **+15.9 %** 13/15 | +2.2 % 9/15 | +1.4 % 8/15 | +3.1 % 9/15 | +5.0 % 9/15 |
| bulk-write | 1.90x | **2.13x** | +11.7 % [+5.2, +21.4] 14/15 | +1.5 % 8/15 | +7.0 % 9/15 | +5.4 % 10/15 | -5.7 % 6/15 | +9.0 % 11/15 |

How to read the table:
- Base's own spread over the 15 rounds (max/min) was 24-35 % on the point cells and 64 % on
  bulk-write, as expected of E cores with other load on the machine.
- A patch's effect counts only where it lands on the cells that patch targets. That is 0001 and
  0005 on writes, and 0002, 0003 and 0004 on select.
- 0002's +2.4 % cannot be told apart from noise in these runs. BENCH0 priced it at ~8 %.
  `docs/RFIX1.md` gives the daytime rerun command for a quieter measurement.

## Per-patch notes

### 0001: single-copy copy-on-write

`pagestore::cow` used to do `alloc()` (a full-page `fill(0)`), copy the source page into a 4 KiB
stack buffer, and copy the buffer into the new page: a memset and two copies, for a page whose
every byte the copy then defines. The stack buffer was there because `page` and `page_mut` both
borrow the store.

- New trait method `PageStore::alloc_copy(src)`. Its default (`alloc_copy_buffered`) is exactly the
  old code, so `TestStore` and every other store behave as before.
- `WriteTxn` overrides it: `alloc_raw()` (no fill), then one `copy_from_slice` from
  `shm.page(src)` into `shm.page_mut_unchecked(id)`. That is `alloc_raw`'s contract ("leave no
  byte undefined"): the copy writes all `PAGE_SIZE` bytes.
- The two slices are into one mapping. They are disjoint because `id != src`: `src` is a
  committed page reachable from the snapshot, and `alloc_id` hands out pages from the reusable
  pool or above the high-water mark, never a live one. The patch checks `id != src` anyway and
  returns `Error::Internal`, because equal ids would alias.
- With a FULL savepoint open (`sp_layers` non-empty) it takes the default path. `page_mut`
  journals a new page's pre-image on its first mutation; with `alloc` that image is the zero page.
  A non-zero image would not be observable (a rollback returns the page to the pool and the next
  `alloc` zeroes it), but the patch keeps the journal byte-identical instead of relying on that.
  Autocommit `execute` opens no full savepoint, so the hot path is the one-copy path.
- `page_mut`'s other duty, the COW check (page must be dirty), holds: `alloc_raw` marks the page
  dirty.
- No byte from the shared file is interpreted here; copying is the same as before.

Test: `engine::tests::alloc_copy_is_an_exact_copy_on_both_paths` churns a table so the pool holds
freed pages with stale non-zero bytes, checks that `alloc_copy` really got such a page, and that
the result equals the source on the one-copy path and on the savepoint path, that the source is
unchanged, and that page accounting verifies. A mutant that copies only half the page fails it.

### 0002: inline compare for the 9-byte key

`search` compared probed keys with `<[u8]>::cmp`, a call into `memcmp`. `keycode` makes nine bytes
of an INT, TIMESTAMP, DATE, TIME or FLOAT key (a tag byte and a big-endian u64), so that is the key
of almost every row tree. `key_cmp(a, b)` compares two 9-byte keys as `(u8, u64 big-endian)` and
everything else with the slice compare.

- Same order: for equal-length byte strings, lexicographic order is the order of the first byte,
  then of the next eight read as a big-endian integer.
- Touches no validation: the key slices are the ones `key_at` returned, bounds-checked as before.

Test: `btree::tests::key_cmp_is_memcmp_order` compares `key_cmp` with `<[u8]>::cmp` on every pair
of about 2,500 keys: extremes at each byte position (lengths 8, 9 and 10), real keycode INT keys,
and random 9-byte keys with a shared tag half the time.

### 0003: fewer meta-slot checksums per read

A point-select read the meta slots three times (BENCH0 §4): `gate_cache_on_schema` →
`refresh_schema_if_stale` → `newest_meta` (2 xxh3), then `claim_and_pin`'s pin (2) and its recheck
after the SeqCst fence (2). Six xxh3 of 112 bytes, about 9 % of a point-select. With the patch: 1,
1 and 0.

**What changed.**

1. `newest_meta_gated` first tries `newest_meta_one_checksum`: load both raw `M_TXN_ID` words,
   validate (full `read_meta_slot`, checksum included) only the slot with the higher word, and
   return it only if it is within the gate and the other slot's word, loaded again after the
   validation, is lower than the validated `txn_id`. Equal words, a word above the gate, a failed
   checksum: `None`, and the unchanged two-slot read runs.
2. `claim_and_pin`'s recheck first asks `pin_still_newest(meta)`: is the pinned slot's word still
   `meta.txn_id`, and the other slot's word below it? If yes, the pin stands. If no, the unchanged
   full recheck (`newest_meta` and compare) runs, which re-pins or accepts as before. `false` never
   means "re-pin" by itself, so a damaged slot can cost the slow path and nothing else; in
   particular a torn slot with a high word cannot make readers spin.

**Why it stays correct under concurrent writers** (mpedb `design/DESIGN.md` §4.1, §4.3):

- Commit publication (§4.1, `write_meta_slot`): `fence(Release)`, then the body fields with the
  txn word FIRST, then the checksum (Release). A commit writes the slot that does not hold the
  newest commit, under the writer lock, with txn ids increasing. The only other writers of a meta
  slot are format, WAL recovery and backup restore, which also go through `write_meta_slot`; WAL
  recovery writes both slots with the same txn id, which both fast paths treat as "fall back".
- So a commit newer than T, finished or still in flight, shows as the other slot's word above T,
  or (two commits on) as the pinned slot's word moved away from T.
- The recheck (§4.3 step 4) exists for one race: a writer W whose reader-table scan missed our
  pin. W can only reuse a page of snapshot T if commit T+1 freed it, so T+1 was published before W
  took the lock. The paired SeqCst fences order W's fence before ours, so every store that
  happens-before W's fence is visible to loads after our fence. The full recheck relies on that
  for T+1's checksum; T+1's txn word is stored earlier by the same writer and gets the same
  guarantee. `pin_still_newest` loads the words after our fence, where the full recheck loads the
  checksums. So whenever the full recheck would see T+1, the fast check sees T+1's word and falls
  back.
- `newest_meta` itself never promised a snapshot of both slots at one instant: the two-slot read
  loads A, then B. The other slot can only change its answer by validating with a higher
  `txn_id`, and that `txn_id` is the word itself. The fast path loads that word after the
  validated read, so it sees the other slot no earlier than the two-slot read would. Freshness is
  the recheck's job, as before.

**Why it stays correct under torn writes and damaged bytes:**

- Torn write (writer killed mid-publish, or a sub-sector tear, §4.1a): the word moved, the
  checksum did not. A torn slot with a high word is the one `newest_meta_one_checksum` validates;
  it fails and the two-slot read runs, which skips it as before. In the recheck, the moved word
  sends us to the full recheck.
- Every `MetaSnapshot` handed out is still a copy validated by `read_meta_slot`. Nothing reads a
  root, a high-water mark or a schema generation from an unvalidated word. An unvalidated word is
  only ever used to decide "skip the fast path" or, in the recheck, "no newer commit has started".
- One input behaves differently, and only in its timing: damage that changes the pinned slot's
  body or checksum but not its txn word, landing in the ~100 ns between the pin's read and the
  recheck. The full recheck would see that slot fail and re-pin to the older slot; the fast check
  keeps the pin, whose fields were validated at pin time. The same damage arriving just after the
  full recheck is unseen by the original too, so this is an outcome the original also produces
  under another timing, and no unvalidated byte is used. The next read validates the slot again
  and refuses it. A writer able to forge an xxh3 (it is not keyed) defeats both versions alike;
  the checksum defends against tearing, not forgery, as §4.1 says.

**Which check moved where:**

| check | before | after |
|---|---|---|
| xxh3 of the newer slot in `newest_meta` | every call | every call (the slot with the higher word) |
| xxh3 of the older slot in `newest_meta` | every call | only when the fast path declines (equal words, newest slot invalid or above the gate, the other word not below) |
| the recheck's two xxh3 | every pin | only when a txn word says a commit landed or a slot is damaged |
| raw txn-word loads | 4 in the ungated retry loop's error path | +3 per `newest_meta`, +2 per recheck |

Tests (`shm::tests`):
- `one_checksum_newest_meta_matches_the_two_slot_read_on_damage`: slots A = txn 2, B = txn 1;
  every byte of both slots' checksummed region and checksum (0..120), flipped by 0x01, 0x80 and
  0xff, under gates 0, 1, 2, 3 and `u64::MAX`. `newest_meta_gated` must equal the unchanged
  two-slot read every time, refusal included (720 damaged states × 5 gates). Then both slots
  damaged: `newest_meta` must be `Corrupt`.
- `pin_recheck_without_checksum_refuses_what_it_must`: an in-flight commit (B's word raised to 3,
  checksum still txn 1's) makes `pin_still_newest` false, `newest_meta` still returns txn 2, and
  `claim_and_pin` pins txn 2 and terminates; the pinned slot's own word moved, equal words, and a
  whole newer commit all make it false, and the last re-pins to the new commit.
- Mutants checked: without the gate filter, or without the other-word condition in the recheck,
  these tests fail.

### 0004: key-only probes in the page search

`search` called `key_at`, which called `leaf_cell` (or `branch_cell`) for every probed cell and so
decoded and validated each probed cell's value part, though only the matched cell is used.

**Which check moves where:**

| check, per probed cell | before (`key_at` → `leaf_cell`/`branch_cell`) | after |
|---|---|---|
| cell offset in `[HDR, PAGE_SIZE)` (`cell_bytes`) | every probe | every probe (unchanged) |
| cell long enough for the length prefix (+ vkind on a leaf) | every probe | every probe, same messages |
| key inside the page | every probe | every probe, same message |
| leaf vkind known / not reserved | every probe | the matched cell (in `search`), and every cell any reader decodes |
| inline length; overflow, extent, external refs (lengths, sizes agree, no overflow) | every probe | the matched cell (in `search`), and every cell any reader decodes |
| branch child pointer inside the page | every probe | the matched separator (in `search`), and the cell `branch_child` takes the child from |
| page header (`check_node`) | every page | every page (unchanged) |

**Why no byte that is used goes unvalidated:**

- A probe uses the key bytes only (to compare). Those are bounds-checked exactly as before.
- An `Ok(i)` match is decoded whole (`leaf_cell`/`branch_cell`) inside `search`, before it
  returns, so every caller sees the matched cell exactly as validated as before, and before it
  acts on it: insert-only reports "exists" from it, and `delete_rec` COWs the page on it. The
  error for a damaged match is the same error from the same function.
- A descent's child comes from `branch_child`, which decodes the cell it reads (`branch_cell`),
  or from the header for index 0. `set_branch_child` only runs on an index `branch_child` just
  validated.
- Every value reader (`get`, `value_loc`, the cursor, `leaf_cell_len` in `fits`/`compact`/split)
  goes through `leaf_cell`, unchanged.

**What is no longer reported:** damage in the value part of a cell that a search passes over
without matching. That cell was only ever checked if it happened to be on that key's probe path:
the ~log₂(n) probed cells of a page, not the others. A search never validated the cells off its
path, so no caller could rely on it, and nothing in the operation reads those bytes. They are
refused when anything decodes that cell.

Tests (`btree::tests`):
- `key_only_probes_refuse_every_damaged_byte_they_use`: a real branch page and a real leaf of a
  600-key tree with inline and overflow values; every offset flipped by 0x01, 0x80 and 0xff, every
  key of the page plus the gaps between them. Against the old decode-every-probe search kept in
  the test: no panic; never a refusal where the old search answered; the same answer whenever the
  old search answered; every match decodes whole; and where the old search refused and the new
  one answers, every key on the new probe path reads cleanly (so the damage was past a key on the
  path). The test also asserts that this last case occurs, so it does exercise the change.
- `damaged_bytes_a_lookup_uses_are_still_refused`: the matched cell's vkind (9, and the reserved
  3), its inline length, and the first probe's key length and slot. `get`, `value_loc`,
  insert-only, upsert and `delete` must all return `Corrupt`.
- Mutant checked: without the decode of the match in `search`, both tests fail (insert-only
  reports a damaged match as existing).

### 0005: `getenv` off the write path

`SP_TRACE` was read with `std::env::var_os` on every `tree_root` and `set_tree_root` and in the
savepoint paths, several times per point write; libc's `getenv` scans the environment under a lock
(`__findenv_locked`, 3.3-3.7 % of the insert/update profiles in BENCH0 §3). It is now a
`LazyLock<bool>` read once per process, the pattern `msync_per_run` and `wal_ckpt_threshold`
already use. Same output when it is set before the process starts, which is how a debugging switch
is used; setting it in the middle of a run no longer takes effect. No other `getenv` is left on the
write path (the others are already `LazyLock`s or on open, compile or configuration paths).

## Tests run

Every patch alone, and the series, were tested with `rfix1/check.sh`:
- clippy with `-D warnings` on `mpedb-types`, `mpedb-core` and `mpedb` (all targets);
- `cargo test` for each of those three crates.

All passed, with 0 failures. The series additionally had:
- workspace clippy, with clippy 0.1.96 and 0.1.100;
- clippy for `mpedb-redis`;
- the tests of `mpedb-cli`, `mpedb-mirror`, `mpedb-proc`, `mpedb-testkit` (the differential
  tests) and `mpedb-redis`. Together with the three crates above, these are every direct user of
  `mpedb-core`;
- the nine crash harnesses of mpedb's macOS CI;
- the long-haul differential tests in release: 2,000 programs against sqlite3, and 1,000
  three-way programs with PostgreSQL 16.

All passed. Exact output, and the list of what was not run and why, are in
[docs/RFIX1.md](../docs/RFIX1.md) §2.

The tests the patches add, all passing:

| patch | test |
|---|---|
| 0001 | `engine::tests::alloc_copy_is_an_exact_copy_on_both_paths` |
| 0002 | `btree::tests::key_cmp_is_memcmp_order` |
| 0003 | `shm::tests::one_checksum_newest_meta_matches_the_two_slot_read_on_damage`, `shm::tests::pin_recheck_without_checksum_refuses_what_it_must` |
| 0004 | `btree::tests::key_only_probes_refuse_every_damaged_byte_they_use`, `btree::tests::damaged_bytes_a_lookup_uses_are_still_refused` |
| 0005 | none (no behaviour to test beyond the existing suites) |

Each new test of 0001, 0003 and 0004 was also run against a deliberately broken version of its
patch, and failed as it should. Those mutants are listed in the per-patch notes above.
