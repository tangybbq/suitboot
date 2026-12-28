# Security of the upgrade

This covers what happens if someone changes the upgrade slot, in particular
while a swap is interrupted. The upgrade slot is often in external flash,
and is written by the application, so its contents cannot be trusted.

## What is guaranteed

**Untrusted code never runs.** This must hold whatever the flash contains,
other than the bootloader itself and its keys. A malicious change may stop
the device from booting. It must not cause anything to run that has not
been authenticated.

This rests on a few rules:

1. **The image in the primary slot is authenticated on every boot**, just
   before it is started: the signature, and the digest of what is in the
   slot. This is not a build option.
2. **Nothing recorded in flash replaces that check.** The hash table and
   state marks are not authenticated. They decide which pages to copy, but
   never whether an image is trusted.
3. **The check is made after the last write to the primary slot.** A result
   from before a swap, or from the upgrade slot, does not count.
4. **Everything used to start the image is authenticated**, including the
   entry point and load address.
5. **The table and marks are parsed as hostile input.** In particular, the
   size of each image must fit the slots, so that no operation can read or
   write outside them, or write to the table and the marks. A mistake here
   could overwrite something else, and authenticating the image would not
   catch it. A swap is also only resumed if the image that it leads to has
   the size that the table says.
6. **Anti-rollback checks, if enabled, apply on every path**, including a
   revert. See [Downgrades](#downgrades).

**What is past the end of an image is not authenticated.** It can be part
of an older image, or have been interrupted. Nothing in the bootloader
depends on it, and an application must not either. A swap does not copy
anything from past the end of the new image, so what someone puts there
does not get into the primary slot.

These assume that the primary slot does not change from the beginning of
the check until the code runs. See [Running from external
flash](#running-from-external-flash).

## Running from external flash

Some devices execute the primary slot in place from external flash. The
main example is the RP2 family, such as the RP2040. Someone with access to
the board can then replace that flash, or drive its bus, and give the
bootloader one image and the processor another. **This design does not
protect against that**, and there is little that a bootloader could do. A
check only covers what was read at the time, and the code is read again
each time it runs.

- **With either format, a change after the check is enough.**
- **With SUIT, a change during the check is enough too**, as
  [commands.md](commands.md#the-front-end) says. The commands are read
  again after the signature was checked. Hashing the manifest again on each
  read would close this, but not the first case, so it is not done.

An image that is not properly signed is still refused if it was written
before the check, and does not change after that. Protecting against more
than this takes hardware, such as internal flash, or enough RAM to
copy the image there and check the copy. Running from RAM is a separate
mode, which [features.md](features.md) lists.

## What is not guaranteed

**A malicious change can leave a device unable to boot.** While a swap is
interrupted, this cannot be avoided. Each image is then split between the
slots, so both depend on pages in the upgrade slot. If those are destroyed,
neither image can be put back together.

At other times the primary slot holds a complete image, and it should not
be possible to destroy it by writing to the upgrade slot. The table and the
marks are in the upgrade slot, so they can be forged:

- A forged "requested" asks for an install.
- With a forged table and "started", it claims that an install is already
  under way.
- With "testing" instead, it claims that an unconfirmed image has to be
  reverted.

A forged "finished" can stop an upgrade, but not start one.

## Limiting the damage

**Before writing any page, whether starting or resuming, the bootloader
checks the image that the primary slot will end up with.** Two things are
checked:

- **The image authenticates**: its signature, and its digest. When
  resuming, its pages are split between the slots, and are read from
  wherever they are. See [commands.md](commands.md#swap-and-power-loss).
- **Every page of both images matches the hash table**, wherever the swap
  has it now. A new swap has just made the table from them, so this is only
  for one that is resumed. A properly signed image can come with a wrong
  table. The swap would otherwise only find that out when it reached the
  page, with part of the primary slot already overwritten.

Some pages are in both slots, and which one is checked matters:

- **The first page that the swap replaces** cannot be checked. If replacing
  it was interrupted, there may be no sign that the swap had started. The
  copy in the other slot is checked instead, and nothing reads the original
  again. For an install, this is the last page of the old image, or if the
  new one is longer, the page of it that is in the way. For a revert, it is
  the first page of the new image.
- **Pages of the primary slot that the swap leaves alone**, although the
  image that it leads to has them, are checked there and not in the copy.
  They are what will be started. Only an install to a longer image has
  some. Checking the copy could approve a swap that ends with a broken
  image.
- **Pages that a revert repairs** are the other way around. If the old
  image is longer, its end is still in the primary slot, but the new image
  may have written over it. It is always copied again, so the copy is what
  will be started, and is what is checked. What is in the primary slot is
  not looked at. See
  [swap.md](swap.md#repairing-the-end-of-a-longer-old-image).

  An install that is resumed has to check the copy of these pages too. If
  "testing" was lost, the new image may have run already, and written over
  them. If they were checked in the primary slot, the install would be
  refused, and the new image kept although it was never confirmed.

What happens next is the first of these that applies:

1. **The image that the marks ask for passes.** Swap, or continue to. If
   the image in the primary slot does not authenticate, replace it (see
   [swap.md](swap.md#no-old-image-to-keep)).
2. **The primary slot authenticates as it is.** Leave its pages alone, and
   start it. If something was found to be wrong with the request, write
   "finished", so that the application can clean up. This is what happens
   if the state was forged, or if the new image was not signed properly.
3. **Nothing authenticates.** Write nothing, and start nothing. If the
   image that was asked for is accepted later, the swap goes on.

The other image is never swapped back in. That would almost never apply, as
a swap only starts once its image has passed. It can only be refused after
that if the state was forged, the flash was damaged, or the keys changed.

**The primary slot is also tried if the work fails**, such as when a page
matches nothing, or a write is refused. On sectored flash, a mark with bad
contents looks the same as one that was interrupted, so the bootloader
writes over it. If the contents were forged, the device may refuse that
write. The image in the primary slot is then started if, and only if, it
is correctly signed and its digest matches. A failure to write "finished"
does not stop it from starting either. A power loss is not a failure of
this kind, and is always passed up.

If this happens while [preparing the swap](swap.md#preparing-the-swap),
next to the marks, nothing has been swapped yet. The request is then over,
as in case 2, so the application can clean up.

In case 2, and after a failure, an interrupted swap may have left the
primary slot unstable, and there is no way to tell. It is then read as
unstable data, and could change after it was checked. That needs a real
swap to have been interrupted and its upgrade slot to have been damaged as
well.

A forged request can then only have an effect if it comes with a properly
signed image. The checks cost a few extra passes over the images each time
a swap starts or resumes, and nothing on an ordinary boot.

It does not protect against flash that returns different data when it is
read again. The check before starting the image still does.

## Moving a signed image

In a slot with a SUIT envelope, the digest covers only the body. The
header, which says where the body starts, and the padding after it are not
signed. Changing the offset alone makes the check fail, as the body and the
envelope are no longer found. But someone who can write to the upgrade slot
can do more, without a key:

1. Take an image that is properly signed, and move the body and the
   envelope further into the slot.
2. Change the offset in the header to match. Nothing that is signed has
   changed, so the signature and the digest are still good.
3. Put code of their own in the padding, which is now larger.

The vector table is found at the new offset, but the addresses in it are
absolute. The reset vector still points to where the code was linked, and
that is now in the padding. **The device would run the attacker's code.**

**So the caller configures the one offset that images are linked for, and
the SUIT front end refuses any other.** It is the size of the header with
its padding. It follows from the alignment that the vector table needs,
which depends on how many interrupts the SoC has. It is not enough to check
the alignment, as an image can be moved by a multiple of it.

The caller gives the offset along with each key, and it applies to the
images that this key signed. It is normally the same for all of the keys.

The same value has to be used to link the firmware and to sign it. All the
images for a device then have the same offset, including the old one that a
revert goes back to.

This does not apply to the MCUboot format, where the digest starts at the
beginning of the slot and covers the header and the padding.

## Downgrades

An old image can be properly signed. Someone who can write to the upgrade
slot could supply one, either as an install or in place of the image that a
revert would restore. Authentication does not prevent this.

A revert goes back to an older image by design, so it has to be told apart
from a downgrade. **The marks cannot do that**, since they can be forged:
an old image with a "testing" mark looks just like a revert.

Every image has a signed security counter, and **one of three levels is
chosen when suitboot is built**. In Rust, no feature means none, and the
others are `rollback-comparison` and `rollback-counter`. In C, it is which
files in `c/src/rollback` are built.

| Level | What it does |
|---|---|
| None | Any image that authenticates can be installed. |
| Comparison | A new image has to have a higher counter than the current one. |
| Device counter | No image can have a lower counter than the device. |

Many devices have no storage for a counter, and the comparison is for them.
It is weaker, as described below. Having none suits development, where
every build can have a new number and still be replaced by an older one.
Images have the same format at every level, and are always authenticated.

### With a device counter

**The device keeps a counter in storage that the application cannot
lower.**

- **No image is started, or swapped in, if its counter is lower than that
  of the device.** The check is the same for an install, a revert and an
  ordinary boot, so it does not matter what the marks claim.
- **The bootloader raises the device's counter to that of the image in the
  primary slot, but only once no upgrade is under way**, and after the
  image was authenticated. That is on the first boot after it was
  confirmed. That boot first makes sure of the marks that say that the
  upgrade is over, and raises nothing if anything failed.
- **Right before that, the image is authenticated once more, and has to
  have the same counter.** The counter is read from flash after the hash
  over it, so one wrong read could give any number. If that were stored, no
  image might ever start again. This takes one more check of the signature
  and the image, but only in a boot that raises the counter.
- **An image in the primary slot that is too old counts as one that cannot
  be started.** A new one that is allowed can then replace it.

While a new image is being tested, the counter still allows the old one, so
a revert works. After that the old image is refused, whether it comes as an
install or a forged revert.

Some limits remain:

- Between confirming and the next boot, the old image is still allowed. If
  the application confirms and asks for another upgrade before it restarts,
  even an image that is older than the confirmed one is.
- Images with the same counter can replace each other in either direction.
  Whoever signs them has to raise the counter when it matters.
- Forged marks could make the counter rise while an image is still being
  tested. It would then not be possible to revert, but nothing old can run.
- If the primary slot can give something else after it was hashed, an image
  that is too old can start, as [any other
  code](#running-from-external-flash) can. If it can do so twice in one
  boot, at the right reads, the counter can also be raised to a number that
  was not signed, which is final.
- The counter could rise too early if interrupted flash does not keep
  reading the same way, as
  [swap.md](swap.md#assumption-about-interrupted-flash) assumes. On paged
  flash, if "requested" was interrupted and went bad after a second loss,
  an image that is being tested can be left without any marks. It would
  then stay in any case, but the counter makes that final. No single loss
  can do this.

**The platform provides the counter**, with three operations: `read`,
`raise`, and `highest`, which is the largest value that it can store. If
power is lost during a raise, the counter must read as the old or the new
value after that, and must not change again by itself. At this level the
bootloader is started with `boot_with_counter`, and `boot` does not exist.
A caller that is made for another level then does not compile or link.

- **If it cannot be read, nothing is started or swapped in.** There is then
  no way to tell whether an image is too old.
- **If it cannot be raised, the image is still started**, and the caller is
  told. Otherwise a counter that is worn out would stop the device for
  good. Older images are allowed until a raise succeeds, and each boot
  tries again. A power loss is still passed up.
- **A new image with a counter above `highest` is refused before the
  swap.** It would run, but the device could never catch up with it. Some
  counters are made of fuses, and only allow a few updates.
- **If the image in the primary slot is above `highest`**, as it could be
  from the factory, it is started. The counter is not raised at all, and
  the caller is told. Raising it as far as it goes could use up all of the
  fuses, and would not protect that image.
- **Locking the counter is left to the caller**, after `boot_with_counter`
  and before the image is started.

### Comparing with the current image

**Before a swap starts, the new image has to have a higher counter than the
one in the primary slot.** An equal one is refused too. Both images are
authenticated first, so that neither number can be forged.

- A revert is exempt, as it goes back to a lower number by design.
- A swap that is resumed is not compared again, as the primary slot may no
  longer have the whole of the old image.
- If the image in the primary slot does not authenticate, there is nothing
  to compare with, and any new image that authenticates can replace it.
- If that image authenticates, but its counter then cannot be read because
  flash gives something else, the new image is refused. Replacing the old
  one would lose an image that could be started. If the device itself
  fails, the old image is started, and the next boot tries again.

**This prevents mistakes, and refuses an old image that is offered as an
ordinary upgrade. It does not stop someone who can write the marks**, as
they can make an old image look like a revert, or like a swap that was
interrupted. Where nothing can be reverted, as with overwrite only, the
first of these is not possible.

### In both

The counter of an image has up to 64 bits, as SUIT allows that. An image
without a counter is treated as having the lowest one. With the
comparison, it can then never be installed over one that authenticates.

In the MCUboot format the counter is a protected TLV of type `0x50`, with 4
bytes. It is only authenticated by image-match. An image is refused at
every level if it has two of them, one of another size, or one that is not
protected, as other readers of the image could disagree on its counter.

In SUIT it is the manifest's sequence number. The manifest is hashed and
then parsed, before any command, and the number is kept in RAM from then.

In both, the number is therefore read from flash once more after the hash
over it. If the flash gives another number then, the comparison can allow
an image that is not newer, although still one that is signed.

Each front end therefore has an operation that gives the counter, and only
does so once image-match has succeeded. The executor checks an image when
it is told to swap, which is after image-match and before either image
changes. An image that is refused ends the request, as a bad signature
does, so that the application can clean up.

On a Cortex-M4, optimized for size, the comparison adds about 50 to 550
bytes of code, and the device counter about 400 to 1200. The least is with
SUIT, and the most is with the MCUboot format in Rust. This leaves out what
the platform needs for its counter.

## Open questions

- Whether some of the marks should be in the primary slot. That makes them
  harder to forge where it is in internal flash, but on sectored flash a
  revert may erase them.
- How an application can clean up when forged marks also prevent "finished"
  from being written. It is refused as long as an upgrade seems to be under
  way.
- What the bootloader does when nothing authenticates: stop, or offer some
  form of recovery, such as over a serial port.
