/- SPDX-License-Identifier: Apache-2.0 -/

import SwapModel
import Std.Async.System
import Std.Sync.Mutex

/-!
Run with no arguments to check everything `docs/swap.md` claims. The exit
status is nonzero if any result differs from what is expected.
-/

open SwapModel

def usage : String :=
"Exhaustive model of hash swap and its state marks (docs/swap.md).

  -j, --jobs N      cases to run at once (default: half of the processors)
  -v, --verbose     show a failing case for each check that fails
  -a, --all         also check every short image, and the encodings that were
                    not chosen
  -o, --only TEXT   only the sections with this in the title
  -c, --cases FILE  also write the result of each case, as a line of JSON
  -h, --help        show this"

structure Options where
  jobs : Option Nat := none
  verbose : Bool := false
  all : Bool := false
  only : String := ""
  cases : Option String := none
  help : Bool := false

def Options.parse (o : Options) : List String → Except String Options
  | [] => .ok o
  | "-v" :: rest | "--verbose" :: rest => { o with verbose := true }.parse rest
  | "-a" :: rest | "--all" :: rest => { o with all := true }.parse rest
  | "-h" :: rest | "--help" :: rest => { o with help := true }.parse rest
  | "-o" :: text :: rest | "--only" :: text :: rest =>
    { o with only := text }.parse rest
  | "-c" :: file :: rest | "--cases" :: file :: rest =>
    { o with cases := some file }.parse rest
  | "-j" :: n :: rest | "--jobs" :: n :: rest =>
    match n.toNat? with
    | some (n + 1) => { o with jobs := some (n + 1) }.parse rest
    | _ => .error s!"not a number of jobs: {n}"
  | arg :: _ => .error s!"not understood, or incomplete: {arg}"

structure Job where
  title : String
  /-- Which check this is for, counting all that are run. -/
  check : Nat
  /-- Which case of the check. -/
  number : Nat
  name : String
  cfg : Config
  limit : Option Nat
  case : Case

structure Result where
  job : Job
  verdict : Verdict Failure

def Verdict.states : Verdict Failure → Nat
  | .holds n | .fails _ _ n | .unfinished n => n

def Verdict.losses? : Verdict Failure → Option Nat
  | .fails losses .. => some losses
  | _ => none

/-- Roughly how long a case takes, to start the longest first, so that they
do not run alone at the end. -/
def Job.cost (j : Job) : Nat :=
  match j.case with
  | .swap .. => 0
  | .upgrade pairs =>
    let limit := match j.limit with
      | some n => n
      | none => 4
    let pages := (pairs.map fun (old, new) => old.length + new.length).sum
    (if j.cfg.sectored then 4 else 1) * (if j.cfg.assume then 4 else 1)
      * 4 ^ limit * pages * pairs.length ^ 2

/-- One line of JSON. Every name is from the tables of checks, and none needs
more than its quotes escaped. -/
def Result.json (r : Result) (ms : Nat) : String :=
  let quote (s : String) := "\"" ++ s.replace "\"" "\\\"" ++ "\""
  let images := r.job.case.images.map fun (old, new) =>
    s!"[{quote (showPages old)}, {quote (showPages new)}]"
  let direction := match r.job.case with
    | .swap _ .install => quote "install"
    | .swap _ .revert => quote "revert"
    | .upgrade .. => "null"
  let (losses, reason) := match r.verdict with
    | .holds _ => ("null", "")
    | .fails n reason _ => (toString n, reason.show)
    | .unfinished _ => ("null", "unfinished")
  let fraction := toString (1000 + ms % 1000) |>.drop 1
  "{" ++ ", ".intercalate [
    s!"\"section\": {quote r.job.title}", s!"\"check\": {quote r.job.name}",
    s!"\"case\": {r.job.number}", s!"\"images\": [{", ".intercalate images}]",
    s!"\"direction\": {direction}", s!"\"losses\": {losses}",
    s!"\"reason\": {quote reason}", s!"\"states\": {Verdict.states r.verdict}",
    s!"\"seconds\": {ms / 1000}.{fraction}"] ++ "}"

/-- Take jobs until there are none left. -/
def work (jobs : Array Job) (next : IO.Ref Nat)
    (report : Result → Nat → IO Unit) : IO (Array Result) := do
  let mut done := #[]
  for _ in jobs do
    let i ← next.modifyGet fun i => (i, i + 1)
    let some job := jobs[i]? | break
    let start ← IO.monoMsNow
    let verdict ← IO.lazyPure fun _ => job.case.run job.cfg job.limit
    let result := { job, verdict }
    report result ((← IO.monoMsNow) - start)
    done := done.push result
  return done

def runJobs (jobs : Array Job) (threads : Nat) (cases : Option String) :
    IO (Array Result) := do
  let out ← cases.mapM fun file => IO.FS.Handle.mk file .write
  let out ← Std.Mutex.new out
  let report (r : Result) (ms : Nat) : IO Unit := out.atomically do
    if let some out ← get then
      out.putStrLn (r.json ms)
      out.flush
  let next ← IO.mkRef 0
  let workers ← (List.range threads).mapM fun _ =>
    IO.asTask (work jobs next report) .dedicated
  let mut results := #[]
  for worker in workers do
    results := results ++ (← IO.ofExcept worker.get)
  return results

def padLeft (width : Nat) (s : String) : String :=
  "".pushn ' ' (width - s.length) ++ s

def padRight (width : Nat) (s : String) : String :=
  s.pushn ' ' (width - s.length)

/-- Print a line for a check. Returns whether it is as expected. -/
def showCheck (c : Check) (results : Array Result) (verbose : Bool) :
    IO Bool := do
  let mut worst : Option (Nat × Failure × Case) := none
  let mut states := 0
  let mut unfinished := false
  for r in results do
    states := states + Verdict.states r.verdict
    match r.verdict with
    | .holds _ => pure ()
    | .unfinished _ => unfinished := true
    | .fails losses reason _ =>
      if worst.all (losses < ·.1) then
        worst := some (losses, reason, r.job.case)
  let fails := worst.map (·.1)
  let survives := match fails, c.limit with
    | some 0, _ => "not even 0"
    | some (n + 1), _ => toString n
    | none, some limit => toString limit
    | none, none => "any number"
  let expected := fails == c.fails && !unfinished
  let note := if unfinished then "   UNFINISHED"
    else if expected then "" else "   UNEXPECTED"
  IO.println <| "  " ++ padRight 40 c.name ++ padLeft 12 survives
    ++ padLeft 10 (fails.elim "" toString)
    ++ padLeft 7 (toString results.size) ++ padLeft 10 (toString states)
    ++ note
  if verbose then
    if let some (_, reason, case) := worst then
      let images := case.images.map fun (old, new) =>
        s!"{showPages old} -> {showPages new}"
      IO.println s!"      {", ".intercalate images}: {reason.show}"
  return expected

def check (o : Options) : IO UInt32 := do
  let jobCount ← match o.jobs with
    | some n => pure n
    | none => pure (max 1 ((← Std.Async.System.getCPUInfo).size / 2))
  let wanted := (sections ++ if o.all then more else []).filter
    fun s => (s.title.toLower.splitOn o.only.toLower).length > 1
      || o.only.isEmpty
  let checks := wanted.flatMap fun s => s.checks.map (s.title, ·)
  let jobs := checks.zipIdx.flatMap fun ((title, c), check) =>
    c.cases.zipIdx.map fun (case, number) =>
      { title, check, number, name := c.name, cfg := c.cfg, limit := c.limit
        case : Job }
  let begin ← IO.monoMsNow
  let results ← runJobs (jobs.mergeSort (·.cost ≥ ·.cost)).toArray jobCount
    o.cases
  let mut sorted := Array.replicate checks.length #[]
  for r in results.toList.mergeSort (·.job.number ≤ ·.job.number) do
    sorted := sorted.modify r.job.check (·.push r)
  IO.println <| padRight 42 "" ++ padLeft 12 "survives"
    ++ padLeft 10 "fails at" ++ padLeft 7 "cases" ++ padLeft 10 "states"
  let mut unexpected := 0
  let mut i := 0
  for s in wanted do
    IO.println s.title
    for c in s.checks do
      unless ← showCheck c (sorted.getD i #[]) o.verbose do
        unexpected := unexpected + 1
      i := i + 1
  let seconds := ((← IO.monoMsNow) - begin + 500) / 1000
  IO.println s!"\n{jobs.length} cases in {seconds} s, {unexpected} unexpected"
  return if unexpected = 0 then 0 else 1

def main (args : List String) : IO UInt32 := do
  match ({} : Options).parse args with
  | .error message =>
    IO.eprintln s!"{message}\n\n{usage}"
    return 2
  | .ok o =>
    if o.help then
      IO.println usage
      return 0
    check o
