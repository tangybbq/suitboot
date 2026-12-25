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
be possible to destroy it by writing to the upgrade slot. The design does
not yet ensure this. The table and the marks are in the upgrade slot, so
they can be forged:

- A forged table with "requested" asks for an install.
- With "started" as well, it claims that an install is already under way,
  so that a check made only before starting would be skipped.
- With "testing", it claims that an unconfirmed image has to be reverted.

A forged "finished" can stop an upgrade, but not start one. In each of the
other cases the bootloader would overwrite a good image in the primary
slot. The result fails authentication, so it does not run, but the device
no longer boots.

On sectored flash, a mark with bad contents looks the same as one that was
interrupted, so the bootloader writes over it. If the contents were forged,
the device may refuse that write, and the bootloader then fails on every
boot. Marks are only looked at with a valid table, so this needs a forged
table too. The primary slot may still hold a complete image, which could be
authenticated and started. This is not decided yet.

## Limiting the damage

This is a proposal. **Before writing any page, whether starting or
resuming, authenticate the image that the primary slot will end up with.**

When resuming, that image is split between the slots. The operation list
shows where each of its pages currently is, so its digest can still be
calculated, by reading the pages from there.

- **It authenticates.** Continue.
- **It does not, but the other image does.** Go the other way, so that the
  primary slot ends up with the image that is valid.
- **Neither does.** Do not write anything, and boot the primary slot if it
  authenticates as it is. It will if the state was forged. If a swap really
  was under way, the device cannot boot.

A forged request can then only have an effect if it comes with a properly
signed image. It costs an extra pass over the image each time a swap starts
or resumes, but not on an ordinary boot.

It does not protect against flash that returns different data when it is
read again. The check before starting the image still does.

## Downgrades

An old image can be properly signed. Someone who can write to the upgrade
slot could supply one, either as an install or in place of the image that a
revert would restore. Authentication does not prevent this. It needs a
version check or a security counter, and a revert must not bypass it.

A revert goes back to an older image by design, so the check cannot simply
require a newer version. One way is to raise a security counter only once
an image is confirmed, so that the previous image is allowed until then and
not after. The first version may not have a security counter, in which case
this is a known gap.

## Open questions

- Whether to adopt the check before writing, and how it interacts with
  recovery when a page is suspect.
- Whether going the other way can conflict with the state marks, and how
  the change of direction is recorded.
- Whether some of the marks should be in the primary slot. That makes them
  harder to forge where it is in internal flash, but on sectored flash a
  revert may erase them.
- What the bootloader does when nothing authenticates: stop, or offer some
  form of recovery, such as over a serial port.
- What anti-rollback support the first version has.
