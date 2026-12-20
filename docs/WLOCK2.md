# WLOCK2: a queue behind the macOS writer lock word

Patch `patches/0007-macos-writer-lock-queue.patch`, on top of 0001-0006. It is meant to remove the p99
regression that [WLOCK1](WLOCK1.md) (patch 0006) left at many writers.

**Status.** Designed, implemented, tested, model-checked within bounds, and the mutual exclusion proved in
Lean. **Measured on GitHub-hosted macOS runners (§8): at 16 writers p99 is 0.30x `flock`'s and 0.35x 0006's,
in every one of 60 rounds on 4 machines, with throughput unchanged within the noise. At 2 writers throughput
is 0.89x 0006's.** Not yet measured on a Mac of our own.

## 1. The regression

WLOCK1's recorded runs (15 rounds, P cores), re-read per process. Medians over the rounds:

| 16 processes | 0001-0005 (`flock`) | + 0006 (lock word) |
|---|--:|--:|
| p50 | 6 µs | 4 µs |
| p99, best / median / worst process | 1129 / 1187 / 1252 µs | 1296 / 2024 / 2769 µs |
| longest operation | 34.4 ms | 15.3 ms |
| operations, busiest over least busy process | 1.2 | 2.7 |
| share of the time spent in the slowest 1 % (at least) | 11.8 % | 23 % |

Every process got a worse p99, not only an unlucky one. At 4 processes the worst p99 went from 22 to
115 µs, and at 64 from 6.3 to 17.2 ms.

## 2. The cause

The explanation so far was: only one waiter is woken, and new arrivals barge past it. That is **partly
right**. `wlock2/trace` counted events in 0006's loop with real processes (3 µs held, 1 µs outside,
1 s). It ran on the E cores of a busy machine, so only the counts mean something, not the times:

| processes | wakes that got the lock | lost to the releaser itself | lost to another process | sleeps per acquire that slept: mean / p50 / p99 / max |
|--:|--:|--:|--:|--:|
| 2 | 95 % | | | |
| 4 | 25 % | 4 % | 72 % | mean 4.0 |
| 16 | 16 % | 1 % | 83 % | 6.2 / 5 / 29 / 111 |
| 16, woken waiters spin again | 95 % | | | 1.1 / - / 2 / - |

"The releaser" is the last process that released with a waiter noted, so that split is approximate.

- The returning releaser is rarely the one that takes the lock. Some *other* process that is already
  awake does.
- **What makes it expensive is the woken waiter's behaviour.** In 0006 the spin budget is spent once per
  acquire and never renewed. A woken waiter therefore looks at the word once and, if it is taken, sleeps
  again behind all other sleepers. At 16 processes about five wakes in six are wasted, and the p99
  acquire needs 29 sleeps.
- WLOCK1's recorded profile agrees: at 4 processes 20 % of the running samples were in `__ulock_wake`.

## 3. Designs

`wlock2/sim` runs the designs in a small event simulation: 16 processes, with **assumed** costs (section
2 µs, 0.8 µs outside, +1.5 µs when the lock changes process, 1.5 µs for a wake call, 12 µs until the
woken process runs). It is a way to rule designs out. It is not a measurement.

| design | sections/s | p50 / p99 / p99.9 / max µs | judgement |
|---|--:|--:|---|
| 0006 | 284,926 | 2 / 758 / 1360 / 3130 | the problem |
| wake all | 251,756 | 18 / 396 / 614 / 1222 | a stampede at every release; no bound |
| woken waiters spin again | 276,638 | 46 / 193 / 281 / 540 | the simplest fix; no bound; gives up the low p50 |
| strict FIFO or ticket, handed over | 58,218 | 270 / 351 / 385 / 454 | the lock idles through every wake-up: about -80 %; a ticket held by a dead process blocks the rest |
| one "heir" on the word | 303,670 | 2 / 332 / 449 / 609 | as good here, but which sleeper becomes heir is the kernel's choice: no bound |
| **queue that reserves (chosen)** | 303,944 | 2 / 333 / 452 / 620 | a bound that can be proved; wakes exactly one chosen waiter |

| | handoff (the release writes the next owner) | reservation (chosen) |
|---|---|---|
| waiter killed before it runs | it owns the lock; takeover after a timeout | owns nothing; the others wait 50 µs, or one sleep timeout if all of them sleep |
| waiter *stopped* (SIGSTOP, debugger) | **blocks everybody until continued**: it is alive, so takeover must refuse | the same short wait, once per ask |
| PID reuse | a new way for a stale identity to own the lock | a stale slot costs a wait, never ownership |
| 0006 process in the same file | would find itself owner without knowing it | sees an ordinary free word |

The queue was chosen for the bound, for that crash and stop behaviour, and for compatibility. The
simulator gives it no speed advantage over the heir.

`flock` itself hands over: the new test `a_stopped_waiter_blocks_nobody` fails in `flock` mode ("a
stopped waiter blocks the others"), so it is skipped there. The cause is inferred from that failure; the
kernel source was not read.

## 4. The protocol

**The word is still the lock.** It changes exactly as in 0006: `0 → me`, `dead owner → me`, `me → 0`, plus
the WAIT bit. Everything below is advice, and may be stale or garbage without breaking exclusion.

Space (lock page, all zeroed at format, unused before; **the file format is unchanged**):

| offset | what |
|---|---|
| 136 | the lock word (0006) |
| 144-183 | `claimed`, `asked` (bit per slot), `reserved` (slot + 1), `cursor`, `turns` |
| 512-1535 | 64 slots of 16 bytes: `id`, `seq` |

1. An uncontended acquire and release are one CAS each, as before (plus one load of `reserved`, one of
   it again, and one of `asked`).
2. A waiter claims a slot with one CAS of its identity, sets its `claimed` bit, and sleeps on its own
   `seq` (`__ulock_wait`, always with a timeout, 1 to 16 ms as in 0006).
3. Once it has been awake it sets its `asked` bit and spins for 20 µs before it sleeps again.
4. A release with WAIT set takes the next asker from `cursor` on, cyclically, stores it in `reserved`,
   frees the word and pokes that slot. With no asker, it frees the word for anyone and wakes the next
   sleeper, so the lock does not idle while that one wakes up.
5. Other blocking acquirers hold back from a reserved lock for at most 50 µs. After that anyone takes it,
   the late waiter's ask is cleared, and the turn passes on. If all the others are asleep, the first whose
   sleep times out does this (1 ms at first, 16 ms at most), since the release woke only the late one.
6. An acquirer that has won the CAS looks at `reserved` again. If the lock is another waiter's by now, it
   frees it and pokes that waiter. (The model checker found this one, §6.)
7. Whoever takes the word while anyone asks sets WAIT on it, so that its release sees to the askers.
8. Claims of dead processes are cleared by a releasing owner (`proc_pidinfo`: no such process, or another
   idversion).
9. Every 16th contended release also wakes one sleeper on the word itself: a 0006 process, or one that
   found all 64 slots taken.

A trylock takes a free lock although it is reserved, because it cannot wait. The waiter keeps its place.

**Next to a process running 0006.** Safe, since both follow the same rules for the word. It is only less
fair: 0006 ignores reservations, its waiters get none, and its release does not poke slots, so a 0007
waiter may then sleep until its timeout (1 ms at first). 0005 and older use `flock` and are kept apart as
in WLOCK1. `MPEDB_WLOCK_FLOCK=1` still gives `flock`, unchanged.

## 5. What is proved (Lean 4, `wlock2/lean`, no `sorry`)

Any number of processes, crashes at every step with the PID reused at once, exec with colliding
idversion bits, `flock` builds mixed in. The queue is one value that *anyone may set to anything at any
time*, so the theorems hold for every queue rule, right or wrong.

| theorem | says |
|---|---|
| `mutual_exclusion` | at most one process is in the writer section |
| `holder_owns_word` | a word-lock writer in the section is the one the word names |
| `waiter_owns_nothing` | a process that only waits is never the owner (except after the exec collision) |
| `dead_is_forever` | an identity once dead stays dead |
| `free_word_can_be_taken` | a free word can be taken by any waiter in its own two steps, whatever the queue says |
| `Order.bounded_bypass` | from the moment slot `x` asks, at most K - 1 other slots are served before it |
| `Order.bound_is_reached` | K - 1 is exact for that rule |

Axioms: `propext` and `Quot.sound`; `bound_is_reached` also uses `Classical.choice`. The invariant is
WLOCK1's, with the give-back step and `waiter_owns_nothing` added.

`Order` is the serving rule alone, not the running protocol. That the code follows it is checked by the
model checker (3 processes) and the tests, not proved.

## 6. What is model-checked (`wlock2/model`)

The checker runs 0007's steps one memory access at a time, next to 0006 and `flock` processes, with kills,
stops, PID reuse, exec, reinit, a reader and a trylock. Sequentially consistent memory is assumed.

**The fairness property (BYP).** Once a waiter has asked, has looked, and has found the lock held, others
get the lock **at most K times** before it does, K being the number of slots: 64 in the code. One of them
is a release that had already looked for askers when this one asked; the other K - 1 are the slots ahead
of it. It holds when every process runs 0007, at most K wait, nobody uses trylock, nobody dies or is
stopped, and no reservation runs out. Outside those conditions there is no bound, only progress.

Two things the checker taught:
- A draft let an acquirer with an old look at `reserved` win a later CAS, again and again. Step 6 of the
  protocol is the fix.
- The bound was first stated as "the other processes, N - 1". That is wrong when sleeps time out: the
  release in flight adds one. The code did not change, only the claim.

**Results** (`wlock2-model`, 232 s on one core: all 28 runs as expected). Two processes unless said otherwise. Every
property holds in:

| run | what | states | transitions | result |
|---|---|--:|--:|---|
| `q-2p` | whole section, reader, 1 kill | 1,076,652 | 3,416,213 | holds |
| `q-2p-try` | the same with trylocks | 787,668 | 1,761,192 | holds |
| `q-2p-2threads` | 2 threads each, 1 kill | 3,815,140 | 10,905,252 | holds |
| `q-2p-exec-collision` | exec with colliding identity, 1 kill | 2,830,253 | 6,965,647 | holds |
| `q-2p-reinit` | boot reinit, 2 kills | 4,255,190 | 10,245,169 | holds |
| `q-3p-one-slot` | 3 processes, 1 slot: overflow, 1 kill | 5,850,902 | 20,213,844 | holds |
| `q+0006` | 0007 next to 0006, trylocks, 2 kills | 2,168,467 | 5,486,150 | holds |
| `2q+0006` | two 0007 and one 0006, 1 kill | 6,990,320 | 22,668,178 | holds |
| `q+fld2` | 0007 next to `flock`, 2 kills | 22,264 | 46,815 | holds |
| `lost-2p` | no timeouts, no faults | 4,299 | 8,496 | holds, at most 1 others first |
| `lost-3p` | no timeouts, no faults | 1,974,111 | 5,831,916 | holds, at most 2 others first |
| `order-3p` | timeouts, no faults | 3,325,353 | 10,139,217 | holds, at most 3 others first |
| `stop-2p` | 2 kills or stops | 916,576 | 2,143,249 | holds |
| `stop-3p` | 1 stopped process | 11,742,075 | 36,029,610 | holds |

**The larger bounds** (`wlock2-model --large`, cap 100 million states, one core, 46 minutes in all):

| run | what | states | result |
|---|---|--:|---|
| `large-kill-3p-2slots` | a kill among three waiting 0007 processes, 2 slots | 82,340,793 | **holds** (complete) |
| `large-2p` | 3 commits, 2 faults, reader, trylocks | 41,221,121 | holds (complete) |
| `large-2q+0006` | two 0007 and one 0006, 1 kill | 32,829,964 | holds (complete) |
| `large-kill-3p` | the same kill, 3 slots | over 100,000,000 | cap reached, nothing concluded |
| `large-order-3p-kill` | order with 2 kills, 3 slots | over 100,000,000 | cap reached |
| `large-3p-commits` | 3 processes, 1 kill, 3 slots | over 100,000,000 | cap reached |
| `large-3p-kill-stop-2` | kills and stops, 3 slots | over 100,000,000 | cap reached |
| `large-2p-2threads` | 2 threads each, 2 faults | over 100,000,000 | cap reached |

So a kill among three queued 0007 processes is now decided with 2 slots. With 3 slots it is still not: no
violation in 100 million states, which proves nothing. A run that reaches the cap is reported as
`UNEXPECTED` by the tool; none found a violation.

`order-3p` has 3 slots and reaches 3, so the bound K is tight there. The same model with the cursor removed
exceeds it.

**Planted mistakes: 14 of 14 found**, each by the property it should break:

| mistake | property | states until found |
|---|---|--:|
| `unknown-is-dead` | ME | 1,784 |
| `two-inners` | ME | 139 |
| `no-shared-flock` | ME | 194 |
| `reinit-clears-word` | ME | 694 |
| `takeover-store` | ME | 240,206 |
| `handoff` | OWN | 27,043 |
| `no-patience` | PROG | 6,126,804 |
| `no-recheck` | LOST | 1,619,892 |
| `poke-no-bump` | LOST | 1,889,985 |
| `purge-live` | LOST | 4,271,376 |
| `owner-blind` | BYP | 455,805 |
| `no-give-back` | BYP | 726,090 |
| `ignore-reserved` | BYP | 783,153 |
| `no-cursor` | BYP | 2,912,511 |

`PROG` (somebody can always commit) and `LOST` (with timeouts switched off no wake-up is lost) are
checked in the same runs.

## 7. Tests

Debug builds, E cores. `wlock2/check.sh`, `crash.sh` and `mutants.py` run them.

| what | result |
|---|---|
| clippy, `-D warnings`: mpedb-types, mpedb-core, mpedb | clean |
| mpedb-core | 166 passed, 0 failed, 10 ignored; 20 tests are new in 0007 |
| mpedb-types | 223 passed, 0 failed, 1 ignored |
| mpedb | 1339 passed, 0 failed, 10 ignored |
| `flock` fallback (`MPEDB_WLOCK_FLOCK=1`), attach and kill tests | 10 passed, 0 failed |
| kill soak, holder killed, 6 writers, 10 s | 1376 commits, 51 kills, 48 recoveries; none lost or doubled |
| kill soak, anyone killed, 6 writers, 10 s | 1274 commits, 47 kills, 24 recoveries; none lost or doubled |
| a writer that execs while holding the lock | taken over after 64 ms |
| a stopped waiter, 40 rounds | the others always go on |
| mpedb's crash harnesses, small sizes | 11 of 11 passed |
| planted faults in the Rust code | 14 of 14 caught, all by an assertion |

**Full run after the last test edits** (`check.sh full`, `crash.sh full`, 20 December, E cores): clippy on the
whole workspace clean; every crate's tests 2,054 passed, 0 failed; kill soak and `flock` fallback passed; all
11 crash harnesses at full size and the long differential against sqlite3 passed.

After the mpedb, mpedb-types and crash runs only tests and one comment were changed. The "ignored" tests are
the ones mpedb ignores, and the child halves of multi-process tests.

**Planted faults.** Each mutant gets its own copy of the source and the build, a time limit, and a process
group that is killed afterwards. Two things came out of this:
- Without takeover a test waited for ever. Tests that wait for the lock now fail after 30 s with their own
  message, so every fault is caught by an assertion, not by a timeout.
- `ignore-reserved` first survived: the second look (step 6) also keeps the order. The test now also checks
  that a newcomer does not take the lock and give it back.

`a_stopped_waiter_blocks_nobody` takes 1.5 to 20 s. Patch 0006 without the queue takes as long in the same test
(1.9 to 10 s on P cores, 21 to 22 s on E cores; 0007 1.5 to 9 s and 20 to 22 s), so that is the test and the
machine, not the queue.

## 8. Measured (GitHub-hosted macOS runners)

`.github/workflows/wlock2-bench.yml`, run 50685800152: four `macos-15` runners at once (Apple M1, virtual,
3 cores, macOS 15.8), 15 rounds each, every arm at 1, 2, 4, 8 and 16 writer processes in every round, in an
order that rotates; 1,200 of 1,200 runs ok. Ratios are paired within one round on one machine; "pooled" is
the median over all 60 rounds with a 95 % bootstrap interval (rounds resampled within machines). Raw
summaries: `wlock2/results/github-2026-12-20/`. A shared virtual machine with 3 cores: 16 processes are
oversubscribed and the absolute numbers are this machine's, so read the ratios.

| writers | p99, 0007 / `flock` | p99, 0007 / 0006 | throughput, 0007 / 0006 | throughput, 0007 / `flock` |
|--:|--:|--:|--:|--:|
| 1 | 0.84x [0.80, 0.86] | 1.00x [0.98, 1.01] | 1.00x [0.99, 1.01] | 1.26x [1.25, 1.27] |
| 2 | 0.61x [0.56, 0.63] | 0.50x [0.46, 0.53] | **0.89x [0.88, 0.93]** | 1.05x [1.02, 1.09] |
| 4 | 0.34x [0.32, 0.36] | 0.43x [0.38, 0.48] | 1.03x [1.01, 1.08] | 1.00x [0.93, 1.03] |
| 8 | 0.31x [0.27, 0.34] | 0.36x [0.33, 0.37] | 1.07x [1.03, 1.10] | 1.02x [0.98, 1.09] |
| 16 | **0.30x [0.26, 0.32]** | **0.35x [0.33, 0.39]** | 1.02x [0.97, 1.05] | 0.97x [0.91, 1.05] |

- **p99 at 2 to 16 writers:** 0007 is better than both `flock` and 0006 in all 60 rounds at every N. The four
  machines agree: at 16 writers their medians are 0.26x to 0.35x of `flock`'s.
- **p99.9 at 16 writers:** 0.19x `flock`'s and 0.27x 0006's, 60 of 60 rounds.
- **Fairness:** operations of the busiest process over the least busy one, at 16 writers: 1.08 (0007),
  1.14 (0006), 1.18 (`flock`).
- **Throughput:** the same as 0006 within the noise from 4 writers up, and 0.89x at 2 writers.
- **The question of §10 is answered for these machines:** p99 at 16 writers is well below `flock`'s, and
  throughput is not below 0006's there. The cost at 2 writers is new and is listed in §9.
- A first run on one runner (50684622559) gave the same picture: p99 at 16 writers 0.31x `flock`'s, 15 of 15 rounds.

## 9. Not proved, and known limits

- **Measured only on shared virtual machines** (§8). No run yet on a Mac of our own, with P and E cores.
- **2 writers lose throughput:** 0.89x 0006's [0.88, 0.93]. A woken waiter that holds back for a reservation
  costs more than it saves when only one other writer competes.
- 50 µs, 20 µs and "every 16th" come from WLOCK1's probes of wake-up and section times. They are not tuned.
- A kill among three queued 0007 processes is decided with 2 slots, not with 3 (§6).
- The bound has been checked for at most 3 processes and 3 slots. For more it rests on `Order.bounded_bypass`
  and the argument in §6.
- The Lean model and the checker assume sequentially consistent memory. The Rust orderings were argued by
  hand: the two store-then-load pairs (ask against release, ask against acquire) are SeqCst.
- Trylocks and 0006 processes go past the queue. Only blocking acquirers in 0007 are ordered.
- With more than 64 waiting *processes* the rest wait on the word as in 0006, without order.
- A waiter that cannot run within 50 µs loses its turn and asks again. On an overloaded machine the order
  can therefore degrade towards 0006's behaviour.
- A lock reserved for a stopped waiter while all the others sleep stands idle until one of their timeouts
  (1 to 16 ms), once per ask. 0006 has the like when it wakes a stopped waiter.
- A hung or stopped *owner* still blocks everybody, as with `flock` and 0006.
- The trace tool and the simulator are models of 0006's loop and of the designs. They do not run 0007.

## 10. When the machine is free

```sh
# 1. the comparison: flock, 0006, 0007, SQLite at 1, 2, 4, 8, 16 processes; 15 rounds, about 30 minutes
wlock2/bench/build.sh
wlock2/bench/final.sh            # refuses when the load is over 1.5 or on battery
#    -> scratch/runs/wlock2-day/summary.md: throughput, p50, p99, p99.9, max, ratios paired by round

# 2. the larger model-checker bounds: one core, about 11 GB, at most some 6 minutes for each of 8 runs. A run
#    that passes CAP says so and proves nothing; `large-kill-3p` is known to need more than 110 million.
taskpolicy -b scratch/wlock2/bin/wlock2-model --large    # CAP=<states> to change 100 million

# 3. the whole test suite, and WLOCK1's crash set at full size
wlock2/check.sh full
wlock2/crash.sh full
```

**On GitHub instead:** `.github/workflows/wlock2-bench.yml` runs the same build and comparison on four GitHub-hosted
macOS runners at once, and `wlock2/bench/combine.py` puts them together (started by hand: Actions, wlock2-bench, Run workflow). It is a shared virtual machine with 3 cores, so
16 processes are oversubscribed and absolute numbers differ from a Mac of one's own; the ratios between arms in the
same round on the same machine are the result: per machine, and pooled with a bootstrap interval. The summary is on the run's page and in its artifact.

The question to answer was whether 0007's p99 at 16 processes is at or below `flock`'s, with throughput not
below 0006's. If it is not, the three constants are the first thing to try. If the throughput loss is the
problem, "woken waiters spin again" is a two-line change to 0006 to compare against.

Latencies are written out by `wlock2/bench/stress-lat.patch`, applied to all three mpedb arms alike and not
part of 0007. SQLite's control (`wlock2/bench/sqlite-incr`) writes the same.

## 11. Where things are

| rule | Rust (`os/word_queue.rs`) | model checker mutant | Rust mutant (`wlock2/mutants.py`) |
|---|---|---|---|
| the word never names a waiter | `release` | `handoff` | `handoff` |
| a reservation runs out | `Patience`, `look` | `no-patience` | `no-patience`, `overdue-keeps-its-turn` |
| others hold back | `look` | `ignore-reserved` | `ignore-reserved` |
| look again after the CAS | `look` | `no-give-back` | `no-give-back` |
| an owner sees the askers | `taken` | `owner-blind` | `owner-blind` |
| cyclic order | `next`, `taken` | `no-cursor` | `no-cursor` |
| no lost wake-up | `acquire`, `poke` | `no-recheck`, `poke-no-bump` | `poke-no-bump` |
| only dead claims are cleared | `pick`, `claim` | `purge-live` | `no-purge`, `steal-live-claim`, `gone-ignores-image` |

| file | what |
|---|---|
| `wlock2/trace`, `wlock2/sim` | the event counter and the simulator (§2, §3) |
| `wlock2/model`, `wlock2/lean` | the model checker and the proofs |
| `wlock2/check.sh`, `crash.sh`, `mutants.py` | tests, crash harnesses, planted faults |
| `wlock2/make-patch.sh` | exports the patch and checks that the series gives the tested tree |
| `wlock2/bench` | the final comparison |
