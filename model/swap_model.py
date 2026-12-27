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
                                    True, later=keep | {BAD}
                                    | self.cells[a].later)
                self.cut(1, after)
        else:
            after = dict(self.cells)
            for a in used:
                after[a] = Cell(self.cells[a].values | {BAD}, True)
            self.cut(1, after)
        for a in locs:
            self.set(a, firm(BLANK))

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
        if value != BLANK:          # a blank page is never written
            self.write(loc, value, continued=not gap)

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
                cell.suspect or cell == firm(BLANK)):
            raise Failure(f"wrote different data to {loc}")
        if not continued:
            self.cut(0)
        if not cell.suspect:
            anything = frozenset({value, BAD, BLANK})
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

class Swap:
    """The swap of one pair of slots.

    The bootloader knows what a page of either image looks like in each slot.
    In the upgrade slot that depends on the image and the page as well, if it
    is encrypted.  An encrypted page is never blank.
    """

    def __init__(self, cfg, old, new, pair=0):
        self.cfg, self.old, self.new = cfg, tuple(old), tuple(new)
        k = self.k = len(old)
        self.P = [(f"P{pair}", i) for i in range(k)]
        self.U = [(f"U{pair}", i) for i in range(k + 1)]
        P, U = self.P, self.U
        self.old_in_U = [self.in_U("old", i) for i in range(k)]
        self.new_in_U = [self.in_U("new", i) for i in range(k)]
        old_in_U, new_in_U = self.old_in_U, self.new_in_U

        # Each operation is (source, its contents, destination, contents).
        # The new image is in U[0..k-1].  old[k-1] was copied to U[k] before
        # this, and neither direction writes U[0] or U[k].
        #
        # An operation is left out if it would not change its destination.
        # An application could not tell if the slots are encrypted.
        def changes(before, after):
            return before != after or "leave-out" in cfg.without

        self.install, self.revert = [], []
        for i in reversed(range(k)):
            if i + 1 < k and changes(new_in_U[i + 1], old_in_U[i]):
                self.install.append((P[i], old[i], U[i + 1], old_in_U[i]))
            if changes(old[i], new[i]):
                self.install.append((U[i], new_in_U[i], P[i], new[i]))
        for i in range(k):
            if i > 0 and changes(old_in_U[i - 1], new_in_U[i]):
                self.revert.append((P[i], new[i], U[i], new_in_U[i]))
            if changes(old[i], new[i]):
                self.revert.append((U[i + 1], old_in_U[i], P[i], old[i]))

        for _, _, dest, _ in self.install + self.revert:
            assert dest not in (U[0], U[k])

        self.before = {
            "install": {**dict(zip(P, old)), **dict(zip(U, new_in_U))},
            "revert": {**dict(zip(P, new)), **dict(zip(U[1:], old_in_U))},
        }

    def in_U(self, image, page):
        """How a page of an image reads in the upgrade slot."""
        contents = getattr(self, image)[page]
        if not self.cfg.encrypted:
            return contents
        return f"{image}{page}({contents})"

    def flash(self, direction):
        """Contents at the start of an install or a revert."""
        pages = dict(self.before[direction])
        if direction == "install":
            pages[self.U[self.k]] = self.old_in_U[-1]
        else:
            pages[self.U[0]] = self.new_in_U[0]
        return {a: firm(v) for a, v in pages.items()}

    def is_untouched(self, boot):
        """Whether an install has not visibly changed anything yet."""
        return not self.install or boot.read(self.install[0][2]) \
            == self.before["install"][self.install[0][2]]

    def run(self, boot, direction):
        """Start, or resume, from what the hashes show."""
        ops = getattr(self, direction)
        done = 0
        while done < len(ops) and boot.read(ops[done][2]) == ops[done][3]:
            done += 1
        if done and "redo" not in self.cfg.without:
            if "next-destination" in self.cfg.without:
                source, contents, _, _ = ops[done - 1]
                redo = boot.read(source) == contents
            else:
                following = ops[done][2] if done < len(ops) else None
                redo = (following is None or boot.read(following)
                        == self.before[direction].get(following))
            if redo:
                done -= 1
        for source, needed, dest, contents in ops[done:]:
            if boot.read(source) != needed:
                raise Failure(f"source {source} lost")
            boot.replace([dest], dest, contents)


def check_swap(cfg, old, new, direction):
    """The page swap alone, with the table and direction taken as given."""
    swap = Swap(cfg, old, new)

    def boot(run, _):
        swap.run(run, direction)
        for _, _, dest, contents in getattr(swap, direction):
            if run.cells[dest] != firm(contents):
                raise Failure(f"{dest} left suspect")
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
            cells.update(swap.flash("install"))
            if self.cfg.bad_old in ("first", "last"):
                bad = 0 if self.cfg.bad_old == "first" else -1
                cells[swap.P[bad]] = firm(BAD)
            elif self.cfg.bad_old:
                cells.update({a: Cell(frozenset({v, BAD, BLANK}), True)
                              for a, v in zip(swap.P, swap.old)})
            cells[swap.U[-1]] = firm("z")
            cells[table] = firm(BLANK)
        for places in self.where.values():
            cells.update({a: firm(BLANK) for a in places})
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
        return all(run.read(a) == v for swap in self.swaps
                   for a, v in zip(swap.P, swap.new))

    def is_old(self, run):
        return all(run.read(a) == v for swap in self.swaps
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
        if any(run.read(u) != w for p, u, v, w in pages):
            raise Failure("no whole image to copy")
        if self.cfg.sectored:
            if any(run.read(a) != BLANK for a in self.where["finished"]) \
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
            run.replace([p], p, v, gap=True)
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
        """Make the first copy and write the table, for each pair.

        This needs both images as they were, so it can be repeated until
        "started" is written.  Something that is not blank shows that what
        comes before it is complete.  That only works for what cleaning up
        erased, which does not include the copies unless they share a sector
        with the table.
        """
        steps = [(swap.U[-1], swap.P[-1], swap.old_in_U[-1])
                 for swap in self.swaps]
        if "copy-last" in self.cfg.without:
            steps = []
        steps += [(table, None, None) for table in self.tables]
        order = [step[0] for step in steps] + self.where["started"]
        for n, (loc, source, contents) in enumerate(steps):
            # Paged flash can have old marks and copies in these places, and
            # everything is just written again.
            later = order[n + 1:] if self.cfg.sectored \
                or "stale-copies" in self.cfg.without else []
            if any(run.read(a) != BLANK for a in later):
                continue
            if source is None:
                swap = self.swaps[loc[1]]
                for a, v in swap.before["install"].items():
                    if run.read(a) != v:
                        raise Failure("made a table from the wrong pages")
                contents = "table"
            elif run.read(source) != self.swaps[int(loc[0][1:])].old[-1]:
                raise Failure("copied the wrong last page")
            if self.cfg.sectored:
                # It shares a sector with "requested", so this cannot erase.
                if contents != BLANK:
                    run.repeat(loc, contents)
            else:
                run.replace([loc], loc, contents)

    def start_image(self, run):
        if self.cfg.bad_old and run.outcome in (None, "reverted"):
            return      # nothing was asked for, so this is as it was
        if any(run.cells[a].suspect for swap in self.swaps for a in swap.P):
            raise Failure("booted a suspect page")
        old, new = self.is_old(run), self.is_new(run)
        if not old and not new:
            raise Failure("booted a broken image")
        if old and new:
            return
        if run.outcome == "reverted" and new:
            self.wrong("a reverted image came back")
        if run.outcome in ("requested", "confirmed") and old:
            self.wrong("a request was ignored")

    def application(self, run, choice):
        # This never reads a table, as it may not be able to use one.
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
                    run.replace([a], a, value)
            self.mark(run, "requested")
            run.outcome = "requested"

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
            run.overwrite(address, BLANK)
        else:
            run.erase([address])


def check_upgrade(cfg, pairs, max_losses):
    upgrade = Upgrade(cfg, pairs)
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
    pairs: int = 1

    def cases(self):
        for k in self.pages:
            if self.swap_only:
                for old, new in patterns(k):
                    for direction in ("install", "revert"):
                        yield check_swap, (self.cfg, old, new, direction)
            else:
                for pairs in itertools.product(patterns(k),
                                               repeat=self.pairs):
                    yield check_upgrade, (self.cfg, pairs, self.limit)


def without(*rules, encoding="grouped", assume=False, **options):
    return Config(encoding, assume, without=frozenset(rules), **options)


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
        Check("grouped, no erase", Config(assume=True, no_erase=True), 3, 3),
        Check("sectored, 1 page", held("sectored", outcomes=True), 3, 3,
              pages=(1,)),
        Check("sectored, 2 pages", held("sectored", outcomes=True), 2,
              pages=(2,)),
    ],
    "Encrypted upgrade slot, any wrong result": [
        Check("swap, no assumption", Config(encrypted=True), None, 2, True,
              (1, 2, 3)),
        Check("swap, assumption", Config(assume=True, encrypted=True), None,
              None, True, (1, 2, 3)),
        Check("grouped", Config(encrypted=True), 2, 2),
        Check("grouped, assumption", Config(assume=True, encrypted=True),
              None),
        Check("grouped, no erase", Config(no_erase=True, encrypted=True), 1),
        Check("sectored", Config("sectored", encrypted=True), 1),
    ],
    "Two images in one upgrade, 1 page each, any wrong result": [
        Check("grouped", Config(), 1, pages=(1,), pairs=2),
        Check("grouped, assumption", Config(assume=True), None, pages=(1,),
              pairs=2),
        Check("grouped, no erase", Config(no_erase=True), 1, pages=(1,),
              pairs=2),
        Check("sectored", Config("sectored"), 1, pages=(1,), pairs=2),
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
        Check("encrypted: unchanged pages not left out",
              without("leave-out", encrypted=True), 1, 1, True),
        Check("table made again without looking first",
              without("look-first"), 1, 1),
        Check('no erase: "finished" not written again',
              without("finish-again", no_erase=True), 1, 1),
        Check('no erase: "finished" on one page',
              without("finish-both", no_erase=True), 1, 1),
        Check('no erase: only the second "finished" written again',
              without("first-again", assume=True, no_erase=True), 2, 2),
        Check("two images: old copies taken as evidence",
              without("stale-copies"), 0, 0, pages=(1,), pairs=2),
        Check("two images: tables erased before marks",
              without("marks-first"), 1, 1, pages=(1,), pairs=2),
        Check("the same, sectored",
              without("marks-first", encoding="sectored"), 1, 1,
              pages=(1,), pairs=2),
        Check('permanent: "requested" not put back',
              without("request-again", assume=True, permanent=True), 3, 3),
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
                        help="also check the encodings that were not chosen")
    parser.add_argument("-o", "--only", default="", metavar="TEXT",
                        help="only the sections with this in the title")
    options = parser.parse_args()

    sections = {**SECTIONS, **(REJECTED if options.all else {})}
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
                images = ", ".join(f"{''.join(old)} -> {''.join(new)}"
                                   for old, new in pairs)
                print(f"      {images}: {reason}")
            i += 1
    print(f"\n{len(jobs)} cases in {time.time() - begin:.0f} s, "
          f"{wrong} unexpected")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
