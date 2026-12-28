// SPDX-License-Identifier: Apache-2.0

//! Tests of the front end for the MCUboot image format, with images that are
//! signed here. They run on both implementations.
//!
//! Only one image format can be built at a time, and nearly all of the tests
//! are in `sim`, with the one that has no signatures. To run these:
//!
//! ```text
//! cargo test -p sim --no-default-features --features front-end-mcuboot
//! ```

/// Make a test for each implementation out of functions that take one.
macro_rules! on_both {
    ($($test:ident),* $(,)?) => {
        on_both!(@in rust c [test] $($test),*);
    };
    (@in $rust:ident $c:ident [$($attribute:meta),*] $($test:ident),*) => {
        mod $rust {
            $(
                #[test]
                fn $test() {
                    super::$test(&sim::RustCode);
                }
            )*
        }

        mod $c {
            on_both!(@each [$($attribute),*] $($test),*);
        }
    };
    (@each $attributes:tt $($test:ident),*) => {
        $(on_both!(@one $attributes $test);)*
    };
    (@one [$($attribute:meta),*] $test:ident) => {
        $(#[$attribute])*
        fn $test() {
            super::$test(&sim::CCode);
        }
    };
}

/// The same as [`on_both`], for functions that also take the number of one of
/// [`system::configs`], as each of them takes a while. All of these are of whole
/// upgrades.
macro_rules! on_both_and_each_config {
    ($($test:ident),* $(,)?) => {
        $(
            mod $test {
                on_both_and_each_config!(@each $test: rust_0 c_0 0, rust_1 c_1 1, rust_2 c_2 2, rust_3 c_3 3, rust_4 c_4 4);
            }
        )*
    };
    (@each $test:ident: $($rust:ident $c:ident $index:literal),*) => {
        const _: () = assert!([$($index),*].len() == crate::system::CONFIGS);
        $(
            #[test]
            fn $rust() {
                super::$test(&sim::RustCode, $index);
            }

            #[test]
            #[cfg_attr(not(c_upgrades), ignore = "see `C_UPGRADES`")]
            fn $c() {
                super::$test(&sim::CCode, $index);
            }
        )*
    };
}

/// The same as [`on_both`], for tests of whole upgrades. The C only runs them if
/// `C_UPGRADES` in `build.rs` says that it can.
macro_rules! upgrade_on_both {
    ($($test:ident),* $(,)?) => {
        on_both!(@in rust_upgrade c_upgrade [test, cfg_attr(not(c_upgrades), ignore = "see `C_UPGRADES`")] $($test),*);
    };
}

mod crypto;
mod front_end;
mod image;
mod raw_signature;
mod samples;
mod signature;
mod sizes;
mod system;
mod tampering;
mod upgrades;

/// What is in the samples that `samples` uses.
mod format {
    use sim::TrustAnchor;

    pub const BOOT_ONLY: &[u8] =
        include_bytes!("../../../docs/suit/samples/02-ecdsa-p256/mcuboot-signed.bin");
    pub const SWAP: &[u8] = include_bytes!("../../../docs/suit/samples/21-swap/mcuboot-signed.bin");

    /// How to install an image is not in its metadata.
    pub const CAN_INSTALL_BOOT_ONLY: bool = true;

    pub fn anchor(spki: &[u8]) -> TrustAnchor {
        TrustAnchor {
            spki: spki.to_vec(),
        }
    }
}
