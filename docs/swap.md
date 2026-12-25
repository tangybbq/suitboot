# Hash swap

This is the working design for the swap: swap-offset, with recovery driven
by a table of hashes instead of a log of progress. It is not final. The
details depend on the exact requirements of the exchange algorithm, which
are still being worked out. [Open questions](#open-questions) are at the
end.

"Page" here means the unit that is erased and copied, whether the flash is
paged or sectored (see [Flash types](#flash-types)).

## Requirements

Swap two images, and test boot the new one, which is then either confirmed
or reverted. All of this must be recoverable after losing power at any
point:

- **Recovering from a single power loss** during the operation is a firm
  requirement.
- **Recovering from further losses**, during recovery itself, is highly
  desired.

## Sequence

`k` is the number of pages in whichever image is larger. The primary slot
is `P`, the upgrade slot is `U`, and `old` and `new` are the images.

| | Before | After install |
|---|---|---|
| `old` | `P[0..k-1]` | `U[0..k-1]` |
| `new` | `U[1..k]` | `P[0..k-1]` |

Install works from the beginning to the end:

```
for i in 0 .. k-1:
    U[i] = P[i]      (old page i)
    P[i] = U[i+1]    (new page i)
```

Revert undoes this, from the end to the beginning:

```
for i in k-1 .. 0:
    U[i+1] = P[i]    (new page i)
    P[i] = U[i]      (old page i)
```

Two properties matter below:

- Within one install or one revert, each page is written at most once.
- Each write overwrites the source of the operation before it. At any
  moment, only one page of the data exists twice.

Install never writes `U[k]`. Unless something else changes it, it still
holds the last page of `new` afterwards, so the first operation of a revert
normally changes nothing.

## Hash table

The table lists a hash of each page of both images. Hashes are perhaps 8 to
12 bytes, long enough to make collisions very unlikely. The function is
either a prefix of a cryptographic hash, or a robust non-cryptographic one
with sufficient collision resistance.

The table takes `2 * k * hash size` bytes. With 8-byte hashes that is one
page in 32 for 512-byte pages, and one in 256 for 4 KB pages.

The application builds the table and writes it at the end of the upgrade
slot, which marks the upgrade as in progress. From then on, progress is
recovered from the contents of the rest of flash.

A concern was that a revert would erase the table while restoring the
upgrade slot, and so would need a copy in the primary slot. It appears that
it does not. The only page a table could share with the image is `U[k]`,
which a revert does not need to write, as described above. One table, in
the upgrade slot, then serves both directions. The primary slot would be
the worse place: both directions write `P[k-1]`, and a revert does so in
its first real step.

The table only guides recovery. It does not authenticate anything: the
images are still verified through their own metadata, whichever image
format is in use. The table and the marks can be forged by anyone who can
write to the upgrade slot. See [security.md](security.md).

## Operation list

The code calculates the list of flash operations from the table. Each one
copies a page to another, as an erase followed by one or more writes.

An operation that would not change the destination is removed from the
list, so that page is not touched at all during the upgrade. Otherwise
there is no way to tell whether the operation has happened.

The list has to come out the same on every boot, so it is calculated from
the table alone and not from what flash currently holds. The table does not
cover the initial contents of `U[0]`, so the first operation of an install
always stays in the list.

### Blank pages

On parts without ECC, if a page consists entirely of the erased value, the
write must not be attempted. The operation is then only an erase. This does
not apply to parts with ECC.

It also does not apply to memory that needs no erase, such as MRAM. That
has no erased value, so no page is blank, and its erase does nothing. Every
page is written, whatever it contains. Leaving out the write would leave
the old contents in place.

This does not change recovery. An erase that was interrupted may read as
blank, and so look like a finished blank page, but it is then the last
correct destination and is redone like any other.

## Assumption about interrupted flash

> After a restart, a location whose erase or write was interrupted keeps
> reading the way it first reads, until the upgrade finishes.

It does not hold after that. Recovery must therefore erase and rewrite
everything that might have been interrupted, even if it reads correctly,
before the upgrade is complete.

"Until the upgrade finishes" includes any time spent without power. For
that reason, recovering from a single loss does not rely on this
assumption, beyond a page reading the same way twice within one boot. It is
used to recover from further losses.

## Recovery

1. Calculate the operation list.
2. Check each operation's destination against its expected hash, in order,
   to find the last one that is correct before the first that is not. If
   there is none, start from the first operation.
3. Check the destination of the next operation:
   - **It still holds its old contents**, or there is no next operation.
     The last correct operation may have been only partly complete. Redo
     it, then continue.
   - **It holds anything else.** The next operation had started, which
     proves that the last correct one completed. Continue with the next.

The test in step 3 is on the next operation's destination, not on whether
the last operation's source is valid. These are often the same page, but
not always. When an operation has been dropped because its page does not
change, the operations on either side of it no longer share a page. The
source is then valid whether or not the next operation had started, and
testing it would redo a page that is known to be good.

A write that nearly finished, and now reads correctly, is always the last
correct destination, so it is always redone.

An erase that had barely started leaves a page that still reads correctly.
It is used as a source, and then rewritten by its own operation. The hash
is verified again as the data is used. If a page fits in RAM, it can be
verified there before anything is erased.

## Why A, B, A is acceptable here

[power-loss.md](power-loss.md) does not allow returning to a location
without a specific argument. This swap does so at every step: copy A to B,
then overwrite A. The argument is:

- If A no longer holds its old contents, the overwrite had started, so the
  copy in B is complete.
- If A still holds its old contents, it is a valid source for redoing the
  copy.

Either way there is a good copy, and every page that may be suspect is
written again.

Under the assumption above, this also covers further losses. If A reads
correctly it stays that way, so the copy can be redone from it any number
of times. Without the assumption, two losses can fail: A barely starts to
be erased, recovery erases B to redo the copy, and power is lost again. A
may then no longer read correctly, when B does not either. The second loss
does not have to interrupt anything: it is enough for it to come after B is
erased and before it is written. Memory that needs no erase does not have
this gap, since writing the same data again never leaves B without it.

## State

The hashes show how far a swap got. They do not show which way it was
going, since an install and a revert pass through the same intermediate
states. They also cannot show that the last operation completed, because
nothing follows it. The marks supply what the hashes cannot.

This is a proposal:

| Mark | Written by | When | Needed because |
|---|---|---|---|
| requested | application | after the table | shows that the table is complete |
| started (undecided) | bootloader | before the first page changes | makes the request firm |
| testing | bootloader | after the last install step, before booting | shows that the install completed, and that the test was attempted |
| confirmed | application | once it is satisfied | decides against a revert |
| revert (undecided) | bootloader | before the first revert step | makes the decision firm |
| finished | either | after confirming, or after the last revert step | shows that nothing is left to do |

Whether to have "started" and "revert" is not decided. It depends on what
they cost once it is clear how marks are stored. They are only needed to
recover from a single loss without the assumption above. With it, the model
finds no difference without them. The rest of this section includes them.

"Confirmed" and "revert" are alternatives. On paged flash they share one
page, so writing "revert" also removes an interrupted "confirmed".

At boot, the first of these that applies decides what to do. In every
case, "boot" includes authenticating the image in the primary slot first:

1. There is no valid table, or "finished" is present: boot the primary
   slot.
2. "Revert" is present, or "testing" without "confirmed": write "revert",
   run or resume the revert, write "finished", and boot.
3. "Confirmed" is present: write "finished", and boot.
4. "Started" or "requested" is present: write "started", run or resume the
   install, write "testing", and boot.
5. Otherwise the request was not completed: boot the primary slot.

A mark found at boot may have been interrupted, which is why "started" and
"revert" are written again before they are acted on. "Confirmed" is not.
Writing it again would put a good mark at risk, and once "finished" is
written it no longer matters.

One case remains. If "confirmed" and "finished" are both interrupted, and
both read correctly at first, then nothing writes them again. If both later
go bad, the confirmed image is reverted. This takes two losses, and still
boots a valid image.

A test boot that loses power before the new image runs is reverted. That
cannot be avoided with a single attempt, because the mark has to come
before the boot.

### Upgrade ID

Each upgrade has an ID, stored in the table and in every mark. A mark
counts only if its ID matches the table. This has two effects:

- Old marks do not have to be erased. A new table makes them all stale.
- A finished revert leaves the new image and its table where an install
  expects them. "Finished", with the same ID, stops it from starting again.

The ID must differ even when the same image is installed twice, so it
cannot be only a hash of the image.

### Cleaning up

After "finished", the application may erase the upgrade slot. On paged
flash it has to erase the table first. Where an erase does nothing, it has
to overwrite the table instead. "Finished" is in the primary slot so that
it survives this. If it were erased along with the table, an interrupted
erase could leave the table readable and "finished" not, and a confirmed
image would be reverted.

### Paged encoding

Each mark is one page, containing the state, the ID and a hash. Two layouts
are possible:

- **Write-once:** up to four pages in the upgrade slot (requested, started,
  testing, and confirmed or revert), and one in the primary slot
  (finished). Each is written once per upgrade, except when redone, and
  writing one never puts another at risk.
- **Alternating:** two pages in the upgrade slot, used in turn (requested,
  started, testing, then confirmed or revert), and one in the primary slot.
  Each write replaces a mark that has already been superseded.

### Sectored encoding

Marks are written to blank units, without an erase. The table and all the
marks but "finished" are in the last sector of the upgrade slot, which
neither an install nor a revert erases. "Finished" is in the last sector of
the primary slot, which is only written by the swap before "finished" is.

A unit that reads as blank may have had a write interrupted, so it cannot
be trusted, and there is no way to tell. Skipping a unit does not help,
since the next boot cannot tell which one was skipped. Instead:

- Each mark has a fixed set of at least two units, and all of them are
  written, in order. The mark is present if any of them is valid.
- A write to a suspect unit is allowed to fail, or not to hold.
- "Confirmed" and "revert" have separate units, and "revert" takes
  precedence.

If the image fills the primary slot, "finished" shares the sector of
`P[k-1]`. Its units are erased when an install writes that sector. If that
page does not change, the operation is dropped, so each upgrade needs units
of its own, and these eventually run out. Keeping the operation just to
erase them is not an option: it appears complete before it has run, so
recovery skips over a suspect page, and a single loss can then fail.

## What has been checked

[../model](../model/README.md) explores every state that small images can
reach, with power lost during any erase or write, and finds the fewest
losses that cause a failure. The images have one to three pages for the
swap alone, and one or two for the whole upgrade, including repeated and
blank contents. It does not replace the simulator or a proof.

The swap alone, with the table and direction taken as given, survives:

| Without the assumption | With the assumption |
|---|---|
| 1 loss | any number |

The whole upgrade includes the marks, a confirm or a revert, cleaning up,
and a second upgrade. A wrong result means that a confirmed image is
reverted, a reverted one comes back, or a request is ignored, although a
valid image still boots. The number of losses survived is:

| Encoding | Without: any failure | With: wrong result | With: cannot boot |
|---|---|---|---|
| Paged, write-once | 1 | 1 | any number |
| Paged, alternating | 1 | 1 | 2 |
| Sectored, 2 units per mark | at least 1 | at least 1 | 1 |
| Sectored, 3 units per mark | not checked | not checked | at least 2 |

For sectored flash, surviving `n` losses appears to take `n + 1` units per
mark, since each loss can spoil one. The last column was only checked with
one-page images for sectored flash.

**Memory that needs no erase** gives the same results as paged flash, for
the swap alone and for both paged encodings, where each mark is overwritten
in place. The argument for recovery still holds, since it only needs to
know whether the next operation had started, and not whether that was an
erase or a write. Two differences matter:

- A page that looks blank has to be written. Leaving it out fails without
  any power loss.
- Cleaning up has to overwrite the table, since erasing it does nothing.

## Flash types

How the table and marks are encoded depends on the flash. Each slot has a
trailer at its end for them.

### Paged

Erase regions are relatively small, typically 512 to 4096 bytes, and writes
are generally of an entire region. The last `j` pages of the upgrade slot
hold the hash table, followed by the pages for the marks.

### Sectored

Erase regions are relatively large, typically 4 KB to 128 KB, and the write
size is much smaller, 1 to 32 bytes. The table and marks can share a sector
with the end of the image. This is needed for small devices, with as few as
three 128 KB sectors. There may be more situations here that cannot be
recovered.

## Open questions

### Sequencing and recovery

- When the two images differ in size, can the operations on pages beyond
  the smaller one be dropped?
- What to do when flash matches no valid point in the sequence.
- Before starting, should the bootloader check that every page matches the
  table? Once pages have been overwritten, a wrong table cannot be
  recovered from. [security.md](security.md) proposes authenticating the
  resulting image as well, for both an install and a revert.

### State

- Which paged encoding to use: the pages saved by alternating, against
  always being able to boot.
- Whether to have "started" and "revert". This waits until the cost of
  storing them is clear.
- For sectored flash, how many units each mark should have, and whether
  writing to a suspect unit is acceptable, particularly on parts with ECC.
- What to do about "finished" units running out when `P[k-1]` does not
  change.
- Whether anything can be done about "confirmed" and "finished" both going
  bad after the upgrade.
- Where the ID comes from.
- Whether to allow more than one test boot before reverting.
- How bytes of a trailer that share a sector with the image are left out of
  the page's hash.
- Whether any of this is CBOR, as first suggested for boot state.

### Hash

- The hash length and function. Accidental collisions are negligible at 8
  bytes. Deliberate ones are not: finding two pages with the same 64-bit
  hash takes about 2^32 work, even with a cryptographic function. Two
  different pages that appear equal would cause an operation to be dropped.
  The result would not run, but might not be recoverable. See
  [security.md](security.md).
