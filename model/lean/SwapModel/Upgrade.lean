/- SPDX-License-Identifier: Apache-2.0 -/

import SwapModel.Sound
import SwapModel.Swap

/-!
# The whole upgrade

The bootloader and the application, with their state marks. Several pairs of
slots may be upgraded together. There is one set of marks, which is in the
first upgrade slot, and a table in each.
-/

namespace SwapModel

/-- How many upgrades the application asks for. -/
def maxUpgrades : Nat := 2

/-- What the application does once it is started. -/
inductive Choice where
  | nothing | request | confirm | cleanUp
  /-- Write past its own end in the primary slot, and reset or confirm. -/
  | overrun | overrunConfirm
  deriving DecidableEq, Repr

def Choice.all : List Choice :=
  [nothing, request, confirm, cleanUp, overrun, overrunConfirm]

structure Upgrade where
  setup : Setup
  /-- One for each pair of slots. -/
  plans : List Plan

def Upgrade.new (cfg : Config) (pairs : List Images) : Upgrade where
  setup := { cfg, pages := (pairs.map (·.pages)).foldl max 0 }
  plans := pairs.zipIdx.map fun (images, pair) =>
    { swap := .new cfg pair images }

/-! ## Where the marks go -/

def Config.places (cfg : Config) (m : Mark) : List Loc :=
  match cfg.medium with
  | .sectored units => (List.range units).map (.mark m)
  | .paged .grouped _ =>
    match m with
    | .started | .testing | .confirmed | .replacing => [.markPage false]
    | .requested | .revert | .finished => [.markPage true]
  | .paged .writeOnce _ =>
    match m with
    | .revert => [.mark .confirmed 0]
    | .replacing => [.mark .started 0]
    | m => [.mark m 0]
  | .paged .alternating _ =>
    match m with
    | .requested | .testing => [.markPage false]
    | .started | .replacing | .confirmed | .revert => [.markPage true]
    | .finished => [.mark .finished 0]

/-- Another place for "finished". -/
def Config.both (cfg : Config) : Option Loc :=
  match cfg.medium with
  | .paged .grouped _ =>
    if cfg.follows .finishBoth then some (.markPage false) else none
  | _ => none

namespace Upgrade

variable (u : Upgrade)

def cfg : Config := u.setup.cfg

/-- The first page of the slot with the marks. -/
def first : Loc := .U 0 0

def tables : List Loc := u.plans.map (.table ·.swap.pair)

/-- The page after the larger image, which is the only one of the swap that
can share a sector with the table. -/
def sharedPage (p : Plan) : Loc := .U p.swap.pair p.swap.images.pages

/-! ## Marks

They mean the same in every upgrade, so old ones always count. -/

def anySees (v : Value) : List Loc → BootM Bool
  | [] => return false
  | loc :: rest => do if ← sees loc v then return true else anySees v rest

def allSee (v : Value) : List Loc → BootM Bool
  | [] => return true
  | loc :: rest => do if ← sees loc v then allSee v rest else return false

def has (m : Mark) : BootM Bool := anySees (.mark m) (u.cfg.places m)

def mark (m : Mark) : BootM Unit := do
  unless u.cfg.follows (.mark m) do return
  for loc in u.cfg.places m do
    if !u.cfg.sectored then replace loc (.mark m)
    else unless ← sees loc (.mark m) do write loc (.mark m)
  unless ← u.has m do throw (.notRecorded m)

/-- Write any units that a mark lacks, leaving the others alone. -/
def complete (m : Mark) : BootM Unit := do
  if u.cfg.follows .complete then u.mark m

def bothSees (m : Mark) : BootM Bool :=
  match u.cfg.both with
  | none => return false
  | some loc => sees loc (.mark m)

/-- Whether the upgrade is over, and nothing is left to do. -/
def isClosed : BootM Bool := do
  if ← u.has .finished then return true
  -- Cleaning up sectored flash erases "finished" along with the table, so it
  -- first records the same thing in U[0], which is free by then.
  if u.cfg.sectored then sees first .closed
  else u.bothSees .finished

/-- The upgrade has finished. -/
def finishUpgrade : BootM Unit := do
  unless (← get).state.ended do
    modify fun b => { b with state := { b.state with ended := true } }
    endAssumption

/-- Write "finished", and then also replace what is on the other page.

If the last write to that was interrupted, it could later read as the mark
before it. By then, nothing would be left to contradict it. -/
def finish : BootM Unit := do
  u.mark .finished
  if let some loc := u.cfg.both then replace loc (.mark .finished)
  finishUpgrade

def hasTables : BootM Bool := allSee .table u.tables

/-- Whether something holds for every pair of slots. -/
def everyPlan (test : Plan → BootM Bool) : BootM Bool :=
  go u.plans
where
  go : List Plan → BootM Bool
    | [] => return true
    | p :: rest => do if ← test p then go rest else return false

def isNew : BootM Bool := u.everyPlan (allHold ·.newImage)
def isOld : BootM Bool := u.everyPlan (allHold ·.oldImage)

/-- A valid image is booted, but not the right one. -/
def wrong (reason : Failure) : BootM Unit := do
  if u.cfg.outcomes then throw reason

/-! ## Replacing an old image -/

/-- Whether "finished" may be from before an old image was replaced again.

A unit of it can read as blank in a boot that then copies the image again,
and be there in the next. The second unit is only written once there was a
complete copy, so both are enough. -/
def isInDoubt : BootM Bool := do
  if !u.cfg.sectored || !u.cfg.follows .checkCopy then return false
  if !(← u.has .replacing) || !(← u.has .finished) then return false
  if ← sees first .closed then return false
  return !(← allSee (.mark .finished) (u.cfg.places .finished))

/-- Put "replacing" on both pages, so that one is always left while the other
is written. Either may only look complete, so write both on every boot,
starting with one that is not there. -/
def markReplacing : BootM Unit := do
  let own := u.cfg.places .replacing
  let other := u.cfg.places .requested
  let order ←
    if !u.cfg.follows .replacingBoth then pure own
    else if ← anySees (.mark .replacing) own then pure (other ++ own)
    else pure (own ++ other)
  for loc in order do replace loc (.mark .replacing)

/-- Copy the new image, if there is no old one to go back to.

It stays whole in the upgrade slot, so this can always start again. The mark
shows that it has to, whatever is in the primary slot. That can look like the
new image, or even like the old one, if this happens to repair it. -/
def replaceOld : BootM Unit := do
  unless ← u.everyPlan (allHold ·.download) do throw .noImageToCopy
  if u.cfg.sectored then
    if !(← allErased (u.cfg.places .finished)) then
      if !u.cfg.follows .checkCopy || (← u.isNew) then
        -- The copy was complete before this was written, and was not started
        -- again in a boot that did not see it.
        u.finish
        setOutcome .confirmed
        return
    u.mark .replacing
  else if u.cfg.follows (.mark .replacing) then
    u.markReplacing
  for p in u.plans do
    for (loc, c) in p.newImage do replace loc (u.cfg.filled c) (gap := true)
  u.finish
  setOutcome .confirmed

/-! ## Preparing a swap -/

/-- Whether to prepare a swap, given that "started" is not there.

It may only have been lost, if another mark was to replace it. The pages may
then have been swapped, and the tables must be left alone. -/
def isUnprepared : BootM Bool := do
  if !u.cfg.follows .lookFirst then return true
  if !(← u.hasTables) then return true
  u.everyPlan (·.isUntouched)

/-- One write that prepares a swap. -/
inductive Step where
  | copy (c : Copy)
  | makeTable (p : Plan)

def Step.dest : Step → Loc
  | .copy c => c.dest
  | .makeTable p => .table p.swap.pair

/-- What to write, after a check that the source is as it should be. -/
def Step.contents (cfg : Config) : Step → BootM Value
  | .copy c => do
    unless ← holds c.source c.contents do throw .copiedWrongPage
    return cfg.filled c.after
  | .makeTable p => do
    unless ← allHold p.oldImage <&&> allHold p.download do
      throw .tableOfWrongPages
    return .table

/-- What is in a sector with "requested", and was erased with it. -/
def shared : List Loc :=
  if u.cfg.sectored then
    u.tables ++ u.cfg.places .started ++ u.plans.map sharedPage
  else []

def runSteps : List Step → BootM Unit
  | [] => return
  | step :: rest => do
    -- Something that is not blank shows that what comes before it is
    -- complete. Pages of their own can have old copies, and paged flash can
    -- have old marks as well. Those are just written again.
    let later := rest.map Step.dest ++ u.cfg.places .started
    let evidence :=
      if !u.cfg.follows .staleCopies then later
      else later.filter u.shared.contains
    if ← allErased evidence then
      let v ← step.contents u.cfg
      if !u.shared.contains step.dest then replace step.dest v
      -- It shares a sector with "requested", so this cannot erase.
      else if u.cfg.mustWrite v && (v ≠ .blank || u.cfg.follows .blankCopy) then
        rewrite step.dest v
    runSteps rest

/-- Make the copies that overwrite nothing, and write the table, for each pair.

This needs both images as they were, so it can be repeated until "started" is
written. Taking what is not blank as evidence only works for what cleaning up
erased. Among the copies, that is only one that shares a sector with the
table. -/
def prepare : BootM Unit :=
  u.runSteps <|
    (if u.cfg.follows .copyLast then
      u.plans.flatMap fun p => p.advance.map .copy
    else [])
      ++ u.plans.map .makeTable

/-! ## The bootloader -/

/-- The upgrade is over, but what shows that may not be stable yet. -/
def bootClosed : BootM Unit := do
  if u.cfg.sectored then
    if ← u.has .finished <&&> (not <$> sees first .closed) then
      u.complete .finished
  if let some loc := u.cfg.both then
    unless ← sees loc (.mark .finished) do
      -- The first may only look complete. The other page still shows the
      -- same, so write both again, in order.
      if u.cfg.follows .firstAgain then u.mark .finished
      replace loc (.mark .finished)
  finishUpgrade
  match ← getOutcome with
  | .requested =>
    -- Only replacing the old image ends without a swap.
    setOutcome .confirmed
  | .started =>
    -- Power was lost after this was recorded.
    if !u.cfg.permanent && (← u.isOld) then setOutcome .reverted
    else setOutcome .confirmed
  | _ => return

/-- Authenticate the old image, before anything is written. Only what the swap
does not move is checked here. It is read from where it is copied from. -/
def canRestore : BootM Bool :=
  allHold <| u.plans.flatMap fun p => p.repairs.map fun copy =>
    if u.cfg.follows .checkSource then (copy.source, copy.contents)
    else (copy.dest, copy.after)

def bootRevert : BootM Unit := do
  unless ← u.hasTables do throw .noTableToRevert
  match ← getOutcome with
  | .confirmed => u.wrong .confirmedReverted
  | .requested => u.wrong .revertedUntried
  | _ => pure ()
  unless ← u.canRestore do throw .refusedToRevert
  u.mark .revert
  for p in u.plans do p.run .revert
  u.finish
  setOutcome .reverted

def bootConfirmed : BootM Unit := do
  -- Not rewritten first, since that would put it at risk.
  if u.cfg.sectored then u.complete .confirmed
  u.finish
  setOutcome .confirmed

def bootInstall : BootM Unit := do
  -- A permanent install may be resumed after it completed, as nothing else
  -- shows that it had. `startImage` checks the result.
  let outcome ← getOutcome
  if outcome = .reverted || (outcome = .confirmed && !u.cfg.permanent) then
    u.wrong (.startedAgain outcome)
  if !(← u.has .started) && (← u.isUnprepared) then
    if u.cfg.badOld = some .all || !(← u.isOld) then
      u.replaceOld
      return
    u.prepare
  unless ← u.hasTables do throw .noTableToInstall
  if !u.cfg.sectored && u.cfg.follows .requestAgain then
    unless ← u.has .requested do
      -- "Finished" was to replace it. "Started" is all that is left, so do
      -- not put it at risk yet.
      u.mark .requested
  u.mark .started
  if (← getOutcome) ≠ .confirmed then setOutcome .started
  for p in u.plans do p.run .install
  if u.cfg.permanent then
    u.finish
    setOutcome .confirmed
  else u.mark .testing

/-- Whether an old image was being replaced. -/
def isReplacing : BootM Bool := do
  if ← u.has .replacing then return true
  if u.cfg.both.isNone then return false
  anySees (.mark .replacing) (u.cfg.places .requested)

def bootloader : BootM Unit := do
  if ← u.isInDoubt then u.replaceOld
  else if ← u.isClosed then u.bootClosed
  else if ← u.isReplacing then u.replaceOld
  else if ← u.has .revert
      <||> (u.has .testing <&&> (not <$> u.has .confirmed)) then
    u.bootRevert
  else if ← u.has .confirmed then u.bootConfirmed
  else if ← u.has .started <||> u.has .requested then u.bootInstall

/-- Whether an image is there. What is past its end does not matter. This only
looks at the result, so it can see that. -/
def shown : List (Loc × Content) → BootM Bool
  | [] => return true
  | (loc, c) :: rest => do
    if (← see loc).shows c then shown rest else return false

/-- Check what is about to be started. -/
def startImage : BootM Unit := do
  let outcome ← getOutcome
  -- Nothing was asked for, so this is as it was.
  if u.cfg.badOld.isSome && (outcome = .none || outcome = .reverted) then
    return
  let oldImage := u.plans.flatMap (·.oldImage)
  let newImage := u.plans.flatMap (·.newImage)
  let old ← shown oldImage
  let new ← shown newImage
  if !old && !new then throw .bootedBroken
  -- Both can only seem to be there if one is the start of the other. A real
  -- image says how long it is, so take the one that should be.
  let isNew := new && !(old && (outcome = .none || outcome = .reverted))
  for (loc, c) in if isNew then newImage else oldImage do
    let cell ← cellAt loc
    if cell.suspect || !(cell.values ∪ cell.later).toList.all (·.shows c) then
      throw .bootedSuspect
  if old && new then return
  if outcome = .reverted && new then u.wrong .revertedCameBack
  if (outcome = .requested || outcome = .confirmed) && old then
    u.wrong .requestIgnored

/-! ## The application

This never reads a table, as it may not be able to use one. -/

/-- Remove the marks from a sector, so that they do not count in the next
upgrade. "Closed" stays until the next download replaces it. -/
def cleanSectors : BootM Unit := do
  -- Everything here was complete. If any of it is gone, the erase had
  -- started, which shows that "closed" is complete. Do not put it at risk.
  -- "Requested" may never have been complete.
  if u.cfg.follows .closed then
    if ← allSee (.mark .finished) (u.cfg.places .finished) then
      if ← allSee (.mark .requested) (u.cfg.places .requested)
          <||> (not <$> sees first .closed) then
        replace first .closed
  -- The slot with the marks is the first, as "requested" may have been
  -- interrupted, and could still count later.
  for p in if u.cfg.follows .marksFirst then u.plans else u.plans.reverse do
    let marks := if p.swap.pair = 0 then Mark.all.flatMap u.cfg.places else []
    erase (sharedPage p :: .table p.swap.pair :: marks)

/-- Remove the marks from paged flash. -/
def cleanPages : BootM Unit := do
  let finished := u.cfg.places .finished
  let others := (Mark.all.flatMap u.cfg.places).eraseDups.filter
    (!finished.contains ·)
  let order ←
    if ← u.isClosed then
      -- "Finished" has to outlast every other mark. The second one may have
      -- been interrupted. The first still counts until it is rewritten, and
      -- is then no longer needed.
      match u.cfg.both with
      | some loc =>
        if u.cfg.follows .finishAgain then replace loc (.mark .finished)
        pure (finished ++ u.tables ++ [loc])
      | none => pure (others ++ u.tables ++ finished)
    -- An interrupted "requested" could still count later, so it has to go
    -- before anything that it needs.
    else if u.cfg.follows .marksFirst then
      pure (finished ++ others ++ u.tables)
    else pure (others ++ u.tables ++ finished)
  for loc in if u.cfg.follows .eraseMarks then order else u.tables do
    wipe loc

def cleanUp : BootM Unit :=
  if u.cfg.sectored then u.cleanSectors else u.cleanPages

def hasAnyMark : List Mark → BootM Bool
  | [] => return false
  | m :: rest => do if ← u.has m then return true else hasAnyMark rest

def request : BootM Unit := do
  let outcome ← getOutcome
  unless outcome = .none || outcome = .reverted do return
  if !(← u.isClosed) && (← u.hasAnyMark Mark.all) then return
  let upgrades := (← get).state.upgrades
  let again := outcome = .reverted || upgrades = 0
  if again && upgrades = maxUpgrades then return
  -- This is also needed if an earlier request was interrupted.
  u.cleanUp
  modify fun b =>
    { b with state := { b.state with
        upgrades := if again then upgrades + 1 else upgrades
        outcome := .none
        ended := false } }
  for p in u.plans do
    for (loc, c) in p.download do
      -- Nothing says what a tool leaves after the end.
      replace loc (.page c.first (c.rest.getD .unknown))
  u.mark .requested
  setOutcome .requested

/-- What the application may leave in the rest of the new image's last page. That
can match what the old image had there, or not. The new image's part of it is
not touched. -/
def lastLeftovers (kind : Overrun) (p : Plan) : List (Loc × List Cell) :=
  let last := p.swap.images.news - 1
  let c := p.swap.images.new last
  if c.rest.isSome then []
  else
    let values := [.page c.first .erased, .page c.first .full,
      .page c.first .blank]
    let any : ValueSet := values.foldl (fun set v => set ∪ {v}) {}
    [(.P p.swap.pair last, match kind with
      | .changed => [firm (.page c.first .erased)]
      | .any => values.map firm ++
        if u.cfg.assume then values.map fun v => { values := {v}, later := any }
        else [{ values := any }])]

/-- What it may leave in each page after its last one. -/
def pageLeftovers (kind : Overrun) (loc : Loc) :
    BootM (Loc × List Cell) := do
  let here : ValueSet := {← see loc}
  let either := here ∪ {.bad}
  return (loc, match kind with
    | .changed => [firm .other]
    | .any => [
      { values := {.bad}, suspect := true },
      firm .other,
      firm u.cfg.erased,
      if u.cfg.assume then { values := here, suspect := true, later := either }
      else { values := either, suspect := true }])

/-- Every way to choose one cell for each page, or to leave it alone. -/
def leaveEach : List (Loc × List Cell) → BootM (List (List (Nat × Cell)))
  | [] => return [[]]
  | (loc, cells) :: rest => do
    let i := (← read).index loc
    let others ← leaveEach rest
    return ((← cellAt loc) :: cells).flatMap fun c =>
      others.map ((i, c) :: ·)

/-- The new image writes past its end, in its test boot. If it does not go on to
confirm, there is a reset, and each page can have been left alone, or be any of
what is possible. That is not a loss, as nothing says how the application writes
there. -/
def writePastEnd (andConfirm : Bool) : BootM Unit := do
  let some kind := u.cfg.overrun | return
  if (← u.isClosed) || !(← u.has .testing) then return
  let mut possible := []
  for p in u.plans do
    possible := possible ++ u.lastLeftovers kind p
      ++ (← p.swap.exposed.mapM fun (loc, _) => u.pageLeftovers kind loc)
  if andConfirm then
    for (loc, cells) in possible do
      match cells with
      | c :: _ => leave loc c
      | [] => pure ()
    u.mark .confirmed
    setOutcome .confirmed
    u.finish
  else
    for cells in ← leaveEach possible do mayLeave cells

def application : Choice → BootM Unit
  | .nothing => return
  | .request => u.request
  | .confirm => do
    if !(← u.isClosed) && (← u.has .testing) then
      u.mark .confirmed
      setOutcome .confirmed
      u.finish
  | .cleanUp => do if ← u.isClosed then u.cleanUp
  | .overrun => u.writePastEnd false
  | .overrunConfirm => u.writePastEnd true

/-! ## One boot -/

/-- The part that does not depend on what the application does. -/
def reachImage (state : State) (reading : Reading) : Except Failure Boot :=
  (Boot.start u.cfg state reading).run u.setup do
    u.bootloader
    u.startImage

/-- What the application could leave behind, once it is started. -/
def runImage (b : Boot) (choice : Choice) :
    Except Failure (Array (Cut State)) :=
  let part : BootM Unit := do
    u.application choice
    mayReset
  (Boot.run u.setup part { b with cuts := #[] }).map (·.cuts)

/-- One boot, from a state, how it reads, and what the application does. It
fails, or gives every state that it could leave behind. -/
def boot (state : State) (reading : Reading) (choice : Choice) :
    Except Failure (Array (Cut State)) := do
  let b ← u.reachImage state reading
  return b.cuts ++ (← u.runImage b choice)

/-- Add what each choice could leave behind. -/
def runChoices (b : Boot) :
    List Choice → Array (Cut State) → Except Failure (Array (Cut State))
  | [], cuts => .ok cuts
  | choice :: rest, cuts =>
    match u.runImage b choice with
    | .error reason => .error reason
    | .ok more => runChoices b rest (cuts ++ more)

/-- `boot` for every choice at once, so that what they share is only done
once. -/
def bootAll (state : State) (reading : Reading) :
    Except Failure (Array (Cut State)) :=
  match u.reachImage state reading with
  | .error reason => .error reason
  | .ok b => u.runChoices b Choice.all b.cuts

theorem runChoices_ok {b : Boot} {choices : List Choice} {cuts all}
    (h : u.runChoices b choices cuts = .ok all) :
    (∀ c ∈ choices, ∃ more, u.runImage b c = .ok more) ∧
    ∀ cut, cut ∈ all ↔ cut ∈ cuts ∨
      ∃ c ∈ choices, ∃ more, u.runImage b c = .ok more ∧ cut ∈ more := by
  induction choices generalizing cuts with
  | nil => simp only [runChoices, Except.ok.injEq] at h; simp [h]
  | cons c rest ih =>
    simp only [runChoices] at h
    split at h
    · contradiction
    · next more hmore =>
      obtain ⟨h1, h2⟩ := ih h
      constructor
      · intro c' hc'
        rcases List.mem_cons.mp hc' with rfl | hc'
        · exact ⟨more, hmore⟩
        · exact h1 c' hc'
      · intro cut
        rw [h2 cut]
        simp [hmore, or_assoc]

/-- If `bootAll` succeeds, then so does `boot` for every choice, and together
they leave the same states behind. -/
theorem bootAll_ok {state : State} {reading : Reading} {all}
    (h : u.bootAll state reading = .ok all) :
    (∀ c, ∃ cuts, u.boot state reading c = .ok cuts) ∧
    ∀ cut, cut ∈ all ↔
      ∃ c cuts, u.boot state reading c = .ok cuts ∧ cut ∈ cuts := by
  simp only [bootAll] at h
  split at h
  · contradiction
  · next b hb =>
    obtain ⟨h1, h2⟩ := u.runChoices_ok h
    have hall : ∀ c, c ∈ Choice.all := by intro c; cases c <;> decide
    have hboot : ∀ c more, u.runImage b c = .ok more →
        u.boot state reading c = .ok (b.cuts ++ more) := by
      intro c more hm
      simp [boot, hb, hm, bind, Except.bind, pure, Except.pure]
    constructor
    · intro c
      obtain ⟨more, hm⟩ := h1 c (hall c)
      exact ⟨_, hboot c more hm⟩
    · intro cut
      rw [h2 cut]
      constructor
      · rintro (hc | ⟨c, _, more, hm, hc⟩)
        · obtain ⟨more, hm⟩ := h1 .nothing (hall _)
          exact ⟨_, _, hboot _ more hm, by simp [hc]⟩
        · exact ⟨c, _, hboot c more hm, by simp [hc]⟩
      · rintro ⟨c, cuts, hc, hmem⟩
        obtain ⟨more, hm⟩ := h1 c (hall c)
        rw [hboot c more hm] at hc
        cases hc
        rcases Array.mem_append.mp hmem with h | h
        · exact .inl h
        · exact .inr ⟨c, hall c, more, hm, h⟩

/-! ## Checking it -/

/-- What an old image that cannot be started may read as. -/
def damage (p : Plan) : List (Loc × Cell) :=
  let last := p.swap.images.olds - 1
  let changed : List (Loc × Cell) :=
    p.oldImage.zipIdx.filterMap fun ((loc, c), i) =>
      let v := Value.page c.first (c.rest.getD .unknown)
      match u.cfg.badOld with
      | some .all =>
        some (loc, { values := {v, .bad, u.cfg.erased}, suspect := true })
      | some .first => if i = 0 then some (loc, firm .bad) else none
      | some .last => if i = last then some (loc, firm .bad) else none
      | none => none
  changed

/-- Before the first upgrade. The new image is already there, although the
application writes it again. -/
def start : State :=
  u.setup.fill u.plans.length <| u.plans.flatMap fun p =>
    p.swap.delivered ++ u.damage p

def system : System State Reading Failure where
  inputs := State.readings
  step := u.bootAll

end Upgrade

def checkUpgrade (cfg : Config) (pairs : List Images) (limit : Option Nat) :
    Verdict Failure :=
  let u := Upgrade.new cfg pairs
  u.system.explore u.start limit

/-- If a check finds no failure, then no boot fails from any state that can be
reached within the limit, however it reads and whatever the application
does. -/
theorem checkUpgrade_holds {cfg : Config} {pairs : List Images}
    {limit : Option Nat} {n losses : Nat} {state : State} {reading : Reading}
    (h : checkUpgrade cfg pairs limit = .holds n) :
    let u := Upgrade.new cfg pairs
    u.system.Reaches u.start losses state → System.Within limit losses →
    reading ∈ state.readings →
    ∀ choice, ∃ cuts, u.boot state reading choice = .ok cuts := by
  intro u hr hw hreading choice
  obtain ⟨_, hall⟩ := System.explore_holds h hr hw hreading
  exact (u.bootAll_ok hall).1 choice

end SwapModel
