# suitboot

A secure bootloader for microcontrollers, with two goals:

- a grand cleanup of MCUboot, as a new design that uses the existing code
  only as a reference for algorithms
- SUIT manifests in place of MCUboot's own image metadata

It will have closely matched implementations in C and Rust.

There is no code yet. See [docs/design.md](docs/design.md) for scope and
open questions, and [docs/constrained-c.md](docs/constrained-c.md) for the
C subset the project uses.

## License

suitboot is licensed under the Apache License, Version 2.0. See
[LICENSE](LICENSE).
