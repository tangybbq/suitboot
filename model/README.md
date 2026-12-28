# Hash swap model

`swap_model.py` is an exhaustive model of the swap and state marks in
[../docs/swap.md](../docs/swap.md). It explores every state that small
images can reach, with power lost during any erase or write, and finds the
fewest losses that cause a failure.

```
python3 swap_model.py        # check everything, in about 80 minutes
python3 swap_model.py -v     # also show a failing case for each failure
python3 swap_model.py -o two # only the sections with this in the title
```

It needs only the Python standard library. It exits with an error if a
result differs from what is expected, so when a rule in the design changes,
change it here too, along with the expected results in `SECTIONS`.

It covers flash that has to be erased, and memory such as MRAM that does
not. For the second, only the paged encodings of the marks are modeled,
with each mark overwritten in place. Encodings that were not chosen are
only checked with `--all`, as is every image of up to two pages that ends
within a page, and more sizes where the new image writes past its end and
any number of losses is allowed.

The two images have separate sizes. A page is modeled as two halves, and an
image can end after the first half of its last page. What is past the end
is unknown, and the search fails if anything reads it. In the checks that
are called "lucky", it instead reads as exactly what a copy would put
there, and is unstable. In those called "erased fails", reading erased
flash is an error, and a separate check finds it.

In some checks, the new image writes past its own end in the primary slot
during its test boot, over what is left of a longer old image. A revert has
to repair that. The new image can be interrupted there, so a page may look
right but be unstable, and this does not count as a loss.

It also covers a primary slot with nothing to keep, an encrypted upgrade
slot, two images that are upgraded together, and upgrades that are never
reverted. The code only has the first of these yet.

Interrupted flash that stays as it first reads may still change once the
upgrade has finished. Where that depends on the assumption, the model lets
it change then, to anything it could have been, including the mark that was
there before.

This is a check on the design, not on any code. It is meant to inform the
simulator, and any formal proof, and not to replace them. It does not
cover:

- the contents of the table and marks, or hash collisions
- how writing the first copy or a table is resumed part way, as each is a
  single write
- the sizes in the table, and what happens if they are forged
- an image that ends anywhere but halfway through a page, or a page that is
  limited because it shares a sector with the table
- read errors from ECC, other than a page that reads as bad
- an application that writes to the upgrade slot during its test boot,
  other than the marks, or over its own image
- verification of the images. The old one is only checked before a revert
  in the pages that are repaired. If one image is the same as the start of
  the other, the model takes the one that is meant to be there.
- images of more than three pages. For the whole upgrade, there are only a
  few patterns with three pages, and with images that end within a page.
- more than one page each if two images are upgraded together, except for
  two checks with one loss

With the assumption, a power loss while erasing a sector with many marks in
it tries only some combinations of which ones become unreadable.

## In Lean

`lean/` has the same model in Lean 4. It is meant to become the basis for
proofs, so that the results do not depend on the size of the images. So far
it mostly does the same search. `swap_model.py` is still the reference, so
keep the two in step. It needs the version of Lean in
`lean/lean-toolchain`, which `elan` installs, and no other packages.

```
cd lean
lake build
.lake/build/bin/swap-model              # the same checks, in two minutes
.lake/build/bin/swap-model -v -o two    # the same options as the Python
.lake/build/bin/swap-model -c out.jsonl # also write each result as JSON
```

- `Explore.lean`: the search, which knows nothing about flash
- `Sound.lean`: a proof that if the search finds no failure, then no state
  that can be reached fails
- `Flash.lean`: what flash may read as, and the operations on it
- `Swap.lean`: the swap of one pair of slots, with a proof that it only
  writes pages that both images have, and never `U[0]`. Another shows that
  the copies in advance only write past the end of the image in that slot.
  Three are about the repair: it only writes pages that the old image has
  and the new one does not, nothing in a revert writes over what it copies
  from, and it does not write over what the swap copies from.
- `Upgrade.lean`: the bootloader, the application and the marks
- `Checks.lean`: the checks, with the same titles and expected results as
  in the Python

`lake build` checks the proofs. The one about the search starts from what
the search returned, which comes from running it. So it depends on the Lean
compiler, and only covers the images that were tried.
