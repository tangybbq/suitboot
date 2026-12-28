// SPDX-License-Identifier: Apache-2.0

//! Tests of the front end for SUIT, with images from suitsign and others that are
//! signed here. To run these:
//!
//! ```text
//! cargo test -p sim --no-default-features --features front-end-suit
//! ```
//!
//! The C does not have this format yet. Its tests are compiled, but ignored until
//! `C_SUIT` in `build.rs` says that it does. Tests that boot on both, with
//! `System::boot_both`, only use the Rust until then.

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
            on_both!(@c $($test),*);
        }
    };
    (@c $($test:ident),*) => {
        $(
            #[test]
            #[cfg_attr(not(c_front_end), ignore = "see `C_SUIT`")]
            fn $test() {
                super::$test(&sim::CCode);
            }
        )*
    };
}

mod check;
mod image;
mod manifests;
mod moved;
#[path = "../mcuboot/samples.rs"]
mod samples;
mod second_read;
mod signature;
mod sizes;
mod suitsign;
// The configurations there have no room for an envelope, apart from one.
#[allow(dead_code)]
#[path = "../mcuboot/system.rs"]
mod system;
mod tampering;

use sim::Config;
use simflash::Params;

/// What is in the samples that `samples` uses.
mod format {
    use sim::TrustAnchor;

    pub const BOOT_ONLY: &[u8] =
        include_bytes!("../../../docs/suit/samples/02-ecdsa-p256/suit-image.bin");
    pub const SWAP: &[u8] = include_bytes!("../../../docs/suit/samples/21-swap/suit-image.bin");

    /// The manifest of sample 02 does not say how to install it.
    pub const CAN_INSTALL_BOOT_ONLY: bool = false;

    pub fn anchor(spki: &[u8]) -> TrustAnchor {
        TrustAnchor {
            spki: spki.to_vec(),
            header_size: 0x200,
        }
    }
}

/// Pages that are smaller than the metadata, so that it is in several.
fn sectored() -> Config {
    Config::single("sectored, 64 byte pages", 64, 8, 14, 30)
}

/// Like those for the MCUboot format, but with room for an envelope.
fn configs() -> [Config; 5] {
    let params = |pages: u32, write_size| Params::new(pages * 32, 32, write_size).unwrap();
    [
        sectored(),
        Config::single("paged, 64 byte pages", 64, 64, 14, 34),
        // The pages are smaller than a signature.
        Config::pair(
            "two devices, 32 byte pages",
            params(26, 16).with_erased_value(0),
            params(70, 8).with_ecc(true),
        ),
        Config::pair(
            "sectored, then no erase",
            Params::new(8 * 128, 128, 8).unwrap(),
            Params::without_erase(20 * 128, 128, 4).unwrap(),
        ),
        system::large(),
    ]
}
