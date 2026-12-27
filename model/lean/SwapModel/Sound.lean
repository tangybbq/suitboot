/- SPDX-License-Identifier: Apache-2.0 -/

import SwapModel.Explore

/-!
# What the search shows

If the search finds no failure, then no state that can be reached fails. This
is shown once, for any system.
-/

namespace SwapModel

namespace System

variable {σ ι ε : Type}

/-- The states that can be reached with exactly so many losses. -/
inductive Reaches (sys : System σ ι ε) (start : σ) : Nat → σ → Prop where
  | start : Reaches sys start 0 start
  | step {losses state input cuts cut} :
    Reaches sys start losses state → input ∈ sys.inputs state →
    sys.step state input = .ok cuts → cut ∈ cuts →
    Reaches sys start (losses + cut.loss.toNat) cut.state

/-- Whether the search looks at states with so many losses. -/
def Within (limit : Option Nat) (losses : Nat) : Prop :=
  ∀ n, limit = some n → losses ≤ n

theorem Within.le {limit : Option Nat} {a b : Nat} (h : Within limit b)
    (hab : a ≤ b) : Within limit a :=
  fun n hn => Nat.le_trans hab (h n hn)

variable [BEq σ] [Hashable σ] [LawfulBEq σ] [LawfulHashable σ]

/-- A state is known, with no more than so many losses. -/
def Known (best : Std.HashMap σ Nat) (losses : Nat) (state : σ) : Prop :=
  ∃ n, best[state]? = some n ∧ n ≤ losses

/-- What one map knows, another does too. -/
def Extends (new old : Std.HashMap σ Nat) : Prop :=
  ∀ losses state, Known old losses state → Known new losses state

/-- This input does not fail, and all that it leaves behind is known. -/
def Covered (sys : System σ ι ε) (limit : Option Nat)
    (best : Std.HashMap σ Nat) (losses : Nat) (state : σ) (input : ι) :
    Prop :=
  ∃ cuts, sys.step state input = .ok cuts ∧ ∀ cut ∈ cuts,
    Within limit (losses + cut.loss.toNat) →
      Known best (losses + cut.loss.toNat) cut.state

omit [LawfulBEq σ] [LawfulHashable σ] in
theorem Covered.mono {sys : System σ ι ε} {limit new old losses state input}
    (h : Covered sys limit old losses state input) (hext : Extends new old) :
    Covered sys limit new losses state input := by
  obtain ⟨cuts, hcuts, h⟩ := h
  exact ⟨cuts, hcuts, fun cut hc hw => hext _ _ (h cut hc hw)⟩

/-- Every state that is known, apart from those in `except`, is waiting to be
looked at or is covered. -/
def Sound (sys : System σ ι ε) (limit : Option Nat) (losses : Nat)
    (s : Search σ) (except : σ → Prop) : Prop :=
  ∀ (state : σ) (n : Nat), s.best[state]? = some n →
    (state ∈ s.now ∧ n = losses) ∨ (state ∈ s.next ∧ n = losses + 1) ∨
    (except state ∧ n = losses) ∨
    ∀ input ∈ sys.inputs state, Covered sys limit s.best n state input

omit [LawfulBEq σ] [LawfulHashable σ] in
theorem Extends.refl (best : Std.HashMap σ Nat) : Extends best best :=
  fun _ _ h => h

omit [LawfulBEq σ] [LawfulHashable σ] in
theorem Extends.trans {a b c : Std.HashMap σ Nat} (h : Extends a b)
    (h' : Extends b c) : Extends a c :=
  fun _ _ hk => h _ _ (h' _ _ hk)

/-- Adding a better entry loses nothing. -/
theorem extends_insert {best : Std.HashMap σ Nat} {state : σ} {total : Nat}
    (h : ∀ n, best[state]? = some n → total ≤ n) :
    Extends (best.insert state total) best := by
  rintro losses other ⟨n, hn, hle⟩
  by_cases heq : state = other
  · subst heq
    exact ⟨total, by simp, Nat.le_trans (h n hn) hle⟩
  · exact ⟨n, by simp [Std.HashMap.getElem?_insert, heq, hn], hle⟩

/-- What `add` does: it changes nothing if the state is known already, or is
past the limit. Otherwise the state becomes known, and waits. -/
theorem add_cases (limit : Option Nat) (losses : Nat) (s : Search σ)
    (cut : Cut σ) :
    let total := losses + cut.loss.toNat
    let s' := s.add limit losses cut
    ((∀ x : σ, s'.best[x]? = s.best[x]?) ∧ s'.now = s.now ∧ s'.next = s.next ∧
      (Within limit total → Known s.best total cut.state)) ∨
    ((∀ n, s.best[cut.state]? = some n → total ≤ n) ∧
      (∀ x : σ, s'.best[x]? = (s.best.insert cut.state total)[x]?) ∧
      (∀ x ∈ s.now, x ∈ s'.now) ∧ (∀ x ∈ s.next, x ∈ s'.next) ∧
      ((cut.state ∈ s'.now ∧ total = losses) ∨
        (cut.state ∈ s'.next ∧ total = losses + 1))) := by
  obtain ⟨best, now, next⟩ := s
  obtain ⟨loss, state⟩ := cut
  have htotal : (if loss then losses + 1 else losses)
      = losses + loss.toNat := by cases loss <;> rfl
  simp only [Search.add, htotal]
  split
  · next h =>
    refine .inl ⟨fun _ => rfl, rfl, rfl, fun hw => ?_⟩
    cases limit with
    | none => simp at h
    | some n => have := hw n rfl; simp at h; omega
  · split
    · next h =>
      have h1 := congrArg Prod.fst h
      have h2 := congrArg Prod.snd h
      simp only [Std.HashMap.getThenInsertIfNew?_fst,
        Std.HashMap.getThenInsertIfNew?_snd] at h1 h2
      refine .inr ⟨by simp [h1], ?_⟩
      have hb : ∀ x : σ, (best.insertIfNew state (losses + loss.toNat))[x]?
          = (best.insert state (losses + loss.toNat))[x]? := by
        intro x
        have hm : state ∉ best := by
          rw [Std.HashMap.mem_iff_isSome_getElem?, h1]; simp
        simp only [Std.HashMap.getElem?_insertIfNew,
          Std.HashMap.getElem?_insert, hm, not_false_eq_true, and_true]
      subst h2
      cases loss <;> simp_all
    · next known best' h =>
      have h1 := congrArg Prod.fst h
      have h2 := congrArg Prod.snd h
      simp only [Std.HashMap.getThenInsertIfNew?_fst,
        Std.HashMap.getThenInsertIfNew?_snd] at h1 h2
      have hb : ∀ x : σ, (best.insertIfNew state (losses + loss.toNat))[x]?
          = best[x]? := by
        intro x
        have hm : state ∈ best := by
          rw [Std.HashMap.mem_iff_isSome_getElem?, h1]; rfl
        by_cases hx : state = x
        · subst hx; rw [Std.HashMap.getElem?_insertIfNew]; simp [hm]
        · simp [Std.HashMap.getElem?_insertIfNew, hx]
      subst h2
      split
      · next hlt =>
        refine .inr ⟨fun n hn => ?_, ?_⟩
        · simp only [h1, Option.some.injEq] at hn; omega
        · cases loss <;>
            simp_all [Std.HashMap.getElem?_insert]
      · next hlt =>
        exact .inl ⟨hb, rfl, rfl, fun _ => ⟨known, h1, by omega⟩⟩

theorem add_extends (limit : Option Nat) (losses : Nat) (s : Search σ)
    (cut : Cut σ) : Extends (s.add limit losses cut).best s.best := by
  rintro n x ⟨m, hm, hle⟩
  rcases add_cases limit losses s cut with ⟨h, _⟩ | ⟨h, h', _⟩
  · exact ⟨m, by rw [h, hm], hle⟩
  · obtain ⟨m', hm', hle'⟩ := extends_insert h n x ⟨m, hm, hle⟩
    exact ⟨m', by rw [h', hm'], hle'⟩

theorem add_known (limit : Option Nat) (losses : Nat) (s : Search σ)
    (cut : Cut σ) (hw : Within limit (losses + cut.loss.toNat)) :
    Known (s.add limit losses cut).best (losses + cut.loss.toNat)
      cut.state := by
  rcases add_cases limit losses s cut with ⟨h, _, _, hk⟩ | ⟨_, h, _⟩
  · obtain ⟨n, hn, hle⟩ := hk hw
    exact ⟨n, by rw [h, hn], hle⟩
  · exact ⟨_, by rw [h]; simp, Nat.le_refl _⟩

theorem add_sound {sys : System σ ι ε} {limit losses except} {s : Search σ}
    (cut : Cut σ) (h : Sound sys limit losses s except) :
    Sound sys limit losses (s.add limit losses cut) except := by
  intro x n hx
  have hext := add_extends limit losses s cut
  have keep : ∀ m, s.best[x]? = some m → m = n →
      (∀ x ∈ s.now, x ∈ (s.add limit losses cut).now) →
      (∀ x ∈ s.next, x ∈ (s.add limit losses cut).next) →
      (x ∈ (s.add limit losses cut).now ∧ n = losses) ∨
      (x ∈ (s.add limit losses cut).next ∧ n = losses + 1) ∨
      (except x ∧ n = losses) ∨
      ∀ input ∈ sys.inputs x,
        Covered sys limit (s.add limit losses cut).best n x input := by
    rintro m hm rfl hnow hnext
    rcases h x m hm with ⟨h, e⟩ | ⟨h, e⟩ | h | h
    · exact .inl ⟨hnow x h, e⟩
    · exact .inr (.inl ⟨hnext x h, e⟩)
    · exact .inr (.inr (.inl h))
    · exact .inr (.inr (.inr fun i hi => (h i hi).mono hext))
  rcases add_cases limit losses s cut with
    ⟨hb, hnow, hnext, _⟩ | ⟨_, hb, hnow, hnext, hwait⟩
  · rw [hb] at hx
    exact keep n hx rfl (by simp [hnow]) (by simp [hnext])
  · rw [hb, Std.HashMap.getElem?_insert] at hx
    split at hx
    · next heq =>
      have heq := eq_of_beq heq
      subst heq
      simp only [Option.some.injEq] at hx
      rcases hwait with ⟨h, e⟩ | ⟨h, e⟩
      · exact .inl ⟨h, by omega⟩
      · exact .inr (.inl ⟨h, by omega⟩)
    · exact keep n hx rfl hnow hnext

theorem foldl_add {sys : System σ ι ε} {limit losses except}
    (cuts : List (Cut σ)) {s : Search σ}
    (h : Sound sys limit losses s except) :
    let s' := cuts.foldl (Search.add limit losses) s
    Sound sys limit losses s' except ∧ Extends s'.best s.best ∧
    ∀ cut ∈ cuts, Within limit (losses + cut.loss.toNat) →
      Known s'.best (losses + cut.loss.toNat) cut.state := by
  induction cuts generalizing s with
  | nil => exact ⟨h, .refl _, by simp⟩
  | cons cut rest ih =>
    obtain ⟨h1, h2, h3⟩ := ih (add_sound cut h)
    refine ⟨h1, h2.trans (add_extends limit losses s cut), fun c hc hw => ?_⟩
    rcases List.mem_cons.mp hc with rfl | hc
    · exact h2 _ _ (add_known limit losses s c hw)
    · exact h3 c hc hw

theorem expand_sound {sys : System σ ι ε} {limit losses state except}
    (inputs : List ι) {s s' : Search σ}
    (h : Sound sys limit losses s except)
    (he : sys.expand limit losses state inputs s = .ok s') :
    Sound sys limit losses s' except ∧ Extends s'.best s.best ∧
    ∀ input ∈ inputs, Covered sys limit s'.best losses state input := by
  induction inputs generalizing s with
  | nil =>
    simp only [expand, Except.ok.injEq] at he
    subst he
    exact ⟨h, .refl _, by simp⟩
  | cons input rest ih =>
    simp only [expand] at he
    split at he
    · contradiction
    · next cuts hcuts =>
      rw [← Array.foldl_toList] at he
      obtain ⟨h1, h2, h3⟩ := foldl_add cuts.toList h
      obtain ⟨h4, h5, h6⟩ := ih h1 he
      refine ⟨h4, h5.trans h2, fun i hi => ?_⟩
      rcases List.mem_cons.mp hi with rfl | hi
      · exact ⟨cuts, hcuts, fun cut hc hw =>
          h5 _ _ (h3 cut (by simpa using hc) hw)⟩
      · exact h6 i hi

/-- Every state that is known is covered. -/
def Closed (sys : System σ ι ε) (limit : Option Nat)
    (best : Std.HashMap σ Nat) : Prop :=
  ∀ (state : σ) (n : Nat), best[state]? = some n →
    ∀ input ∈ sys.inputs state, Covered sys limit best n state input

theorem search_sound {sys : System σ ι ε} {limit fuel losses n}
    {s : Search σ} (h : Sound sys limit losses s fun _ => False)
    (hs : sys.search limit fuel losses s = .holds n) :
    ∃ best, Closed sys limit best ∧ Extends best s.best := by
  induction fuel generalizing losses s with
  | zero => simp [search] at hs
  | succ fuel ih =>
    obtain ⟨best, now, next⟩ := s
    cases now with
    | nil =>
      simp only [search] at hs
      split at hs
      · next hempty =>
        refine ⟨best, fun x m hx => ?_, .refl _⟩
        have : next = #[] := by simpa using hempty
        subst this
        simpa using h x m hx
      · have h1 : Sound sys limit (losses + 1)
            ⟨best, next.toList.filter fun state =>
              best.getD state 0 == losses + 1, #[]⟩ fun _ => False := by
          intro x m hx
          rcases h x m hx with ⟨h, _⟩ | ⟨h, e⟩ | ⟨h, _⟩ | h
          · simp at h
          · refine .inl ⟨?_, e⟩
            have hx : best[x]? = some m := hx
            simp only [List.mem_filter, Std.HashMap.getD_eq_getD_getElem?,
              hx]
            exact ⟨by simpa using h, by simp [e]⟩
          · exact h.elim
          · exact .inr (.inr (.inr h))
        have := ih h1 hs
        exact this
    | cons state now =>
      simp only [search] at hs
      split at hs
      · contradiction
      · next s' he =>
        have h0 : Sound sys limit losses ⟨best, now, next⟩ (· = state) := by
          intro x m hx
          rcases h x m hx with ⟨h, e⟩ | h | ⟨h, _⟩ | h
          · rcases List.mem_cons.mp h with rfl | h
            · exact .inr (.inr (.inl ⟨rfl, e⟩))
            · exact .inl ⟨h, e⟩
          · exact .inr (.inl h)
          · exact h.elim
          · exact .inr (.inr (.inr h))
        obtain ⟨h1, h2, h3⟩ := expand_sound _ h0 he
        have h4 : Sound sys limit losses s' fun _ => False := by
          intro x m hx
          rcases h1 x m hx with h | h | ⟨rfl, rfl⟩ | h
          · exact .inl h
          · exact .inr (.inl h)
          · exact .inr (.inr (.inr h3))
          · exact .inr (.inr (.inr h))
        obtain ⟨best', hc, he'⟩ := ih h4 hs
        exact ⟨best', hc, he'.trans h2⟩

/-- If the search finds no failure, then no step from any state that can be
reached within the limit fails. -/
theorem explore_holds {sys : System σ ι ε} {start : σ} {limit : Option Nat}
    {n : Nat} (h : sys.explore start limit = .holds n)
    {losses : Nat} {state : σ} (hr : sys.Reaches start losses state)
    (hw : Within limit losses) {input : ι} (hi : input ∈ sys.inputs state) :
    ∃ cuts, sys.step state input = .ok cuts := by
  have h0 : Sound sys limit 0
      ⟨({(start, 0)} : Std.HashMap σ Nat), [start], #[]⟩
      fun _ => False := by
    intro x m hx
    simp only [Std.HashMap.singleton_eq_insert,
      Std.HashMap.getElem?_insert] at hx
    split at hx
    · next heq => simp_all
    · simp at hx
  obtain ⟨best, hclosed, hext⟩ := search_sound h0 h
  have hknown : ∀ {losses state}, sys.Reaches start losses state →
      Within limit losses → Known best losses state := by
    intro losses state hr
    induction hr with
    | start => exact fun _ => hext _ _ ⟨0, by simp, Nat.le_refl _⟩
    | step _ hi hs hc ih =>
      intro hw
      obtain ⟨m, hm, hle⟩ := ih (hw.le (Nat.le_add_right ..))
      obtain ⟨cuts, hcuts, hall⟩ := hclosed _ m hm _ hi
      rw [hs] at hcuts
      cases hcuts
      obtain ⟨m', hm', hle'⟩ := hall _ hc (hw.le (by omega))
      exact ⟨m', hm', by omega⟩
  obtain ⟨m, hm, _⟩ := hknown hr hw
  obtain ⟨cuts, hcuts, _⟩ := hclosed _ m hm _ hi
  exact ⟨cuts, hcuts⟩

end System

end SwapModel
