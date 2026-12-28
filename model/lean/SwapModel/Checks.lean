/- SPDX-License-Identifier: Apache-2.0 -/

import SwapModel.Upgrade

/-!
# What is expected

The same checks as `SECTIONS` and `MORE` in `../swap_model.py`, with the same
titles, so that the results can be compared.
-/

namespace SwapModel

abbrev Pages := List Content

/-- The images that a pair of slots exchanges. -/
abbrev Pair := Pages × Pages

def Half.whole (h : Half) : Content := { first := h, rest := some .full }
def Half.short (h : Half) : Content := { first := h, rest := none }

/-- Every way to choose one of each. -/
def choices {α : Type} : List (List α) → List (List α)
  | [] => [[]]
  | first :: rest => first.flatMap fun c => (choices rest).map (c :: ·)

/-- Name contents in the order that they first appear, so that pairs which
only differ in the names become equal. -/
def rename (pages : Pages) : Pages :=
  let names := (pages.map (·.first)).filter (· ≠ .blank) |>.eraseDups
  pages.map fun c =>
    if c.first = .blank then c
    else { c with first := .data (names.idxOf c.first) }

/-- Pairs of images with these numbers of pages, including repeated and blank
pages.

With `short`, at least one of them ends part way through its last page. The
pages that share a place with that may then also have the same first half, and a
blank second one. -/
def patterns (short : Bool) (olds news : Nat) : List Pair :=
  let count := if !short && (olds + news = 3 || olds + news = 4) then 4 else 2
  let letters := (List.range count).map Half.data
  let full := (letters ++ [Half.blank]).map Half.whole
  let halves := (letters ++ [Half.blank]).map Half.short
  let more := full
    ++ letters.map fun h => { first := h, rest := some .blank : Content }
  let images (shortOld shortNew : Bool) : List Pages :=
    let old := (List.range olds).map fun i =>
      if shortOld && i + 1 = olds then halves
      else if shortNew && (i + 2 = news || i + 1 = news) then more
      else full
    let new := (List.range news).map fun i =>
      if shortNew && i + 1 = news then halves
      else if shortOld && (i + 1 = olds || i = olds) then more
      else full
    choices (old ++ new)
  let all := if short then
      images true false ++ images false true ++ images true true
    else images false false
  -- Keep the first of those that are the same.
  let none : Array Pages × Std.HashSet String := (#[], {})
  let found := (all.map rename).foldl (init := none)
    fun (found, seen) pages =>
      let key := toString (repr pages)
      if seen.contains key then (found, seen)
      else (found.push pages, seen.insert key)
  found.1.toList.map (·.splitAt olds)

/-- Some of these for larger images, with each way for the last pages to be
short: every page different, all the same, and only the first different. -/
def few (olds news : Nat) : List Pair :=
  let numbers : List (List Nat × List Nat) := [
    (List.range olds, (List.range news).map (olds + ·)),
    (List.replicate olds 0, List.replicate news 0),
    ((0 :: [2, 3]).take olds, (1 :: [2, 3]).take news)]
  let image (isShort : Bool) (pages : List Nat) : Pages :=
    pages.zipIdx.map fun (n, i) =>
      if isShort && i + 1 = pages.length then (Half.data n).short
      else (Half.data n).whole
  numbers.flatMap fun (old, new) =>
    [(false, false), (false, true), (true, false), (true, true)].map
      fun (shortOld, shortNew) => (image shortOld old, image shortNew new)

/-- Numbers of pages, of the old and the new image. -/
abbrev Sizes := List (Nat × Nat)

def upTo (n : Nat) : Sizes :=
  (List.range' 1 n).flatMap fun olds =>
    (List.range' 1 n).map fun news => (olds, news)
def one : Sizes := [(1, 1)]
def unequal : Sizes := [(1, 2), (2, 1)]
def longer : Sizes := [(1, 3)]

/-- Which images to try. -/
inductive Shape where
  /-- Of whole pages. -/
  | pages
  /-- Short ones as well. -/
  | short
  /-- A few of both. -/
  | few
  /-- One with whole pages that are all different. -/
  | different
  deriving DecidableEq

inductive Case where
  | swap (images : Pair) (direction : Direction)
  | upgrade (pairs : List Pair)

def Case.images : Case → List Pair
  | swap images _ => [images]
  | upgrade pairs => pairs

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
  sizes : Sizes := upTo 2
  shape : Shape := .pages

def Check.patterns (c : Check) : List Pair :=
  c.sizes.flatMap fun (olds, news) =>
    match c.shape with
    | .pages => SwapModel.patterns false olds news
    | .short => SwapModel.patterns false olds news
        ++ SwapModel.patterns true olds news
    | .few => SwapModel.few olds news
    | .different => (SwapModel.few olds news).take 1

def Check.cases (c : Check) : List Case :=
  match c.scope with
  | .swap => c.patterns.flatMap fun images =>
      [.swap images .install, .swap images .revert]
  | .upgrade pairs =>
      (choices (List.replicate pairs c.patterns)).map .upgrade

def Case.run (cfg : Config) (limit : Option Nat) : Case → Verdict Failure
  | swap pair direction => checkSwap cfg (images pair) direction
  | upgrade pairs => checkUpgrade cfg (pairs.map images) limit
where
  page (image : Pages) (i : Nat) : Content :=
    image.getD i { first := .unknown, rest := some .unknown }
  images : Pair → Images
    | (old, new) =>
      { olds := old.length, news := new.length
        old := page old, new := page new }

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
      { name := "no assumption", cfg := {}
        limit := none, fails := some 2, scope := .swap, sizes := upTo 3
        shape := .short },
      { name := "assumption", cfg := { assume := true }
        limit := none, scope := .swap, sizes := upTo 3, shape := .short },
      { name := "no assumption, no erase", cfg := { medium := noErase }
        limit := none, fails := some 2, scope := .swap, sizes := upTo 3
        shape := .short },
      { name := "assumption, no erase"
        cfg := { assume := true, medium := noErase }
        limit := none, scope := .swap, sizes := upTo 3, shape := .short },
      { name := "no assumption, erased fails"
        cfg := { erasedFails := true }
        limit := none, fails := some 2, scope := .swap, shape := .short },
      { name := "assumption, erased fails"
        cfg := { assume := true, erasedFails := true }
        limit := none, scope := .swap, shape := .short },
      { name := "no assumption, lucky", cfg := { lucky := true }
        limit := none, fails := some 2, scope := .swap, shape := .short },
      { name := "assumption, lucky"
        cfg := { assume := true, lucky := true }
        limit := none, scope := .swap, shape := .short }] },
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
        limit := some 3, fails := some 3, sizes := one },
      { name := "sectored, up to 2 pages"
        cfg := { assume := true, medium := sectored }, limit := some 2 }] },
  { title := "Up to 3 pages, some short, any wrong result"
    checks := [
      { name := "grouped", cfg := {}
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "grouped, assumption", cfg := { assume := true }
        limit := none, sizes := upTo 3, shape := .few },
      { name := "grouped, no erase", cfg := { medium := noErase }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "sectored", cfg := { medium := sectored }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "grouped, lucky", cfg := { lucky := true }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "sectored, lucky"
        cfg := { medium := sectored, lucky := true }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "grouped, erased fails", cfg := { erasedFails := true }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "sectored, erased fails"
        cfg := { medium := sectored, erasedFails := true }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "last of old is bad", cfg := { badOld := some .last }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "last of old is bad, no erase"
        cfg := { medium := noErase, badOld := some .last }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "last of old is bad, sectored"
        cfg := { medium := sectored, badOld := some .last }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "last of old is bad, erased fails"
        cfg := { badOld := some .last, erasedFails := true }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "last of old is bad, both"
        cfg := { medium := sectored, badOld := some .last, erasedFails := true }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "last of old is bad, assumption"
        cfg := { assume := true, badOld := some .last }
        limit := none, sizes := [(1, 3), (3, 1)], shape := .few }] },
  { title := "The new image writes past its end, any wrong result"
    checks := [
      { name := "swap, no assumption", cfg := { overrun := some .any }
        limit := none, fails := some 2, scope := .swap, sizes := upTo 3
        shape := .short },
      { name := "swap, assumption"
        cfg := { assume := true, overrun := some .any }
        limit := none, scope := .swap, sizes := upTo 3, shape := .short },
      { name := "swap, no erase"
        cfg := { medium := noErase, overrun := some .any }
        limit := none, fails := some 2, scope := .swap, sizes := upTo 3
        shape := .short },
      { name := "swap, erased fails"
        cfg := { erasedFails := true, overrun := some .any }
        limit := none, fails := some 2, scope := .swap, sizes := upTo 3
        shape := .short },
      { name := "grouped", cfg := { overrun := some .any }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "grouped, assumption"
        cfg := { assume := true, overrun := some .any }
        limit := none, sizes := [(2, 1)], shape := .few },
      { name := "grouped, no erase"
        cfg := { medium := noErase, overrun := some .any }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "sectored"
        cfg := { medium := sectored, overrun := some .any }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "sectored, assumption"
        cfg := { assume := true, medium := sectored, overrun := some .any }
        limit := some 2, sizes := [(2, 1)], shape := .few },
      { name := "grouped, erased fails"
        cfg := { erasedFails := true, overrun := some .any }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "sectored, erased fails"
        cfg := { medium := sectored, erasedFails := true, overrun := some .any }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "grouped, encrypted"
        cfg := { encrypted := true, overrun := some .any }
        limit := some 1, sizes := upTo 3, shape := .few },
      { name := "two images, different sizes"
        cfg := { overrun := some .any }
        limit := some 1, scope := .upgrade 2, sizes := unequal
        shape := .different },
      { name := "control: no repair"
        cfg := { overrun := some .changed, without := [.repair] }
        limit := some 0, fails := some 0, sizes := upTo 3, shape := .few },
      { name := "control: checked where it is"
        cfg := { overrun := some .changed, without := [.checkSource] }
        limit := some 0, fails := some 0, sizes := upTo 3, shape := .few },
      { name := "control: only what differs"
        cfg := { overrun := some .any, without := [.repairAlways] }
        limit := some 0, fails := some 0, sizes := upTo 3, shape := .few },
      { name := "control: the same, all of it stable"
        cfg := { overrun := some .changed, without := [.repairAlways] }
        limit := some 1, fails := some 1, sizes := upTo 3, shape := .few },
      { name := "control: counts as a copy that began"
        cfg := { overrun := some .changed
                 without := [.repairLast, .unknownBegun] }
        limit := some 0, fails := some 0, sizes := upTo 3, shape := .few }] },
  { title := "Encrypted upgrade slot, any wrong result"
    checks := [
      { name := "swap, no assumption", cfg := { encrypted := true }
        limit := none, fails := some 2, scope := .swap, sizes := upTo 3
        shape := .short },
      { name := "swap, assumption"
        cfg := { assume := true, encrypted := true }
        limit := none, scope := .swap, sizes := upTo 3, shape := .short },
      { name := "grouped", cfg := { encrypted := true }
        limit := some 2, fails := some 2 },
      { name := "grouped, assumption"
        cfg := { assume := true, encrypted := true }, limit := none },
      { name := "grouped, no erase"
        cfg := { medium := noErase, encrypted := true }, limit := some 1 },
      { name := "sectored"
        cfg := { medium := sectored, encrypted := true }, limit := some 1 }] },
  { title := "Two images in one upgrade, any wrong result"
    checks := [
      { name := "grouped", cfg := {}
        limit := some 1, scope := .upgrade 2, sizes := one },
      { name := "grouped, assumption", cfg := { assume := true }
        limit := none, scope := .upgrade 2, sizes := one },
      { name := "grouped, no erase", cfg := { medium := noErase }
        limit := some 1, scope := .upgrade 2, sizes := one },
      { name := "sectored", cfg := { medium := sectored }
        limit := some 1, scope := .upgrade 2, sizes := one },
      { name := "grouped, different sizes", cfg := {}
        limit := some 1, scope := .upgrade 2, sizes := unequal
        shape := .different },
      { name := "sectored, different sizes", cfg := { medium := sectored }
        limit := some 1, scope := .upgrade 2, sizes := unequal
        shape := .different }] },
  { title := "Permanent upgrade, any wrong result"
    checks := [
      { name := "grouped", cfg := { permanent := true }, limit := some 1 },
      { name := "grouped, assumption"
        cfg := { assume := true, permanent := true }, limit := none },
      { name := "grouped, no erase"
        cfg := { medium := noErase, permanent := true }, limit := some 1 },
      { name := "sectored"
        cfg := { medium := sectored, permanent := true }, limit := some 1 }] },
  { title := "No old image to keep, any wrong result"
    checks := [
      { name := "all of it is bad", cfg := { badOld := some .all }
        limit := some 1 },
      { name := "all of it is bad, no erase"
        cfg := { medium := noErase, badOld := some .all }, limit := some 1 },
      { name := "all of it is bad, sectored"
        cfg := { medium := sectored, badOld := some .all }
        limit := some 1 },
      { name := "first of it is bad", cfg := { badOld := some .first }
        limit := some 1 },
      { name := "first of it is bad, no erase"
        cfg := { medium := noErase, badOld := some .first }
        limit := some 1 },
      { name := "first of it is bad, sectored"
        cfg := { medium := sectored, badOld := some .first }
        limit := some 1 },
      { name := "last of it is bad", cfg := { badOld := some .last }
        limit := some 1 },
      { name := "last of it is bad, no erase"
        cfg := { medium := noErase, badOld := some .last }
        limit := some 1 },
      { name := "last of it is bad, sectored"
        cfg := { medium := sectored, badOld := some .last }
        limit := some 1 },
      { name := "all of it is bad, assumption"
        cfg := { assume := true, badOld := some .all }, limit := none },
      { name := "first of it is bad, assumption"
        cfg := { assume := true, badOld := some .first }, limit := none },
      { name := "last of it is bad, assumption"
        cfg := { assume := true, badOld := some .last }, limit := none },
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
      { name := "pages counted as in the larger image"
        cfg := { without := [.lengths] }
        limit := none, fails := some 0, scope := .swap, shape := .short },
      { name := "the same, whole upgrade"
        cfg := { without := [.lengths] }
        limit := some 0, fails := some 0, sizes := upTo 3, shape := .few },
      { name := "first copy made early for a longer image"
        cfg := { without := [.longer] }
        limit := some 0, fails := some 0, sizes := upTo 3, shape := .few },
      { name := "copies in order, all taken as begun"
        cfg := { without := [.advance, .unknownBegun] }
        limit := none, fails := some 0, scope := .swap, sizes := longer
        shape := .few },
      { name := "copies in order, redo the last correct"
        cfg := { lucky := true, without := [.advance, .unknownDone] }
        limit := none, fails := some 0, scope := .swap, sizes := longer
        shape := .few },
      { name := "swap: stop at the first wrong page"
        cfg := { lucky := true, without := [.oldContents] }
        limit := none, fails := some 1, scope := .swap, shape := .short },
      { name := "the same, encrypted, unchanged not left out"
        cfg := { encrypted := true, without := [.leaveOut, .oldContents] }
        limit := none, fails := some 1, scope := .swap },
      { name := "swap: a shorter page counts as the same"
        cfg := { without := [.sameLength] }
        limit := none, fails := some 0, scope := .swap, shape := .short },
      { name := "only the first copy shows a start"
        cfg := { without := [.lookAtAll] }
        limit := some 1, fails := some 1, sizes := upTo 3, shape := .few },
      { name := "sectored: old copies taken as evidence"
        cfg := { medium := sectored, without := [.staleCopies] }
        limit := some 0, fails := some 0, sizes := upTo 3, shape := .few },
      { name := "sectored, erased fails: no check for it"
        cfg := { medium := sectored, erasedFails := true
                 without := [.erasedCheck] }
        limit := some 0, fails := some 0, sizes := upTo 3, shape := .few },
      { name := "erased fails: blank not written"
        cfg := { erasedFails := true, without := [.writeBlank] }
        limit := none, fails := some 0, scope := .swap, shape := .short },
      { name := "sectored, erased fails: blank not copied"
        cfg := { medium := sectored, erasedFails := true
                 without := [.blankCopy] }
        limit := some 0, fails := some 0 },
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
        cfg := { assume := true, medium := noErase, without := [.firstAgain] }
        limit := some 2, fails := some 2 },
      { name := "two images: old copies taken as evidence"
        cfg := { without := [.staleCopies] }
        limit := some 0, fails := some 0, scope := .upgrade 2, sizes := one },
      { name := "two images: tables erased before marks"
        cfg := { without := [.marksFirst] }
        limit := some 1, fails := some 1, scope := .upgrade 2, sizes := one },
      { name := "the same, sectored"
        cfg := { medium := sectored, without := [.marksFirst] }
        limit := some 1, fails := some 1, scope := .upgrade 2, sizes := one },
      { name := "permanent: \"requested\" not put back"
        cfg := { assume := true, permanent := true
                 without := [.requestAgain] }
        limit := some 3, fails := some 3 },
      { name := "swap: no redo", cfg := { without := [.redo] }
        limit := none, fails := some 1, scope := .swap, shape := .short },
      { name := "swap: no redo, no erase"
        cfg := { medium := noErase, without := [.redo] }
        limit := none, fails := some 1, scope := .swap, shape := .short },
      { name := "swap: blank not written, no erase"
        cfg := { medium := noErase, without := [.writeBlank] }
        limit := none, fails := some 0, scope := .swap, shape := .short },
      { name := "old marks not erased"
        cfg := { without := [.eraseMarks] }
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
  { title := "A rule left out, assumption, any wrong result"
    checks := [
      { name := "copies in order, none taken as begun"
        cfg := { assume := true, without := [.advance] }
        limit := none, scope := .swap, shape := .short },
      { name := "encrypted: unchanged pages not left out"
        cfg := { assume := true, encrypted := true, without := [.leaveOut] }
        limit := none, scope := .swap, shape := .short },
      { name := "no \"started\""
        cfg := { assume := true, without := [.mark .started] }
        limit := none },
      { name := "no \"revert\""
        cfg := { assume := true, without := [.mark .revert] }
        limit := none }] },
  { title := "A rule left out, no assumption, any wrong result"
    checks := [
      { name := "copies in order, none taken as begun"
        cfg := { without := [.advance] }
        limit := none, fails := some 2, scope := .swap, shape := .short },
      { name := "encrypted: unchanged pages not left out"
        cfg := { encrypted := true, without := [.leaveOut] }
        limit := none, fails := some 2, scope := .swap, shape := .short },
      { name := "no \"revert\"", cfg := { without := [.mark .revert] }
        limit := some 2, fails := some 2 }] }]

/-- Only checked with `--all`: every image with a short page, and the encodings
that were considered and not chosen. -/
def more : List Section := [
  { title := "The new image writes past its end, larger images"
    checks := [
      { name := "grouped, assumption"
        cfg := { assume := true, overrun := some .any }
        limit := none, sizes := [(1, 2), (2, 2), (3, 1)], shape := .few }] },
  { title := "Every short image of up to 2 pages, any wrong result"
    checks := [
      { name := "grouped", cfg := {}, limit := some 1, shape := .short },
      { name := "grouped, no erase", cfg := { medium := noErase }
        limit := some 1, shape := .short },
      { name := "sectored", cfg := { medium := sectored }
        limit := some 1, shape := .short },
      { name := "sectored, erased fails"
        cfg := { medium := sectored, erasedFails := true }
        limit := some 1, shape := .short }] },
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
      { name := "write-once"
        cfg := { assume := true, medium := writeOnce }
        limit := some 2, fails := some 2 },
      { name := "alternating"
        cfg := { assume := true, medium := alternating }
        limit := some 2, fails := some 2 }] }]

/-! ## Showing results -/

def Content.show (c : Content) : String :=
  let first := match c.first with
    | .data n => (Char.ofNat ('a'.toNat + n)).toString
    | _ => "-"
  match c.rest with
  | none => first
  | some .blank => first ++ "-"
  | some _ => first ++ first

def showPages (pages : Pages) : String :=
  " ".intercalate (pages.map Content.show)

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
  | wrongResult loc => s!"{loc.show} is wrong"
  | pastEnd loc => s!"read {loc.show} past the end of an image"
  | notRecorded m => s!"could not record {m.name}"
  | noTableToRevert => "no table for a revert"
  | noTableToInstall => "no table for an install"
  | refusedToRevert => "refused to revert"
  | confirmedReverted => "a confirmed image was reverted"
  | revertedUntried => "an image was reverted without being tried"
  | startedAgain outcome => s!"a {outcome.name} upgrade was started again"
  | noImageToCopy => "no whole image to copy"
  | tableOfWrongPages => "made a table from the wrong pages"
  | copiedWrongPage => "copied the wrong page"
  | bootedSuspect => "booted a suspect page"
  | bootedBroken => "booted a broken image"
  | revertedCameBack => "a reverted image came back"
  | requestIgnored => "a request was ignored"

end SwapModel
