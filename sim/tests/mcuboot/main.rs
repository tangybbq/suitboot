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
//!
//! With a level of rollback protection, only the tests in `rollback` run, as the images of
//! the others have no regard for the counters. Add `sim/rollback-comparison` or
//! `sim/rollback-counter` to the features, as `sim/front-end-mcuboot,sim/rollback-counter`.

#[macro_use]
mod macros;

#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod crypto;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod front_end;
#[cfg_attr(
    any(feature = "rollback-comparison", feature = "rollback-counter"),
    allow(dead_code)
)]
mod image;
#[cfg(any(feature = "rollback-comparison", feature = "rollback-counter"))]
// The tests for SUIT have more uses for this.
#[allow(dead_code)]
mod liar;
#[path = "../sim/lifetime.rs"]
mod lifetime;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod raw_signature;
#[cfg(any(feature = "rollback-comparison", feature = "rollback-counter"))]
mod rollback;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod samples;
#[cfg_attr(
    any(feature = "rollback-comparison", feature = "rollback-counter"),
    allow(dead_code)
)]
mod setup;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod signature;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod sizes;
#[cfg_attr(
    any(feature = "rollback-comparison", feature = "rollback-counter"),
    allow(dead_code)
)]
mod system;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod tampering;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod upgrades;
mod watched;

use system::configs;

/// What differs from the tests for SUIT, in the files that both have.
#[cfg_attr(
    any(feature = "rollback-comparison", feature = "rollback-counter"),
    allow(dead_code)
)]
mod format {
    use sim::TrustAnchor;

    #[cfg(any(feature = "rollback-comparison", feature = "rollback-counter"))]
    use crate::image::KEY_HASH;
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

    /// The same, with this security counter.
    #[cfg(any(feature = "rollback-comparison", feature = "rollback-counter"))]
    pub fn counted(seed: u8, key: usize, len: usize, counter: u8) -> Vec<u8> {
        let mut content = Content::new(seed, STARTS[key] as u16, len);
        content.protected = counter_bytes(counter);
        content.signed(&keys()[key])
    }

    /// The TLV with a counter.
    #[cfg(any(feature = "rollback-comparison", feature = "rollback-counter"))]
    pub fn counter_bytes(counter: u8) -> Vec<u8> {
        tlv(COUNTER, &[counter, 0, 0, 0])
    }

    /// The same bytes, when what is around the number is wrong: another size, and a kind that
    /// is not allowed among the protected ones.
    #[cfg(any(feature = "rollback-comparison", feature = "rollback-counter"))]
    pub fn malformed_counters(counter: u8) -> Vec<Vec<u8>> {
        let kind = |kind| tlv(kind, &[counter, 0, 0, 0]);
        let mut short = kind(COUNTER);
        short[2] = 3;
        vec![short, kind(KEY_HASH)]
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
