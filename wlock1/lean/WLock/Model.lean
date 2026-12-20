/-!
# WLOCK1: the writer-lock protocol, as a transition system

mpedb on macOS, with the WLOCK1 patch (patches/0006). Any number of
processes, each either a WLOCK1 build (the lock word in the mapping, and
`flock(LOCK_SH)` on the sidecar once per process) or an older FLD-2 build
(`flock(LOCK_EX)` on the sidecar per transaction), all attached to one file.

What is modelled:

* A process is a pid slot `p : Nat`. Its current incarnation is `inc p`. The
  pair `(p, inc p)` is the identity the lock word holds: in the Rust code, a
  process IMAGE, `(pid, start time, p_idversion)`. A SIGKILL ends the
  incarnation and the pid is reused at once by a new process (`crash`). An
  exec keeps the pid and the start time but renews `p_idversion`, so an
  ordinary exec is a new identity too: the same `crash` step. `exec` is the
  other case, where the new idversion matches the old one in the 14 bits the
  word keeps: the identity survives the exec (docs/WLOCK1.md §3).
* One writer thread per process. The process-local ERRORCHECK mutex that
  serialises the threads of one process is a separate level, checked by the
  bounded model (wlock1/model, two threads per process), not here.
* The word holds an owner identity or nothing. The WAIT bit is left out: it
  changes which CAS succeeds, and every failed CAS in the code goes back to a
  state the model can also reach (`takeFail`, `giveUp`), so leaving it out only
  adds behaviours.
* `owner_dead` answers "dead" only for an identity that is not the current
  incarnation of its pid (`suspect`). It may also answer "alive or unknown",
  which is no step at all.
* The sysctl check and the takeover CAS are two steps (`suspect`, `takeOver`):
  the owner can change between them.

What is not modelled here: the commit, the meta slots, readers, DIRTY and the
recovery, durability, wake-ups. The bounded checker covers those (docs/WLOCK1.md
§5 says which property is shown where).
-/

namespace WLock

inductive Kind where
  | word
  | fld2
  deriving DecidableEq

/-- `(pid slot, incarnation)`: one process, as `(pid, start time)` names one. -/
abbrev Ident := Nat × Nat

inductive Pc where
  | idle
  /-- WLOCK1: wants `flock(LOCK_SH)` (`hold_shared`) -/
  | wantSh
  /-- WLOCK1: holds the shared flock, about to look at the word -/
  | ready
  /-- WLOCK1: `owner_dead(o)` said dead; the takeover CAS from `o` is next -/
  | take (o : Ident)
  /-- FLD-2: wants `flock(LOCK_EX)` -/
  | wantEx
  /-- in the writer section -/
  | sec
  deriving DecidableEq

structure St where
  kind : Nat → Kind
  inc : Nat → Nat
  pc : Nat → Pc
  /-- the process holds `flock(LOCK_SH)` on the sidecar -/
  sh : Nat → Bool
  /-- the process holding `flock(LOCK_EX)` on the sidecar -/
  ex : Option Nat
  /-- the lock word: `none` free, else its owner -/
  w : Option Ident

/-- Point update of a per-process field. -/
def upd {α : Type} (f : Nat → α) (p : Nat) (a : α) : Nat → α :=
  fun q => if q = p then a else f q

/-- This process's identity word (`word_lock::my_id`). -/
def me (s : St) (p : Nat) : Ident := (p, s.inc p)

def init (kind : Nat → Kind) : St :=
  { kind, inc := fun _ => 0, pc := fun _ => .idle, sh := fun _ => false, ex := none, w := none }

inductive Step : St → St → Prop where
  /-- WLOCK1 `lock_word`: after the local mutex; the shared flock is taken once -/
  | beginWord (s : St) (p : Nat) :
      s.kind p = .word → s.pc p = .idle →
      Step s { s with pc := upd s.pc p (if s.sh p then .ready else .wantSh) }
  /-- `flock(LOCK_SH)`: granted while nobody holds `LOCK_EX` -/
  | takeSh (s : St) (p : Nat) :
      s.pc p = .wantSh → s.ex = none →
      Step s { s with sh := upd s.sh p true, pc := upd s.pc p .ready }
  /-- `CAS(0 → me)` -/
  | casFree (s : St) (p : Nat) :
      s.pc p = .ready → s.w = none →
      Step s { s with w := some (me s p), pc := upd s.pc p .sec }
  /-- the word holds our own identity: a previous image of this process -/
  | staleSelf (s : St) (p : Nat) :
      s.pc p = .ready → s.w = some (me s p) →
      Step s { s with pc := upd s.pc p .sec }
  /-- `owner_dead(o)` for the word seen: only a definite death answers yes -/
  | suspect (s : St) (p : Nat) (o : Ident) :
      s.pc p = .ready → s.w = some o → s.inc o.1 ≠ o.2 →
      Step s { s with pc := upd s.pc p (.take o) }
  /-- `CAS(o → me)`: the takeover, from exactly the word judged dead -/
  | takeOver (s : St) (p : Nat) (o : Ident) :
      s.pc p = .take o → s.w = some o →
      Step s { s with w := some (me s p), pc := upd s.pc p .sec }
  /-- the takeover CAS failed (or the waiter looks again) -/
  | takeFail (s : St) (p : Nat) (o : Ident) :
      s.pc p = .take o →
      Step s { s with pc := upd s.pc p .ready }
  /-- `release`: clear the word only if it still names us -/
  | releaseWord (s : St) (p : Nat) :
      s.kind p = .word → s.pc p = .sec →
      Step s { s with w := (if s.w = some (me s p) then none else s.w), pc := upd s.pc p .idle }
  | beginFld2 (s : St) (p : Nat) :
      s.kind p = .fld2 → s.pc p = .idle →
      Step s { s with pc := upd s.pc p .wantEx }
  /-- `flock(LOCK_EX)`: granted while nobody holds the flock at all -/
  | takeEx (s : St) (p : Nat) :
      s.pc p = .wantEx → s.ex = none → (∀ q, s.sh q = false) →
      Step s { s with ex := some p, pc := upd s.pc p .sec }
  | releaseFld2 (s : St) (p : Nat) :
      s.kind p = .fld2 → s.pc p = .sec →
      Step s { s with ex := none, pc := upd s.pc p .idle }
  /-- a trylock that gives up, from anywhere outside the section -/
  | giveUp (s : St) (p : Nat) :
      s.pc p ≠ .sec →
      Step s { s with pc := upd s.pc p .idle }
  /-- SIGKILL at any step; the kernel drops the flocks; the pid is reused -/
  | crash (s : St) (p : Nat) :
      Step s { s with inc := upd s.inc p (s.inc p + 1), pc := upd s.pc p .idle,
                      sh := upd s.sh p false, ex := (if s.ex = some p then none else s.ex) }
  /-- exec at any step, the idversion bits colliding: same identity, no
  threads, no fds (CLOEXEC). An ordinary exec is `crash`. -/
  | exec (s : St) (p : Nat) :
      Step s { s with pc := upd s.pc p .idle, sh := upd s.sh p false,
                      ex := (if s.ex = some p then none else s.ex) }

inductive Reach (kind : Nat → Kind) : St → Prop where
  | init : Reach kind (init kind)
  | step {s t : St} : Reach kind s → Step s t → Reach kind t

end WLock
