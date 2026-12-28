// SPDX-License-Identifier: Apache-2.0

//! Tests of the front end for SUIT, with images from suitsign and others that are
//! signed here. They run on both implementations. To run these:
//!
//! ```text
//! cargo test -p sim --no-default-features --features front-end-suit
//! ```

// The images here have no regard for the counters. `rollback_comparison` has tests for that
// level.
#![cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]

#[macro_use]
#[path = "../mcuboot/macros.rs"]
mod macros;

mod check;
mod compare;
mod components;
mod crypto;
mod faults;
mod front_end;
mod image;
#[path = "../sim/lifetime.rs"]
mod lifetime;
mod manifests;
mod moved;
mod reader;
#[path = "../mcuboot/samples.rs"]
mod samples;
mod second_read;
mod signature;
mod sizes;
#[path = "../mcuboot/sizes.rs"]
mod sizes_with_losses;
mod suitsign;
// The configurations there have no room for an envelope, apart from one.
#[allow(dead_code)]
#[path = "../mcuboot/system.rs"]
mod system;
mod tampering;
#[path = "../mcuboot/upgrades.rs"]
mod upgrades;
#[path = "../mcuboot/watched.rs"]
mod watched;

use sim::Config;
use simflash::Params;

/// What differs from the tests for the MCUboot format, in the files that both have.
mod format {
    use sim::TrustAnchor;

    use crate::image::{HEADER, Key, Manifest, body, signed_at};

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

    /// Where the old image starts, and the new one. Each key has a size of its own for the
    /// header, so this shows which one was accepted.
    pub const STARTS: [u32; 2] = [HEADER, HEADER + 32];

    /// The keys of the old image and of the new one.
    pub fn keys() -> [Key; 2] {
        [1, 2].map(Key::new)
    }

    pub fn anchors() -> Vec<TrustAnchor> {
        let keys = keys().into_iter().zip(STARTS);
        keys.map(|(key, start)| key.anchor_at(start)).collect()
    }

    /// An image with a body of `len` bytes. `seed` decides what is in it, and `key` is the
    /// position of its key.
    pub fn image(seed: u8, key: usize, len: usize) -> Vec<u8> {
        let body = body(seed, len);
        signed_at(STARTS[key], &body, &Manifest::swap(&body), &keys()[key])
    }

    /// The sizes of the bodies of an old and a new image, for `sizes`. The header of the
    /// new one is longer. An envelope takes several of the smaller pages.
    pub fn bodies(page: usize) -> Vec<(usize, usize)> {
        let mut bodies = vec![
            (45, 45 + page),
            (45 + page, 45),
            (50, 45),
            (45, 50 + page / 2),
            (50 + page / 2, 45),
        ];
        // Where the envelope starts, and where the image ends.
        let place = |key: usize, len: usize| {
            let start = STARTS[key] as usize + len + 8;
            (start, image(1, key, len).len())
        };
        // The longer image has all of its envelope in pages that the shorter one does not
        // have. Each of the two can be the longer one.
        let apart = |key: usize| {
            let shared = place(1 - key, 45).1.next_multiple_of(page);
            let len = shared + 3 - STARTS[key] as usize;
            assert!(place(key, len).0 >= shared);
            len
        };
        bodies.extend([(45, apart(1)), (apart(0), 45)]);
        // The envelope starts in the only page of the shorter one, and ends in the next.
        let across = |key: usize| {
            let len = page - STARTS[key] as usize - 200;
            let (start, end) = place(key, len);
            assert!(start < page && page < end && end < 2 * page);
            assert!(place(1 - key, 45).1 < page);
            len
        };
        if page > 1000 {
            bodies.extend([(45, across(1)), (across(0), 45)]);
        }
        bodies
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
