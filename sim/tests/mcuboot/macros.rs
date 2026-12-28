// SPDX-License-Identifier: Apache-2.0

//! How the tests of both formats with signatures are made.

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

/// The same as [`on_both`], for functions that also take the number of one of the
/// configurations, as each of them takes a while. All of these are of whole
/// upgrades.
#[cfg_attr(
    any(feature = "rollback-comparison", feature = "rollback-counter"),
    allow(unused_macros)
)]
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
