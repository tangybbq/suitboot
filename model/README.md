# Hash swap model

`swap_model.py` is an exhaustive model of the swap and state marks in
[../docs/swap.md](../docs/swap.md). It explores every state that small
images can reach, with power lost during any erase or write, and finds the
fewest losses that cause a failure.

```
python3 swap_model.py        # check everything, in a minute or two
python3 swap_model.py -v     # also show a failing case for each failure
```

It needs only the Python standard library. It exits with an error if a
result differs from what is expected, so when a rule in the design changes,
change it here too, along with the expected results in `SECTIONS`.

It covers flash that has to be erased, and memory such as MRAM that does
not. For the second, only the paged encodings of the marks are modeled,
with each mark overwritten in place. Encodings that were not chosen are
only checked with `--all`.

This is a check on the design, not on any code. It is meant to inform the
simulator, and any formal proof, and not to replace them. It does not
cover:

- the contents of the table and marks, or hash collisions
- images of different sizes
- read errors from ECC
- verification of the images
- images of more than two pages, or three for the swap alone

With the assumption, a power loss while erasing a sector with many marks in
it tries only some combinations of which ones become unreadable.
