# MCUboot features

This lists what MCUboot can do, and how each part fits this design. It was
checked against the Kconfig options, configuration macros, image flags, TLV
types, hooks and documentation of MCUboot at `af2c08fd`, from December
2026. It is not a promise to have every feature, and it does not follow how
MCUboot does any of them. [../PLAN.md](../PLAN.md) has the work.

- [What is hard to change later](#what-is-hard-to-change-later)
- [What does not fit yet](#what-does-not-fit-yet), which is what could
  become a corner
- [All features](#all-features)
- [Flags and TLVs](#flags-and-tlvs)

## What is hard to change later

A bootloader is often never updated after it ships. The application is. So
what they have in common is what matters most:

- the format of the table and the marks in the upgrade slot
- the order in which the application does things, such as making the first
  copy before it requests an upgrade
- which images the bootloader accepts

Everything else is internal, and can be changed as features are added. That
costs work, but does not affect devices in the field. Nothing has shipped
yet, so all of it can still be changed.

**The table has reserved space, but it is not checked.** Its header has 10
bytes that are written as zero and ignored when read. If one of them gets a
meaning, an older bootloader would ignore that and do something else, such
as reverting an upgrade that was meant to be permanent. A bootloader has to
refuse a table with reserved bytes that are not zero, or every such change
needs a new version. The marks have the same problem.

## What does not fit yet

None of the answers below are decided. "Proposed" is a suggestion that has
to be worked out, and tried in the model if it changes the swap.

### Permanent upgrades

The application, or serial recovery, asks for an upgrade that is never
reverted. The marks cannot say this. "Confirmed" cannot be written early,
as it means that there is nothing left to install.

**Proposed:** a flag in the header of the table. The hash of the table
covers it, so no new mark is needed. After the install, the bootloader
writes "finished" instead of "testing".

### Several images

MCUboot has a pair of slots for each image, and an image can require a
minimum version of another. Here, everything is for one pair: the layout,
the marks, the two components, and the one place to start.

The hard part is images that depend on each other. They have to be
installed, confirmed and reverted together, whenever power is lost. If each
pair has marks of its own, some can say "confirmed" and others not.

**Proposed:** one set of marks for the whole upgrade, always in the same
slot, and a table for each image. The ID that the marks use would cover all
of the tables. Each swap still finds its own progress from its hashes, so
there is only one decision to record. Images that are independent could
still be upgraded one at a time.

Also needed:

- Every image is authenticated on each boot, and not only the one that is
  started. `boot` has to say where each of them is.
- Keys and security counters can differ for each image.
- Dependencies are checked against the images that there will be after the
  upgrade, before anything is written. In SUIT this is condition-version.
  The version is only authenticated after image-match.

### Encryption

Only the upgrade slot is encrypted, so each page has two forms. The device
has a key that unwraps the key of each image. The application may have
neither.

- **The table can stay as it is.** The application can hash the new image
  as it was delivered, which is encrypted, and the old one as it runs,
  which is not. The bootloader has the keys, so it can convert what it
  reads to the form that was hashed.
- **The application cannot make the first copy.** It copies the last page
  of the old image to the upgrade slot, and that would be in the clear.
  Moving the new image to the start of the slot is what gave this step to
  the application. The bootloader would have to do it instead, after
  "requested", and recover if that is interrupted.
- **Pages that do not change can no longer be found from the table.** A
  page that is the same in both images has two different hashes, as one is
  of the encrypted form. The copy to the primary slot is then not left out,
  and looks complete before it has started. As recovery only repeats the
  last copy that looks complete, it could miss the one before that, which
  was really interrupted. The bootloader may be able to notice by
  decrypting the source, which is still there at that point.
- **The old image needs a wrapped key too**, or it cannot be encrypted as
  it moves. The first image on a device has to be signed with that in mind.

Both the first copy and the unchanged pages have to be tried in the model
before this is decided. Until then, what the application does for a request
may still have to change.

Also:

- This waits until at least one signature algorithm works, and may well
  wait for SUIT. It does not have to be compatible with MCUboot, whose
  encryption has known weaknesses.
- **The signature is over the plaintext**, and is always needed, as the
  image that runs is not encrypted. An authentication tag would add nothing
  to it.
- **A cipher with a tag does not suit a swap.** The whole image is never in
  memory, so data would be used before its tag was checked. A resumed swap
  also has to decrypt a page on its own.
- **The current SUIT drafts do not require one.** Section 8 of
  `draft-ietf-suit-firmware-encryption-26` describes swapping sector by
  sector, with a cipher that has no tag, and requires the image digest to
  be used instead. Four of the profiles in `draft-ietf-suit-mti-23` use
  AES-CTR.
- **The check before a swap costs more.** The image has to be decrypted to
  calculate its digest, and again as it is copied. The draft calls the
  first a "dummy decrypt".
- **The key of an image must never be left in the clear** in the upgrade
  slot. It does not have to be, as an image can be read, with its metadata,
  while it is split between the slots.

### Modes that do not swap

| Mode | What it needs |
|---|---|
| Overwrite only | The copy command. The upgrade slot stays complete, so an interrupted copy can start again. A signed older image can only be stopped by its version or counter, as nothing is kept to revert to. |
| Direct-XIP | To start an image from either slot. |
| RAM load | To copy an image to RAM, and authenticate it *there*. |
| Single slot, firmware loader | A layout without an upgrade slot, or with a second slot that has a different purpose. |

What stands in the way:

- **The executor only starts component 0, in the primary slot**, and a
  layout always has two slots. The rule that matters is that an image was
  authenticated where it will run, since the last write to it.
- **Choosing the newer of two slots needs the version**, which is not
  authenticated until image-match. A wrong choice does no harm if the image
  that was chosen then has to match.
- **A test boot without a swap has no table**, so the marks need another
  ID, and each slot needs marks of its own. The digest of the image could
  be the ID. The code for the marks takes any ID.
- **RAM can be given as a device that needs no erase.** The place to start
  is then a device and an offset, as it is now. The load address in the
  header is not authenticated before the copy, so the copy must be limited
  to a region that the platform gives, and the address checked afterwards.

### Images that change as they are installed

A compressed image has one size and digest in the upgrade slot, and others
in the primary slot. The executor has a digest for each component, but only
one range for the content of both. It would need one for each.

A compressed image cannot be swapped page by page, so this needs overwrite.
In the MCUboot format the decompressed image has a second digest and
signature, and the bootloader has to write new metadata for it.

### An empty primary slot

MCUboot can install the first image from the upgrade slot. Nobody has made
a request then, as there is no application.

**Proposed:** the bootloader makes the request itself, and marks it as
permanent. This uses the application's operations, so it needs no new
recovery. It is only allowed if nothing in the primary slot authenticates.

### What the platform provides

`boot` is given devices, a layout, keys and a buffer. Several features need
more from the platform, and each would add another argument:

- security counters: read, raise, and perhaps lock before the image starts
- the vendor and class that this device accepts
- keys that are in hardware, or only known by their hash
- the RAM that an image may be loaded to
- being told what is happening, for a status light or a log
- feeding a watchdog during long work

**Proposed:** one interface for all of these, a trait in Rust and a struct
of functions in C, like the one for flash. Each has a default for a
platform without it. A missing counter must not be mistaken for one that
allows everything, if images are required to have one.

### What the caller is told

`boot` only gives a place to start. Measured boot, sharing data with the
application and locking a counter need more: the digest, the version, the
counter, the key that was used, and the boot record. Reading these again
later would not be safe. They have to be collected after image-match, and
returned with the place to start.

### Fault injection

A glitch can skip an instruction or change a value. MCUboot has four levels
of protection: values that are far apart instead of true and false, checks
that are repeated, a count of the calls that were made, and random delays.

This affects the style of all code that leads to starting an image, in both
languages. Success in C is now zero, and "verified" is a `bool`. Both are
easy to produce with a glitch. A Rust compiler may also remove a repeated
check. The more code there is, the more this costs to add. The number of
places is small, as only `invoke` can give a place to start.

### Keys

- **Only the hash of the key is on the device.** The key is then in the
  image, in the PUBKEY TLV, and can be used if its hash matches. Now a key
  in the image is never used, and a signature needs a key hash before it.
- **The key is only known by an ID**, in a secure element or a trusted
  environment. The C now uses PSA, so this is another kind of key there.
  The Rust uses its own crypto, and has no equivalent. It would need to be
  able to use PSA as well, such as on Zephyr.
- **An image without a key hash**, for a device with one key. This is safe
  if there is exactly one.

### Signatures over the whole image

"Pure" Ed25519 signs the image instead of its digest. The usual interfaces
need all of it in memory at one address. During a swap it is split between
the slots, so it could not be checked before resuming one. It would only
fit modes without a swap, on flash that can be read as memory. The flash
interface has no way to say that.

## All features

- **Done** works in both languages.
- **Planned** has an item in the plan, and may not be decided.
- **Outside** belongs to the platform or a tool, and not to the core.
- **No** is not planned. The reason is given.

### Upgrades

| Feature | State | Notes |
|---|---|---|
| Swap using offset | Done | The new image is at the start of its slot. |
| Swap using scratch, or using move | No | Swap-offset is the only algorithm. |
| Test, confirm and revert | Done | |
| Permanent upgrade | Planned | See [above](#permanent-upgrades). |
| Cancelling a request | Planned | MCUboot allows the slot to be erased. Here `clean_up` refuses once an upgrade was requested. The application could write "finished", if the install has not started. |
| Asking what state an upgrade is in | Planned | The application can only request, confirm and clean up. Device management has to show what is pending or confirmed. |
| Overwrite only | Planned | Including copying only what the image needs, and keeping the upgrade slot intact. |
| Direct-XIP and RAM load, with or without revert | Planned | See [above](#modes-that-do-not-swap). |
| Single slot, with or without RAM load | Planned | Only validate and invoke. |
| Firmware loader | Planned | Starts a second, smaller application that installs the main one. |
| Installing to an empty primary slot | Planned | See [above](#an-empty-primary-slot). |
| Several images, with dependencies | Planned | See [above](#several-images). |
| Choosing slots when the device runs | Done | The layout is not fixed at compile time. |

### Flash

| Feature | State | Notes |
|---|---|---|
| Memory that needs no erase | Done | |
| Logical sector sizes, and checking them | Done | The layout is checked on every boot. |
| Slots on different devices, or of different sizes | Done | |
| A limit on the number of sectors | No | Nothing is sized by it. |
| Erasing as little as possible | No | Only an optimization, for cleaning up. |
| Hashing directly from flash that is mapped as memory | Planned | An optimization. It needs the address of the flash. |

### Authentication

| Feature | State | Notes |
|---|---|---|
| ECDSA P-256 | Done | |
| ECDSA P-384 with SHA-384 | Planned | Next. |
| LMS | Planned | An open pull request in MCUboot. |
| Ed25519 over the digest | Planned | With SHA-256 or SHA-512. SUIT has a profile for it. |
| RSA-2048 and RSA-3072 | Planned | Only for existing users. No SUIT profile has them. The signature is up to 384 bytes, and the buffer has to hold it. |
| Pure Ed25519 | No | See [above](#signatures-over-the-whole-image). |
| ECDSA P-224 | No | MCUboot has removed it. |
| No signature, only a digest | No | An image is always authenticated. |
| Checking the primary slot never, or only after an upgrade | No | It is checked on every boot, and this is not an option. |
| Several keys | Done | |
| Keys known by hash or ID, or no key hash | Planned | See [above](#keys). |
| Other crypto libraries, and hardware crypto | Planned | The C already allows it, through PSA drivers. The Rust has one library. |
| Fault injection hardening | Planned | See [above](#fault-injection). |

### What images may be used

| Feature | State | Notes |
|---|---|---|
| Rollback protection with a counter | Planned | Decided. See [security.md](security.md#downgrades). |
| A counter with a limited number of updates | Planned | Refuse an image before the swap if the counter could not be raised for it. |
| Locking the counter before the image starts | Planned | From what the platform provides. |
| Downgrade prevention by version | Planned | It only prevents mistakes, unless nothing can be reverted. With or without the build number. |
| Vendor and class identifiers | Planned | Conditions that SUIT already has. Ignored now, as in MCUboot when the option is off. |
| Checking that an image was linked for its slot | Planned | Refused now if the flag is set. |
| Allow list for unprotected TLVs | No | Only the digest, the key hash and the signature are read from them. |

### Changed images

| Feature | State | Notes |
|---|---|---|
| Encryption, AES-128 or AES-256 | Planned | See [above](#encryption). |
| Key transport: AES key wrap, ECIES with P-256 or X25519, RSA | Planned | SUIT has its own forms of the first two. RSA is not likely to be needed. |
| Hardware that decrypts as it runs from flash | Planned | Its flash device would encrypt on writing. It usually rules out a swap, so it needs overwrite. |
| Encrypted RAM load | Planned | Decrypted in RAM, and then authenticated there. |
| Compression, LZMA2 with or without the Arm filter | Planned | Low priority. MCUboot has the format, but not a complete decoder. |

### Around the core

| Feature | State | Notes |
|---|---|---|
| Measured boot, and sharing data with the application | Planned | See [above](#what-the-caller-is-told). Whether to use MCUboot's format is open. TF-M and Zephyr read it. |
| Serial recovery, USB DFU | Outside | Through the application's operations. Needs permanent upgrades, the state of an upgrade, and the version and digest of each image. A single slot is written directly. |
| Ways to enter recovery: a pin, boot mode, no image, a delay | Outside | The core says that there is nothing to start. |
| Hooks for flash | Done | A platform provides its own flash devices. |
| Hooks to check, copy or choose images | No | They could bypass the checks. The commands and the platform interface are used instead. |
| Status, logging, version of the bootloader | Outside | From what the platform is told. |
| Watchdog | Planned | Any flash operation can feed it. Only a slow signature check has none. |
| Starting the image: caches, interrupts, vectors, clearing RAM | Outside | Part of each port. |
| Benchmarks | Outside | |
| Signing images | Done | imgtool works, without `--pad`, `--test` or `--confirm`. Those write MCUboot's trailer, which is ignored. |
| Preparing an upgrade slot in the factory | Planned | A tool on the host would have to write the table and marks, and needs the old image. Not needed for an empty primary slot. |

MCUboot has ports for Zephyr, Mynewt, NuttX, RIOT, Mbed, ThreadX, and parts
from Espressif and Infineon. Zephyr is the first one here, along with Rust
on bare metal.

## Flags and TLVs

What the MCUboot front end does with each one now. A flag that is refused
is safe to add later. **A TLV that is ignored is not**: an older bootloader
accepts an image that relied on it. MCUboot has the same behavior.

| Flag | Meaning | Now |
|---|---|---|
| `0x01` | position independent | refused; MCUboot does not support it |
| `0x04`, `0x08` | encrypted with AES-128 or AES-256 | refused |
| `0x10` | not bootable | refused, as in MCUboot |
| `0x20` | load to RAM | refused |
| `0x100` | linked for a fixed address | refused |
| `0x200`, `0x400`, `0x800` | compressed, and the Arm filter | refused |

| TLV | Meaning | Now |
|---|---|---|
| `0x01` | key hash | used |
| `0x02` | public key | ignored |
| `0x10` | SHA-256 | used |
| `0x11`, `0x12` | SHA-384, SHA-512 | refused, until an algorithm needs them |
| `0x20`, `0x23` | RSA signatures | ignored |
| `0x21` | ECDSA P-224 signature | ignored |
| `0x22` | ECDSA signature | used |
| `0x24` | Ed25519 signature | ignored |
| `0x25` | the signature is over the whole image | ignored |
| `0x26` | LMS signature (proposed) | ignored |
| `0x30` to `0x34` | encrypted key | ignored |
| `0x40` | dependency | refused |
| `0x50` | security counter | ignored |
| `0x60` | boot record | ignored |
| `0x70` to `0x73` | about the decompressed image | ignored |
| `0x74`, `0x75` | vendor and class | ignored |
| `0xa0` to `0xff`, with any upper byte | for vendors | ignored |

An ignored signature is safe, as there still has to be a good one that is
supported. Only the security counter, the vendor and the class restrict
where an image can be used.
