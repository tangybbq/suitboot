// SPDX-License-Identifier: Apache-2.0

//! The unit tests of the front end for tests in Rust, on the one in C. What it
//! gives is private.

use sim::internals::{self, AnchorInC};
use sim::{Slots, TrustAnchor};
use suitboot::digest::{Digest, DigestHasher};
use suitboot::flash::Error;
use suitboot::layout::Slot;

use crate::test_flash::TestFlash;

#[path = "../../../suitboot/src/front_end/accept_list/tests/cases.rs"]
mod cases;

use cases::{Listed, PAGE};

/// Open the image in the primary slot. Then change all that is in the flash, and give
/// its counter.
fn counter(
    flash: &mut TestFlash,
    [primary, upgrade]: [Slot; 2],
    list: &[Listed],
    matches: bool,
) -> Result<u64, Error> {
    let slots = Slots::new(primary, upgrade);
    let anchors: Vec<_> = (list.iter())
        .map(|&(digest, size, counter)| {
            AnchorInC::new(&TrustAnchor {
                digest,
                size,
                start: 0,
                counter: Ok(counter.unwrap_or(0)),
            })
        })
        .collect();
    let anchors: Vec<_> = anchors.iter().collect();
    let opened = internals::open(&mut [flash], &slots, &anchors, &mut [0; PAGE]).unwrap();
    flash.data.fill(0);
    opened.counter(&mut [flash], &slots, false, matches)
}
