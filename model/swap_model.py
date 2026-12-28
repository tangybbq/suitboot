#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Exhaustive model of hash swap and its state marks (docs/swap.md).

Every reachable flash state is explored: power may be lost during any erase
or write, and flash that was interrupted reads as badly as the rules allow.
The search is ordered by the number of losses, so it finds the fewest that
can cause a failure, or shows that no number of them can.

A "loss" here is one that interrupts an operation.  Copying a page, erase
and write together, is one operation.  Losing power between operations
damages nothing, so it is allowed at any time and is not counted.  Where an
old image is only replaced, that includes a reset after a page of the
primary slot is erased and before it is written.

An image can end part way through its last page.  What flash holds past the
end of an image is unknown, and the model fails if anything reads it.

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

# A page is two halves, with a character for each.  A page of an image is a
# string of both, or only of the first if the image ends there.
BLANK = "--"    # a blank page of an image.  It is the same as erased flash,
                # unless that cannot be read.
UNREADABLE = "."        # half of an erased page, if that cannot be read
OTHER = "hh"    # not in any image
UNKNOWN = "?"   # half of a page that is past the end of what was there
BAD = "#"       # reads as neither valid nor blank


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
    # What else it may read as once the upgrade has finished, as the
    # assumption does not hold after that.
    later: frozenset = frozenset()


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
    # Pages in the upgrade slot are encrypted, each image with its own key.
    encrypted: bool = False
    # The upgrade is not tested, and cannot be reverted.
    permanent: bool = False
    # Which page of the old image cannot be read, so that it cannot be started.
    # "All" means that none of it is known, and that it may be unstable.
    bad_old: object = None
    # Reading erased flash is an error, and a separate check finds it.
    erased_fails: bool = False
    # What is past the end of an image by chance reads as what a copy would
    # put there, but may be unstable.  Otherwise, nothing may read it.
    lucky: bool = False
    # In its test boot, the new image writes past its own end in the primary
    # slot, over the old one.  "Changed" is only something else.  "Any" can
    # also be unreadable, or be the same but unstable.
    overrun: object = None
    # Rules left out, to show that they are needed.
    without: frozenset = field(default_factory=frozenset)

    def __post_init__(self):
        if self.no_erase and self.sectored:
            raise ValueError("sectored marks need an erase")
        if self.no_erase and self.erased_fails:
            raise ValueError("nothing is erased")

    @property
    def sectored(self):
        return self.encoding == "sectored"

    @property
    def erased(self):
        """What flash holds after an erase."""
        return 2 * UNREADABLE if self.erased_fails else BLANK

    def filled(self, contents):
        """What a page holds after a copy.  The rest of it is erased.  Without
        an erase, it is overwritten."""
        return (contents + self.erased)[:2]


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

    def data(self, loc, like):
        """Read as much of a page as `like` has, which must be within what was
        put there."""
        found = self.read(loc)
        if found == BAD:
            return BAD
        found = found[:len(like)]
        if UNKNOWN in found and not self.cfg.lucky:
            raise Failure(f"read {loc} past the end of an image")
        return BAD if UNREADABLE in found else found

    def holds(self, loc, contents):
        return self.data(loc, contents) == contents

    def is_erased(self, loc):
        """Whether flash looks erased, though it may not be stable."""
        if self.cfg.erased_fails and "erased-check" in self.cfg.without:
            return False        # it cannot be read
        return self.read(loc) == self.cfg.erased

    def end_assumption(self):
        """Let interrupted flash change after this boot."""
        for loc, cell in list(self.cells.items()):
            if cell.later:
                self.reads[loc] = self.read(loc)
                self.cells[loc] = replace(cell, later=frozenset(),
                                          values=cell.values | cell.later)

    def cut(self, losses, cells=None):
        self.cuts.append((losses, dict(self.cells if cells is None
                                       else cells), self.outcome))

    def set(self, loc, cell):
        self.cells[loc] = cell
        self.reads.pop(loc, None)

    def erase(self, locs):
        """Erase cells that share an erase region."""
        self.cut(0)
        erased = firm(self.cfg.erased)
        used = [a for a in locs if self.cells[a] != erased]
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
                                    True, later=keep | {BAD}
                                    | self.cells[a].later)
                self.cut(1, after)
        else:
            after = dict(self.cells)
            for a in used:
                after[a] = Cell(self.cells[a].values | {BAD}, True)
            self.cut(1, after)
        for a in locs:
            self.set(a, erased)

    def replace(self, locs, loc, value, gap=False):
        """Erase, then write one cell: a single operation.

        With `gap`, a reset between the two is allowed as well, and is not
        counted.
        """
        if self.cfg.no_erase:
            assert locs == [loc]
            if value != BLANK or "write-blank" not in self.cfg.without:
                self.overwrite(loc, value)
            return
        self.erase(locs)
        if self.must_write(value):
            self.write(loc, value, continued=not gap)

    def must_write(self, value):
        """A blank page is not written, if erased flash can be read."""
        return value != self.cfg.erased and (
            value != BLANK or "write-blank" not in self.cfg.without)

    def overwrite(self, loc, value):
        """Write to memory that needs no erase, whatever it holds."""
        self.cut(0)
        old = self.cells[loc].values
        if self.cfg.assume:
            if len(old) == 1:
                old = frozenset({self.read(loc)})
            for values in (frozenset({value}), frozenset({BAD}), old):
                self.cut(1, {**self.cells, loc: Cell(
                    values, True, later=old | {value, BAD}
                    | self.cells[loc].later)})
        else:
            self.cut(1, {**self.cells,
                         loc: Cell(old | {value, BAD}, True)})
        self.set(loc, firm(value))

    def repeat(self, loc, value):
        """Write to a cell again that may have been written before.

        Flash may only allow this once, so as in write(), a repeat is not
        interrupted.
        """
        if self.cells[loc] != firm(value):
            self.write(loc, value)

    def write(self, loc, value, continued=False):
        """Write to a cell that is blank, or repeat an interrupted write.

        A repeat is not interrupted again.  Flash may allow only one, and we
        assume that a device makes some progress between losses.
        """
        cell = self.cells[loc]
        if cell.suspect and cell.writing is None:
            raise Failure(f"wrote to {loc} after an interrupted erase")
        if cell.writing not in (None, value) or not (
                cell.suspect or cell == firm(self.cfg.erased)):
            raise Failure(f"wrote different data to {loc}")
        if not continued:
            self.cut(0)
        if not cell.suspect:
            anything = frozenset({value, BAD, self.cfg.erased})
            torn, later = [anything], frozenset()
            if self.cfg.assume:
                torn, later = [frozenset({v}) for v in anything], anything
            for values in torn:
                self.cut(1, {**self.cells,
                             loc: Cell(values, True, value, later)})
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

@dataclass(frozen=True)
class Copy:
    """One page to copy.  Only as much of either page is read as the image has
    there."""
    source: tuple
    contents: str       # in the source
    dest: tuple
    before: object      # in the destination, or None if that is unknown
    after: str


class Swap:
    """The swap of one pair of slots.

    The bootloader knows what a page of either image looks like in each slot.
    In the upgrade slot that depends on the image and the page as well, if it
    is encrypted.  An encrypted page is never blank.
    """

    def __init__(self, cfg, old, new, pair=0):
        k = self.k = max(len(old), len(new))
        if "lengths" in cfg.without:
            # Both images count as having every page, in full.
            old, new = ([(v + 2 * UNKNOWN)[:2] for v in image]
                        + [2 * UNKNOWN] * (k - len(image))
                        for image in (old, new))
        self.cfg, self.old, self.new = cfg, tuple(old), tuple(new)
        self.P = [(f"P{pair}", i) for i in range(k)]
        self.U = [(f"U{pair}", i) for i in range(k + 1)]
        P, U = self.P, self.U
        olds, news = len(old), len(new)
        old_in_U = self.old_in_U = [self.in_U("old", i) for i in range(olds)]
        new_in_U = self.new_in_U = [self.in_U("new", i) for i in range(news)]

        # The new image starts at U[0], and the old one is moved to U[1].
        #
        # Copies that do not overwrite any of either image are made in advance.
        # They are past the end of the new image in the upgrade slot, or of the
        # old one in the primary slot.
        self.advance = [Copy(P[i], old[i], U[i + 1], None, old_in_U[i])
                        for i in range(news - 1, olds)]
        self.advance += [Copy(U[i], new_in_U[i], P[i], None, new[i])
                         for i in range(olds, news)]
        if "longer" in cfg.without and news > olds:
            self.advance.append(Copy(P[olds - 1], old[-1], U[olds], None,
                                     old_in_U[-1]))

        # The rest overwrite one image with the other.  A copy is left out if
        # its destination has the same already, and is as long.  An application
        # could not tell if the slots are encrypted.
        def changes(copy):
            if "leave-out" in cfg.without:
                return True
            if "same-length" in cfg.without:
                return cfg.filled(copy.before) != cfg.filled(copy.after)
            return copy.before != copy.after

        self.install, self.revert = [], []
        for i in reversed(range(min(olds, news))):
            if i + 1 < news:
                self.install.append(Copy(P[i], old[i], U[i + 1],
                                         new_in_U[i + 1], old_in_U[i]))
            self.install.append(Copy(U[i], new_in_U[i], P[i], old[i], new[i]))
        for i in range(news):
            if 0 < i <= olds:
                self.revert.append(Copy(P[i], new[i], U[i], old_in_U[i - 1],
                                        new_in_U[i]))
            if i < olds:
                self.revert.append(Copy(U[i + 1], old_in_U[i], P[i], new[i],
                                        old[i]))
        self.install = [c for c in self.install if changes(c)]
        self.revert = [c for c in self.revert if changes(c)]
        for copy in self.install + self.revert:
            assert copy.dest not in (U[0], U[k])

        # The new image may have written past its own end, over what the swap
        # left of a longer old one.  A revert copies that again, every time.
        # What was there is unknown, so it shows nothing about the swap.
        self.repair = [Copy(U[i + 1], old_in_U[i], P[i], None, old[i])
                       for i in range(news, olds)]
        if "repair-last" in cfg.without:
            self.revert += self.repair
            self.repair = []

        if "advance" in cfg.without:
            self.install = self.advance[::-1] + self.install
            self.advance = []

    def in_U(self, image, page):
        """How a page of an image reads in the upgrade slot."""
        contents = getattr(self, image)[page]
        if not self.cfg.encrypted:
            return contents
        return len(contents) * chr(ord("A" if image == "old" else "N") + page)

    def delivered(self):
        """Both slots before an upgrade.  What is past the end of an image is
        unknown."""
        cells = {a: 2 * UNKNOWN for a in self.P + self.U}
        cells.update(zip(self.P, self.old))
        cells.update(zip(self.U, self.new_in_U))
        found = {}
        for a, contents in cells.items():
            value = (contents + UNKNOWN)[:2]
            if self.cfg.lucky and UNKNOWN in value:
                # As it would be after the copy, if that can be.
                known = value.rstrip(UNKNOWN)
                value = next((self.cfg.filled(c.after)
                              for c in self.advance + self.install
                              if c.dest == a and c.after.startswith(known)),
                             value)
            found[a] = Cell(frozenset({value}), UNKNOWN in contents)
        return found

    def flash(self, direction):
        """Contents at the start of an install or a revert."""
        cells = self.delivered()
        for copy in self.advance + (self.install if direction == "revert"
                                    else []):
            cells[copy.dest] = firm(self.cfg.filled(copy.after))
        if direction == "revert" and self.cfg.overrun:
            for i in range(len(self.new), len(self.old)):
                cells[self.P[i]] = Cell(
                    cells[self.P[i]].values | {OTHER, BAD, self.cfg.erased},
                    True)
            last = len(self.new) - 1
            if len(self.new[last]) == 1:
                cells[self.P[last]] = firm(self.new[last] + UNKNOWN)
        return cells

    def has_begun(self, boot, copy):
        """Whether the destination shows that a copy had started.  That is so
        if it no longer has its old contents."""
        if copy.before is None:
            if "unknown-begun" in self.cfg.without:
                return True
            return "unknown-done" in self.cfg.without \
                and boot.holds(copy.dest, copy.after)
        return not boot.holds(copy.dest, copy.before)

    def is_untouched(self, boot):
        """Whether both images are still as they were before an install."""
        copies = self.install
        if "look-at-all" in self.cfg.without:
            copies = copies[:1]
        return not any(self.has_begun(boot, c) for c in copies)

    def resume_at(self, boot, copies):
        """Find the last copy that had started.  Those before it are complete,
        but it may not be, even if it looks like it."""
        if "old-contents" in self.cfg.without:
            return self.resume_at_first_wrong(boot, copies)
        begun = [n for n, c in enumerate(copies) if self.has_begun(boot, c)]
        if not begun:
            return 0
        last = copies[begun[-1]]
        if "redo" in self.cfg.without and boot.holds(last.dest, last.after):
            return begun[-1] + 1
        return begun[-1]

    def resume_at_first_wrong(self, boot, copies):
        """What this did before: stop at the first destination that does not
        look complete, and decide whether to do the copy before it again."""
        done = 0
        while done < len(copies) and boot.holds(copies[done].dest,
                                                copies[done].after):
            done += 1
        if done == 0 or (done < len(copies)
                         and self.has_begun(boot, copies[done])):
            return done
        return done - 1

    def run(self, boot, direction):
        """Start, or resume, from what the hashes show."""
        copies = getattr(self, direction)
        left = copies[self.resume_at(boot, copies):]
        if direction == "revert" and "repair" not in self.cfg.without:
            left = left + [
                copy for copy in self.repair
                if "repair-always" not in self.cfg.without
                or not boot.holds(copy.dest, copy.after)]
        for copy in left:
            if not boot.holds(copy.source, copy.contents):
                raise Failure(f"source {copy.source} lost")
            boot.replace([copy.dest], copy.dest, self.cfg.filled(copy.after))


def check_swap(cfg, old, new, direction):
    """The page swap alone, with the table and direction taken as given."""
    swap = Swap(cfg, old, new)
    images = {"install": (swap.new, swap.old_in_U, 1),
              "revert": (swap.old, swap.new_in_U, 0)}
    primary, upgrade, offset = images[direction]
    result = list(zip(swap.P, primary)) + list(zip(swap.U[offset:], upgrade))

    def boot(run, _):
        swap.run(run, direction)
        for a, contents in result:
            if run.cells[a].suspect:
                raise Failure(f"{a} left suspect")
            if not run.holds(a, contents):
                raise Failure(f"{a} is wrong")
        run.cut(0)

    return explore(cfg, swap.flash(direction), boot, [None])


# ----------------------------------------------------------------------
# The whole upgrade

MARKS = ("requested", "started", "testing", "confirmed", "revert", "finished",
         "replacing")
UPGRADES = 2


class Upgrade:
    """The bootloader and the application, with their state marks.

    `pairs` has the old and new image of each pair of slots.  They are
    upgraded together.  There is one set of marks, which is in the first
    upgrade slot, and a table in each.
    """

    def __init__(self, cfg, pairs):
        self.cfg = cfg
        self.swaps = [Swap(cfg, old, new, i)
                      for i, (old, new) in enumerate(pairs)]
        self.first = self.swaps[0].U[0]
        self.tables = [("table", i) for i in range(len(pairs))]
        self.count = ("upgrades", 0)    # bookkeeping, not real flash
        self.ended = ("upgrades", 1)
        self.both = None        # another place for "finished"
        if cfg.encoding == "sectored":
            self.where = {m: [(m, i) for i in range(cfg.units)]
                          for m in MARKS}
        elif cfg.encoding == "grouped":
            a, b = [("mark", 0)], [("mark", 1)]
            if "finish-both" not in cfg.without:
                self.both = a[0]
            self.where = {"started": a, "testing": a, "confirmed": a,
                          "replacing": a,
                          "requested": b, "revert": b, "finished": b}
        elif cfg.encoding == "write-once":
            self.where = {m: [(m, 0)] for m in MARKS}
            self.where["revert"] = self.where["confirmed"]
            self.where["replacing"] = self.where["started"]
        else:
            a, b = [("mark", 0)], [("mark", 1)]
            self.where = {"requested": a, "started": b, "testing": a,
                          "replacing": b,
                          "confirmed": b, "revert": b,
                          "finished": [("finished", 0)]}

    def flash(self):
        cells = {self.count: firm(0), self.ended: firm(False)}
        for swap, table in zip(self.swaps, self.tables):
            cells.update(swap.delivered())
            if self.cfg.bad_old in ("first", "last"):
                bad = 0 if self.cfg.bad_old == "first" else len(swap.old) - 1
                cells[swap.P[bad]] = firm(BAD)
            elif self.cfg.bad_old:
                cells.update({a: Cell(cells[a].values | {BAD, self.cfg.erased},
                                      True)
                              for a, _ in zip(swap.P, swap.old)})
            cells[table] = firm(self.cfg.erased)
        for places in self.where.values():
            cells.update({a: firm(self.cfg.erased) for a in places})
        return cells

    # Marks.  They mean the same in every upgrade, so old ones always count.

    def has(self, run, mark):
        return any(run.read(a) == mark for a in self.where[mark])

    def mark(self, run, mark):
        if mark in self.cfg.without:
            return
        for a in self.where[mark]:
            if not self.cfg.sectored:
                run.replace([a], a, mark)
            elif run.read(a) != mark:
                run.write(a, mark)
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
            self.cfg.sectored and run.read(self.first) == "closed") or (
            self.both is not None and run.read(self.both) == "finished")

    def finish(self, run):
        """Write "finished", and then also replace what is on the other page.

        If the last write to that was interrupted, it could later read as the
        mark before it.  By then, nothing would be left to contradict it.
        """
        self.mark(run, "finished")
        if self.both:
            run.replace([self.both], self.both, "finished")
        self.end(run)

    def end(self, run):
        """The upgrade has finished."""
        if not run.read(self.ended):
            run.cells[self.ended] = firm(True)
            run.end_assumption()

    def has_tables(self, run):
        return all(str(run.read(a)).startswith("table") for a in self.tables)

    def is_new(self, run):
        return all(run.holds(a, v) for swap in self.swaps
                   for a, v in zip(swap.P, swap.new))

    def is_old(self, run):
        return all(run.holds(a, v) for swap in self.swaps
                   for a, v in zip(swap.P, swap.old))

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
        if self.is_in_doubt(run):
            self.replace_old(run)
            return
        if self.closed(run):
            if self.cfg.sectored and has("finished") \
                    and run.read(self.first) != "closed":
                self.complete(run, "finished")
            if self.both and run.read(self.both) != "finished":
                # The first may only look complete.  The other page still
                # shows the same, so write both again, in order.
                if "first-again" not in self.cfg.without:
                    self.mark(run, "finished")
                run.replace([self.both], self.both, "finished")
            self.end(run)
            if run.outcome == "requested":
                # Only replacing the old image ends without a swap.
                run.outcome = "confirmed"
            if run.outcome == "started":
                # Power was lost after this was recorded.
                was_reverted = self.is_old(run) and not self.cfg.permanent
                run.outcome = "reverted" if was_reverted else "confirmed"
            return
        if has("replacing") or (
                self.both and any(run.read(a) == "replacing"
                                  for a in self.where["requested"])):
            self.replace_old(run)
        elif has("revert") or (has("testing") and not has("confirmed")):
            if not self.has_tables(run):
                raise Failure("no table for a revert")
            if run.outcome == "confirmed":
                self.wrong("a confirmed image was reverted")
            if run.outcome == "requested":
                self.wrong("an image was reverted without being tried")
            # Authenticate the old image, before anything is written.  Only
            # what the swap does not move is checked here.  It is read from
            # where it is copied from.
            for swap in self.swaps:
                for copy in swap.repair:
                    place, contents = (copy.dest, copy.after) \
                        if "check-source" in self.cfg.without \
                        else (copy.source, copy.contents)
                    if not run.holds(place, contents):
                        raise Failure("refused to revert")
            self.mark(run, "revert")
            for swap in self.swaps:
                swap.run(run, "revert")
            self.finish(run)
            run.outcome = "reverted"
        elif has("confirmed"):
            # Not rewritten first, since that would put it at risk.
            if self.cfg.sectored:
                self.complete(run, "confirmed")
            self.finish(run)
            run.outcome = "confirmed"
        elif has("started") or has("requested"):
            # A permanent install may be resumed after it completed, as
            # nothing else shows that it had.  start_image() checks the result.
            if run.outcome == "reverted" or (
                    run.outcome == "confirmed" and not self.cfg.permanent):
                self.wrong(f"a {run.outcome} upgrade was started again")
            if not has("started") and self.is_unprepared(run):
                if not self.is_old(run) or self.cfg.bad_old == "all":
                    self.replace_old(run)
                    return
                self.prepare(run)
            if not self.has_tables(run):
                raise Failure("no table for an install")
            if not self.cfg.sectored and not has("requested") \
                    and "request-again" not in self.cfg.without:
                # "Finished" was to replace it.  "Started" is all that is
                # left, so do not put it at risk yet.
                self.mark(run, "requested")
            self.mark(run, "started")
            if run.outcome != "confirmed":
                run.outcome = "started"
            for swap in self.swaps:
                swap.run(run, "install")
            if self.cfg.permanent:
                self.finish(run)
                run.outcome = "confirmed"
            else:
                self.mark(run, "testing")

    def is_in_doubt(self, run):
        """Whether "finished" may be from before an old image was replaced again.

        A unit of it can read as blank in a boot that then copies the image
        again, and be there in the next.  The second unit is only written
        once there was a complete copy, so both are enough.
        """
        return self.cfg.sectored and self.has(run, "replacing") \
            and self.has(run, "finished") \
            and run.read(self.first) != "closed" \
            and "check-copy" not in self.cfg.without \
            and any(run.read(a) != "finished" for a in self.where["finished"])

    def replace_old(self, run):
        """Copy the new image, if there is no old one to go back to.

        It stays whole in the upgrade slot, so this can always start again.
        The mark shows that it has to, whatever is in the primary slot.  That
        can look like the new image, or even like the old one, if this
        happens to repair it.
        """
        pages = [(p, u, v, w) for swap in self.swaps
                 for p, u, v, w in zip(swap.P, swap.U, swap.new,
                                       swap.new_in_U)]
        if not all(run.holds(u, w) for p, u, v, w in pages):
            raise Failure("no whole image to copy")
        if self.cfg.sectored:
            if not all(map(run.is_erased, self.where["finished"])) \
                    and (self.is_new(run)
                         or "check-copy" in self.cfg.without):
                # The copy was complete before this was written, and was not
                # started again in a boot that did not see it.
                self.finish(run)
                run.outcome = "confirmed"
                return
            if "replacing" not in self.cfg.without:
                self.mark(run, "replacing")
        elif "replacing" not in self.cfg.without:
            # It goes on both pages, so that one is always left while the
            # other is written.  Either may only look complete, so write both
            # on every boot, starting with one that is not there.
            pair = [self.where["replacing"][0], self.where["requested"][0]]
            if run.read(pair[0]) == "replacing":
                pair.reverse()
            if "replacing-both" in self.cfg.without:
                pair = pair[:1] if pair[0] == self.where["replacing"][0] \
                    else pair[1:]
            for a in pair:
                run.replace([a], a, "replacing")
        for p, u, v, w in pages:
            run.replace([p], p, self.cfg.filled(v), gap=True)
        self.finish(run)
        run.outcome = "confirmed"

    def is_unprepared(self, run):
        """Whether to prepare a swap, given that "started" is not there.

        It may only have been lost, if another mark was to replace it.  The
        pages may then have been swapped, and the tables must be left alone.
        """
        if "look-first" in self.cfg.without:
            return True
        return not self.has_tables(run) or all(
            swap.is_untouched(run) for swap in self.swaps)

    def prepare(self, run):
        """Make the copies that overwrite nothing, and write the table, for
        each pair.

        This needs both images as they were, so it can be repeated until
        "started" is written.  Something that is not blank shows that what
        comes before it is complete.  That only works for what cleaning up
        erased.  Among the copies, that is only one that shares a sector with
        the table.
        """
        steps = [(copy.dest, copy) for swap in self.swaps
                 for copy in swap.advance]
        if "copy-last" in self.cfg.without:
            steps = []
        steps += [(table, None) for table in self.tables]
        shared = self.tables + self.where["started"]
        if self.cfg.sectored:
            shared = shared + [swap.U[-1] for swap in self.swaps]
        order = [loc for loc, _ in steps] + self.where["started"]
        for n, (loc, copy) in enumerate(steps):
            # Pages of their own can have old copies, and paged flash can have
            # old marks as well.  Those are just written again.
            later = [a for a in order[n + 1:] if a in shared] \
                if self.cfg.sectored else []
            if "stale-copies" in self.cfg.without:
                later = order[n + 1:]
            if not all(map(run.is_erased, later)):
                continue
            if copy is None:
                swap = self.swaps[loc[1]]
                if not all(run.holds(a, v) for a, v in
                           [*zip(swap.P, swap.old),
                            *zip(swap.U, swap.new_in_U)]):
                    raise Failure("made a table from the wrong pages")
                contents = "table"
            else:
                if not run.holds(copy.source, copy.contents):
                    raise Failure("copied the wrong page")
                contents = self.cfg.filled(copy.after)
            if self.cfg.sectored and loc in shared:
                # It shares a sector with "requested", so this cannot erase.
                if run.must_write(contents) and (
                        contents != BLANK
                        or "blank-copy" not in self.cfg.without):
                    run.repeat(loc, contents)
            else:
                run.replace([loc], loc, contents)

    def start_image(self, run):
        if self.cfg.bad_old and run.outcome in (None, "reverted"):
            return      # nothing was asked for, so this is as it was
        images = [[(a, v) for swap in self.swaps
                   for a, v in zip(swap.P, getattr(swap, image))]
                  for image in ("old", "new")]
        # Whatever is past the end of an image does not matter.  This only
        # looks at the result, so it can see that.
        old, new = [all(run.read(a)[:len(v)] == v for a, v in image)
                    for image in images]
        if not old and not new:
            raise Failure("booted a broken image")
        # Both can only seem to be there if one is the start of the other.  A
        # real image says how long it is, so take the one that should be.
        is_new = new and not (old and run.outcome in (None, "reverted"))
        if any(run.cells[a].suspect or any(
                value[:len(v)] != v
                for value in run.cells[a].values | run.cells[a].later)
               for a, v in images[is_new]):
            raise Failure("booted a suspect page")
        if old and new:
            return
        if run.outcome == "reverted" and new:
            self.wrong("a reverted image came back")
        if run.outcome in ("requested", "confirmed") and old:
            self.wrong("a request was ignored")

    def application(self, run, choice):
        # This never reads a table, as it may not be able to use one.
        if choice in ("overrun", "overrun, confirm"):
            if self.closed(run) or not self.has(run, "testing"):
                return
            self.overrun(run, choice)
            if choice == "overrun, confirm":
                choice = "confirm"
        if choice == "confirm" and not self.closed(run) \
                and self.has(run, "testing"):
            self.mark(run, "confirmed")
            run.outcome = "confirmed"
            self.finish(run)
        elif choice == "clean up" and self.closed(run):
            self.clean_up(run)
        elif choice == "request" and run.outcome in (None, "reverted"):
            if not self.closed(run) and any(
                    self.has(run, m) for m in MARKS):
                return
            again = run.outcome == "reverted" or not run.read(self.count)
            if again and run.read(self.count) == UPGRADES:
                return
            # This is also needed if an earlier request was interrupted.
            self.clean_up(run)
            if again:
                run.cells[self.count] = firm(run.read(self.count) + 1)
            run.outcome = None
            run.cells[self.ended] = firm(False)
            for swap in self.swaps:
                for a, value in zip(swap.U, swap.new_in_U):
                    # Nothing says what a tool leaves after the end.
                    run.replace([a], a, (value + UNKNOWN)[:2])
            self.mark(run, "requested")
            run.outcome = "requested"

    def overrun(self, run, choice):
        """Write past the end of the new image, in its primary slot.

        Without a confirm there is a reset after it.  Each page can then have
        been left alone, or be any of what is possible.  That is not a loss,
        as nothing says how the application writes there."""
        possible = []
        for swap in self.swaps:
            last = len(swap.new) - 1
            if len(swap.new[last]) == 1:
                # The rest of the last page can match what the old image had
                # there, or not.  The new image's part of it is not touched.
                first = swap.new[last]
                values = [first + UNREADABLE, 2 * first, first + BLANK[1]]
                cells = [firm(values[0])]
                if self.cfg.overrun == "any":
                    cells = [firm(v) for v in values]
                    cells += [Cell(frozenset({v}), later=frozenset(values))
                              for v in values] if self.cfg.assume \
                        else [Cell(frozenset(values))]
                possible.append((swap.P[last], cells))
            # This does not use the list of repairs, as a page that is missing
            # there would then never be damaged.
            for loc in swap.P[len(swap.new):len(swap.old)]:
                cells = [firm(OTHER)]
                if self.cfg.overrun == "any":
                    here = frozenset({run.read(loc)})
                    either = here | {BAD}
                    cells = [Cell(frozenset({BAD}), True), firm(OTHER),
                             firm(self.cfg.erased),
                             Cell(here, True, later=either)
                             if self.cfg.assume else Cell(either, True)]
                possible.append((loc, cells))
        if choice == "overrun, confirm":
            for loc, cells in possible:
                run.set(loc, cells[0])
            return
        for cells in itertools.product(*([run.cells[loc], *cells]
                                         for loc, cells in possible)):
            run.cut(0, {**run.cells,
                        **{loc: c for (loc, _), c in zip(possible, cells)}})

    def clean_up(self, run):
        """Remove the marks, so that they do not count in the next upgrade.
        "Closed" stays until the next download replaces it."""
        if self.cfg.sectored:
            # Everything here was complete.  If any of it is gone, the erase
            # had started, which shows that "closed" is complete.  Do not put
            # it at risk.  "Requested" may never have been complete.
            all_ = lambda mark: all(run.read(a) == mark
                                    for a in self.where[mark])
            if "closed" not in self.cfg.without and all_("finished") and (
                    all_("requested") or run.read(self.first) != "closed"):
                run.replace([self.first], self.first, "closed")
            # The slot with the marks is the first, as "requested" may have
            # been interrupted, and could still count later.
            slots = list(zip(self.swaps, self.tables))
            if "marks-first" in self.cfg.without:
                slots.reverse()
            for swap, table in slots:
                marks = [a for m in MARKS for a in self.where[m]]
                run.erase([swap.U[-1], table]
                          + (marks if table == self.tables[0] else []))
            return
        finished = self.where["finished"][0]
        others = [a for a in dict.fromkeys(a for m in MARKS
                                           for a in self.where[m])
                  if a != finished]
        if self.closed(run):
            # "Finished" has to outlast every other mark.  The second one may
            # have been interrupted.  The first still counts until it is
            # rewritten, and is then no longer needed.
            if self.both:
                if "finish-again" not in self.cfg.without:
                    run.replace([self.both], self.both, "finished")
                order = [finished] + self.tables + [self.both]
            else:
                order = others + self.tables + [finished]
        else:
            # An interrupted "requested" could still count later, so it has
            # to go before anything that it needs.
            order = [finished] + others + self.tables
            if "marks-first" in self.cfg.without:
                order = others + self.tables + [finished]
        if "erase-marks" in self.cfg.without:
            order = self.tables
        for a in order:
            self.wipe(run, a)

    def wipe(self, run, address):
        """Erase a page that has to stop being valid."""
        if self.cfg.no_erase:
            # Erasing would leave it as it is.
            run.overwrite(address, self.cfg.erased)
        else:
            run.erase([address])


def check_upgrade(cfg, pairs, max_losses):
    upgrade = Upgrade(cfg, pairs)
    return explore(cfg, upgrade.flash(), upgrade.boot,
                   ["nothing", "request", "confirm", "clean up"]
                   + (["overrun", "overrun, confirm"] if cfg.overrun else []),
                   max_losses=max_losses)


# ----------------------------------------------------------------------
# What is expected

def patterns(olds, news, short=False):
    """Pairs of images with these numbers of pages, including repeated and
    blank pages.

    With `short`, at least one of them ends part way through its last page.
    The pages that share a place with that may then also have the same first
    half, and a blank second one.
    """
    letters = "abcd" if not short and olds + news in (3, 4) else "ab"
    full = [2 * c for c in letters] + [BLANK]
    halves = [*letters, BLANK[0]]
    more = full + [c + BLANK[1] for c in letters]
    seen = set()
    for short_old, short_new in ((True, False), (False, True), (True, True)) \
            if short else ((False, False),):
        old, new = [full] * olds, [full] * news
        if short_old:
            new = [more if i in (olds - 1, olds) else full
                   for i in range(news)]
        if short_new:
            old = [more if i in (news - 2, news - 1) else full
                   for i in range(olds)]
        if short_old:
            old = old[:-1] + [halves]
        if short_new:
            new = new[:-1] + [halves]
        for pages in itertools.product(*old, *new):
            # Skip pairs that only differ in the names of the contents.
            names = {BLANK[0]: BLANK[0]}
            for c in "".join(pages):
                if c not in names:
                    names[c] = letters[len(names) - 1]
            pages = tuple("".join(names[c] for c in page) for page in pages)
            if pages not in seen:
                seen.add(pages)
                yield pages[:olds], pages[olds:]


def few(olds, news):
    """Some of these for larger images, with each way for the last pages to be
    short: every page different, all the same, and only the first different."""
    different = "abcdef"[:olds + news]
    for letters in (different, "a" * (olds + news),
                    "acd"[:olds] + "bcd"[:news]):
        pages = tuple(2 * c for c in letters)
        old, new = pages[:olds], pages[olds:]
        for short_old, short_new in itertools.product((False, True),
                                                      repeat=2):
            yield (old[:-1] + (old[-1][:1],) if short_old else old,
                   new[:-1] + (new[-1][:1],) if short_new else new)


# Numbers of pages, of the old and the new image.
ONE = ((1, 1),)
UP_TO_2 = tuple(itertools.product((1, 2), repeat=2))
UP_TO_3 = tuple(itertools.product((1, 2, 3), repeat=2))
UNEQUAL = ((1, 2), (2, 1))
LONGER = ((1, 3),)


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
    sizes: tuple = UP_TO_2
    pairs: int = 1
    # Which images: of whole "pages", "short" ones as well, or a "few" of both.
    # "Different" is one with whole pages that are all different.
    images: str = "pages"

    def patterns(self):
        for size in self.sizes:
            if self.images == "few":
                yield from few(*size)
            elif self.images == "different":
                yield next(few(*size))
            else:
                yield from patterns(*size)
                if self.images == "short":
                    yield from patterns(*size, short=True)

    def cases(self):
        if self.swap_only:
            for old, new in self.patterns():
                for direction in ("install", "revert"):
                    yield check_swap, (self.cfg, old, new, direction)
        else:
            for pairs in itertools.product(self.patterns(),
                                           repeat=self.pairs):
                yield check_upgrade, (self.cfg, pairs, self.limit)


def swap(name, cfg, fails=None, sizes=UP_TO_2, images="short"):
    return Check(name, cfg, None, fails, True, sizes, images=images)


def few_of_3(name, cfg, limit, fails=None, sizes=UP_TO_3):
    return Check(name, cfg, limit, fails, sizes=sizes, images="few")


def without(*rules, encoding="grouped", assume=False, **options):
    return Config(encoding, assume, without=frozenset(rules), **options)


def held(encoding, units=2, outcomes=False, no_erase=False):
    return Config(encoding, True, units, no_erase, outcomes)


SECTIONS = {
    "Swap only, given the table and direction": [
        swap("no assumption", Config(), 2, UP_TO_3),
        swap("assumption", Config(assume=True), None, UP_TO_3),
        swap("no assumption, no erase", Config(no_erase=True), 2, UP_TO_3),
        swap("assumption, no erase", Config(assume=True, no_erase=True),
             None, UP_TO_3),
        swap("no assumption, erased fails", Config(erased_fails=True), 2),
        swap("assumption, erased fails",
             Config(assume=True, erased_fails=True)),
        swap("no assumption, lucky", Config(lucky=True), 2),
        swap("assumption, lucky", Config(assume=True, lucky=True)),
    ],
    "Whole upgrade, no assumption, any wrong result": [
        Check("grouped", Config(), 2, 2),
        Check("grouped, no erase", Config(no_erase=True), 2, 2),
        Check("sectored", Config("sectored"), 1),
    ],
    "Whole upgrade, assumption, any wrong result": [
        Check("grouped", Config(assume=True), None),
        Check("grouped, no erase", Config(assume=True, no_erase=True), 3, 3),
        Check("sectored, 1 page", held("sectored", outcomes=True), 3, 3,
              sizes=ONE),
        Check("sectored, up to 2 pages", held("sectored", outcomes=True), 2),
    ],
    "Up to 3 pages, some short, any wrong result": [
        few_of_3("grouped", Config(), 1),
        few_of_3("grouped, assumption", Config(assume=True), None),
        few_of_3("grouped, no erase", Config(no_erase=True), 1),
        few_of_3("sectored", Config("sectored"), 1),
        few_of_3("grouped, lucky", Config(lucky=True), 1),
        few_of_3("sectored, lucky", Config("sectored", lucky=True), 1),
        few_of_3("grouped, erased fails", Config(erased_fails=True), 1),
        few_of_3("sectored, erased fails",
                 Config("sectored", erased_fails=True), 1),
        *(few_of_3(f"last of old is bad{name}",
                   Config(encoding, bad_old="last", **options), 1)
          for name, encoding, options in (
              ("", "grouped", {}),
              (", no erase", "grouped", {"no_erase": True}),
              (", sectored", "sectored", {}),
              (", erased fails", "grouped", {"erased_fails": True}),
              (", both", "sectored", {"erased_fails": True}))),
        few_of_3("last of old is bad, assumption",
                 Config(assume=True, bad_old="last"), None,
                 sizes=((1, 3), (3, 1))),
    ],
    "The new image writes past its end, any wrong result": [
        swap("swap, no assumption", Config(overrun="any"), 2, UP_TO_3),
        swap("swap, assumption", Config(assume=True, overrun="any"), None,
             UP_TO_3),
        swap("swap, no erase", Config(no_erase=True, overrun="any"), 2,
             UP_TO_3),
        swap("swap, erased fails", Config(erased_fails=True, overrun="any"),
             2, UP_TO_3),
        few_of_3("grouped", Config(overrun="any"), 1),
        few_of_3("grouped, assumption", Config(assume=True, overrun="any"),
                 None, sizes=((2, 1),)),
        few_of_3("grouped, no erase", Config(no_erase=True, overrun="any"), 1),
        few_of_3("sectored", Config("sectored", overrun="any"), 1),
        few_of_3("sectored, assumption",
                 Config("sectored", assume=True, overrun="any"), 2,
                 sizes=((2, 1),)),
        few_of_3("grouped, erased fails",
                 Config(erased_fails=True, overrun="any"), 1),
        few_of_3("sectored, erased fails",
                 Config("sectored", erased_fails=True, overrun="any"), 1),
        few_of_3("grouped, encrypted", Config(encrypted=True, overrun="any"),
                 1),
        Check("two images, different sizes", Config(overrun="any"), 1,
              sizes=UNEQUAL, pairs=2, images="different"),
        few_of_3("control: no repair", without("repair", overrun="changed"),
                 0, 0),
        few_of_3("control: checked where it is",
                 without("check-source", overrun="changed"), 0, 0),
        few_of_3("control: only what differs",
                 without("repair-always", overrun="any"), 0, 0),
        few_of_3("control: the same, all of it stable",
                 without("repair-always", overrun="changed"), 1, 1),
        few_of_3("control: counts as a copy that began",
                 without("repair-last", "unknown-begun", overrun="changed"),
                 0, 0),
    ],
    "Encrypted upgrade slot, any wrong result": [
        swap("swap, no assumption", Config(encrypted=True), 2, UP_TO_3),
        swap("swap, assumption", Config(assume=True, encrypted=True), None,
             UP_TO_3),
        Check("grouped", Config(encrypted=True), 2, 2),
        Check("grouped, assumption", Config(assume=True, encrypted=True),
              None),
        Check("grouped, no erase", Config(no_erase=True, encrypted=True), 1),
        Check("sectored", Config("sectored", encrypted=True), 1),
    ],
    "Two images in one upgrade, any wrong result": [
        Check("grouped", Config(), 1, sizes=ONE, pairs=2),
        Check("grouped, assumption", Config(assume=True), None, sizes=ONE,
              pairs=2),
        Check("grouped, no erase", Config(no_erase=True), 1, sizes=ONE,
              pairs=2),
        Check("sectored", Config("sectored"), 1, sizes=ONE, pairs=2),
        Check("grouped, different sizes", Config(), 1, sizes=UNEQUAL,
              pairs=2, images="different"),
        Check("sectored, different sizes", Config("sectored"), 1,
              sizes=UNEQUAL, pairs=2, images="different"),
    ],
    "Permanent upgrade, any wrong result": [
        Check("grouped", Config(permanent=True), 1),
        Check("grouped, assumption", Config(assume=True, permanent=True),
              None),
        Check("grouped, no erase", Config(no_erase=True, permanent=True), 1),
        Check("sectored", Config("sectored", permanent=True), 1),
    ],
    "No old image to keep, any wrong result": [
        *(Check(f"{bad} of it is bad{name}",
                Config(encoding, bad_old=bad, **options), 1)
          for bad in ("all", "first", "last")
          for name, encoding, options in (
              ("", "grouped", {}),
              (", no erase", "grouped", {"no_erase": True}),
              (", sectored", "sectored", {}))),
        *(Check(f"{bad} of it is bad, assumption",
                Config(assume=True, bad_old=bad), None)
          for bad in ("all", "first", "last")),
        Check('no "replacing"',
              without("replacing", bad_old="last", assume=True), 2, 1),
        Check('"replacing" on one page',
              without("replacing-both", bad_old="last", assume=True), 2, 2),
        Check('sectored: "finished" counts without a copy',
              without("check-copy", encoding="sectored", bad_old="last"), 1,
              1),
    ],
    "Controls: a rule left out, which should fail sooner": [
        swap("pages counted as in the larger image", without("lengths"), 0),
        few_of_3("the same, whole upgrade", without("lengths"), 0, 0),
        few_of_3("first copy made early for a longer image",
                 without("longer"), 0, 0),
        swap("copies in order, all taken as begun",
             without("advance", "unknown-begun"), 0, LONGER, "few"),
        swap("copies in order, redo the last correct",
             without("advance", "unknown-done", lucky=True), 0, LONGER,
             "few"),
        swap("swap: stop at the first wrong page",
             without("old-contents", lucky=True), 1),
        swap("the same, encrypted, unchanged not left out",
             without("leave-out", "old-contents", encrypted=True), 1,
             images="pages"),
        swap("swap: a shorter page counts as the same",
             without("same-length"), 0),
        few_of_3("only the first copy shows a start",
                 without("look-at-all"), 1, 1),
        few_of_3("sectored: old copies taken as evidence",
                 without("stale-copies", encoding="sectored"), 0, 0),
        few_of_3("sectored, erased fails: no check for it",
                 without("erased-check", encoding="sectored",
                         erased_fails=True), 0, 0),
        swap("erased fails: blank not written",
             without("write-blank", erased_fails=True), 0),
        Check("sectored, erased fails: blank not copied",
              without("blank-copy", encoding="sectored", erased_fails=True),
              0, 0),
        Check("table made again without looking first",
              without("look-first"), 1, 1),
        Check('no erase: "finished" not written again',
              without("finish-again", no_erase=True), 1, 1),
        Check('no erase: "finished" on one page',
              without("finish-both", no_erase=True), 1, 1),
        Check('no erase: only the second "finished" written again',
              without("first-again", assume=True, no_erase=True), 2, 2),
        Check("two images: old copies taken as evidence",
              without("stale-copies"), 0, 0, sizes=ONE, pairs=2),
        Check("two images: tables erased before marks",
              without("marks-first"), 1, 1, sizes=ONE, pairs=2),
        Check("the same, sectored",
              without("marks-first", encoding="sectored"), 1, 1,
              sizes=ONE, pairs=2),
        Check('permanent: "requested" not put back',
              without("request-again", assume=True, permanent=True), 3, 3),
        swap("swap: no redo", without("redo"), 1),
        swap("swap: no redo, no erase", without("redo", no_erase=True), 1),
        swap("swap: blank not written, no erase",
             without("write-blank", no_erase=True), 0),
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
        swap("copies in order, none taken as begun",
             without("advance", assume=True)),
        swap("encrypted: unchanged pages not left out",
             without("leave-out", assume=True, encrypted=True)),
        Check('no "started"', without("started", assume=True), None),
        Check('no "revert"', without("revert", assume=True), None),
    ],
    "A rule left out, no assumption, any wrong result": [
        swap("copies in order, none taken as begun", without("advance"), 2),
        swap("encrypted: unchanged pages not left out",
             without("leave-out", encrypted=True), 2),
        Check('no "revert"', without("revert"), 2, 2),
    ],
}

# Only checked with --all: every image with a short page, and the encodings
# that were considered and not chosen.
MORE = {
    "The new image writes past its end, larger images": [
        few_of_3("grouped, assumption", Config(assume=True, overrun="any"),
                 None, sizes=((1, 2), (2, 2), (3, 1))),
    ],
    "Every short image of up to 2 pages, any wrong result": [
        Check("grouped", Config(), 1, images="short"),
        Check("grouped, no erase", Config(no_erase=True), 1, images="short"),
        Check("sectored", Config("sectored"), 1, images="short"),
        Check("sectored, erased fails", Config("sectored", erased_fails=True),
              1, images="short"),
    ],
    "Not chosen, no assumption, any wrong result": [
        Check("write-once", Config("write-once"), 2, 2),
        Check("alternating", Config("alternating"), 2, 2),
    ],
    "Not chosen, assumption, nothing valid to boot": [
        Check("write-once", held("write-once"), 2, 2),
        Check("alternating", held("alternating"), 2, 2),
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
                        help="also check every short image, and the encodings "
                             "that were not chosen")
    parser.add_argument("-o", "--only", default="", metavar="TEXT",
                        help="only the sections with this in the title")
    options = parser.parse_args()

    sections = {**SECTIONS, **(MORE if options.all else {})}
    sections = {title: section for title, section in sections.items()
                if options.only.lower() in title.lower()}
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
                pairs = [args[1:3]] if check.swap_only else args[1]
                images = ", ".join(f"{' '.join(old)} -> {' '.join(new)}"
                                   for old, new in pairs)
                print(f"      {images}: {reason}")
            i += 1
    print(f"\n{len(jobs)} cases in {time.time() - begin:.0f} s, "
          f"{wrong} unexpected")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
