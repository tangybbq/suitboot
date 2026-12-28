# Hash swap

This is the working design for the swap: swap-offset, with recovery driven
by a table of hashes instead of a log of progress, and with the new image
at the start of its slot. It is not final. The details depend on the exact
requirements of the exchange algorithm, which are still being worked out.
[Open questions](#open-questions) are at the end.

The Rust and the C both follow this document, with two exceptions:

- Encryption, several images and permanent upgrades are only in the model.
- **Reading no further than the end of each image is only in the model.**
  [What the code does now](#what-the-code-does-now) has the differences.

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
  before it is written, while other flash is unstable. If the image is only
  [replaced](#no-old-image-to-keep), such a reset does not count for the
  pages of the primary slot, but it does for the two pages with the marks
  on paged flash. If the first write of "replacing" was interrupted, either
  page may be the unstable one, and nothing shows which. A reset after the
  other is erased can leave no marks at all.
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

The primary slot is `P`, the upgrade slot is `U`, and `old` and `new` are
the images. They have `n_old` and `n_new` pages.

| | Before | After install |
|---|---|---|
| `old` | `P[0..n_old-1]` | `U[1..n_old]` |
| `new` | `U[0..n_new-1]` | `P[0..n_new-1]` |

The upgrade slot needs one page more than the old image.

**Nothing past the end of either image is ever read.** What is there is
unknown. It can be left from another image, or have been interrupted. On
flash with ECC, reading it can be an error, and on some parts so is reading
flash that is merely erased. The end of an image is usually within a page,
so this applies to the rest of its last page too.

**Some copies overwrite nothing of either image.** Their destination is
past the end of the image that is in that slot. The bootloader makes these
in advance, before the swap starts:

```
if n_new <= n_old:
    for i in n_new-1 .. n_old-1:
        U[i+1] = P[i]    (the end of the old image)
else:
    for i in n_old .. n_new-1:
        P[i] = U[i]      (the end of the new image)
```

If both have the same number of pages, that is one copy, `U[n] = P[n-1]`.
The swap itself is the rest. Each of its copies overwrites a page of one
image with a page of the other. Install works from the end to the
beginning:

```
for i in min(n_old, n_new)-1 .. 0:
    U[i+1] = P[i]    (old page i; only if i+1 < n_new)
    P[i] = U[i]      (new page i)
```

Revert undoes this, from the beginning to the end:

```
for i in 0 .. n_new-1:
    U[i] = P[i]      (new page i; only if 0 < i <= n_old)
    P[i] = U[i+1]    (old page i; only if i < n_old)
```

A revert only has to restore what the swap overwrote. Of the pages that
were copied in advance, that is the source of one at most: `P[n_new-1]`, or
`U[n_old]` if the new image is longer. The other sources are past the end
of the image that is now in that slot, so nothing has written over them.
They hold what the revert would put there, unless the new image wrote to
them in its test boot. So if the old image is longer, a revert ends by
copying the rest of it again:

```
for i in n_new .. n_old-1:
    P[i] = U[i+1]    (old page i)
```

This is not one of the copies of the swap, and has [rules of its
own](#repairing-the-end-of-a-longer-old-image).

These properties matter below:

- Within one install or one revert, each page is written at most once,
  unless it is interrupted.
- Each copy overwrites the source of the one before it. The first one
  overwrites a page that is already in the other slot as well. In an
  install, that is the source of a copy that was made in advance, and in a
  revert it is the first page of the new image, which `U[0]` still has. At
  any moment, only one page of the data that is being moved exists twice.
- **Both images have every page that the swap writes**, each in its own
  place. So it is always known what was there before, and how much of it
  there was. Recovery depends on this. The repair does not count as part of
  the swap here.
- Neither direction writes `U[0]`, or a page of the upgrade slot from
  `U[n_new]` on.

The old image's last page cannot always be copied in advance. If the new
image is longer, `U[n_old]` still has a page of it. By the time that the
swap overwrites that page, its copy is in the primary slot.

The bootloader makes these copies as part of [preparing the
swap](#preparing-the-swap). An application may not be able to. If the
upgrade slot is encrypted, it has no key to encrypt the page with. If there
is a secure and a non-secure image, the one that is running cannot read the
other.

The page after the largest image that fits can share a sector with the
table and the marks, where the bootloader must not erase it. It never has
to. No new image reaches that page, so nothing is there until it is copied
in advance, and [cleaning up](#cleaning-up) has left it blank.

MCUboot's swap-offset puts the new image at the second page instead, and
installs from the beginning to the end. The copies are the same, with the
images exchanged. Starting at the first page means that:

- an application, or a tool that reads the slot, does not need to know
  about an offset
- a download never touches the sector with the table and the marks
- after a revert, the new image is back where it was written

After an install, `U[0]` still has the first page of the new image, and the
old one starts at `U[1]`. A tool that lists what is in the slot would see a
header without the rest of its image.

## Hash table

The table lists a hash of each page of both images. The hash function is
chosen at compile time, and SHA-256 is the first one, cut to the length of
an entry. The length is one constant, provisionally 8 bytes. The table's
header says which function was used.

**A hash covers only what the image has in that page.** For the last page,
that can be less than the whole of it. The table has the size of both
images in bytes, which says how much. Two pages of different lengths then
have different hashes, even if the longer one only has more of the erased
value. That matters for [leaving out copies](#operation-list).

`k` is the number of pages in whichever image is larger. The table has an
entry with two hashes for each of those pages. An entry for a page that one
of the images does not have is zero, and the table is refused if it is not.
The table takes `2 * k * hash size` bytes. With 8-byte hashes that is one
page in 32 for 512-byte pages, and one in 256 for 4 KB pages.

The bootloader builds the table and writes it at the end of the upgrade
slot, when it [prepares the swap](#preparing-the-swap). From then on,
progress is recovered from the contents of the rest of flash. The
application does not read or write the table, so only the bootloader has to
know its format.

A concern was that a revert would erase the table while restoring the
upgrade slot, and so would need a copy in the primary slot. It appears that
it does not. The only page a table could share with an image is the one
after the largest new image, which neither direction writes. One table, in
the upgrade slot, then serves both directions. The primary slot would be
the worse place, as both directions write all of it.

The table starts with a header: the version of its format, the hash
function and the size of each image. A hash covers the header and every
entry, and nothing in the table is used unless it matches. The version is
there because the bootloader itself may be replaced.

The sizes are needed because a revert has only the table to go by. They are
hostile input. Each has to be at least one byte, and no more than the
largest image that fits, before anything is worked out from them. No copy
can then leave the slots, or write to a page with the table or the marks in
it. See [security.md](security.md).

A matching hash does not prove that the table was completely written. The
"started" mark does, since it is only written afterwards.

The table only guides recovery. It does not authenticate anything: the
images are still verified through their own metadata, whichever image
format is in use. The table and the marks can be forged by anyone who can
write to the upgrade slot. See [security.md](security.md).

## Preparing the swap

The application writes the new image and then the "requested" mark, and
nothing else. When the bootloader finds that mark without "started", it:

1. authenticates the new image, and finds the size of each image
2. makes the copies that overwrite nothing (see [Sequence](#sequence))
3. hashes every page of both images, and writes the table
4. writes "started", and begins the swap

The second step can write to the primary slot, but only past the end of the
image there. Both images are still as they were until the end of this, so
if power is lost it can be done again, with exactly the same data. If the
new image is refused, nothing has been written yet. What happens then is
the same as for any other image that is refused (see
[security.md](security.md#limiting-the-damage)).

**Doing it again** depends on the flash. On paged flash, and on memory that
needs no erase, each page is simply replaced. On sectored flash the last
copy and the table can share a sector with "requested", so they cannot be
erased. There, everything is written in order, to space that was blank:

- What was written last may have been interrupted, so it is written again,
  with the same data. This is what the marks do as well (see
  [power-loss.md](power-loss.md)).
- What comes before that is complete, as a later write had started. It is
  compared with what it should be, but not written again. Otherwise, every
  reset at this point would use up some of the rewrites that the device
  allows.
- If anything there differs from what it should be, the request is refused.
  Both images are still whole, so the old one is started, "finished" is
  written, and the application can clean up and try again.

  This includes the copies that are not in that sector. They are complete
  if there is anything in it that is written after them. If not, they are
  made again, whatever they hold.

**The sizes** come from each image's own metadata. If the old one is not
accepted, there is no swap (see [No old image to
keep](#no-old-image-to-keep)).

**Several interruptions can use up the rewrites that the device allows.**
If power is lost during a write, and there is another reset after it was
repeated but before the next write starts, it has to be repeated once more.
Nothing in flash can show that it was already repeated. A device that only
allows one repeat may then refuse it, or damage what is there. The request
is refused, as above, and the device can still be upgraded later.

The marks have the same limit, but there it cannot be handled like this. If
the device no longer allows a mark to be completed, each boot tries again
and fails. The primary slot still starts if it authenticates, but the
upgrade never ends. That takes two interruptions of the same small write,
with no progress between them, which [power-loss.md](power-loss.md) assumes
does not happen.

Something that is not blank only counts in space that cleaning up has
erased. A copy with pages of its own can have old data there. That says
nothing about the steps before it.

**"Started" may only have been lost.** On paged flash, "testing" replaces
it on the same page. If that is interrupted, "requested" is all that is
left, although the pages have been swapped. Making the table again would
then describe the wrong images. So if the table is valid, the bootloader
first looks at the destination of every operation. If any of them no longer
has its old contents, the install had started. The table is left alone, and
the install continues.

If they all do, everything that either image needs is still where it was.
It is then safe to make the copies and the table again, and they come out
the same, whether or not the install had started. It is not enough to look
at the first operation. If the last page of the old image is shorter, and
the new one has the same data that far, that page still holds the old
contents after it was copied.

**The cost at boot** is to hash every page of both images twice. The hash
of the table comes before its entries, and there may be no room in memory
for them all. A new swap then does not compare the pages with the table,
which would take a third pass. A resumed swap still does.

## No old image to keep

If the image in the primary slot does not authenticate, there is nothing to
go back to, and a swap would only save something that can never be started.
It may not even be possible, as a page of it may be unreadable. The slot
can also be empty. The bootloader then replaces it instead:

1. authenticate the new image, at the start of the upgrade slot
2. write "replacing"
3. copy each page of it to the primary slot, `P[i] = U[i]`, up to its end
4. compare the two, and write "finished"

There is no table, no "started" and no test boot. The new image stays whole
in the upgrade slot, so if power is lost, all of this is done again. That
goes on until "finished" is there, whatever is in the primary slot.

**"Replacing" is needed because the primary slot can mislead.** After an
interruption, it can look like the whole new image although its last page
is unstable. It can even look like the old image, if both have the same
page where the old one was damaged. A swap would then leave out that page,
as it does not change, and never make it stable.

- On paged flash, "replacing" is on both pages, so that one is left while
  the other is written. Both are written again on each boot, before the
  primary slot is touched, since either may have been interrupted, and an
  interrupted "finished" may read as valid later. The first to be written
  is one that is not valid.
- On sectored flash, "finished" cannot be erased to start again, and the
  device may not allow it to be completed either. If anything of it is
  there, the slot was complete at some time. The copy is then left as it
  is, but only if every page is the same as in the new image. Otherwise it
  is made again.

**"Finished" is not enough while "replacing" is there**, on sectored flash.
Its first unit may have been interrupted, and read as blank on the next
boot, which then starts the copy again and erases a page. If that boot is
reset, the unit may read as valid, or as something else, on the one after.
Without comparing the pages, the upgrade would count as over, with no image
to start. Only both units together are taken as they are, as the second is
written after the first, once a complete copy was there.

The pages are compared with the new image because it is not enough for the
primary slot to authenticate. What a copy leaves when it is interrupted can
read as the old image, if a page that is blank there was just erased.

What was in the primary slot is lost, so the old image has to fail its
check twice in a row, in case one read was wrong. An error of the device is
not such a failure.

If a valid table shows that a swap had started, that is resumed first, as
an old image could still be put back. It is only replaced if the swap
cannot go on, nothing was written, and the marks do not show that it had
started.

## Operation list

The code calculates the list of flash operations from the table. Each one
copies a page to another, as an erase followed by one or more writes. If
the image ends within the page, only that much is copied, and the rest of
the page is left erased. On memory that needs no erase, the rest is
overwritten with a fixed value, so that nothing is left of a write that was
interrupted.

An operation that would not change the destination is removed from the
list, so that page is not touched at all during the upgrade. **The lengths
have to be the same as well as the data.** If the old page is shorter, the
flash after it may be anything. The new page can be the same as the old one
with only erased values after it, and would then be missing its end. As a
hash covers only what is there, comparing the hashes is enough.

Recovery does not need this rule any more. It only saves wear and time.

The list has to come out the same on every boot, so it is calculated from
the table alone and not from what flash currently holds. The table has what
every page held before and after, so the same rule applies to all of them.

### Blank pages

On parts without ECC, if a page consists entirely of the erased value, the
write must not be attempted. The operation is then only an erase. This does
not apply to parts with ECC.

It also does not apply to memory that needs no erase, such as MRAM. That
has no erased value, so no page is blank, and its erase does nothing. Every
page is written, whatever it contains. Leaving out the write would leave
the old contents in place.

This does not change recovery. An erase that was interrupted may read as
blank, and so look like a finished blank page. But the page has then lost
its old contents, so it is written again like any other.

### Flash that cannot be read once erased

On some parts with ECC, reading erased flash is an error, and there is
another way to ask whether it is erased. Others hide this, and return the
erased value. So a device says whether erased flash can be read, and has a
check for whether a range looks erased (see
[design.md](design.md#decided)). The check works on every device that has
an erased value. It shows nothing about whether the flash is stable, just
as reading the erased value does not.

A swap has no need of it, as it only reads what was written. These are the
other places that can meet erased flash:

| Where | What to do |
|---|---|
| Finding the marks, and "closed" | An error means that the mark is not there. |
| Opening the table | An error means that there is no table. |
| Whether "started" or "finished" had begun to be written | Use the check. |
| How far the copy and the table got, next to the marks | Use the check. What was written before the last piece can be read. |
| Whether cleaning up was done, when requesting an upgrade | Use the check. |
| Whether the space for the copy and the table is blank | Use the check, both for a request and in the bootloader. |
| The primary slot is empty, or was only partly copied | An error means that there is no image. The new one replaces it. |
| Comparing the primary slot with the new image, after replacing | An error means that they differ. |
| A destination whose erase was interrupted | An error means that it lost its old contents. |
| Something after the end of an image | It is never read. |

An error only means this if it is about the contents. Any other error of
the device is passed up, as now.

**A blank page or piece has to be written** if erased flash cannot be read,
as it is part of the image. For a whole page, that is already the rule on
parts with ECC. The copy next to the table leaves out blank pieces on every
part, as nothing would show whether they had been written. Where erased
flash cannot be read, the check shows exactly that, so nothing is left out.

The same applies to whoever writes the new image. A tool that skips blank
pieces leaves an image that cannot be read, and is refused. That includes
the padding after a header.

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

Cleaning up on sectored flash needs it as well, for a loss before it and
another during it, as the end of the upgrade can leave marks that were
interrupted.

The table can also be found partly written, if preparing the swap was
interrupted, or partly erased. Its hash may match on one boot and not on
the next. So the bootloader has to treat its entries as unstable too, and
not only its hash.

## Recovery

1. Calculate the operation list.
2. Compare each operation's destination with its **old contents**, which
   the table has, and find the last one that no longer holds them.
3. That operation had started, so every one before it is complete. It may
   not be complete itself, even if it looks correct. Do it again, and then
   everything after it.

If every destination still holds its old contents, start from the first
operation.

Each destination is read only as far as its old contents went. The swap
only writes pages that both images have, so that is always known, and was
readable.

The rest of the new image's last page is an exception, if the old image
goes further in that page. The new image may have written there in its test
boot. That is only read if "testing" was lost, to see whether the install
had started. An error, or anything else than the old contents, shows that
it had. If it looks like the old contents, that is no different from a page
that was copied and still looks the same, as below.

**A page that looks correct proves nothing.** An earlier design looked for
the first destination that did not match its new contents, and decided from
that one whether to redo the operation before it. That is wrong if an image
ends within a page:

- Say that the old image ends in the middle of `P[0]`, and that the first
  half of the new page is the same. What is in the second half is unknown.
  It could be left from an earlier copy of the same new image, and already
  match.
- `U[1] = P[0]` is interrupted, and `U[1]` looks correct, but is unstable.
- `P[0]` looks as if it had been copied already. So `U[1]` counts as
  complete, and is never written again.

The model finds this after a single loss. The same could happen with whole
pages past the end of the old image, if the swap copied them.

**A page that still has its old contents proves nothing either.** It can
have been copied, if the old image ends within it and the new one has the
same data that far. Recovery may then start one operation earlier than it
has to. That is safe, as the source of that operation is this page, and all
that it needs is still there.

A write that nearly finished, and now reads correctly, belongs to the last
operation that had started, so it is always redone.

An erase that had barely started leaves a page that still reads correctly.
It is used as a source, and then rewritten by its own operation. The hash
is verified again as the data is used (see [Buffer](#buffer)).

A page that is damaged for some other reason looks like an operation that
had started. The pages before it are then not where they should be. The
bootloader compares every page of both images with the table before it
resumes, and refuses to go on. See
[security.md](security.md#limiting-the-damage).

## Repairing the end of a longer old image

If the old image has more pages than the new one, an install leaves
`P[n_new..n_old-1]` as they are. In its test boot, the new image may write
there. It should not, but nothing stops it, and it may use what follows it
as storage. A revert then needs those pages back. `U[n_new+1..n_old]` have
a copy of each, made in advance, that neither direction writes over.

The rules are:

1. **Copy all of them, on every boot that starts or resumes a revert**,
   whatever they hold. Nothing reads them first, so it does not matter if
   that would be an error.
2. **Do it after the copies of the swap, and before "finished".** Once
   "finished" is there, nothing is repaired any more.
3. **It is not evidence of anything.** The repair is not in the operation
   list, and recovery does not look at its destinations.
4. **Check the copy, and not the page.** Until the revert is complete,
   these pages of the old image are taken from the upgrade slot, when it is
   authenticated and when each page is compared with the table. This comes
   before "revert" is written, so if a new revert is refused, nothing has
   been overwritten. A revert that is resumed checks again.

**Only copying the pages that differ is not safe.** A page can look right
and be unstable, for two reasons:

- The new image began to erase or write it, and was interrupted. The page
  is then left alone, and the old image is started from it. This takes no
  loss in the bootloader at all.
- The repair itself was interrupted. The next boot sees a page that
  matches, and leaves it. That fails after one loss, even if all that the
  new image left behind was stable.

There is nothing to tell these pages from good ones. A later page that was
repaired is not evidence either, as it may just not have been damaged. So
there is no shorter way to resume, and the repair always starts again.

**The cost** is one more erase and write for each of those pages in a
revert, and again on each boot that resumes it. That is what the swap does
to every other page that differs, so a revert costs no more than if the new
image were as long as the old one. It takes longer if the old image is much
longer. Anything that the new image stored there is lost. An upgrade that
is confirmed pays nothing. On sectored flash, each of these pages has
sectors of its own, so erasing them does not touch anything else.

**A loss in the repair** leaves at most the page that it was writing
unstable, and the sources are untouched. The next boot repeats the last
copy of the swap, and then the whole repair. So the repair always starts
again from sources that nothing has put at risk. If the old copies in the
upgrade slot cannot be used, the revert is refused even if the pages in the
primary slot look right, as there is no way to know that they are stable.

**An install does not need this.** Before it starts, the bootloader makes
every copy past the end of the old image, whatever is there, and writes
"started" after that. No application runs from then until "testing", when
all of the new image is in place.

**A confirmed image is left alone.** The old one is not needed any more,
and what is past the end of the new one may be its data. The next upgrade
reads none of it, but may write over it.

The rest:

- With several images, the pages of each pair are repaired after the swap
  of that pair. All of the old images are checked before any of this.
- If the upgrade slot is encrypted, the copy is decrypted with the old
  image's key, like any other page of it.
- If erased flash cannot be read, a blank page has to be written here too.
- The new image can also write to the rest of its own last page. The swap
  replaces that page in a revert, and reads only the new image's part.

**What this does not cover** is an application that writes to the upgrade
slot in its test boot, or to pages of its own image. Damage there can stop
the revert, or lose an image. It cannot make something run that is not
authenticated:

- If a page of the old image or the table is destroyed, the revert is
  refused. The new image is started if it still authenticates, although it
  was never confirmed. The request is then over.
- If "testing" is destroyed, nothing asks for a revert, and the new image
  stays. A mark can also be forged.
- If a page of the old image looks right but is unstable, the check can
  pass, and the page can go bad after the primary slot was overwritten. A
  device may then be left unable to boot.

An application has to leave the upgrade slot alone until the upgrade has
finished, other than to confirm.

## Why A, B, A is acceptable here

[power-loss.md](power-loss.md) does not allow returning to a location
without a specific argument. This swap does so at every step: copy A to B,
then overwrite A. The argument is:

- If A no longer holds its old contents, the overwrite had started, so the
  copy in B is complete.
- If A still holds its old contents, it is a valid source for redoing the
  copy. This is so even if the overwrite did complete.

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
| requested | application | after the new image | shows that the image is complete |
| started | bootloader | after the copies in advance and the table | shows that those are complete, and that the images may be split |
| testing | bootloader | after the last install step, before booting | shows that the install completed, and that the test was attempted |
| confirmed | application | once it is satisfied | decides against a revert |
| revert | bootloader | before the first revert step | makes the decision firm |
| replacing | bootloader | before the first page, if there is [no old image to keep](#no-old-image-to-keep) | shows that the primary slot has to be written again |
| finished | either | after confirming, or after the last revert step | shows that nothing is left to do |

"Started" is needed to survive a single loss on paged flash. The model
finds no difference without "revert", but it takes no space of its own, and
a revert which has begun then does not depend on "testing".

At boot, the first of these that applies decides what to do. In every case,
"boot" includes authenticating the image in the primary slot first. A swap
only starts or resumes once the image that it leads to has been checked,
and [security.md](security.md#limiting-the-damage) has what happens if that
fails. The check comes before "started" or "revert" is written:

1. "Finished" or "closed" (see [Cleaning up](#cleaning-up)) is present, or
   there are no marks: boot the primary slot. An ending that was
   interrupted is completed first, as each encoding describes. While
   "replacing" is there, "finished" may [not be
   enough](#no-old-image-to-keep).
2. "Replacing" is present: copy the new image again, write "finished", and
   boot.
3. "Revert" is present, or "testing" without "confirmed": write "revert",
   run or resume the revert, write "finished", and boot.
4. "Confirmed" is present: write "finished", and boot.
5. "Started" or "requested" is present: [prepare the
   swap](#preparing-the-swap) if it was not, write "started", run or resume
   the install, write "testing", and boot. If there is [no old image to
   keep](#no-old-image-to-keep), replace it instead.

If a swap needs a table, and there is no valid one, the state did not come
from losing power. The primary slot is then booted if it authenticates, and
"finished" is written, as for any other state that is wrong.

A mark found at boot may have been interrupted, and may later go bad. How
each encoding deals with this is described below. On paged flash, "started"
and "revert" are written again before they are acted on. "Confirmed" is
not, since that would put a good mark at risk.

The new image gets one test boot. A test boot that loses power before the
new image runs is reverted. That cannot be avoided with a single attempt,
because the mark has to come before the boot.

### Permanent upgrades

An upgrade can be requested without a test boot. "Requested" says so, and
the bootloader copies that to the table, since "requested" may be replaced
before the upgrade ends. After the install it then writes "finished"
instead of "testing".

On paged flash, "finished" replaces "requested". If that is interrupted,
"started" is the only mark left. The bootloader has to write "requested"
again before it writes "started" again, or it could lose both.

### No upgrade ID

The marks mean the same in every upgrade. Nothing ties them to one table or
image, so old marks would count for a new upgrade. They are erased before
each one, by [cleaning up](#cleaning-up), and a request is refused if any
are still there.

Each mark had an ID before, which was the hash of the table. "Requested"
now comes before there is a table, and the application may not be able to
read one. The ID was only an extra safeguard, as installing the same image
again gave the same one. The version of the image was considered instead,
but versions are reused in practice, and it would tie the swap to an image
format.

### Cleaning up

The application cleans up before it writes a new image to the upgrade slot,
and may do so as soon as an upgrade has finished. This is refused while an
upgrade is under way. It is also how to start again after a request that
was not completed.

Marks that are left must never give a wrong answer while others are being
erased. The order depends on whether an upgrade has finished:

- **After an upgrade, on paged flash or memory that needs no erase:**
  "finished" is on both pages (see [Paged encoding](#paged-encoding)).
  Write it again on page A, then erase page B, the table, and page A last.
  The first step matters. Page A may have been interrupted, and could later
  read as the mark that was there before. Until it is written again, page B
  shows that the upgrade is over.
- **After a request that was not completed:** erase the page with
  "requested" first, and then the rest. It may have been interrupted, and
  only look as if it is not there. If it counted again later, some of what
  it needs could be gone.
- **Memory that needs no erase** is overwritten, as an erase does nothing.
- **Sectored flash:** the table and the marks are in the same sector, and
  an interrupted erase could leave any of them readable. So first replace
  `U[0]` with a "closed" mark. That page is not needed once the upgrade has
  finished. Then erase the sector with the marks. "Closed" means the same
  as "finished", and nothing else counts while it is there. It stays until
  the next image is written over it. If the table and the marks take
  several sectors, the ones with marks are erased first. After an upgrade
  the order does not matter, since "closed" is complete before the first of
  them. The model only covers one sector.

If power is lost before the request is complete, the application cannot
tell whether an erase had finished, so it cleans up again. The new image
that it wrote is not affected, since an upgrade that was never requested
does not need "closed". After an upgrade that finished, "closed" replaces
the first page of what is in the slot.

If this is interrupted, the erase may have started, which shows that
"closed" is complete, and it must not be put at risk. So it is only written
if every unit of "finished" is valid, and either every unit of "requested"
is too, or "closed" is not there. The last part is for a "requested" that
was itself interrupted. This does not use the table, as there is none after
a request that was refused.

### Paged encoding

Two pages at the end of the upgrade slot hold the marks. Each contains one
mark at a time, with its state, and a hash that covers the whole page. The
hash table has pages of its own, and the primary slot has no
trailer.

| Page | Marks |
|---|---|
| A | started, testing, confirmed, replacing, finished |
| B | requested, revert, replacing, finished |

Writing a mark replaces the one before it on that page. If that is
interrupted, both are lost, but what is left on the other page always leads
to something that is safe to repeat:

- **"Started" is lost.** "Requested" is still there, and nothing has been
  swapped. The swap is prepared again.
- **"Testing" or "confirmed" is lost.** "Requested" is still there. The
  install is resumed, finds that there is nothing left to do, and the image
  is tested again.
- **"Revert" is lost.** "Testing" is still there, so the revert is chosen
  again.
- **"Finished" is lost after a revert.** This is the same, and the revert
  finds nothing left to do.
- **"Replacing" is lost.** The other page has it too, or "requested". The
  copy is made again, from the beginning.
- **"Confirmed" and "finished" are both lost.** There are no marks, and the
  primary slot is booted, which is the confirmed image.

**"Finished" is then written on page A as well**, once it is complete on
page B. Either one shows that the upgrade is over. Without this, an
interrupted "testing" on page A could later read as the "started" that it
replaced, as the assumption ends with the upgrade. If "finished" on page B
was then lost while cleaning up, the upgrade would start again. The
simulator found this.

A boot that finds "finished" on page B but not on page A writes both again,
page B first. Page B may only look complete, and what is on page A still
leads to the same result. If only page A has it, cleaning up had started,
and nothing is written.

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
that it can be found before the size of the images is known. The copy in
the page after the largest image can use the rest of the sector, up to the
last write unit before the space. That limits the size of an image, so an
image that has as many pages as fit always ends before that point in its
last page.

Nothing else has to be done for this limit, as only what an image has in a
page is read, hashed or copied. The end of the new image's last page can
hold anything. The model does not have this limit, but it does have pages
that an image only uses part of.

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
- For "replacing", one valid unit is enough to go on. The device may refuse
  to write the other, and there is no old image to start instead.

There are seven marks in the trailer, so they take 14 units. "Closed" is in
`U[0]`.

One unit for each mark would survive a single loss, but not two.

## Encrypted upgrade slot

If the upgrade slot is encrypted, each image has its own key, and a page
looks different in each slot. The primary slot is not encrypted. The swap
is the same, with these rules:

- The bootloader knows how a page of either image should look in either
  slot. It decrypts what it reads from the upgrade slot before it compares
  it with the table, using the key of the image that should be there.
- The operation `P[i] = U[i]` is left out if the page is the same in both
  images, as before.
- The operation `U[i+1] = P[i]` is not left out, as the same contents are
  encrypted differently for each image.
- An encrypted page always has to be written, even if its contents are
  blank.

Only the bootloader can apply the second rule, as an application without
the keys could not see that two pages are the same. With the recovery
above, it is not needed for safety. The model gives the same results
without it. With the earlier recovery, it failed after a single loss.

## Several images

Images that depend on each other have to be installed, confirmed and
reverted together. There is a pair of slots for each, and **one set of
marks for all of them**, in the first upgrade slot. Each upgrade slot has a
table for its own pair. There is then only one decision to record, and it
cannot be different for two images.

- Preparing makes the copies in advance for every image, then writes every
  table, and then "started".
- An install or a revert swaps one pair after the other. Each finds its own
  progress from its hashes. A pair that was already done only repeats its
  last operation.
- Whether an install had started, if that mark was lost, is seen from the
  operations of every pair.
- Cleaning up after a request that was not completed erases the marks
  before any table.

Still to be worked out are how a request says which images it is for, how
an application can use marks in a slot that it cannot write, and how the
dependencies are checked.

## What has been checked

[../model](../model/README.md) explores every state that small images can
reach, with power lost during any erase or write, and finds the fewest
losses that cause a failure. It does not replace the simulator or a proof.

The two images have separate sizes, and every pair of sizes is tried:

- **For the swap alone**, from one to three pages, with every pattern of
  repeated and blank pages. Either image, or both, can end halfway through
  its last page.
- **For the whole upgrade**, one or two pages with every pattern of whole
  pages. There are also a few patterns with one to three pages, where
  either image can end halfway through its last page.

What is past the end of an image is marked as unknown at the start, and the
model fails if anything reads it. It fails at once on the design that the
code has now, where both images count as having the pages of the larger
one. In a second set of checks, what is past the end reads as exactly what
a copy would put there, but is unstable.

The swap alone, with the table and direction taken as given, survives:

| Without the assumption | With the assumption |
|---|---|
| 1 loss | any number |

This is the same if erased flash cannot be read, and if what is past the
end happens to look right.

The whole upgrade includes the request, preparing the swap, the marks, a
confirm or a revert, cleaning up, and a second upgrade. A wrong result
means that a confirmed image is reverted, a reverted one comes back, or a
request is ignored, although a valid image still boots. Both upgrades have
the same images, so nothing tells old marks from new ones. The number of
losses survived is:

| Encoding | Without: any failure | With: any failure |
|---|---|---|
| Paged, grouped as above | 1 | any number |
| No erase, grouped | 1 | 2 |
| Sectored, 2 units per mark | at least 1 | 2 |

Images of up to three pages that can end within a page survive one loss
with each encoding, and any number on paged flash with the assumption. They
were not tried with more losses otherwise. One loss is also survived if
erased flash cannot be read, on paged and on sectored flash, and with
"replacing".

These give the same results as far as they were tried. All were tried with
one loss without the assumption, and none failed. With it, on paged flash:

| Variation | Images | Survives |
|---|---|---|
| Encrypted upgrade slot | 1 or 2 pages | any number |
| Two images upgraded together | 1 page each | any number |
| Permanent upgrade | 1 or 2 pages | any number |

Two pairs of images, where one gets longer and the other shorter, were only
tried with one loss, on paged and on sectored flash.

Replacing an old image that cannot be started also survives any number,
with images of one or two pages. It was tried with the first page damaged,
with the last one, and with a primary slot that starts out unstable. There,
a reset between the erase and the write of a page of the primary slot does
not count as a loss. On sectored flash, only one loss was tried.

Each rule for images of different sizes was left out in turn, to see that
something fails without it:

| Rule left out | Fails after |
|---|---|
| Take each image to be as long as it is | no loss: reads past the end |
| Do not copy the old image's last page in advance if the new one is longer | no loss: the new image is damaged |
| Look for old contents that are gone, not for the first wrong page | 1 loss |
| Only leave out a copy if both pages have the same length | no loss |
| Look at every operation if "started" may have been lost | 1 loss |
| On sectored flash, do not take what is in a page of its own as evidence | no loss |
| Use the check for erased flash, if that cannot be read | no loss |
| Write blank pieces, if erased flash cannot be read | no loss |

The copies that overwrite nothing could also be the first ones of the swap,
instead of being made in advance. That survives just as much, but only if
recovery knows that their old contents are unknown, and never takes their
destination as a sign of anything:

- If unknown contents show that a copy had started, the copies before it
  are left out, and the image is incomplete without any loss.
- If the last copy that looks correct is redone, as the earlier recovery
  did, then the ones before it are not. With one page in the old image and
  three in the new one, `P[1]` and `P[2]` can both look correct from an
  earlier upgrade that was interrupted. `P[2]` then stays unstable, and the
  image is started. This also needs no loss.

Making them in advance needs no such exception, so that was chosen.

**The repair** was checked with a new image that writes past its end in the
test boot. Each page of the old image there is left alone, or reads as
something else, as erased or as bad, or still looks right but is unstable.
The rest of the new image's last page can also match what the old image had
there, or not, or be unstable. The swap alone, with all the patterns up to
three pages, gives the same results as above. Whole upgrades were tried
with a few patterns, and none failed:

| Encoding | Images | Without | With |
|---|---|---|---|
| Paged, grouped | 1 to 3 pages | at least 1 | any number (some sizes) |
| No erase, grouped | 1 to 3 pages | at least 1 | not tried |
| Sectored, 2 units per mark | 1 to 3 pages | at least 1 | at least 2 (old 2 pages, new 1) |

One loss is also survived if erased flash cannot be read, with an encrypted
upgrade slot, and with two pairs of images. With the assumption, paged
flash was tried with one and two pages in either order, two in both, and
three in the old image and one in the new one.

Each rule of the repair was left out in turn, without the assumption:

| Rule left out | Fails after |
|---|---|
| Repair at all | no loss: the old image is broken |
| Check the copy, and not the page | no loss: the revert is refused |
| Copy a page that looks right | no loss: an unstable page is started |
| The same, if all that the new image left is stable | 1 loss |
| Not evidence: what is there does not show that a copy had started | no loss: the swap is left out |

More losses on sectored flash were not tried for any of these. Each copy
and the table are a single write in the model, so it does not cover how a
longer one is resumed. That is left to the simulator.

For sectored flash, the last figure is from one-page images. With two
pages, two losses were survived and more were not tried. The failure needs
a third loss after the upgrade has finished, when the assumption no longer
applies.

That limit does not come from how often the device allows a write to be
repeated, and a third unit for each mark does not raise it. It comes from
marks that were interrupted near the end of an upgrade, and go bad after
it.

The model never interrupts a repeated write, as in
[power-loss.md](power-loss.md). A device that allows more repeats would
survive more losses that all hit the same write.

Two other paged encodings were considered: a page for every mark, which
takes five, and three pages used in turn. Neither always gives the right
result after two losses, and both can then fail to boot.
`swap_model.py --all` checks them.

**Memory that needs no erase** gives the same results as paged flash for
the swap alone. The marks, which are overwritten in place, can fail after
three losses. An interrupted "finished" on page A reads correctly at first,
and later as the "started" that was there before. Page B is then written
again, as above, and the third loss interrupts that. Nothing in flash shows
which of the two pages was the good one. With an erase, "started" is gone
before anything is written over it.

The argument for recovery still holds, since it only needs to know whether
an operation had started, and not whether that was an erase or a write. Two
differences matter:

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
with the copy of the old image's last page. This is needed for small
devices, with as few as three 128 KB sectors in total: one for the primary
slot, and two for the upgrade slot. The image is then limited to a little
less than one sector. An image larger than one sector needs at least five,
two and three.

## What the code does now

The Rust and the C still treat both images as if they had the size of the
larger one:

- Both images count as having `k` pages, the number of the larger one.
  Every one of those is read, hashed and copied, up to its end. If one
  cannot be read, the upgrade is refused. The old image still starts, but
  may never be replaced by a longer one.
- Only one copy is made in advance, `U[k] = P[k-1]`.
- There is no separate repair. A revert treats what is past the end of the
  new image as part of it. If the new image wrote there, those pages no
  longer match the table, and the revert is refused.
- The table has `k`, and not the two sizes.
- Recovery looks for the first page that is not correct, and decides from
  its old contents whether to redo the operation before it. That is right
  as long as every page is compared in full.
- If "started" may have been lost, only the first operation is looked at.
- In a page that is limited, what is past the limit counts as erased. The
  new image's last page has to be blank there. A request checks this, and
  so does the bootloader.
- When there is no old image to keep, whole pages of the new one are
  copied.
- If erased flash cannot be read, both images should fill their pages and
  be equally long. Otherwise what is read can include something erased,
  after the end of either image. The upgrade is then refused, and the old
  image still starts. An image of the largest size is always refused if
  that does not fill its last page.

## Open questions

### Sequencing and recovery

- What to do when flash matches no valid point in the sequence. The primary
  slot is still started if it authenticates, but nothing else is tried.

### State

- How sectored marks work on parts with ECC, where repeating a write may
  behave differently. The first copy and the table now depend on this too.
  Until "started" is written, the bootloader could instead erase the sector
  and drop the request, as the old image is still in place.
- How a request that has not started can be cancelled. The application
  could write "finished".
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
