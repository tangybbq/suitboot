# Design

This records what has been decided and what has not. Paths starting with
`../mcuboot` are relative to the root of this repository.

## Decided

- **Development is in two steps**, so that a new swap algorithm and a new
  metadata format are not developed at the same time:
  1. The new swap, with images in the current MCUboot format: its header
     and TLVs, including the signature check.
  2. SUIT manifests.
- **The image format is selected at compile time.** It is a Cargo feature
  in Rust, with an equivalent in C. The MCUboot format is the first one.
- **The goal for metadata is SUIT.** Manifests replace MCUboot's image
  header semantics and TLVs. The starting point is
  [suit/](suit/README.md), which is part of this design.
- **The loader is driven by commands**, with the names and meanings that
  SUIT gives them. The MCUboot format is turned into the equivalent
  commands. See [commands.md](commands.md).
- **ECDSA P-256 is the first signature algorithm.** P-384 follows shortly,
  and probably LMS after it. Each can be left out of a build, including
  P-256. See [commands.md](commands.md#signatures).
- **Two implementations.** One is in constrained C (see
  [constrained-c.md](constrained-c.md)). The other is in Rust, usable both
  bare metal and within Rust on Zephyr. The two are kept as close as is
  reasonable.
- **The design is independent of the MCUboot code.** That code is a
  reference for how algorithms should be done, and has no influence on
  suitboot's structure, types or interfaces.
- **Tests are in Rust**, along the lines of MCUboot's `sim`, but with a
  cleaner design.
- **Untrusted code never runs**, whatever the upgrade slot contains. The
  image in the primary slot is authenticated on every boot, and this is not
  a build option. A malicious change to the upgrade slot may still leave a
  device unable to boot. See [security.md](security.md).
- **The result of a swap is authenticated before any page is written**,
  both when starting and when resuming. A forged request then cannot
  destroy a good image. See [security.md](security.md#limiting-the-damage).
- **The primary slot is still started if the upgrade state is broken**, but
  only if its image is correctly signed and intact.
- **If neither that image nor the one in the primary slot is accepted,
  nothing is written or started.** The other image is not swapped back in.
  See [security.md](security.md#limiting-the-damage).
- **The new image goes at the start of the upgrade slot**, and is installed
  from the last page to the first. This differs from MCUboot's swap-offset,
  where it starts at the second page. See [swap.md](swap.md#sequence).
- **The bootloader prepares the swap**: it makes the first copy and writes
  the hash table. The application only writes the new image and the marks.
  It may not have the key for an encrypted slot, or be able to read a
  secure image. See [swap.md](swap.md#preparing-the-swap).
- **An old image that does not authenticate is replaced, not swapped.** It
  could never be started again, and a page that cannot be read must not
  stop an upgrade. The new image is not tested first, as there is nothing
  to go back to. See [swap.md](swap.md#no-old-image-to-keep).
- **Rollback protection has three levels, chosen at compile time.** The
  strongest uses a security counter in trusted storage, raised only once an
  image was confirmed. Many devices have no such storage, so a weaker one
  only requires a new image to have a higher counter than the current one.
  There can also be none, as development devices have to be able to go back
  to older builds, and that is the default. An image is still started if
  the counter could not be raised, but not if it could not be read. A new
  image that is above what the counter can store is refused. See
  [security.md](security.md#downgrades).
- **SUIT is read with a decoder of our own**, with the same structure in C
  and Rust. It reads the manifest from the image, a few bytes at a time, so
  no copy is kept in RAM. This is smaller than any library that was tried,
  and those need contiguous data. The tests compare it with a library. See
  [suit/cbor-decoders.md](suit/cbor-decoders.md).
- **The slot layout for SUIT** is the header, padding, the body, the
  envelope info and the envelope. The upgrade slot then has a gap and the
  trailer. The sizes and magic numbers are those in
  [suit/design-embedded-suit.md](suit/design-embedded-suit.md).
- **The offset of the body is configured, and any other is refused.** It is
  not signed, and a signed image that was moved could otherwise run code
  from the padding. The caller gives it as part of each trust anchor, along
  with the key, so that nothing else has to know about it. See
  [security.md](security.md#moving-a-signed-image).
- **Any sequence of supported commands is accepted** in a manifest. The
  executor's own checks are what is relied on. This may be looked at again
  if an analysis finds an attack.
- **A mistake in the install sequence is not looked for before the swap.**
  If it comes after the swap, the upgrade never ends. That takes a mistake
  by whoever signed the image, so it is documented and not checked. See
  [commands.md](commands.md#the-suit-format).
- **The primary slot must not change from the start of the check until the
  code runs.** This is a requirement on the platform. It cannot be met
  against someone who controls external flash that code runs from, as on
  the RP2 family. See
  [security.md](security.md#running-from-external-flash).
- **Interrupted flash is assumed to keep reading the same way until the
  upgrade finishes**, when recovering from more than one loss. What is
  interrupted while cleaning up is covered until the next upgrade finishes.
  A formal proof may narrow this. See
  [swap.md](swap.md#assumption-about-interrupted-flash).
- **A signature has to have a `kid`**, which selects the key. It is the 32
  bytes of the SHA-256 of the public key, in the DER form of its SPKI
  structure. That is also the key hash of the MCUboot format. It is not
  signed, and only the signature shows that the key was used.
- **Encryption waits** until at least one signature algorithm works. It
  does not have to be compatible with MCUboot's. See
  [features.md](features.md#encryption).
- **C returns errors, and never uses `longjmp`.** This includes a power
  loss in the simulator, which is an error from the flash operation.
- **The code is a Cargo workspace, with the C beside it.** `suitboot` is
  the `no_std` core, including the flash trait. `simflash` is the simulated
  flash. `sim` is the test framework, which also builds and wraps the C.
  `c/` is the C implementation, which reaches flash through a struct with a
  context pointer and function pointers.
- **One test suite drives both implementations**, through a Rust trait.
- **The trailer's encoding is hidden from the simulator.** One query, the
  same in both languages, gives the number of pages in the trailer, whether
  the earliest can also contain image data, and at what offset.
- **Recovery does not rely on interrupted flash.** As far as possible, a
  write or erase counts as complete only on evidence that the next one
  started. See [power-loss.md](power-loss.md).
- **On paged flash, the marks take two pages**, grouped so that losing one
  is always safe. The hash table has pages of its own, and a header with a
  version and a hash. Memory that needs no erase uses the same layout. See
  [swap.md](swap.md).
- **On sectored flash, the table and the marks are at the end of the
  upgrade slot**, and can share a sector with the copy of the old image's
  last page. Each mark has two units. Cleaning up first writes a "closed"
  mark to `U[0]`, which costs one more erase for each upgrade, as the next
  image has to be written over it. See [swap.md](swap.md).
- **A new image gets one test boot**, and is reverted at the next boot if
  it was not confirmed.
- **The boot state is the hash table and a few marks**, as in
  [swap.md](swap.md). Whether it should be CBOR is still open. The
  assumption in
  [suit/design-embedded-suit.md](suit/design-embedded-suit.md) that
  MCUboot's trailer is unchanged does not apply here.
- **A swap never reads past the end of either image**, not even in the rest
  of its last page. What is there may be unreadable, and must not stop an
  upgrade. The table has the size of both images. The copies that overwrite
  nothing are made before the swap starts, and recovery only looks at pages
  that both images have. See [swap.md](swap.md#sequence).
- **A revert repairs the end of a longer old image.** The swap leaves those
  pages in the primary slot, past the end of the new image, which may have
  written over them in its test boot. The bootloader copies all of them
  again from the upgrade slot, after the pages that the swap moves, and on
  every boot that goes on with the revert. It does not look at what is
  there, as a page that looks right can be unstable. An install has no need
  of this, and nothing is repaired once the new image is confirmed. See
  [swap.md](swap.md#repairing-the-end-of-a-longer-old-image).
- **A device says whether erased flash can be read, and has a check for
  it.** On at least one device, reading erased flash is an error, and there
  is a separate call to check for it. Others treat flash that is all erased
  as a special case, and return the erased value. So the flash interface
  has both of these:
  - **A property**: whether erased flash can be read. Only a device with
    ECC can say that it cannot. It then has to tell erased flash from flash
    that the erased value was written to.
  - **An operation** that checks whether a range looks erased. It works on
    every device that has an erased value. Where erased flash can be read,
    it can just compare. As with reading, it does not show that an erase
    was completed.

  Several decisions depend on whether something is blank, such as whether a
  mark had begun to be written. An error alone cannot answer that, as an
  interrupted write gives one too. The operation alone is not enough
  either. Blank data that is copied next to the table can be left out, but
  only if it can be read back. The swap needs neither, as it only reads
  what was written.

  The alternative was to leave it to the driver, which would do the check
  when a read fails, and return the erased value. The core would then need
  no change. But each driver would have to get this right, for ranges that
  are only partly erased as well.

  The operation takes whole write units, and no buffer. A driver only has
  to provide it if erased flash cannot be read. Without that, the core
  compares the range itself, a few bytes at a time.

  Which devices behave in which way still has to be confirmed from their
  documentation, or on hardware.
  [swap.md](swap.md#flash-that-cannot-be-read-once-erased) lists every
  place that can meet erased flash.
- **Marks have no upgrade ID**, and mean the same in every upgrade. They
  are erased before each new one. An ID that came from the table would need
  the application to read it. See [swap.md](swap.md#no-upgrade-id).
- **The primary slot has no trailer**, on any kind of memory.
- **The page hash is chosen at compile time**, starting with SHA-256, which
  is needed for images anyway.
- **The C implementation uses the PSA Crypto API**, for hashes as well as
  signatures. This makes its size easier to compare with MCUboot, and
  reducing it can come later. The caller has to call `psa_crypto_init`
  before anything in the library, as that is global state.
- **The tests build TF-PSA-Crypto**, which is a submodule in
  `third_party`, pinned to a release. The configuration in `sim/psa` has
  only what a bootloader needs: no heap, and no random numbers. `p256-m`
  verifies P-256.
- **A failure of PSA says nothing about an image or about flash**, so
  nothing is written because of it. It has its own error, which the Rust
  never returns. The image in the primary slot is still checked in full,
  and started if that works. Other errors from writing "replacing" are
  ignored, and what is there is read instead. This one is returned.
- **C and Rust differ on purpose in how they handle a signature.** The C
  keeps a key as the raw point, and gives it to PSA only while a signature
  is checked. It decodes the DER itself, as PSA takes a raw signature, and
  accepts exactly what the `p256` crate does. It also checks the range of
  both numbers before PSA sees them, in a signature that was raw as well,
  so that a hostile one cannot look like a failure of PSA.
- **In C, what a front end keeps is a union** with a value for each kind of
  format, as the format is selected by which file is built and not by a
  macro. In Rust it only has what the selected format needs. So in C, a
  build for the MCUboot format reserves memory for the ranges of a SUIT
  manifest, but has none of the code.
- **Nothing can be put in the primary slot without a rollback check**,
  which the executor runs before it writes anything. In Rust there is no
  way to make a check without the image's front end. In C there is, and
  such a check is refused if the level needs it.
- **With a device counter, the bootloader has another entry point**,
  `boot_with_counter`. If raising the counter fails, Rust gives the error
  with where to start the image. C has another parameter for it, as the
  public headers must not depend on how the library was built.
- **Raising the counter takes two checks of the image**, which have to give
  the same number. A raise cannot be undone, so one wrong read must not be
  enough for it.
- **The swap does not need a buffer as large as a page.** The caller
  provides one of at least a write unit, and at least 256 bytes or a page.
  See [swap.md](swap.md#buffer).
- **An interrupted write can be repeated**, where the device allows the
  same data to be written again. It is stable once the repeat completes.
  Exceeding the device's limit through repeated losses cannot be detected,
  and is an accepted limitation. See [power-loss.md](power-loss.md).
- **Memory that needs no erase is supported**, such as MRAM. Its erase does
  nothing, and it has no erased value. For other devices the erased value
  may be `0x00` as well as `0xff`, so code always has to query it.
- **A single power loss at any point is recoverable.** Recovering from
  further losses during recovery is highly desired, but not required.
  [swap.md](swap.md#what-it-survives) lists what the design handles.
- **Swap-offset is the only swap algorithm.** MCUboot is the reference for
  the algorithm, not for its implementation. The others survive there
  because swap-offset lacks some of their capabilities. suitboot fixes
  those gaps instead of carrying the alternatives.
- **The MCUboot trailer is dropped.** Its layout is ignored completely, and
  a new format for boot state will be designed.
- **Compatibility with MCUboot is limited to the image format**, meaning
  the header, the body and the TLVs. Boot state, the swap in progress and
  the trailer are not compatible. The format is treated as an external
  specification. Supporting it does not mean following the MCUboot code
  that handles it.

## Open

### Image format

The rest of the bootloader should not depend on which format is selected.
[commands.md](commands.md) has the interface, and its own open questions.
Also to work out:

- How the number of pages in an image is found, which the swap needs. The
  hash table and state marks are separate from the image format, so they
  should not change between the two steps.
- Which more parts of the MCUboot format to support, such as encryption,
  dependencies and the security counter. The first version has none of
  these.
- Whether a build can include both formats, and whether the MCUboot format
  stays once SUIT works.

### Swap recovery

The working design is hash swap, in [swap.md](swap.md). It keeps the
sequence of swap-offset, but recovers from hashes of the pages instead of a
progress log. What remains is to settle its open questions, and to confirm
the recovery argument with the simulator or a proof.

### Tampering with the upgrade slot

What to do when nothing authenticates, and what anti-rollback support there
is. See [security.md](security.md).

### Formal verification

How much of the swap and recovery to verify formally, rather than relying
only on testing. The model of the design is in Lean as well, as a start,
and [PLAN.md](../PLAN.md) has a proposed order for the proofs. How to show
that the code follows the model is also open. See
[power-loss.md](power-loss.md).

### Other MCUboot features

[features.md](features.md) lists all of them, and has proposals for those
that do not fit yet. None of the proposals are decided. The ones that
affect what is in flash have to be settled before anything ships, as a
bootloader may never be updated.

### Swap-offset gaps

List what the other algorithms can do that swap-offset cannot, and decide
how to handle each. Known so far:

- All sectors in both slots must be the same size (`../mcuboot`,
  `docs/design.md`).
- `../mcuboot/plan-refactor.md` section 1.4 lists gaps relative to
  swap-scratch. Some concern the trailer, so may no longer matter. Check
  the rest against the current code.

### SUIT

[suit/design-embedded-suit.md](suit/design-embedded-suit.md) ends with its
own open questions. The ones that most affect the structure here are:

- whether to support try-each and run-sequence (see
  [commands.md](commands.md#open-questions))
- one envelope per image, or one manifest covering several images
- which encryption algorithms to support

### Upgrade modes

Which of MCUboot's non-swap modes to support: overwrite-only, direct-XIP,
RAM load and firmware loader.

### Test framework

- which parts of MCUboot's `sim` are worth keeping
