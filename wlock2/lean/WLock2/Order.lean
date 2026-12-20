/-!
# WLOCK2: the order among the waiters that ask

`Queue::release` reserves the free lock for the first slot, from the cursor
on, whose waiter asks; when that waiter takes the lock, the cursor moves just
past its slot (`Queue::taken`). Here is that rule alone: `K` slots, the
cursor, and who asks. Waiters may ask at any time.

`bounded_bypass`: from any state in which slot `x` asks, at most `K - 1` other
slots are served before `x`, and the count is bounded by the distance from the
cursor to `x`. `bound_is_reached` shows that `K - 1` cannot be improved.

What this rests on, and does not prove: that the waiter the lock is reserved
for takes it before its time is up, and that every release finds the askers
(`asked` is looked at by every owner, `owner-blind` in the model checker). The
checker covers those steps for up to three processes.
-/

namespace WLock2.Order

structure S where
  cur : Nat
  ask : Nat → Bool

/-- How many slots `next(asked, cursor)` passes before it looks at slot `x`. -/
def dist (K c x : Nat) : Nat := if c ≤ x then x - c else x + K - c

def after (K i : Nat) : Nat := if i + 1 = K then 0 else i + 1

/-- `Run K x n s t`: a run from `s` to `t` in which slots ask and are served,
`n` are served, and none of them is `x`. -/
inductive Run (K x : Nat) : Nat → S → S → Prop where
  | refl (s : S) : Run K x 0 s s
  | ask {n : Nat} {s t : S} (j : Nat) : Run K x n s t →
      Run K x n s { t with ask := fun i => if i = j then true else t.ask i }
  | serve {n : Nat} {s t : S} (i : Nat) : Run K x n s t →
      i < K → t.ask i = true →
      -- `next`: the first asker from the cursor on
      (∀ j, j < K → t.ask j = true → dist K t.cur i ≤ dist K t.cur j) →
      i ≠ x →
      Run K x (n + 1) s { cur := after K i, ask := fun j => if j = i then false else t.ask j }

theorem dist_lt {K c x : Nat} (hc : c < K) (hx : x < K) : dist K c x < K := by
  unfold dist; split <;> omega

/-- Serving another slot first brings the cursor strictly closer to `x`. -/
theorem served_or_closer {K c i x : Nat} (hc : c < K) (hi : i < K) (hx : x < K) (hne : i ≠ x)
    (h : dist K c i ≤ dist K c x) : dist K (after K i) x + 1 ≤ dist K c x := by
  unfold dist after at *
  split at h <;> split at h <;> split <;> split <;> (try split) <;> omega

theorem run_bound {K x n : Nat} {s t : S} (hx : x < K) (hc : s.cur < K) (ha : s.ask x = true)
    (h : Run K x n s t) : t.cur < K ∧ t.ask x = true ∧ n + dist K t.cur x ≤ dist K s.cur x := by
  induction h with
  | refl => exact ⟨hc, ha, by omega⟩
  | ask j _ ih =>
    obtain ⟨a, b, c⟩ := ih hc ha
    refine ⟨a, ?_, c⟩
    show (if x = j then true else _) = true
    split
    · rfl
    · exact b
  | serve i _ hi hai hfirst hne ih =>
    obtain ⟨a, b, c⟩ := ih hc ha
    have closer := served_or_closer a hi hx hne (hfirst x hx b)
    refine ⟨?_, ?_, ?_⟩
    · show after K i < K
      unfold after; split <;> omega
    · show (if x = i then false else _) = true
      split
      · rename_i e; exact absurd e.symm hne
      · exact b
    · show _ + dist K (after K i) x ≤ _
      omega

/-- **Bounded bypass.** Once slot `x` asks, at most `K - 1` others are served
before it, however many ask and however often. -/
theorem bounded_bypass {K x n : Nat} {s t : S} (hx : x < K) (hc : s.cur < K) (ha : s.ask x = true)
    (h : Run K x n s t) : n ≤ K - 1 := by
  have := (run_bound hx hc ha h).2.2
  have := dist_lt hc hx
  omega

/-- With every slot asking and the cursor just past `x = K - 1`, all `K - 1`
others go first: the bound is exact. -/
theorem bound_is_reached (K : Nat) (hK : 0 < K) :
    ∃ s t : S, s.cur < K ∧ s.ask (K - 1) = true ∧ Run K (K - 1) (K - 1) s t := by
  suffices h : ∀ n, n ≤ K - 1 →
      Run K (K - 1) n ⟨0, fun _ => true⟩ ⟨n, fun j => decide (n ≤ j)⟩ from
    ⟨_, _, hK, rfl, h (K - 1) (Nat.le_refl _)⟩
  intro n
  induction n with
  | zero => intro _; simpa using Run.refl (K := K) (x := K - 1) ⟨0, fun _ => true⟩
  | succ n ih =>
    intro hn
    have r := Run.serve n (ih (by omega)) (by omega) (by simp)
      (by intro j hj ha; simp at ha; simp [dist, ha])
      (by omega)
    have e1 : after K n = n + 1 := by unfold after; split <;> omega
    have e2 : (fun j => if j = n then false else decide (n ≤ j)) = fun j => decide (n + 1 ≤ j) := by
      funext j
      by_cases h : j = n
      · subst h; simp
      · simp [h]; omega
    rw [e1] at r
    simp only [e2] at r
    exact r

end WLock2.Order
