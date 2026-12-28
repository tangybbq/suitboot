/- SPDX-License-Identifier: Apache-2.0 -/

import SwapModel.Explore

/-!
# Flash

What flash may read as after a reset, and the operations on it during one
boot. This follows `Cell`, `Config` and `Boot` in `../swap_model.py`.
-/

namespace SwapModel

inductive Image where
  | old
  | new
  deriving DecidableEq, Repr

/-- The first half of a page. -/
inductive Half where
  | blank
  /-- Past the end of what was there. -/
  | unknown
  | data (n : Nat)
  /-- Encrypted. Each image has its own key, so it does not matter what is in
  the page, and it is never blank. -/
  | sealed (image : Image) (page : Nat)
  deriving DecidableEq, Repr

/-- The second half of a page. -/
inductive Rest where
  /-- Like the first half. -/
  | full
  | blank
  /-- Erased, where that cannot be read. -/
  | erased
  /-- Past the end of what was there. -/
  | unknown
  deriving DecidableEq, Repr

/-- What an image has in one of its pages. -/
structure Content where
  first : Half
  /-- None if the image ends after the first half. -/
  rest : Option Rest
  deriving DecidableEq, Repr

inductive Mark where
  | requested | started | testing | confirmed | revert | finished | replacing
  deriving DecidableEq, Repr

namespace Mark

def all : List Mark :=
  [requested, started, testing, confirmed, revert, finished, replacing]

def index : Mark → Nat
  | requested => 0 | started => 1 | testing => 2 | confirmed => 3
  | revert => 4 | finished => 5 | replacing => 6

def name : Mark → String
  | requested => "requested" | started => "started" | testing => "testing"
  | confirmed => "confirmed" | revert => "revert" | finished => "finished"
  | replacing => "replacing"

end Mark

/-- What a page, or a writable unit, reads as. -/
inductive Value where
  /-- A blank page of an image. It is the same as erased flash, unless that
  cannot be read. Without an erase, this is a value like any other. -/
  | blank
  /-- Reads as neither valid nor blank. -/
  | bad
  /-- Erased, where that cannot be read. -/
  | erased
  /-- Past the end of an image, so nothing is known about it. -/
  | unknown
  | table
  /-- Replaces the first page of the upgrade slot, once it is free. -/
  | closed
  | mark (m : Mark)
  /-- Any other page. Use `page` to make one. -/
  | part (first : Half) (rest : Rest)
  deriving DecidableEq, Repr

/-! ## Sets of values

A set is a number with a bit for each value, so that equal sets are equal
numbers. There is no limit on the number of values. -/

def Rest.code : Rest → Nat
  | full => 0 | blank => 1 | erased => 2 | unknown => 3

def Rest.ofCode : Nat → Rest
  | 0 => full | 1 => blank | 2 => erased | _ => unknown

def Half.code : Half → Nat
  | blank => 0
  | unknown => 1
  | data n => 2 + 3 * n
  | sealed .old i => 3 + 3 * i
  | sealed .new i => 4 + 3 * i

def Half.ofCode : Nat → Half
  | 0 => blank
  | 1 => unknown
  | n + 2 =>
    match n % 3 with
    | 0 => data (n / 3)
    | 1 => sealed .old (n / 3)
    | _ => sealed .new (n / 3)

theorem Half.ofCode_code (h : Half) : ofCode h.code = h := by
  match h with
  | blank | unknown => rfl
  | data n =>
    have h : (data n).code = 3 * n + 2 := by simp [code]; omega
    have h0 : 3 * n % 3 = 0 := by omega
    have h1 : 3 * n / 3 = n := by omega
    simp [h, ofCode, h0, h1]
  | sealed .old n =>
    have h : (sealed .old n).code = (3 * n + 1) + 2 := by simp [code]; omega
    have h0 : (3 * n + 1) % 3 = 1 := by omega
    have h1 : (3 * n + 1) / 3 = n := by omega
    simp [h, ofCode, h0, h1]
  | sealed .new n =>
    have h : (sealed .new n).code = (3 * n + 2) + 2 := by simp [code]; omega
    have h0 : (3 * n + 2) % 3 = 2 := by omega
    have h1 : (3 * n + 2) / 3 = n := by omega
    simp [h, ofCode, h0, h1]

namespace Value

def page : Half → Rest → Value
  | .blank, .full | .blank, .blank => .blank
  | .unknown, _ => .unknown
  | first, rest => .part first rest

/-- Not in any image. -/
def other : Value := page (.data 7) .full

def code : Value → Nat
  | blank => 0
  | bad => 1
  | erased => 2
  | unknown => 3
  | table => 4
  | closed => 5
  | mark m => 6 + m.index
  | part first rest => 13 + 4 * first.code + rest.code

def ofCode : Nat → Value
  | 0 => blank
  | 1 => bad
  | 2 => erased
  | 3 => unknown
  | 4 => table
  | 5 => closed
  | 6 => mark .requested
  | 7 => mark .started
  | 8 => mark .testing
  | 9 => mark .confirmed
  | 10 => mark .revert
  | 11 => mark .finished
  | 12 => mark .replacing
  | n + 13 => part (.ofCode (n / 4)) (.ofCode (n % 4))

/-- No two values share a bit. -/
theorem ofCode_code (v : Value) : ofCode v.code = v := by
  match v with
  | blank | bad | erased | unknown | table | closed => rfl
  | mark m => cases m <;> rfl
  | part first rest =>
    have hr : rest.code < 4 := by cases rest <;> decide
    have h : (part first rest).code
        = (4 * first.code + rest.code) + 13 := by simp [code]; omega
    have h0 : (4 * first.code + rest.code) / 4 = first.code := by omega
    have h1 : (4 * first.code + rest.code) % 4 = rest.code := by omega
    have h2 : Rest.ofCode rest.code = rest := by cases rest <;> rfl
    rw [h, ofCode, h0, h1, h2, Half.ofCode_code]

/-- Whether it reads the same as a page of an image, as far as that goes. -/
def shows (v : Value) (c : Content) : Bool :=
  match c.rest with
  | some rest => v = page c.first rest
  | none =>
    match v with
    | blank => c.first = .blank
    | unknown => c.first = .unknown
    | part first _ => first = c.first
    | _ => false

/-- Whether any of what `c` has is past the end of what was there. -/
def isPast (v : Value) (c : Content) : Bool :=
  match v with
  | unknown => true
  | part _ .unknown => c.rest.isSome
  | _ => false

end Value

structure ValueSet where
  bits : Nat
  deriving DecidableEq

namespace ValueSet

instance : EmptyCollection ValueSet := ⟨⟨0⟩⟩
instance : Singleton Value ValueSet := ⟨fun v => ⟨1 <<< v.code⟩⟩
instance : Union ValueSet := ⟨fun a b => ⟨a.bits ||| b.bits⟩⟩
instance : Insert Value ValueSet := ⟨fun v s => {v} ∪ s⟩

def isEmpty (s : ValueSet) : Bool := s.bits == 0

def toList (s : ValueSet) : List Value :=
  let top := s.bits.log2
  if s.bits == 1 <<< top then [.ofCode top]    -- by far the most common
  else ((List.range (top + 1)).filter s.bits.testBit).map .ofCode

end ValueSet

/-! ## Cells -/

/-- One page, or one writable unit. -/
structure Cell where
  /-- Everything it may read as. -/
  values : ValueSet
  /-- An erase or write of it was interrupted, and it has not been rewritten
  since. -/
  suspect : Bool := false
  /-- What an interrupted write was writing, as only that can be written
  again. None if an erase was interrupted, or if nothing was. -/
  writing : Option Value := none
  /-- What else it may read as once the upgrade has finished, as the
  assumption does not hold after that. -/
  later : ValueSet := ∅

/-- States that are compared share most of their cells, so look at that
first. -/
instance : DecidableEq Cell := fun a b =>
  withPtrEqDecEq withPtrEq (fun _ _ _ _ => rfl) a b fun _ =>
  if h : a.values = b.values ∧ a.suspect = b.suspect ∧
      a.writing = b.writing ∧ a.later = b.later then
    isTrue (by cases a; cases b; simp_all)
  else isFalse (by rintro rfl; simp at h)

def firm (v : Value) : Cell := { values := {v} }

instance : Inhabited Cell := ⟨firm .blank⟩

/-! ## Configuration -/

/-- Where the marks go if one is written by replacing a page. `Config.places`
has the details. -/
inductive Encoding where
  | grouped
  | writeOnce
  | alternating
  deriving DecidableEq, Repr

inductive Medium where
  /-- Without an erase, as for MRAM, an erase does nothing and a write
  replaces whatever was there. -/
  | paged (encoding : Encoding) (needsErase : Bool)
  /-- Marks share a sector, and each has some units of its own. -/
  | sectored (units : Nat)
  deriving DecidableEq, Repr

/-- Which page of the old image cannot be read, so that it cannot be started.
`all` means that none of it is known, and that it may be unstable. -/
inductive BadOld where
  | first
  | last
  | all
  deriving DecidableEq, Repr

/-- What the new image does past its own end in the primary slot, over the old
one, in its test boot. -/
inductive Overrun where
  /-- Something else is there after it. -/
  | changed
  /-- That, or it is unreadable, or the same but unstable. -/
  | any
  deriving DecidableEq, Repr

/-- The rules that can be left out, to show that they are needed. Each is
named after what is done if it is followed. -/
inductive Rule where
  /-- Write this mark. -/
  | mark (m : Mark)
  /-- Leave out an operation that changes nothing. -/
  | leaveOut
  /-- Only leave it out if both pages are as long. -/
  | sameLength
  /-- Take each image to be as long as it is, not as long as the larger. -/
  | lengths
  /-- Do not make the first copy in advance if the new image is longer. -/
  | longer
  /-- Make the copies past the end of an image in advance. -/
  | advance
  /-- Do not take unknown contents as a copy that had started. -/
  | unknownBegun
  /-- Do not take them as a complete one if they look right. -/
  | unknownDone
  /-- Resume at the last copy whose destination lost its old contents. -/
  | oldContents
  /-- On a revert, copy again what the new image may have written over. -/
  | repair
  /-- Do that even if it looks right. -/
  | repairAlways
  /-- Do it after the swap, as something that shows nothing about it. -/
  | repairLast
  /-- Before that, check what it is copied from, not what is there. -/
  | checkSource
  | redo
  | writeBlank
  /-- The same, for a copy next to the table. -/
  | blankCopy
  | finishBoth
  | finishAgain
  | firstAgain
  | requestAgain
  | replacingBoth
  | checkCopy
  | lookFirst
  /-- Look at every destination for a sign that an install had started. -/
  | lookAtAll
  /-- Use the separate check for erased flash. -/
  | erasedCheck
  | copyLast
  /-- Do not take old copies as evidence. -/
  | staleCopies
  | closed
  | complete
  | marksFirst
  | eraseMarks
  deriving DecidableEq, Repr

structure Config where
  medium : Medium := .paged .grouped true
  /-- The assumption: interrupted flash keeps reading the way it first reads
  until the upgrade finishes. Otherwise it may change at every boot. -/
  assume : Bool := false
  /-- Also fail if a valid but wrong image is booted: a confirmed image is
  reverted, a reverted one comes back, or a request is ignored. Otherwise,
  only fail if there is nothing valid to boot. -/
  outcomes : Bool := true
  /-- Pages in the upgrade slot are encrypted, each image with its own key. -/
  encrypted : Bool := false
  /-- The upgrade is not tested, and cannot be reverted. -/
  permanent : Bool := false
  badOld : Option BadOld := none
  /-- Reading erased flash is an error, and a separate check finds it. -/
  erasedFails : Bool := false
  /-- What is past the end of an image by chance reads as what a copy would put
  there, but may be unstable. Otherwise, nothing may read it. -/
  lucky : Bool := false
  overrun : Option Overrun := none
  without : List Rule := []

namespace Config

def sectored (cfg : Config) : Bool :=
  match cfg.medium with
  | .sectored _ => true
  | .paged .. => false

def needsErase (cfg : Config) : Bool :=
  match cfg.medium with
  | .sectored _ => true
  | .paged _ needsErase => needsErase

def follows (cfg : Config) (rule : Rule) : Bool := !cfg.without.contains rule

/-- What flash holds after an erase. -/
def erased (cfg : Config) : Value :=
  if cfg.erasedFails then .erased else .blank

/-- What a page holds after a copy. The rest of it is erased. Without an erase,
it is overwritten. -/
def filled (cfg : Config) (c : Content) : Value :=
  .page c.first (c.rest.getD (if cfg.erasedFails then .erased else .blank))

/-- A blank page is not written, if erased flash can be read. -/
def mustWrite (cfg : Config) (v : Value) : Bool :=
  v ≠ cfg.erased && (v ≠ .blank || cfg.follows .writeBlank)

end Config

/-! ## Locations -/

inductive Loc where
  /-- A page of a primary slot. -/
  | P (pair page : Nat)
  /-- A page of an upgrade slot. -/
  | U (pair page : Nat)
  | table (pair : Nat)
  /-- A page that several marks share. -/
  | markPage (second : Bool)
  /-- One unit of a mark that has its own. -/
  | mark (m : Mark) (unit : Nat)
  deriving DecidableEq, Repr

/-- What does not change from one boot to the next. -/
structure Setup where
  cfg : Config
  /-- The number of pages in the larger image of any pair. -/
  pages : Nat

namespace Setup

/-- How many cells there are for marks. Some may be unused. -/
def markCells (s : Setup) : Nat :=
  match s.cfg.medium with
  | .sectored units => 7 * units
  | .paged .writeOnce _ => 7
  | .paged .alternating _ => 3
  | .paged .grouped _ => 2

/-- Where a location is in the array of cells. -/
def index (s : Setup) : Loc → Nat
  | .P pair page => s.markCells + pair * (2 * s.pages + 2) + page
  | .U pair page => s.markCells + pair * (2 * s.pages + 2) + s.pages + page
  | .table pair => s.markCells + pair * (2 * s.pages + 2) + 2 * s.pages + 1
  | .markPage second => second.toNat
  | .mark m unit =>
    match s.cfg.medium with
    | .sectored units => m.index * units + unit
    | .paged .writeOnce _ => m.index
    | .paged .. => 2        -- alternating, where only "finished" has its own

def size (s : Setup) (pairs : Nat) : Nat :=
  s.markCells + pairs * (2 * s.pages + 2)

end Setup

/-! ## States -/

/-- How the upgrade stands, as someone watching would see it. -/
inductive Outcome where
  | none | requested | started | confirmed | reverted
  deriving DecidableEq, Repr

def Outcome.name : Outcome → String
  | none => "none" | requested => "requested" | started => "started"
  | confirmed => "confirmed" | reverted => "reverted"

/-- Everything that lasts from one boot to the next. -/
structure State where
  cells : Array Cell
  /-- The rest is bookkeeping, and not in flash. -/
  outcome : Outcome := .none
  upgrades : Nat := 0
  ended : Bool := false
  deriving DecidableEq

private def mix (h x : UInt64) : UInt64 :=
  let h := (h ^^^ x) * 0x9E3779B97F4A7C15
  h ^^^ (h >>> 32)

instance : Hashable Cell where
  hash c :=
    let h := mix c.values.bits.toUInt64 c.later.bits.toUInt64
    match c.writing with
    | some v => mix (h + 1) (2 * v.code + c.suspect.toNat).toUInt64
    | none => if c.suspect then mix h 1 else h

instance : Hashable State where
  hash s :=
    let rest := 16 * s.upgrades + 2 * s.outcome.ctorIdx + s.ended.toNat
    s.cells.foldl (fun h c => mix h (hash c)) rest.toUInt64

/-- What every cell reads as during one boot. -/
abbrev Reading := Array Value

/-- Every way in which a state may read. -/
def State.readings (s : State) : List Reading :=
  s.cells.foldl (init := [#[]]) fun found cell =>
    match cell.values.toList with
    | [v] => found.map (·.push v)
    | values => found.flatMap fun r => values.map r.push

/-! ## One boot -/

/-- The design did something it must never do. -/
inductive Failure where
  | wroteAfterErase (loc : Loc)
  | wroteOther (loc : Loc)
  | sourceLost (loc : Loc)
  | leftSuspect (loc : Loc)
  | wrongResult (loc : Loc)
  | pastEnd (loc : Loc)
  | notRecorded (m : Mark)
  | noTableToRevert
  | noTableToInstall
  | refusedToRevert
  | confirmedReverted
  | revertedUntried
  | startedAgain (outcome : Outcome)
  | noImageToCopy
  | tableOfWrongPages
  | copiedWrongPage
  | bootedSuspect
  | bootedBroken
  | revertedCameBack
  | requestIgnored
  deriving DecidableEq, Repr

/-- The flash during one boot. It runs as if power were never lost, and
records what could have been left behind on the way. -/
structure Boot where
  state : State
  reading : Reading
  cuts : Array (Cut State) := #[]

abbrev BootM := ReaderT Setup (EStateM Failure Boot)

namespace Boot

/-- Under the assumption, a cell that reads as bad stays bad. -/
def start (cfg : Config) (state : State) (reading : Reading) : Boot :=
  let narrow (i : Nat) (c : Cell) : Cell :=
    if reading.getD i .blank = .bad ∧ c.values ≠ {.bad} then
      { c with values := {.bad} }
    else c
  if cfg.assume then
    { state := { state with cells := state.cells.mapIdx narrow }, reading }
  else { state, reading }

end Boot

@[inline] def see (loc : Loc) : BootM Value := do
  let i := (← read).index loc
  return (← get).reading.getD i .blank

@[inline] def sees (loc : Loc) (v : Value) : BootM Bool :=
  return (← see loc) = v

@[inline] def cellAt (loc : Loc) : BootM Cell := do
  let i := (← read).index loc
  return (← get).state.cells.getD i default

/-- Whether a page reads as `c`. Only as much as `c` has is read, which must be
within what was put there. -/
def holds (loc : Loc) (c : Content) : BootM Bool := do
  let v ← see loc
  if v.isPast c && !(← read).cfg.lucky then throw (.pastEnd loc)
  return v.shows c

/-- Whether everything listed reads as it should. -/
def allHold : List (Loc × Content) → BootM Bool
  | [] => return true
  | (loc, c) :: rest => do if ← holds loc c then allHold rest else return false

/-- Whether flash looks erased, which does not show that it is stable. -/
def isErased (loc : Loc) : BootM Bool := do
  let cfg := (← read).cfg
  -- Without the check, it cannot be read.
  if cfg.erasedFails && !cfg.follows .erasedCheck then return false
  sees loc cfg.erased

def allErased : List Loc → BootM Bool
  | [] => return true
  | loc :: rest => do if ← isErased loc then allErased rest else return false

@[inline] def getOutcome : BootM Outcome := return (← get).state.outcome

@[inline] def setOutcome (outcome : Outcome) : BootM Unit :=
  modify fun b => { b with state := { b.state with outcome } }

/-- Record that a reset may happen here, which damages nothing. -/
def mayReset : BootM Unit :=
  modify fun b => { b with cuts := b.cuts.push ⟨false, b.state⟩ }

/-- Record that power may be lost here, and leave these cells. -/
def mayLose (changed : List (Nat × Cell)) : BootM Unit :=
  modify fun b =>
    let cells := changed.foldl (fun cells (i, c) => cells.setIfInBounds i c)
      b.state.cells
    { b with cuts := b.cuts.push ⟨true, { b.state with cells }⟩ }

/-- Record that these cells may be left so, without a loss. -/
def mayLeave (changed : List (Nat × Cell)) : BootM Unit :=
  modify fun b =>
    let cells := changed.foldl (fun cells (i, c) => cells.setIfInBounds i c)
      b.state.cells
    { b with cuts := b.cuts.push ⟨false, { b.state with cells }⟩ }

/-- Leave a cell with one value, stable or not. -/
def leave (loc : Loc) (c : Cell) : BootM Unit := do
  let i := (← read).index loc
  modify fun b =>
    { b with
      state := { b.state with cells := b.state.cells.setIfInBounds i c }
      reading := b.reading.setIfInBounds i (c.values.toList.headD .blank) }

/-- Something was completely written or erased. -/
def settle (loc : Loc) (v : Value) : BootM Unit := do
  let i := (← read).index loc
  modify fun b =>
    { b with
      state := { b.state with cells := b.state.cells.setIfInBounds i (firm v) }
      reading := b.reading.setIfInBounds i v }

/-- Let interrupted flash change after this boot. -/
def endAssumption : BootM Unit :=
  let release (c : Cell) : Cell :=
    if c.later.isEmpty then c
    else { c with values := c.values ∪ c.later, later := ∅ }
  modify fun b =>
    { b with state := { b.state with cells := b.state.cells.map release } }

/-- Which of several cells an interrupted erase leaves unreadable. With many
cells, try none, all, each one, and all but each one. -/
def erasePatterns (used : List Nat) : List (Nat → Bool) :=
  [fun _ => false, fun _ => true]
    ++ (if used.length > 1 then used.map fun a i => i == a else [])
    ++ (if used.length > 2 then used.map fun a i => i != a else [])

/-- Erase cells that share an erase region. -/
def erase (locs : List Loc) : BootM Unit := do
  mayReset
  let setup ← read
  let cells := (← get).state.cells
  let used := (locs.map setup.index).filterMap fun i =>
    let c := cells.getD i default
    if c = firm setup.cfg.erased then none else some (i, c)
  if setup.cfg.assume then
    -- Each cell either still reads as before, or is bad.
    let changed := used.map fun (i, c) =>
      let kept : Cell :=
        { values := c.values, suspect := true
          later := c.values ∪ {.bad} ∪ c.later }
      (i, kept, { kept with values := {.bad} })
    for isBad in erasePatterns (used.map (·.1)) do
      mayLose <| changed.map fun (i, kept, bad) =>
        (i, if isBad i then bad else kept)
  else
    mayLose <| used.map fun (i, c) =>
      (i, { values := c.values ∪ {.bad}, suspect := true })
  for loc in locs do settle loc setup.cfg.erased

/-- Write to memory that needs no erase, whatever it holds. -/
def overwrite (loc : Loc) (v : Value) : BootM Unit := do
  mayReset
  let setup ← read
  let i := setup.index loc
  let c ← cellAt loc
  let any := c.values ∪ {v, .bad}
  if setup.cfg.assume then
    for values in [{v}, {.bad}, c.values] do
      mayLose [(i, { values, suspect := true, later := any ∪ c.later })]
  else
    mayLose [(i, { values := any, suspect := true })]
  settle loc v

/-- Write to a cell that is blank, or repeat an interrupted write.

A repeat is not interrupted again. Flash may allow only one, and we assume
that a device makes some progress between losses. -/
def write (loc : Loc) (v : Value) (continued : Bool := false) :
    BootM Unit := do
  let c ← cellAt loc
  let clear := (← read).cfg.erased
  if c.suspect then
    match c.writing with
    | none => throw (.wroteAfterErase loc)
    | some w => if w ≠ v then throw (.wroteOther loc)
  else if c ≠ firm clear then
    throw (.wroteOther loc)
  unless continued do mayReset
  unless c.suspect do
    let i := (← read).index loc
    let any : ValueSet := {v, .bad, clear}
    if (← read).cfg.assume then
      for value in [v, .bad, clear] do
        mayLose [(i, { values := {value}, suspect := true, writing := some v,
                       later := any })]
    else
      mayLose [(i, { values := any, suspect := true, writing := some v })]
  settle loc v

/-- Write to a cell again that may have been written before.

Flash may only allow this once, so as in `write`, a repeat is not
interrupted. -/
def rewrite (loc : Loc) (v : Value) : BootM Unit := do
  if (← cellAt loc) ≠ firm v then write loc v

/-- Erase, then write one cell: a single operation.

With `gap`, a reset between the two is allowed as well, and is not counted. -/
def replace (loc : Loc) (v : Value) (gap : Bool := false) : BootM Unit := do
  let cfg := (← read).cfg
  if cfg.needsErase then
    erase [loc]
    if cfg.mustWrite v then write loc v (continued := !gap)
  else if v ≠ .blank || cfg.follows .writeBlank then
    overwrite loc v

/-- Erase a page that has to stop being valid. -/
def wipe (loc : Loc) : BootM Unit := do
  -- Without an erase, erasing would leave it as it is.
  if (← read).cfg.needsErase then erase [loc] else overwrite loc .blank

end SwapModel
