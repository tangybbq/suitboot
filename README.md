# suitboot

A secure bootloader for microcontrollers, with two goals:

- a grand cleanup of MCUboot, as a new design that uses the existing code
  only as a reference for algorithms
- SUIT manifests in place of MCUboot's own image metadata

The first step is a new swap algorithm that works with the current MCUboot
image format. SUIT follows. The format is selected at compile time.

It will have closely matched implementations in C and Rust.

There is no working bootloader yet. Upgrades work in both languages, and
are tested against simulated flash. Only the Rust authenticates images so
far, in the MCUboot format with ECDSA P-256. See
[docs/design.md](docs/design.md) for scope and open questions, and
[docs/constrained-c.md](docs/constrained-c.md) for the C subset the project
uses. [docs/suit](docs/suit/README.md) is the part of the design that
covers SUIT, including copies of the specifications, and
[model](model/README.md) is a model of the swap.

## License

suitboot is licensed under the Apache License, Version 2.0. See
[LICENSE](LICENSE). The specifications copied into `docs/suit` have their
own terms, described in its README.
