# CLAUDE.md

suitboot is a cleanup of MCUboot that replaces its image metadata with SUIT
manifests. The first step is a new swap algorithm with the current MCUboot
image format, and SUIT comes after that. The hash table, the swap, the
state marks, the boot decision, the commands and the authentication of
images work in Rust and C, and are tested against simulated flash. Both
have three front ends: the MCUboot format and SUIT manifests, each with
ECDSA P-256, and one that is only for tests. `PLAN.md` has the order of the
work.

## Read first

- `docs/design.md`: scope, decisions made and open questions. Read before
  any design work.
- `docs/constrained-c.md`: the rules for all C here. Read before writing or
  reviewing C, or designing a type that will exist in both languages.
- `docs/power-loss.md`: what recovery may assume about flash after a reset.
  Read before working on swap, boot state or the simulator.
- `docs/swap.md`: the working design for the swap, its recovery and its
  state marks. Read together with `docs/power-loss.md`.
- `docs/security.md`: what must hold if the upgrade slot is tampered with.
  Read before working on anything that reads it, or that starts an image.
- `docs/commands.md`: the loader runs SUIT commands for both image formats.
  Read before working on metadata, image formats, signatures or what starts
  an image.
- `docs/features.md`: other MCUboot features, and which of them the design
  has to allow for.
- `model/`: an exhaustive model of that design. Run
  `python3 model/swap_model.py` after changing the design of the swap or
  its marks, and keep the two in step. `model/lean/` has the same model in
  Lean, which is much faster. Change both.
- `docs/suit/`: the SUIT part of the design. `README.md` indexes it,
  `design-embedded-suit.md` proposes a slot layout, and `samples/` has a
  worked manifest per MCUboot feature. Read before working on metadata. The
  SUIT drafts and related RFCs are there as text; check them rather than
  relying on memory for encodings and codepoints, and do not edit them.

## Code

- `suitboot/`: the Rust implementation, `no_std`
- `c/`: the C implementation, with the same modules
- `simflash/`: simulated flash that loses power
- `sim/`: the test framework, which also builds the C. Most tests run on
  both implementations, and `tests/sim/compare.rs` requires the same calls
  to the flash from each. `sim/psa` configures TF-PSA-Crypto.
- `third_party/tf-psa-crypto`: a submodule, pinned to a release. Never
  change anything in it. After cloning, run `git submodule update --init`.

A build has only one image format and one level of rollback protection, so
the tests take seven commands. The first uses the front end for tests, and
takes about 5 minutes. The second uses signed MCUboot images, and takes
about 20 seconds. The third uses signed SUIT images, and takes about 35
seconds. The fourth has no image format, and checks that nothing is
started. The next two are for the two levels of rollback protection, and
take about 5 and 15 seconds. The last one has signed images at each level,
and takes about 5 seconds for each of the four combinations. The others
have no rollback protection.

```
cargo test
cargo test -p sim -p suitboot --no-default-features \
    --features sim/front-end-mcuboot
cargo test -p sim -p suitboot --no-default-features \
    --features sim/front-end-suit
cargo test -p sim --no-default-features
cargo test -p sim --features rollback-comparison \
    --test rollback_comparison
cargo test -p sim --features rollback-counter --test rollback_counter
for format in mcuboot suit; do for level in comparison counter; do
    cargo test -p sim --no-default-features \
        --features sim/front-end-$format,sim/rollback-$level
done; done
```

While working, use a quick run instead: the first quarter of each of the
long tests, and all of the others. It takes about 80 seconds. Add the
second or the third command if the change is about that format.

```
cargo test -p sim --test sim -- --skip _1 --skip _2 --skip _3
```

Run all seven commands once before each commit that changes code or tests.
The tests of the first one do not depend on the image format, so a search
of the swap or the recovery belongs there. A new format or algorithm gets
tests of its own, and only a few whole upgrades with a power loss. Test
options one at a time, and not in every combination.

Also check these. Run clippy with the options of the second and third
commands too, with those of the last one, and with
`--features sim/rollback-comparison` and `--features sim/rollback-counter`.
Run the build with `--features front-end-mcuboot,sig-ecdsa-p256` and
`--features front-end-suit,sig-ecdsa-p256` too, each without rollback
protection, with `rollback-comparison` and with `rollback-counter`.

```
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo build -p suitboot --target thumbv7em-none-eabi
```

## References

This is a sibling checkout, for reading only. Do not modify it from this
project.

- `../mcuboot`: the MCUboot codebase. `docs/design.md` there describes the
  swap algorithms and boot state, and `plan-refactor.md` surveys the code's
  structural problems.

## Guidelines

- Keep the C and Rust implementations as close as is reasonable: the same
  modules, types, operations and names. Note any deliberate difference in
  `docs/design.md`.
- The Rust implementation must work bare metal as well as under Rust on
  Zephyr, so its core is `no_std` and independent of Zephyr.
- Tests are written in Rust and run against simulated flash.
- Recovery code must not trust flash that may have been interrupted while
  being written or erased. A later operation having started is the evidence
  that an earlier one completed. The few reads that must break this use the
  separate unstable read operation.
- Avoid A, B, A sequences of flash operations. Any exception needs its
  safety argument written down, as `docs/swap.md` does for the swap.
- Recovery from a single power loss at any point is a firm requirement.
  Recovery from further losses is highly desired.
- Do not let the MCUboot code influence the design in any way, including
  its structure, types, interfaces and names. Use it only as a reference
  for how algorithms work, such as swap-offset. Design from the
  requirements first, then consult it for the algorithm.
- Never start an image that has not been authenticated in the primary slot
  during this boot. Treat everything in the upgrade slot, including the
  hash table and state marks, as hostile input.
- The image format (metadata and signature check) is selected at compile
  time: a Cargo feature in Rust, with an equivalent in C. Keep the rest of
  the code independent of it.
- The only compatibility with MCUboot is its image format, the header and
  TLVs. Do not add code for its trailers or other on-flash state.
- When a design question is settled, move it from open to decided in
  `docs/design.md` in the same commit. Do not settle one silently in code.

## Conventions

- Wrap Markdown prose at 75 columns. Tables and code blocks are exempt.
- Commit as David Brown `<david.brown@linaro.org>`. This is set in the
  repository's local Git config, so check it in a fresh clone.
