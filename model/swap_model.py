#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Exhaustive model of hash swap and its state marks (docs/swap.md).

Every reachable flash state is explored: power may be lost during any erase
or write, and flash that was interrupted reads as badly as the rules allow.
The search is ordered by the number of losses, so it finds the fewest that
can cause a failure, or shows that no number of them can.

A "loss" here is one that interrupts an operation.  Copying a page, erase
and write together, is one operation.  Losing power between operations
damages nothing, so it is allowed at any time and is not counted.

Run with no arguments to check everything docs/swap.md claims.  The exit
status is nonzero if any result differs from what is expected.
"""

import argparse
import itertools
import os
import sys
import time
from collections import deque
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass, field, replace

BLANK = "-"     # erased; also the contents of a blank page.  Without an
                # erase, this is a value like any other.
BAD = "#"       # reads as neither valid nor blank


# Marks that may be the last thing written in an upgrade.
LASTING = ("confirmed", "finished", "closed")


class Failure(Exception):
    """The design did something it must never do."""


# ----------------------------------------------------------------------
# Flash

@dataclass(frozen=True)
class Cell:
    """One page, or one writable unit.

    `values` is everything it may read as.  `suspect` means that an erase or
    write of it was interrupted, and that it has not been rewritten since.
    """
    values: frozenset
    suspect: bool = False
    # What an interrupted write was writing, as only that can be written
    # again.  None if an erase was interrupted, or if nothing was.
    writing: object = None


def firm(value):
    return Cell(frozenset({value}))


@dataclass(frozen=True)
class Config:
    encoding: str = "grouped"       # or "write-once", "alternating",
                                    # "sectored"
    # The assumption: interrupted flash keeps reading the way it first reads
    # until the upgrade finishes.  Otherwise it may change at every boot.
    assume: bool = False
    units: int = 2                  # units per mark, sectored only
    # Memory such as MRAM, where an erase does nothing and a write replaces
    # whatever was there.  Each mark is overwritten, as on paged flash.
    no_erase: bool = False
    # Also fail if a valid but wrong image is booted: a confirmed image is
    # reverted, a reverted one comes back, or a request is ignored.
    # Otherwise, only fail if there is nothing valid to boot.
    outcomes: bool = True
    # Rules left out, to show that they are needed.
    without: frozenset = field(default_factory=frozenset)

    def __post_init__(self):
        if self.no_erase and self.sectored:
            raise ValueError("sectored marks need an erase")

    @property
    def sectored(self):
        return self.encoding == "sectored"


class Boot:
    """The flash during one boot.

    Runs as if power were never lost, and records in `cuts` every state that
    a reset or a power loss could have left behind on the way.
    """

    def __init__(self, cfg, cells, reads, outcome):
        self.cfg = cfg
        self.cells = dict(cells)
        self.outcome = outcome
        self.cuts = []              # (losses, cells, outcome)
        self.reads = {}
        for loc, value in reads.items():
            if cfg.assume and value == BAD:
                self.cells[loc] = replace(self.cells[loc],
                                          values=frozenset({BAD}))
            else:
                self.reads[loc] = value

    def read(self, loc):
        if loc in self.reads:
            return self.reads[loc]
        (value,) = self.cells[loc].values
        return value

    def cut(self, losses, cells=None):
        self.cuts.append((losses, dict(self.cells if cells is None
                                       else cells), self.outcome))

    def set(self, loc, cell):
        self.cells[loc] = cell
        self.reads.pop(loc, None)

    def erase(self, locs):
        """Erase cells that share an erase region."""
        self.cut(0)
        used = [a for a in locs if self.cells[a] != firm(BLANK)]
        if self.cfg.assume:
            # Each cell either still reads as before, or is bad.  With many
            # cells, try none, all, each one, and all but each one.
            choices = {frozenset(), frozenset(used)}
            choices |= {frozenset({a}) for a in used}
            choices |= {frozenset(used) - {a} for a in used}
            for bad in choices:
                after = dict(self.cells)
                for a in used:
                    keep = self.cells[a].values
                    if len(keep) == 1:
                        keep = frozenset({self.read(a)})
                    after[a] = Cell(frozenset({BAD}) if a in bad else keep,
                                    True)
                self.cut(1, after)
        else:
            after = dict(self.cells)
            for a in used:
                after[a] = Cell(self.cells[a].values | {BAD}, True)
            self.cut(1, after)
        for a in locs:
            self.set(a, firm(BLANK))

    def replace(self, locs, loc, value):
        """Erase, then write one cell: a single operation."""
        if self.cfg.no_erase:
            assert locs == [loc]
            if value != BLANK or "write-blank" not in self.cfg.without:
                self.overwrite(loc, value)
            return
        self.erase(locs)
        if value != BLANK:          # a blank page is never written
            self.write(loc, value, continued=True)

    def overwrite(self, loc, value):
        """Write to memory that needs no erase, whatever it holds."""
        self.cut(0)
        old = self.cells[loc].values
        if self.cfg.assume:
            if len(old) == 1:
                old = frozenset({self.read(loc)})
            for values in (frozenset({value}), frozenset({BAD}), old):
                if str(value).startswith(LASTING) and value in values:
                    # Not rewritten, so these outlive the assumption.
                    values |= {BAD}
                self.cut(1, {**self.cells, loc: Cell(values, True)})
        else:
            self.cut(1, {**self.cells,
                         loc: Cell(old | {value, BAD}, True)})
        self.set(loc, firm(value))

    def write(self, loc, value, continued=False):
        """Write to a cell that is blank, or repeat an interrupted write.

        A repeat is not interrupted again.  Flash may allow only one, and we
        assume that a device makes some progress between losses.
        """
        cell = self.cells[loc]
        if cell.suspect and cell.writing is None:
            raise Failure(f"wrote to {loc} after an interrupted erase")
        if cell.writing not in (None, value) or not (
                cell.suspect or cell == firm(BLANK)):
            raise Failure(f"wrote different data to {loc}")
        if not continued:
            self.cut(0)
        if not cell.suspect:
            torn = [frozenset({value, BAD, BLANK})]
            if self.cfg.assume:
                torn = [frozenset({v}) for v in (value, BAD, BLANK)]
                if str(value).startswith(LASTING):
                    # Not rewritten, so this outlives the assumption.
                    torn[0] |= {BAD}
            for values in torn:
                self.cut(1, {**self.cells, loc: Cell(values, True, value)})
        self.set(loc, firm(value))


def explore(cfg, cells, boot, choices, outcome=None, max_losses=None):
    """Return (fewest losses that fail or None, reason, states)."""
    start = (tuple(sorted(cells.items())), outcome)
    best = {start: 0}
    queue = deque([(0, start)])
    while queue:
        losses, state = queue.popleft()
        if best[state] < losses:
            continue
        cells = dict(state[0])
        open_ = [a for a, c in cells.items() if len(c.values) > 1]
        for values in itertools.product(*(sorted(cells[a].values, key=str)
                                          for a in open_)):
            for choice in choices:
                run = Boot(cfg, cells, dict(zip(open_, values)), state[1])
                try:
                    boot(run, choice)
                except Failure as e:
                    return losses, str(e), len(best)
                for extra, after, result in run.cuts:
                    total = losses + extra
                    if max_losses is not None and total > max_losses:
                        continue
                    new = (tuple(sorted(after.items())), result)
                    if new not in best or total < best[new]:
                        best[new] = total
                        if extra:
                            queue.append((total, new))
                        else:
                            queue.appendleft((total, new))
    return None, "", len(best)


# ----------------------------------------------------------------------
# The swap

class Swap:
    def __init__(self, cfg, old, new):
        self.cfg, self.old, self.new = cfg, tuple(old), tuple(new)
        k = self.k = len(old)
        self.P = [("P", i) for i in range(k)]
        self.U = [("U", i) for i in range(k + 1)]
        P, U = self.P, self.U

        # Each operation is (source, destination, contents).  The new image
        # is in U[0..k-1].  The application put old[k-1] in U[k], and neither
        # direction writes U[0] or U[k].
        self.install, self.revert = [], []
        for i in reversed(range(k)):
            if i + 1 < k and new[i + 1] != old[i]:
                self.install.append((P[i], U[i + 1], old[i]))
            if old[i] != new[i]:
                self.install.append((U[i], P[i], new[i]))
        for i in range(k):
            if i > 0 and old[i - 1] != new[i]:
                self.revert.append((P[i], U[i], new[i]))
            if old[i] != new[i]:
                self.revert.append((U[i + 1], P[i], old[i]))

        for _, dest, _ in self.install + self.revert:
            assert dest not in (U[0], U[k])

        self.before = {
            "install": {**dict(zip(P, old)), **dict(zip(U, new))},
            "revert": {**dict(zip(P, new)), **dict(zip(U[1:], old))},
        }

    def flash(self, direction):
        """Contents at the start of an install or a revert."""
        if direction == "install":
            pages = {**self.before["install"], self.U[self.k]: self.old[-1]}
        else:
            pages = {**self.before["revert"], self.U[0]: self.new[0]}
        return {a: firm(v) for a, v in pages.items()}

    def run(self, boot, direction):
        """Start, or resume, from what the hashes show."""
        ops = getattr(self, direction)
        done = 0
        while done < len(ops) and boot.read(ops[done][1]) == ops[done][2]:
            done += 1
        if done and "redo" not in self.cfg.without:
            if "next-destination" in self.cfg.without:
                source, _, contents = ops[done - 1]
                redo = boot.read(source) == contents
            else:
                following = ops[done][1] if done < len(ops) else None
                redo = (following is None or boot.read(following)
                        == self.before[direction].get(following))
            if redo:
                done -= 1
        for source, dest, contents in ops[done:]:
            if boot.read(source) != contents:
                raise Failure(f"source {source} lost")
            boot.replace([dest], dest, contents)


def check_swap(cfg, old, new, direction):
    """The page swap alone, with the table and direction taken as given."""
    swap = Swap(cfg, old, new)

    def boot(run, _):
        swap.run(run, direction)
        for _, dest, contents in getattr(swap, direction):
            if run.cells[dest] != firm(contents):
                raise Failure(f"{dest} left suspect")
        run.cut(0)

    return explore(cfg, swap.flash(direction), boot, [None])


# ----------------------------------------------------------------------
# The whole upgrade

MARKS = ("requested", "started", "testing", "confirmed", "revert", "finished")
UPGRADES = 2


class Upgrade:
    """The bootloader and the application, with their state marks."""

    def __init__(self, cfg, old, new):
        self.cfg = cfg
        self.swap = swap = Swap(cfg, old, new)
        self.table = ("table", 0)
        self.count = ("upgrades", 0)    # bookkeeping, not real flash
        if cfg.encoding == "sectored":
            self.where = {m: [(m, i) for i in range(cfg.units)]
                          for m in MARKS}
            self.beside_table = [a for m in MARKS for a in self.where[m]]
        elif cfg.encoding == "grouped":
            a, b = [("mark", 0)], [("mark", 1)]
            self.where = {"started": a, "testing": a, "confirmed": a,
                          "requested": b, "revert": b, "finished": b}
        elif cfg.encoding == "write-once":
            self.where = {m: [(m, 0)] for m in MARKS}
            self.where["revert"] = self.where["confirmed"]
        else:
            a, b = [("mark", 0)], [("mark", 1)]
            self.where = {"requested": a, "started": b, "testing": a,
                          "confirmed": b, "revert": b,
                          "finished": [("finished", 0)]}

    def flash(self):
        cells = self.swap.flash("install")
        cells[self.swap.U[-1]] = firm("z")
        cells[self.table] = firm(BLANK)
        cells[self.count] = firm(0)
        for places in self.where.values():
            cells.update({a: firm(BLANK) for a in places})
        return cells

    # Marks

    def id(self, run):
        """The ID of the current upgrade, or None without a valid table."""
        value = run.read(self.table)
        return value[1] if isinstance(value, tuple) else None

    def value(self, mark, id_):
        # Values are compared as strings so that states can be sorted.
        return f"{mark}:{id_}"

    def has(self, run, mark):
        want = self.value(mark, self.id(run))
        return any(run.read(a) == want for a in self.where[mark])

    def mark(self, run, mark):
        if mark in self.cfg.without:
            return
        value = self.value(mark, self.id(run))
        places = self.where[mark]
        for a in places:
            if not self.cfg.sectored:
                run.replace([a], a, value)
            elif run.read(a) != value:
                run.write(a, value)
        if not self.has(run, mark):
            raise Failure(f"could not record {mark}")

    def complete(self, run, mark):
        """Write any units that a mark lacks, leaving the others alone."""
        if "complete" not in self.cfg.without:
            self.mark(run, mark)

    def closed(self, run):
        """Whether the upgrade is over, and nothing is left to do."""
        # Cleaning up sectored flash erases "finished" along with the table,
        # so it first records the same thing in U[0], which is free by then.
        return self.has(run, "finished") or (
            self.cfg.sectored and run.read(self.swap.U[0])
            == self.value("closed", self.id(run)))

    def wrong(self, reason):
        if self.cfg.outcomes:
            raise Failure(reason)

    # One boot

    def boot(self, run, choice):
        self.bootloader(run)
        self.start_image(run)
        self.application(run, choice)
        run.cut(0)

    def bootloader(self, run):
        has = lambda mark: self.has(run, mark)
        if self.id(run) is None:
            return
        if self.closed(run):
            if self.cfg.sectored and has("finished") and run.read(
                    self.swap.U[0]) != self.value("closed", self.id(run)):
                self.complete(run, "finished")
            if run.outcome == "started":
                # Power was lost after this was recorded.
                old = all(run.read(a) == v
                          for a, v in zip(self.swap.P, self.swap.old))
                run.outcome = "reverted" if old else "confirmed"
            return
        if has("revert") or (has("testing") and not has("confirmed")):
            if run.outcome == "confirmed":
                self.wrong("a confirmed image was reverted")
            if run.outcome == "requested":
                self.wrong("an image was reverted without being tried")
            self.mark(run, "revert")
            self.swap.run(run, "revert")
            self.mark(run, "finished")
            run.outcome = "reverted"
        elif has("confirmed"):
            # Not rewritten first, since that would put it at risk.
            if self.cfg.sectored:
                self.complete(run, "confirmed")
            self.mark(run, "finished")
            run.outcome = "confirmed"
        elif has("started") or has("requested"):
            if run.outcome in ("confirmed", "reverted"):
                self.wrong(f"a {run.outcome} upgrade was started again")
            run.outcome = "started"
            self.mark(run, "started")
            self.swap.run(run, "install")
            self.mark(run, "testing")

    def start_image(self, run):
        swap = self.swap
        if any(run.cells[a].suspect for a in swap.P):
            raise Failure("booted a suspect page")
        image = tuple(run.read(a) for a in swap.P)
        if image not in (swap.old, swap.new):
            raise Failure("booted a broken image")
        if swap.old == swap.new:
            return
        if run.outcome == "reverted" and image == swap.new:
            self.wrong("a reverted image came back")
        if run.outcome == "requested" and image == swap.old:
            self.wrong("a request was ignored")

    def application(self, run, choice):
        last = self.swap.U[-1]
        id_ = self.id(run)
        table = id_ is not None
        closed = table and self.closed(run)
        if choice == "confirm" and table and not closed \
                and self.has(run, "testing"):
            self.mark(run, "confirmed")
            run.outcome = "confirmed"
            self.mark(run, "finished")
        elif choice == "clean up" and closed:
            self.clean_up(run)
        elif choice == "request" and run.outcome in (None, "reverted"):
            if table and not closed and any(
                    self.has(run, m) for m in MARKS):
                return
            again = run.outcome == "reverted" or not run.read(self.count)
            if again and run.read(self.count) == UPGRADES:
                return
            # This is also needed if an earlier request was interrupted.
            # Without "requested", there is no evidence that the table is
            # complete, even if it is valid.
            self.clean_up(run)
            if again:
                run.cells[self.count] = firm(run.read(self.count) + 1)
            run.outcome = None
            # The download, which starts at U[0], and then the last page of
            # the old image.  The bootloader cannot write that one, as it may
            # share a sector with the table and the marks.
            for a, value in zip(self.swap.U, self.swap.new):
                run.replace([a], a, value)
            if "copy-last" not in self.cfg.without:
                old = run.read(self.swap.P[-1])
                if not self.cfg.sectored:
                    run.replace([last], last, old)
                elif old != BLANK:
                    run.write(last, old)
            # The ID is a hash of the table.  Every upgrade here has the same
            # images, so it is also the same.
            run.write(self.table, ("table", 0))
            self.mark(run, "requested")
            run.outcome = "requested"

    def clean_up(self, run):
        """Erase the table, and then the marks, so that the ID can be used
        again.  "Closed" stays until the next download replaces it."""
        first, last = self.swap.U[0], self.swap.U[-1]
        marks = list(dict.fromkeys(a for m in MARKS for a in self.where[m]))
        id_ = self.id(run)
        if self.cfg.sectored:
            # The bootloader wrote every unit of "finished".  If any is
            # gone, its erase had started, which shows that "closed" is
            # complete.  Do not put it at risk.
            if id_ is not None and "closed" not in self.cfg.without and all(
                    run.read(a) == self.value("finished", id_)
                    for a in self.where["finished"]):
                run.replace([first], first, self.value("closed", id_))
            run.erase([last, self.table] + marks)
            # The next download replaces "closed".
            return
        else:
            self.wipe(run, self.table)
        if "erase-marks" not in self.cfg.without:
            for a in marks:
                self.wipe(run, a)

    def wipe(self, run, address):
        """Erase a page that has to stop being valid."""
        if self.cfg.no_erase:
            # Erasing would leave it as it is.
            run.overwrite(address, BLANK)
        else:
            run.erase([address])


def check_upgrade(cfg, old, new, max_losses):
    upgrade = Upgrade(cfg, old, new)
    return explore(cfg, upgrade.flash(), upgrade.boot,
                   ["nothing", "request", "confirm", "clean up"],
                   max_losses=max_losses)


# ----------------------------------------------------------------------
# What is expected

def patterns(k):
    """Pairs of images, including repeated and blank pages."""
    contents = "ab" + BLANK
    if k == 2:
        contents = "abcd" + BLANK
    pages = list(itertools.product(contents, repeat=k))
    seen = set()
    for old, new in itertools.product(pages, repeat=2):
        # Skip pairs that only differ in the names of the contents.
        names = {BLANK: BLANK}
        for c in old + new:
            names.setdefault(c, "abcd"[len(names) - 1])
        pair = (tuple(names[c] for c in old), tuple(names[c] for c in new))
        if pair not in seen:
            seen.add(pair)
            yield pair


@dataclass(frozen=True)
class Check:
    """Search every case of `cfg`, up to `limit` losses (None: any number).

    `fails` is the fewest losses expected to make some case fail, or None if
    none should.
    """
    name: str
    cfg: Config
    limit: object
    fails: object = None
    swap_only: bool = False
    pages: tuple = (1, 2)

    def cases(self):
        for k in self.pages:
            for old, new in patterns(k):
                if self.swap_only:
                    for direction in ("install", "revert"):
                        yield check_swap, (self.cfg, old, new, direction)
                else:
                    yield check_upgrade, (self.cfg, old, new, self.limit)


def without(*rules, encoding="grouped", assume=False, outcomes=True,
            no_erase=False):
    return Config(encoding, assume, outcomes=outcomes, no_erase=no_erase,
                  without=frozenset(rules))


def held(encoding, units=2, outcomes=False, no_erase=False):
    return Config(encoding, True, units, no_erase, outcomes)


SECTIONS = {
    "Swap only, given the table and direction": [
        Check("no assumption", Config(), None, 2, True, (1, 2, 3)),
        Check("assumption", Config(assume=True), None, None, True,
              (1, 2, 3)),
        Check("no assumption, no erase", Config(no_erase=True), None, 2,
              True, (1, 2, 3)),
        Check("assumption, no erase", Config(assume=True, no_erase=True),
              None, None, True, (1, 2, 3)),
    ],
    "Whole upgrade, no assumption, any wrong result": [
        Check("grouped", Config(), 2, 2),
        Check("grouped, no erase", Config(no_erase=True), 2, 2),
        Check("sectored", Config("sectored"), 1),
    ],
    "Whole upgrade, assumption, any wrong result": [
        Check("grouped", Config(assume=True), None),
        Check("grouped, no erase", Config(assume=True, no_erase=True), None),
        Check("sectored, 1 page", held("sectored", outcomes=True), 3, 3,
              pages=(1,)),
        Check("sectored, 2 pages", held("sectored", outcomes=True), 2,
              pages=(2,)),
    ],
    "Controls: a rule left out, which should fail sooner": [
        Check("swap: no redo", without("redo"), 1, 1, True),
        Check("swap: no redo, no erase", without("redo", no_erase=True), 1,
              1, True),
        Check("swap: blank not written, no erase",
              without("write-blank", no_erase=True), 0, 0, True),
        Check("old marks not erased", without("erase-marks"), 0, 0),
        Check("old marks not erased, no erase",
              without("erase-marks", no_erase=True), 0, 0),
        Check("last page not copied", without("copy-last"), 0, 0),
        Check("sectored: last page not copied",
              without("copy-last", encoding="sectored"), 0, 0),
        Check('no "started"', without("started"), 1, 1),
        Check('sectored: no "closed"', without("closed",
                                               encoding="sectored"), 1, 1),
        Check("sectored: 1 unit",
              Config("sectored", assume=True, units=1), 2, 2),
        Check("sectored: marks not completed",
              without("complete", encoding="sectored", assume=True), 1, 1),
    ],
    # Compare with grouped above.
    "A rule left out, assumption, any wrong result": [
        Check("swap: redo if source valid",
              without("next-destination", assume=True), None, None, True),
        Check('no "started"', without("started", assume=True), None),
        Check('no "revert"', without("revert", assume=True), None),
    ],
    "A rule left out, no assumption, any wrong result": [
        Check('no "revert"', without("revert"), 2, 2),
    ],
}

# Encodings that were considered and not chosen, only checked with --all.
REJECTED = {
    "Not chosen, no assumption, any wrong result": [
        Check("write-once", Config("write-once"), 2, 2),
        Check("alternating", Config("alternating"), 2, 2),
    ],
    "Not chosen, assumption, nothing valid to boot": [
        Check("write-once", held("write-once"), None),
        Check("alternating", held("alternating"), 3, 3),
    ],
    "Not chosen, assumption, any wrong result": [
        Check("write-once", held("write-once", outcomes=True), 2, 2),
        Check("alternating", held("alternating", outcomes=True), 2, 2),
    ],
}


def call(job):
    index, function, args = job
    return index, args, function(*args)


def show(losses):
    if losses is None:
        return "any number"
    return "not even 0" if losses < 0 else str(losses)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("-j", "--jobs", type=int,
                        default=max(1, (os.cpu_count() or 2) // 2))
    parser.add_argument("-v", "--verbose", action="store_true",
                        help="show a failing case for each check that fails")
    parser.add_argument("-a", "--all", action="store_true",
                        help="also check the encodings that were not chosen")
    options = parser.parse_args()

    sections = {**SECTIONS, **(REJECTED if options.all else {})}
    checks = [c for section in sections.values() for c in section]
    jobs = [(i, f, a) for i, c in enumerate(checks) for f, a in c.cases()]
    # Start the longest first, so that they do not run alone at the end.
    jobs.sort(key=lambda j: (j[1] is check_upgrade, j[2][0].sectored,
                             j[2][0].units, j[2][0].assume), reverse=True)
    results = [[] for _ in checks]
    begin = time.time()
    with ProcessPoolExecutor(options.jobs) as pool:
        for i, args, result in pool.map(call, jobs):
            results[i].append((args, result))

    wrong = i = 0
    print(f"{'':42}{'survives':>12}{'fails at':>10}{'cases':>7}"
          f"{'states':>10}")
    for title, section in sections.items():
        print(title)
        for check in section:
            failures = [(r[0], r[1], a) for a, r in results[i]
                        if r[0] is not None]
            worst = min(failures, key=lambda f: f[0], default=(None,))
            fails = worst[0]
            survives = show(check.limit if fails is None else fails - 1)
            wrong += fails != check.fails
            print(f"  {check.name:40}{survives:>12}"
                  f"{'' if fails is None else fails:>10}"
                  f"{len(results[i]):>7}{sum(r[2] for _, r in results[i]):>10}"
                  f"{'' if fails == check.fails else '   UNEXPECTED'}")
            if options.verbose and fails is not None:
                _, reason, args = worst
                print(f"      {''.join(args[1])} -> {''.join(args[2])}: "
                      f"{reason}")
            i += 1
    print(f"\n{len(jobs)} cases in {time.time() - begin:.0f} s, "
          f"{wrong} unexpected")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
