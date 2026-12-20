# RFIX1: BENCH0's plain-Rust speedups as patches to mpedb

Date: 2026-12-20. mpedb at `70543d176049` (`MPEDB_COMMIT`). The five patches, their notes and the
validation argument are in [`patches/`](../patches) ([README](../patches/README.md)). This file
has the commands and the numbers. Every number is copied from output kept under `scratch/`
(ignored by git): `scratch/rfix1/logs/` for builds and tests, `scratch/runs/rfix1-*` for the
benchmarks.

## 0. The answer in short

- **The five patches together make mpedb faster than unpatched mpedb in every cell, and widen its
  lead over SQLite.** Median of 15 alternating rounds on the E cores of an M3 Pro, paired by round:

  | cell | mpedb / SQLite before | after (series) | series against base | rounds faster |
  |---|--:|--:|--:|--:|
  | point-insert | 2.09x | **2.65x** | +25.6 % | 15/15 |
  | point-select | 6.16x | **7.10x** | +17.9 % | 14/15 |
  | point-update | 2.00x | **2.48x** | +22.5 % | 14/15 |
  | bulk-write (256 MiB of 4 KiB blobs) | 1.90x | **2.13x** | +11.7 % | 14/15 |
  | bulk-scan | 1.03x | 1.10x | +7.4 % | 9/15 (noise) |

- **Each patch alone** (same runs; the noise is large on E cores, see §3):
  - 0001 single-copy COW: **+13.0 % insert (15/15), +15.9 % update (13/15)**. BENCH0 priced it at
    +11-12 %.
  - 0002 inline 9-byte compare: +2.4 % select (11/15). That is inside the noise, and below BENCH0's
    ~8 %.
  - 0003 fewer meta checksums: **+7.2 % select (11/15)**. BENCH0 priced it at up to ~6 %.
  - 0004 key-only probes: **+6.7 % select (13/15)**. BENCH0 priced it at ~3 %.
  - 0005 `getenv` once: +4.9 % insert (12/15), +5.0 % update (9/15). BENCH0 priced it at ~3 %.
  - The five single medians do not add up to the series: +14.3 % on insert against +25.6 %,
    +12.5 % on select against +17.9 %, and +27.6 % on update against +22.5 %. So the sum is lower
    on two cells and higher on one. Medians of noisy paired ratios need not add up,
    and this run cannot separate interaction from noise. The per-patch figures are the less
    certain ones; the series figures are the ones to quote.
- **No test regressed**, for each patch alone and for the series:
  - clippy is clean;
  - all tests pass;
  - the crash harnesses of mpedb's macOS CI pass on the series;
  - the differential tests pass on the series, including the long-hauls: 2,000 programs against
    sqlite3 and 1,000 three-way programs with PostgreSQL (§2).
- **Validation stays the security boundary.** Patches 0003 and 0004 move checks; they do not drop
  any that guard a byte that is used. The argument and the which-check-moves-where tables are in
  [patches/README.md](../patches/README.md), with tests that damage pages and meta slots byte by
  byte and require the patched code to refuse what it must.

## 1. Setup

- The working clone is `scratch/rfix1/work`, a clone of `upstream/` at `MPEDB_COMMIT` with no remote.
- Branches:
  - `base` is `MPEDB_COMMIT`;
  - `fix1`..`fix5` each have one commit on `base`;
  - `series` has the five commits cherry-picked in order.
- Scripts are in [`rfix1/`](../rfix1). State, logs and builds go to `scratch/rfix1/`:
  - `env.sh`: rustup stable 1.96 for clippy and the tests, `CARGO_BUILD_JOBS=2`, and TMPDIR and
    `MPEDB_TEST_DIR` under `scratch/`;
  - `check.sh <branch> [full]`: clippy and the tests of one branch, under `nice -n 10`;
  - `crash.sh`: the macOS CI crash harnesses, and the long-haul differential, on the series;
  - `build-bench.sh`: one release `mpedb-bench` per arm, with `bench0/mpedb-bench-cells.patch` on
    top. That patch only filters the cells and samples the P/E core, as in BENCH0. The toolchain is
    `bench0/env.sh`'s: Homebrew rustc 1.97.1, as in BENCH0;
  - `run-ab.sh night|day`: the alternating A/B run, then `summarize.py`;
  - `make-patches.sh`: exports each `fixN` tree as one commit on `MPEDB_COMMIT`, with its message
    from `rfix1/msgs/` and a fixed date, using `git format-patch`. It checks:
    - each patch applies alone;
    - the series applies in order;
    - the series applied with `git am` gives exactly the tree of the tested `series` branch.

    A rerun reproduces the patches byte for byte.

Output of `make-patches.sh`:

```
alone ok: 0001-cow-single-copy.patch
alone ok: 0002-btree-inline-key-compare.patch
alone ok: 0003-meta-fewer-checksums.patch
alone ok: 0004-btree-key-only-probes.patch
alone ok: 0005-sp-trace-once.patch
apply.sh: 5 patch(es) apply cleanly to /Volumes/StorSSD/mpedb-rattle/scratch/rfix1/wt/patchcheck
series applied with git am == tested series tree
```

`apply.sh --check` also passed with all five patches in reverse order, and with 0004 before 0002
(the two patches that touch `search`).

## 2. Tests

Commands: `rfix1/check.sh series full`, then `rfix1/check.sh fixN` for N = 1..5. Exact step
lines from `scratch/rfix1/logs/check-*.log`:

```
=== [series] clippy rc=0 secs=34          cargo clippy -p mpedb-types -p mpedb-core -p mpedb --all-targets -- -D warnings
=== [series] test-types rc=0 secs=11      cargo test -p mpedb-types
=== [series] test-core rc=0 secs=51       cargo test -p mpedb-core
=== [series] test-mpedb rc=0 secs=76      cargo test -p mpedb
=== [series] clippy-ws rc=0 secs=166      cargo clippy --workspace --exclude mpedb-py --all-targets -- -D warnings   (clippy 0.1.96)
=== [series] clippy-ws-1.100 rc=0 secs=143   the same with toolchain 1.100.0 (clippy 0.1.100)
=== [series] clippy-redis rc=0 secs=40    cargo clippy --manifest-path crates/mpedb-redis/Cargo.toml --all-targets -- -D warnings
=== [series] test-cli rc=0 secs=123       cargo test -p mpedb-cli
=== [series] test-mirror rc=0 secs=90     cargo test -p mpedb-mirror
=== [series] test-proc rc=0 secs=5        cargo test -p mpedb-proc
=== [series] test-testkit rc=0 secs=15    cargo test -p mpedb-testkit   (differential_200_programs, three_way_100_programs)
=== [series] test-redis rc=0 secs=79      cargo test --manifest-path crates/mpedb-redis/Cargo.toml
=== [fix1] clippy rc=0 secs=22    test-types rc=0 secs=2   test-core rc=0 secs=68   test-mpedb rc=0 secs=79
=== [fix2] clippy rc=0 secs=31    test-types rc=0 secs=2   test-core rc=0 secs=65   test-mpedb rc=0 secs=90
=== [fix3] clippy rc=0 secs=33    test-types rc=0 secs=3   test-core rc=0 secs=70   test-mpedb rc=0 secs=71
=== [fix4] clippy rc=0 secs=18    test-types rc=0 secs=2   test-core rc=0 secs=60   test-mpedb rc=0 secs=68
=== [fix5] clippy rc=0 secs=23    test-types rc=0 secs=1   test-core rc=0 secs=65   test-mpedb rc=0 secs=79
```

- **Totals.** Summed over the `test result:` lines:
  - series (full): 2003 passed, 0 failed, 38 ignored;
  - fix1 and fix2: 1686 passed each;
  - fix3 and fix4: 1687 passed each;
  - fix5: 1685 passed. Patch 0005 adds no test; 0001 and 0002 add one each, 0003 and 0004 two each.
  - Every single-patch run had 0 failed and 19 ignored.
- The only warning in the logs is upstream's own manifest warning, "unused workspace dependency
  `mpedb-host`".
- **Crash and recovery tests.** These are in the unit suites of `mpedb-core` and `mpedb`: WAL
  recovery, torn async tails, orphan recovery and reboot replay, 58 of them by name. They ran in
  every check above.
- **Differential against sqlite3.** `differential_200_programs` (bundled sqlite3) and
  `three_way_100_programs` (sqlite3 and PostgreSQL 16) passed in `test-testkit`.

**Crash harnesses and the long-haul differential, on the series** (`rfix1/crash.sh`, log
`scratch/rfix1/logs/crash-series.log`):
- The harnesses are the same nine runs as mpedb's macOS CI step "the crash harnesses". They used a
  debug `mpedb-cli` built from the series and ran under `nice -n 10 taskpolicy -b`, with every
  `--dir` under `scratch/tmp`.
- None was shortened below CI's settings. They are CI's short settings, not the Linux soak.

```
rc=0 crash --waves 3 --children 4                 crash: waves=3 children/wave=4 killed=12 parent-observed EOWNERDEAD recoveries=3 — all invariants held
rc=0 stress --workers 4 --secs 8 --mode mixed     stress mixed: workers=4 secs=8 ops=39975 ok=31233 expected-conflicts=8742 throughput=4979 ops/s; verify: ok
rc=0 powerloss --rounds 3 --workers 2 --durability wal     powerloss[wal]: rounds=3 workers/round=2 rounds-with-truncated-tail=3 — all invariants held
rc=0 powerloss --rounds 2 --workers 2 --durability async   powerloss[async]: rounds=2 workers/round=2 rounds-with-truncated-tail=2 — all invariants held
rc=0 queue-collide --secs 8                       queue-collide ok: tasks=48 kills=2 clean_exits=138 bad_exits=0 sum_hits=48 reruns=0 max_attempts=2
rc=0 mirror-collide --mode pull --writers 2 --secs 8   mirror-collide(pull): writers=2 secs=8 daemon-kills=37 final-drain=13 rows=14 verify=ok — no data lost or duplicated across kills
rc=0 collide --writers 4 --total 400 --drop-rate 0 --durability commit   ALL INVARIANTS HELD (checksum, uniqueness, page accounting, no wedge)
rc=0 collide --writers 4 --total 400 --durability wal                    ALL INVARIANTS HELD (checksum, uniqueness, page accounting, no wedge)
rc=0 tier crash --waves 2                         tier crash: waves=2 killed=2 EOWNERDEAD recoveries=2 — no row lost, no divergence, every reconcile converged
```

The differential tests compare mpedb with the bundled sqlite3, and the three-way tests add
PostgreSQL 16. They ran in release, with the ignored long-hauls included, in 77 s:

```
cargo test -j 2 -p mpedb-testkit --release --test differential -- --nocapture --include-ignored differential_ three_way_100
differential: 200 programs, 16000 statements, 4175 SELECTs compared, 1731 agreed failures      differential_200_programs ... ok
three-way: 100 programs, 6000 statements, 1576 SELECTs compared, 669 agreed failures           three_way_100_programs ... ok
differential (long): 2000 programs, 160000 statements, 41689 SELECTs compared                  differential_2000_programs ... ok
three-way (long): 1000 programs, 60000 statements, 15787 SELECTs compared                      three_way_1000_programs ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 77.34s
```

- The filter `three_way_100` also matched `three_way_1000`.
- PostgreSQL ran in all of these tests; none printed the "SKIPPED" banner.
- The crash harnesses and the long-haul differential ran on the series only, not on each patch
  alone.

**Not run, and why:**
- All five patches change `mpedb-core` only. Every crate that depends on it directly was tested
  above: `mpedb`, `mpedb-cli`, `mpedb-mirror`, `mpedb-proc` and `mpedb-redis`. `mpedb-bench` was
  built and run as the benchmark.
- The tests of the other workspace members were not run. Workspace clippy covered them (all but
  `mpedb-py`). Those members are `mpedb-sql`, `mpedb-host`, `mpedb-sdk`, `mpedb-spell`,
  `mpedb-sqlitefmt`, `mpedb-wasm` and the graph, vector and route benches.
- `mpedb-py` was excluded from clippy as well. It needs a Python build environment.
- The separate workspaces were not built or tested: `mpedb-capi`, `mpedb-pg`, `mpedb-fs` and
  `mpedb-olapbench`. Each reaches the patched code only through `mpedb`.
- Upstream's `#[ignore]`d tests were not run, except where §2 says otherwise. They are 19 per
  single-patch run and 38 in the full run: long-hauls, soaks, latency benches, and tests that need
  a live PostgreSQL.
- The tests ran under `nice -n 10` at `-j 2`, not under `taskpolicy -b`.

## 3. Benchmarks

**Method.**
- BENCH0's cells and binary, built per arm with `rfix1/build-bench.sh`. The arms are:
  - `base`, the unpatched `MPEDB_COMMIT`;
  - `fix1`..`fix5`, each patch alone;
  - `series`.
- Each round runs every arm once, in an order that rotates by one arm per round. A round has two
  parts:
  - `BENCH0_CELLS=point-insert,point-select,point-update BENCH0_CLASSES=none mpedb-bench --only mpedb`;
  - `BENCH0_CELLS=none BENCH0_CLASSES=none mpedb-bench --only mpedb --io`, the 256 MiB bulk-blob
    cell.
- SQLite then runs the same two invocations with `--only sqlite`, from the base binary.
- Every invocation runs under `nice -n 10 taskpolicy -c background` (night mode). Night mode puts
  every arm on the same core class: 116,660 core samples in the point cells, all on E cores, none
  on P.
- The media are `scratch/media-tmpfs` and `scratch/media-disk` on the internal SSD. No RAM disk was
  mounted (mpedb-bench prints its "cannot verify the filesystem" note). All arms used the same
  media, so the ratios hold, but the absolute none-class numbers are not tmpfs numbers.
- How the tables are computed:
  - "change against base" is the median over rounds of `arm_r / base_r - 1`, each arm against base
    in the same round;
  - "mpedb / SQLite" is the median over rounds of `arm_r / sqlite_r`, also paired by round;
  - "noise" is base's own spread over the 15 rounds, `max/min - 1`.

**Runs.** Two batches, combined into 15 rounds with the files renumbered (symlinks in
`scratch/runs/rfix1-night-all`):
- `REPS=5 rfix1/run-ab.sh night`, 12:21-12:30 CET;
- `OUT=scratch/runs/rfix1-night2 REPS=10 rfix1/run-ab.sh night`, 12:31-12:49.

Each batch's own `summary.md` is in its run directory.

**Load.**
- At 10:55, REL2's release work was running: a `rattle theorem` at about 110 % CPU and nice-15
  `run-checks`/`prove.sh` processes, with a load average of 2.5-3.7.
- At 12:20, when the benchmarks started, no process under `scratch/rel2` and no `rattle theorem`
  was running. The load average was 2.23 (12:20) and 2.39 (12:50). The rest of the load was
  desktop apps and other agents' sessions. Nothing of mine ran beside the benchmarks.

### Throughput: ops/s (points), MiB/s (bulk), median [min-max] of 15 rounds

| cell | base | fix1 | fix2 | fix3 | fix4 | fix5 | series | sqlite |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| point-insert | 29722 [27854-34458] | 33894 [31840-37872] | 29953 [28071-35097] | 29694 [28026-31798] | 30143 [27544-41998] | 31115 [29234-36029] | 37187 [35089-41053] | 14382 [12539-16431] |
| point-select | 276249 [262962-341167] | 271245 [259060-330344] | 286650 [271244-304873] | 291974 [278625-320091] | 291188 [277152-385736] | 270866 [260226-322102] | 329205 [311252-390500] | 45082 [43256-55409] |
| point-update | 31183 [29187-39473] | 35306 [33141-96513] | 32181 [29232-33732] | 31665 [29698-34497] | 31054 [29129-39459] | 31853 [30735-35038] | 38143 [35313-46384] | 15515 [14574-17625] |
| bulk-write | 305.1 [254.2-415.9] | 304.2 [265.4-872.2] | 323.4 [296.4-369.0] | 323.8 [268.6-369.2] | 304.4 [272.9-467.6] | 335.5 [267.1-424.1] | 345.0 [295.9-430.6] | 162.5 [148.6-187.5] |
| bulk-scan | 924.2 [815.5-1075.3] | 960.3 [832.2-1604.4] | 916 [832-1145] | 949.8 [868.1-1212.3] | 906 [823-1931] | 898.6 [737.3-1055.0] | 942.6 [760.3-1220.1] | 899.8 [763.4-1030.6] |

### Change against base, paired by round: median [min, max]

| cell | base noise | fix1 | fix2 | fix3 | fix4 | fix5 | series |
|---|--:|--:|--:|--:|--:|--:|--:|
| point-insert | 23.7 % | +13.0 % [+2.5, +29.3] | +0.8 % [-14.2, +19.8] | -1.8 % [-13.8, +14.2] | -2.6 % [-19.1, +43.0] | +4.9 % [-15.0, +16.4] | +25.6 % [+2.0, +38.0] |
| point-select | 29.7 % | -1.8 % [-19.1, +21.9] | +2.4 % [-16.0, +13.1] | +7.2 % [-18.3, +19.7] | +6.7 % [-17.6, +38.8] | -2.0 % [-20.6, +15.9] | +17.9 % [-2.0, +41.4] |
| point-update | 35.2 % | +15.9 % [-12.2, +209.5] | +2.2 % [-18.0, +12.2] | +1.4 % [-21.0, +15.8] | +3.1 % [-23.0, +23.1] | +5.0 % [-19.3, +15.2] | +22.5 % [-6.4, +39.5] |
| bulk-write | 63.6 % | +1.5 % [-24.2, +171.0] | +7.0 % [-22.6, +40.5] | +5.4 % [-22.1, +27.3] | -5.7 % [-28.3, +83.9] | +9.0 % [-26.9, +31.1] | +11.7 % [-8.9, +30.7] |
| bulk-scan | 31.9 % | +6.3 % [-16.8, +83.4] | +1.0 % [-22.2, +40.4] | +7.6 % [-8.5, +32.8] | +3.2 % [-15.8, +114.2] | -1.7 % [-17.2, +15.5] | +7.4 % [-16.7, +24.7] |

### The same paired change: median [25th-75th percentile], rounds faster than base

| cell | fix1 | fix2 | fix3 | fix4 | fix5 | series |
|---|--:|--:|--:|--:|--:|--:|
| point-insert | +13.0 % [+10.4, +16.7] 15/15 | +0.8 % [-6.1, +6.0] 8/15 | -1.8 % [-5.4, +0.9] 5/15 | -2.6 % [-5.5, +2.9] 6/15 | +4.9 % [+1.4, +10.7] 12/15 | +25.6 % [+20.8, +29.3] 15/15 |
| point-select | -1.8 % [-5.5, +1.4] 5/15 | +2.4 % [-0.8, +8.0] 11/15 | +7.2 % [+1.6, +9.3] 11/15 | +6.7 % [+2.4, +10.1] 13/15 | -2.0 % [-5.3, +3.3] 7/15 | +17.9 % [+13.2, +28.4] 14/15 |
| point-update | +15.9 % [+9.6, +22.9] 13/15 | +2.2 % [-3.5, +5.8] 9/15 | +1.4 % [-2.2, +4.5] 8/15 | +3.1 % [-3.6, +6.6] 9/15 | +5.0 % [-0.8, +8.6] 9/15 | +22.5 % [+17.5, +27.0] 14/15 |
| bulk-write | +1.5 % [-7.5, +16.1] 8/15 | +7.0 % [-7.3, +17.7] 9/15 | +5.4 % [-14.2, +12.2] 10/15 | -5.7 % [-10.9, +6.2] 6/15 | +9.0 % [+1.6, +15.5] 11/15 | +11.7 % [+5.2, +21.4] 14/15 |
| bulk-scan | +6.3 % [-3.0, +10.3] 10/15 | +1.0 % [-8.8, +10.8] 8/15 | +7.6 % [-4.0, +14.8] 10/15 | +3.2 % [-7.7, +7.4] 8/15 | -1.7 % [-9.1, +2.6] 5/15 | +7.4 % [-3.7, +9.6] 9/15 |

### mpedb / SQLite, paired by round: median [min-max]

| cell | base | fix1 | fix2 | fix3 | fix4 | fix5 | series |
|---|--:|--:|--:|--:|--:|--:|--:|
| point-insert | 2.09x [1.78-2.53] | 2.35x [2.04-2.70] | 2.07x [1.84-2.52] | 2.08x [1.72-2.26] | 2.07x [1.68-2.91] | 2.20x [1.83-2.42] | 2.65x [2.20-2.89] |
| point-select | 6.16x [5.28-6.71] | 6.02x [4.98-7.37] | 6.27x [5.17-6.88] | 6.48x [5.03-7.40] | 6.43x [5.07-8.70] | 5.96x [4.89-7.26] | 7.10x [6.04-8.66] |
| point-update | 2.00x [1.82-2.54] | 2.34x [1.95-6.06] | 2.09x [1.66-2.25] | 2.03x [1.78-2.30] | 2.07x [1.84-2.31] | 2.07x [1.80-2.35] | 2.48x [2.14-2.89] |
| bulk-write | 1.90x [1.49-2.67] | 1.89x [1.56-4.65] | 1.97x [1.76-2.31] | 2.04x [1.57-2.27] | 1.89x [1.46-2.75] | 2.01x [1.79-2.44] | 2.13x [1.84-2.76] |
| bulk-scan | 1.03x [0.82-1.17] | 1.08x [0.87-1.97] | 1.07x [0.89-1.32] | 1.12x [0.89-1.30] | 1.04x [0.89-2.15] | 1.03x [0.72-1.18] | 1.10x [0.81-1.34] |

**Reading the numbers.**
- **The series is clearly ahead on all four cells the task names**: point-insert, -select and
  -update, and bulk-write. It was faster in 14 or 15 of the 15 rounds, and its 25th percentile
  is +5 % to +21 %.
- **0001 is clearly ahead on insert and update**, and is the largest single gain on writes.
- **0003, 0004 and 0005 are ahead in most rounds**, and their interquartile ranges are mostly
  above zero. They are still small next to the run's noise: base alone spreads 24-35 % on the
  point cells over 15 rounds on E cores.
- **0002 is not separable from noise here.** It has the smallest effect and it can be argued
  either way, so it needs a quieter daytime run (below) before any number is claimed for it.
- **Bulk-scan moves with no patch.** No patch touches the scan path beyond a page search per leaf.
  Its 32 % base noise covers every arm, so no gain is claimed.
- **The bulk-write spread includes outliers on both sides**: one fix1 round at 872 MiB/s, and
  SSD-bound rounds near 255 MiB/s.

**Daytime rerun** for tighter per-patch numbers, on P cores and a RAM disk:
- It needs no installs; `hdiutil` and `diskutil` are part of macOS.
- It runs at the default QoS, so the scheduler should keep the benchmark on P cores. The core
  sample in each `.err` file shows whether it did.
- Expect some fan noise: about 25 minutes of one busy core.

```sh
dev=$(hdiutil attach -nomount ram://4194304) && diskutil erasevolume APFS rfix1ram $dev
RAMDISK=/Volumes/rfix1ram REPS=15 OUT=/Volumes/StorSSD/mpedb-rattle/scratch/runs/rfix1-day \
  /Volumes/StorSSD/mpedb-rattle/rfix1/run-ab.sh day
hdiutil detach $dev
```

