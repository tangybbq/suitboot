// SPDX-License-Identifier: Apache-2.0

//! The unit tests of the bootloader in Rust, on the one in C. What the front end
//! is given is private.

use sim::internals::watch_next;
use sim::{CCode, Implementation, Slots, TrustAnchor};
use suitboot::digest::{Digest, DigestHasher};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

use crate::test_flash::TestFlash;

#[path = "../../../suitboot/src/boot/tests/cases.rs"]
mod cases;

use cases::PAGE;

/// Boot, with a list of the digests and sizes of the images to accept.
fn run_boot(
    flash: &mut dyn Flash,
    [primary, upgrade]: [Slot; 2],
    accepted: &[(Digest, u32)],
) -> Result<(), Error> {
    let anchors: Vec<_> = (accepted.iter())
        .map(|&(digest, size)| TrustAnchor {
            digest,
            size,
            start: 0,
            counter: 0,
        })
        .collect();
    let slots = Slots::new(primary, upgrade);
    watch_next(cases::watch, || {
        CCode
            .boot(&mut [flash], &slots, &anchors, &mut [0; PAGE])
            .map(|_| ())
    })
}

fn request(flash: &mut dyn Flash, [primary, upgrade]: [Slot; 2]) -> Result<(), Error> {
    let slots = Slots::new(primary, upgrade);
    CCode.request(&mut [flash], &slots, &mut [0; PAGE])
}
