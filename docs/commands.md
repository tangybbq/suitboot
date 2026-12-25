# Command-driven loader

This is a proposal for how the bootloader uses image metadata, and so for
the interface between it and the selectable image format. It is not
decided.

## Options

1. **Fixed templates.** Only manifests that match one of a few known
   command sequences are accepted. The loader recognizes which one it is,
   takes the values out, and runs code written for that case.
2. **Command-driven.** The loader executes commands. SUIT manifests supply
   them directly. For the MCUboot format, a front end synthesizes the
   sequences that fit what the header and TLVs contain.

The second is the leading option. The image format is then only a front end
that authenticates metadata and produces commands, and everything behind it
is the same for both formats. It would also be exercised by the MCUboot
format before SUIT is added.

The two are not exclusive. A command-driven loader can still restrict which
commands, and which sequences, it accepts.

## How it fits together

```
MCUboot header + TLVs --> front end (synthesizes) --+
                                                    +--> commands --> executor
SUIT envelope ----------> front end (decodes) ------+                    |
                                                         swap, copy, digest, invoke
```

- **Commands are typed values**: an enum in Rust, and a tagged union in C.
  They are not CBOR. The MCUboot front end then needs no CBOR encoder, and
  a build without SUIT needs no decoder.
- **Commands are pulled one at a time**, since there is no heap to hold a
  list.
- **The executor has no knowledge of the format.** It holds the current
  component and its parameters, as in the abstract machine in section 6.4
  of the manifest draft.

## Which commands

The samples in [suit/samples](suit/samples/README.md) express 23 MCUboot
configurations with these:

| Kind | Commands |
|---|---|
| State | set-component-index, override-parameters |
| Conditions | image-match, vendor-identifier, class-identifier, component-slot, version |
| Directives | copy, swap, invoke |

None of them uses try-each or run-sequence. Without those, a sequence is a
straight line with no nesting or branches, which bounds the executor's work
and the state it needs. Whether to leave them out is open, since other
manifests do use them, including the draft's own template for A/B images.

A first version that only swaps needs even fewer: the two state commands,
image-match, swap and invoke. For the MCUboot format, the front end would
produce something like this, matching sample 21:

| Sequence | Commands |
|---|---|
| install | image-match on the upgrade slot, swap, image-match on the primary slot |
| validate | image-match on the primary slot |
| invoke | invoke the primary slot |

The MCUboot format does not say how to install an image. That is a build
option, so the front end takes it from the configuration.

## Swap and power loss

The metadata is stored with the image, so **a swap moves it**. In the
middle of one, a manifest or set of TLVs may be split between the slots,
and cannot be read in the usual way. This has two consequences:

- An interrupted swap has to be finished before any commands are read. It
  is resumed from the hash table and state marks alone, as in
  [swap.md](swap.md).
- An install sequence cannot be resumed from the middle. After the swap has
  been finished, the loader starts again with the primary slot's own
  sequences. Its validate sequence makes the same check that would have
  followed the swap.

This agrees with section 6.3.1 of the draft. It requires a command that
cannot be repeated, and names swapping as an example, to be resumable or
revertible. Swap is therefore a single command to the executor, and the
page operations inside it are a separate, lower level.

Testing, confirming and reverting are not part of SUIT, and have no
commands. They are decided from the state marks, before choosing which
sequence to run.

## What the front end must guarantee

The executor trusts the commands it is given, so they must only come from
authenticated metadata. The two formats differ here:

- **SUIT** signs the manifest, so all of its commands are authenticated
  before any is executed. The image is checked separately, by a command.
- **MCUboot** has one digest over the header, the body and the protected
  TLVs. The signature authenticates that digest. The header and protected
  TLVs are only authenticated once the whole image has been hashed and
  compared with it.

So the MCUboot front end must check the digest itself before it uses
anything from the header or TLVs in a command, other than to locate the
image. Otherwise an image-match command would be checking values that the
sequence had already relied on.

The executor must also refuse to invoke a component unless its digest has
been checked during this boot, after the last write to it. A manifest that
leaves out that check is then rejected, rather than trusted because it is
signed. See [security.md](security.md).

The digests also cover different ranges. In SUIT it is only the body. A
digest parameter therefore has to say what it covers, or the component has
to be defined differently for each format.

## Checking it

Each sample directory has the same image in both formats:
`mcuboot-signed.bin` and `suit.cbor`. Synthesizing commands from the first
and decoding them from the second should give the same sequences, apart
from known differences such as the digests. That tests the interface
against SUIT during the first step, before there is a SUIT front end in the
bootloader.

## Open questions

- Whether to adopt this, or use fixed templates.
- Whether to support try-each and run-sequence.
- Whether to accept any sequence of supported commands, or to check that it
  is one of a known set first.
- How to avoid hashing the image twice for the MCUboot format, once in the
  front end and once for image-match.
- How the code size compares with fixed templates. This matters most for a
  build with only the MCUboot format.
- Whether the hash table should be checked against the image that the
  commands verified, before the swap starts.
