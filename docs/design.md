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
  upgrade slot**, and can share a sector with the end of the image. Each
  mark has two units. Cleaning up first writes a "closed" mark to `U[0]`,
  which costs one more erase for each upgrade. See [swap.md](swap.md).
- **A new image gets one test boot**, and is reverted at the next boot if
  it was not confirmed.
- **The upgrade ID is the hash of the table**, so the application does not
  supply one. The old table and marks are erased before each new upgrade,
  so that an ID can be used again.
- **The primary slot has no trailer**, on any kind of memory.
- **The page hash is chosen at compile time**, starting with SHA-256, which
  is needed for images anyway.
- **The C implementation uses the PSA Crypto API**, for hashes as well as
  signatures. This makes its size easier to compare with MCUboot, and
  reducing it can come later. The switch is made when signature checking is
  added. Until then, C has a small SHA-256 of its own.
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
To work out:

- What the interface is. The leading option is a command-driven loader,
  where the MCUboot format is turned into the equivalent SUIT commands. See
  [commands.md](commands.md). The alternative is to recognize only a fixed
  set of templates.
- How the number of pages in an image is found, which the swap needs. The
  hash table and state marks are separate from the image format, so they
  should not change between the two steps.
- Which parts of the MCUboot format to support: which signature algorithms,
  and whether to include encryption, dependencies and the security counter.
- How the format is selected in C, given
  [constrained-c.md](constrained-c.md).
- Whether a build can include both formats, and whether the MCUboot format
  stays once SUIT works.

### Boot state

This is what replaces MCUboot's trailer. [swap.md](swap.md) proposes the
states, a trailer in the upgrade slot, and an encoding that depends on
whether the flash is paged or sectored. Marks are tagged with an upgrade
ID, so that old ones need no erasing. It also lists its open questions. An
earlier idea is to store most of the state as CBOR, possibly with updatable
state at a fixed location. To work out:

- which state is needed beyond the hash table and the marks in swap.md
- where it lives, and how it is found after a reset
- how it is updated safely given the flash's write size, erase size and
  erased value, with a reset possible at any point

[suit/design-embedded-suit.md](suit/design-embedded-suit.md) assumes that
the trailer is unchanged. That part of the note does not apply here.

### Swap recovery

The working design is hash swap, in [swap.md](swap.md). It keeps the
sequence of swap-offset, but recovers from hashes of the pages instead of a
progress log. What remains is to settle its open questions, and to confirm
the recovery argument with the simulator or a proof.

### Tampering with the upgrade slot

How far to limit the damage that a malicious change can do, and what to do
when nothing authenticates. See [security.md](security.md).

### Formal verification

Whether to formally verify the swap and recovery, perhaps in Lean, rather
than relying only on testing. See [power-loss.md](power-loss.md).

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

- a general command-sequence interpreter, or only a fixed set of manifest
  templates (see [commands.md](commands.md))
- one envelope per image, or one manifest covering several images
- which signature and encryption algorithms to support

That note's slot layout is a proposal, not yet a decision for suitboot.

### Upgrade modes

Which of MCUboot's non-swap modes to support: overwrite-only, direct-XIP,
RAM load and firmware loader.

### Test framework

- which parts of MCUboot's `sim` are worth keeping
