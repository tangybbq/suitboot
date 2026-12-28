# Command-driven loader

The bootloader executes commands. SUIT manifests contain them. For the
MCUboot format, a front end produces the commands that a manifest for the
same image would have. The image format is then only a front end, and
everything behind it is the same for both.

This is decided, apart from the [open questions](#open-questions). The
alternative was to recognize a few fixed manifests, and run code written
for each.

## How it fits together

```
MCUboot header + TLVs --> front end (synthesizes) --+
                                                    +--> commands --> executor
SUIT envelope ----------> front end (decodes) ------+                    |
                                                    swap, image-match, invoke
```

- **Commands are typed values**: an enum in Rust, and a tagged union in C.
  They are not CBOR. The MCUboot front end then needs no CBOR encoder, and
  a build without SUIT needs no decoder.
- **Commands are pulled one at a time**, since there is no heap to hold a
  list. A front end is not asked for the next command until the last one
  has succeeded.
- **The executor has no knowledge of the format.** It holds the current
  component and its parameters, as in the abstract machine in section 6.4
  of the manifest draft.
- **One front end is selected at compile time**, by a Cargo feature in
  Rust, and by which source file is built in C.

## Commands

The first version only swaps, and has these. The names and meanings are
those of the manifest draft.

| Kind | Command |
|---|---|
| State | set-component-index (one, or all of them), override-parameters |
| Condition | image-match |
| Directives | swap, invoke |

The parameters are image-digest, image-size and source-component.

Set-component-index has an index, or `true` for all of the components. The
shared sequence of sample 21 uses that to set the digest and size of both.
While all of them are selected, override-parameters applies to each, and
image-match, swap and invoke are refused. The draft would repeat those for
each component. No manifest that is supported needs that, and before a swap
the primary slot has no whole image to match.

There are three sequences. For the MCUboot format the front end produces
the ones below, which do the same as sample 21 in
[suit/samples](suit/samples/README.md). The sample sets the digest and size
in its shared sequence, and the source just before the swap. Component 0 is
the primary slot, and 1 is the upgrade slot.

| Sequence | Commands |
|---|---|
| install | set the digest and size of both components; image-match on 1; swap 0 with 1 as its source; image-match on 0 |
| validate | set the digest and size of component 0; image-match on it |
| invoke | invoke component 0 |

The MCUboot format does not say how to install an image. That is a build
option, so the front end takes it from the configuration.

Vendor and class identifiers, component-slot, version and copy come later.
The samples need nothing else to express 23 MCUboot configurations. None
of them uses try-each or run-sequence, so those are left out for now. A
sequence is then a straight line, which bounds the work and the state that
the executor needs. Any command that is not supported is an error.

Testing, confirming and reverting are not part of SUIT, and have no
commands. They are decided from the state marks, which select the image to
install and the sequence to run.

## The front end

A front end is given an image to read, and the public keys. It has three
operations:

1. **Open** finds the metadata and checks its signature. Nothing else can
   be done with metadata that fails.
2. **Next** gives the next command of a sequence, or the end of it. It is
   given the image to read, wherever that is now: before a swap that is the
   image to install, and after it the primary slot. It is also told whether
   image-match has succeeded on the current component, and still counts.
3. **Counter** gives the image's security counter, for [rollback
   protection](security.md#downgrades). It is given the same as next, and
   fails if the image does not match. A build without rollback protection
   never asks for it.

What next may read depends on what authenticates it. Metadata that the
signature covers, such as a SUIT manifest, can be read at any time. Until
image-match has succeeded, anything that only the digest of the image
covers may only be used to locate things.

The two formats turn out to be alike. In both, the signature authenticates
a digest, and image-match compares the image with a digest that is by then
known to be good:

- **SUIT** signs the digest of the manifest, and the manifest has the
  digest of the image.
- **MCUboot** signs the digest of the image, and that digest is stored in a
  TLV. The front end checks the signature against the stored digest,
  without hashing the image. It then passes the digest on in a command.

So the MCUboot format does not need to hash the image twice. It does mean
that the header and the protected TLVs are not authenticated until
image-match succeeds, since the digest covers them. Before that, the front
end may only use them to locate things: the range that the digest covers,
and the TLVs. A wrong value there makes image-match fail. Anything else
from them, such as a version or a security counter, may only be used in a
command that comes after image-match.

**What a digest covers** differs. For MCUboot it is the header, the body
and the protected TLVs, and for SUIT only the body. When the front end
opens an image, it therefore says which range is the content of the
component, and where in the image its code starts.

**The SUIT front end does not keep the manifest.** The executor uses the
caller's buffer between commands, so it cannot stay there. The front end
only keeps offsets, and reads each command from the image when it is asked
for. A flash device that returns different data the second time could then
change a command after the signature was checked. What
[security.md](security.md) says of that applies here too: the check before
starting the image does not depend on the upgrade slot.

**For the primary slot, this relies on what it has not changing during the
check.** If it could give other data after the signature was checked, it
could give commands with the digest of another body, and that would be
started. For the MCUboot format the digest stays in RAM, so the body that
is hashed is always the one that was signed. In either format, nothing
helps if the slot changes after the check. The security counter of the
MCUboot format is read after image-match too, so flash that gives something
else by then can change it. This is a requirement on the platform, as
[security.md](security.md#running-from-external-flash) says.

**A revert needs the old image to have an install sequence.** If it has
none, it cannot be put back. An upgrade is not refused for that, as it
takes a mistake by whoever signed the old image, and not an attack. If the
new image is then not confirmed, it stays, and is started as long as it
authenticates.

## The executor

The executor does not rely on the metadata being sensible, only on it being
authenticated. It refuses:

- **invoke**, unless it is for component 0, and image-match succeeded on
  that component during this boot, after the last write to it
- **image-match, swap and invoke** while all components are selected. None
  counts as matched then. A match counts again once its component is
  selected on its own.
- **swap**, unless image-match succeeded on its source during this boot,
  and every page of both images matches the hash table
- an image-match without a digest and a size, or where the size is not that
  of the content that the front end reported
- an image-match on component 0 before the swap, when the primary slot may
  have parts of both images
- a range that is not within the image, or a start that is not within the
  content
- an install sequence that does not swap, or that tries to invoke

A manifest that leaves out a check is then rejected, instead of trusted
because it is signed. See [security.md](security.md).

"Invoke" does not jump to the image. It ends the run, and the bootloader
returns where the image starts. There is no other way for its caller to
get that.

## Swap and power loss

The metadata is stored with the image, so **a swap moves it**. In the
middle of one, a manifest or set of TLVs may be split between the slots.

It can still be read. The hash table and the marks show how far the swap
got, and so where each page of either image is. What a front end is given
to read is therefore not a slot, but **an image whose pages may be in
either slot**. This has three uses:

| Image | Where its pages are |
|---|---|
| in the primary slot | all there, in order |
| to be installed | all in the upgrade slot, in order |
| in the middle of a swap | page by page, from the point where recovery resumes |

Component 1 is the image that is to be installed, *wherever its pages
are*. A resumed install then needs nothing special. The whole install
sequence is run again from the start, and swap does what is left to do.
This agrees with section 6.3.1 of the draft, which requires a command that
cannot be repeated to be resumable or revertible, and names swapping as an
example.

A revert is an install of the old image, and runs its install sequence.
Swap is told which way to go by the state marks.

Pages that may have been interrupted are never read as part of the image.
Recovery resumes from before the copy that may be incomplete, and what it
copies from is still good.

## Signatures

- **ECDSA P-256 with SHA-256 is first**, then ECDSA P-384 with SHA-384, and
  probably HSS/LMS after that. P-256 is to get the first version working,
  and is not expected to be enough for long.
- **Each algorithm is a separate compile-time choice**, including P-256. A
  build can support only P-384.
- **Each key belongs to one algorithm.** An image cannot choose a weaker
  one than its key was made for.
- **The keys are passed in by the caller.** The key hash in the metadata
  only selects between them, and a key in the metadata is not used.
- **The digest type has to allow for each algorithm.** P-384 uses SHA-384
  in the MCUboot format. This is separate from the hash of the pages.
- **Each format has its own encoding of a signature.** For ECDSA, that is
  DER in the MCUboot format, and r and then s in COSE, with 32 bytes each
  for P-256. Neither is accepted in place of the other. A number that is
  out of range is refused in both.
- **A signature is read whole into the caller's buffer**, so the smallest
  size of the buffer depends on the algorithms that are built in. For P-256
  that is 72 bytes in DER and 64 in COSE, which only matters if the pages
  are smaller. The application's calls have the same minimum.

LMS follows [MCUboot pull request
2707](https://github.com/mcu-tools/mcuboot/pull/2707), which is still open.
It has one set of parameters, SHA-256 with a height of 10 and W8, as that
is all that Mbed TLS supports:

- The signature is 1452 bytes, in TLV `0x26`, so the buffer has to be at
  least that large. It signs the SHA-256 digest of the image.
- The public key is 56 bytes. The key hash is the SHA-256 of those.
- There is no PSA interface for it yet, so C has to call Mbed TLS directly
  for this.
- A key can sign 1024 images, and must never use the same index twice.
  Tests need a key that is made for them, not one that is checked in.

The SUIT algorithm profiles recommend HSS/LMS, and have none for P-384.

## The MCUboot format

- **Refused**: images that are encrypted, compressed, not bootable, or
  linked to be loaded elsewhere, any other flag that is not known, and
  images that depend on another one.
- **Ignored**: other TLVs that are not understood. The load address is
  ignored too, as only the flags say whether it is used.
- **There is at most one security counter**, which has 4 bytes and is
  protected. Any other is refused, whether or not the build compares it.
  See [security.md](security.md#in-both).
- **There is exactly one digest**, of any kind. An image with two is
  refused, even if only one of them is supported.
- **A digest, key hash or signature in the protected TLVs is refused**, not
  ignored. No proper image has one there, and another reader could disagree
  on which one counts.
- **Each key hash selects the key for the next signature only.** A
  signature without one is not used. An image can have several, and one
  good signature is enough.
- **At most eight signatures are tried**, not counting those for unknown
  keys. The TLVs have room for over a thousand bad ones, which would hold
  up a boot for a long time. A good signature after eight bad ones is refused.
  The number is a guess until the time is measured on a device.
- **An image without a body is refused**, as it would start in its own
  TLVs.

A trusted key is given as its SPKI structure in DER, with an uncompressed
point. The code computes the key's hash itself.

## The SUIT format

The front end is selected with `front-end-suit` in Rust, and by building
`c/src/front_end/suit.c` in C. [design.md](design.md) has the decisions
about the format, and why the decoder is our own.

To open an image, the front end does this, and refuses it if anything is
wrong:

1. Read the header. It needs its magic number, and a body that is not
   empty.
2. Find the envelope from the sizes in the header and the envelope info,
   and then the parts of it.
3. Select the key by the `kid`. The size of the header has to be the one
   that is configured with that key. See
   [security.md](security.md#moving-a-signed-image).
4. Check the signature. What was signed is put together from the 32 bytes
   of the manifest's digest and constants, as everything else in it is
   always the same. The digest is read once, and then only used from RAM.
5. Hash the manifest, and compare that with the digest.
6. Read the manifest, apart from its sequences.

The content is the body, and starts at its beginning. The size of the image
goes up to the end of the envelope, as a swap moves that too. Only the
padding, and what comes after the envelope, can change without the image
being refused.

**Everything that is not listed here is refused.** Nothing is skipped
because it is not known, as the loader would then not do what the manifest
says. The decoder also stays small: it never recurses, and a count that is
too large ends where the data does.

- **Only the deterministic encoding is accepted** (RFC 8949, section
  4.2.1). Numbers and lengths have their shortest form, no length is
  indefinite, the keys of a map are in order without duplicates, and
  nothing is left over at the end. Two readers then cannot disagree on what
  an envelope says.
- **The envelope** has tag 107, and exactly the authentication wrapper and
  the manifest. Severed members and integrated payloads are refused.
- **The authentication wrapper** has a SHA-256 digest and one `COSE_Sign1`.
  The protected header says ESP256 and nothing else, and the unprotected
  header has only the `kid`, with 32 bytes. The payload is null, as it is
  the digest, and the signature has 64 bytes.
- **The manifest** has its version, its sequence number and the common
  part. It can also have set-version, validate, invoke, payload-fetch and
  install.
  - The sequence number can have 64 bits.
  - set-version has to be a list of integers. It is not used yet.
  - payload-fetch is for what downloads the image, and is never run here.
    So what is in it does not matter, as long as it is not empty.
- **The common part** has one or two components and the shared sequence.
  The components are `[h'00', h'00']` for the primary slot, and then
  `[h'00', h'01']` for the upgrade slot.
- **The commands** are the ones [above](#commands), and so are the
  parameters. The size has at most 32 bits. The reporting policy of a
  command has to be a valid one, and is then ignored.
- **The shared sequence can have any of the commands.** The draft does not
  allow swap or invoke there. The executor checks them wherever they are,
  so an exception in the decoder would gain nothing.

Each sequence is given after the shared one:

- **A sequence that the manifest does not have gives no commands**, not
  even the shared ones.
- **With one component, choosing it comes first**, as the manifest does not
  have to do that. All of the components are then only that one, so `true`
  chooses the primary slot and not both.
- **With two, both sequences have to begin with set-component-index.** The
  draft requires that, at the end of section 6.2.
- **An index has to be that of a component in the manifest.** This goes for
  source-component as well.

**A mistake in a sequence is only found when its commands are read**, and
the ones before it have been given by then. An error in the validate
sequence does not stop an install. The signature shows that this is a
mistake by whoever signed the image, as for one that leaves out a check.

**If the install sequence has a mistake after the swap, the upgrade never
ends.** The new image is there by then, and is started if it authenticates.
But "testing" is never written, so the image cannot be confirmed or
reverted, and the application cannot clean up for another one. Each boot
runs the sequence again, and finds the same mistake. Nothing in suitboot
gets such a device out of this.

This is not checked before the swap starts. It takes an image that was
signed with the mistake in it, so it is an error in making the image, and
not an attack. Whoever signs images has to avoid it: use a tool that only
makes sequences known to work, and test each image on a device before it is
released. The test has to install the image as an upgrade, and check that
it can be confirmed.

Everything that is wrong with the data gives the same error as a bad
signature. An error from reading is passed up as it is, and is never taken
to say something about the data.

## Checking it

Each sample directory has the same image in both formats:
`mcuboot-signed.bin` and `suit.cbor`. Synthesizing commands from the first
and decoding them from the second should give the same sequences, apart
from known differences such as the digests. The unit tests of the SUIT
front end compare the two, and the tests of both formats boot and install
the same samples.

**The SUIT front ends are compared with a third reader**, which only the
tests have. It uses a library for CBOR, and is written from the drafts. The
tests change images at random, and most of them are signed after that, so
that the signature does not hide what the other checks do. All three have
to agree on which images start and which are installed, and C and Rust have
to make the same calls to the flash. The third reader has the limits above
built in, as the drafts allow more. The most important are:

- A sequence is only read as far as it is run. The commands before a
  mistake count, and nothing is looked at once the image is started.
- The number of items in a sequence has at most 32 bits.

**Upgrades with signed images are tested with a power loss at every
point**, of the bootloader and of what the application does. There are also
samples of two losses, and of one loss with resets while the interrupted
flash still changes. This covers images that are confirmed and reverted,
another upgrade after that, and images of different sizes. The two images
have different keys, and the body starts in a different place in each, so
where one starts shows which was accepted. The tests are the same for both
formats. Those for SUIT also cover an old image that has no way to be
installed, and more commands after the swap. C and Rust have to make the
same calls to the flash.

Most tests of upgrades use images of a few very small pages, which have no
room for a header and a signature. The tests with signed images are fewer,
and are built separately for each format, as a build has only one. For the
others there is a front end used only by the tests, where the keys are the
digests of the images to accept. It must not be possible to select it for a
bootloader, so it does not compile for a bare metal target. If no front end
is selected, no image is accepted.

## What it costs

This is for a Cortex-M4, with GCC 13.2 and `-Os` in C, and Rust 1.100 with
`opt-level = "s"` and link-time optimization. It is all that `boot` needs,
without the flash driver. The C is without PSA and its driver for the
signature, and the Rust has the `sha2` and `p256` crates in it.

| Image format | C, bytes of code | Rust, bytes of code |
|---|---|---|
| None | 14112 | not comparable |
| MCUboot | 15918 | 49393 |
| SUIT | 18033 | 50935 |

- **SUIT takes 1.5 to 2 KB more than the MCUboot format**: 2115 bytes in
  C, and 1542 in Rust. In C, the decoder is 2852 bytes, and the rest of the
  front end 717. Without SUIT, the C needs 972 bytes for the MCUboot front
  end, and 366 more to synthesize its commands.
- **The deepest stack in C is 2200 bytes with either format**, without what
  PSA and the flash driver use. It is in the recovery of a swap, which
  hashes the pages for the table, and not in a front end. Above the check
  of a signature it is 1256 bytes for the MCUboot format and 1344 for SUIT.
- **The unions in C cost the MCUboot format 72 bytes of stack**, as they
  have room for SUIT too.
- The stack of the Rust was not measured, nor anything on a device.

Without a format, the Rust compiler can tell that no image is ever
accepted, and leaves out most of the code.

## Open questions

- Whether to support try-each and run-sequence for SUIT. The draft's own
  template for A/B images uses them.
- What to do on a revert if the conditions in the old image's manifest
  refuse it. None of the supported ones can do that yet.
- How the code size compares with fixed templates.
