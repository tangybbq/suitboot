/- SPDX-License-Identifier: Apache-2.0 -/

import SwapModel.Flash

/-!
# The swap

The swap of one pair of slots. The bootloader knows what a page of either
image looks like in each slot. In the upgrade slot that depends on the image
and the page as well, if it is encrypted.
-/

namespace SwapModel

/-- The images to exchange, for any number of pages. -/
structure Images where
  pages : Nat
  old : Nat → Content
  new : Nat → Content

inductive Direction where
  | install
  | revert
  deriving DecidableEq, Repr

/-- One page to copy, and what is in both places before and after. -/
structure Op where
  source : Loc
  needed : Value
  dest : Loc
  before : Value
  after : Value

structure Swap where
  cfg : Config
  pair : Nat
  images : Images

namespace Swap

variable (s : Swap)

/-- How a page of an image reads in the upgrade slot. -/
def inU (image : Image) (page : Nat) : Value :=
  if s.cfg.encrypted then .sealed image page
  else match image with
    | .old => (s.images.old page).value
    | .new => (s.images.new page).value

def oldAt (i : Nat) : Loc × Value := (.P s.pair i, (s.images.old i).value)
def newAt (i : Nat) : Loc × Value := (.P s.pair i, (s.images.new i).value)

def pageNumbers : List Nat := List.range s.images.pages

/-- The primary slot with each image, and the new one as it is delivered. -/
def oldImage : List (Loc × Value) := s.pageNumbers.map s.oldAt
def newImage : List (Loc × Value) := s.pageNumbers.map s.newAt
def download : List (Loc × Value) :=
  s.pageNumbers.map fun i => (.U s.pair i, s.inU .new i)

/-- An operation is left out if it would not change its destination. An
application could not tell if the slots are encrypted. -/
def changes (op : Op) : Bool :=
  op.before ≠ op.after || !s.cfg.follows .leaveOut

/-! The new image is in `U[0..k-1]`. `old[k-1]` was copied to `U[k]` before
this, and neither direction writes `U[0]` or `U[k]`. -/

def installPage (i : Nat) : List Op :=
  (if i + 1 < s.images.pages then
    [{ source := .P s.pair i, needed := (s.images.old i).value
       dest := .U s.pair (i + 1)
       before := s.inU .new (i + 1), after := s.inU .old i }]
  else [])
  ++ [{ source := .U s.pair i, needed := s.inU .new i
        dest := .P s.pair i
        before := (s.images.old i).value, after := (s.images.new i).value }]

def revertPage (i : Nat) : List Op :=
  (if 0 < i then
    [{ source := .P s.pair i, needed := (s.images.new i).value
       dest := .U s.pair i
       before := s.inU .old (i - 1), after := s.inU .new i }]
  else [])
  ++ [{ source := .U s.pair (i + 1), needed := s.inU .old i
        dest := .P s.pair i
        before := (s.images.new i).value, after := (s.images.old i).value }]

def ops : Direction → List Op
  | .install => (s.pageNumbers.reverse.flatMap s.installPage).filter s.changes
  | .revert => (s.pageNumbers.flatMap s.revertPage).filter s.changes

/-- The swap never writes the first page of the upgrade slot, or the one
after the image, so both always hold what they did at the start. -/
theorem ops_dest {d : Direction} {op : Op} (h : op ∈ s.ops d) :
    (∃ i < s.images.pages, op.dest = .P s.pair i) ∨
    (∃ i, 0 < i ∧ i < s.images.pages ∧ op.dest = .U s.pair i) := by
  cases d <;>
    simp only [ops, pageNumbers, List.mem_filter, List.mem_flatMap,
      List.mem_reverse, List.mem_range] at h <;>
    obtain ⟨⟨i, hi, h⟩, _⟩ := h
  · simp only [installPage, List.mem_append, List.mem_singleton] at h
    rcases h with h | h
    · split at h
      · next hk =>
        simp only [List.mem_singleton] at h
        exact .inr ⟨i + 1, by omega, hk, by rw [h]⟩
      · simp at h
    · exact .inl ⟨i, hi, by rw [h]⟩
  · simp only [revertPage, List.mem_append, List.mem_singleton] at h
    rcases h with h | h
    · split at h
      · next hk =>
        simp only [List.mem_singleton] at h
        exact .inr ⟨i, hk, hi, by rw [h]⟩
      · simp at h
    · exact .inl ⟨i, hi, by rw [h]⟩

/-- What is in both slots at the start of an install or a revert. -/
def contents : Direction → List (Loc × Value)
  | .install =>
    s.oldImage ++ s.download
      ++ [(.U s.pair s.images.pages, s.inU .old (s.images.pages - 1))]
  | .revert =>
    s.newImage ++ [(.U s.pair 0, s.inU .new 0)]
      ++ s.pageNumbers.map fun i => (.U s.pair (i + 1), s.inU .old i)

end Swap

/-- A swap, with what it needs on every boot worked out once. -/
structure Plan where
  swap : Swap
  oldImage := swap.oldImage
  newImage := swap.newImage
  download := swap.download
  install := swap.ops .install
  revert := swap.ops .revert

namespace Plan

def ops (p : Plan) : Direction → List Op
  | .install => p.install
  | .revert => p.revert

/-- Whether an install has not visibly changed anything yet. -/
def isUntouched (p : Plan) : BootM Bool :=
  match p.install with
  | [] => return true
  | op :: _ => sees op.dest op.before

/-- Skip the operations that look done. Returns the last of them, and the
rest. -/
def skipDone (last : Option Op) : List Op → BootM (Option Op × List Op)
  | [] => return (last, [])
  | op :: rest => do
    if ← sees op.dest op.after then skipDone (some op) rest
    else return (last, op :: rest)

/-- Whether the last operation that looks done may have been interrupted. -/
def mustRedo (cfg : Config) (last : Op) (rest : List Op) : BootM Bool := do
  if !cfg.follows .redo then return false
  if !cfg.follows .nextDestination then return ← sees last.source last.needed
  match rest with
  | [] => return true
  | next :: _ => sees next.dest next.before

def copyAll : List Op → BootM Unit
  | [] => return
  | op :: rest => do
    unless ← sees op.source op.needed do throw (.sourceLost op.source)
    replace op.dest op.after
    copyAll rest

/-- Start, or resume, from what the hashes show. -/
def run (p : Plan) (d : Direction) : BootM Unit := do
  let (last, rest) ← skipDone none (p.ops d)
  match last with
  | none => copyAll rest
  | some last =>
    if ← mustRedo p.swap.cfg last rest then copyAll (last :: rest)
    else copyAll rest

end Plan

/-- A state with these contents, and everything else blank. -/
def Setup.fill (setup : Setup) (pairs : Nat) (contents : List (Loc × Cell)) :
    State where
  cells := contents.foldl
    (fun cells (loc, c) => cells.setIfInBounds (setup.index loc) c)
    (Array.replicate (setup.size pairs) (firm .blank))

/-! ## The swap alone

The table and the direction are taken as given. -/

def Plan.bootSwap (p : Plan) (d : Direction) : BootM Unit := do
  p.run d
  for op in p.ops d do
    if (← cellAt op.dest) ≠ firm op.after then
      throw (.leftSuspect op.dest)
  mayReset

/-- Run part of a boot, and return what it could have left behind. -/
def Boot.run (setup : Setup) (part : BootM Unit) (b : Boot) :
    Except Failure Boot :=
  match (part setup).run b with
  | .ok _ b => .ok b
  | .error reason _ => .error reason

def swapSystem (cfg : Config) (images : Images) (d : Direction) :
    System State Reading Failure :=
  let setup : Setup := { cfg, pages := images.pages }
  let plan : Plan := { swap := { cfg, pair := 0, images } }
  { inputs := State.readings
    step := fun state reading =>
      ((Boot.start cfg state reading).run setup (plan.bootSwap d)).map
        (·.cuts) }

def checkSwap (cfg : Config) (images : Images) (d : Direction) :
    Verdict Failure :=
  let swap : Swap := { cfg, pair := 0, images }
  let setup : Setup := { cfg, pages := images.pages }
  (swapSystem cfg images d).explore <|
    setup.fill 1 ((swap.contents d).map fun (loc, v) => (loc, firm v))

end SwapModel
