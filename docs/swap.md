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
recovered entirely from the contents of the rest of flash. For a revert,
the table is in the primary slot, since the upgrade slot may be erased.

The table only guides recovery. It does not authenticate anything: the
images are still verified through their SUIT manifests.

## Operation list

The code calculates the list of flash operations from the table. Each one
copies a page to another, as an erase followed by one or more writes.

An operation that would not change the destination is removed from the
list. Otherwise there is no way to tell whether it has happened.

The list has to come out the same on every boot, so it is calculated from
the table alone and not from what flash currently holds. The table does not
cover the initial contents of `U[0]`, so the first operation of an install
always stays in the list.

## Recovery

1. Calculate the operation list.
2. Check each operation's destination against its expected hash, in order,
   to find the last one that is correct.
3. Check the source of that operation:
   - **It is still valid.** The operation may have been only partly
     complete, even though its destination now reads correctly. Redo it,
     then continue.
   - **It is not valid.** Its source is the destination of the next
     operation, so that one had started, which proves that this one
     completed. Continue with the next operation. Its own source has not
     been touched.
4. If no destination is correct, start from the first operation.

So recovery is mostly a matter of finding the best source that is still
valid.

A write that nearly finished, and now reads correctly, is always the last
correct destination, so it is always redone.

An erase that had barely started is the difficult case. The page still
reads correctly now, but may not later. Recovery uses it as a source,
relying on this assumption:

> A page that has just read correctly will read correctly again within a
> similar timeframe.

The hash is verified again as the data is used. If a page fits in RAM, it
can be read and verified before anything is erased, and the assumption is
not needed beyond that one read. A large sector has to be reread while it
is copied, when its destination has already been erased.

## Why A, B, A is acceptable here

[power-loss.md](power-loss.md) does not allow returning to a location
without a specific argument. This swap does so at every step: copy A to B,
then overwrite A. The argument for a single power loss is:

- If A no longer reads correctly, the overwrite had started, so the copy in
  B is complete.
- If A still reads correctly, it is a valid source for redoing the copy.

Either way there is a good copy, and every page that may be marginal is
written again. A small exhaustive model of these steps agrees. It covered
images of up to 3 pages, including repeated contents, for both install and
revert, with an interruption at each erase and write. Every case recovered
from one loss. Without the redo in step 3, nearly all of them failed.

This does not replace the simulator, or a proof. The model assumed that the
direction and the table were read correctly.

### A second loss

A second loss, during recovery, is not always recoverable:

1. Power is lost just as A starts to be erased. A still reads correctly.
2. Recovery redoes the copy, and starts by erasing B, the good copy.
3. Power is lost again, just as that starts.

Both copies are now marginal, and there are two ways to fail. Neither may
read correctly, so the page is lost. Or only B does, which looks like proof
that B is complete. The swap then finishes, but leaves a page that may go
bad later.

This needs both losses to fall in the short time when an erase has started
but the page still reads correctly. Ways to do better:

- **A spare page.** When both copies read correctly, recovery first copies
  the data to a spare page, then redoes the operation from there. In the
  model this survived two losses when all pages were different, but not
  three, and not always when contents were repeated. It needs more work.
- **A progress record** between the copy and the overwrite. This is the
  general solution, but costs a page write per operation on paged flash.

## Marking

The hashes show how far a swap got, but not which way it was going. The
intermediate states of an install and a revert are the same. The direction
must therefore come from recorded state, and that state must be firm before
the first page is changed.

Each slot has a trailer that holds its state. The states so far are:

| State | Slot | Meaning |
|---|---|---|
| in progress | upgrade | The table is written; install the upgrade |
| testing | primary | The install is complete, and not yet confirmed |
| verified | primary | The new image booted and was confirmed |
| revert | primary | Marked instead of verified; undo the install |

A mark can be interrupted like any other write. If it reads one way on one
boot and another way on the next, a swap could change direction part way
through. Recovery has to rewrite a suspect mark before acting on it.

## Flash types

How a trailer is encoded depends on the flash.

### Paged

Erase regions are relatively small, typically 512 to 4096 bytes, and writes
are generally of an entire region.

- The last `j` pages hold the hash table.
- A pair of pages at the end could be used in turn for the state, so that
  the previous state survives an interrupted update.

### Sectored

Erase regions are relatively large, typically 4 KB to 128 KB, and the write
size is much smaller, 1 to 32 bytes.

- A state update writes one or more writable units, without an erase.
- The table and state can share a sector with the end of the image. This is
  needed for small devices, with as few as three 128 KB sectors.

There may be more situations here that cannot be recovered. Copying a page
into a shared sector erases the table and state along with it. Some of this
is avoided by the sequence itself: install never writes `U[k]`, and a
revert normally does not need to, so a table there survives both. In the
primary slot, though, the first real step of a revert erases `P[k-1]`, and
with it a table or revert mark in that sector.

## Open questions

### Sequencing and recovery

- Is the best-source rule above sufficient in all cases, and what is the
  best way to survive more than one loss?
- When the two images differ in size, can the operations on pages beyond
  the smaller one be dropped?
- What to do when flash matches no valid point in the sequence.
- Before starting, should the bootloader check that every page matches the
  table? Once pages have been overwritten, a wrong table cannot be
  recovered from. The same applies to checking the old image before a
  revert.

### State

- When is the table copied to the primary slot? It has to be complete
  before the upgrade slot's copy can be lost.
- When may the application erase the upgrade slot? A revert needs the old
  image there, so apparently only after the new image is verified.
- After a revert, the upgrade slot again holds the new image where an
  install expects it. What stops the old table from starting it again?
  In the same way, what tells a new upgrade from one that is complete?
- What marks that the test boot was attempted? If power is lost after
  marking "testing" but before the image runs, should that revert?
- The order of precedence when the two trailers disagree.
- For sectored flash, how a suspect state unit is replaced, given that it
  may not be possible to write the same unit twice.
- How trailers that share a sector with the image survive it being
  rewritten, and how those bytes are left out of the page's hash.
- Whether any of this is CBOR, as first suggested for boot state.

### Hash

- The hash length and function. Accidental collisions are negligible at 8
  bytes. Deliberate ones are not: finding two pages with the same 64-bit
  hash takes about 2^32 work, even with a cryptographic function. Two
  different pages that appear equal would cause an operation to be dropped.
- Can an attacker choose page contents or write the table, and what is the
  worst result? Verifying the image would catch a bad swap, but after the
  old image has been partly overwritten.
