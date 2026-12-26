// SPDX-License-Identifier: Apache-2.0

//! Tests of both implementations, and of the framework that tests them.

use sim::{CCode, Implementation};
/// `test_flash` uses this path, which is also that in `suitboot`.
use suitboot::flash;

use crate::hash_swap::Code;

/// Make a test for each implementation out of functions that take one, so that
/// the two run in parallel. The compiler warns about a function that is not
/// listed, as nothing calls it.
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

/// How many parts the macros below divide a test into.
const PARTS: usize = 4;

/// One part of the work of a test.
fn part<T>(work: impl IntoIterator<Item = T>, index: usize) -> impl Iterator<Item = T> {
    work.into_iter().skip(index).step_by(PARTS)
}

/// How many seeds to search, out of the `count` that Rust gets.
///
/// Nearly all of the time goes on hashing, which takes several times as long in
/// C. `compare` shows that both do the same, so C gets fewer seeds. It still
/// gets every kind of case.
fn seeds(code: Code, count: u64) -> u64 {
    if code.name() == CCode.name() {
        count.div_ceil(4)
    } else {
        count
    }
}

/// Make a test for each part of functions that take which one to do.
macro_rules! in_parts {
    ($($test:ident),* $(,)?) => {
        $(
            mod $test {
                in_parts!(@parts $test: part_0 0, part_1 1, part_2 2, part_3 3);
            }
        )*
    };
    (@parts $test:ident: $($name:ident $part:literal),*) => {
        const _: () = assert!([$($part),*].len() == crate::PARTS);
        $(
            #[test]
            fn $name() {
                super::$test($part);
            }
        )*
    };
}

/// The same as [`on_both`], for functions that also take which part of the
/// work to do, as all of it takes too long for one thread.
macro_rules! on_both_in_parts {
    ($($test:ident),* $(,)?) => {
        $(
            mod $test {
                on_both_in_parts!(@parts $test: rust_0 c_0 0, rust_1 c_1 1, rust_2 c_2 2, rust_3 c_3 3);
            }
        )*
    };
    (@parts $test:ident: $($rust:ident $c:ident $part:literal),*) => {
        const _: () = assert!([$($part),*].len() == crate::PARTS);
        $(
            #[test]
            fn $rust() {
                super::$test(&sim::RustCode, $part);
            }

            #[test]
            fn $c() {
                super::$test(&sim::CCode, $part);
            }
        )*
    };
}

mod authentication;
mod compare;
mod config;
mod damage;
mod executor;
mod hash_swap;
mod hash_table;
mod image;
mod lifetimes;
mod page_hash;
mod request;
mod search;
mod slots;
mod swap;
#[allow(dead_code)]
#[path = "../../../suitboot/src/test_flash.rs"]
mod test_flash;
mod test_swap;
mod trailers;
mod upgrades;
