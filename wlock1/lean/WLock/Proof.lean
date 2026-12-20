import WLock.Model

/-!
# WLOCK1: mutual exclusion, for any number of processes

`mutual_exclusion`: in every reachable state, at most one process is in the
writer section, whatever mix of WLOCK1 and FLD-2 processes, crashes (with pid
reuse) and execs led there. The proof is one inductive invariant, `Inv`.

`dead_is_forever`: an identity that is not its pid's current incarnation
never becomes one again. This is what makes the takeover safe: the CAS can
only hand over a lock whose owner can never store again.
-/

namespace WLock

@[simp] theorem upd_same {α : Type} (f : Nat → α) (p : Nat) (a : α) : upd f p a p = a := by
  simp [upd]

@[simp] theorem upd_other {α : Type} (f : Nat → α) {p q : Nat} (a : α) (h : q ≠ p) :
    upd f p a q = f q := by
  simp [upd, h]

structure Inv (s : St) : Prop where
  /-- a WLOCK1 process in the section owns the word, and holds the shared flock -/
  secWord : ∀ p, s.pc p = .sec → s.kind p = .word → s.w = some (me s p) ∧ s.sh p = true
  /-- an FLD-2 process in the section holds `LOCK_EX` -/
  secFld2 : ∀ p, s.pc p = .sec → s.kind p = .fld2 → s.ex = some p
  /-- `LOCK_EX` and `LOCK_SH` are never held together -/
  exNoSh : ∀ p q, s.ex = some p → s.sh q = false
  wantShK : ∀ p, s.pc p = .wantSh → s.kind p = .word
  readyK : ∀ p, s.pc p = .ready → s.sh p = true ∧ s.kind p = .word
  /-- a pending takeover holds the shared flock and names a DEAD identity -/
  takeK : ∀ p o, s.pc p = .take o → s.sh p = true ∧ s.kind p = .word ∧ o.2 < s.inc o.1
  wantExK : ∀ p, s.pc p = .wantEx → s.kind p = .fld2
  /-- the word never names an incarnation that has not started -/
  wLe : ∀ o, s.w = some o → o.2 ≤ s.inc o.1

theorem inv_init (k : Nat → Kind) : Inv (init k) := by
  constructor <;> intros <;> simp_all [init]

/-- Mutual exclusion follows from the invariant. -/
theorem excl_of_inv {s : St} (hi : Inv s) {p q : Nat}
    (hp : s.pc p = .sec) (hq : s.pc q = .sec) : p = q := by
  cases hkp : s.kind p <;> cases hkq : s.kind q
  · have a := (hi.secWord p hp hkp).1
    have b := (hi.secWord q hq hkq).1
    rw [a] at b
    simp [me] at b
    exact b.1
  · have a := (hi.secWord p hp hkp).2
    have b := hi.exNoSh q p (hi.secFld2 q hq hkq)
    rw [a] at b
    contradiction
  · have a := (hi.secWord q hq hkq).2
    have b := hi.exNoSh p q (hi.secFld2 p hp hkp)
    rw [a] at b
    contradiction
  · have a := hi.secFld2 p hp hkp
    have b := hi.secFld2 q hq hkq
    rw [a] at b
    exact Option.some.inj b

theorem inv_step {s t : St} (hi : Inv s) (h : Step s t) : Inv t := by
  obtain ⟨secWord, secFld2, exNoSh, wantShK, readyK, takeK, wantExK, wLe⟩ := hi
  cases h with
  | beginWord p hk hp =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq; split at hq <;> contradiction
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq; split at hq <;> contradiction
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; exact hk
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
        cases hs : s.sh q
        · simp [hs] at hq
        · exact ⟨rfl, hk⟩
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq; split at hq <;> contradiction
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq; split at hq <;> contradiction
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | takeSh p hp hex =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq ⊢; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · intro a b ha; simp [hex] at ha
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; exact ⟨by simp, wantShK q hp⟩
      · simp [e] at hq ⊢; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq ⊢; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | casFree p hp hw =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; exact ⟨by simp [me], (readyK q hp).1⟩
      · simp [e] at hq
        have := (secWord q hq hkq).1
        rw [hw] at this; contradiction
    · intro q hq hkq
      by_cases e : q = p
      · subst e; have := (readyK q hp).2; rw [this] at hkq; contradiction
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · intro o ho; simp [me] at ho; subst ho; simp
  | staleSelf p hp hw =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; exact ⟨hw, (readyK q hp).1⟩
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; have := (readyK q hp).2; rw [this] at hkq; contradiction
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | suspect p o hp hw hdead =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o' hq
      by_cases e : q = p
      · subst e; simp at hq; subst hq
        have := wLe o hw
        exact ⟨(readyK q hp).1, (readyK q hp).2, show o.2 < s.inc o.1 by omega⟩
      · simp [e] at hq; exact takeK q o' hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | takeOver p o hp hw =>
    have ⟨hsh, hk, hdead⟩ := takeK p o hp
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; exact ⟨by simp [me], hsh⟩
      · -- q in the section owns the word, so the word is q's live identity,
        -- which the takeover judged dead: impossible
        simp [e] at hq
        have := (secWord q hq hkq).1
        rw [hw] at this
        have ho : o = me s q := Option.some.inj this
        rw [ho] at hdead
        simp [me] at hdead
    · intro q hq hkq
      by_cases e : q = p
      · subst e; rw [hk] at hkq; contradiction
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o' hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o' hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · intro o' ho; simp [me] at ho; subst ho; simp
  | takeFail p o hp =>
    have ⟨hsh, hk, _⟩ := takeK p o hp
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; exact ⟨hsh, hk⟩
      · simp [e] at hq; exact readyK q hq
    · intro q o' hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o' hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | releaseWord p hk hp =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq
        have ⟨hwq, hsq⟩ := secWord q hq hkq
        -- the word is q's, not p's, so p's release leaves it alone
        have hne : s.w ≠ some (me s p) := by
          rw [hwq]; simp [me]; intro h; exact absurd h e
        simp [hne]; exact ⟨hwq, hsq⟩
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · intro o ho
      split at ho
      · contradiction
      · exact wLe o ho
  | beginFld2 p hk hp =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; exact hk
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | takeEx p hp hex hsh =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; have := wantExK q hp; rw [this] at hkq; contradiction
      · simp [e] at hq
        have := (secWord q hq hkq).2
        rw [hsh q] at this; contradiction
    · intro q hq hkq
      by_cases e : q = p
      · subst e; rfl
      · simp [e] at hq
        have := secFld2 q hq hkq
        rw [hex] at this; contradiction
    · intro _ q _; exact hsh q
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | releaseFld2 p hk hp =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · -- q is FLD-2 in the section too: then q = p by LOCK_EX, contradiction
        simp [e] at hq
        have a := secFld2 q hq hkq
        have b := secFld2 p hp hk
        rw [a] at b; exact absurd (Option.some.inj b) e
    · intro a q ha; simp at ha
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | giveUp p hp =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · exact wLe
  | crash p =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq ⊢
        have ⟨a, b⟩ := secWord q hq hkq
        exact ⟨by simp [me, e] at a ⊢; exact a, b⟩
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq
        have a := secFld2 q hq hkq
        have hne : s.ex ≠ some p := by rw [a]; simp; exact e
        simp [hne]; exact a
    · intro a q ha
      by_cases e : q = p
      · subst e; simp
      · simp [e]
        split at ha
        · contradiction
        · exact exNoSh a q ha
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq ⊢; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq ⊢
        have ⟨a, b, c⟩ := takeK q o hq
        refine ⟨a, b, ?_⟩
        by_cases f : o.1 = p
        · rw [f] at c ⊢; simp; omega
        · simp [f]; exact c
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · intro o ho
      have := wLe o ho
      by_cases f : o.1 = p
      · rw [f] at this ⊢; simp; omega
      · simp [f]; exact this
  | exec p =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq ⊢
        exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq
        have a := secFld2 q hq hkq
        have hne : s.ex ≠ some p := by rw [a]; simp; exact e
        simp [hne]; exact a
    · intro a q ha
      by_cases e : q = p
      · subst e; simp
      · simp [e]
        split at ha
        · contradiction
        · exact exNoSh a q ha
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq ⊢; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq ⊢; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · exact wLe

theorem inv_reach {k : Nat → Kind} {s : St} (h : Reach k s) : Inv s := by
  induction h with
  | init => exact inv_init k
  | step _ hs ih => exact inv_step ih hs

/-- **Mutual exclusion.** In every reachable state, with any number of
processes of either build, any crashes (pid reuse included) and any execs, at
most one process is in the writer section. -/
theorem mutual_exclusion {k : Nat → Kind} {s : St} (h : Reach k s) {p q : Nat}
    (hp : s.pc p = .sec) (hq : s.pc q = .sec) : p = q :=
  excl_of_inv (inv_reach h) hp hq

/-- A WLOCK1 writer in the section owns the word: the word names its live
identity. So a takeover (which needs a dead identity) cannot take it. -/
theorem holder_owns_word {k : Nat → Kind} {s : St} (h : Reach k s) {p : Nat}
    (hp : s.pc p = .sec) (hk : s.kind p = .word) : s.w = some (me s p) :=
  ((inv_reach h).secWord p hp hk).1

/-- **A dead identity stays dead**: incarnations only grow. -/
theorem dead_is_forever {s t : St} (h : Step s t) (i : Ident) (hle : i.2 ≤ s.inc i.1)
    (hd : s.inc i.1 ≠ i.2) : t.inc i.1 ≠ i.2 := by
  cases h with
  | crash p =>
    show upd s.inc p (s.inc p + 1) i.1 ≠ i.2
    by_cases f : i.1 = p
    · rw [f] at hle hd ⊢; simp; omega
    · simp [f]; exact hd
  | _ => exact hd

end WLock
