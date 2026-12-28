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

// The images here have no regard for the counters. `rollback_comparison` has tests for that
// level.
#![cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]

#[macro_use]
mod macros;

mod crypto;
mod front_end;
mod image;
#[path = "../sim/lifetime.rs"]
mod lifetime;
mod raw_signature;
mod samples;
mod signature;
mod sizes;
mod system;
mod tampering;
mod upgrades;
mod watched;

use system::configs;

/// What differs from the tests for SUIT, in the files that both have.
mod format {
    use sim::TrustAnchor;

    use crate::image::{COUNTER, Content, Key, tlv};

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

    /// Where the old image starts, and the new one. The headers have different sizes, so
    /// this shows which one was accepted.
    pub const STARTS: [u32; 2] = [32, 48];

    /// The keys of the old image and of the new one.
    pub fn keys() -> [Key; 2] {
        [1, 2].map(Key::new)
    }

    pub fn anchors() -> Vec<TrustAnchor> {
        keys().iter().map(Key::anchor).collect()
    }

    /// An image with a body of `len` bytes. `seed` decides what is in it, and `key` is the
    /// position of its key.
    pub fn image(seed: u8, key: usize, len: usize) -> Vec<u8> {
        let mut content = Content::new(seed, STARTS[key] as u16, len);
        if key == 1 {
            content.protected = tlv(COUNTER, &[1, 0, 0, 0]);
        }
        content.signed(&keys()[key])
    }

    /// The sizes of the bodies of an old and a new image, for `sizes`. The metadata of the
    /// new one is longer.
    pub fn bodies(page: usize) -> Vec<(usize, usize)> {
        vec![
            (45, 45 + page),
            (45 + page, 45),
            (50, 45),
            (45, 50 + page / 2),
            (50 + page / 2, 45),
        ]
    }
}
