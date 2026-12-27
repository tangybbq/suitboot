/- SPDX-License-Identifier: Apache-2.0 -/

import Std.Data.HashMap

/-!
# The search

This knows nothing about flash. It explores every state that a system can
reach, ordered by the number of losses, so it finds the fewest that can
cause a failure, or shows that no number of them can.
-/

namespace SwapModel

/-- A state that a reset, or the loss of power, could leave behind. Only a
loss that interrupts an operation counts as one. -/
structure Cut (σ : Type) where
  loss : Bool
  state : σ

/-- What can happen from each state. One step is one boot, and an input is
whatever the boot does not control. -/
structure System (σ ι ε : Type) where
  inputs : σ → List ι
  step : σ → ι → Except ε (Array (Cut σ))

inductive Verdict (ε : Type) where
  /-- Nothing fails, with any number of losses up to the limit. -/
  | holds (states : Nat)
  /-- The fewest losses that fail. The number of states depends on the order
  of the search. -/
  | fails (losses : Nat) (reason : ε) (states : Nat)
  /-- The search was given up, so this says nothing. -/
  | unfinished (states : Nat)

namespace System

variable {σ ι ε : Type} [BEq σ] [Hashable σ]

/-- What is known so far, while looking at states that take `losses`. -/
structure Search (σ : Type) [BEq σ] [Hashable σ] where
  /-- The fewest losses found for each state. -/
  best : Std.HashMap σ Nat
  /-- States still to look at, with the same losses. -/
  now : List σ
  /-- And with one more. -/
  next : Array σ

def Search.add (limit : Option Nat) (losses : Nat) (s : Search σ)
    (cut : Cut σ) : Search σ :=
  let total := if cut.loss then losses + 1 else losses
  if limit.any (total > ·) then s
  else
    let ⟨best, now, next⟩ := s
    let push best : Search σ :=
      if cut.loss then ⟨best, now, next.push cut.state⟩
      else ⟨best, cut.state :: now, next⟩
    match best.getThenInsertIfNew? cut.state total with
    | (none, best) => push best
    | (some known, best) =>
      if total < known then push (best.insert cut.state total)
      else ⟨best, now, next⟩

/-- Look at everything that can happen from one state. A failure comes with
the number of states so far, as keeping the map for that would mean copying
it. -/
def expand (sys : System σ ι ε) (limit : Option Nat) (losses : Nat)
    (state : σ) : List ι → Search σ → Except (ε × Nat) (Search σ)
  | [], s => .ok s
  | input :: inputs, s =>
    match sys.step state input with
    | .error reason => .error (reason, s.best.size)
    | .ok cuts =>
      expand sys limit losses state inputs
        (cuts.foldl (Search.add limit losses) s)

/-- The fuel is only there to show that this ends. -/
def search (sys : System σ ι ε) (limit : Option Nat) :
    (fuel losses : Nat) → Search σ → Verdict ε
  | 0, _, s => .unfinished s.best.size
  | fuel + 1, losses, ⟨best, [], next⟩ =>
    if next.isEmpty then .holds best.size
    else
      -- Some may since have been reached with fewer losses.
      let now := next.toList.filter fun state =>
        best.getD state 0 == losses + 1
      search sys limit fuel (losses + 1) ⟨best, now, #[]⟩
  | fuel + 1, losses, ⟨best, state :: now, next⟩ =>
    match sys.expand limit losses state (sys.inputs state) ⟨best, now, next⟩
      with
    | .error (reason, states) => .fails losses reason states
    | .ok s => search sys limit fuel losses s

/-- Find the fewest losses, up to `limit`, that can cause a failure. -/
def explore (sys : System σ ι ε) (start : σ) (limit : Option Nat := none) :
    Verdict ε :=
  sys.search limit (2 ^ 62) 0 ⟨{(start, 0)}, [start], #[]⟩

end System

end SwapModel
