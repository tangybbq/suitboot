/- SPDX-License-Identifier: Apache-2.0 -/

import SwapModel.Flash

/-!
# The swap

The swap of one pair of slots. The bootloader knows what a page of either
image looks like in each slot. In the upgrade slot that depends on the image
and the page as well, if it is encrypted.
-/

namespace SwapModel

/-- The images to exchange, for any number of pages in each. -/
structure Images where
  olds : Nat
  news : Nat
  old : Nat → Content
  new : Nat → Content

namespace Images

/-- The number of pages in the larger one. -/
def pages (i : Images) : Nat := max i.olds i.news

/-- Count both images as having every page, in full. -/
def stretched (i : Images) : Images :=
  let stretch (count : Nat) (image : Nat → Content) (page : Nat) : Content :=
    if page < count then
      { image page with rest := (image page).rest.getD .unknown }
    else { first := .unknown, rest := some .unknown }
  { olds := i.pages, news := i.pages
    old := stretch i.olds i.old, new := stretch i.news i.new }

end Images

inductive Direction where
  | install
  | revert
  deriving DecidableEq, Repr

/-- One page to copy. Only as much of either page is read as the image has
there. -/
structure Copy where
  source : Loc
  /-- What is in the source. -/
  contents : Content
  dest : Loc
  /-- What the destination held, or none if that is unknown. -/
  before : Option Content
  after : Content

structure Swap where
  cfg : Config
  pair : Nat
  images : Images

def Swap.new (cfg : Config) (pair : Nat) (images : Images) : Swap where
  cfg := cfg
  pair := pair
  images := if cfg.follows .lengths then images else images.stretched

namespace Swap

variable (s : Swap)

/-- How a page of an image reads in the upgrade slot. -/
def inU (image : Image) (page : Nat) : Content :=
  let contents := match image with
    | .old => s.images.old page
    | .new => s.images.new page
  if s.cfg.encrypted then
    { first := .sealed image page, rest := contents.rest.map fun _ => .full }
  else contents

/-- The primary slot with each image, and the new one as it is delivered. -/
def oldImage : List (Loc × Content) :=
  (List.range s.images.olds).map fun i => (.P s.pair i, s.images.old i)
def newImage : List (Loc × Content) :=
  (List.range s.images.news).map fun i => (.P s.pair i, s.images.new i)
def download : List (Loc × Content) :=
  (List.range s.images.news).map fun i => (.U s.pair i, s.inU .new i)
/-- The old image, where an install puts it. -/
def saved : List (Loc × Content) :=
  (List.range s.images.olds).map fun i => (.U s.pair (i + 1), s.inU .old i)

/-! The new image starts at `U[0]`, and the old one is moved to `U[1]`. -/

/-- Move a page of the old image out of the way. -/
def saveOld (i : Nat) (before : Option Content) : Copy where
  source := .P s.pair i
  contents := s.images.old i
  dest := .U s.pair (i + 1)
  before := before
  after := s.inU .old i

/-- Put a page of the new image in its place. -/
def placeNew (i : Nat) (before : Option Content) : Copy where
  source := .U s.pair i
  contents := s.inU .new i
  dest := .P s.pair i
  before := before
  after := s.images.new i

/-- The copies that do not overwrite any of either image, which are made in
advance. They are past the end of the new image in the upgrade slot, or of the
old one in the primary slot. -/
def pastEnds : List Copy :=
  (List.range' (s.images.news - 1) (s.images.olds - (s.images.news - 1))).map
    (s.saveOld · none)
  ++ (List.range' s.images.olds (s.images.news - s.images.olds)).map
    (s.placeNew · none)

/-- The rest overwrite one image with the other. -/
def installPage (i : Nat) : List Copy :=
  (if i + 1 < s.images.news then [s.saveOld i (some (s.inU .new (i + 1)))]
   else [])
  ++ [s.placeNew i (some (s.images.old i))]

def revertPage (i : Nat) : List Copy :=
  (if 0 < i ∧ i ≤ s.images.olds then
    [{ source := .P s.pair i, contents := s.images.new i, dest := .U s.pair i
       before := some (s.inU .old (i - 1)), after := s.inU .new i }]
  else [])
  ++ if i < s.images.olds then
    [{ source := .U s.pair (i + 1), contents := s.inU .old i
       dest := .P s.pair i
       before := some (s.images.new i), after := s.images.old i }]
  else []

/-- A copy is left out if its destination has the same already, and is as long.
An application could not tell if the slots are encrypted. -/
def changes (copy : Copy) : Bool :=
  match copy.before with
  | none => true
  | some before =>
    if !s.cfg.follows .leaveOut then true
    else if !s.cfg.follows .sameLength then
      s.cfg.filled before ≠ s.cfg.filled copy.after
    else before ≠ copy.after

def overwrites : Direction → List Copy
  | .install =>
    ((List.range (min s.images.olds s.images.news)).reverse.flatMap
      s.installPage).filter s.changes
  | .revert =>
    ((List.range s.images.news).flatMap s.revertPage).filter s.changes

def advance : List Copy :=
  (if s.cfg.follows .advance then s.pastEnds else [])
  ++ if !s.cfg.follows .longer && s.images.olds < s.images.news then
    [s.saveOld (s.images.olds - 1) none]
  else []

/-- The new image may have written past its own end, over what the swap left of
a longer old one. A revert copies that again, every time. What was there is
unknown, so it shows nothing about the swap. -/
def repairs : List Copy :=
  (List.range' s.images.news (s.images.olds - s.images.news)).map fun i =>
    { source := .U s.pair (i + 1), contents := s.inU .old i
      dest := .P s.pair i, before := none, after := s.images.old i }

def copies : Direction → List Copy
  | .install =>
    (if s.cfg.follows .advance then [] else s.pastEnds.reverse)
      ++ s.overwrites .install
  | .revert => s.overwrites .revert
      ++ if s.cfg.follows .repairLast then [] else s.repairs

/-- A swap only overwrites pages that both images have, each in its own place.
So what was there before is always known. It never writes the first page of the
upgrade slot, or one after the new image, and neither does a revert. -/
theorem overwrites_dest {d : Direction} {copy : Copy}
    (h : copy ∈ s.overwrites d) :
    (∃ i, i < s.images.olds ∧ i < s.images.news ∧
      copy.dest = .P s.pair i) ∨
    (∃ i, 0 < i ∧ i < s.images.news ∧ i ≤ s.images.olds ∧
      copy.dest = .U s.pair i) := by
  cases d <;>
    simp only [overwrites, List.mem_filter, List.mem_flatMap,
      List.mem_reverse, List.mem_range] at h <;>
    obtain ⟨⟨i, hi, h⟩, _⟩ := h
  · simp only [installPage, List.mem_append, List.mem_singleton] at h
    rcases h with h | h
    · split at h
      · next hk =>
        simp only [List.mem_singleton] at h
        exact .inr ⟨i + 1, by omega, hk, by omega, by rw [h]; rfl⟩
      · simp at h
    · exact .inl ⟨i, by omega, by omega, by rw [h]; rfl⟩
  · simp only [revertPage, List.mem_append] at h
    rcases h with h | h
    · split at h
      · next hk =>
        simp only [List.mem_singleton] at h
        exact .inr ⟨i, hk.1, hi, hk.2, by rw [h]⟩
      · simp at h
    · split at h
      · next hk =>
        simp only [List.mem_singleton] at h
        exact .inl ⟨i, hk, hi, by rw [h]⟩
      · simp at h

/-- The copies that are made in advance only write past the end of the image
that is in that slot, so they can be made again until the swap starts. -/
theorem pastEnds_dest {copy : Copy} (h : copy ∈ s.pastEnds)
    (hnews : 0 < s.images.news) :
    (∃ i, s.images.olds ≤ i ∧ i < s.images.news ∧
      copy.dest = .P s.pair i) ∨
    (∃ i, s.images.news ≤ i ∧ i ≤ s.images.olds ∧
      copy.dest = .U s.pair i) := by
  simp only [pastEnds, List.mem_append, List.mem_map, List.mem_range'_1] at h
  rcases h with ⟨i, hi, h⟩ | ⟨i, hi, h⟩
  · exact .inr ⟨i + 1, by omega, by omega, by rw [← h]; rfl⟩
  · exact .inl ⟨i, by omega, by omega, by rw [← h]; rfl⟩

/-- A repair only writes past the end of the new image, where the old one has a
page. -/
theorem repairs_dest {copy : Copy} (h : copy ∈ s.repairs) :
    ∃ i, s.images.news ≤ i ∧ i < s.images.olds ∧
      copy.dest = .P s.pair i := by
  simp only [repairs, List.mem_map, List.mem_range'_1] at h
  obtain ⟨i, hi, h⟩ := h
  exact ⟨i, by omega, by omega, by rw [← h]⟩

/-- A revert never writes over what a repair copies from, so a repair can always
be made again. -/
theorem repairs_source {repair copy : Copy} (hr : repair ∈ s.repairs)
    (hc : copy ∈ s.overwrites .revert ∨ copy ∈ s.repairs) :
    copy.dest ≠ repair.source := by
  simp only [repairs, List.mem_map, List.mem_range'_1] at hr
  obtain ⟨i, hi, hr⟩ := hr
  rw [← hr]
  rcases hc with hc | hc
  · rcases s.overwrites_dest hc with ⟨j, _, _, h⟩ | ⟨j, _, _, _, h⟩ <;>
      rw [h] <;> simp <;> omega
  · obtain ⟨j, _, _, h⟩ := s.repairs_dest hc
    rw [h]
    simp

/-- It does not write over what the swap copies from either. -/
theorem repairs_apart {repair copy : Copy} (hr : repair ∈ s.repairs)
    (hc : copy ∈ s.overwrites .revert) : repair.dest ≠ copy.source := by
  obtain ⟨j, hj, _, h⟩ := s.repairs_dest hr
  rw [h]
  simp only [overwrites, List.mem_filter, List.mem_flatMap,
    List.mem_range] at hc
  obtain ⟨⟨i, hi, hc⟩, _⟩ := hc
  simp only [revertPage, List.mem_append] at hc
  rcases hc with hc | hc <;> split at hc <;>
    simp only [List.mem_singleton, List.not_mem_nil] at hc <;>
    rw [hc] <;> simp <;> omega

/-- Both slots before an upgrade. What is past the end of an image is
unknown. -/
def delivered : List (Loc × Cell) :=
  let past : Content := { first := .unknown, rest := some .unknown }
  let primary := (List.range s.images.pages).map fun i =>
    (Loc.P s.pair i, if i < s.images.olds then s.images.old i else past)
  let upgrade := (List.range (s.images.pages + 1)).map fun i =>
    (Loc.U s.pair i, if i < s.images.news then s.inU .new i else past)
  (primary ++ upgrade).map fun (loc, c) =>
    let v := Value.page c.first (c.rest.getD .unknown)
    -- As it would be after the copy, if that can be.
    let chance := (s.advance ++ s.copies .install).find? fun copy =>
      copy.dest = loc && (c.first = .unknown || c.first = copy.after.first)
    let isPast := v = .unknown || c.rest.getD .unknown = .unknown
    let v := match chance with
      | some copy => if s.cfg.lucky && isPast then s.cfg.filled copy.after
        else v
      | none => v
    (loc, { firm v with
      suspect := c.first = .unknown || c.rest = some .unknown })

/-- The second half of the new image's last page, if it does not use that. The
new image may have written there. -/
def overrunLast : List (Loc × Cell) :=
  let last := s.images.news - 1
  let c := s.images.new last
  if c.rest.isNone then [(.P s.pair last, firm (.page c.first .unknown))]
  else []

/-- The end of a longer old image, which the new one may write over. This does
not use `repairs`, as a page that is missing there would then never be
damaged. -/
def exposed : List (Loc × Content) :=
  s.oldImage.drop s.images.news

/-- What a revert may find, if the new image wrote past its end. -/
def overrun : List (Loc × Cell) :=
  s.overrunLast ++ s.exposed.map fun (loc, c) =>
    (loc,
      { values := {s.cfg.filled c, .other, .bad, s.cfg.erased}
        suspect := true })

/-- What is in both slots at the start of an install or a revert. -/
def start (d : Direction) : List (Loc × Cell) :=
  let done := s.advance ++ match d with
    | .install => []
    | .revert => s.copies .install
  let after := match d with
    | .install => []
    | .revert => if s.cfg.overrun.isSome then s.overrun else []
  s.delivered
    ++ done.map (fun copy => (copy.dest, firm (s.cfg.filled copy.after)))
    ++ after

end Swap

/-- A swap, with what it needs on every boot worked out once. -/
structure Plan where
  swap : Swap
  oldImage := swap.oldImage
  newImage := swap.newImage
  download := swap.download
  advance := swap.advance
  install := swap.copies .install
  revert := swap.copies .revert
  repairs := if swap.cfg.follows .repairLast then swap.repairs else []

namespace Plan

def copies (p : Plan) : Direction → List Copy
  | .install => p.install
  | .revert => p.revert

/-- Whether the destination shows that a copy had started. That is so if it no
longer has its old contents. -/
def hasBegun (cfg : Config) (copy : Copy) : BootM Bool :=
  match copy.before with
  | some before => not <$> holds copy.dest before
  | none =>
    if !cfg.follows .unknownBegun then return true
    else if !cfg.follows .unknownDone then holds copy.dest copy.after
    else return false

/-- Whether both images are still as they were before an install. -/
def isUntouched (p : Plan) : BootM Bool :=
  let cfg := p.swap.cfg
  go cfg (if cfg.follows .lookAtAll then p.install else p.install.take 1)
where
  go (cfg : Config) : List Copy → BootM Bool
    | [] => return true
    | copy :: rest => do
      if ← hasBegun cfg copy then return false else go cfg rest

/-- What is left, from the last copy that had started. Those before it are
complete, but it may not be, even if it looks like it. `left` has the ones from
the last that was found so far. -/
def fromLastBegun (cfg : Config) (left : List Copy) :
    List Copy → BootM (List Copy)
  | [] => return left
  | copy :: rest => do
    if ← hasBegun cfg copy then
      if !cfg.follows .redo then
        if ← holds copy.dest copy.after then
          return ← fromLastBegun cfg rest rest
      fromLastBegun cfg (copy :: rest) rest
    else fromLastBegun cfg left rest

/-- What this did before: stop at the first destination that does not look
complete, and decide whether to do the copy before it again. -/
def fromFirstWrong (cfg : Config) (last : Option Copy) :
    List Copy → BootM (List Copy)
  | [] => return last.toList
  | copy :: rest => do
    if ← holds copy.dest copy.after then fromFirstWrong cfg (some copy) rest
    else if last.isNone || (← hasBegun cfg copy) then return copy :: rest
    else return last.toList ++ copy :: rest

def copyAll (cfg : Config) : List Copy → BootM Unit
  | [] => return
  | copy :: rest => do
    unless ← holds copy.source copy.contents do
      throw (.sourceLost copy.source)
    replace copy.dest (cfg.filled copy.after)
    copyAll cfg rest

/-- Leave out the copies whose destination already looks right. -/
def onlyWrong : List Copy → BootM (List Copy)
  | [] => return []
  | copy :: rest => do
    if ← holds copy.dest copy.after then onlyWrong rest
    else return copy :: (← onlyWrong rest)

/-- What a revert does after the swap. -/
def toRepair (p : Plan) : Direction → BootM (List Copy)
  | .install => return []
  | .revert =>
    let cfg := p.swap.cfg
    if !cfg.follows .repair then return []
    else if !cfg.follows .repairAlways then onlyWrong p.repairs
    else return p.repairs

/-- Start, or resume, from what the hashes show. -/
def run (p : Plan) (d : Direction) : BootM Unit := do
  let cfg := p.swap.cfg
  let copies := p.copies d
  let left ←
    if cfg.follows .oldContents then fromLastBegun cfg copies copies
    else fromFirstWrong cfg none copies
  copyAll cfg (left ++ (← p.toRepair d))

end Plan

/-- A state with these contents, and everything else erased. -/
def Setup.fill (setup : Setup) (pairs : Nat) (contents : List (Loc × Cell)) :
    State where
  cells := contents.foldl
    (fun cells (loc, c) => cells.setIfInBounds (setup.index loc) c)
    (Array.replicate (setup.size pairs) (firm setup.cfg.erased))

/-! ## The swap alone

The table and the direction are taken as given. -/

/-- Both images, once a swap is complete. -/
def Swap.result (s : Swap) : Direction → List (Loc × Content)
  | .install => s.newImage ++ s.saved
  | .revert => s.oldImage ++ s.download

def Plan.bootSwap (p : Plan) (d : Direction) : BootM Unit := do
  p.run d
  for (loc, c) in p.swap.result d do
    if (← cellAt loc).suspect then throw (.leftSuspect loc)
    unless ← holds loc c do throw (.wrongResult loc)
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
  let plan : Plan := { swap := .new cfg 0 images }
  { inputs := State.readings
    step := fun state reading =>
      ((Boot.start cfg state reading).run setup (plan.bootSwap d)).map
        (·.cuts) }

def checkSwap (cfg : Config) (images : Images) (d : Direction) :
    Verdict Failure :=
  let setup : Setup := { cfg, pages := images.pages }
  (swapSystem cfg images d).explore <|
    setup.fill 1 ((Swap.new cfg 0 images).start d)

end SwapModel
