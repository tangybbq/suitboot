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
        mod rust {
            $(
                #[test]
                fn $test() {
                    super::$test(&sim::RustCode);
                }
            )*
        }

        mod c {
            $(
                #[test]
                fn $test() {
                    super::$test(&sim::CCode);
                }
            )*
        }
    };
}

/// The same as [`on_both`], for functions that also take the number of one of
/// [`system::configs`], as each of them takes a while.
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
            fn $c() {
                super::$test(&sim::CCode, $index);
            }
        )*
    };
}

mod crypto;
mod front_end;
mod image;
mod signature;
mod system;
mod tampering;
mod upgrades;
