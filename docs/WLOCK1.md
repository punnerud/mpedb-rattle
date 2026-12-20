# WLOCK1: a writer lock without a system call per transaction

Date: 2026-12-20. mpedb at `70543d176049` (`MPEDB_COMMIT`), with RFIX1's five patches
(`patches/0001`-`0005`, "the series"). The new patch is
[`patches/0006-macos-writer-lock-word.patch`](../patches/0006-macos-writer-lock-word.patch). The
model and the proofs are in [`wlock1/`](../wlock1). Every number below is copied from output kept
under `scratch/` (ignored by git): `scratch/wlock1/logs/` for builds, tests and the model checker,
`scratch/runs/wlock1-*` for the benchmarks, `scratch/wlock1/prof*` for the profiles.

## Summary

- **What changed.** On macOS mpedb took `flock(LOCK_EX)` and `flock(LOCK_UN)` on a sidecar file in
  every write transaction. That pair was 16.3 % of a point insert's samples and 16.5 % of a point
  update's (§2). Patch 0006 replaces it with one 64-bit word in the lock area. The word names the
  owning process image by pid, start time and 14 bits of the exec-renewed idversion.
  - Acquire and release are one CAS each.
  - A waiter sleeps in `__ulock_wait`, always with a timeout.
  - A dead owner is taken over only when the kernel says definitely that it is gone. The DIRTY
    word then decides on recovery exactly as before.
  - `flock` stays as the fallback: for older files, private mappings, `MPEDB_WLOCK_FLOCK=1`, and
    every other OS. Linux, Windows and wasm are unchanged.
- **Proved.** In Lean 4, mutual exclusion for any number of processes, with a crash, pid reuse or
  an exec at any step (§4.2). The axioms are `propext` and `Quot.sound`; there is no `sorry`.
- **Bounded-checked.** A model checker written for this explores every interleaving of 1-3
  processes with 1-2 threads each, crashes at every step, DIRTY recovery, the commit's meta slots
  and a reader (§4.3). Across 10 configurations and 29.7 M states it found:
  - no violation of mutual exclusion, lost or duplicate commits, torn reads, skipped recovery or
    publishes on a poisoned lock;
  - no wedge.

  Five deliberately broken designs are each caught. Per-thread fairness fails only where the
  design says so: an old binary next to a new one (§3.3), and the 1-in-16,384 exec collision
  (§3.4).
- **Tested.** All tests pass: 1,339 `mpedb` tests, every user crate's suite, and 17 new tests.
  - A multi-process SIGKILL soak: 3,153 commits and 122 kills, with nothing lost or duplicated.
  - Nine mutants, each killed by its test.
  - The nine crash-harness runs of mpedb's macOS CI, plus one more.
  - The differential tests against sqlite3 and PostgreSQL (§5).
- **Faster** (P cores, 15 alternating rounds, none class, §6). mpedb/SQLite before → after:

  | cell | before | after | change |
  |---|--:|--:|--:|
  | point-insert | 2.39x | 2.83x | +19 % |
  | point-update | 2.26x | 2.72x | +20 % |
  | contended-writes (4 threads) | 1.64x | 1.94x | +19 % |
  | 1 writer process | 2.20x | 2.66x | +21 % |
  | 4 writer processes | 1.43x | 1.85x | +30 % |
  | 16 writer processes | 1.41x | 1.69x | +19 % |
  | 64 writer processes | 1.69x | 1.73x | +2 %, within noise |

  p99 falls from 399 to 14 µs in contended-writes, and from 115 to 22 µs at 4 processes. It rises
  from 1.25 to 2.77 ms at 16 processes, where waking only one waiter lets a returning writer barge
  ahead (§6, §7).
- **What it costs.**
  - Taking over from a dead owner waits for a timed-out sleep (1 ms or more) where `flock` was
    immediate.
  - An older mpedb binary waits on a new file until every new process has detached. It is excluded,
    never unsafe.
  - One exec in 16,384 while holding the lock leaves the lock with the new image (§7).

## 1. Today's protocol, as a state machine

### 1.1 What the writer lock protects

mpedb has one writer at a time per database file. Everything a write transaction changes in the
shared mapping is changed under the writer lock and nowhere else:

- the copy-on-write pages it allocates (from `high_water` or the freelist), and the freelist itself;
- the alternate meta slot, which it fills and then publishes (DESIGN §4.1);
- the DIRTY word (macOS, Windows) that says a writer is inside its section;
- `durable_txn` (raised after the commit's durability step), the WAL append and checkpoint
  (`wal`, `async`), the intent ring's leader role (§5.3), the committed-footprint ring of the
  optimistic path, and the notify words.

Readers never take it. They pin a snapshot through the reader table and read the newest valid
meta slot (§4.3).

### 1.2 The macOS lock before WLOCK1 (FLD-2)

`design/DESIGN-MACOS-LOCK.md` is the design. Two levels, then a tri-state word:

1. a process-private `PTHREAD_MUTEX_ERRORCHECK` mutex, one per file per process (a registry keyed
   by the sidecar's `(dev, ino)`): it orders the threads of one process, and a nested write from
   the same thread gets `EDEADLK`, which is the "re-entered" error;
2. `flock(LOCK_EX)` on the sidecar `<db>.wlock`, per transaction, released with `flock(LOCK_UN)`.
   The fd is `O_CLOEXEC`. The kernel releases the lock when the last fd closes: on exit, on a
   kill, and on exec;
3. DIRTY at lock-area offset 64: 0 clean, 1 a writer is in its section, 2 POISON.

The other platforms: Linux uses a robust, process-shared, `ERRORCHECK` pthread mutex in the
mapping (lock-area 64..192), with `EOWNERDEAD` as the owner-death signal and 64 trylock spins
before the blocking lock. Windows uses `LockFileEx` on the sidecar plus a process-private SRWLOCK.
wasm has one process and a flag.

The writer is chosen by whoever gets the kernel lock. Callers:

- `begin_write`: blocking `writer_lock`;
- `try_begin_write`: `try_writer_lock`, `Ok(None)` when busy;
- `begin_write_deadline`: polls `try_begin_write` with sleeps of 100 µs growing to 5 ms;
- the intent ring (durability `commit` and `wal` only): a writer that finds the lock held enqueues
  its intent and waits on a futex word for 2 ms, then tries the lock; whoever gets it leads and
  executes the queued intents (wait-or-lead). On macOS `os::futex_wait` is a 200 µs polling sleep.

One write transaction, per thread (FLD-2):

| state | step | shared state touched |
|---|---|---|
| L0 idle | `pthread_mutex_lock(local)`; `EDEADLK` → error | process-local |
| L1 | `flock(LOCK_EX)` (blocks; `LOCK_NB` for try) | sidecar |
| P1 | `post_acquire`: load DIRTY | DIRTY |
| P2 | DIRTY 0: store 1. DIRTY 1: `recover_after_owner_death`, then store 1 (`recovered`), or on error store 2 and release. DIRTY 2: release, error | DIRTY, meta msync, `durable_txn` |
| W | the transaction: COW pages, freelist | pages above the committed root |
| C1 | read the newest valid meta; the alternate slot is the target | meta slots |
| C2 | durability before the flip: msync of the dirty span (`commit`), the WAL record and its fdatasync (`wal`), the async append (`async`), nothing (`none`) | file, WAL |
| C3 | `fence(Release)`, meta body, checksum (Release): the publish | the alternate slot |
| C4 | after the flip: msync of the meta page (`commit`), raise `durable_txn`, notify, checkpoint (`wal`, `async`) | `durable_txn` |
| U1 | `writer_unlock`: CAS DIRTY 1 → 0 | DIRTY |
| U2 | `flock(LOCK_UN)` | sidecar |
| U3 | `pthread_mutex_unlock(local)` | process-local |

An abort (or a dropped `WriteTxn`) goes from W to U1: nothing was published, and the pages it
wrote are above the committed root, so they are garbage.

### 1.3 The promises

- **A process that dies holding the lock.** The kernel drops its `flock`. The next writer finds
  DIRTY = 1 and runs the recovery: for `commit` it msyncs both meta pages, because the dead writer
  may have published a meta it never synced; for every class it raises `durable_txn` to the newest
  valid meta. The recovery is idempotent, so a recoverer that dies is recovered again. A recovery
  that fails POISONs the lock: every later writer gets ENOTRECOVERABLE, until an operator acts or
  the machine reboots.
- **An exec while holding.** The fd is CLOEXEC, so the lock is released as on a death.
- **A torn write.** A writer that dies between C3's body and checksum leaves one slot that fails
  its checksum. Readers and the next writer take the other slot, which is the last commit. The
  next commit overwrites the torn slot.
- **An OS crash or power loss**, per durability class (DESIGN §5.2-5.4): `none` promises nothing
  past a process crash; `commit` promises every acknowledged commit (the meta flip comes after the
  data msync, and the meta is msynced before the ack); `wal` promises every acknowledged commit by
  replaying the log; `async` promises a prefix, with a bounded loss window. After a reboot,
  `post_attach` sees a new boot id and resets DIRTY and the reader table (under the database file's
  `flock`). On macOS the boot id is derived from `KERN_BOOTTIME`, which a clock step moves, so a
  reinit can also run on a live database (an upstream residual, DESIGN-MACOS-LOCK §6 M6, not
  fixed here).
- **Fairness.** None per writer: `flock` grants in no promised order, the robust mutex likewise.
  The intent ring is ordered (a FIFO of intents) only among the writers it queues, and only for
  `commit` and `wal`. System-wide progress holds: a free lock is always granted to some waiter.
- **A hung or stopped holder** (SIGSTOP, a stuck `F_FULLFSYNC`) wedges every writer on all
  platforms: `flock` releases only on close, `EOWNERDEAD` only on death. Accepted in
  DESIGN-MACOS-LOCK §9.
- **Portability.** Linux, Windows and wasm have their own locks (above); every non-Linux unix that
  is not macOS uses FLD-2.

## 2. Where the time goes (profiles)

Method: BENCH0's.
- `sample` is attached to one `mpedb-bench` process per cell for the whole run, at a 1 ms
  interval.
- Night mode: `nice -n 10` and `taskpolicy -c background`, so E cores only.
- The none class, on `scratch/media-tmpfs`.
- Self samples are summed per function by `bench0/profile-summary.py`, under the measured subtree.
- Each point cell has eight runs, summed by `wlock1/bench/prof-agg.py`.
- For the contended cell, and for one child of a multi-process run, `wlock1/bench/prof-threads.py`
  sums every writer thread and splits off the samples whose leaf is a kernel wait.

Scripts: `wlock1/bench/profile.sh`, `profile-mp.sh`.

**The two profiling passes.** The first pass profiled the series only, earlier in the day. In it
`sample` got few samples, for a reason this work did not establish: point-insert's run 1 had 833 and
runs 2-8 had 43-63 each. That pass gave 173 of 1,205 samples (14.4 %) in `flock` for point-insert,
and 81 of 443 (18.3 %) for point-update. The tables below are the second pass. It ran at 15:58-16:00
with nothing else running, both arms alternating per run, and 12,000-16,000 samples per point cell.
It is in `scratch/wlock1/prof2-*`; the first pass is in `scratch/wlock1/prof-series*`.

| cell | arm | samples | `flock` | the ring | msync | waiting | biggest other |
|---|---|--:|--:|--:|--:|--:|---|
| point-insert (8 runs) | series | 13,946 | **2,273 (16.3 %)** | 0 | 0 | - | `_platform_memmove` 20.7 %, btree 21.4 % |
| | series+0006 | 12,871 | 0 | 0 | 0 | - | `_platform_memmove` 25.4 %, btree 25.5 %; pthread 0.3 % |
| point-update (8 runs) | series | 16,492 | **2,714 (16.5 %)** | 0 | 0 | - | `_platform_memmove` 15.2 %, `btree::search` 9.5 % |
| | series+0006 | 14,580 | 0 | 0 | 0 | - | `_platform_memmove` 19.1 %, `btree::search` 11.5 %; pthread 0.3 % |
| contended-writes, 4 threads (1 run) | series | 13,081 | 446 (16.7 % of running) | 0 | 0 | 10,412 (79.6 %): `__psynch_mutexwait` 7,796, the main thread's `__semwait_signal` 2,616 | `__psynch_mutexdrop` 15.4 %, `_platform_memmove` 14.1 % of running |
| | series+0006 | 12,356 | 0 | 0 | 0 | 9,797 (79.3 %): `__psynch_mutexwait` 7,321, `__semwait_signal` 2,472 | `__psynch_mutexdrop` 20.9 %, `_platform_memmove` 17.5 % of running |
| one child of `stress --mode incr --workers 4` (8 s) | series | 5,244 | **4,443 (84.7 %)**, blocked or not: a blocked `flock` cannot be told apart | 0 | 0 | (inside `flock`) | `compute_oldest_pinned` 1.9 % |
| | series+0006 | 4,710 | 0 | 0 | 0 | 3,052 (64.8 %) in `__ulock_wait` | of running: `__ulock_wake` 20.0 %, `__sysctl` 5.2 % (the owner checks after a timed-out sleep), `compute_oldest_pinned` 5.4 % |

With 0006 the `syscalls` category is gone from the point cells. The word's CAS is inlined into its
callers and does not show up as a function of its own. The local mutex is the 0.3 % under
`pthread`.

On these E cores the mp-4 runs reached about 32,000 ops/s in both arms (32,161 against 31,913).
Four processes on E cores at background QoS mostly wait for each other, so this profile shows
where a child's time goes, not which arm is faster; §6 measures that.

- **The ring and msync are zero** in these cells, and must be: the intent ring engages only for
  durability `commit` and `wal` (`ring_exec::ring_enabled`); in the none class `lead_and_execute`
  is the direct path, and nothing is synced. The time under the lock is therefore `flock` plus the
  transaction's own work.
- **`flock` is the second-largest function** in both point cells, after `_platform_memmove`, at
  16.3-16.5 %, as BENCH0 §3 found (about 15 %). In the probe (`wlock1/probe/probe.c`, E core, nice
  10) an uncontended `LOCK_EX` + `LOCK_UN` pair costs p50 677.8 ns (min 522.6); the ERRORCHECK mutex
  pair 9.1 ns; a CAS and a store on a word in a shared mapping 1.5 ns; `__ulock_wake` with nobody
  waiting 363 ns; `sysctl(KERN_PROC_PID)` 7.9 µs; `proc_pidinfo` 179 ns; `kill(pid, 0)` 161 ns.
- **Contended within one process**, the waiting is on the local mutex (`__psynch_mutexwait`). The
  four threads queue there before any of them reaches `flock`. The word cannot change that part.
  It removes the `flock` that the holder pays inside the queue, and the share of time spent
  waiting stays the same (79.6 % against 79.3 %).
- **Hand-off between two processes** (`wlock1/probe/pingpong.c`): p50 20.2 µs with `__ulock`
  against 21.3 µs with `flock` at QoS background; at default QoS about 0 against 11.8 µs.


## 3. The design

### 3.1 Candidates

1. **A lock word in the mapping, futex-style waiting with `__ulock_wait`/`__ulock_wake`, and owner
   death decided by asking the kernel about the owner.** Chosen; §3.2.
2. **A robust pthread mutex**, as on Linux. Dropped: macOS has no robust mutexes
   (`PTHREAD_MUTEX_ROBUST` and `pthread_mutex_consistent` do not exist in its libc), which is why
   FLD-2 exists. A process-shared, non-robust mutex held by a dead process stays held forever.
3. **`os_sync_wait_on_address`** instead of `__ulock_*`. The same kernel call with a public name,
   but it needs macOS 14.4, and mpedb's floor is macOS 13. `__ulock_wait`/`__ulock_wake` exist
   since 10.12 and are looked up with `dlsym`, so a missing symbol degrades to polling (§3.2).

Also considered and dropped, each because it broke a promise:

- **The word plus a separate "claiming" state and a side field for the start time** (as the reader
  table does it): a claimer that dies between its two stores leaves a state no one can prove dead
  under pid reuse, so the lock can wedge.
- **128-bit CAS** (`CASP`) to keep a full identity next to the word: inline assembly, and no
  benefit over packing the identity into 64 bits (§3.2).
- **The idversion in a side field**: a race between the two fields could call a live owner dead.
  It goes into the word instead, where one CAS covers it.
- **POSIX `fcntl` byte-range locks**: any `close()` of any fd of the file by the process drops them.
- **A sticky `flock`** (take `LOCK_EX` once, keep it while active): an idle holder cannot be made to
  let go, so other processes would starve.
- **A `FORMAT_VERSION` bump** to mark the new protocol: attach demands equality, so every existing
  file would stop opening.

### 3.2 WLK1: the protocol

The lock is one `AtomicU64` `W` at lock-area offset 136, in bytes 68..192 that FLD-2 leaves unused
on macOS:

```text
W = 0                                                free
W = pid << 47 | WAIT << 46 | idv << 32 | start_ms     held by one process image
```

- `pid`: 17 bits; macOS pids stay below 99 999.
- `start_ms`: the process's start time in ms, mod 2^32, from `sysctl(KERN_PROC_PID)`.
- `idv`: the low 14 bits of `p_idversion`, from `proc_pidinfo(PROC_PIDUNIQIDENTIFIERINFO)`. The
  kernel renews it at every exec; pid, start time and `p_uniqueid` survive an exec (measured,
  `wlock1/probe/execid.c`).
- `WAIT`: a waiter may be asleep on `W`.

The pair (pid, start) names a process, not a pid: a pid reused by a later process has a later start
time. The idversion makes it name a process image: an exec'd process is someone else for the lock,
as it is for FLD-2, whose CLOEXEC fd closes on exec.

**Acquire** (`WriterLock::lock_word`, `word_lock::acquire`):

1. the local ERRORCHECK mutex, unchanged (re-entry is still `EDEADLK`). Its registry is now keyed
   by the database file's `(dev, ino)`, not the sidecar's (§3.4);
2. once per process: `flock(LOCK_SH)` on the sidecar, held until the sidecar closes (§3.3);
3. load `W`. If 0: CAS 0 → me (me | WAIT if this caller has slept). If `W` is our own identity:
   take it as it is (§3.4). Else spin 64 loads, then CAS `W` → `W | WAIT` and
   `__ulock_wait(UL_COMPARE_AND_WAIT64_SHARED, &W, W | WAIT, timeout)`, with a timeout of 1 ms
   doubling to 16 ms;
4. if a sleep timed out and `W` is unchanged, ask about the owner (`owner_dead`). If it is gone:
   CAS from exactly that word to me | WAIT. Else sleep again;
5. `post_acquire`, unchanged: DIRTY decides whether to recover, exactly as after a dead `flock`
   holder.

**Release** (`word_lock::release`): CAS me → 0, retrying only while `W` still names me (the WAIT
bit may have been set meanwhile). A word that names someone else is left alone. If WAIT was set,
`__ulock_wake` one waiter. Then the local mutex. DIRTY is settled before, as today.

**Trylock**: as acquire, without sleeping. A busy word is remembered with the time it was first
seen, and the owner is asked about only once the same word has been held for 1 ms, so a caller
that polls (`begin_write_deadline`, the ring's wait-or-lead) does not pay a sysctl per poll.

**Owner death** (`owner_dead`) is one-sided. It answers "dead" only when:

- `sysctl(KERN_PROC_PID)` finds no process with that pid, or a zombie (`p_stat == SZOMB`; no
  thread of it runs, and `kill(pid, 0)` would call it alive); or
- the pid's start time differs (the pid was reused); or
- the start time matches and the idversion differs (it exec'd).

Any error, or any answer it cannot read, means "alive", and the waiter keeps waiting. A live
image's pid, start time and idversion never change, so a mismatch read at any time means the image
that stored `W` is gone, and the two kernel calls need not be one snapshot. `sysctl` answers for
any user's process; `PROC_PIDUNIQIDENTIFIERINFO` also answered for pid 1 (root) from a user process
(measured), where `PROC_PIDTBSDINFO` refuses.

**Waiting.** `UL_COMPARE_AND_WAIT64_SHARED` keys the wait on the mapped object, so a wake reaches
another process. The private `UL_COMPARE_AND_WAIT64` keys on (task, address) and does not, which is
what DESIGN-MACOS-LOCK §8 b found; measured again: shared wake rc 0 and the other process woke,
private wake rc -2 (ENOENT) and the other process timed out (`wlock1/probe/probe.c`). No wake is
load-bearing: every sleep has a timeout, a timed-out waiter rereads the word, and an error from
`__ulock_wait` is a timeout plus a 200 µs sleep. Without the symbols the lock polls.

**What a file uses** is frozen at format, in `LA_WLOCK_PROTO` (offset 128): `"WLK1"` for a file
this build formats, unless `MPEDB_WLOCK_FLOCK` is set; 0 (FLD-2) for every older file and for
private (`:memory:`) mappings. So an old file keeps FLD-2, a new file can be made FLD-2 on purpose,
and `FORMAT_VERSION` stays 9.

**The boot reinit does not reset `W`.** After a real reboot every pre-boot owner is gone by its
start time (or its pid), and the first writer takes `W` over after one timed-out sleep. On a boot id
that only looks changed (the clock step above), resetting `W` would free a live writer's lock. The
model checker shows that double grant when the reset is put back (§4.3, `BUG reinit-clears-word`).

### 3.3 Old binaries on a new file

A build without WLOCK1 attaching to a `"WLK1"` file does not know the word and takes
`flock(LOCK_EX)` per transaction. Every WLOCK1 process holds `flock(LOCK_SH)` on the sidecar from
its first write until it detaches. So:

- an FLD-2 writer in its section holds `LOCK_EX`, and no WLOCK1 process can be past its first
  `LOCK_SH`, so none can be in the section;
- a WLOCK1 writer in its section holds `LOCK_SH`, so no FLD-2 writer can hold `LOCK_EX`.

Safety holds. Progress for the old build does not: it waits until every WLOCK1 process has detached.
The WLOCK1 processes are not held back by the waiting old build: macOS `flock` has no writer
preference, so a `LOCK_SH` is granted while a `LOCK_EX` waits (measured,
`wlock1/probe/flockpref.py`: "C: LOCK_SH granted while B waits for LOCK_EX"). A WLOCK1 process that
dies drops its `LOCK_SH` with its fds, and if it died in its section the FLD-2 writer finds DIRTY =
1 and recovers, as it would after any dead holder; the word it leaves is taken over later by
liveness. This is the price of keeping the format version, and `MPEDB_WLOCK_FLOCK=1` is the way out
for a mixed deployment.

### 3.4 Each promise, kept

| promise | FLD-2 | WLK1 |
|---|---|---|
| mutual exclusion across processes | the kernel grants `LOCK_EX` once | one CAS from 0 or from a dead image's exact word; proved for any N in Lean, bounded-checked with threads, readers, DIRTY (§4) |
| across threads of one process | the local mutex | the same mutex; it must be one per database file per process, because a word naming this process with the mutex free is read as a previous image's (step 3). Two paths to one file (a symlink) used to get two mutexes (two sidecars): the registry is now keyed by the database file. The checker finds the double grant with two mutexes (`BUG two-inners`) |
| death while holding | the kernel drops the lock at once | taken over after the first timed-out sleep (1 ms, at most 16 ms after a long wait) plus one sysctl; DIRTY then recovers exactly as before |
| exec while holding | CLOEXEC fd: released | the idversion changed: the image is gone, taken over as on a death. If the 14 kept bits of the new idversion match the old (1 in 16 384 per exec while holding), the new image is the owner: it takes the word as its own at its next write (step 3) and recovers; until then, or if it never writes, other writers wait. Shown by the checker as the only per-writer progress failure of WLK1 (§4.3) |
| pid reuse | the lock names no pid | the start time differs; a pid reused at exactly the same ms mod 2^32 (49.7 days apart) with the same 14 idversion bits would be read as alive: a wait, never a double grant |
| POISON fail-closed | DIRTY = 2 | unchanged; `post_acquire` releases the word on that path |
| torn meta write, readers, OS crash | above | unchanged: the commit path, the meta slots, the reader table and durability are not touched |
| reboot | the kernel lock is gone; DIRTY reset | DIRTY reset; `W` is left and taken over by liveness |
| hung or stopped holder | wedges | wedges (it is alive) |
| fairness | unordered | unordered (barging); a woken waiter takes the word with WAIT set, so its release wakes the next |
| Linux, Windows, wasm, other unix | their locks | unchanged; the word code is `cfg(target_os = "macos")` |
| fallback | | FLD-2 for old files, private mappings and `MPEDB_WLOCK_FLOCK=1`; polling without `__ulock_*` |

## 4. Model and proofs

### 4.1 Tools, and why

Two, because neither alone says enough:

- **Lean 4** (`wlock1/lean`, Lean v4.36.0 from `~/.elan`, core only, no Mathlib, the same
  toolchain as `upstream/lean/rretl`). It proves mutual exclusion for **any number of processes**,
  which no bounded search can. The price is abstraction: one thread per process, no commit, no
  readers.
- **A bounded explicit-state model checker written for this** (`wlock1/model`, about 900 lines of
  Rust, no dependencies). It explores every interleaving of a small configuration with everything
  the Lean model leaves out: two threads per process and the local mutex, the DIRTY word with
  recovery that may fail, the commit's three steps and two meta slots, a reader that validates a
  slot, the trylock paths, the FLD-2 build, faults at every step. It checks safety in every state
  and progress over the whole graph. TLA+/TLC would have done the same, but needs Java, which is not
  installed and was not installed. Rattle/AnTT has no notion of interleaving processes.

### 4.2 Proved (Lean)

`wlock1/lean/WLock/Model.lean` is the transition system. Any number of processes `p : Nat`, each a
WLOCK1 build or an FLD-2 build. Steps: begin, `flock(LOCK_SH)`, CAS from free, take our own word,
`owner_dead` (only for an identity that is not its pid's current incarnation), the takeover CAS from
exactly the word judged dead (a separate step, so the word can change in between), a failed CAS,
release (clears the word only if it names us), `flock(LOCK_EX)`/`LOCK_UN` for FLD-2, give up
(trylock), **crash at any step** (the pid is reused at once by a new incarnation; the kernel drops
the process's flocks), and **exec with a colliding idversion** at any step (same identity, no
threads, no fds). An ordinary exec is a new identity and is the crash step.

`wlock1/lean/WLock/Proof.lean` proves:

| theorem | statement |
|---|---|
| `mutual_exclusion` | in every reachable state, two processes in the section are the same process |
| `holder_owns_word` | a WLOCK1 process in the section is the owner the word names, so no takeover can take it |
| `dead_is_forever` | an identity that is not its pid's current incarnation never becomes it again |

by one inductive invariant (`Inv`, eight clauses: a WLOCK1 holder owns the word and holds
`LOCK_SH`; an FLD-2 holder holds `LOCK_EX`; `LOCK_EX` and `LOCK_SH` are never held together; a
pending takeover names a dead identity; the word never names an incarnation that has not started;
and which kind of process can be in which state). `lake build` checks it; `#print axioms` gives
`[propext, Quot.sound]` for all three, and there is no `sorry`.

What the proof does not cover: threads, the WAIT bit and wake-ups (they only add failed CASes and
retries, which the model has as `takeFail`/`giveUp`), the commit, DIRTY, readers. And it proves
the model, not the Rust (the table in §4.4 is the link, read by hand).

### 4.3 Bounded-checked (the model checker)

`wlock1/model/src/main.rs`. A state is the word (owner id and WAIT), DIRTY, two meta slots as
(txn in the body, txn the checksum covers), the sidecar's `LOCK_EX` holder and `LOCK_SH` set, a
publish counter, a ghost "a writer died in its section", per process its incarnation and local
mutex, per thread its step and one register, and a reader. Faults, at every step: SIGKILL with
immediate pid reuse, exec with a colliding idversion, and (where enabled) the spurious boot reinit.
Recovery may succeed or fail (POISON); `owner_dead` may always answer "cannot tell".

Checked in every reachable state or transition:

- **ME** at most one thread, over all processes, in the section (from the grant to the release);
- **SEQ** every publish is newest + 1, and the newest valid slot equals the number of publishes: no
  lost and no duplicated commit;
- **RD** the reader accepts only a slot whose checksum covers its body, and only a published txn;
- **REC** a writer that enters after a writer died in its section has run the recovery first;
- **POI** nothing is published on a POISONed lock.

And over the graph without fault transitions (backward closure):

- **PROG** from every reachable state not POISONed, a commit is reachable: no wedge, a dead owner
  is always taken over;
- **PROG/t** the same for each writer thread: from every state, that thread can still commit (or
  the work bound is reached with it idle).

Results (`scratch/wlock1/logs/model-all.txt`, 108 s, 1.98 GB peak):

| configuration | processes | threads | commits | faults | execs | reinit | reader | states | s | safety (ME SEQ RD REC POI) | PROG fails | PROG/t fails | expected |
|---|---|--:|--:|--:|--:|---|---|--:|--:|---|--:|---|---|
| `word-3p` | Word+Word+Word | 1 | 2 | 2 | 0 | no | no | 5,381,261 | 18.6 | all hold | 0 | 0 | pass: OK |
| `word-2p` | Word+Word | 1 | 3 | 3 | 0 | no | yes | 2,395,182 | 7.2 | all hold | 0 | 0 | pass: OK |
| `word-2p-2threads` | Word+Word | 2 | 2 | 2 | 0 | no | no | 9,517,394 | 39.5 | all hold | 0 | 0 | pass: OK |
| `word-2p-exec-collision` | Word+Word | 1 | 3 | 2 | 2 | no | yes | 4,031,107 | 14.1 | all hold | 0 | p0t0 5460, p1t0 5460 | pass: OK |
| `word-1p-2threads-exec-collision` | Word | 2 | 3 | 1 | 2 | no | yes | 81,498 | 0.2 | all hold | 0 | 0 | pass: OK |
| `mixed-2word-1fld2` | Word+Word+Fld2 | 1 | 2 | 2 | 0 | no | no | 351,182 | 0.9 | all hold | 0 | p2t0 110494 | pass: OK |
| `mixed-1word-1fld2` | Word+Fld2 | 1 | 3 | 3 | 1 | no | yes | 664,288 | 1.8 | all hold | 0 | p1t0 62464 | pass: OK |
| `mixed-1word-1fld2-2threads` | Word+Fld2 | 2 | 2 | 2 | 0 | no | no | 1,100,223 | 3.6 | all hold | 0 | p1t0 115012, p1t1 115012 | pass: OK |
| `fld2-3p` | Fld2+Fld2+Fld2 | 1 | 3 | 2 | 1 | no | yes | 1,731,405 | 7.1 | all hold | 0 | 0 | pass: OK |
| `word-2p-reinit` | Word+Word | 1 | 3 | 3 | 0 | yes | yes | 4,447,481 | 14.1 | all hold | 0 | 0 | pass: OK |
| `BUG unknown-is-dead` | Word+Word | 1 | 3 | 2 | 0 | no | yes | 3,956 | 0.0 | **violation** ME, together: p0t0, p1t0 | - | - | violation ME: OK |
| `BUG two-inners` | Word | 2 | 3 | 2 | 0 | no | yes | 933 | 0.0 | **violation** ME, together: p0t0, p0t1 | - | - | violation ME: OK |
| `BUG no-shared-flock` | Word+Fld2 | 1 | 3 | 2 | 0 | no | yes | 1,293 | 0.0 | **violation** ME, together: p0t0, p1t0 | - | - | violation ME: OK |
| `BUG reinit-clears-word` | Word+Word | 1 | 3 | 2 | 0 | yes | yes | 7,233 | 0.0 | **violation** ME, together: p0t0, p1t0 | - | - | violation ME: OK |
| `BUG takeover-store` | Word+Word+Word | 1 | 3 | 2 | 0 | no | yes | 548,238 | 1.1 | **violation** ME, together: p0t0, p1t0 | - | - | violation ME: OK |

The log ends `exit=0`; every row met its expectation.

The five `BUG` rows are the checker's teeth: each puts back one mistake the design avoids, and each
is caught as a mutual-exclusion violation within a few thousand states:

- `unknown-is-dead`: `owner_dead` reads "cannot tell" as dead;
- `two-inners`: two local mutexes for one file in one process (the sidecar-keyed registry with two
  paths to one file);
- `no-shared-flock`: WLOCK1 processes skip `LOCK_SH`, next to an FLD-2 build;
- `reinit-clears-word`: the boot reinit also clears the word;
- `takeover-store`: the takeover stores instead of CASing from the exact word.

What the per-thread progress numbers mean:

- FLD-2 threads next to a WLOCK1 process cannot always commit: §3.3, by design;
- WLOCK1 threads with exec collisions cannot always commit: the exec residual of §3.4. With one
  process the new image takes its own word and nothing is lost (`word-1p-2threads-exec-collision`);
- REC is not checked in `word-2p-reinit`, because a spurious reinit resets DIRTY under a live
  writer, and so it skips a recovery, under FLD-2 just as under WLK1 (the upstream residual of
  §1.3). ME, SEQ, RD and PROG hold there.

Bounds: 1-3 processes, 1-2 threads, up to 3-4 commits, 1-3 faults, 0-2 colliding execs. These are
small, and the checker says nothing about larger configurations; the Lean proof covers mutual
exclusion for every size, the rest only up to these bounds.

### 4.4 From the Rust to the model

| Rust (patch 0006) | checker step | Lean step |
|---|---|---|
| `WriterLock::lock_word` / `trylock_word`: `pthread_mutex_lock`/`trylock(local_mtx)` | `Local` | (one thread per process) |
| `WriterLock::hold_shared`: `flock(LOCK_SH)` once, `shared_held` | `Sh` | `beginWord`, `takeSh` |
| `word_lock::acquire`/`try_acquire`: `word.load` | `Load` | (part of the next step) |
| `compare_exchange(0, me [| WAIT])` | `CasFree` | `casFree` |
| `w & ID_MASK == me` → return (our own word) | `Load` → `Post1` | `staleSelf` |
| `compare_exchange(w, w | WAIT)` | `SetWait` | (WAIT not modelled) |
| `sleep_on` (`__ulock_wait`, timeout) | `Sleep` | (stutter) |
| `word.load() == held` after the sleep | `Check` | (part of `suspect`) |
| `owner_dead(held)` (sysctl, `proc_idversion`) | `Live` (dead only if the identity is not current; "cannot tell" always allowed) | `suspect` |
| `compare_exchange(held, me | WAIT)` / `(w, me | (w & WAIT))` | `Take` | `takeOver`, `takeFail` |
| trylock giving up (`Ok(None)`) | `Local`/`Sh`/`Load`/`Live`/`Take` → `Unl` | `giveUp` |
| FLD-2 `WriterLock::lock`: `flock(LOCK_EX)` | `OldEx` | `beginFld2`, `takeEx` |
| `post_acquire`: DIRTY load | `Post1` | (not modelled) |
| `post_acquire`: store 1 / recover + store 1 / POISON + release | `Post2` | (not modelled) |
| `commit_inner`: `newest_meta`, alternate slot | `C1` (or rollback) | (not modelled) |
| `write_meta_slot`: body, then checksum | `C2`, `C3` | (not modelled) |
| `writer_unlock`: CAS DIRTY 1 → 0 | `C4` | (not modelled) |
| `word_lock::release` / FLD-2 `flock(LOCK_UN)` | `Rel` | `releaseWord`, `releaseFld2` |
| `pthread_mutex_unlock(local_mtx)` | `Unl` | (one thread per process) |
| SIGKILL; the kernel closes the fds | crash fault | `crash` |
| exec (CLOEXEC); the idversion changes | crash fault (a new identity) | `crash` |
| exec, the 14 idversion bits colliding | exec fault | `exec` |
| `post_attach` boot reinit: DIRTY = 0, `W` untouched | reinit fault | (not modelled) |
| reader: `newest_meta` + checksum validation | reader steps | (not modelled) |

Assumptions both models rest on, stated rather than checked:

- **A1** a live image's pid, start time and idversion are constant, and a gone image never stores
  into the mapping again: its threads are gone, exit and exec stop every thread before the kernel
  reports the zombie or the new idversion. This is the kernel's behaviour as documented by its
  observable effects here (`execid.c`, the zombie probe), not checked in the XNU source.
- **A2** `sysctl(KERN_PROC_PID)` and `PROC_PIDUNIQIDENTIFIERINFO` report the truth when they
  answer. The hard-coded `kinfo_proc` offsets are checked against `proc_pidinfo` by a unit test.
- **A3** atomics on a `MAP_SHARED` mapping are coherent across processes (as the rest of mpedb
  already assumes), and `__ulock_*` never wakes a waiter without a reason that rereading would not
  also handle.
- **A4** the process-local ERRORCHECK mutex is a mutex.


## 5. The prototype (patch 0006)

[`patches/0006-macos-writer-lock-word.patch`](../patches/0006-macos-writer-lock-word.patch), on
top of the series (it also applies alone to `MPEDB_COMMIT`). Six files, 1,382 lines added, 6
removed; most of it is tests and comments:

- `os.rs`: `pub mod word_lock` (`cfg(target_os = "macos")`): the encoding, `proc_state` (sysctl),
  `proc_idversion`, `my_id`, `owner_dead`, `__ulock_*` through `dlsym`, `acquire`, `try_acquire`,
  `release`, and their unit tests. `macos_lock::WriterLock` gains `lock_word`, `trylock_word`,
  `unlock_word` and the once-per-process `LOCK_SH`; its registry is keyed by the database file on
  macOS.
- `shm.rs`: `LA_WLOCK_PROTO` (128), `LA_WLOCK_WORD` (136), the `"WLK1"` marker, the `wlock_word`
  flag, `MPEDB_WLOCK_FLOCK`.
- `shm/open.rs`: format writes the marker; `post_attach` reads it; the boot reinit leaves the word.
- `shm/pages.rs`: `writer_lock`, `try_writer_lock`, `writer_unlock` and `post_acquire`'s release
  go to the word when the file uses it. DIRTY and everything above are unchanged.
- `shm/tests.rs`, `tests/wlock_kill.rs`: the tests below.

`cargo clippy -D warnings` is clean on every target this Mac can check: macOS (all targets, the
core crates and the workspace, clippy 0.1.96 and 0.1.100, and `mpedb-redis`), and `mpedb-core`'s
library for `x86_64-unknown-linux-musl` (Linux; with `-A deprecated` for a `libc::time_t` warning
that `MPEDB_COMMIT` already has), `x86_64-pc-windows-gnu` (with the 1.100 toolchain, which has its
std) and `wasm32-unknown-unknown` (`cargo check` clean; clippy reports the same two lints, in
`shm.rs` and `wasmcompat.rs`, as on the series). None of the new code is compiled there.
`aarch64-apple-ios` does not build at `MPEDB_COMMIT` (`proc_pidinfo` and friends are not in iOS's
libc) and fails the same way with 0006.

New tests (all pass):

| test | what it shows |
|---|---|
| `word_lock::tests::encode_round_trips_and_refuses_what_does_not_fit` | the bit layout; pid 0 can never look like a free word |
| `…::own_start_matches_proc_pidinfo` | the hand-read `kinfo_proc` offsets agree with `proc_pidinfo`; pid 1 (root): alive, dead with another start time, dead with another idversion |
| `…::owner_dead_only_when_definite` | alive while running; a zombie (which `kill(pid, 0)` calls alive) and a reaped pid are dead |
| `…::an_exec_d_owner_is_gone` | `sh -c 'read; exec sleep'`: same pid, same start, new idversion: the old image is gone, the new one alive |
| `…::mutual_exclusion_and_takeover_of_a_dead_owner` | 4 threads with 4 live identities, 8,000 sections, never two inside; an abandoned word is taken over once its owner is killed, never before |
| `…::release_leaves_another_owners_word_alone` | a release by a non-owner changes nothing |
| `…::try_acquire_asks_about_the_owner_only_after_a_while` | the 1 ms suspect rule; our own stale word |
| `shm::tests::wlock1::a_new_file_uses_the_word_and_holds_no_flock_per_transaction` | a new file uses the word; re-entry is still an error; `LOCK_EX` is refused to an FLD-2 writer while this process is attached, `LOCK_SH` is not |
| `…::an_fld2_file_keeps_flock` | a file with marker 0 keeps FLD-2: `LOCK_EX` in the section, nothing outside it, the word unused |
| `…::a_word_writer_waits_for_an_fld2_writer` | an FLD-2 writer in its section keeps a WLOCK1 writer out |
| `…::a_dead_owner_is_taken_over_and_dirty_decides_recovery` | DIRTY 1 → `recovered`, DIRTY 0 → clean, DIRTY 2 → error and the word released |
| `…::a_live_owner_is_never_taken_over` | 40 ms of polling against a live owner; taken within 400 ms after its death |
| `…::our_own_stale_word_is_taken_with_recovery` | the exec-collision case |
| `…::a_second_path_to_the_same_file_shares_the_local_level` | a symlink: one local mutex, the other path sees the lock held |
| `…::threads_of_one_process_exclude_each_other` | 4 threads, blocking and try, never two inside |
| `tests/wlock_kill.rs::writers_killed_while_holding_the_lock_lose_and_duplicate_nothing` | N writer processes increment a counter and log each value in a second table; the parent SIGKILLs the process that its holder file names (written inside the section) every 5-25 ms and starts a new one; at the end the counter equals the number of log rows, every value 1..v is logged once, page accounting verifies, and after every kill a commit followed within 20 s |
| `tests/wlock_kill.rs::a_writer_that_execs_holding_the_lock_releases_it` | a child opens a write, inserts, and execs `/bin/sleep`: the lock is taken over with `recovered`, and the uncommitted row is gone. Passes on FLD-2 too |

Runs (`wlock1/check.sh wlock1 full`, `scratch/wlock1/logs/check-wlock1.log`), all rc=0:

| step | result |
|---|---|
| clippy, `mpedb-types` `mpedb-core` `mpedb`, all targets | rc=0 |
| tests `mpedb-types` / `mpedb-core` / `mpedb` | 223 / 146 / 1339 passed, 0 failed |
| kill soak, release, 8 writers, 30 s | `writers=8 secs=30 commits=3153 kills=122 (aimed at a pid no longer holding: 0) takeovers-with-recovery=117`; exec test: `taken over after 43.255ms, recovered=true` |
| FLD-2 fallback (`MPEDB_WLOCK_FLOCK=1`): `multiproc_attach`, `wlock_kill` | 8 passed, 0 failed |
| workspace clippy, clippy 0.1.96 and 0.1.100; clippy `mpedb-redis` | rc=0 |
| tests `mpedb-cli` / `mpedb-mirror` / `mpedb-proc` / `mpedb-testkit` / `mpedb-redis` | 76 / 112 / 58 / 34 / 32 passed, 0 failed |

In the 4-second debug run of the kill test the same workload made 2,305 commits and 44 kills with
the word, and 5,409 commits and 83 kills with `MPEDB_WLOCK_FLOCK=1`: under constant killing the
1 ms timed-out sleep before a takeover costs throughput that `flock`'s immediate release does not.

Mutants (`wlock1/mutants.sh`, `scratch/wlock1/logs/mutants.log`): each is one textual change to
0006 in a throwaway worktree, and the test named must fail. All nine were killed, each by its own
test's assertion (no build failed):

| mutant | the change | killed by | its message |
|---|---|---|---|
| `exec-ignored` | `owner_dead` ignores the idversion | `an_exec_d_owner_is_gone` | the exec'd image still counts as the owner |
| `exec-ignored-mp` | the same | `a_writer_that_execs_holding_the_lock_releases_it` | the lock of a writer that exec'd was never released |
| `zombie-alive` | a zombie counts as alive | `owner_dead_only_when_definite` | a zombie runs no thread: dead |
| `release-clobbers` | a release by a non-owner stores 0 | `release_leaves_another_owners_word_alone` | `left == right` failed |
| `live-is-dead` | the start-time comparison inverted | `a_live_owner_is_never_taken_over` | `left == right` failed |
| `no-shared-flock` | `LOCK_SH` skipped | `a_new_file_uses_the_word_and_holds_no_flock_per_transaction` | an FLD-2 writer must not get in |
| `registry-by-sidecar` | the local registry keyed by the sidecar again | `a_second_path_to_the_same_file_shares_the_local_level` | the other path must see it held |
| `proto-ignored` | the `"WLK1"` marker is not read | `a_new_file_uses_the_word_and_holds_no_flock_per_transaction` | `shm.uses_lock_word()` failed |
| `never-dead` | `owner_dead` always says alive | `writers_killed_while_holding_the_lock_lose_and_duplicate_nothing` | no commit for 20 s after killing pid 7193 (counter stuck at 45) |

mpedb's own crash harnesses and the differential (`wlock1/crash.sh wlock1`,
`scratch/wlock1/logs/crash-wlock1.log`). These are the nine runs of the macOS CI set that RFIX1
ran, plus `stress --mode incr` with 8 writer processes, which contends on the lock across
processes. They ran against a debug `mpedb` built from the wlock1 tree. Every database they make is new, so it uses the word.
All returned rc=0:

| harness | its own verdict |
|---|---|
| `crash --waves 3 --children 4` | each of 3 waves: `killed=4 eowner_recovery=true`, `lock_wait` 2.0-2.4 ms, `index-probe=ok verify=ok` |
| `stress --workers 4 --secs 8 --mode mixed` | `verify: ok` |
| `stress --workers 8 --secs 8 --mode incr` | `verify: ok` |
| `powerloss --rounds 3 --workers 2 --durability wal` | every round `verify=ok` |
| `powerloss --rounds 2 --workers 2 --durability async` | every round `verify=ok` |
| `queue-collide --secs 8` | `tasks=48 kills=4 clean_exits=132 bad_exits=0 sum_hits=48 reruns=0` |
| `mirror-collide --mode pull --writers 2 --secs 8` | `daemon-kills=35 ... verify=ok — no data lost or duplicated across kills` |
| `collide --writers 4 --total 400 --drop-rate 0 --durability commit` | `verify=ok` |
| `collide --writers 4 --total 400 --durability wal` | `verify=ok` |
| `tier crash --waves 2` | `killed=2 EOWNERDEAD recoveries=2 — no row lost, no divergence, every reconcile converged` |
| `mpedb-testkit` differential, release, `--include-ignored` | 4 passed: 200 and 2,000 programs against the bundled sqlite3 (41,689 SELECTs compared in the long run), and 100 and 1,000 three-way programs with PostgreSQL 16 |


## 6. Benchmarks

Method: `wlock1/bench/run-ab.sh day both`, 15 rounds, 15:28-15:52 on 2026-12-20, in the
window the user gave for full use of the CPU. Two arms, each built once in release by
`wlock1/bench/build-arm.sh`: **series** (RFIX1's five patches) and **series+0006**. In every round
both arms run, in an order that rotates each round, then SQLite once as the control; ratios are
paired by round. Day mode: no `nice`, no QoS clamp, so the scheduler puts everything on the P
cores: the point cells' own core samples say `0 E / 65415 P`, for both engines. The multi-process
cells do not record their cores; they ran in the same window, unclamped, with nothing else
running. Everything is the none class (no fsync; `journal_mode=MEMORY`, `synchronous=OFF` for
SQLite) on `scratch/media-tmpfs`.

- **point-insert, point-update, contended-writes**: BENCH0's `mpedb-bench` cells (`BENCH0_CELLS`,
  `--only mpedb` per arm, `--only sqlite` from the series binary). contended-writes is 4 threads
  in one process.
- **mp-N**: N writer processes for 5 s, each incrementing a random one of 64 counters per
  transaction: `mpedb stress --mode incr --durability none --workers N --secs 5` for mpedb (each
  child opens the database itself; the parent checks that the counters sum to the ops), and
  `wlock1/bench/sqlite-incr` for SQLite, the same shape in autocommit with a cached statement and
  `busy_timeout` 60 s. All 180 runs printed `verify: ok`.

Raw output: `scratch/runs/wlock1-day/` (`<arm>-<round>.points.md`, `<arm>-<round>.mp<N>.txt`),
summarised by `wlock1/bench/summarize.py` into `summary.md`, copied here without the first two
lines:

**Throughput, ops/s: median [min-max] over rounds**

| cell | rounds | series | series+0006 | SQLite |
|---|--:|--:|--:|--:|
| point-insert | 15 | 262016 [259756-275533] | 311755 [310262-320372] | 110259 [108305-114087] |
| point-update | 15 | 285230 [282233-303184] | 343151 [340430-360554] | 126811 [123204-130409] |
| contended-writes | 15 | 166051 [165053-169941] | 197020 [196146-201853] | 101670 [96989-104978] |
| mp-1 | 15 | 293015 [291186-294769] | 354358 [351575-366562] | 133679 [124842-135109] |
| mp-4 | 15 | 179875 [166770-185051] | 234109 [226370-239003] | 125907 [118496-130026] |
| mp-16 | 15 | 158934 [156266-163401] | 190379 [175778-201459] | 114873 [106189-117567] |
| mp-64 | 15 | 137740 [135875-139128] | 140296 [136003-144326] | 81502 [66381-85325] |

**Ratios, paired by round: median [min, max]**

| cell | series / SQLite | series+0006 / SQLite | series+0006 / series | series noise (max/min) |
|---|--:|--:|--:|--:|
| point-insert | 2.39x [2.36, 2.42] | 2.83x [2.81, 2.88] | 1.19x [1.16, 1.20] | 6 % |
| point-update | 2.26x [2.23, 2.32] | 2.72x [2.67, 2.78] | 1.20x [1.19, 1.23] | 7 % |
| contended-writes | 1.64x [1.58, 1.72] | 1.94x [1.87, 2.06] | 1.19x [1.16, 1.22] | 3 % |
| mp-1 | 2.20x [2.16, 2.35] | 2.66x [2.61, 2.89] | 1.21x [1.20, 1.25] | 1 % |
| mp-4 | 1.43x [1.32, 1.52] | 1.85x [1.80, 1.97] | 1.30x [1.26, 1.39] | 11 % |
| mp-16 | 1.41x [1.34, 1.54] | 1.69x [1.56, 1.87] | 1.19x [1.12, 1.25] | 5 % |
| mp-64 | 1.69x [1.61, 2.10] | 1.73x [1.67, 2.11] | 1.02x [0.98, 1.05] | 2 % |

**Latency, µs: median over rounds of each round's p50 / p99**

Point cells: p50/p99 over every op of the cell. mp-N: the median child's p50 and the worst child's
p99.

| cell | series p50 | series p99 | series+0006 p50 | series+0006 p99 | SQLite p50 | SQLite p99 |
|---|--:|--:|--:|--:|--:|--:|
| point-insert | 3 | 7 | 3 | 6 | 8 | 15 |
| point-update | 3 | 4 | 2 | 3 | 7 | 9 |
| contended-writes | 5 | 399 | 4 | 14 | 8 | 16 |
| mp-1 | 3 | 5 | 2 | 4 | 7 | 9 |
| mp-4 | 4 | 115 | 4 | 22 | 5025008 | 5098384 |
| mp-16 | 6 | 1252 | 4 | 2769 | 5082229 | 5282456 |
| mp-64 | 7 | 17190 | 6 | 6299 | 5530131 | 6126031 |

Reading it:

- **The lock word is worth 19-20 % on every single-process cell**, point-insert 2.39x → 2.83x
  SQLite, point-update 2.26x → 2.72x, contended-writes 1.64x → 1.94x, and series+0006 beat the
  series in all 15 rounds of each (the minimum paired ratio is 1.16). That is what removing the
  16.3-16.5 % `flock` share of the profiles (§2) predicts: 1 / (1 - 0.163) = 1.19. (The profiles
  ran on E cores and the benchmark on P cores, so the match is approximate.)
- **Multi-process**: +21 % at 1 process, +30 % at 4, +19 % at 16, all 15 rounds above 1.0 (minimum
  1.12). At 64 processes on 11 cores the gain is +2 % (12 of 15 rounds above 1.0, the paired ratios
  from 0.98 to 1.05): there the time goes to the scheduler, with 64 runnable processes for 11
  cores, whatever the lock costs.
- **Tail latency**: p99 is lower with the word in contended-writes (399 → 14 µs; the threads of one
  process no longer queue on `flock` behind the local mutex), mp-4 (115 → 22 µs) and mp-64 (17,190 →
  6,299 µs). It is **higher at mp-16** (1,252 → 2,769 µs, the worst child's p99, median over
  rounds), and the children are less evenly served there: the median round's busiest child did 2.7
  times the ops of its least busy one, against 1.2 with `flock` (1.46 against 1.89 at 64, 1.08
  against 1.04 at 4). This is the wake-one-plus-barging behaviour of §7: a releaser that comes
  straight back can take the word before the woken waiter runs. No child starved (every mpedb child
  of every run did thousands of ops).
- **SQLite's multi-process numbers are one writer's.** In every mp-4, mp-16 and mp-64 run all but
  one or two SQLite children did a single op or none in 5 s (median 3 of 4, 13 of 16, 59 of 64
  children with at most 10 ops), because SQLite's busy handler sleeps and the holder takes the
  lock again before a sleeper wakes. Its p50/p99 there are those children's 5-second waits, not
  per-op latencies, and are not comparable with mpedb's; its throughput is. mpedb/SQLite at mp-N
  is therefore "N mpedb writers sharing the lock" against "one SQLite writer with N-1 waiting".

The commit class was not measured (see §7).

## 7. What is left

- **The exec collision** (§3.4): 1 in 16 384 execs-while-holding leaves the lock to an image that
  may never write again. More idversion bits would need fewer start-time bits; 14 + 32 is the split
  chosen here.
- **Old binaries starve on a new file** (§3.3). `MPEDB_WLOCK_FLOCK=1` formats a file for FLD-2.
  Nothing tells an old binary why it waits.
- **Dead-owner latency** is a timed-out sleep (1 ms at first) and a sysctl, where `flock` was
  immediate. Visible in the kill soak (§5) as fewer commits per second under constant killing; not
  visible in any benchmark cell, because nothing dies there.
- **Tail latency under cross-process contention**: one waiter is woken per release, and a releaser
  that comes straight back can take the word first (barging), so a sleeper can lose several rounds.
  An experiment with wake-all (`ULF_WAKE_ALL`) was inside the noise of single runs and was not
  pursued; §6 has the 15-round p99.
- **Untouched upstream residuals** that this patch neither causes nor fixes: the `KERN_BOOTTIME`
  boot id (a clock step reinitialises a live database's DIRTY and reader table); the sidecar is
  named by path, so two paths to one file give two sidecars and FLD-2 writers through them do not
  exclude each other (DESIGN-MACOS-LOCK M1, not ported); a fork while a writer holds the local mutex
  leaves the child's copy of that mutex held; the reader table claims slots with the parent's start
  time in a forked child that inherits the mapping, so a sweep can free a live child's slot.
- **Not run**: commit-class profiles and benchmarks (each commit pays `F_FULLFSYNC`, which BENCH0
  measured to dominate, and which the fan guard makes slow and unrepresentative); the E-core
  (night-mode) A/B, which RFIX1 ran: the A/B here ran on the P cores in the window the user
  allowed, and §8 gives the E-core command; Windows, Linux and wasm builds beyond `cargo clippy` for
  those targets (no such machines here), and the iOS target, which does not build at
  `MPEDB_COMMIT` either (`proc_pidinfo` is not in iOS's libc).


## 8. Commands

Setup (once): `scratch/wlock1/work` is a clone of `scratch/rfix1/work` with no remote. Branches:
`base` (`MPEDB_COMMIT`), `series` (RFIX1's five fixes), `wlock1` (the series plus WLOCK1). Scripts
are in `wlock1/`; `wlock1/env.sh` is RFIX1's environment (rustup stable for clippy and tests,
`CARGO_BUILD_JOBS=2`, TMPDIR under `scratch/`) with its own `MPEDB_TEST_DIR`.

```sh
# probes (C, Apple clang; -O2)
cd wlock1/probe && clang -O2 -o $S/wlock1/probe probe.c && $S/wlock1/probe   # also pingpong.c, execid.c

# model checker and proofs
(cd wlock1/model && CARGO_TARGET_DIR=$S/wlock1/target-model cargo build --release -j 2)
nice -n 10 taskpolicy -b $S/wlock1/target-model/release/wlock1-model     # all configurations; exit 0 = as expected
WLOCK1_MODEL_WHY=1 $S/wlock1/target-model/release/wlock1-model word-2p-exec-collision   # + a trace per progress failure
(cd wlock1/lean && lake build && lake env lean Axioms.lean)

# tests
wlock1/check.sh wlock1 full          # clippy + tests, the kill soak (WLOCK_KILL_SECS=30), FLD-2 fallback
J=4 wlock1/mutants.sh                # the new tests against broken versions of 0006 (J: cargo -j, default 2)
J=4 wlock1/crash.sh wlock1           # mpedb's macOS CI crash harnesses + the long-haul differential

# benchmarks
wlock1/bench/build-arm.sh series wlock1          # release mpedb-bench + mpedb per arm -> scratch/wlock1/bin/<arm>
(cd wlock1/bench/sqlite-incr && CARGO_TARGET_DIR=$S/wlock1/target-sqlite cargo build --release --offline) \
  && cp $S/wlock1/target-sqlite/release/sqlite-incr $S/wlock1/bin/
REPS=15 OUT=$S/runs/wlock1-day wlock1/bench/run-ab.sh day both   # P cores, no nice: the run in §6
REPS=15 wlock1/bench/run-ab.sh night both        # E cores, nice 10 (not run); summary.md in scratch/runs/wlock1-night
# profiles (§2, second pass): both arms alternating, then the sums
for i in 1 2 3 4 5 6 7 8; do for a in series wlock1; do
  wlock1/bench/profile.sh $S/wlock1/bin/$a/mpedb-bench $S/wlock1/prof2-$a-n/$i point-insert point-update; done; done
for a in series wlock1; do
  wlock1/bench/profile.sh $S/wlock1/bin/$a/mpedb-bench $S/wlock1/prof2-$a contended-writes
  wlock1/bench/profile-mp.sh $S/wlock1/bin/$a/mpedb $S/wlock1/prof2-mp-$a 4; done
python3 -I wlock1/bench/prof-agg.py $S/wlock1/prof2-wlock1-n point-insert       # also -series-, point-update
python3 -I wlock1/bench/prof-threads.py 'workloads::run_timed' $S/wlock1/prof2-wlock1/prof-contended-writes.sample.txt
python3 -I wlock1/bench/prof-threads.py 'stress::incr_child' $S/wlock1/prof2-mp-wlock1/prof-mp4.sample.txt

# the patch
wlock1/make-patch.sh                 # patches/0006-macos-writer-lock-word.patch, checked
```

