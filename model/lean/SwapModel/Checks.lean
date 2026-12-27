/- SPDX-License-Identifier: Apache-2.0 -/

import SwapModel.Upgrade

/-!
# What is expected

The same checks as `SECTIONS` and `REJECTED` in `../swap_model.py`, with the
same titles, so that the results can be compared.
-/

namespace SwapModel

abbrev Pages := List Content

/-- Every image with these contents. -/
def imagesOf (contents : List Content) : Nat → List Pages
  | 0 => [[]]
  | k + 1 => contents.flatMap fun c => (imagesOf contents k).map (c :: ·)

/-- Name contents in the order that they first appear, so that pairs which
only differ in the names become equal. -/
def rename (pages : Pages) : Pages :=
  let names := (pages.filter (· ≠ .blank)).eraseDups
  pages.map fun c => if c = .blank then c else .data (names.idxOf c)

/-- Pairs of images, including repeated and blank pages. -/
def patterns (k : Nat) : List (Pages × Pages) :=
  -- Two pages can have four different contents, and that is still quick.
  let letters := if k = 2 then 4 else 2
  let images := imagesOf ((List.range letters).map .data ++ [.blank]) k
  let pairs := images.flatMap fun old => images.map fun new =>
    (rename (old ++ new)).splitAt k
  pairs.eraseDups

inductive Case where
  | swap (old new : Pages) (direction : Direction)
  | upgrade (pages : Nat) (pairs : List (Pages × Pages))

def Case.images : Case → List (Pages × Pages)
  | swap old new _ => [(old, new)]
  | upgrade _ pairs => pairs

inductive Scope where
  /-- The swap alone, in each direction. -/
  | swap
  /-- A whole upgrade, of so many pairs of slots. -/
  | upgrade (pairs : Nat)
  deriving DecidableEq

/-- Search every case of `cfg`, up to `limit` losses (none: any number). -/
structure Check where
  name : String
  cfg : Config
  limit : Option Nat
  /-- The fewest losses expected to make some case fail, or none if none
  should. -/
  fails : Option Nat := none
  scope : Scope := .upgrade 1
  /-- The sizes of image to try. -/
  pages : List Nat := [1, 2]

/-- Every way to choose `n` of these, in order. -/
def tuples {α : Type} (choices : List α) : Nat → List (List α)
  | 0 => [[]]
  | n + 1 => choices.flatMap fun c => (tuples choices n).map (c :: ·)

def Check.cases (c : Check) : List Case :=
  c.pages.flatMap fun k =>
    match c.scope with
    | .swap => (patterns k).flatMap fun (old, new) =>
        [.swap old new .install, .swap old new .revert]
    | .upgrade pairs => (tuples (patterns k) pairs).map (.upgrade k)

def Case.run (cfg : Config) (limit : Option Nat) : Case → Verdict Failure
  | swap old new direction =>
    checkSwap cfg { pages := old.length, old := page old, new := page new }
      direction
  | upgrade pages pairs =>
    let images := pairs.map fun (old, new) => (page old, page new)
    checkUpgrade cfg { pages, images } limit
where
  page (image : Pages) (i : Nat) : Content := image.getD i .blank

structure Section where
  title : String
  checks : List Check

private def grouped : Medium := .paged .grouped true
private def noErase : Medium := .paged .grouped false
private def sectored : Medium := .sectored 2
private def writeOnce : Medium := .paged .writeOnce true
private def alternating : Medium := .paged .alternating true

def sections : List Section := [
  { title := "Swap only, given the table and direction"
    checks := [
      { name := "no assumption", cfg := {}, limit := none, fails := some 2
        scope := .swap, pages := [1, 2, 3] },
      { name := "assumption", cfg := { assume := true }, limit := none
        scope := .swap, pages := [1, 2, 3] },
      { name := "no assumption, no erase", cfg := { medium := noErase }
        limit := none, fails := some 2, scope := .swap, pages := [1, 2, 3] },
      { name := "assumption, no erase"
        cfg := { assume := true, medium := noErase }, limit := none
        scope := .swap, pages := [1, 2, 3] }] },
  { title := "Whole upgrade, no assumption, any wrong result"
    checks := [
      { name := "grouped", cfg := {}, limit := some 2, fails := some 2 },
      { name := "grouped, no erase", cfg := { medium := noErase }
        limit := some 2, fails := some 2 },
      { name := "sectored", cfg := { medium := sectored }
        limit := some 1 }] },
  { title := "Whole upgrade, assumption, any wrong result"
    checks := [
      { name := "grouped", cfg := { assume := true }, limit := none },
      { name := "grouped, no erase"
        cfg := { assume := true, medium := noErase }
        limit := some 3, fails := some 3 },
      { name := "sectored, 1 page"
        cfg := { assume := true, medium := sectored }
        limit := some 3, fails := some 3, pages := [1] },
      { name := "sectored, 2 pages"
        cfg := { assume := true, medium := sectored }
        limit := some 2, pages := [2] }] },
  { title := "Encrypted upgrade slot, any wrong result"
    checks := [
      { name := "swap, no assumption", cfg := { encrypted := true }
        limit := none, fails := some 2, scope := .swap, pages := [1, 2, 3] },
      { name := "swap, assumption"
        cfg := { assume := true, encrypted := true }
        limit := none, scope := .swap, pages := [1, 2, 3] },
      { name := "grouped", cfg := { encrypted := true }
        limit := some 2, fails := some 2 },
      { name := "grouped, assumption"
        cfg := { assume := true, encrypted := true }, limit := none },
      { name := "grouped, no erase"
        cfg := { medium := noErase, encrypted := true }, limit := some 1 },
      { name := "sectored", cfg := { medium := sectored, encrypted := true }
        limit := some 1 }] },
  { title := "Two images in one upgrade, 1 page each, any wrong result"
    checks := [
      { name := "grouped", cfg := {}, limit := some 1
        scope := .upgrade 2, pages := [1] },
      { name := "grouped, assumption", cfg := { assume := true }
        limit := none, scope := .upgrade 2, pages := [1] },
      { name := "grouped, no erase", cfg := { medium := noErase }
        limit := some 1, scope := .upgrade 2, pages := [1] },
      { name := "sectored", cfg := { medium := sectored }, limit := some 1
        scope := .upgrade 2, pages := [1] }] },
  { title := "Permanent upgrade, any wrong result"
    checks := [
      { name := "grouped", cfg := { permanent := true }, limit := some 1 },
      { name := "grouped, assumption"
        cfg := { assume := true, permanent := true }, limit := none },
      { name := "grouped, no erase"
        cfg := { medium := noErase, permanent := true }, limit := some 1 },
      { name := "sectored", cfg := { medium := sectored, permanent := true }
        limit := some 1 }] },
  { title := "No old image to keep, any wrong result"
    checks :=
      (badOnes.flatMap fun (bad, badOld) =>
        [("", grouped), (", no erase", noErase), (", sectored", sectored)].map
          fun (name, medium) =>
            { name := s!"{bad} of it is bad{name}"
              cfg := { medium, badOld }, limit := some 1 })
      ++ (badOnes.map fun (bad, badOld) =>
        { name := s!"{bad} of it is bad, assumption"
          cfg := { assume := true, badOld }, limit := none })
      ++ [
      { name := "no \"replacing\""
        cfg := { assume := true, badOld := some .last
                 without := [.mark .replacing] }
        limit := some 2, fails := some 1 },
      { name := "\"replacing\" on one page"
        cfg := { assume := true, badOld := some .last
                 without := [.replacingBoth] }
        limit := some 2, fails := some 2 },
      { name := "sectored: \"finished\" counts without a copy"
        cfg := { medium := sectored, badOld := some .last
                 without := [.checkCopy] }
        limit := some 1, fails := some 1 }] },
  { title := "Controls: a rule left out, which should fail sooner"
    checks := [
      { name := "encrypted: unchanged pages not left out"
        cfg := { encrypted := true, without := [.leaveOut] }
        limit := some 1, fails := some 1, scope := .swap },
      { name := "table made again without looking first"
        cfg := { without := [.lookFirst] }
        limit := some 1, fails := some 1 },
      { name := "no erase: \"finished\" not written again"
        cfg := { medium := noErase, without := [.finishAgain] }
        limit := some 1, fails := some 1 },
      { name := "no erase: \"finished\" on one page"
        cfg := { medium := noErase, without := [.finishBoth] }
        limit := some 1, fails := some 1 },
      { name := "no erase: only the second \"finished\" written again"
        cfg := { assume := true, medium := noErase
                 without := [.firstAgain] }
        limit := some 2, fails := some 2 },
      { name := "two images: old copies taken as evidence"
        cfg := { without := [.staleCopies] }
        limit := some 0, fails := some 0
        scope := .upgrade 2, pages := [1] },
      { name := "two images: tables erased before marks"
        cfg := { without := [.marksFirst] }
        limit := some 1, fails := some 1
        scope := .upgrade 2, pages := [1] },
      { name := "the same, sectored"
        cfg := { medium := sectored, without := [.marksFirst] }
        limit := some 1, fails := some 1
        scope := .upgrade 2, pages := [1] },
      { name := "permanent: \"requested\" not put back"
        cfg := { assume := true, permanent := true
                 without := [.requestAgain] }
        limit := some 3, fails := some 3 },
      { name := "swap: no redo", cfg := { without := [.redo] }
        limit := some 1, fails := some 1, scope := .swap },
      { name := "swap: no redo, no erase"
        cfg := { medium := noErase, without := [.redo] }
        limit := some 1, fails := some 1, scope := .swap },
      { name := "swap: blank not written, no erase"
        cfg := { medium := noErase, without := [.writeBlank] }
        limit := some 0, fails := some 0, scope := .swap },
      { name := "old marks not erased", cfg := { without := [.eraseMarks] }
        limit := some 0, fails := some 0 },
      { name := "old marks not erased, no erase"
        cfg := { medium := noErase, without := [.eraseMarks] }
        limit := some 0, fails := some 0 },
      { name := "last page not copied", cfg := { without := [.copyLast] }
        limit := some 0, fails := some 0 },
      { name := "sectored: last page not copied"
        cfg := { medium := sectored, without := [.copyLast] }
        limit := some 0, fails := some 0 },
      { name := "no \"started\"", cfg := { without := [.mark .started] }
        limit := some 1, fails := some 1 },
      { name := "sectored: no \"closed\""
        cfg := { medium := sectored, without := [.closed] }
        limit := some 1, fails := some 1 },
      { name := "sectored: 1 unit"
        cfg := { assume := true, medium := .sectored 1 }
        limit := some 2, fails := some 2 },
      { name := "sectored: marks not completed"
        cfg := { assume := true, medium := sectored, without := [.complete] }
        limit := some 1, fails := some 1 }] },
  -- Compare with grouped above.
  { title := "A rule left out, assumption, any wrong result"
    checks := [
      { name := "swap: redo if source valid"
        cfg := { assume := true, without := [.nextDestination] }
        limit := none, scope := .swap },
      { name := "no \"started\""
        cfg := { assume := true, without := [.mark .started] }
        limit := none },
      { name := "no \"revert\""
        cfg := { assume := true, without := [.mark .revert] }
        limit := none }] },
  { title := "A rule left out, no assumption, any wrong result"
    checks := [
      { name := "no \"revert\"", cfg := { without := [.mark .revert] }
        limit := some 2, fails := some 2 }] }]
where
  badOnes : List (String × Option BadOld) :=
    [("all", some .all), ("first", some .first), ("last", some .last)]

/-- Encodings that were considered and not chosen, only checked with
`--all`. -/
def rejected : List Section := [
  { title := "Not chosen, no assumption, any wrong result"
    checks := [
      { name := "write-once", cfg := { medium := writeOnce }
        limit := some 2, fails := some 2 },
      { name := "alternating", cfg := { medium := alternating }
        limit := some 2, fails := some 2 }] },
  { title := "Not chosen, assumption, nothing valid to boot"
    checks := [
      { name := "write-once"
        cfg := { assume := true, medium := writeOnce, outcomes := false }
        limit := some 2, fails := some 2 },
      { name := "alternating"
        cfg := { assume := true, medium := alternating, outcomes := false }
        limit := some 2, fails := some 2 }] },
  { title := "Not chosen, assumption, any wrong result"
    checks := [
      { name := "write-once", cfg := { assume := true, medium := writeOnce }
        limit := some 2, fails := some 2 },
      { name := "alternating"
        cfg := { assume := true, medium := alternating }
        limit := some 2, fails := some 2 }] }]

/-! ## Showing results -/

def Content.show : Content → String
  | .blank => "-"
  | .data n => (Char.ofNat ('a'.toNat + n)).toString

def showPages (pages : Pages) : String := String.join (pages.map Content.show)

def Loc.show : Loc → String
  | .P pair page => s!"P{pair}[{page}]"
  | .U pair page => s!"U{pair}[{page}]"
  | .table pair => s!"table {pair}"
  | .markPage second => s!"mark page {second.toNat}"
  | .mark m unit => s!"\"{m.name}\" unit {unit}"

def Failure.show : Failure → String
  | wroteAfterErase loc => s!"wrote to {loc.show} after an interrupted erase"
  | wroteOther loc => s!"wrote different data to {loc.show}"
  | sourceLost loc => s!"source {loc.show} lost"
  | leftSuspect loc => s!"{loc.show} left suspect"
  | notRecorded m => s!"could not record {m.name}"
  | noTableToRevert => "no table for a revert"
  | noTableToInstall => "no table for an install"
  | confirmedReverted => "a confirmed image was reverted"
  | revertedUntried => "an image was reverted without being tried"
  | startedAgain outcome => s!"a {outcome.name} upgrade was started again"
  | noImageToCopy => "no whole image to copy"
  | tableOfWrongPages => "made a table from the wrong pages"
  | copiedWrongPage => "copied the wrong last page"
  | bootedSuspect => "booted a suspect page"
  | bootedBroken => "booted a broken image"
  | revertedCameBack => "a reverted image came back"
  | requestIgnored => "a request was ignored"

end SwapModel
