# Design

This records what has been decided and what has not. Paths starting with
`../mcuboot` are relative to the root of this repository.

## Decided

- **Metadata is SUIT.** Manifests replace MCUboot's image header semantics
  and TLVs. The starting point is [suit/](suit/README.md), which is part of
  this design.
- **Two implementations.** One is in constrained C (see
  [constrained-c.md](constrained-c.md)). The other is in Rust, usable both
  bare metal and within Rust on Zephyr. The two are kept as close as is
  reasonable.
- **The design is independent of the MCUboot code.** That code is a
  reference for how algorithms should be done, and has no influence on
  suitboot's structure, types or interfaces.
- **Tests are in Rust**, along the lines of MCUboot's `sim`, but with a
  cleaner design.
- **Recovery does not rely on interrupted flash.** As far as possible, a
  write or erase counts as complete only on evidence that the next one
  started. See [power-loss.md](power-loss.md). This is likely to change
  the swap algorithm significantly.
- **Swap-offset is the only swap algorithm.** MCUboot is the reference for
  the algorithm, not for its implementation. The others survive there
  because swap-offset lacks some of their capabilities. suitboot fixes
  those gaps instead of carrying the alternatives.
- **The MCUboot trailer is dropped.** Its layout is ignored completely, and
  a new format for boot state will be designed.
- **No compatibility with MCUboot images**, since the metadata format
  changes entirely.

## Open

### Boot state

This is what replaces the trailer. One idea is to store most of it as CBOR,
possibly with updatable state at a fixed location. To work out:

- which state is needed (swap progress, test/confirm/revert, and so on)
- where it lives, and how it is found after a reset
- how it is updated safely given the flash's write size, erase size and
  erased value, with a reset possible at any point

[suit/design-embedded-suit.md](suit/design-embedded-suit.md) assumes that
the trailer is unchanged. That part of the note does not apply here.

### Swap recovery

How swap-offset has to change to meet [power-loss.md](power-loss.md), and
whether hash-based recovery is still possible.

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
  templates
- one envelope per image, or one manifest covering several images
- which signature and encryption algorithms to support

That note's slot layout is a proposal, not yet a decision for suitboot.

### Upgrade modes

Which of MCUboot's non-swap modes to support: overwrite-only, direct-XIP,
RAM load and firmware loader.

### Test framework

- how one test suite drives both the C and the Rust implementation
- which parts of MCUboot's `sim` are worth keeping
