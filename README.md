# suitboot

A secure bootloader for microcontrollers, with two goals:

- a grand cleanup of MCUboot, as a new design that uses the existing code
  only as a reference for algorithms
- SUIT manifests in place of MCUboot's own image metadata

The first step is a new swap algorithm that works with the current MCUboot
image format. SUIT follows. The format is selected at compile time.

It will have closely matched implementations in C and Rust.

There is no working bootloader yet. Upgrades work in both languages, with
ECDSA P-256 and images that are signed in the MCUboot format or have a SUIT
manifest. With both formats they recover from a power loss, but have only
been tested against simulated flash. See [docs/design.md](docs/design.md)
for scope and open questions, and
[docs/constrained-c.md](docs/constrained-c.md) for the C subset the project
uses. [docs/suit](docs/suit/README.md) is the part of the design that
covers SUIT, including copies of the specifications, and
[model](model/README.md) is a model of the swap.

## Building the tests

The C uses the PSA Crypto API, and is tested with TF-PSA-Crypto, which is a
submodule. The tests need that, Rust and a C compiler:

```
git submodule update --init
cargo test
```

## License

suitboot is licensed under the Apache License, Version 2.0. See
[LICENSE](LICENSE). TF-PSA-Crypto, in `third_party`, can be used under the
same license. The specifications copied into `docs/suit` have their
own terms, described in its README.
