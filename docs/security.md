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
   number of pages must fit the slots, so that no operation can read or
   write outside them. A mistake here could overwrite something else, and
   authenticating the image would not catch it.
6. **Anti-rollback checks apply on every path**, including a revert. See
   [Downgrades](#downgrades).

These assume that the primary slot cannot be changed between the check and
the code running. If it is in external flash and is executed in place,
someone who can control that flash while the device runs can defeat the
check. That is outside what this design can prevent.

## What is not guaranteed

**A malicious change can leave a device unable to boot.** While a swap is
interrupted, this cannot be avoided. Each image is then split between the
slots, so both depend on pages in the upgrade slot. If those are destroyed,
neither image can be put back together.

At other times the primary slot holds a complete image, and it should not
be possible to destroy it by writing to the upgrade slot. The table and the
marks are in the upgrade slot, so they can be forged:

- A forged table with "requested" asks for an install.
- With "started" as well, it claims that an install is already under way.
- With "testing", it claims that an unconfirmed image has to be reverted.

A forged "finished" can stop an upgrade, but not start one.

## Limiting the damage

**Before writing any page, whether starting or resuming, the bootloader
checks the image that the primary slot will end up with.** Two things are
checked:

- **The image authenticates**: its signature, and its digest. When
  resuming, its pages are split between the slots, and are read from
  wherever they are. See [commands.md](commands.md#swap-and-power-loss).
- **Every page of both images matches the hash table**, wherever the swap
  has it now. A properly signed image can come with a wrong table. The swap
  would otherwise only find that out when it reached the page, with part of
  the primary slot already overwritten.

One page is left out of the second check: the first that the swap replaces.
That is the last page of the primary slot for an install, and the first for
a revert. The upgrade slot already has a copy of it, which is checked
instead, and nothing reads the original. It cannot be checked. If replacing
it was interrupted, there may be no sign that the swap had started.

What happens next is the first of these that applies:

1. **The image that the marks ask for passes.** Swap, or continue to.
2. **The primary slot authenticates as it is.** Leave its pages alone, and
   start it. If something was found to be wrong with the request, write
   "finished", so that the application can clean up. This is what happens
   if the state was forged, or if the new image was not signed properly.
3. **The other image passes.** Go the other way, so that the primary slot
   ends up with an image that is valid, and then write "finished".
4. **Nothing authenticates.** Write nothing, and start nothing.

Case 2 has to come before case 3. If nothing has moved yet, the other
direction looks complete except for its last copy. Repeating that would
write to a primary slot that may be good.

Case 3 is not tried after an error from the device, as the first image may
be good. If it is interrupted, the marks still ask for the first image. The
next boot finds the same things wrong with it, and comes to the same
decision.

Case 3 has limits:

- **It does not help if a page is damaged**, with one exception. Both
  images have to match the table, so one bad page rules out both
  directions. The exception is the page that the check leaves out. If that
  is damaged and the new image is refused, the old one is restored from the
  copy.
- **One power loss in its last copy may not be recovered.** If the page
  then reads correctly, the next boot takes case 2 and starts the image,
  without writing that page again. It may go bad later. An image that is
  not accepted still never runs.

A swap only starts once the first image has passed, so it can only be
refused later if the state was forged or damaged, or the keys changed. Case
3 may not be worth having, and dropping it is an open question.

**The primary slot is also tried if the work fails**, such as when a page
matches nothing, or a write is refused. On sectored flash, a mark with bad
contents looks the same as one that was interrupted, so the bootloader
writes over it. If the contents were forged, the device may refuse that
write. The image in the primary slot is then started if, and only if, it
is correctly signed and its digest matches. A failure to write "finished"
does not stop it from starting either. A power loss is not a failure of
this kind, and is always passed up.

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

## Downgrades

An old image can be properly signed. Someone who can write to the upgrade
slot could supply one, either as an install or in place of the image that a
revert would restore. Authentication does not prevent this.

A revert goes back to an older image by design, so it has to be told apart
from a downgrade. **The marks cannot do that**, since they can be forged:
an old image with a "testing" mark looks just like a revert.

This is decided, but comes after the first version, which has no rollback
protection. **The device keeps a counter in storage that the application
cannot lower**, and every image has a signed security counter.

- **No image is started, or swapped in, if its counter is lower than that
  of the device.** The check is the same for an install, a revert and an
  ordinary boot, so it does not matter what the marks claim.
- **The bootloader raises the device's counter to that of the image in the
  primary slot, but only once no upgrade is under way**, and after the
  image was authenticated. That is on the first boot after it was
  confirmed.

While a new image is being tested, the counter still allows the old one, so
a revert works. After that the old image is refused, whether it comes as an
install or a forged revert.

Some limits remain:

- Between confirming and the next boot, the old image is still allowed.
- Images with the same counter can replace each other in either direction.
  Whoever signs them has to raise the counter when it matters.
- Forged marks could make the counter rise while an image is still being
  tested. It would then not be possible to revert, but nothing old can run.
- An image without a counter has to be treated as having the lowest one.

The platform provides the counter, and has to make raising it safe against
a power loss. **Without such storage, comparing versions only prevents
mistakes.** A new image could be required to be newer than the one in the
primary slot, but a revert has to be exempt, and it can be forged.

In the MCUboot format the counter is a protected TLV, which is only
authenticated by image-match. In SUIT it is the manifest's sequence number,
which is authenticated before any command.

To leave room for it, the front end can supply a value that is read after
image-match, the executor is the only way to start an image, and `boot`
knows when no upgrade is under way.

## Open questions

- Whether to drop case 3 under [Limiting the
  damage](#limiting-the-damage), where the other image is put back.
- Whether some of the marks should be in the primary slot. That makes them
  harder to forge where it is in internal flash, but on sectored flash a
  revert may erase them.
- How an application can clean up when forged marks also prevent "finished"
  from being written. It is refused as long as an upgrade seems to be under
  way.
- What the bootloader does when nothing authenticates: stop, or offer some
  form of recovery, such as over a serial port.
