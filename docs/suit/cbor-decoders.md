# CBOR decoders compared

suitboot reads SUIT with a decoder of its own, in C and in Rust. This has
the measurements behind that decision, from December 2026.

Each candidate did the same job: read the envelopes of samples 02 and 21,
find what the signature covers, and give the commands one at a time. All of
them were as strict: only the shortest encodings, keys in order, nothing
unknown and nothing left over. The signature was not checked, so the sizes
do not include that.

The sizes are for a Cortex-M4, optimized for size with LTO, without
`memcpy` and `memset`. The stack is the worst case, in bytes. Lines leave
out blanks and comments, and those of the libraries leave out C headers.
Only compare within a language, as the compilers differ.

| C | Code | Stack | Our lines | Library lines |
|---|---:|---:|---:|---:|
| Hand-written, reading the image | 1798 | 200 | 457 | 0 |
| NanoCBOR, `e8553d821075` | 2598 | 320 | 449 | 571 |
| zcbor 0.8.3 | 2609 | 484 | 250 | 1494 |
| zcbor 0.9.3 | 2833 | 492 | 250 | 1507 |
| QCBOR 1.7.1, reduced, without tags | 3104 | 364 | 434 | 4115 |

| Rust | Code | Stack | Our lines | Library lines |
|---|---:|---:|---:|---:|
| Hand-written, reading the image | 2834 | 424 | 373 | 0 |
| minicbor 2.3.1 | 4672 | 608 | 298 | about 1650 |

What decided it:

- **Only the hand-written ones read through an image.** Its pages can be in
  either slot during a swap. The libraries need contiguous data, so the
  manifest would need a buffer of its own: 111 bytes for sample 21, or 270
  for the whole envelope. A build would have to set a maximum.
- **A library saves little.** About 130 of the 457 lines in C read CBOR.
  The rest is what SUIT needs, with any decoder.
- **No library refuses every encoding that is not the shortest.** Key
  order, duplicates and unknown keys also needed checks of our own.
- **The C and the Rust can have the same structure**, which no pair of
  libraries offers.

The cost is that nobody else tests or fixes it, and that it reads hostile
data before the signature is checked. So the tests keep the malformed
input, and compare the decoder with one based on a library.

All candidates agreed on 12,793 cases made by hand, and on millions of
random changes to the samples. The same author wrote the code around each,
from one reading of the drafts, so this shows less than it seems to.
