# Development plan

This covers the first step in [docs/design.md](docs/design.md): the new
swap, with images in the MCUboot format. Sections 6 to 9 are an outline of
what follows, including SUIT and the rest of MCUboot's features. Items
marked **Decide** settle something that is open in the docs. Move each to
decided in `docs/design.md` in the same commit.

## 1. Flash simulator

- [x] **Flash interface.** This is used by the bootloader as well as the
      simulator, so it belongs in the `no_std` core, not in the simulator.
  - Similar to the `NorFlash` trait in `embedded-storage`, but the erase
    and write sizes are queried instead of being constants. It should work
    as a trait object, so one build of the tests can cover every device.
  - Also query the erased value, and whether the part has ECC. Blank pages
    are handled differently with ECC.
  - `read` claims that the data is stable. `read_unstable` accepts data
    that may be wrong, may change, or may give a read error.
  - An ECC failure is its own error, separate from a power loss. Recovery
    treats it as a bad page, but always passes a power loss up.
- [x] **Flash constraints.** Breaking one is a bug in the caller, so it
      panics.
  - The write size is the same as the erase size, or smaller and divides
    it. Operations are aligned to these, and within the device.
  - How often a write unit can be written again without an erase is a
    parameter of the device. NOR generally allows it if the data is the
    same, often only a limited number of times. Paged flash generally needs
    an erase. The limits are rarely documented and cannot be tested, so
    assume one for all devices that are not paged, and zero for paged ones.
    Writing different data is always
    rejected.
  - A part with varying sector sizes is presented with a single erase size,
    that of its largest sector.
  - When the slots are on different devices, the layout requires the same
    logical erase size for both. The write sizes may still differ.
- [x] **Power loss.** A counter limits how far a run gets, similar to
      MCUboot's simflash. Each erase or write call adds four to it, one for
      each point where it can be interrupted:

  | Point | Reads as | Stable |
  |---|---|---|
  | started | old data | no |
  | partial | old, new, erased and bad data mixed, or a read error | no |
  | apparently done | new data | no |
  | finished | new data | yes |

  - The whole range of the call becomes unstable. It stays so until an
    erase that covers it completes or, where the device allows it, an
    interrupted write is repeated and completes.
  - The mixture comes from a seed, which is reported when a test fails.
  - A restart operation keeps the contents and sets a new limit, so that
    recovery can be interrupted too.
  - There are two modes for unstable data. Either it may read differently
    on each boot, or it keeps its first value until the upgrade finishes.
    The first is for a single loss, the second for further losses.
  - `read` of an unstable range panics, even if the data is correct.
  - A query reports any range that is still unstable, for checking when the
    upgrade finishes.
- [x] **Writing to an unstable range** follows the same parameter. After an
      interrupted write, the same data may be written again, up to the
      limit. After an interrupted erase, only an erase is allowed.
  - Once the repeated write completes, the range is stable.
  - Repeated losses can push a unit past its limit, which the code has no
    way to detect. Runs with several losses must avoid this, by not
    interrupting a write once its unit has no rewrites left. This assumes
    that a device makes some progress between losses. Going past the
    limit for any other reason is still a failure.
- [x] **Errors after a power loss.** The operation that reaches the limit
      returns a distinct error. Any flash operation after that, until the
      restart, fails the test, since the code handled the error instead of
      returning it.
- [x] **Errors in C** are returned, as in Rust. There is no `longjmp`.
  - A Rust panic cannot unwind through a plain `extern "C"` function; it
    aborts the process. For C, the simulator records the violation and
    returns an error, and the harness panics once C has returned.
  - A caller that retries forever never returns, so abort after some
    number of further calls.
- [x] **Other kinds of memory.**
  - The erased value is not always `0xff`. Some devices erase to `0x00`.
  - MRAM and similar devices are written without an erase. Their erase does
    nothing, and they have no erased value. They still have a page size,
    for the layout.
- [ ] **Consider** making it a violation to write a page that is all blank
      on a part without ECC, which `docs/swap.md` does not allow.
- [ ] **ECC behavior** is also poorly documented, but can be tested on
      hardware. Start with generic devices, and refine them from results.
- [x] **Unit tests** for each constraint, each interruption point, both
      modes, and operations after a power loss.

## 2. Trailer

- [x] **Layout query.** One API, the same in Rust and C, is all that the
      simulator knows about the trailer. Given a layout, it returns for
      each slot:
  - the number of pages in the trailer
  - whether the earliest of them can also contain image data, and the
    offset in that page where the image data has to end

  The encoding, the hashes and the marks are hidden from the simulator. It
  allows separately for the extra page that the swap needs in the upgrade
  slot. The stubs can return fixed values, so the framework does not wait
  for the encoding.
- [x] The hash size is one global constant, 8 bytes for now, and the
      function is SHA-256. `docs/swap.md` has what is still open.
- [x] **Paged marks**: two pages, grouped as in `docs/swap.md`, with the
      hash table in pages of its own. MRAM and similar devices are the
      same.
- [x] **Sectored marks**: at the end of the upgrade slot with the table,
      two units for each, and "closed" when cleaning up.
- [x] **Real sizes in the layout query.** The sizes of the table and the
      marks are provisional until they are written.

## 3. Simulation framework

- [x] **One suite for both implementations.** The tests use a Rust trait
      with the bootloader's entry point, the layout query, and the
      application's operations: request, confirm and clean up. One
      implementation is the Rust code, and the other calls C.
- [x] **Device configurations.** Cover the kinds of parts in MCUboot's sim,
      taken from the parts' own documentation:
  - uniform 4 KB sectors, and mixed sectors up to 128 KB or more
  - slots on two devices, including ones with different sector sizes, which
    must either be given one logical size or be rejected
  - slots of different sizes
  - paged devices, where the write size equals the erase size. 512 bytes is
    a known setup. MCUboot's `SmallPages` has 512-byte erases, but does not
    require whole-page writes.
  - each write size, erased value and rewrite limit, and with and without
    ECC
  - devices that need no erase
  - the smallest cases: three 128 KB sectors in total, for an image of less
    than one sector, and five for a larger one
- [x] **Stubs** in Rust and C that just fail, to prove that both build and
      are called. Mark their tests as expected to fail.
- [x] **Loading images in the simulator** writes only what the image
      covers, so that it leaves the trailer alone.
- [x] **Basic tests**, extended as the implementations come along:
  - install and confirm, install and revert, then a second upgrade
  - images of different sizes, with repeated, unchanged and blank pages
  - a loss at every interruption point, in the bootloader and in the
    application's operations
  - clean resets between operations, before and after a loss. These damage
    nothing, so they do not count as losses, but flash that is already
    unstable may read differently after each one. The exception is a reset
    between the erase of a page and the end of its writes, while other
    flash is unstable. That does count, as `docs/swap.md` explains.
  - further losses during recovery: every combination for small images, and
    seeded samples for larger ones
- [x] **Checks after each run**: the right image is in the primary slot,
      the other image is intact where it should be, nothing is left
      unstable, and the next boot does what it should. The marks are not
      examined.
- [x] **A check of the simulator itself**: a deliberately wrong swap, such
      as one without the redo step in recovery, has to fail.

## 4. Rust implementation

Each part is done when the suite passes on every configuration it supports.

- [x] Hash table and operation list, treating both as hostile input. Bounds
      are checked before any operation is attempted.
- [x] Install, revert and recovery, given the table and the direction.
- [x] State marks and the boot decision, with the application's side.
- [x] **Decide** the interface to the image format, and whether to
      authenticate the resulting image before writing any page. See
      `docs/commands.md` and `docs/security.md`.
- [x] Commands and the executor, with the front end that is only for tests.
      Every boot authenticates the primary slot, and says where to start
      it. An image can be read while its pages are in both slots, and is
      checked before a swap starts or resumes.
- [x] Move the new image to the start of the upgrade slot, as in
      `docs/swap.md`. Change the model, then both languages.
- [x] MCUboot front end, with ECDSA P-256. Check it against the samples in
      `docs/suit/samples`.
- [ ] ECDSA P-384 with SHA-384, and a build without P-256.
- [ ] LMS, as in MCUboot pull request 2707. It needs a larger buffer.
- [ ] Tampering tests: forged tables and marks, damaged images, and changes
      made while a swap is interrupted. Nothing unauthenticated may start.
      The simulator does not know the encoding, so it damages bytes, or
      replays trailers saved from earlier runs.
- [ ] Build the core for a bare metal target, to keep it `no_std`.

## 5. C implementation

The same parts, in the same order, and tested by the same suite. Start each
one soon after its Rust version works, instead of after all of the Rust.
Problems with `docs/constrained-c.md`, or with keeping the two alike, then
show up while they are cheap to fix.

- [ ] Settle the rest of the rules. `docs/constrained-c.md` lists what the
      code does so far.
- [x] Hash table and operation list.
- [x] Install, revert and recovery.
- [x] State marks and the boot decision.
- [x] Switch to the PSA Crypto API, tested with TF-PSA-Crypto, and remove
      the SHA-256 written for the page hash.
- [x] Commands and the executor.
- [x] MCUboot front end, with ECDSA P-256.
- [ ] Test the guards in the boot code that no front end can reach yet, in
      both languages, with a front end that gives any commands. Do this
      before SUIT, where the commands come from the image.

## 6. Leave room for MCUboot's features

`docs/features.md` compares every feature of MCUboot with this design. The
items here are where the design does not have room for one yet. They are to
be settled, not built. The ones that affect what is in flash, or what the
application does, have to come before anything ships. The rest are cheaper
before SUIT adds more code.

What is in flash, and the application's part:

- [x] **Refuse reserved bytes that are not zero**, in the table and the
      marks, in both languages. An older bootloader then never ignores
      something new.
- [ ] **Decide** how to request a permanent upgrade. A flag in "requested",
      which the bootloader copies to the table, is proposed and works in
      the model.
- [ ] **Decide** where the marks are if there are several images. One set
      for all of them is proposed, and works in the model. How a request
      says which images it is for is still open.
- [x] **Decide** who makes the first copy of a swap. The bootloader makes
      it, and the table, so that the slot can be encrypted and the
      application does not have to read the primary slot.
- [x] **Prepare the swap in the bootloader**, in Rust, as in
      `docs/swap.md`. This removes the ID of the marks, and changes the
      order of cleaning up. Marks and tables with reserved bytes that are
      not zero are refused.
- [x] **The same in C.** The tests of whole upgrades run on both, and
      require the same calls to the flash from each.
- [x] **Decide** how the number of pages is found. Each image's metadata
      says how large it is.
- [x] **Decide** what happens if the old image is damaged. It is replaced
      by the new one, without a swap.
- [ ] **Look into a control in the model.** "Two images: tables erased
      before marks" leaves out a rule, and is expected to fail after one
      loss. Since an old image can be replaced, it takes two. Find out why,
      and whether it still shows that the rule is needed.

Images of different sizes, and flash that cannot be read. The design is in
`docs/swap.md`, and both models have it:

- [x] Work out the design, and change the models.
- [x] **Decide** how a device shows that erased flash cannot be read: a
      property, and an operation that checks for erased flash.
- [x] **Decide** whether a revert repairs the end of a longer old image, if
      the new one wrote over it. It does, and both models have it.
- [x] **The flash interface**, in both languages: the property, and the
      check for erased flash. Use the check wherever something has to be
      blank.
- [x] **The simulator**: parts where reading erased flash is an error. Also
      a way to make any range unreadable without a power loss.
- [x] **Decide** when the tests of several upgrades end the assumption
      about interrupted flash. They end it once for each upgrade, as the
      model does, so it also covers cleaning up. `docs/swap.md` says why.
- [ ] Find a test for the rule that cleaning up does not write "closed"
      again once the erase of the marks may have started. Several upgrades
      in a row do not fail without it. It may only matter once interrupted
      flash changes, or not be needed at all. The model may show which.
- [ ] Find a test for the check, when the counter of an MCUboot image is
      read, that the header and the end of the content are still the same.
      Nothing fails without it.
- [x] **Rust**: the sizes in the table, with a new version of its format,
      hashes and copies that end with the image, the copies in advance, the
      new recovery, the repair at the end of a revert, and replacing an
      image that cannot be started. A revert checks the copies that the
      repair uses, and not what they replace. Remove the check that the end
      of the new image's last page is blank.
- [x] **The same in C**, with the same calls to the flash.
- [x] **Tests** where everything past the end of each image is unreadable:
  - a new image that is smaller, larger or the same, by whole pages and by
    part of one
  - install and confirm, install and revert, and replacing an old image
    that cannot be started
  - a loss at every point, on every kind of flash
  - whole upgrades with signed MCUboot images too
  - what is past the end is readable instead, and already the same as what
    is to be written there, but unstable
  - tables with forged sizes, which must not lead outside of the slots
  - a new image that writes past its end in the test boot, and is then
    reverted or confirmed. What it leaves is different, unreadable, or
    correct but unstable. Nothing is repaired after a confirm.
  - a revert where a copy that the repair needs is damaged, which has to be
    refused before anything is written

Interfaces:

- [ ] **Decide** the interface to the platform: counters, identifiers,
      keys, RAM, progress. One trait in Rust, and a struct of functions in
      C.
- [ ] **Decide** what `boot` returns: the images that were authenticated,
      with their digest, version, counter and key, and which one to start.
- [ ] **Decide** the components. Allow for more than one image, for a
      different content in each slot, for a layout with one slot, and for
      starting an image in any place where it was authenticated.
- [ ] **Decide** how far to protect against fault injection, and the style
      that this needs in each language.

## 7. After the first signature algorithm

The order here is not decided. One option is to start on SUIT once P-256
works, so that the rest can be built for both image formats together.

- [ ] SUIT manifests, starting with the commands that are there already:
  - [x] **Decide** how CBOR is read, the slot layout, the form of `kid`,
        and how a body that was moved is refused.
  - [x] Prepare the interface: a command for all components, reading from
        an image that moves, and raw signatures.
  - [x] The decoder in Rust and C, with malformed input as tests.
  - [x] The front end in Rust, with images that suitsign signed as tests.
  - [x] The same in C.
  - [x] Whole upgrades with signed SUIT images, and power loss.
  - [x] Compare the code size and stack with the MCUboot format.
- [x] Rollback protection, as in `docs/security.md`. The level is chosen at
      compile time: none, a comparison with the current image, or a device
      counter. The last includes counters with a limited number of updates.
      Locking one is left to the caller.
  - [x] **Decide** what happens if the counter cannot be read or raised, or
        an image is above what it can store, and the interface to it.
  - [x] Read the number in both front ends.
  - [x] The comparison, in Rust and C.
  - [x] The device counter, in Rust and C.
  - [x] Whole upgrades with signed images, and the code size.
- [ ] Encryption, including AES-256, and the ways to transport a key.
- [ ] Permanent upgrades, cancelling a request, and asking what state an
      upgrade is in.
- [ ] Vendor and class identifiers.
- [ ] Ed25519 over the digest.

## 8. The rest of MCUboot's features

Each of these is a separate piece of work, in no order. Which of them are
wanted is not decided. `docs/features.md` has what each one needs.

- [ ] Several images, with dependencies.
- [ ] Installing to an empty primary slot.
- [ ] Overwrite only, and downgrade prevention by version.
- [ ] Direct-XIP, RAM load, and both with revert. Checking that an image
      was linked for its slot.
- [ ] A single slot, and the firmware loader.
- [ ] Keys that are known by their hash or ID, and PSA for the Rust.
- [ ] Measured boot, and sharing data with the application. **Decide**
      whether to use MCUboot's format for it.
- [ ] Fault injection hardening, and a way to test it.
- [ ] RSA signatures, if existing users need them.
- [ ] Compression, after overwrite only.

Not planned: swap using scratch or move, hash-only images, leaving out the
check of the primary slot, signatures over the whole image, and hooks that
replace a check.

## 9. Running on devices

So far there is only a library, tested in a simulator.

- [ ] A bootloader for Zephyr with the C, including starting the image:
      caches, interrupts, vectors and clearing RAM.
- [ ] The same in Rust, on Zephyr and on bare metal.
- [ ] The application's side for Zephyr, including its image management,
      which uses MCUboot's functions now.
- [ ] Measure the stack, the time for a signature and the time for a boot.
      Set the limit on the number of signatures from that.
- [ ] Watchdog, logging and status.
- [ ] Serial recovery and USB DFU, outside the core.
- [ ] A tool on the host that prepares an upgrade slot, if it is needed.
- [ ] Other operating systems that MCUboot supports, if they are wanted.

## 10. Proofs

The model of the design is also in Lean, in `model/lean`. The aim is to
replace more and more of its search with proofs, which can cover images of
any size. This does not depend on the other steps. The order is a proposal.

- [x] The model in Lean, with the same results as the Python.
- [x] If the search finds no failure, then no state that can be reached
      fails. This is for any system, but still depends on running the
      search.
- [ ] What each operation on flash does, as lemmas. Every later proof needs
      these.
- [ ] A rule for invariants, to use in place of the search.
- [ ] The swap alone survives one loss, for any number of pages. With the
      assumption in `docs/swap.md`, it survives any number of losses.
- [ ] Find where the assumption is really needed, and narrow it if a proof
      allows that.
- [ ] The marks and the boot decision.
- [ ] **Decide** when to remove the Python. Until then, a change to the
      design has to be made in both.
