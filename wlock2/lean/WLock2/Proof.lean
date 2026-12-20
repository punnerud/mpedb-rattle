import WLock2.Model

/-!
# WLOCK2: mutual exclusion, whatever the queue says

`mutual_exclusion`: at most one process is in the writer section, for any
number of processes of either build, any crashes, pid reuse and execs, and any
contents of the queue.

`waiter_owns_nothing`: unless it exec'd with colliding idversion bits, a
word-lock process that the word names is in the section, or is about to decide
whether to enter it. So a waiter that dies or is stopped never owns the lock,
and the others never need it to act. (A design where the release writes the
next waiter's identity into the word does not have this property.)

`free_word_can_be_taken`: whenever the word is free, every process that waits
can take it in two steps, whatever the queue says and whatever the others do or
do not do. With `dead_is_forever` and the takeover this is why a reservation
for a dead or stopped waiter cannot block anyone for good.
-/

namespace WLock2

variable {Q : Type}

@[simp] theorem upd_same {α : Type} (f : Nat → α) (p : Nat) (a : α) : upd f p a p = a := by
  simp [upd]

@[simp] theorem upd_other {α : Type} (f : Nat → α) {p q : Nat} (a : α) (h : q ≠ p) :
    upd f p a q = f q := by
  simp [upd, h]

/-- owns the word or the flock: in the section, or just took the word -/
def Pc.holds : Pc → Bool
  | .sec => true
  | .won => true
  | _ => false

structure Inv (s : St Q) : Prop where
  secWord : ∀ p, (s.pc p).holds = true → s.kind p = .word → s.w = some (me s p) ∧ s.sh p = true
  secFld2 : ∀ p, (s.pc p).holds = true → s.kind p = .fld2 → s.ex = some p
  exNoSh : ∀ p q, s.ex = some p → s.sh q = false
  wonK : ∀ p, s.pc p = .won → s.kind p = .word
  wantShK : ∀ p, s.pc p = .wantSh → s.kind p = .word
  readyK : ∀ p, s.pc p = .ready → s.sh p = true ∧ s.kind p = .word
  takeK : ∀ p o, s.pc p = .take o → s.sh p = true ∧ s.kind p = .word ∧ o.2 < s.inc o.1
  wantExK : ∀ p, s.pc p = .wantEx → s.kind p = .fld2
  wLe : ∀ o, s.w = some o → o.2 ≤ s.inc o.1
  /-- the word names a word-lock process's current image only if that process
  holds it, or exec'd -/
  named : ∀ p, s.kind p = .word → s.w = some (me s p) → (s.pc p).holds = true ∨ s.stale p = true

theorem inv_init (k : Nat → Kind) (q : Q) : Inv (init k q) := by
  constructor <;> intros <;> simp_all [init, Pc.holds]

theorem excl_of_inv {s : St Q} (hi : Inv s) {p q : Nat}
    (hp : (s.pc p).holds = true) (hq : (s.pc q).holds = true) : p = q := by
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

/-- A step that only moves `p` to a pc that holds nothing, and changes neither
the word, the flocks, the incarnations nor the ghost. -/
theorem inv_move {s : St Q} (hi : Inv s) (p : Nat) (c : Pc)
    (hp : (s.pc p).holds = false) (hc : c.holds = false)
    (h1 : c = .wantSh → s.kind p = .word)
    (h2 : c = .ready → s.sh p = true ∧ s.kind p = .word)
    (h3 : ∀ o, c = .take o → s.sh p = true ∧ s.kind p = .word ∧ o.2 < s.inc o.1)
    (h4 : c = .wantEx → s.kind p = .fld2) :
    Inv { s with pc := upd s.pc p c } := by
  obtain ⟨secWord, secFld2, exNoSh, wonK, wantShK, readyK, takeK, wantExK, wLe, named⟩ := hi
  constructor
  · intro q hq hkq
    by_cases e : q = p
    · subst e; simp [hc] at hq
    · simp [e] at hq; exact secWord q hq hkq
  · intro q hq hkq
    by_cases e : q = p
    · subst e; simp [hc] at hq
    · simp [e] at hq; exact secFld2 q hq hkq
  · exact exNoSh
  · intro q hq
    by_cases e : q = p
    · subst e; simp at hq; subst hq; simp [Pc.holds] at hc
    · simp [e] at hq; exact wonK q hq
  · intro q hq
    by_cases e : q = p
    · subst e; simp at hq; exact h1 hq
    · simp [e] at hq; exact wantShK q hq
  · intro q hq
    by_cases e : q = p
    · subst e; simp at hq; exact h2 hq
    · simp [e] at hq; exact readyK q hq
  · intro q o hq
    by_cases e : q = p
    · subst e; simp at hq; exact h3 o hq
    · simp [e] at hq; exact takeK q o hq
  · intro q hq
    by_cases e : q = p
    · subst e; simp at hq; exact h4 hq
    · simp [e] at hq; exact wantExK q hq
  · exact wLe
  · intro q hkq hq
    have := named q hkq hq
    by_cases e : q = p
    · subst e; rw [hp] at this; simp at this; exact Or.inr this
    · simp [e]; exact this

/-- `p`, which waits with the shared flock and owns nothing, stores its
identity into a word that is free or names a dead image. -/
theorem inv_grab {s : St Q} (hi : Inv s) (p : Nat) (c : Pc) (hc : c = .won ∨ c = .sec)
    (hsh : s.sh p = true) (hk : s.kind p = .word)
    (hw : ∀ r, s.w ≠ some (me s r)) :
    Inv { s with w := some (me s p), pc := upd s.pc p c } := by
  obtain ⟨secWord, secFld2, exNoSh, wonK, wantShK, readyK, takeK, wantExK, wLe, named⟩ := hi
  have hh : c.holds = true := by rcases hc with h | h <;> subst h <;> rfl
  constructor
  · intro q hq hkq
    by_cases e : q = p
    · subst e; exact ⟨rfl, hsh⟩
    · simp [e] at hq
      exact absurd (secWord q hq hkq).1 (hw q)
  · intro q hq hkq
    by_cases e : q = p
    · subst e; rw [hk] at hkq; contradiction
    · simp [e] at hq; exact secFld2 q hq hkq
  · exact exNoSh
  · intro q hq
    by_cases e : q = p
    · subst e; exact hk
    · simp [e] at hq; exact wonK q hq
  · intro q hq
    by_cases e : q = p
    · subst e; simp at hq; subst hq; simp [Pc.holds] at hh
    · simp [e] at hq; exact wantShK q hq
  · intro q hq
    by_cases e : q = p
    · subst e; simp at hq; subst hq; simp [Pc.holds] at hh
    · simp [e] at hq; exact readyK q hq
  · intro q o hq
    by_cases e : q = p
    · subst e; simp at hq; subst hq; simp [Pc.holds] at hh
    · simp [e] at hq; exact takeK q o hq
  · intro q hq
    by_cases e : q = p
    · subst e; simp at hq; subst hq; simp [Pc.holds] at hh
    · simp [e] at hq; exact wantExK q hq
  · intro o ho; simp [me] at ho; subst ho; simp
  · intro q _ hq
    simp [me] at hq
    obtain ⟨e, _⟩ := hq
    subst e; simp [hh]

theorem inv_step {s t : St Q} (hi : Inv s) (h : Step s t) : Inv t := by
  have hi' := hi
  obtain ⟨secWord, secFld2, exNoSh, wonK, wantShK, readyK, takeK, wantExK, wLe, named⟩ := hi
  cases h with
  | queue q' =>
    exact ⟨secWord, secFld2, exNoSh, wonK, wantShK, readyK, takeK, wantExK, wLe, named⟩
  | beginWord p hk hp =>
    apply inv_move hi' p _ (by simp [hp, Pc.holds])
    · split <;> rfl
    · intro _; exact hk
    · intro h; cases hs : s.sh p
      · simp [hs] at h
      · exact ⟨rfl, hk⟩
    · intro o h; split at h <;> contradiction
    · intro h; split at h <;> contradiction
  | takeSh p hp hex =>
    have hk := wantShK p hp
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq ⊢; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · intro a b ha; simp [hex] at ha
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wonK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; exact hk
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; exact ⟨by simp, hk⟩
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
    · intro q hkq hq
      have := named q hkq hq
      by_cases e : q = p
      · subst e; simp [hp, Pc.holds] at this; exact Or.inr this
      · simp [e]; exact this
  | casFree p hp hw =>
    exact inv_grab hi' p _ (Or.inl rfl) (readyK p hp).1 (readyK p hp).2 (by intro r; simp [hw])
  | keep p hp =>
    have hk := wonK p hp
    have hold : (s.pc p).holds = true := by simp [hp, Pc.holds]
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; exact secWord q hold hkq
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; exact secFld2 q hold hkq
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; exact hk
      · simp [e] at hq; exact wonK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; exact hk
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
    · intro q hkq hq
      by_cases e : q = p
      · subst e; simp [Pc.holds]
      · simp [e]; exact named q hkq hq
  | giveBack p hp =>
    have hk := wonK p hp
    have hold : (s.pc p).holds = true := by simp [hp, Pc.holds]
    have hsh := (secWord p hold hk).2
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq; exact absurd (excl_of_inv hi' hq hold) e
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wonK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantShK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; exact ⟨hsh, hk⟩
      · simp [e] at hq; exact readyK q hq
    · intro q o hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact takeK q o hq
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wantExK q hq
    · intro o ho; simp at ho
    · intro q _ hq; simp at hq
  | staleSelf p hp hw =>
    have ⟨hsh, hk⟩ := readyK p hp
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; exact ⟨hw, hsh⟩
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; rw [hk] at hkq; contradiction
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; exact hk
      · simp [e] at hq; exact wonK q hq
    · intro q hq
      by_cases e : q = p
      · subst e; exact hk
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
    · intro q hkq hq
      by_cases e : q = p
      · subst e; simp [Pc.holds]
      · simp [e]; exact named q hkq hq
  | suspect p o hp hw hdead =>
    have ⟨hsh, hk⟩ := readyK p hp
    apply inv_move hi' p _ (by simp [hp, Pc.holds]) rfl
    · intro h; contradiction
    · intro h; contradiction
    · intro o' h
      have e : o = o' := by simpa using h
      subst e
      have := wLe o hw
      exact ⟨hsh, hk, by omega⟩
    · intro h; contradiction
  | takeOver p o hp hw =>
    have ⟨hsh, hk, hdead⟩ := takeK p o hp
    apply inv_grab hi' p _ (Or.inr rfl) hsh hk
    intro r hr
    -- the word names r's live image, but the takeover judged it dead
    rw [hw] at hr
    have ho : o = me s r := Option.some.inj hr
    rw [ho] at hdead
    simp [me] at hdead
  | takeFail p o hp =>
    have ⟨hsh, hk, _⟩ := takeK p o hp
    apply inv_move hi' p _ (by simp [hp, Pc.holds]) rfl
    · intro h; contradiction
    · intro _; exact ⟨hsh, hk⟩
    · intro o' h; contradiction
    · intro h; contradiction
  | releaseWord p hk hp =>
    have hold : (s.pc p).holds = true := by simp [hp, Pc.holds]
    have hwp := (secWord p hold hk).1
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq; exact absurd (excl_of_inv hi' hq hold) e
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq; exact secFld2 q hq hkq
    · exact exNoSh
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wonK q hq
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
    · intro o ho; simp [hwp] at ho
    · intro q _ hq; simp [hwp] at hq
  | beginFld2 p hk hp =>
    apply inv_move hi' p _ (by simp [hp, Pc.holds]) rfl
    · intro h; contradiction
    · intro h; contradiction
    · intro o' h; contradiction
    · intro _; exact hk
  | takeEx p hp hex hsh =>
    have hk := wantExK p hp
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; rw [hk] at hkq; contradiction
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
      · simp [e] at hq; exact wonK q hq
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
    · intro q hkq hq
      by_cases e : q = p
      · subst e; simp [Pc.holds]
      · simp [e]; exact named q hkq hq
  | releaseFld2 p hk hp =>
    have hold : (s.pc p).holds = true := by simp [hp, Pc.holds]
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq; exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq; exact absurd (excl_of_inv hi' hq hold) e
    · intro a q ha; simp at ha
    · intro q hq
      by_cases e : q = p
      · subst e; simp at hq
      · simp [e] at hq; exact wonK q hq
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
    · intro q hkq hq
      by_cases e : q = p
      · subst e; rw [hk] at hkq; contradiction
      · simp [e]; exact named q hkq hq
  | giveUp p hp hp' =>
    apply inv_move hi' p _ _ rfl
    · intro h; contradiction
    · intro h; contradiction
    · intro o' h; contradiction
    · intro h; contradiction
    · cases h : s.pc p <;> simp_all [Pc.holds]
  | crash p =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq ⊢
        have ⟨a, b⟩ := secWord q hq hkq
        exact ⟨by simp [me, e] at a ⊢; exact a, b⟩
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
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
      · simp [e] at hq; exact wonK q hq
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
    · intro q hkq hq
      by_cases e : q = p
      · -- the new incarnation has not started when the word was written
        subst e
        have := wLe _ hq
        simp [me] at this
        omega
      · simp [me, e] at hq ⊢
        exact named q hkq (by simp [me]; exact hq)
  | exec p =>
    constructor
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
      · simp [e] at hq ⊢
        exact secWord q hq hkq
    · intro q hq hkq
      by_cases e : q = p
      · subst e; simp [Pc.holds] at hq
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
      · simp [e] at hq; exact wonK q hq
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
    · intro q hkq hq
      by_cases e : q = p
      · subst e; simp
      · simp [e]; exact named q hkq hq

theorem inv_reach {k : Nat → Kind} {q0 : Q} {s : St Q} (h : Reach k q0 s) : Inv s := by
  induction h with
  | init => exact inv_init k q0
  | step _ hs ih => exact inv_step ih hs

/-- **Mutual exclusion.** In every reachable state, with any number of
processes of either build, any crashes (pid reuse included), any execs, and
anything at all in the queue, at most one process is in the writer section. -/
theorem mutual_exclusion {k : Nat → Kind} {q0 : Q} {s : St Q} (h : Reach k q0 s) {p q : Nat}
    (hp : s.pc p = .sec) (hq : s.pc q = .sec) : p = q :=
  excl_of_inv (inv_reach h) (by simp [hp, Pc.holds]) (by simp [hq, Pc.holds])

/-- A word-lock writer in the section owns the word. -/
theorem holder_owns_word {k : Nat → Kind} {q0 : Q} {s : St Q} (h : Reach k q0 s) {p : Nat}
    (hp : s.pc p = .sec) (hk : s.kind p = .word) : s.w = some (me s p) :=
  ((inv_reach h).secWord p (by simp [hp, Pc.holds]) hk).1

/-- **A waiter owns nothing.** A word-lock process that waits (idle, asleep,
spinning, asking, reserved for, about to take over) is never the owner the
word names, unless its image exec'd with colliding idversion bits. -/
theorem waiter_owns_nothing {k : Nat → Kind} {q0 : Q} {s : St Q} (h : Reach k q0 s) {p : Nat}
    (hk : s.kind p = .word) (h1 : s.pc p ≠ .sec) (h2 : s.pc p ≠ .won) (hs : s.stale p = false) :
    s.w ≠ some (me s p) := by
  intro hw
  rcases (inv_reach h).named p hk hw with a | a
  · cases hc : s.pc p <;> simp_all [Pc.holds]
  · rw [hs] at a; contradiction

/-- **A dead identity stays dead**: incarnations only grow. -/
theorem dead_is_forever {s t : St Q} (h : Step s t) (i : Ident) (hle : i.2 ≤ s.inc i.1)
    (hd : s.inc i.1 ≠ i.2) : t.inc i.1 ≠ i.2 := by
  cases h with
  | crash p =>
    show upd s.inc p (s.inc p + 1) i.1 ≠ i.2
    by_cases f : i.1 = p
    · rw [f] at hle hd ⊢; simp; omega
    · simp [f]; exact hd
  | _ => exact hd

/-- A free word can be taken by any process that waits, by its own two steps,
whatever is in the queue. -/
theorem free_word_can_be_taken {s : St Q} {p : Nat} (hp : s.pc p = .ready) (hw : s.w = none) :
    ∃ t u, Step s t ∧ Step t u ∧ u.pc p = .sec ∧ u.w = some (me s p) :=
  ⟨_, _, .casFree s p hp hw, .keep _ p (by simp), by simp, rfl⟩

end WLock2
