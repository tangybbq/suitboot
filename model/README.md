# Hash swap model

`swap_model.py` is an exhaustive model of the swap and state marks in
[../docs/swap.md](../docs/swap.md). It explores every state that small
images can reach, with power lost during any erase or write, and finds the
fewest losses that cause a failure.

```
python3 swap_model.py        # check everything, in several minutes
python3 swap_model.py -v     # also show a failing case for each failure
python3 swap_model.py -o two # only the sections with this in the title
```

It needs only the Python standard library. It exits with an error if a
result differs from what is expected, so when a rule in the design changes,
change it here too, along with the expected results in `SECTIONS`.

It covers flash that has to be erased, and memory such as MRAM that does
not. For the second, only the paged encodings of the marks are modeled,
with each mark overwritten in place. Encodings that were not chosen are
only checked with `--all`.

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
- images of different sizes
- read errors from ECC
- verification of the images
- images of more than two pages, or three for the swap alone, or one if two
  images are upgraded together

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
.lake/build/bin/swap-model              # the same checks, much faster
.lake/build/bin/swap-model -v -o two    # the same options as the Python
.lake/build/bin/swap-model -c out.jsonl # also write each result as JSON
```

- `Explore.lean`: the search, which knows nothing about flash
- `Sound.lean`: a proof that if the search finds no failure, then no state
  that can be reached fails
- `Flash.lean`: what flash may read as, and the operations on it
- `Swap.lean`: the swap of one pair of slots, with a proof that it never
  writes `U[0]` or `U[k]`
- `Upgrade.lean`: the bootloader, the application and the marks
- `Checks.lean`: the checks, with the same titles and expected results as
  in the Python

`lake build` checks the proofs. The one about the search starts from what
the search returned, which comes from running it. So it depends on the Lean
compiler, and only covers the images that were tried.
