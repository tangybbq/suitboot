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

## What it survives

This is what the design handles. It is what the implementations are tested
against, and more than this is not a goal.

| Situation | Paged, or no erase | Sectored |
|---|---|---|
| One loss, at any point | survives | survives |
| More losses, if interrupted flash keeps reading the same way | any number | two |
| More losses, if it does not | not guaranteed | not guaranteed |

"Survives" means that the upgrade ends with the right image in the primary
slot, and that nothing which might have been interrupted is left there. It
covers the whole upgrade: the request, the install, confirming or
reverting, and cleaning up.

- **What counts as a loss.** A reset between operations damages nothing,
  and does not count. The exception is a reset after a page is erased and
  before it is written, while other flash is unstable.
- **Interrupted flash that keeps reading the same way** is the
  [assumption](#assumption-about-interrupted-flash) below. It is only
  needed until the upgrade finishes, or on cleaning up, until that is done.
- **Repeated writes.** On sectored flash, a write that is interrupted has
  to complete when it is repeated. Interrupting the same write again may
  exceed what the device allows, which cannot be detected.
- **A test boot that loses power** before the image is confirmed is
  reverted. This is intended.
- **Losing data is not the same as running it.** Past these limits a device
  may be left unable to boot, but the image is still authenticated before
  it is started. See [security.md](security.md).

These results come from a model of small images, described in [What has
been checked](#what-has-been-checked). The simulator confirms them for both
implementations, for the swap alone and for whole upgrades, up to the
losses and image sizes that it searches. For whole upgrades, that is up to
three losses for one short upgrade on paged flash, and two otherwise.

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

The table lists a hash of each page of both images. The hash function is
chosen at compile time, and SHA-256 is the first one, cut to the length of
an entry. The length is one constant, provisionally 8 bytes. The table's
header says which function was used, as the application and the bootloader
have to agree on it.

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

The table starts with a header: the version of its format, the hash
function and the number of pages. A hash covers the header
and every entry, and nothing in the table is used unless it matches. The
version is there because the application writes the table and the
bootloader reads it, and they may not be updated together.

A matching hash does not prove that the table was completely written. The
"requested" mark does, since it is only written afterwards. If the
application finds a table without that mark, it cleans up and writes the
table again, even if its hash matches.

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

### Buffer

Pages can be larger than the available RAM, so they are copied in pieces,
through a buffer that the caller provides. It has to hold at least one
write unit of either device. It also has to be at least 256 bytes, or a
page if that is smaller, since smaller pieces are slow. A larger one is
used if it is provided.

The source is hashed before the destination is erased, and again as it is
copied. The first check is what protects the destination, and the second
detects flash that reads differently the second time.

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

Cleaning up needs it as well, for a loss before it and another during it.
On sectored flash, the end of the upgrade can leave marks that were
interrupted. On paged flash, "finished" can have been interrupted after a
revert, and go bad once the table has started to be erased. If the table
still reads as valid, the revert is then done again from it. So the
bootloader has to treat the entries of the table as unstable too, and not
only its hash.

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
is verified again as the data is used (see [Buffer](#buffer)).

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

The marks are:

| Mark | Written by | When | Needed because |
|---|---|---|---|
| requested | application | after the table | shows that the table is complete |
| started | bootloader | before the first page changes | makes the request firm |
| testing | bootloader | after the last install step, before booting | shows that the install completed, and that the test was attempted |
| confirmed | application | once it is satisfied | decides against a revert |
| revert | bootloader | before the first revert step | makes the decision firm |
| finished | either | after confirming, or after the last revert step | shows that nothing is left to do |

"Started" is needed to survive a single loss on paged flash. The model
finds no difference without "revert", but it takes no space of its own, and
a revert which has begun then does not depend on "testing". It also covers
something that the model leaves out, where an interrupted "finished" goes
bad and later reads as valid again.

At boot, the first of these that applies decides what to do. In every case,
"boot" includes authenticating the image in the primary slot first. A swap
only starts or resumes once the image that it leads to has been checked,
and [security.md](security.md#limiting-the-damage) has what happens if that
fails. The check comes before "started" or "revert" is written:

1. There is no valid table, or "finished" or "closed" (see
   [Cleaning up](#cleaning-up)) is present: boot the primary slot.
2. "Revert" is present, or "testing" without "confirmed": write "revert",
   run or resume the revert, write "finished", and boot.
3. "Confirmed" is present: write "finished", and boot.
4. "Started" or "requested" is present: write "started", run or resume the
   install, write "testing", and boot.
5. Otherwise the request was not completed: boot the primary slot.

A mark found at boot may have been interrupted, and may later go bad. How
each encoding deals with this is described below. On paged flash, "started"
and "revert" are written again before they are acted on. "Confirmed" is
not, since that would put a good mark at risk.

The new image gets one test boot. A test boot that loses power before the
new image runs is reverted. That cannot be avoided with a single attempt,
because the mark has to come before the boot.

### Upgrade ID

Each upgrade has an ID, which is the hash of its table. The hash in every
mark covers the ID as well as the mark, so a mark counts only with its own
table, and the ID does not have to be stored in it. The application does
not have to provide anything, and the ID changes whenever either image
does. "Finished", with the same ID, stops an upgrade from starting again
after a revert, which leaves the new image and its table where an install
expects them.

Installing the same image over the same old one, such as after a revert,
gives the same ID again. Old marks would then count, and the request could
be ignored, or the image reverted without being tried. So they are erased
before a new table is written, by cleaning up first. The ID is then only an
extra safeguard. The version of the image was considered, but versions are
reused in practice, and it would tie the swap to an image format.

### Cleaning up

The application cleans up before it writes a new image to the upgrade slot,
and may do so as soon as an upgrade has finished. This is refused while an
upgrade is under way. It is also how to start again after a request that
was not completed.

The marks must not be lost while the table can still be read, or the
upgrade could start again, or be reverted. The table must be gone before
"closed" is. So the order matters:

- **Paged flash:** erase the table, then each page of marks.
- **Memory that needs no erase:** the same, but overwrite them, as an erase
  does nothing.
- **Sectored flash:** the table and the marks are in the same sector, and
  an interrupted erase could leave any of them readable. So first replace
  `U[0]` with a "closed" mark that has the upgrade's ID. That page is not
  needed once the upgrade has finished. Then erase the sector with the
  table, and then `U[0]`. "Closed" means the same as "finished". If the
  table and the marks take several sectors, these can be erased in any
  order, since "closed" is complete before the first of them. The model
  only covers one sector.

If power is lost before the request is complete, the application cannot
tell whether an erase had finished, so it cleans up again. On sectored
flash this erases the end of the image, if that shares the sector.

If this is interrupted, "closed" is only written again if every unit of
"finished" is still valid. If one is not, the erase had started, which
shows that "closed" is complete.

### Paged encoding

Two pages at the end of the upgrade slot hold the marks. Each contains one
mark at a time, with its state, and a hash that covers the whole page and
the ID. The hash table has pages of its own, and the primary slot has no
trailer.

| Page | Marks |
|---|---|
| A | started, testing, confirmed |
| B | requested, revert, finished |

Writing a mark replaces the one before it on that page. If that is
interrupted, both are lost, but what is left on the other page always leads
to something that is safe to repeat:

- **"Started", "testing" or "confirmed" is lost.** "Requested" is still
  there. The install is resumed, finds that there is nothing left to do,
  and the image is tested again.
- **"Revert" is lost.** "Testing" is still there, so the revert is chosen
  again.
- **"Finished" is lost after a revert.** This is the same, and the revert
  finds nothing left to do.
- **"Confirmed" and "finished" are both lost.** There are no marks, and the
  primary slot is booted, which is the confirmed image.

The model tried every way to divide the marks among pages. A single page
does not survive one loss. The same grouping is used for memory that needs
no erase, where each mark is overwritten.

The hashes could later share these pages, to save at most one page. They
would then be rewritten during the upgrade, so this is left out for now.

### Sectored encoding

The table and all the marks are in the last sector of the upgrade slot,
which neither an install nor a revert erases, or in the last few if the
table is large. The primary slot has no trailer.

The marks are at the very end, and the space for the table is just before
them. It has room for the table of the largest image that fits, since the
table grows with the image. The table is at the start of that space, so
that it can be found before the number of pages is known. The image can use
the rest of the sector, up to the last write unit before the space.

In the page that shares the sector, and the one it is swapped with in the
primary slot, only the part up to this limit is read or copied. A hash
still covers a whole page: the part past the limit counts as erased, with
the erased value of the upgrade slot. Hashing only the part that is used
would be wrong. The last page of the old image is copied over a page of the
new one that is used in full. If that page happened to start with the same
data, the copy would look complete before it had started, and recovery
would not redo the one before it. The simulator finds this with a single
loss. The model does not cover limited pages.

The limit is a multiple of the write size of the upgrade device. If the
primary slot is on a device with a larger one, the end of that copy is
padded to a whole write unit.

Marks are written to blank units, without an erase:

- Each mark has two units of its own, written in order. It is present if
  either of them is valid. A unit is one or more write units.
- Only a unit that is not valid is written. If its write was interrupted,
  this repeats it with the same data, which makes it stable (see
  [power-loss.md](power-loss.md)). A unit that is valid is left alone, so a
  resume does not use up the rewrites that the device allows.
- Before relying on "confirmed" or "finished", the bootloader writes any
  unit of it that is missing.
- "Confirmed" and "revert" have separate units, and "revert" takes
  precedence.

One unit for each mark would survive a single loss, but not two.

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
valid image still boots. Both upgrades have the same images, and so the
same ID, which is the worst case. The number of losses survived is:

| Encoding | Without: any failure | With: any failure |
|---|---|---|
| Paged, grouped as above | 1 | any number |
| No erase, grouped | 1 | any number |
| Sectored, 2 units per mark | at least 1 | 2 |

For sectored flash, the last figure is from one-page images. With two
pages, two losses were survived and more were not tried. The failure needs
a third loss after the upgrade has finished, when the assumption no longer
applies.

That limit does not come from how often the device allows a write to be
repeated, and a third unit for each mark does not raise it. It comes from
marks that were interrupted near the end of an upgrade, and go bad after
it. If they never went bad, five losses were survived with one-page images,
and more were not tried.

The model never interrupts a repeated write, as in
[power-loss.md](power-loss.md). A device that allows more repeats would
survive more losses that all hit the same write.

Two other paged encodings were considered: a page for every mark, which
takes five, and three pages used in turn. Neither always gives the right
result after two losses, and the second can fail to boot after three.
`swap_model.py --all` checks them.

**Memory that needs no erase** gives the same results as paged flash, for
the swap alone and for the marks, where each one is overwritten in place.
The argument for recovery still holds, since it only needs to know whether
the next operation had started, and not whether that was an erase or a
write. Two differences matter:

- A page that looks blank has to be written. Leaving it out fails without
  any power loss.
- Cleaning up has to overwrite the table and the marks, since erasing them
  does nothing.

## Flash types

How the table and marks are encoded depends on the flash. They are in a
trailer at the end of the upgrade slot.

### Paged

Erase regions are relatively small, typically 512 to 4096 bytes, and writes
are generally of an entire region. The last `j` pages of the upgrade slot
hold the hash table, followed by the pages for the marks.

### Sectored

Erase regions are relatively large, typically 4 KB to 128 KB, and the write
size is much smaller, 1 to 32 bytes. The table and marks can share a sector
with the end of the image. This is needed for small devices, with as few as
three 128 KB sectors in total: one for the primary slot, and two for the
upgrade slot. The image is then limited to a little less than one sector.
An image larger than one sector needs at least five, two and three.

## Placing the new image at the start of the slot

This is decided, but **neither the code nor the rest of this document has
it yet**. It swaps the roles of an install and a revert. The new image is
written to the start of the upgrade slot, instead of at the second page:

| | Before | After install |
|---|---|---|
| `old` | `P[0..k-1]` | `U[1..k]` |
| `new` | `U[0..k-1]` | `P[0..k-1]` |

Install then works from the end to the beginning, and revert from the
beginning to the end. These are the same copies as now, in the same orders,
with the images exchanged.

- **An application does not need to know about the offset**, and a tool
  that reads the slot finds the image where it expects it. After a revert,
  the new image is back at the start of the slot.
- **`U[k]` needs care.** The first copy of an install would be of the last
  page of the old image to `U[k]`. On sectored flash that can share a
  sector with the table and the marks, which cannot be erased at that
  point. So the application makes this copy, when it requests the upgrade
  and before it writes the table. "Requested" then shows that the copy is
  complete, and the bootloader never writes `U[k]`, as now.
- **The table must also be checked against that copy** before the swap
  starts, along with the other pages.
- **A download never writes to the sector with the trailer**, which it does
  now for the largest images.
- **One erase is saved.** "Closed" is in `U[0]`, where the next image
  replaces it, so it does not need to be erased first.
- After an install, `U[0]` still has the first page of the new image, and
  the old image starts at `U[1]`. A tool that lists what is in the slot
  would see a header without the rest of its image.

A modified copy of the model gives the same results as in [What it
survives](#what-it-survives), in all of its cases. It does not model that
`U[k]` shares a sector while the bootloader runs.

## Open questions

### Sequencing and recovery

- When the two images differ in size, can the operations on pages beyond
  the smaller one be dropped?
- What to do when flash matches no valid point in the sequence. The primary
  slot is still started if it authenticates, but nothing else is tried.

### State

- How sectored marks work on parts with ECC, where repeating a write may
  behave differently.
- Whether any of this is CBOR, as first suggested for boot state. The code
  uses a small fixed format so far.

### Hash

- The length of an entry. Accidental collisions are negligible at 8 bytes.
  Finding a page that matches a given entry takes about 2^64 work. Finding
  two pages that match each other takes about 2^32, but only helps someone
  who can choose the contents of the same page in both signed images. The
  operation would then be dropped, and the result would not run and might
  not be recoverable. Longer entries would prevent that. Anyone who can
  only write to the upgrade slot gains nothing from a collision, as they
  can already do the same damage without one. See
  [security.md](security.md).
