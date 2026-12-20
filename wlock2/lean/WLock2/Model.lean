/-!
# WLOCK2: the writer lock with the advisory queue, as a transition system

WLOCK1's model (wlock1/lean/WLock/Model.lean) with what patch 0007 adds. Any
number of processes, each a word-lock build or an FLD-2 build
(`flock(LOCK_EX)` per transaction), attached to one file. A word-lock build is
a 0006 or a 0007 build: they share the lock word and take the same steps on
it, so one kind stands for both, and a mix of them is covered.

What is new:

* `q`: the whole queue (claims, asks, the reservation, the cursor, the slots'
  sequence words) as ONE value of an arbitrary type `Q`. The step `queue` sets
  it to anything, at any time, by anybody. That covers every correct use of
  the queue, every stale one, and garbage.
* `giveBack`: a process that has just taken the free word finds the lock
  reserved for another waiter and frees it again, without having been in the
  section (`Queue::look`). Its pc is `won` between the CAS and that decision.
* `stop`: a process takes no further step (SIGSTOP). Nothing needs modelling:
  a process that never steps again is a run in which it never steps again.

The rest is as in WLOCK1: `crash` at any step with the pid reused at once
(this is also an ordinary exec), `exec` with the kept idversion bits colliding
(same identity, no threads, no fds), and `owner_dead` answering "dead" only for
an identity that is not its pid's current incarnation.

`stale p` is a ghost: process p's image has exec'd with colliding bits while
the word named it, so the word may name p although p never took it.
-/

namespace WLock2

inductive Kind where
  | word
  | fld2
  deriving DecidableEq

/-- `(pid slot, incarnation)`: one process image. -/
abbrev Ident := Nat × Nat

inductive Pc where
  | idle
  /-- wants `flock(LOCK_SH)` (`hold_shared`) -/
  | wantSh
  /-- about to look at the word; waiting, asleep or spinning -/
  | ready
  /-- `owner_dead(o)` said dead; the takeover CAS from `o` is next -/
  | take (o : Ident)
  /-- the CAS from free succeeded; looks at the reservation again -/
  | won
  /-- FLD-2: wants `flock(LOCK_EX)` -/
  | wantEx
  /-- in the writer section -/
  | sec
  deriving DecidableEq

structure St (Q : Type) where
  kind : Nat → Kind
  inc : Nat → Nat
  pc : Nat → Pc
  sh : Nat → Bool
  ex : Option Nat
  w : Option Ident
  stale : Nat → Bool
  q : Q

def upd {α : Type} (f : Nat → α) (p : Nat) (a : α) : Nat → α :=
  fun q => if q = p then a else f q

variable {Q : Type}

def me (s : St Q) (p : Nat) : Ident := (p, s.inc p)

def init (kind : Nat → Kind) (q : Q) : St Q :=
  { kind, inc := fun _ => 0, pc := fun _ => .idle, sh := fun _ => false, ex := none, w := none,
    stale := fun _ => false, q }

inductive Step : St Q → St Q → Prop where
  /-- anything at all happens to the queue -/
  | queue (s : St Q) (q' : Q) : Step s { s with q := q' }
  | beginWord (s : St Q) (p : Nat) :
      s.kind p = .word → s.pc p = .idle →
      Step s { s with pc := upd s.pc p (if s.sh p then .ready else .wantSh) }
  | takeSh (s : St Q) (p : Nat) :
      s.pc p = .wantSh → s.ex = none →
      Step s { s with sh := upd s.sh p true, pc := upd s.pc p .ready }
  /-- `CAS(0 → me)` -/
  | casFree (s : St Q) (p : Nat) :
      s.pc p = .ready → s.w = none →
      Step s { s with w := some (me s p), pc := upd s.pc p .won }
  /-- the lock is its own to keep -/
  | keep (s : St Q) (p : Nat) :
      s.pc p = .won →
      Step s { s with pc := upd s.pc p .sec }
  /-- the lock is reserved for another by now: free it again -/
  | giveBack (s : St Q) (p : Nat) :
      s.pc p = .won →
      Step s { s with w := none, pc := upd s.pc p .ready }
  /-- the word holds our own identity: left by a previous image -/
  | staleSelf (s : St Q) (p : Nat) :
      s.pc p = .ready → s.w = some (me s p) →
      Step s { s with pc := upd s.pc p .sec, stale := upd s.stale p false }
  /-- `owner_dead(o)`: only a definite death answers yes -/
  | suspect (s : St Q) (p : Nat) (o : Ident) :
      s.pc p = .ready → s.w = some o → s.inc o.1 ≠ o.2 →
      Step s { s with pc := upd s.pc p (.take o) }
  /-- `CAS(o → me)`: the takeover, from exactly the word judged dead -/
  | takeOver (s : St Q) (p : Nat) (o : Ident) :
      s.pc p = .take o → s.w = some o →
      Step s { s with w := some (me s p), pc := upd s.pc p .sec }
  | takeFail (s : St Q) (p : Nat) (o : Ident) :
      s.pc p = .take o →
      Step s { s with pc := upd s.pc p .ready }
  /-- `release`: free the word only if it still names us -/
  | releaseWord (s : St Q) (p : Nat) :
      s.kind p = .word → s.pc p = .sec →
      Step s { s with w := (if s.w = some (me s p) then none else s.w), pc := upd s.pc p .idle }
  | beginFld2 (s : St Q) (p : Nat) :
      s.kind p = .fld2 → s.pc p = .idle →
      Step s { s with pc := upd s.pc p .wantEx }
  | takeEx (s : St Q) (p : Nat) :
      s.pc p = .wantEx → s.ex = none → (∀ r, s.sh r = false) →
      Step s { s with ex := some p, pc := upd s.pc p .sec }
  | releaseFld2 (s : St Q) (p : Nat) :
      s.kind p = .fld2 → s.pc p = .sec →
      Step s { s with ex := none, pc := upd s.pc p .idle }
  /-- a trylock that gives up, from anywhere it owns nothing -/
  | giveUp (s : St Q) (p : Nat) :
      s.pc p ≠ .sec → s.pc p ≠ .won →
      Step s { s with pc := upd s.pc p .idle }
  /-- SIGKILL at any step; the kernel drops the flocks; the pid is reused -/
  | crash (s : St Q) (p : Nat) :
      Step s { s with inc := upd s.inc p (s.inc p + 1), pc := upd s.pc p .idle,
                      sh := upd s.sh p false, ex := (if s.ex = some p then none else s.ex),
                      stale := upd s.stale p false }
  /-- exec at any step, the idversion bits colliding -/
  | exec (s : St Q) (p : Nat) :
      Step s { s with pc := upd s.pc p .idle, sh := upd s.sh p false,
                      ex := (if s.ex = some p then none else s.ex),
                      stale := upd s.stale p true }

inductive Reach (kind : Nat → Kind) (q0 : Q) : St Q → Prop where
  | init : Reach kind q0 (init kind q0)
  | step {s t : St Q} : Reach kind q0 s → Step s t → Reach kind q0 t

end WLock2
